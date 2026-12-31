//! [V1-Must] Host-selected visibility, never inferred from caller SQL.
use crate::{
    engine::{readonly, verified_schema, MIGRATIONS},
    MemoryDb, MemoryError, Result,
};
use rusqlite::{
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit::*,
    types::ValueRef,
    Connection, ErrorCode,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxCallerScope {
    RemoteLlm,
    LocalOnlyLlm,
}

#[derive(Serialize, Debug)]
pub struct SandboxQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
}

const NORMAL: &str = "v_agent_memories_normal";
const LOCAL: &str = "v_agent_memories_local";
const MEMORY:&str="id scope pet_id category subject_key content source_type source_ref confidence importance pinned user_corrected conflict_status status created_at_ms updated_at_ms";
const FTS: &str = "messages_fts";
const SCHEMA:&[(&str,&str)]=&[
    ("pets","pet_id display_name render_mode is_active enabled updated_at_ms"),
    ("pet_state","pet_id valence arousal primary_emotion energy bond_score curiosity boredom attention compliance_streak cheat_count_7d cooldowns_json last_interaction_ms updated_at_ms"),
    ("conversations","id pet_id title channel started_at_ms updated_at_ms"),
    ("messages","id conversation_id role content_redacted route_tier is_offline_fallback created_at_ms"),
    ("rules","id rule_type title description schedule_json verification_json intervention_mode max_escalation_rung enabled last_triggered_ms next_due_ms created_at_ms"),
    ("tasks","id origin rule_id pet_id goal status verification_class created_at_ms updated_at_ms"),
    ("task_runs","id task_id attempt_no plan_json status verification_class verification_detail escalation_rung error_code error_message started_at_ms finished_at_ms"),
    ("tool_calls","id task_run_id step_id tool_id risk_level args_redacted_json permission_decision status output_summary_json verified verification_class verification_note duration_ms error_code started_at_ms finished_at_ms"),
    ("presence_sessions","id state confidence evidence_json started_at_ms ended_at_ms"),
    (NORMAL,MEMORY),(LOCAL,MEMORY),(FTS,"content_redacted messages_fts")
];
const FUNCTIONS:&str="count sum avg min max coalesce ifnull nullif lower upper length substr trim round abs typeof datetime strftime json_extract json_array_length bm25 snippet highlight fts5 match";
const TIME_LIMIT: Duration = Duration::from_millis(480);
const MAX_JSON: usize = 32 * 1024;

fn visible(scope: SandboxCallerScope, table: &str) -> bool {
    table != LOCAL || scope == SandboxCallerScope::LocalOnlyLlm
}

pub fn sandbox_schema_prompt(scope: SandboxCallerScope) -> String {
    let mut prompt = String::from(
        "SQLite SELECT/WITH only. 200 rows, 32 KiB. messages_fts requires MATCH. Unix ms.\n",
    );
    for &(name, cols) in SCHEMA {
        if visible(scope, name) {
            prompt.push_str(&format!("{name}({})\n", cols.replace(' ', ",")));
        }
    }
    prompt.push_str(FUNCTIONS);
    prompt
}

fn validate(sql: &str) -> Result<&str> {
    if sql.len() > 8192 || sql.contains('\0') {
        return Err(MemoryError::QueryRejected);
    }
    let sql = sql.trim();
    let sql = sql.strip_suffix(';').unwrap_or(sql).trim_end();
    let first = sql
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("");
    if !first.eq_ignore_ascii_case("select") && !first.eq_ignore_ascii_case("with") {
        return Err(MemoryError::QueryRejected);
    }
    // SQLite reports an identically named CTE as the view accessor. Exclude
    // every spelling of the base identifier independently of the callback,
    // including SQLite's single-quoted identifiers and leading BOMs.
    if sql.contains([';', '\u{feff}'])
        || sql.contains("--")
        || sql.contains("/*")
        || sql
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|s| s.eq_ignore_ascii_case("memories"))
    {
        return Err(MemoryError::QueryRejected);
    }
    Ok(sql)
}

#[derive(Default)]
struct Phase {
    matched: bool,
    fts_read: bool,
    executing: bool,
    catalog: HashSet<String>,
    selected: HashSet<String>,
    counted: HashSet<String>,
}

fn authorize(ctx: AuthContext<'_>, scope: SandboxCallerScope, phase: &mut Phase) -> Authorization {
    use AuthAction::*;
    let internal = phase.executing && phase.matched && phase.fts_read;
    let allowed = match ctx.action {
        Select | Recursive => {
            if let Some(name) = ctx.accessor {
                phase.selected.insert(name.to_ascii_lowercase());
            }
            true
        }
        Function { function_name } => {
            if function_name.eq_ignore_ascii_case("match") {
                phase.matched = true;
            }
            FUNCTIONS
                .split_ascii_whitespace()
                .any(|f| f.eq_ignore_ascii_case(function_name))
        }
        // Only SQLite's nested FTS statements run after user SQL preparation.
        Pragma {
            pragma_name: "data_version",
            pragma_value: None,
        } => internal,
        Read {
            table_name: t,
            column_name: c,
        } => match t {
            "memories" => {
                ctx.accessor
                    .is_some_and(|v| matches!(v, NORMAL | LOCAL) && visible(scope, v))
                    && (c == "sensitivity_level"
                        || MEMORY.split_ascii_whitespace().any(|col| col == c))
            }
            // MATCH count(*) reads only config/idx and the hidden column,
            // never the content table. It exposes restricted/local hits even
            // if all base reads are denied. Deny memories_fts AND its shadows.
            "messages_fts_config" => internal && matches!(c, "k" | "v"),
            "messages_fts_idx" => internal && matches!(c, "pgno" | "segid" | "term"),
            "messages_fts_docsize" => internal && matches!(c, "sz" | "id"),
            "messages" if c == "ROWID" => internal,
            _ => {
                if t == FTS {
                    phase.fts_read = true;
                }
                // COUNT(*) on an ephemeral CTE can issue a Read("", no
                // database) before its Select. Real tables can do that too.
                // Exclude every catalog/module name and require a matching
                // Select callback before stepping the statement.
                let name = t.to_ascii_lowercase();
                if c.is_empty()
                    && !phase.executing
                    && !phase.catalog.contains(&name)
                    && !name.starts_with("sqlite_")
                    && !name.starts_with("pragma_")
                {
                    phase.counted.insert(name);
                    true
                } else {
                    visible(scope, t)
                        && SCHEMA.iter().any(|&(table, columns)| {
                            table == t
                                && (c.is_empty()
                                    || columns.split_ascii_whitespace().any(|col| col == c))
                        })
                }
            }
        },
        _ => false,
    };
    if allowed {
        Authorization::Allow
    } else {
        Authorization::Deny
    }
}

fn configure(
    c: &mut Connection,
    scope: SandboxCallerScope,
    start: Instant,
) -> Result<Arc<Mutex<Phase>>> {
    c.busy_timeout(Duration::ZERO)?;
    // Pin schema verification and caller reads to one WAL snapshot.
    c.execute_batch("BEGIN")?;
    let mut catalog: HashSet<_> = verified_schema(c, MIGRATIONS)?.into_keys().collect();
    let modules = c
        .prepare("PRAGMA module_list")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    catalog.extend(modules);
    // Force xConnect on fixed trusted SQL before rejecting caller access
    // to messages_fts_config. No caller statement is prepared here.
    c.prepare("SELECT content_redacted FROM messages_fts LIMIT 0")?;
    for (limit, value) in [
        (SQLITE_LIMIT_SQL_LENGTH, 8192),
        (SQLITE_LIMIT_LENGTH, 262144),
        (SQLITE_LIMIT_COMPOUND_SELECT, 5),
        (SQLITE_LIMIT_EXPR_DEPTH, 64),
        (SQLITE_LIMIT_VDBE_OP, 500000),
    ] {
        c.set_limit(limit, value)?;
    }
    c.progress_handler(1000, Some(move || start.elapsed() >= TIME_LIMIT))?;
    let phase = Arc::new(Mutex::new(Phase {
        catalog,
        ..Phase::default()
    }));
    let capture = phase.clone();
    c.authorizer(Some(move |ctx: AuthContext<'_>| match capture.lock() {
        Ok(mut state) => authorize(ctx, scope, &mut state),
        Err(_) => Authorization::Deny,
    }))?;
    Ok(phase)
}

impl MemoryDb {
    pub fn execute_readonly_sql(
        &self,
        sql: &str,
        scope: SandboxCallerScope,
    ) -> Result<SandboxQueryResult> {
        let sql = validate(sql)?;
        let _guard = self.sandbox.lock().map_err(|_| MemoryError::Poisoned)?;
        let start = Instant::now();
        let mut conn = readonly(&self.path)?;
        let phase = configure(&mut conn, scope, start)?;
        // Never pass SQLite's diagnostic strings (SQL text, file paths,
        // malformed JSON, etc.) back to the Agent.
        let result = self.query(&conn, sql, &phase, start);
        match result {
            Err(MemoryError::Sql(e))
                if e.sqlite_error_code() == Some(ErrorCode::OperationInterrupted) =>
            {
                Err(MemoryError::Timeout)
            }
            Err(MemoryError::Sql(_)) => Err(MemoryError::QueryRejected),
            other => other,
        }
    }

    fn query(
        &self,
        c: &Connection,
        sql: &str,
        phase: &Mutex<Phase>,
        start: Instant,
    ) -> Result<SandboxQueryResult> {
        let mut stmt = c.prepare(sql)?;
        {
            let mut state = phase.lock().map_err(|_| MemoryError::Poisoned)?;
            if !stmt.readonly()
                || (state.fts_read && !state.matched)
                || !state.counted.is_subset(&state.selected)
            {
                return Err(MemoryError::QueryRejected);
            }
            state.executing = true;
        }
        let mut out = SandboxQueryResult {
            columns: stmt
                .column_names()
                .map(|s| self.redactor.redact(s))
                .collect(),
            rows: vec![],
            truncated: false,
        };
        let mut bytes = serde_json::to_vec(&out)?.len();
        if bytes > MAX_JSON {
            out.columns.clear();
            out.truncated = true;
            return Ok(out);
        }
        let mut rows = stmt.query([])?;
        'rows: while let Some(row) = rows.next()? {
            if start.elapsed() >= TIME_LIMIT {
                return Err(MemoryError::Timeout);
            }
            if out.rows.len() == 200 {
                out.truncated = true;
                break;
            }
            let mut values = Vec::new();
            bytes += 2 + usize::from(!out.rows.is_empty());
            for i in 0..out.columns.len() {
                let value = match row.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(n) => Value::from(n),
                    ValueRef::Real(n) => Value::from(n),
                    ValueRef::Text(s) => {
                        Value::from(self.redactor.redact(&String::from_utf8_lossy(s)))
                    }
                    ValueRef::Blob(_) => return Err(MemoryError::QueryRejected),
                };
                bytes += serde_json::to_vec(&value)?.len() + usize::from(i != 0);
                if bytes > MAX_JSON {
                    out.truncated = true;
                    break 'rows;
                }
                values.push(value);
            }
            out.rows.push(values);
        }
        if start.elapsed() >= TIME_LIMIT {
            return Err(MemoryError::Timeout);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authorizer_is_independent_of_sql_prefix_filter() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MemoryDb::open(dir.path().join("db"))?;
        let mut c = readonly(&db.path)?;
        configure(&mut c, SandboxCallerScope::RemoteLlm, Instant::now())?;
        for sql in [
            "SELECT content FROM memories",
            "SELECT count(*) FROM memories",
            "INSERT INTO tasks(id) VALUES ('x')",
            "DELETE FROM tasks",
            "UPDATE tasks SET status='failed'",
            "CREATE TABLE bad(x)",
            "DROP TABLE tasks",
            "ALTER TABLE tasks ADD COLUMN x",
            "REINDEX idx_tasks_status_time",
            "ATTACH DATABASE ':memory:' AS other",
            "DETACH DATABASE main",
            "PRAGMA data_version",
            "ANALYZE",
            "BEGIN",
            "SAVEPOINT bad",
            "SELECT load_extension('x')",
            "SELECT printf('x')",
        ] {
            assert!(c.prepare(sql).is_err(), "authorizer accepted {sql}");
        }
        for (limit, max) in [
            (SQLITE_LIMIT_SQL_LENGTH, 8192),
            (SQLITE_LIMIT_LENGTH, 262144),
            (SQLITE_LIMIT_COMPOUND_SELECT, 5),
            (SQLITE_LIMIT_EXPR_DEPTH, 64),
            (SQLITE_LIMIT_VDBE_OP, 500000),
        ] {
            assert_eq!(c.limit(limit)?, max);
        }
        Ok(())
    }
}
