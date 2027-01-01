//! [V1-Must] Loopback-only service contract tests, with no desktop or OS credentials.
#![cfg(target_os = "linux")]
use pet_agent::{save_reminder_rule, workspace::*, AgentRuntime, ReminderEdit};
use pet_core::VerificationClass;
use pet_memory::{MemoryDb, RunStatus};
use pet_security::{validate_export_bundle_clean, SecretStore};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    sync::Arc,
    thread,
};

struct Fixture {
    ws: Workspace,
    db: Arc<MemoryDb>,
    secrets: Arc<SecretStore>,
    root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(MemoryDb::open(root.path().join("data/memory.db")).unwrap());
        let base = AgentRuntime::new(
            db.clone(),
            Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
        );
        let secrets = Arc::new(SecretStore::new(Arc::new(
            pet_platform::InMemorySecretBackend::default(),
        )));
        let ws = Workspace::new(
            root.path().into(),
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets-builtin/skills"),
            &base,
            secrets.clone(),
        )
        .unwrap();
        Self {
            ws,
            root,
            db,
            secrets,
        }
    }
    async fn cmd(&self, v: Value) -> Result<Value> {
        self.ws.admin(serde_json::from_value(v)?).await
    }
    async fn prompt(&self, text: &str, key: &str) -> Reply {
        self.ws
            .submit_prompt(text.into(), key.into())
            .await
            .unwrap()
    }
    async fn pending(&self, key: &str) -> String {
        let out = self.prompt("记住喜欢柠檬茶", key).await;
        let Reply::AwaitingPermission { run_id, prompt } = out else {
            panic!("{out:?}")
        };
        assert_eq!(prompt.tool_id, "memory_write");
        assert_eq!(prompt.argument_summary["content"], "喜欢柠檬茶");
        run_id
    }
}
fn http(reply: &str) -> (String, thread::JoinHandle<Vec<u8>>) {
    let reply = reply.to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    (
        endpoint,
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            let mut input = vec![];
            let mut tmp = [0; 4096];
            loop {
                let n = stream.read(&mut tmp).unwrap();
                if n == 0 {
                    break;
                }
                input.extend_from_slice(&tmp[..n]);
                if let Some(i) = input.windows(4).position(|v| v == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&input[..i]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .unwrap_or("0")
                        .parse::<usize>()
                        .unwrap();
                    if input.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
            input
        }),
    )
}
#[tokio::test]
async fn config_credentials_probe_and_route() -> Result<()> {
    let f = Fixture::new();
    let (endpoint, server) = http("{}");
    let provider =
        json!({"id":"test","model":"small","protocol":"openai_compat","endpoint":endpoint});
    f.cmd(json!({"op":"save_provider","provider":provider}))
        .await?;
    let secret = "sk-testprivate123";
    f.cmd(json!({"op":"secret","target":{"provider":"test"},"value":secret}))
        .await?;
    let settings = f.ws.admin(Admin::Settings).await?;
    assert_eq!(settings["routes"]["allow_paid_fallback"], false);
    assert_eq!(settings["providers"][0]["has_secret"], true);
    assert!(!settings.to_string().contains(secret));
    let result = f.cmd(json!({"op":"probe_provider","id":"test"})).await?;
    assert_eq!(result["descriptor"]["auth_mode"], "api_key_dpapi");
    assert_eq!(result["healthy"], true);
    assert!(server.join().unwrap().starts_with(b"GET /models"));
    let mut bad = provider.clone();
    bad["endpoint"] = json!("https://example.org");
    assert!(f
        .cmd(json!({"op":"save_provider","provider":bad}))
        .await
        .is_err());
    for name in ["app.json", "app.json.bak"] {
        let raw = fs::read_to_string(f.root.path().join("config").join(name))?;
        assert!(!raw.contains(secret));
        assert_eq!(
            serde_json::from_str::<Value>(&raw)?["config_version"],
            pet_core::CURRENT_CONFIG_VERSION
        );
    }
    f.cmd(json!({"op":"delete_provider","id":"test"})).await?;
    assert!(f.secrets.get_secret("test", "api_key")?.is_none());
    Ok(())
}
#[tokio::test]
async fn live_router_and_budget_block() -> Result<()> {
    let f = Fixture::new();
    let (endpoint, server) = http(
        r#"{"message":{"role":"assistant","content":"来自本地模型"},"done":true,"prompt_eval_count":3,"eval_count":2}"#,
    );
    f.cmd(json!({"op":"save_provider","provider":{"id":"small","model":"local","protocol":"ollama","endpoint":endpoint}})).await?;
    f.cmd(json!({"op":"save_routes","routes":{"fast":"small","allow_paid_fallback":false,"limits":{}}})).await?;
    let result = json!(f.prompt("你好", "live").await);
    assert_eq!(result["output"]["text"], "来自本地模型", "{result}");
    assert!(server.join().unwrap().starts_with(b"POST /api/chat"));
    f.cmd(json!({"op":"save_routes","routes":{"fast":"small","allow_paid_fallback":false,"limits":{"daily_tokens":1}}})).await?;
    assert!(json!(f.prompt("再见", "blocked").await)["fallback_notice"].is_string());
    assert!(
        f.ws.admin(Admin::Settings).await?["usage_totals"]["daily_tokens"]
            .as_u64()
            .unwrap()
            >= 5
    );
    Ok(())
}
#[tokio::test]
async fn live_soul_reject_invalid_restore_and_fallback() -> Result<()> {
    let f = Fixture::new();
    let text = pet_memory::soul::PIKACHU.replace("皮卡丘", "小皮");
    let saved = f
        .cmd(json!({"op":"save_soul","id":"pikachu","markdown":text}))
        .await?;
    assert_eq!(saved["metadata"]["display_name"], "小皮");
    assert!(f
        .cmd(json!({"op":"save_soul","id":"pikachu","markdown":"bad"}))
        .await
        .is_err());
    assert_eq!(saved["soul_sha256"], f.db.pet("pikachu")?.soul_sha256);
    fs::write(f.root.path().join("souls/pikachu/soul.md"), "bad")?;
    let invalid = f.cmd(json!({"op":"read_soul","id":"pikachu"})).await?;
    assert_eq!(invalid["valid"], false);
    assert_eq!(invalid["metadata"], saved["metadata"]);
    let reply = json!(f.prompt("你好", "offline").await);
    assert!(reply["fallback_notice"].is_string(), "{reply}");
    assert!(text.contains(reply["output"]["text"].as_str().unwrap()));
    assert_eq!(
        f.cmd(json!({"op":"restore_soul","id":"pikachu"})).await?["markdown"],
        pet_memory::soul::PIKACHU
    );
    Ok(())
}
#[tokio::test]
async fn l2_resume_once_reject_rule_cancel_and_audit() -> Result<()> {
    let f = Fixture::new();
    let id = f.pending("reject").await;
    let result = f.ws.resolve_approval(id, Approval::Reject).await?;
    assert!(matches!(
        result,
        Reply::Finished {
            status: RunStatus::Cancelled,
            verification_class: Some(VerificationClass::Skipped),
            ..
        }
    ));
    assert!(f.db.dashboard_memories(false)?.is_empty());
    let id = f.pending("once").await;
    let result = f.ws.resolve_approval(id, Approval::ApproveOnce).await?;
    assert!(
        matches!(
            result,
            Reply::Finished {
                status: RunStatus::Completed,
                verification_class: Some(VerificationClass::SystemInferred),
                ..
            }
        ),
        "{result:?}"
    );
    assert!(matches!(
        f.prompt("记住喜欢柠檬茶", "once").await,
        Reply::Deduplicated { .. }
    ));
    let id = f.pending("rule").await;
    f.ws.resolve_approval(id, Approval::ApproveRule).await?;
    assert!(matches!(
        f.prompt("记住喜欢柠檬茶", "auto").await,
        Reply::Finished {
            status: RunStatus::Completed,
            ..
        }
    ));
    let Reply::AwaitingPermission { run_id, .. } = f.prompt("记住新的内容", "other").await
    else {
        panic!()
    };
    f.ws.emergency();
    tokio::task::yield_now().await;
    assert!(f
        .ws
        .resolve_approval(run_id, Approval::ApproveOnce)
        .await
        .is_err());
    let result = f
        .cmd(json!({"op":"timeline","verification_class":"system_inferred"}))
        .await?;
    assert!(!result["tool_calls"].as_array().unwrap().is_empty());
    assert!(result["task_runs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|v| v["verification_class"] == "system_inferred"));
    assert!(!f
        .cmd(json!({"op":"audit"}))
        .await?
        .as_array()
        .unwrap()
        .is_empty());
    Ok(())
}
#[tokio::test]
async fn explorer_memory_sandbox_retention_and_diagnostics() -> Result<()> {
    let f = Fixture::new();
    let id = f.pending("memory").await;
    f.ws.resolve_approval(id, Approval::ApproveOnce).await?;
    let hits = f
        .cmd(json!({"op":"memory_search","query":"柠檬茶"}))
        .await?;
    let id = f
        .cmd(json!({"op":"memory_correct","id":hits[0]["id"],"content":"独特私密内容"}))
        .await?;
    f.cmd(json!({"op":"memory_pin","id":id,"pinned":true}))
        .await?;
    assert!(f.db.memory(id.as_str().unwrap())?.data.pinned);
    assert!(f
        .cmd(json!({"op":"memory_sql_query","sql":"DELETE FROM memories"}))
        .await
        .is_err());
    assert!(f
        .cmd(json!({"op":"memory_sql_query","sql":"SELECT id FROM tasks"}))
        .await?["rows"]
        .is_array());
    f.cmd(json!({"op":"save_retention","days":[30,90,365]}))
        .await?;
    assert!(f
        .cmd(json!({"op":"save_retention","days":[30,31,90]}))
        .await
        .is_err());
    assert_eq!(f.ws.admin(Admin::Prune).await?["messages"], 0);
    let bundle = f.ws.admin(Admin::ExportMemories).await?;
    validate_export_bundle_clean(bundle.as_str().unwrap())?;
    assert!(bundle.as_str().unwrap().contains("独特私密内容"));
    let diagnostic =
        f.ws.admin(Admin::Diagnostics)
            .await?
            .as_str()
            .unwrap()
            .to_string();
    validate_export_bundle_clean(&diagnostic)?;
    for term in ["独特私密内容", "柠檬茶", "/home/", "Users"] {
        assert!(!diagnostic.contains(term))
    }
    f.cmd(json!({"op":"memory_delete","id":id})).await?;
    f.cmd(json!({"op":"import_memories","bundle":bundle}))
        .await?;
    Ok(())
}
#[tokio::test]
async fn policy_and_custom_rules() -> Result<()> {
    let f = Fixture::new();
    let mut p = Policy {
        mode: pet_core::InterventionMode::Custom,
        allow_lock_screen: true,
        ..Default::default()
    };
    p.volume_dim_percent = 20;
    f.ws.admin(Admin::SavePolicy { policy: p }).await?;
    assert_eq!(f.ws.policy().volume_dim_percent, 20);
    assert_eq!(
        f.ws.admin(Admin::Settings).await?["lock_screen_opt_in"],
        false
    );
    for condition in [true, false] {
        save_reminder_rule(
            &f.db,
            ReminderEdit::Custom {
                id: None,
                title: "站一站".into(),
                minutes: 15,
                repeat: true,
                condition,
                work_schedule: None,
                clear_work_schedule: false,
            },
            100,
        )?;
    }
    assert_eq!(f.db.list_rules(true)?.len(), 2);
    assert!(matches!(
        f.prompt("30分钟后提醒我喝水", "drink").await,
        Reply::Finished {
            status: RunStatus::Completed,
            ..
        }
    ));
    Ok(())
}
#[tokio::test]
async fn skill_integrity_and_unreviewed_mcp() -> Result<()> {
    let f = Fixture::new();
    assert_eq!(
        f.ws.admin(Admin::Skills).await?.as_array().unwrap().len(),
        4
    );
    let mut package = f
        .cmd(json!({"op":"export_skill","id":"daily-focus-recap"}))
        .await?;
    let text = package["markdown"]
        .as_str()
        .unwrap()
        .replace("daily-focus-recap", "my-recap");
    package["markdown"] = json!(text);
    f.cmd(json!({"op":"import_skill","package":package}))
        .await?;
    for action in ["review", "trust", "enable"] {
        f.cmd(json!({"op":"skill","id":"my-recap","action":action}))
            .await?;
    }
    fs::write(
        f.root.path().join("skills/my-recap/SKILL.md"),
        format!("{text}\n变化"),
    )?;
    let records = f.ws.admin(Admin::Skills).await?;
    let local = records
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["skill_id"] == "my-recap")
        .unwrap();
    assert_eq!(local["trust_level"], "untrusted");
    assert_eq!(local["enabled"], false);
    f.cmd(json!({"op":"save_server","server":{"id":"example","endpoint":"https://example.org/mcp","transport":"streamable_http","auth":"bearer","server_reviewed":true}})).await?;
    assert!(f
        .cmd(json!({"op":"probe_server","id":"example"}))
        .await
        .is_err());
    assert_eq!(
        f.ws.admin(Admin::Settings).await?["servers"][0]["config"]["server_reviewed"],
        false
    );
    Ok(())
}
#[tokio::test]
async fn backup_integrity_restore_and_wipe() -> Result<()> {
    let f = Fixture::new();
    let name =
        f.ws.admin(Admin::Backup)
            .await?
            .as_str()
            .unwrap()
            .to_string();
    let check = f.root.path().join(format!("backups/{name}.sha256"));
    let hash = fs::read(&check)?;
    fs::write(&check, "bad")?;
    assert!(f
        .ws
        .maintain(Maintenance::Restore { name: name.clone() })
        .await
        .is_err());
    fs::write(check, hash)?;
    f.db.activate_pet("gengar", 500)?;
    f.ws.maintain(Maintenance::Restore { name }).await?;
    assert_eq!(f.db.active_pet()?.pet_id, "pikachu");
    let f = Fixture::new();
    f.secrets.set_secret("test", "api_key", b"canary")?;
    for (word, ok) in [("delete", false), ("DELETE", true)] {
        assert_eq!(
            f.ws.maintain(Maintenance::FactoryWipe {
                confirmation: word.into(),
                delete_pets: true,
                delete_skills: true
            })
            .await
            .is_ok(),
            ok
        );
        assert_eq!(f.root.path().join("data/memory.db").exists(), !ok);
        assert_eq!(f.secrets.get_secret("test", "api_key")?.is_some(), !ok);
    }
    Ok(())
}
#[tokio::test]
async fn wav_disclosure_whisper_and_stop() -> Result<()> {
    let f = Fixture::new();
    let mut voice = VoiceSettings {
        base_url: "https://example.org".into(),
        tts_enabled: true,
        ..Default::default()
    };
    assert!(f
        .ws
        .admin(Admin::SaveVoice {
            voice: voice.clone()
        })
        .await
        .is_err());
    let (endpoint, server) = http(r#"{"text":"喝水"}"#);
    voice.base_url = endpoint;
    f.ws.admin(Admin::SaveVoice { voice }).await?;
    let status = f.ws.voice_status()?;
    assert_eq!(status["tts"], "NotConfigured");
    assert_eq!(status["active_pet_id"], "pikachu");
    f.db.activate_pet("gengar", 500)?;
    assert_eq!(f.ws.voice_status()?["active_pet_id"], "gengar");
    assert!(f.ws.tts_speak("你好".into()).await.is_err());
    f.ws.tts_stop();
    assert!(f.ws.transcribe_ptt_pcm(&[1]).await.is_err());
    assert_eq!(f.ws.transcribe_ptt_pcm(&[0; 3200]).await?, "喝水");
    let body = server.join().unwrap();
    assert!(body.starts_with(b"POST /audio/transcriptions"));
    assert!(body.windows(4).any(|v| v == b"RIFF"));
    Ok(())
}

#[tokio::test]
async fn reviewed_stdio_server_is_reachable_from_the_live_planner() -> Result<()> {
    let f = Fixture::new();
    let script = format!("{}/../pet-mcp/tests/fixture.py", env!("CARGO_MANIFEST_DIR"));
    f.cmd(json!({"op":"save_server","server":{"id":"s","endpoint":"/usr/bin/python3","transport":"stdio","args":["-I",script,"ok","unused"]}})).await?;
    f.cmd(json!({"op":"review_server","id":"s","server_reviewed":true,"read_only":["read"]}))
        .await?;
    let probe = f.cmd(json!({"op":"probe_server","id":"s"})).await?;
    assert_eq!(probe["version"], "2025-06-18");
    let tools = probe["tools"].as_array().unwrap();
    for (name, level) in [("mcp.s.read", "L0"), ("mcp.s.write", "L2")] {
        assert!(tools
            .iter()
            .any(|t| t["id"] == name && t["risk_level"] == level));
    }
    let plan = json!({"goal":"test","route_tier":"strong_planner","steps":[{"step_id":"read","tool_id":"mcp.s.read","args":{"n":1},
        "depends_on":[],"idempotency_key":"read","side_effect_idempotent":true,
        "verification":{"kind":"schema_only_read","expected":null,"strict":true},"max_retries":0,"timeout_ms":5000}]});
    let (endpoint, server) = http(
        &json!({"message":{"role":"assistant","content":plan.to_string()},"done":true}).to_string(),
    );
    f.cmd(json!({"op":"save_provider","provider":{"id":"local","model":"small","protocol":"ollama","endpoint":endpoint}})).await?;
    f.cmd(json!({"op":"save_routes","routes":{"strong":"local","allow_paid_fallback":false,"limits":{}}})).await?;
    let reply = json!(f.prompt("帮我读一下", "read").await);
    assert_eq!(reply["status"], "completed", "{reply}");
    assert!(reply["output"]["data"]
        .as_str()
        .unwrap()
        .contains("untrusted_tool_output"));
    assert!(String::from_utf8_lossy(&server.join().unwrap()).contains("mcp.s.read"));
    Ok(())
}

#[tokio::test]
async fn endpoint_review_revokes_old_grants_and_rejects_embedded_credentials() -> Result<()> {
    use pet_security::{GrantDecision, GrantScope, PermissionGrantRecord, PermissionGrantStore};
    let f = Fixture::new();
    for endpoint in [
        "https://test:secret@example.org",
        "https://example.org?key=abc",
        "https://example.org/sk-credential",
    ] {
        assert!(f.cmd(json!({"op":"save_provider","provider":{"id":"bad","protocol":"gemini","model":"small","endpoint":endpoint}})).await.is_err());
    }
    f.cmd(json!({"op":"save_server","server":{"id":"example","endpoint":"https://example.org/mcp","transport":"streamable_http","auth":"x-test"}})).await?;
    f.db.save_grant(&PermissionGrantRecord {
        id: "old".into(),
        scope_pattern: "exact-v1-old".into(),
        scope_type: GrantScope::Tool,
        risk_level: pet_core::RiskLevel::L2,
        decision: GrantDecision::Allow,
        note: Some("mcp.example.write".into()),
        expires_at_ms: None,
        created_at_ms: 1,
    })?;
    f.cmd(json!({"op":"review_server","id":"example","server_reviewed":true,"read_only":[]}))
        .await?;
    assert!(f.db.active_grants(10)?.is_empty());
    f.cmd(json!({"op":"secret","target":{"server":"example"},"value":"header-private"}))
        .await?;
    assert_eq!(
        f.ws.admin(Admin::Settings).await?["servers"][0]["has_secret"],
        true
    );
    assert!(!fs::read_to_string(f.root.path().join("config/app.json"))?.contains("header-private"));
    Ok(())
}

#[tokio::test]
async fn standalone_workspace_seeds_and_repairs_embedded_skills() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Arc::new(MemoryDb::open(root.path().join("data/memory.db"))?);
    let base = AgentRuntime::new(
        db,
        Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
    );
    let secrets = Arc::new(SecretStore::new(Arc::new(
        pet_platform::InMemorySecretBackend::default(),
    )));
    let open = || {
        Workspace::new(
            root.path().into(),
            root.path().join("missing-builtin"),
            &base,
            secrets.clone(),
        )
    };
    let expected = [
        "daily-focus-recap",
        "eye-care-20-20-20",
        "health-hydration-coach",
        "posture-break-enforcer",
    ];
    let cache = root.path().join("builtin-skills");
    let first = cache.join(expected[0]).join("SKILL.md");
    for restart in 0..3 {
        let ws = open()?;
        let skills = ws.admin(Admin::Skills).await?;
        let records = skills.as_array().unwrap();
        assert_eq!(records.len(), expected.len());
        for id in expected {
            assert!(records.iter().any(|s| s["skill_id"] == id
                && s["source"] == "builtin"
                && s["trust_level"] == "trusted"));
            assert!(!root.path().join("skills").join(id).exists());
        }
        let data = fs::read(&first)?;
        assert_eq!(
            data,
            include_bytes!("../../../assets-builtin/skills/daily-focus-recap/SKILL.md")
        );
        if restart == 0 {
            // An unchanged restart must not rewrite the file. Extra directories
            // in a user-writable cache must never acquire built-in trust.
            fs::File::options()
                .write(true)
                .open(&first)?
                .set_modified(std::time::SystemTime::UNIX_EPOCH)?;
            let extra = cache.join("extra-skill");
            fs::create_dir(&extra)?;
            fs::write(
                extra.join("SKILL.md"),
                std::str::from_utf8(&data)?.replace(expected[0], "extra-skill"),
            )?;
        } else if restart == 1 {
            assert_eq!(
                first.metadata()?.modified()?,
                std::time::SystemTime::UNIX_EPOCH
            );
            fs::write(&first, "damaged")?;
            fs::remove_file(cache.join(expected[1]).join("SKILL.md"))?;
        }
    }
    Ok(())
}
