use pet_core::{BillingSource, RiskLevel, RouteTier};
use pet_memory::{
    CallStatus, Category, MemoryDb, MemoryInput, PortableFormat, PruneReport, Source, Visibility,
};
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
fn utc_buckets_and_sliding_counts_match_memory() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let db = MemoryDb::open(&path)?;
    let mem = InMemoryUsageLedgerStore::default();
    let feb = 31 * DAY;
    for (i, offset) in [-DAY, -3_600_000, -60_000, -59_999, 0, 1, DAY]
        .into_iter()
        .enumerate()
    {
        let r = UsageRecord {
            id: i.to_string(),
            provider_id: if i == 5 { "b" } else { "a" }.into(),
            billing_source: BillingSource::SubscriptionCli,
            route_tier: RouteTier::FastBanter,
            input_tokens: 5,
            output_tokens: 3,
            estimated_cost_usd: 0.25,
            status: if i == 3 {
                UsageStatus::Error
            } else {
                UsageStatus::Ok
            },
            created_at_ms: feb + offset,
        };
        db.append_usage(&r)?;
        mem.append_usage(&r)?;
        assert_eq!(db.usage_record(&r.id)?.as_ref(), Some(&r));
        assert!(db.append_usage(&r).is_err());
    }
    let conn = Connection::open(&path)?;
    let buckets: (String, String) = conn.query_row(
        "SELECT day_bucket,month_bucket FROM provider_usage_ledger WHERE id=?1",
        ["4"],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert_eq!(buckets, ("1970-02-01".into(), "1970-02".into()));
    let expected = UsageTotals {
        daily_tokens: 8,
        monthly_tokens: 8,
        daily_usd: 0.25,
        monthly_usd: 0.25,
        rpm: 2,
        rph: 3,
    };
    assert_eq!(db.usage_totals(None, feb)?, expected);
    for time in [feb - 1, feb, feb + 1, feb + DAY] {
        for provider in [None, Some("a"), Some("b"), Some("absent")] {
            assert_eq!(
                db.usage_totals(provider, time)?,
                mem.usage_totals(provider, time)?
            );
        }
    }
    let ledger = BudgetLedger::new(
        &db,
        BudgetLimits {
            daily_tokens: Some(8),
            ..Default::default()
        },
    );
    let mut attempt = db.usage_record("4")?.unwrap();
    attempt.id = "blocked".into();
    assert_eq!(
        ledger.preflight(&attempt)?,
        BudgetCheckResult::Blocked100Pct
    );
    assert_eq!(
        db.usage_record("blocked")?.unwrap().status,
        UsageStatus::BudgetBlocked
    );
    assert_eq!(db.usage_totals(None, feb)?, expected);
    Ok(())
}

#[test]
fn prune_only_finished_and_expired_records() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let soul = dir.path().join("soul.md");
    std::fs::write(&soul, "preserve")?;
    let db = MemoryDb::open(&path)?;
    let id = db.remember(
        MemoryInput::new(Category::Impression, "pinned sk-hidden"),
        Source::UserExplicit,
        None,
        0,
    )?;
    db.set_pinned(&id, true, 1)?;
    let conn = Connection::open(&path)?;
    conn.execute_batch("INSERT INTO pets(pet_id,display_name,render_mode,pack_path,soul_path,soul_sha256,created_at_ms,updated_at_ms)
        VALUES('p','pet','procedural','pack','soul.md','sha',0,0);
        INSERT INTO conversations(id,pet_id,channel,started_at_ms,updated_at_ms) VALUES('c','p','bubble',0,0);
        INSERT INTO tasks(id,origin,goal,status,created_at_ms,updated_at_ms) VALUES('t','user_prompt','goal','running',0,0);
        INSERT INTO task_runs(id,task_id,status,started_at_ms) VALUES('r','t','running',0);")?;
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
    assert!(db.memory(&id)?.data.pinned);
    assert_eq!(std::fs::read_to_string(&soul)?, "preserve");
    for format in [PortableFormat::Json, PortableFormat::JsonLines] {
        let export = db.export_memories(format, Visibility::NormalOnly)?;
        assert!(export.contains("[REDACTED_SECRET]"));
        validate_export_bundle_clean(&export)?;
    }
    Ok(())
}
