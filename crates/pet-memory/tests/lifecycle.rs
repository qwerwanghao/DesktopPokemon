use pet_memory::{Source::*, Visibility::*, *};
use rusqlite::Connection;
type Test = Result<(), Box<dyn std::error::Error>>;
const DAY: i64 = 86400000;
fn note(s: &str) -> MemoryInput {
    MemoryInput::new(Category::Habit, s)
}

#[test]
fn provenance_dedup_correction_conflict_merge() -> Test {
    let dir = tempfile::tempdir()?;
    let db = MemoryDb::open(dir.path().join("db"))?;
    for (src, confidence) in [
        (UserCorrection, 1.),
        (UserExplicit, 0.95),
        (TaskAudit, 0.90),
        (PresenceInferred, 0.85),
        (ChatExtract, 0.65),
        (ManualImport, 0.7),
    ] {
        let id = db.remember(note(&format!("{src:?}")), src, Some("ref"), 0)?;
        let m = db.memory(&id)?;
        assert_eq!(m.source_ref.as_deref(), Some("ref"));
        assert_eq!(m.confidence, confidence);
        assert_eq!(m.dedup_hash.len(), 32);
        assert_eq!(uuid::Uuid::parse_str(&m.id)?.get_version_num(), 7);
    }
    let presence = db.remember_presence(note("可能离席"), "session", 0.2, 1)?;
    assert_eq!(db.memory(&presence)?.confidence, 0.2);
    let id = db.remember(note("喝水 Tea！"), ChatExtract, None, 1)?;
    assert_eq!(db.remember(note("喝 水，tea"), UserExplicit, None, 2)?, id);
    let m = db.memory(&id)?;
    assert_eq!(
        (m.access_count, m.updated_at_ms, m.confidence),
        (1, 2, 0.95)
    );
    let fact = |text| {
        let mut d = note(text);
        d.subject_key = Some("Water.Goal".into());
        d
    };
    let a = db.remember(fact("1升"), ChatExtract, None, 1)?;
    let b = db.remember(fact("2升"), TaskAudit, None, 2)?;
    assert_eq!(db.memory(&a)?.status, Status::Archived);
    assert_eq!(db.memory(&a)?.conflict_status, Conflict::Superseded);
    assert_eq!(db.memory(&b)?.supersedes_id.as_ref(), Some(&a));
    let c = db.remember(fact("3升"), ChatExtract, None, 3)?;
    for key in [&b, &c] {
        assert_eq!(db.memory(key)?.conflict_status, Conflict::Unresolved);
    }
    db.resolve_conflict(&b, 4)?;
    assert_eq!(db.memory(&b)?.conflict_status, Conflict::ResolvedByUser);
    assert_eq!(db.memory(&c)?.status, Status::Archived);
    let d = db.correct_memory(&b, "4升", 5)?;
    let m = db.memory(&d)?;
    assert!(m.user_corrected);
    assert_eq!(
        (m.source_type, m.confidence, m.supersedes_id),
        (UserCorrection, 1., Some(b))
    );
    db.merge_memories(&id, &presence, 6)?;
    db.merge_memories(&presence, &d, 7)?;
    assert_eq!(db.memory(&id)?.merged_into_id, Some(presence.clone()));
    assert_eq!(db.memory(&presence)?.merged_into_id, Some(d.clone()));
    assert!(db.merge_memories(&d, &id, 8).is_err());
    assert!(db.set_archived(&id, false, 9).is_err());
    Ok(())
}

#[test]
fn sweep_pinning_expiry_retrieval_tombstones_and_purge() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("db");
    let db = MemoryDb::open(&path)?;
    let c = Connection::open(&path)?;
    let mut data = note("今天记得喝水哦");
    data.importance = 0.;
    let id = db.remember(data, ChatExtract, None, 0)?;
    let mut pinned = note("每天喝水");
    pinned.expires_at_ms = Some(1);
    let pin = db.remember(pinned.clone(), UserExplicit, None, 0)?;
    db.set_pinned(&pin, true, 0)?;
    pinned.content = "早上喝水".into();
    let corrected = db.remember(pinned, UserCorrection, None, 0)?;
    let query = |q| db.memory_search(q, NormalOnly, None, 10);
    assert_eq!(query("喝水")?.len(), 3);
    assert_eq!(query("记得喝水")?[0].id, id);
    assert!(query("%")?.is_empty());
    assert!(query(" OR * ")?.is_empty());
    assert_eq!(db.run_lifecycle_sweep(30 * DAY)?, 0);
    let score = db.memory(&id)?.decay_score;
    assert!(score > 0.15 && score < 1.);
    assert_eq!(db.run_lifecycle_sweep(90 * DAY)?, 1);
    assert_eq!(db.memory(&id)?.status, Status::Archived);
    assert_eq!(db.memory(&pin)?.decay_score, 1.);
    assert_eq!(db.memory(&corrected)?.status, Status::Active);
    db.set_pinned(&pin, false, 90 * DAY)?;
    assert_eq!(db.run_lifecycle_sweep(90 * DAY)?, 1);
    assert_eq!(query("喝水")?.len(), 1);
    db.set_archived(&id, false, 90 * DAY)?;
    let indexed = || {
        c.query_row(
            "SELECT count(*) FROM memories_fts WHERE memories_fts MATCH '记得喝水'",
            [],
            |r| r.get::<_, i64>(0),
        )
    };
    assert_eq!(indexed()?, 1);
    db.delete_memory(&id, 91 * DAY)?;
    assert_eq!(db.memory(&id)?.status, Status::Deleted);
    assert_eq!(indexed()?, 0);
    assert!(query("记得喝水")?.is_empty());
    db.purge_memory(&id)?;
    assert!(db.memory(&id).is_err());
    assert_eq!(indexed()?, 0);
    assert_eq!(
        db.delete_memories(Some(Category::Habit), None, 92 * DAY)?,
        2
    );
    db.run_lifecycle_sweep(99 * DAY)?;
    assert!(db.memory(&corrected).is_err());
    Ok(())
}

#[test]
fn sensitivity_filtering_and_strict_portable_roundtrip() -> Test {
    let dir = tempfile::tempdir()?;
    let db = MemoryDb::open(dir.path().join("db"))?;
    for (s, text) in [
        (Sensitivity::Normal, "提醒喝水 sk-test"),
        (Sensitivity::Normal, "提醒喝水 病历"),
        (Sensitivity::LocalOnly, "提醒喝水 隐私"),
        (Sensitivity::Restricted, "提醒喝水 禁止"),
    ] {
        let mut m = note(text);
        m.sensitivity = s;
        let key = db.remember(m, ChatExtract, None, 0)?;
        assert!(!db.memory(&key)?.data.content.contains("sk-test"));
    }
    for q in ["喝水", "提醒喝水"] {
        assert_eq!(db.memory_search(q, NormalOnly, None, 10)?.len(), 1);
        assert_eq!(db.memory_search(q, IncludeLocalOnly, None, 10)?.len(), 3);
        assert_eq!(db.memory_search(q, IncludeLocalOnly, None, 1)?.len(), 1);
    }
    let target = MemoryDb::open(dir.path().join("other"))?;
    for format in [PortableFormat::Json, PortableFormat::JsonLines] {
        let text = db.export_memories(format, IncludeLocalOnly)?;
        assert!(!text.contains("禁止") && !text.contains("sk-test"));
        let ids = target.import_memories(&text, format, 0)?;
        assert_eq!(ids.len(), 3);
        assert_eq!(target.memory(&ids[0])?.source_type, ManualImport);
        assert_eq!(target.import_memories(&text, format, 1)?, ids);
        assert!(target
            .import_memories(&text.replace("habit", "invalid"), format, 1)
            .is_err());
        assert!(target
            .import_memories(
                &text.replace("\"category\"", "\"authority\":1,\"category\""),
                format,
                1
            )
            .is_err());
    }
    let mut bad = note("test2");
    bad.importance = 2.;
    assert!(target
        .import_memories(
            &serde_json::to_string(&[note("test1"), bad])?,
            PortableFormat::Json,
            1
        )
        .is_err());
    assert!(target
        .memory_search("test1", NormalOnly, None, 1)?
        .is_empty());
    assert_eq!(
        target
            .memory_search("喝水", IncludeLocalOnly, None, 10)?
            .len(),
        3
    );
    Ok(())
}

#[test]
fn access_and_importance_boost_decay_without_mutating_readonly_search() -> Test {
    let dir = tempfile::tempdir()?;
    let db = MemoryDb::open(dir.path().join("memory.db"))?;
    let mut low = note("低权重内容");
    low.importance = 0.;
    let old = db.remember(low.clone(), ChatExtract, None, 0)?;
    low.content = "近期内容".into();
    let recent = db.remember(low, ChatExtract, None, 0)?;
    let important = db.remember(note("重要内容"), ChatExtract, None, 0)?;
    db.record_memory_access(&recent, 80 * DAY)?;
    db.memory_search("内容", NormalOnly, None, 10)?;
    assert_eq!(db.memory(&old)?.access_count, 0);
    assert_eq!(db.run_lifecycle_sweep(89 * DAY)?, 0);
    assert_eq!(db.run_lifecycle_sweep(90 * DAY)?, 1);
    assert_eq!(db.memory(&old)?.status, Status::Archived);
    assert!(db.memory(&recent)?.decay_score > db.memory(&important)?.decay_score);
    assert_eq!(db.memory(&recent)?.last_accessed_ms, Some(80 * DAY));
    Ok(())
}

#[test]
fn custom_redactor_applies_before_storage_and_after_sql_expression_evaluation() -> Test {
    struct Filter;
    impl TextRedactor for Filter {
        fn redact(&self, text: &str) -> String {
            text.replace("sensitive", "hidden")
        }
    }
    let dir = tempfile::tempdir()?;
    let db = MemoryDb::with_redactor(dir.path().join("db"), std::sync::Arc::new(Filter))?;
    let id = db.remember(note("sensitive"), UserExplicit, None, 0)?;
    assert_eq!(db.memory(&id)?.data.content, "hidden");
    let rows = db.execute_readonly_sql(
        "SELECT 'sen'||'sitive' AS sensitive",
        SandboxCallerScope::RemoteLlm,
    )?;
    assert_eq!(rows.columns[0], "hidden");
    assert_eq!(rows.rows[0][0], "hidden");
    Ok(())
}
