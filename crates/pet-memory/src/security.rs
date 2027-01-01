//! [V1-Must] Trusted host repositories. No dynamic SQL or agent access.
use crate::{MemoryDb, MemoryError, Result};
use pet_security::{PermissionGrantRecord, PermissionGrantStore, RetentionPolicy, StoreError};
use rusqlite::{params, Row};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};

type StoreResult<T> = std::result::Result<T, StoreError>;

// Do not forward backend error strings or offending values to callers.
fn unavailable<T>(_: T) -> StoreError {
    StoreError::Unavailable
}
fn encode(v: impl Serialize) -> StoreResult<String> {
    match serde_json::to_value(v).map_err(unavailable)? {
        Value::String(s) => Ok(s),
        _ => Err(StoreError::Invalid),
    }
}
fn decode<T: DeserializeOwned>(r: &Row<'_>, col: &str) -> StoreResult<T> {
    serde_json::from_value(Value::String(r.get(col).map_err(unavailable)?)).map_err(unavailable)
}

impl PermissionGrantStore for MemoryDb {
    fn save_grant(&self, g: &PermissionGrantRecord) -> StoreResult<()> {
        g.validate()?;
        let note = g.note.as_deref().map(|s| self.redactor.redact(s));
        self.write().map_err(unavailable)?.execute(
            "INSERT INTO permission_grants(id,scope_type,scope_pattern,risk_level,decision,note,expires_at_ms,created_at_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET scope_type=excluded.scope_type,scope_pattern=excluded.scope_pattern,
             risk_level=excluded.risk_level,decision=excluded.decision,note=excluded.note,
             expires_at_ms=excluded.expires_at_ms,created_at_ms=excluded.created_at_ms",
            params![
                g.id, encode(g.scope_type)?, g.scope_pattern, encode(g.risk_level)?,
                encode(g.decision)?, note, g.expires_at_ms, g.created_at_ms,
            ],
        ).map_err(unavailable)?;
        Ok(())
    }

    fn revoke_grant(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .write()
            .map_err(unavailable)?
            .execute("DELETE FROM permission_grants WHERE id=?1", [id])
            .map_err(unavailable)?
            == 1)
    }
    fn active_grants(&self, now_ms: i64) -> StoreResult<Vec<PermissionGrantRecord>> {
        let c = self.read().map_err(unavailable)?;
        let mut stmt = c
            .prepare(
                "SELECT * FROM permission_grants WHERE created_at_ms<=?1
            AND (expires_at_ms IS NULL OR expires_at_ms>?1) ORDER BY id",
            )
            .map_err(unavailable)?;
        let mut rows = stmt.query([now_ms]).map_err(unavailable)?;
        let mut grants = Vec::new();
        while let Some(r) = rows.next().map_err(unavailable)? {
            grants.push(PermissionGrantRecord {
                id: r.get("id").map_err(unavailable)?,
                scope_type: decode(r, "scope_type")?,
                scope_pattern: r.get("scope_pattern").map_err(unavailable)?,
                risk_level: decode(r, "risk_level")?,
                decision: decode(r, "decision")?,
                note: r.get("note").map_err(unavailable)?,
                expires_at_ms: r.get("expires_at_ms").map_err(unavailable)?,
                created_at_ms: r.get("created_at_ms").map_err(unavailable)?,
            });
        }
        Ok(grants)
    }
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct PruneReport {
    pub presence_sessions: usize,
    pub tool_calls: usize,
    pub messages: usize,
}

impl MemoryDb {
    /// Leave open sessions, running calls, rules, and legacy memories intact.
    /// The migration's messages_ad trigger updates FTS in this same transaction.
    pub fn prune_expired_telemetry(
        &self,
        policy: &RetentionPolicy,
        now_ms: i64,
    ) -> Result<PruneReport> {
        let [presence, tools, messages] = policy.cutoffs(now_ms);
        let mut writer = self.write()?;
        let tx = crate::engine::write_tx(&mut writer)?;
        let report = PruneReport {
            presence_sessions: tx.execute(
                "DELETE FROM presence_sessions WHERE ended_at_ms<?1",
                [presence],
            )?,
            tool_calls: tx.execute(
                "DELETE FROM tool_calls WHERE status<>'running' AND finished_at_ms<?1",
                [tools],
            )?,
            messages: tx.execute("DELETE FROM messages WHERE created_at_ms<?1", [messages])?,
        };
        tx.commit()?;
        Ok(report)
    }

    /// Export redacted core tables (pet state, reminder rules, recent task runs,
    /// presence sessions, and audit events) for user privacy review and migration.
    pub fn export_core_data(&self) -> Result<String> {
        let conn = self.read()?;
        let pet_states: Vec<Value> = conn
            .prepare("SELECT pet_id, valence, arousal, primary_emotion, energy, bond_score, compliance_streak, updated_at_ms FROM pet_state ORDER BY pet_id")?
            .query_map([], |r| {
                Ok(json!({
                    "pet_id": r.get::<_, String>(0)?,
                    "valence": r.get::<_, f64>(1)?,
                    "arousal": r.get::<_, f64>(2)?,
                    "primary_emotion": r.get::<_, String>(3)?,
                    "energy": r.get::<_, f64>(4)?,
                    "bond_score": r.get::<_, f64>(5)?,
                    "compliance_streak": r.get::<_, i64>(6)?,
                    "updated_at_ms": r.get::<_, i64>(7)?,
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let rules: Vec<Value> = conn
            .prepare("SELECT id, rule_type, title, schedule_json, enabled, last_triggered_ms, next_due_ms, updated_at_ms FROM rules ORDER BY id")?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "rule_type": r.get::<_, String>(1)?,
                    "title": r.get::<_, String>(2)?,
                    "schedule_json": serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or(Value::Null),
                    "enabled": r.get::<_, bool>(4)?,
                    "last_triggered_ms": r.get::<_, Option<i64>>(5)?,
                    "next_due_ms": r.get::<_, Option<i64>>(6)?,
                    "updated_at_ms": r.get::<_, i64>(7)?,
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let presence: Vec<Value> = conn
            .prepare("SELECT id, state, confidence, started_at_ms, ended_at_ms FROM presence_sessions ORDER BY started_at_ms DESC LIMIT 500")?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "state": r.get::<_, String>(1)?,
                    "confidence": r.get::<_, f64>(2)?,
                    "started_at_ms": r.get::<_, i64>(3)?,
                    "ended_at_ms": r.get::<_, Option<i64>>(4)?,
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let task_runs: Vec<Value> = conn
            .prepare("SELECT id, task_id, status, verification_class, escalation_rung, started_at_ms, finished_at_ms FROM task_runs ORDER BY started_at_ms DESC LIMIT 500")?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "task_id": r.get::<_, String>(1)?,
                    "status": r.get::<_, String>(2)?,
                    "verification_class": r.get::<_, Option<String>>(3)?,
                    "escalation_rung": r.get::<_, i64>(4)?,
                    "started_at_ms": r.get::<_, i64>(5)?,
                    "finished_at_ms": r.get::<_, Option<i64>>(6)?,
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let audits: Vec<Value> = conn
            .prepare("SELECT id, category, severity, actor, summary_redacted, created_at_ms FROM audit_events ORDER BY created_at_ms DESC LIMIT 500")?
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "category": r.get::<_, String>(1)?,
                    "severity": r.get::<_, String>(2)?,
                    "actor": r.get::<_, String>(3)?,
                    "summary_redacted": r.get::<_, String>(4)?,
                    "created_at_ms": r.get::<_, i64>(5)?,
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let bundle = crate::redact::json(
            &json!({
                "pet_states": pet_states,
                "rules": rules,
                "presence_sessions": presence,
                "task_runs": task_runs,
                "audit_events": audits,
            }),
            &*self.redactor,
        );
        let text = serde_json::to_string_pretty(&bundle)?;
        pet_security::validate_export_bundle_clean(&text).map_err(MemoryError::Invalid)?;
        Ok(text)
    }
}
