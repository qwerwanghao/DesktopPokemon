use pet_core::{InterventionMode, PresenceState, RiskLevel, RouteTier, VerificationClass};
use pet_memory::{soul::*, *};
use serde_json::json;
use std::{
    fs,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

type Test = Result<(), Box<dyn std::error::Error>>;
fn pet() -> Pet {
    Pet {
        pet_id: "pikachu".into(),
        display_name: "皮卡丘".into(),
        render_mode: RenderMode::Procedural,
        pack_path: LocalPath(r"C:\Users\Me\pack".into()),
        soul_path: LocalPath("soul.md".into()),
        soul_sha256: "old".into(),
        is_active: true,
        slot_index: 0,
        enabled: true,
        created_at_ms: 1,
        updated_at_ms: 1,
    }
}

#[test]
fn typed_repositories_constraints_and_redaction() -> Test {
    let dir = tempfile::tempdir()?;
    let db = MemoryDb::open(dir.path().join("db"))?;
    db.save_pet(&pet())?;
    assert_eq!(db.pet("pikachu")?, pet());
    let mut state = PetState {
        pet_id: "pikachu".into(),
        valence: 0.35,
        arousal: 0.45,
        primary_emotion: "content".into(),
        energy: 80.,
        bond_score: 100.,
        curiosity: 50.,
        boredom: 15.,
        attention: 60.,
        compliance_streak: 1,
        cheat_count_7d: 2,
        cooldowns_json: json!({}),
        last_interaction_ms: None,
        updated_at_ms: 1,
    };
    db.save_pet_state(&state)?;
    state.energy = 20.;
    db.save_pet_state(&state)?;
    assert_eq!(db.pet_state("pikachu")?, state);
    let mut data = MemoryInput::new(Category::Impression, "印象很好");
    data.pet_id = Some("pikachu".into());
    db.remember(data, Source::UserExplicit, None, 0)?;
    assert!(db
        .memory_search("印象", Visibility::NormalOnly, Some("gengar"), 10)?
        .is_empty());
    assert_eq!(
        db.memory_search("印象很好", Visibility::NormalOnly, Some("pikachu"), 10)?
            .len(),
        1
    );
    let mut conv = Conversation {
        id: "c".into(),
        pet_id: "unknown".into(),
        title: None,
        channel: Channel::VoicePtt,
        started_at_ms: 1,
        updated_at_ms: 1,
    };
    assert!(db.save_conversation(&conv).is_err());
    conv.pet_id = "pikachu".into();
    db.save_conversation(&conv)?;
    assert_eq!(db.conversation("c")?, conv);
    let mut message = Message {
        id: "m".into(),
        conversation_id: "c".into(),
        role: Role::User,
        content_redacted: "提醒喝水 sk-abc".into(),
        route_tier: Some(RouteTier::FastBanter),
        provider_id: None,
        token_input: 10,
        token_output: 1,
        is_offline_fallback: false,
        created_at_ms: 1,
    };
    db.save_message(&message)?;
    assert_eq!(
        db.message("m")?.content_redacted,
        "提醒喝水 [REDACTED_SECRET]"
    );
    message.content_redacted = "这是新消息".into();
    db.save_message(&message)?;
    assert!(db
        .execute_readonly_sql(
            "SELECT content_redacted FROM messages_fts WHERE messages_fts MATCH '提醒喝水'",
            SandboxCallerScope::RemoteLlm
        )?
        .rows
        .is_empty());
    let rule = Rule {
        id: "r".into(),
        rule_type: RuleType::DrinkWater,
        title: "喝水".into(),
        description: None,
        schedule_json: json!({"minutes":30}),
        verification_json: json!({"confirm":true}),
        intervention_mode: Some(InterventionMode::Gentle),
        max_escalation_rung: 2,
        enabled: true,
        last_triggered_ms: None,
        next_due_ms: None,
        created_by: "user".into(),
        created_at_ms: 1,
        updated_at_ms: 1,
    };
    db.save_rule(&rule)?;
    assert_eq!(db.rule("r")?, rule);
    let task = Task {
        id: "task-1".into(),
        idempotency_key: Some("once".into()),
        origin: Origin::RuleTrigger,
        rule_id: Some("r".into()),
        pet_id: Some("pikachu".into()),
        goal: "'; DROP TABLE rules; --".into(),
        status: TaskStatus::Verifying,
        verification_class: None,
        created_at_ms: 0,
        updated_at_ms: 1,
    };
    db.save_task(&task)?;
    assert_eq!(db.recent_tasks(10)?, vec![task.clone()]);
    let run = TaskRun {
        id: "run".into(),
        task_id: task.id,
        attempt_no: 1,
        plan_json: Some(json!({})),
        status: RunStatus::Verifying,
        verification_class: Some(VerificationClass::Unverifiable),
        verification_detail: None,
        escalation_rung: 0,
        error_code: None,
        error_message: None,
        started_at_ms: 1,
        finished_at_ms: None,
    };
    db.save_task_run(&run)?;
    assert_eq!(db.task_run("run")?, run);
    let call = ToolCall {
        id: "call".into(),
        task_run_id: "run".into(),
        step_id: "step".into(),
        idempotency_key: None,
        tool_id: "drink".into(),
        risk_level: RiskLevel::L1OptIn,
        args_redacted_json: json!({"password":"raw","nested":["Bearer secret",r"C:\Users\原名\file"]}),
        permission_decision: Decision::Denied,
        status: CallStatus::Skipped,
        output_summary_json: Some(json!({"url":"?token=abc"})),
        verified: false,
        verification_class: Some(VerificationClass::Skipped),
        verification_note: None,
        duration_ms: None,
        error_code: None,
        started_at_ms: 1,
        finished_at_ms: None,
    };
    db.save_tool_call(&call)?;
    let read = db.tool_call("call")?;
    assert_eq!(
        read.args_redacted_json,
        json!({"password":"[REDACTED]","nested":["[REDACTED_SECRET]",r"C:\Users\<USER>\file"]})
    );
    assert_eq!(
        read.output_summary_json,
        Some(json!({"url":"?token=[REDACTED]"}))
    );
    let res=db.execute_readonly_sql("SELECT r.title,t.goal,c.status FROM rules r JOIN tasks t ON r.id=t.rule_id JOIN task_runs u ON u.task_id=t.id JOIN tool_calls c ON c.task_run_id=u.id",SandboxCallerScope::RemoteLlm)?;
    assert_eq!(res.rows[0][2], "skipped");
    let session = PresenceSession {
        id: "s".into(),
        state: PresenceState::Unknown,
        confidence: 0.2,
        evidence_json: json!({"idle_ms":20}),
        started_at_ms: 1,
        ended_at_ms: None,
    };
    db.save_presence_session(&session)?;
    assert_eq!(db.presence_session("s")?, session);
    let snap = InterventionSnapshot {
        id: "i".into(),
        task_run_id: Some("run".into()),
        action_type: ActionType::VolumeAdjust,
        before_state_json: json!({"volume":50}),
        restored: false,
        restored_at_ms: None,
        restore_reason: None,
        created_at_ms: 1,
    };
    db.save_snapshot(&snap)?;
    assert_eq!(db.pending_snapshots()?, vec![snap]);
    let audit = AuditEvent {
        id: "a".into(),
        category: "privacy".into(),
        severity: Severity::Warn,
        actor: "user".into(),
        summary_redacted: "ghp_test".into(),
        metadata_json: json!({}),
        created_at_ms: 1,
    };
    db.append_audit_event(&audit)?;
    assert_eq!(db.audit_event("a")?.summary_redacted, "[REDACTED_SECRET]");
    assert!(db.append_audit_event(&audit).is_err());
    Ok(())
}

#[test]
fn soul_schema_and_dialogue() -> Test {
    for (id, text) in [("pikachu", PIKACHU), ("gengar", GENGAR)] {
        let soul = Soul::parse(text.as_bytes())?;
        assert_eq!(soul.meta.pet_id, id);
        assert_eq!(soul.soul_sha256.len(), 64);
        assert_eq!(soul.dialogue.len(), 5);
        assert!(soul.dialogue.values().all(|v| v.len() >= 3));
        for invalid in [
            text.replace("3200", "6001"),
            text.replace("## 行为边界", "## other"),
            text.replace("### welcome_back", "### other"),
            text.replace("soul_version: 1", "soul_version: 0"),
            text.replace("3200", "10"),
            text.replace("species:", "extra:"),
        ] {
            assert!(Soul::parse(invalid.as_bytes()).is_err());
        }
    }
    assert!(Soul::parse(&[255, 0]).is_err());
    Ok(())
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while !condition() {
        assert!(Instant::now() < deadline, "watcher timeout");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn live_reload_keeps_last_valid_snapshot_and_hash() -> Test {
    let dir = tempfile::tempdir()?;
    let db = Arc::new(MemoryDb::open(dir.path().join("db"))?);
    db.save_pet(&pet())?;
    let path = dir.path().join("人格.md");
    fs::write(&path, PIKACHU)?;
    let store = SoulStore::watch(&path, Some(db.clone()))?;
    let original = store.status().snapshot.soul_sha256.clone();
    assert_eq!(db.pet("pikachu")?.soul_sha256, original);
    fs::write(&path, PIKACHU.replace("元气", "闪亮"))?;
    wait_for(|| store.status().snapshot.soul_sha256 != original);
    let good = store.status().snapshot;
    assert!(good.prompt.contains("闪亮"));
    assert_eq!(db.pet("pikachu")?.soul_sha256, good.soul_sha256);
    fs::write(&path, PIKACHU.replace("soul_version: 1", "soul_version: ["))?;
    wait_for(|| store.status().error.is_some());
    assert!(Arc::ptr_eq(&good, &store.status().snapshot));
    assert_eq!(db.pet("pikachu")?.soul_sha256, good.soul_sha256);
    let yaml_error = store.status().error;
    fs::write(&path, "x".repeat(65537))?;
    wait_for(|| store.status().error != yaml_error);
    assert!(store.status().error.is_some());
    assert!(Arc::ptr_eq(&good, &store.status().snapshot));
    fs::write(&path, PIKACHU)?;
    wait_for(|| store.status().error.is_none());
    assert_eq!(store.status().snapshot.soul_sha256, original);
    Ok(())
}
