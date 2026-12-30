use pet_memory::{SandboxCallerScope::*, *};
use serde_json::json;
use std::time::{Duration, Instant};

fn setup() -> (tempfile::TempDir, MemoryDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = MemoryDb::open(dir.path().join("memory.db")).unwrap();
    (dir, db)
}

#[test]
fn deny_mutations_secrets_introspection_and_unlisted_functions() {
    let (_dir, db) = setup();
    for sql in [
        "INSERT INTO tasks(id) VALUES('x')","UPDATE tasks SET status='failed'","DELETE FROM tasks",
        "WITH x AS (SELECT 1) DELETE FROM tasks RETURNING id","CREATE TABLE bad(x)","DROP TABLE tasks",
        "ALTER TABLE tasks RENAME TO old","ATTACH DATABASE ':memory:' AS evil","DETACH DATABASE main",
        "PRAGMA data_version","SELECT * FROM pragma_table_info('pets')","VACUUM","REINDEX","ANALYZE","SAVEPOINT x","BEGIN",
        "SELECT load_extension('bad')","SELECT randomblob(1000000)","SELECT zeroblob(1000000)","SELECT printf('%1000000s','x')",
        "SELECT fts5_source_id()","SELECT group_concat(goal) FROM tasks",
        "SELECT pack_path FROM pets","SELECT soul_path FROM pets","SELECT pets.* FROM pets",
        "SELECT token_input FROM messages","SELECT idempotency_key FROM tool_calls","SELECT idempotency_key FROM tasks",
        "SELECT created_by FROM rules","SELECT rowid FROM messages","SELECT * FROM v_agent_memories_local",
        "SELECT count(*) FROM v_agent_memories_local","SELECT * FROM memories",
        "SELECT content FROM main.[MeMoRies]","SELECT 1; DROP TABLE tasks;","SELECT 1;;",
        "SELECT 1 /* ; */; DELETE FROM tasks","SELECT 1; -- hide\nDROP TABLE tasks","/* SELECT */ DELETE FROM tasks",
        "SELECT * FROM messages_fts","SELECT count(*) FROM messages_fts",
        "SELECT * FROM messages_fts_idx WHERE 1 IN (SELECT 1 FROM messages_fts WHERE messages_fts MATCH 'abc')",
        "WITH v_agent_memories_normal AS (SELECT content FROM main.'memories') SELECT * FROM v_agent_memories_normal",
        "SELECT CASE WHEN EXISTS(SELECT 1 FROM memories) THEN 1 ELSE 0 END",
        "SELECT 'abc' LIKE 'a%'","SELECT 'abc' GLOB 'a*'",
        "SELECT 1 UNION SELECT 2 UNION SELECT 3 UNION SELECT 4 UNION SELECT 5 UNION SELECT 6"
    ] {
        assert!(db.execute_readonly_sql(sql,RemoteLlm).is_err(),"allowed {sql}");
    }
    for name in [
        "permission_grants",
        "provider_usage_ledger",
        "audit_events",
        "skills_registry",
        "intervention_snapshots",
        "schema_migrations",
        "sqlite_master",
        "sqlite_schema",
        "memories",
        "memories_fts",
        "memories_fts_data",
        "memories_fts_config",
        "memories_fts_idx",
        "memories_fts_docsize",
        "messages_fts_data",
        "messages_fts_config",
        "messages_fts_idx",
        "messages_fts_docsize",
    ] {
        for scope in [RemoteLlm, LocalOnlyLlm] {
            for expr in ["count(*)", "*"] {
                assert!(
                    db.execute_readonly_sql(&format!("SELECT {expr} FROM {name}"), scope)
                        .is_err(),
                    "{name}.{expr}"
                );
            }
        }
    }
    assert!(db
        .execute_readonly_sql(&format!("SELECT '{}'", "x".repeat(8192)), RemoteLlm)
        .is_err());
    assert!(db
        .execute_readonly_sql(&format!("SELECT {}1", "1+".repeat(70)), RemoteLlm)
        .is_err());
    assert!(db
        .execute_readonly_sql("SELECT count(*) FROM tasks", RemoteLlm)
        .is_ok());
}

#[test]
fn visibility_counts_case_and_schema() {
    let (_dir, db) = setup();
    for (sensitivity, content) in [
        (Sensitivity::Normal, "公开喝水"),
        (Sensitivity::LocalOnly, "本地喝水"),
        (Sensitivity::Restricted, "秘密喝水"),
    ] {
        let mut m = MemoryInput::new(Category::Habit, content);
        m.sensitivity = sensitivity;
        db.remember(m, Source::ChatExtract, None, 0).unwrap();
    }
    for (scope, name, n) in [
        (RemoteLlm, "normal", 1),
        (LocalOnlyLlm, "normal", 1),
        (LocalOnlyLlm, "local", 2),
    ] {
        let sql=format!("  SeLeCt count(*),sum(CASE WHEN content='秘密喝水' THEN 1 ELSE 0 END) FROM v_agent_memories_{name}; ");
        assert_eq!(
            db.execute_readonly_sql(&sql, scope).unwrap().rows[0],
            vec![json!(n), json!(0)]
        );
        assert!(db
            .execute_readonly_sql(
                "SELECT count(*) FROM memories_fts WHERE memories_fts MATCH '秘密喝水'",
                scope
            )
            .is_err());
    }
    assert!(!sandbox_schema_prompt(RemoteLlm).contains("v_agent_memories_local"));
    assert!(!sandbox_schema_prompt(RemoteLlm).contains("pack_path"));
    assert!(sandbox_schema_prompt(LocalOnlyLlm).contains("v_agent_memories_local"));
    for table in [
        "pet_state",
        "conversations",
        "task_runs",
        "presence_sessions",
        "v_agent_memories_normal",
    ] {
        db.execute_readonly_sql(&format!("SELECT * FROM {table}"), RemoteLlm)
            .unwrap();
    }
}

#[test]
fn caps_timeout_and_redacted_output() {
    let (_dir, db) = setup();
    let query = |sql: &str| db.execute_readonly_sql(sql, RemoteLlm);
    let cte = "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM t)";
    let start = Instant::now();
    assert!(matches!(
        query(&format!("{cte} SELECT sum(n) FROM t")),
        Err(MemoryError::Timeout)
    ));
    assert!(start.elapsed() < Duration::from_millis(700));
    let res = query(&format!("{cte} SELECT n FROM t")).unwrap();
    assert!(res.truncated);
    assert_eq!(res.rows.len(), 200);
    assert!(
        !query(&format!("{cte} SELECT n FROM t LIMIT 200"))
            .unwrap()
            .truncated
    );
    let res = query(&format!("{cte} SELECT n,'{}' FROM t", "水".repeat(123))).unwrap();
    assert!(res.truncated && !res.rows.is_empty() && res.rows.len() < 200);
    assert!(serde_json::to_vec(&res).unwrap().len() <= 32768);
    let res =
        query("SELECT 'sk-'||'test' AS 'ghp_secret', upper('hi'), json_array_length('[1,2]')")
            .unwrap();
    assert_eq!(res.columns[0], "[REDACTED_SECRET]");
    assert_eq!(
        res.rows[0],
        vec![json!("[REDACTED_SECRET]"), json!("HI"), json!(2)]
    );
    assert!(query("WITH RECURSIVE t(s) AS (SELECT 'a' UNION ALL SELECT s||s FROM t) SELECT length(s) FROM t WHERE length(s)>262144").is_err());
}

#[test]
fn recursive_count_times_out_but_cte_names_cannot_authorize_real_objects() {
    let (_dir, db) = setup();
    let run = |sql| db.execute_readonly_sql(sql, RemoteLlm);
    let recursive="WITH RECURSIVE counter(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM counter) SELECT count(*) FROM counter";
    assert!(matches!(run(recursive), Err(MemoryError::Timeout)));
    assert_eq!(
        run("WITH t(x) AS (SELECT 1) SELECT count(*) FROM t")
            .unwrap()
            .rows[0][0],
        1
    );
    for sql in [
        "WITH audit_events AS (SELECT 1) SELECT count(*) FROM audit_events,main.audit_events",
        "WITH x AS (SELECT 1) SELECT count(*) FROM sqlite_master,x",
        "WITH x AS (SELECT 1) SELECT count(*) FROM pragma_table_info('pets'),x",
    ] {
        assert!(run(sql).is_err(), "{sql}");
    }
}

#[test]
fn modified_isolation_view_fails_closed_even_on_open_engine() {
    let (dir, db) = setup();
    let path = dir.path().join("memory.db");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "DROP VIEW v_agent_memories_normal;
        CREATE VIEW v_agent_memories_normal AS SELECT content FROM memories",
        )
        .unwrap();
    assert!(db
        .execute_readonly_sql("SELECT content FROM v_agent_memories_normal", RemoteLlm)
        .is_err());
    assert!(matches!(
        MemoryDb::open(path),
        Err(MemoryError::MigrationMismatch(1))
    ));
}
