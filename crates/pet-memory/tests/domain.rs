use pet_core::{InterventionMode, PresenceState, RiskLevel, RouteTier, VerificationClass};
use pet_memory::*;
use serde_json::json;

type Test = Result<(), Box<dyn std::error::Error>>;

fn pet() -> Pet {
    Pet {
        pet_id: "pikachu".into(),
        display_name: "皮卡丘".into(),
        render_mode: RenderMode::Procedural,
        pack_path: LocalPath(r"C:\Users\Me\pack".into()),
        soul_path: LocalPath(String::new()),
        soul_sha256: String::new(),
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
    assert_eq!(db.message("m")?.content_redacted, "这是新消息");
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
fn opens_existing_v040_database_and_preserves_all_core_and_legacy_tables() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    // Build a realistic v0.4.0 DB containing legacy AI/skills/budget rows alongside core tables.
    let conn = rusqlite::Connection::open(&path)?;
    let init_sql = include_str!("../../../migrations/0001_init.sql");
    conn.execute_batch(init_sql)?;
    use sha2::{Digest, Sha256};
    let checksum = hex::encode(Sha256::digest(init_sql.replace("\r\n", "\n")));
    conn.execute(
        "INSERT INTO schema_migrations(version,name,checksum_sha256,applied_at_ms) VALUES(1,'0001_init.sql',?1,100)",
        [checksum],
    )?;
    conn.execute_batch(
        "INSERT INTO pets(pet_id,display_name,render_mode,pack_path,soul_path,soul_sha256,is_active,slot_index,enabled,created_at_ms,updated_at_ms)
           VALUES('pikachu','皮卡丘','procedural','builtin:pikachu','assets-builtin/souls/pikachu/soul.md','abc',1,0,1,10,10);
         INSERT INTO pet_state(pet_id,valence,arousal,primary_emotion,energy,bond_score,compliance_streak,cheat_count_7d,cooldowns_json,updated_at_ms)
           VALUES('pikachu',0.6,0.5,'happy',90.0,320.0,5,0,'{}',200);
         INSERT INTO memories(id,scope,pet_id,category,content,source_type,dedup_hash,created_at_ms,updated_at_ms)
           VALUES('m1','shared_user',NULL,'preference','喜欢温水','user_explicit','deadbeef',10,10);
         INSERT INTO skills_registry(skill_id,source,path,version,content_sha256,enabled,trust_level,declared_perms_json,updated_at_ms)
           VALUES('eye-care','builtin','x','1.0.0','sha',1,'trusted','[]',10);
         INSERT INTO provider_usage_ledger(id,provider_id,billing_source,route_tier,input_tokens,output_tokens,estimated_cost_usd,day_bucket,month_bucket,status,created_at_ms)
           VALUES('u1','openai','api_pay_as_you_go','fast_banter',10,20,0.01,'2027-01-01','2027-01','ok',10);
         INSERT INTO rules(id,rule_type,title,schedule_json,verification_json,enabled,created_at_ms,updated_at_ms)
           VALUES('water','drink_water','喝杯水吧','{\"minutes\":45,\"work_schedule\":{\"days\":[1,2,3,4,5],\"windows\":[{\"start_minute\":540,\"end_minute\":1080}]}}','{}',1,10,10);
         INSERT INTO tasks(id,origin,rule_id,pet_id,goal,status,verification_class,created_at_ms,updated_at_ms)
           VALUES('t1','rule_trigger','water','pikachu','喝杯水吧','completed','user_confirmed',1000,2000);
         INSERT INTO task_runs(id,task_id,status,verification_class,started_at_ms,finished_at_ms)
           VALUES('r1','t1','completed','user_confirmed',1000,2000);
         INSERT INTO presence_sessions(id,state,confidence,evidence_json,started_at_ms,ended_at_ms)
           VALUES('p1','Present',0.95,'{\"idle_ms\":100}',1000,NULL);
         INSERT INTO intervention_snapshots(id,task_run_id,action_type,before_state_json,restored,created_at_ms)
           VALUES('s1','r1','volume_adjust','{\"master_scalar\":0.8,\"muted\":false}',0,1000);
         INSERT INTO audit_events(id,category,severity,actor,summary_redacted,metadata_json,created_at_ms)
           VALUES('a1','reminder','info','system','legacy event','{}',1000);
         INSERT INTO permission_grants(id,scope_type,scope_pattern,risk_level,decision,created_at_ms)
           VALUES('g1','lock_screen_opt_in','system.lock_screen','L1_OPT_IN','allow',10);",
    )?;
    drop(conn);

    let db = MemoryDb::open(&path)?;
    assert_eq!(db.active_pet()?.pet_id, "pikachu");
    assert_eq!(db.pet_state("pikachu")?.bond_score, 320.0);
    assert_eq!(db.list_rules(true)?.len(), 1);
    assert_eq!(db.rule("water")?.schedule_json["minutes"], 45);
    assert_eq!(db.today_reminder_stats(0)?[0].user_confirmed, 1);
    assert_eq!(db.presence_session("p1")?.state, PresenceState::Present);
    assert_eq!(db.pending_snapshots()?.len(), 1);
    assert_eq!(db.recent_audit_events("reminder", 10)?.len(), 1);
    assert_eq!(
        pet_security::PermissionGrantStore::active_grants(&db, 100)?.len(),
        1
    );
    let exported = db.export_core_data()?;
    let parsed: serde_json::Value = serde_json::from_str(&exported)?;
    assert_eq!(parsed["rules"][0]["id"], "water");
    assert_eq!(parsed["pet_states"][0]["pet_id"], "pikachu");
    assert_eq!(parsed["presence_sessions"][0]["id"], "p1");
    assert_eq!(parsed["task_runs"][0]["id"], "r1");
    assert_eq!(parsed["audit_events"][0]["id"], "a1");
    drop(db);

    // Verify legacy tables were NOT dropped or altered.
    let verify = rusqlite::Connection::open(&path)?;
    for (table, expected) in [
        ("memories", 1_i64),
        ("skills_registry", 1_i64),
        ("provider_usage_ledger", 1_i64),
    ] {
        let count: i64 =
            verify.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(count, expected, "legacy table {table} must stay intact");
    }
    Ok(())
}
