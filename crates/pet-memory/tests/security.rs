use pet_core::RiskLevel;
use pet_memory::{CallStatus, MemoryDb, PruneReport};
use pet_security::*;
use rusqlite::{params, Connection};

type Test = Result<(), Box<dyn std::error::Error>>;
const DAY: i64 = 86_400_000;

#[test]
fn persistent_authority_and_revocation() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let mut grant = PermissionGrantRecord {
        id: "g' OR 1=1 --".into(),
        scope_type: GrantScope::PaidFallbackOptIn,
        scope_pattern: "provider".into(),
        risk_level: RiskLevel::L2,
        decision: GrantDecision::Allow,
        note: Some("sk-sensitive".into()),
        created_at_ms: 1,
        expires_at_ms: Some(5),
    };
    MemoryDb::open(&path)?.save_grant(&grant)?;
    let db = MemoryDb::open(&path)?;
    grant.note = Some("[REDACTED_SECRET]".into());
    assert_eq!(db.active_grants(1)?, [grant.clone()]);
    assert!(db.active_grants(0)?.is_empty());
    assert!(db.active_grants(5)?.is_empty());
    let gateway = PermissionGateway::new(&db);
    assert!(gateway.has_paid_opt_in("provider", 4)?);
    grant.decision = GrantDecision::Deny;
    db.save_grant(&grant)?;
    assert!(!gateway.has_paid_opt_in("provider", 4)?);
    assert!(!db.revoke_grant("g")?);
    assert!(db.revoke_grant(&grant.id)?);
    grant.scope_type = GrantScope::LockScreenOptIn;
    grant.scope_pattern = LOCK_SCREEN.into();
    grant.risk_level = RiskLevel::L1OptIn;
    grant.expires_at_ms = None;
    db.save_grant(&grant)?;
    assert_eq!(db.active_grants(100)?, [grant]);
    Ok(())
}

#[test]
fn prune_only_finished_and_expired_records_and_export_core_redacted() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let db = MemoryDb::open(&path)?;
    let conn = Connection::open(&path)?;
    conn.execute_batch("INSERT INTO pets(pet_id,display_name,render_mode,pack_path,soul_path,soul_sha256,created_at_ms,updated_at_ms)
        VALUES('p','pet','procedural','pack','','',0,0);
        INSERT INTO conversations(id,pet_id,channel,started_at_ms,updated_at_ms) VALUES('c','p','bubble',0,0);
        INSERT INTO tasks(id,origin,goal,status,created_at_ms,updated_at_ms) VALUES('t','user_prompt','goal','running',0,0);
        INSERT INTO task_runs(id,task_id,status,started_at_ms) VALUES('r','t','running',0);
        INSERT INTO audit_events(id,category,severity,actor,summary_redacted,metadata_json,created_at_ms)
        VALUES('a1','reminder','info','system','secret sk-hidden','{}',10);")?;
    for (key, end) in [("past", Some(1)), ("edge", Some(10 * DAY)), ("open", None)] {
        conn.execute("INSERT INTO presence_sessions(id,state,confidence,evidence_json,started_at_ms,ended_at_ms)
            VALUES(?1,'Unknown',0,'{}',0,?2)",params![key,end])?;
    }
    for (key, end, status) in [
        ("past", Some(1), "succeeded"),
        ("edge", Some(10 * DAY), "failed"),
        ("live", Some(1), "running"),
        ("open", None, "running"),
    ] {
        conn.execute("INSERT INTO tool_calls(id,task_run_id,step_id,tool_id,risk_level,args_redacted_json,permission_decision,status,started_at_ms,finished_at_ms)
            VALUES(?1,'r','s','query','L0','{}','allowed',?2,0,?3)",params![key,status,end])?;
    }
    for (key, created) in [("past", 1), ("edge", 70 * DAY)] {
        conn.execute(
            "INSERT INTO messages(id,conversation_id,role,content_redacted,created_at_ms)
            VALUES(?1,'c','user',?1,?2)",
            params![key, created],
        )?;
    }
    let policy = RetentionPolicy::new(90, 90, 30)?;
    assert_eq!(
        db.prune_expired_telemetry(&policy, 100 * DAY)?,
        PruneReport {
            presence_sessions: 1,
            tool_calls: 1,
            messages: 1
        }
    );
    assert_eq!(
        db.prune_expired_telemetry(&policy, 100 * DAY)?,
        PruneReport::default()
    );
    assert!(
        db.message("past").is_err()
            && db.presence_session("past").is_err()
            && db.tool_call("past").is_err()
    );
    assert_eq!(db.tool_call("live")?.status, CallStatus::Running);
    assert!(db.presence_session("open")?.ended_at_ms.is_none());
    assert_eq!(db.message("edge")?.content_redacted, "edge");
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH ?1",
            ["past"],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    let export = db.export_core_data()?;
    assert!(export.contains("[REDACTED_SECRET]"));
    assert!(!export.contains("sk-hidden"));
    validate_export_bundle_clean(&export)?;
    Ok(())
}
