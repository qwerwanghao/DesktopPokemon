use pet_memory::*;
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{fs, sync::Arc, thread};

type Test = Result<(), Box<dyn std::error::Error>>;

fn insert_rule(db: &MemoryDb, id: &str, title: &str) -> Result<(), MemoryError> {
    db.save_rule(&Rule {
        id: id.into(),
        rule_type: RuleType::DrinkWater,
        title: title.into(),
        description: None,
        schedule_json: serde_json::json!({"minutes": 30}),
        verification_json: serde_json::json!({}),
        intervention_mode: None,
        max_escalation_rung: 2,
        enabled: true,
        last_triggered_ms: None,
        next_due_ms: None,
        created_by: "user".into(),
        created_at_ms: 1,
        updated_at_ms: 1,
    })
}

#[test]
fn migration_history_backup_and_rollback() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    Connection::open(&path)?.execute_batch("CREATE TABLE old(x); INSERT INTO old VALUES(42);")?;
    drop(MemoryDb::open(&path)?);
    let prev = dir.path().join("backups/pre-migrate-v1.db");
    assert!(prev.is_file() && prev.with_extension("db.sha256").is_file());
    let previous = Connection::open(prev)?;
    assert!(!previous.table_exists(None, "schema_migrations")?);
    assert_eq!(
        previous.query_row("SELECT x FROM old", [], |r| r.get::<_, i64>(0))?,
        42
    );
    drop(MemoryDb::open(&path)?);
    let c = Connection::open(&path)?;
    let count = |sql| c.query_row(sql, [], |r| r.get::<_, i64>(0));
    assert_eq!(count("SELECT count(*) FROM schema_migrations")?, 1);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_schema WHERE type='trigger'")?,
        6
    );
    assert_eq!(
        count("SELECT count(*) FROM sqlite_schema WHERE type='view'")?,
        2
    );
    assert_eq!(
        count("SELECT count(*) FROM sqlite_schema WHERE type='index' AND name GLOB 'idx_*'")?,
        16
    );
    let check: String = c.query_row("SELECT checksum_sha256 FROM schema_migrations", [], |r| {
        r.get(0)
    })?;
    assert_eq!(
        check,
        hex::encode(Sha256::digest(
            include_str!("../../../migrations/0001_init.sql").replace("\r\n", "\n")
        ))
    );
    c.execute_batch("INSERT INTO schema_migrations VALUES(99,'unknown','no',0)")?;
    assert!(matches!(
        MemoryDb::open(&path),
        Err(MemoryError::SchemaTooNew(99))
    ));
    c.execute_batch("DELETE FROM schema_migrations WHERE version=99; UPDATE schema_migrations SET checksum_sha256='wrong'")?;
    assert!(matches!(
        MemoryDb::open(&path),
        Err(MemoryError::MigrationMismatch(1))
    ));
    c.execute_batch("UPDATE schema_migrations SET checksum_sha256='e4a19b15aa7bfc050e3e9f686ed2d0069c3e63827df80fdc441298052d6654bf'")?;
    drop(MemoryDb::open(&path)?);
    let bad = dir.path().join("other.db");
    let c = Connection::open(&bad)?;
    c.execute_batch("CREATE TABLE tasks(x)")?;
    assert!(MemoryDb::open(&bad).is_err());
    assert!(!c.table_exists(None, "pets")?);
    Ok(())
}

#[test]
fn unicode_wal_reads_see_only_committed_state() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("中文路径/小 王/data/memory.db");
    let db = Arc::new(MemoryDb::open(&path)?);
    let c = Connection::open(&path)?;
    assert_eq!(
        c.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
        "wal"
    );
    c.execute_batch("BEGIN IMMEDIATE")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let db2 = db.clone();
    let worker = thread::spawn(move || {
        tx.send(()).unwrap();
        insert_rule(&db2, "water", "喝水测试")
    });
    rx.recv().unwrap();
    thread::sleep(std::time::Duration::from_millis(50));
    assert!(db.list_rules(false)?.is_empty());
    c.execute_batch("COMMIT")?;
    worker.join().unwrap()?;
    c.execute_batch("BEGIN IMMEDIATE; UPDATE rules SET title='uncommitted'")?;
    assert_eq!(db.rule("water")?.title, "喝水测试");
    c.execute_batch("ROLLBACK")?;
    Ok(())
}

#[test]
fn restore_checks_integrity_before_replacing_current_and_keeps_snapshot() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("memory.db");
    let backup = dir.path().join("测试'备份.db");
    let db = MemoryDb::open(&path)?;
    insert_rule(&db, "water", "喝水测试")?;
    db.backup_database(&backup)?;
    assert!(db.backup_database(&backup).is_err());
    let bytes = fs::read(&backup)?;
    let sidecar = backup.with_extension("db.sha256");
    let hash = hex::encode(Sha256::digest(&bytes));
    assert_eq!(fs::read_to_string(&sidecar)?.trim(), hash);
    db.delete_rule("water")?;
    drop(db);
    fs::write(&sidecar, "wrong")?;
    assert!(matches!(
        restore_database(&backup, &path),
        Err(MemoryError::InvalidBackup)
    ));
    let mut corrupt = bytes.clone();
    corrupt[100] = 0xff;
    fs::write(&backup, &corrupt)?;
    fs::write(&sidecar, hex::encode(Sha256::digest(&corrupt)))?;
    assert!(restore_database(&backup, &path).is_err());
    assert!(MemoryDb::open(&path)?.rule("water").is_err());
    fs::write(&backup, &bytes)?;
    fs::write(&sidecar, hash)?;
    restore_database(&backup, &path)?;
    let db = MemoryDb::open(&path)?;
    assert_eq!(db.rule("water")?.title, "喝水测试");
    assert_eq!(fs::read_dir(dir.path().join("backups"))?.count(), 2);
    let oldest = db.rolling_backup(u64::MAX)?;
    for _ in 0..10 {
        db.rolling_backup(u64::MAX)?;
    }
    assert!(!oldest.exists());
    assert!(db.rolling_backup(1).is_err());
    assert_eq!(fs::read_dir(dir.path().join("backups"))?.count(), 22);
    Ok(())
}

#[test]
fn restore_never_replays_an_external_wal() -> Test {
    let dir = tempfile::tempdir()?;
    let backup = dir.path().join("copy.db");
    let db = MemoryDb::open(dir.path().join("db"))?;
    insert_rule(&db, "water", "original")?;
    db.backup_database(&backup)?;
    let external = Connection::open(&backup)?;
    external.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")?;
    let hash = hex::encode(Sha256::digest(fs::read(&backup)?));
    fs::write(backup.with_extension("db.sha256"), hash)?;
    external.execute_batch("UPDATE rules SET title='not checksummed'")?;
    assert!(backup.with_extension("db-wal").metadata()?.len() > 0);
    let target = dir.path().join("restored.db");
    restore_database(&backup, &target)?;
    assert_eq!(MemoryDb::open(target)?.rule("water")?.title, "original");
    Ok(())
}

#[test]
fn v1_to_v2_migration_upgrade_failure_rollback_and_downgrade_rejection() -> Test {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("data/memory.db");
    let v1_db = MemoryDb::open(&path)?;
    insert_rule(&v1_db, "water", "v1 规则保留")?;
    drop(v1_db);

    let v1_step = MigrationStep {
        name: "0001_init.sql",
        sql: include_str!("../../../migrations/0001_init.sql"),
    };
    let failing_v2 = [
        v1_step,
        MigrationStep {
            name: "0002_fail.sql",
            sql: "CREATE TABLE v2_partial(id TEXT PRIMARY KEY); INVALID SQL STATEMENT;",
        },
    ];
    assert!(
        MemoryDb::open_with_migrations(&path, Arc::new(DefaultSecretRedactor), &failing_v2)
            .is_err()
    );
    let pre_backup = dir.path().join("backups/pre-migrate-v2.db");
    assert!(pre_backup.is_file() && pre_backup.with_extension("db.sha256").is_file());
    let conn = Connection::open(&path)?;
    assert!(!conn.table_exists(None, "v2_partial")?);
    assert_eq!(
        conn.query_row("SELECT max(version) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))?,
        1
    );
    drop(conn);
    assert_eq!(MemoryDb::open(&path)?.rule("water")?.title, "v1 规则保留");

    let restore_target = dir.path().join("data/restored.db");
    restore_database(&pre_backup, &restore_target)?;
    assert_eq!(
        MemoryDb::open(&restore_target)?.rule("water")?.title,
        "v1 规则保留"
    );

    let valid_v2 = [
        v1_step,
        MigrationStep {
            name: "0002_v2_notes.sql",
            sql: "CREATE TABLE v2_notes(id TEXT PRIMARY KEY, body TEXT NOT NULL); CREATE INDEX idx_v2_notes_body ON v2_notes(body);",
        },
    ];
    let v2_db = MemoryDb::open_with_migrations(&path, Arc::new(DefaultSecretRedactor), &valid_v2)?;
    assert_eq!(v2_db.rule("water")?.title, "v1 规则保留");
    drop(v2_db);
    let conn = Connection::open(&path)?;
    assert!(conn.table_exists(None, "v2_notes")?);
    assert_eq!(
        conn.query_row("SELECT count(*) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    drop(conn);

    // Older v1 app must refuse to open or alter a newer v2 DB.
    assert!(matches!(
        MemoryDb::open(&path),
        Err(MemoryError::SchemaTooNew(2))
    ));
    let conn = Connection::open(&path)?;
    assert_eq!(
        conn.query_row("SELECT count(*) FROM schema_migrations", [], |r| r
            .get::<_, i64>(0))?,
        2
    );
    Ok(())
}
