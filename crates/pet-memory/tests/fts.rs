use pet_memory::{MemoryDb, SandboxCallerScope::RemoteLlm};
use rusqlite::{
    hooks::{AuthAction, AuthContext, Authorization},
    types::Value,
    Connection, OpenFlags,
};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

fn observe(conn: &mut Connection) -> rusqlite::Result<Arc<Mutex<BTreeSet<String>>>> {
    let calls = Arc::new(Mutex::new(BTreeSet::new()));
    let sink = calls.clone();
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        let name = match ctx.action {
            AuthAction::Read {
                table_name,
                column_name,
            } => format!("{table_name}.{column_name}"),
            AuthAction::Pragma { pragma_name, .. } => format!("pragma.{pragma_name}"),
            AuthAction::Function { function_name } => format!("fn.{function_name}"),
            AuthAction::Select => return Authorization::Allow,
            _ => return Authorization::Deny,
        };
        sink.lock().unwrap().insert(name);
        Authorization::Allow
    }))?;
    Ok(calls)
}

#[test]
fn exact_bundled_fts_callbacks_and_restricted_count_leak() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("db");
    let db = MemoryDb::open(&path)?;
    let writer = Connection::open(&path)?;
    writer.execute_batch("INSERT INTO memories(id,scope,category,content,source_type,sensitivity_level,dedup_hash,created_at_ms,updated_at_ms)
        VALUES ('x','shared_user','habit','秘密喝水','chat_extract','restricted','x',0,0);
        INSERT INTO pets VALUES ('p','p','glb','p','s','h',1,0,1,1,1);
        INSERT INTO conversations VALUES ('c','p',NULL,'bubble',0,0);
        INSERT INTO messages(id,conversation_id,role,content_redacted,created_at_ms) VALUES ('m','c','user','公开喝水',1);")?;
    for (sql, table, expected, extra) in [
        (
            "SELECT count(*) FROM memories_fts WHERE memories_fts MATCH '秘密喝水'",
            "memories",
            Value::Integer(1),
            vec![],
        ),
        (
            "SELECT content FROM memories_fts WHERE memories_fts MATCH '秘密喝水'",
            "memories",
            Value::Text("秘密喝水".into()),
            vec![
                "memories_fts.content",
                "memories.ROWID",
                "memories.content",
                "memories.subject_key",
            ],
        ),
        (
            "SELECT content_redacted FROM messages_fts WHERE messages_fts MATCH '公开喝水'",
            "messages",
            Value::Text("公开喝水".into()),
            vec![
                "messages_fts.content_redacted",
                "messages.ROWID",
                "messages.content_redacted",
            ],
        ),
    ] {
        let mut conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch("PRAGMA trusted_schema=off; PRAGMA query_only=on;")?;
        let calls = observe(&mut conn)?;
        assert_eq!(conn.query_row(sql, [], |r| r.get::<_, Value>(0))?, expected);
        let fts = format!("{table}_fts");
        let mut names = BTreeSet::from([
            format!("{fts}.{fts}"),
            "pragma.data_version".into(),
            "fn.match".into(),
        ]);
        for suffix in ["config.k", "config.v", "idx.pgno", "idx.segid", "idx.term"] {
            names.insert(format!("{fts}_{suffix}"));
        }
        if extra.is_empty() {
            names.insert("fn.count".into());
        }
        names.extend(extra.into_iter().map(String::from));
        assert_eq!(*calls.lock().unwrap(), names);
        let result = db.execute_readonly_sql(sql, RemoteLlm);
        if table == "messages" {
            assert_eq!(result?.rows[0][0], "公开喝水")
        } else {
            assert!(result.is_err())
        }
    }
    for sql in [
        "SELECT bm25(messages_fts),highlight(messages_fts,0,'[',']'),snippet(messages_fts,0,'[',']','...',8) FROM messages_fts WHERE messages_fts MATCH '公开喝水'",
        "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH '公开喝水'"
    ] {assert_eq!(db.execute_readonly_sql(sql,RemoteLlm)?.rows.len(),1);}
    Ok(())
}

#[test]
fn sqlite_reports_pattern_operators_as_functions() -> rusqlite::Result<()> {
    let mut conn = Connection::open_in_memory()?;
    let calls = Arc::new(Mutex::new(BTreeSet::new()));
    let sink = calls.clone();
    conn.authorizer(Some(move |ctx: AuthContext<'_>| {
        if let AuthAction::Function { function_name } = ctx.action {
            sink.lock().unwrap().insert(function_name.to_string());
        }
        Authorization::Allow
    }))?;
    conn.query_row("SELECT 'abc' LIKE 'a%', 'abc' GLOB 'a*'", [], |_| Ok(()))?;
    assert_eq!(
        *calls.lock().unwrap(),
        BTreeSet::from(["like".into(), "glob".into()])
    );
    Ok(())
}

#[test]
fn multi_segment_messages_match_and_rank_without_direct_shadow_access(
) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("db");
    let db = MemoryDb::open(&path)?;
    let mut writer = Connection::open(&path)?;
    writer.execute_batch(
        "INSERT INTO pets VALUES ('p','p','glb','p','s','h',1,0,1,1,1);
        INSERT INTO conversations VALUES ('c','p',NULL,'bubble',0,0);
        INSERT INTO messages_fts(messages_fts,rank) VALUES ('automerge',0);",
    )?;
    // Each commit flushes a segment. Unique trigrams span multiple leaf pages.
    for batch in 0..8 {
        let tx = writer.transaction()?;
        for n in batch * 24..(batch + 1) * 24 {
            let suffix = (0..48)
                .map(|i| format!("{:06x}", (n * 48 + i) * 1733))
                .collect::<String>();
            tx.execute(
                "INSERT INTO messages(id,conversation_id,role,content_redacted,created_at_ms)
                        VALUES (?1,'c','user',?2,?3)",
                rusqlite::params![format!("m{n}"), format!("第{n}次提醒喝水 {suffix}"), n],
            )?;
        }
        tx.commit()?;
    }
    let segments: i64 = writer.query_row(
        "SELECT count(*) FROM
        (SELECT segid FROM messages_fts_idx GROUP BY segid HAVING count(*)>1)",
        [],
        |r| r.get(0),
    )?;
    assert!(
        segments >= 2,
        "expected multiple multi-page segments, got {segments}"
    );
    let count = "SELECT count(*) FROM messages_fts WHERE messages_fts MATCH '提醒喝水'";
    let ranked = "SELECT bm25(messages_fts) AS score,
            snippet(messages_fts,0,'[',']','...',16), highlight(messages_fts,0,'[',']')
        FROM messages_fts WHERE messages_fts MATCH '提醒喝水' ORDER BY score LIMIT 8";
    let mut conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch("PRAGMA trusted_schema=off; PRAGMA query_only=on; BEGIN")?;
    conn.prepare("SELECT content_redacted FROM messages_fts LIMIT 0")?;
    let calls = observe(&mut conn)?;
    for sql in [count, ranked] {
        let mut stmt = conn.prepare(sql)?;
        let mut rows = stmt.query([])?;
        while rows.next()?.is_some() {}
    }
    // Bundled SQLite reads the index across segments without authorizing
    // messages_fts_data.id or .block. Keep both columns denied.
    let expected = BTreeSet::from(
        [
            "fn.bm25",
            "fn.count",
            "fn.highlight",
            "fn.match",
            "fn.snippet",
            "messages.ROWID",
            "messages.content_redacted",
            "messages_fts.messages_fts",
            "messages_fts_config.k",
            "messages_fts_config.v",
            "messages_fts_docsize.id",
            "messages_fts_docsize.sz",
            "messages_fts_idx.pgno",
            "messages_fts_idx.segid",
            "messages_fts_idx.term",
            "pragma.data_version",
        ]
        .map(String::from),
    );
    assert_eq!(*calls.lock().unwrap(), expected);
    assert_eq!(db.execute_readonly_sql(count, RemoteLlm)?.rows[0][0], 192);
    let result = db.execute_readonly_sql(ranked, RemoteLlm)?;
    assert_eq!(result.rows.len(), 8);
    for row in result.rows {
        assert!(row[0].as_f64().is_some_and(|v| v < 0.));
        assert!(row[1].as_str().unwrap().contains("[提醒喝水]"));
        assert!(row[2].as_str().unwrap().contains("[提醒喝水]"));
    }
    for sql in [
        "SELECT id,block FROM messages_fts_data",
        "SELECT block FROM messages_fts_data WHERE EXISTS
         (SELECT 1 FROM messages_fts WHERE messages_fts MATCH '提醒喝水')",
    ] {
        assert!(db.execute_readonly_sql(sql, RemoteLlm).is_err(), "{sql}");
    }
    Ok(())
}
