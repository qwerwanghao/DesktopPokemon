//! [V1-Must] Trusted host repositories. No dynamic SQL or agent access.
use crate::{MemoryDb, Result};
use pet_security::{
    usage_buckets, PermissionGrantRecord, PermissionGrantStore, RetentionPolicy, StoreError,
    UsageLedgerStore, UsageRecord, UsageTotals,
};
use rusqlite::{params, Row};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

type StoreResult<T> = std::result::Result<T, StoreError>;

// Do not forward backend error strings or offending values to the Agent.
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

fn count(row: &Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    value
        .try_into()
        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

impl UsageLedgerStore for MemoryDb {
    fn append_usage(&self, r: &UsageRecord) -> StoreResult<()> {
        r.validate()?;
        let (day, month) = usage_buckets(r.created_at_ms)?;
        self.write().map_err(unavailable)?.execute(
            "INSERT INTO provider_usage_ledger(id,provider_id,billing_source,route_tier,input_tokens,output_tokens,
                estimated_cost_usd,day_bucket,month_bucket,status,created_at_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                r.id, r.provider_id, encode(r.billing_source)?, encode(r.route_tier)?,
                i64::try_from(r.input_tokens).map_err(unavailable)?,
                i64::try_from(r.output_tokens).map_err(unavailable)?,
                r.estimated_cost_usd, day, month, encode(r.status)?, r.created_at_ms,
            ],
        ).map_err(unavailable)?;
        Ok(())
    }
    fn usage_record(&self, id: &str) -> StoreResult<Option<UsageRecord>> {
        let c = self.read().map_err(unavailable)?;
        let mut stmt = c
            .prepare("SELECT * FROM provider_usage_ledger WHERE id=?1")
            .map_err(unavailable)?;
        let mut rows = stmt.query([id]).map_err(unavailable)?;
        let Some(r) = rows.next().map_err(unavailable)? else {
            return Ok(None);
        };
        Ok(Some(UsageRecord {
            id: r.get("id").map_err(unavailable)?,
            provider_id: r.get("provider_id").map_err(unavailable)?,
            billing_source: decode(r, "billing_source")?,
            route_tier: decode(r, "route_tier")?,
            input_tokens: r
                .get::<_, i64>("input_tokens")
                .map_err(unavailable)?
                .try_into()
                .map_err(unavailable)?,
            output_tokens: r
                .get::<_, i64>("output_tokens")
                .map_err(unavailable)?
                .try_into()
                .map_err(unavailable)?,
            estimated_cost_usd: r.get("estimated_cost_usd").map_err(unavailable)?,
            status: decode(r, "status")?,
            created_at_ms: r.get("created_at_ms").map_err(unavailable)?,
        }))
    }

    fn usage_totals(&self, provider: Option<&str>, now_ms: i64) -> StoreResult<UsageTotals> {
        let (day, month) = usage_buckets(now_ms)?;
        let (_, prior) = usage_buckets(now_ms - 3_600_000)?;
        // At midnight the previous month can still contribute to both rates.
        // Bound the scan by indexed bucket, not the lifetime of the ledger.
        self.read()
            .map_err(unavailable)?
            .query_row(
                "SELECT
                COALESCE(SUM(input_tokens+output_tokens) FILTER(WHERE day_bucket=?1),0),
                COALESCE(SUM(input_tokens+output_tokens) FILTER(WHERE month_bucket=?2),0),
                TOTAL(estimated_cost_usd) FILTER(WHERE day_bucket=?1),
                TOTAL(estimated_cost_usd) FILTER(WHERE month_bucket=?2),
                COUNT(*) FILTER(WHERE created_at_ms>?4),
                COUNT(*) FILTER(WHERE created_at_ms>?5)
             FROM provider_usage_ledger WHERE month_bucket IN (?2,?3) AND created_at_ms<=?6
                AND (?7 IS NULL OR provider_id=?7) AND status IN ('ok','error')",
                params![
                    day,
                    month,
                    prior,
                    now_ms - 60_000,
                    now_ms - 3_600_000,
                    now_ms,
                    provider
                ],
                |r| {
                    Ok(UsageTotals {
                        daily_tokens: count(r, 0)?,
                        monthly_tokens: count(r, 1)?,
                        daily_usd: r.get(2)?,
                        monthly_usd: r.get(3)?,
                        rpm: count(r, 4)?,
                        rph: count(r, 5)?,
                    })
                },
            )
            .map_err(unavailable)
    }
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct PruneReport {
    pub presence_sessions: usize,
    pub tool_calls: usize,
    pub messages: usize,
}
impl MemoryDb {
    /// Leave open sessions, running calls, conversations and all memories intact.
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
}
