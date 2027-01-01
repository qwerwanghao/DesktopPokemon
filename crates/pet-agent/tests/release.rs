//! [V1-Must] Release tests: config v1-v3->v4 migration, Ed25519 updater verification, rollback, and redacted diagnostic ZIP.
#![cfg(target_os = "linux")]
use base64::Engine;
use pet_agent::{
    release::{
        append_redacted_log, confirm_startup_healthy, record_crash_log, record_startup_attempt,
        validate_update_endpoints, verify_update_signature, ReleaseError,
    },
    workspace::{Admin, Maintenance, Workspace},
    HostServices,
};
use pet_core::CURRENT_CONFIG_VERSION;
use pet_memory::{MemoryDb, Rule, RuleType};
use pet_security::{validate_diagnostic_bundle_clean, validate_diagnostic_text_clean};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Cursor, Read},
    process::Command,
    sync::Arc,
};
use zip::ZipArchive;

fn open_workspace(root: &tempfile::TempDir) -> (Workspace, Arc<MemoryDb>) {
    let db = Arc::new(MemoryDb::open(root.path().join("data/memory.db")).unwrap());
    let base = HostServices::new(
        db.clone(),
        Arc::new(pet_platform::mock::MockPlatformAdapter::default()),
    );
    let ws = Workspace::new(
        root.path().into(),
        &base,
        Arc::new(pet_platform::InMemorySecretBackend::default()),
    )
    .unwrap();
    (ws, db)
}

#[tokio::test]
async fn config_v1_migrates_to_v4_with_backup_and_preserves_settings() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    let v1 = json!({
        "config_version": 1,
        "providers": {},
        "routes": { "fast": null, "strong": null, "fallback": null, "allow_paid_fallback": false, "limits": {} },
        "policy": {
            "mode": "gentle",
            "max_rung": "R1",
            "volume_dim_percent": 35,
            "grace_seconds": 120,
            "allow_media_pause": false,
            "allow_minimize": false,
            "allow_overlay": true,
            "allow_lock_screen": false
        },
        "servers": {},
        "retention": [30, 90, 180],
        "voice": {
            "base_url": "",
            "model": "whisper-1",
            "language": "zh",
            "remote_audio_upload_disclosed": false,
            "usd_per_minute": 0.0,
            "tts_enabled": false,
            "voice": "default",
            "rate": 1.0,
            "pitch": 0.0,
            "volume": 0.7
        }
    });
    fs::write(
        root.path().join("config/app.json"),
        serde_json::to_vec_pretty(&v1).unwrap(),
    )
    .unwrap();

    let (ws, _) = open_workspace(&root);
    let settings = ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(settings["config_version"], CURRENT_CONFIG_VERSION);
    assert_eq!(settings["config_warning"], false);
    assert_eq!(settings["policy"]["mode"], "gentle");
    assert_eq!(settings["policy"]["volume_dim_percent"], 35);
    assert_eq!(settings["updates"]["auto_check"], true);
    assert_eq!(settings["retention"], json!([30, 90, 180]));
    assert_eq!(settings["hermes"]["enabled"], false);
    assert!(settings.get("providers").is_none());
    assert!(settings.get("voice").is_none());

    let v1_bak = fs::read_to_string(root.path().join("config/app.json.v1.bak")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&v1_bak).unwrap()["config_version"],
        1
    );
    let migrated = fs::read_to_string(root.path().join("config/app.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&migrated).unwrap()["config_version"],
        CURRENT_CONFIG_VERSION
    );
}

#[tokio::test]
async fn config_v3_from_v040_migrates_to_v4_dropping_legacy_ai_fields() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    let v3 = json!({
        "config_version": 3,
        "providers": { "openai": { "id": "openai" } },
        "routes": { "fast": "openai", "strong": null, "fallback": null, "allow_paid_fallback": false, "limits": {} },
        "servers": { "notes": {} },
        "voice": { "tts_enabled": true },
        "policy": {
            "mode": "strict",
            "max_rung": "R3",
            "volume_dim_percent": 40,
            "grace_seconds": 180,
            "allow_media_pause": false,
            "allow_minimize": true,
            "allow_overlay": true,
            "allow_lock_screen": false
        },
        "retention": [90, 90, 180],
        "updates": { "auto_check": false },
        "shortcuts": { "spotlight": "Ctrl+Shift+K" },
        "stage": { "auto_hide_on_fullscreen": false, "scale_percent": 110, "opacity_percent": 90, "snap_to_edges": true, "lock_position": false, "click_through": false },
        "stage_anchor": null
    });
    fs::write(
        root.path().join("config/app.json"),
        serde_json::to_vec_pretty(&v3).unwrap(),
    )
    .unwrap();

    let (ws, _) = open_workspace(&root);
    let settings = ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(settings["config_version"], 4);
    assert_eq!(settings["config_warning"], false);
    assert_eq!(settings["policy"]["mode"], "strict");
    assert_eq!(settings["updates"]["auto_check"], false);
    assert_eq!(settings["shortcuts"]["spotlight"], "Ctrl+Shift+K");
    assert_eq!(settings["stage"]["scale_percent"], 110);
    assert_eq!(settings["hermes"]["enabled"], false);
    assert!(root.path().join("config/app.json.v3.bak").is_file());
}

#[tokio::test]
async fn corrupted_and_future_configs_fail_safe_without_silent_loss() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("config")).unwrap();
    let corrupt_text = r#"{"config_version":2,"unknown_field":true}"#;
    fs::write(root.path().join("config/app.json"), corrupt_text).unwrap();
    let (ws, _) = open_workspace(&root);
    let settings = ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(settings["config_warning"], true);
    assert!(settings["config_warning_detail"].as_str().is_some());
    assert_eq!(
        fs::read_to_string(root.path().join("config/app.json")).unwrap(),
        corrupt_text
    );

    let future_root = tempfile::tempdir().unwrap();
    fs::create_dir_all(future_root.path().join("config")).unwrap();
    let future_text = serde_json::to_string_pretty(&json!({"config_version": 99})).unwrap();
    fs::write(future_root.path().join("config/app.json"), &future_text).unwrap();
    let (future_ws, _) = open_workspace(&future_root);
    let settings = future_ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(settings["config_warning"], true);
    assert!(future_ws
        .admin(Admin::SaveUpdates {
            updates: pet_agent::workspace::UpdateSettings { auto_check: false },
        })
        .await
        .is_err());
    assert_eq!(
        fs::read_to_string(future_root.path().join("config/app.json")).unwrap(),
        future_text
    );
}

#[test]
fn ed25519_update_verification_enforces_signature_version_and_https() {
    assert!(validate_update_endpoints(&["https://example.org/latest.json"]).is_ok());
    assert!(matches!(
        validate_update_endpoints(&["http://example.org/latest.json"]),
        Err(ReleaseError::InsecureEndpoint(_))
    ));
    assert!(matches!(
        validate_update_endpoints(&[]),
        Err(ReleaseError::InsecureEndpoint(_))
    ));

    let temp = tempfile::tempdir().unwrap();
    let key_path = temp.path().join("test.key");
    let pub_path = temp.path().join("test.key.pub");
    let artifact_path = temp.path().join("installer.exe");
    let sig_path = temp.path().join("installer.exe.sig");
    let artifact = b"DesktopPokemon-fake-installer-payload-v0.2.0";
    fs::write(&artifact_path, artifact).unwrap();

    let tauri_bin =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../node_modules/.bin/tauri");
    let gen = Command::new(&tauri_bin)
        .args(["signer", "generate", "--ci", "-w"])
        .arg(&key_path)
        .output()
        .expect("run node_modules/.bin/tauri signer generate (run npm ci before cargo test)");
    assert!(
        gen.status.success(),
        "{}",
        String::from_utf8_lossy(&gen.stderr)
    );

    let key_text = fs::read_to_string(&key_path).unwrap();
    let pub_b64 = fs::read_to_string(&pub_path).unwrap();
    let sign = Command::new(&tauri_bin)
        .env("TAURI_SIGNING_PRIVATE_KEY", key_text.trim())
        .args(["signer", "sign", "-f"])
        .arg(&key_path)
        .arg("--app-version")
        .arg("0.2.0")
        .arg(&artifact_path)
        .output();
    let sign = match sign {
        Ok(out) if out.status.success() => out,
        _ => Command::new(&tauri_bin)
            .env("TAURI_SIGNING_PRIVATE_KEY", key_text.trim())
            .args(["signer", "sign"])
            .arg(&artifact_path)
            .output()
            .expect("run tauri signer sign"),
    };
    assert!(
        sign.status.success(),
        "{}",
        String::from_utf8_lossy(&sign.stderr)
    );
    let sig_b64 = fs::read_to_string(&sig_path).unwrap();
    let sig_decoded = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(sig_b64.trim())
            .unwrap(),
    )
    .unwrap();
    let has_version = sig_decoded.contains("version:");

    assert!(verify_update_signature(artifact, &sig_b64, &pub_b64, "0.2.0", has_version).is_ok());
    assert!(matches!(
        verify_update_signature(artifact, "", &pub_b64, "0.2.0", has_version),
        Err(ReleaseError::UnsignedUpdate)
    ));
    let mut tampered = artifact.to_vec();
    tampered[0] ^= 0x55;
    assert!(matches!(
        verify_update_signature(&tampered, &sig_b64, &pub_b64, "0.2.0", has_version),
        Err(ReleaseError::InvalidSignature(_))
    ));
    if has_version {
        assert!(matches!(
            verify_update_signature(artifact, &sig_b64, &pub_b64, "9.9.9", true),
            Err(ReleaseError::VersionMismatch { .. })
        ));
    }

    let other_key = temp.path().join("other.key");
    let other_pub = temp.path().join("other.key.pub");
    let gen2 = Command::new(&tauri_bin)
        .args(["signer", "generate", "--ci", "-w"])
        .arg(&other_key)
        .output()
        .unwrap();
    assert!(gen2.status.success());
    let wrong_pub_b64 = fs::read_to_string(&other_pub).unwrap();
    assert!(matches!(
        verify_update_signature(artifact, &sig_b64, &wrong_pub_b64, "0.2.0", false),
        Err(ReleaseError::InvalidSignature(_))
    ));
}

#[tokio::test]
async fn update_backup_two_failure_rollback_and_healthy_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let (ws, db) = open_workspace(&root);
    db.save_rule(&Rule {
        id: "water-pre".into(),
        rule_type: RuleType::DrinkWater,
        title: "更新前提醒".into(),
        description: None,
        schedule_json: json!({"minutes": 60}),
        verification_json: json!({}),
        intervention_mode: None,
        max_escalation_rung: 2,
        enabled: true,
        last_triggered_ms: None,
        next_due_ms: None,
        created_by: "user".into(),
        created_at_ms: 100,
        updated_at_ms: 100,
    })
    .unwrap();
    ws.prepare_update("0.4.0", "0.5.0").unwrap();

    // Mutate both DB and config as if the new version ran partially.
    db.delete_rule("water-pre").unwrap();
    ws.admin(Admin::SaveUpdates {
        updates: pet_agent::workspace::UpdateSettings { auto_check: false },
    })
    .await
    .unwrap();

    let first = record_startup_attempt(root.path()).unwrap().unwrap();
    assert_eq!(first.failed_starts, 1);
    assert!(!first.rollback_recommended);

    let second = record_startup_attempt(root.path()).unwrap().unwrap();
    assert_eq!(second.failed_starts, 2);
    assert!(second.rollback_recommended);
    assert!(!confirm_startup_healthy(root.path(), false).unwrap());

    ws.set_pending_update(Some(second));
    ws.maintain(Maintenance::RollbackUpdate).await.unwrap();

    let (ws_after, db_after) = open_workspace(&root);
    assert_eq!(db_after.rule("water-pre").unwrap().title, "更新前提醒");
    let settings = ws_after.admin(Admin::Settings).await.unwrap();
    assert_eq!(settings["updates"]["auto_check"], true);
    assert!(settings["pending_update"].is_null());

    ws_after.prepare_update("0.4.0", "0.4.1").unwrap();
    let one = record_startup_attempt(root.path()).unwrap().unwrap();
    assert_eq!(one.failed_starts, 1);
    assert!(confirm_startup_healthy(root.path(), false).unwrap());
    assert!(record_startup_attempt(root.path()).unwrap().is_none());
}

#[tokio::test]
async fn diagnostic_zip_redacts_secrets_contacts_and_user_paths() {
    let root = tempfile::tempdir().unwrap();
    let (ws, db) = open_workspace(&root);
    db.save_rule(&Rule {
        id: "private-rule".into(),
        rule_type: RuleType::CustomSchedule,
        title: "绝密提醒标题不应导出".into(),
        description: None,
        schedule_json: json!({"minutes": 60}),
        verification_json: json!({}),
        intervention_mode: None,
        max_escalation_rung: 1,
        enabled: true,
        last_triggered_ms: None,
        next_due_ms: None,
        created_by: "user".into(),
        created_at_ms: 10,
        updated_at_ms: 10,
    })
    .unwrap();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    append_redacted_log(
        root.path(),
        now_ms,
        "INFO",
        r"connected user=alice@example.com phone=13812345678 win=C:\Users\alice\secret unix=/home/alice/secret key=sk-secret123",
    )
    .unwrap();
    record_crash_log(
        root.path(),
        now_ms,
        r"panic sk-secret123 at C:\Users\alice\src\main.rs",
        Some("/home/alice/project/main.rs"),
        Some("mail alice@example.com tel 13812345678"),
    )
    .unwrap();
    fs::write(
        root.path().join("logs/app-2099-01-01.log"),
        r"raw sk-secret123 alice@example.com 13812345678 C:\Users\alice\x /home/alice/y",
    )
    .unwrap();

    let (filename, bytes) = ws
        .export_diagnostic_zip(Some(json!({"fps": 30.0, "draw_calls": 4})), Some("159.0"))
        .unwrap();
    assert!(filename.ends_with(".zip"));
    assert!(root.path().join("diagnostics").join(&filename).is_file());

    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut seen_summary = false;
    let mut seen_log = false;
    let mut seen_crash = false;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        if name == "summary.json" {
            validate_diagnostic_bundle_clean(&text)
                .unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
        } else {
            validate_diagnostic_text_clean(&text).unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
        }
        for forbidden in [
            "绝密提醒标题不应导出",
            "sk-secret123",
            "alice@example.com",
            "13812345678",
            "alice",
            r"Users\",
            "/home/",
        ] {
            assert!(
                !text.contains(forbidden),
                "{forbidden} leaked in {name}: {text}"
            );
        }
        if name == "summary.json" {
            seen_summary = true;
        } else if name.starts_with("logs/") {
            seen_log = true;
        } else if name.starts_with("crashes/") {
            seen_crash = true;
        }
    }
    assert!(seen_summary && seen_log && seen_crash);
}

#[tokio::test]
async fn shortcuts_and_stage_settings_persist_and_reject_invalid_hotkeys() {
    let root = tempfile::tempdir().unwrap();
    let (ws, _) = open_workspace(&root);
    let initial = ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(initial["shortcuts"]["spotlight"], "Alt+Space");
    assert_eq!(initial["stage"]["auto_hide_on_fullscreen"], true);

    assert!(ws.set_spotlight_hotkey("Space").is_err());
    assert!(ws.set_spotlight_hotkey("Alt+Escape").is_err());
    assert!(ws.set_spotlight_hotkey("Ctrl+Alt+Delete").is_err());
    assert_eq!(ws.spotlight_hotkey(), "Alt+Space");

    let canonical = ws.set_spotlight_hotkey("shift+control+k").unwrap();
    assert_eq!(canonical, "Ctrl+Shift+K");
    ws.admin(Admin::SaveStage {
        stage: pet_agent::workspace::StagePatch {
            auto_hide_on_fullscreen: Some(false),
            ..Default::default()
        },
    })
    .await
    .unwrap();

    let (ws_reloaded, _) = open_workspace(&root);
    assert_eq!(ws_reloaded.spotlight_hotkey(), "Ctrl+Shift+K");
    assert!(!ws_reloaded.auto_hide_on_fullscreen());
    let reloaded = ws_reloaded.admin(Admin::Settings).await.unwrap();
    assert_eq!(reloaded["shortcuts"]["spotlight"], "Ctrl+Shift+K");
    assert_eq!(reloaded["stage"]["auto_hide_on_fullscreen"], false);
}

#[tokio::test]
async fn v2_migration_preserves_preferences_and_merges_stage_edits() {
    use pet_agent::workspace::StagePatch;
    use pet_platform::StageAnchor;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("config/app.json");
    drop(open_workspace(&root));
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    old["config_version"] = json!(2);
    old["stage"] = json!({"auto_hide_on_fullscreen":false});
    old["updates"] = json!({"auto_check":false});
    old.as_object_mut().unwrap().remove("stage_anchor");
    let backup = serde_json::to_vec(&old).unwrap();
    fs::write(&path, &backup).unwrap();

    let (ws, _) = open_workspace(&root);
    assert_eq!(
        fs::read(path.with_extension("json.v2.bak")).unwrap(),
        backup
    );
    let loaded = ws.admin(Admin::Settings).await.unwrap();
    assert_eq!(loaded["config_version"], 4);
    assert_eq!(loaded["updates"]["auto_check"], false);
    assert_eq!(loaded["config_warning"], false);
    assert!(!ws.auto_hide_on_fullscreen());
    assert_eq!(ws.stage_settings().scale_percent, 100);
    assert!(!ws.stage_settings().click_through);
    let anchor = StageAnchor {
        monitor_id: r"\\.\DISPLAY2".into(),
        x: 190_000,
        y: 1_000_000,
    };
    ws.remember_stage(Some(anchor.clone())).unwrap();
    let edit: Admin = serde_json::from_value(json!({"op":"save_stage","stage":{"scale_percent":140,"opacity_percent":55,"click_through":true}})).unwrap();
    ws.admin(edit).await.unwrap();
    let edit = StagePatch {
        lock_position: Some(true),
        ..Default::default()
    };
    let saved = ws.save_stage(edit).unwrap();
    assert!(saved.lock_position && saved.click_through && saved.snap_to_edges);
    assert_eq!((saved.scale_percent, saved.opacity_percent), (140, 55));
    assert!(!saved.auto_hide_on_fullscreen);
    let before = fs::read(&path).unwrap();
    for edit in [
        StagePatch {
            scale_percent: Some(151),
            ..Default::default()
        },
        StagePatch {
            scale_percent: Some(74),
            ..Default::default()
        },
        StagePatch {
            opacity_percent: Some(0),
            ..Default::default()
        },
        StagePatch {
            opacity_percent: Some(101),
            ..Default::default()
        },
    ] {
        assert!(ws.save_stage(edit).is_err());
    }
    assert!(ws
        .remember_stage(Some(StageAnchor {
            x: 1_000_001,
            ..anchor.clone()
        }))
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    let (reloaded, _) = open_workspace(&root);
    assert_eq!(reloaded.stage_anchor(), Some(anchor));
    assert_eq!(reloaded.stage_settings(), saved);
    reloaded.remember_stage(None).unwrap();
    assert_eq!(open_workspace(&root).0.stage_anchor(), None);
}

#[tokio::test]
async fn update_checks_survive_restart_honor_opt_out_and_require_the_reviewed_version() {
    use pet_agent::workspace::{UpdateReminder, UpdateSettings};
    let root = tempfile::tempdir().unwrap();
    let (ws, _) = open_workspace(&root);
    let at = 1_800_000_000_000;
    let day = 86_400_000;
    ws.set_focus(true);
    assert!(!ws.begin_update_check(true, at).unwrap());
    ws.set_focus(false);
    assert!(ws.begin_update_check(true, at).unwrap());
    assert!(!ws.begin_update_check(true, at + 1).unwrap());
    assert!(ws.authorize_install("1.0.0").is_err());
    drop(ws);
    let (ws, _) = open_workspace(&root);
    assert!(!ws.begin_update_check(true, at + day - 1).unwrap());
    assert!(ws.begin_update_check(true, at + day).unwrap());
    ws.finish_update_check(Some("1.0.0"), Some("新版本"))
        .unwrap();
    assert!(ws.authorize_install("1.0.1").is_err());
    ws.authorize_install("1.0.0").unwrap();
    for action in [
        UpdateReminder::Later,
        UpdateReminder::Resume,
        UpdateReminder::Skip,
    ] {
        ws.admin(Admin::SetUpdateReminder {
            version: "1.0.0".into(),
            action,
        })
        .await
        .unwrap();
        let data = ws.admin(Admin::Settings).await.unwrap();
        assert_eq!(
            data["update_status"]["notify"],
            matches!(action, UpdateReminder::Resume)
        );
    }
    ws.admin(Admin::SaveUpdates {
        updates: UpdateSettings { auto_check: false },
    })
    .await
    .unwrap();
    let (ws, _) = open_workspace(&root);
    assert!(!ws.begin_update_check(true, at + 2 * day).unwrap());
    assert!(ws.begin_update_check(false, at + day + 2).unwrap());
    ws.finish_update_check(Some("1.0.0"), None).unwrap();
    assert_eq!(
        ws.admin(Admin::Settings).await.unwrap()["update_status"]["skipped"],
        true
    );
    assert!(ws.begin_update_check(false, at + day + 3).unwrap());
    ws.finish_update_check(Some("1.0.1"), Some("下一版"))
        .unwrap();
    let status = &ws.admin(Admin::Settings).await.unwrap()["update_status"];
    assert_eq!(status["notify"], true);
    assert_eq!(status["notes"], "下一版");
    assert!(ws
        .admin(Admin::SetUpdateReminder {
            version: "1.0.0".into(),
            action: UpdateReminder::Skip
        })
        .await
        .is_err());
    ws.finish_update_check(None, None).unwrap();
    assert!(ws.authorize_install("1.0.1").is_err());
}

#[tokio::test]
async fn failed_installer_keeps_backups_and_allows_retry_only_for_its_own_marker() {
    let root = tempfile::tempdir().unwrap();
    let (ws, _) = open_workspace(&root);
    ws.begin_update_check(false, 1_800_000_000_000).unwrap();
    ws.finish_update_check(Some("0.3.1"), Some("修复更新"))
        .unwrap();
    let marker = ws.prepare_update("0.3.0", "0.3.1").unwrap();
    assert!(ws.authorize_install("0.3.1").is_err());
    assert!(ws.installer_failed("0.3.2").is_err());
    assert!(ws.pending_update().is_some());
    ws.installer_failed("0.3.1").unwrap();
    assert!(root.path().join("backups").join(marker.db_backup).is_file());
    assert!(pet_agent::release::read_pending_marker(root.path())
        .unwrap()
        .is_none());
    ws.authorize_install("0.3.1").unwrap();
    ws.prepare_update("0.3.0", "0.3.1").unwrap();
    record_startup_attempt(root.path()).unwrap();
    assert!(ws.installer_failed("0.3.1").is_err());
    assert!(pet_agent::release::read_pending_marker(root.path())
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn background_preferences_never_overwrite_broken_config_or_reenable_network() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("config/app.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let broken = br#"{"config_version":4,"stage":{"scale_percent":300}}"#;
    fs::write(&path, broken).unwrap();
    let (ws, _) = open_workspace(&root);
    assert!(ws.admin(Admin::Settings).await.unwrap()["config_warning"]
        .as_bool()
        .unwrap());
    assert!(!ws.begin_update_check(true, 1_800_000_000_000).unwrap());
    assert!(ws.remember_stage(None).is_err());
    assert_eq!(fs::read(path).unwrap(), broken);
}
