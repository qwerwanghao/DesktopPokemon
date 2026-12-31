use crate::{PermissionGateway, Redactor, StoreError};
use pet_core::{BillingSource, RouteTier};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageStatus {
    Ok,
    Error,
    RateLimited,
    BudgetBlocked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsageRecord {
    pub id: String,
    pub provider_id: String,
    pub billing_source: BillingSource,
    pub route_tier: RouteTier,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_usd: f64,
    pub status: UsageStatus,
    pub created_at_ms: i64,
}

/// Always use UTC for both stores. Never trust caller-supplied bucket names.
pub fn usage_buckets(ms: i64) -> Result<(String, String), StoreError> {
    let date = time::OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000))
        .map_err(|_| StoreError::Invalid)?
        .date();
    let month = format!("{:04}-{:02}", date.year(), date.month() as u8);
    Ok((format!("{month}-{:02}", date.day()), month))
}
impl UsageRecord {
    pub fn validate(&self) -> Result<(), StoreError> {
        if [self.id.as_str(), self.provider_id.as_str()]
            .into_iter()
            .any(|s| s.trim().is_empty() || Redactor::default().redact(s) != s)
            || !self.estimated_cost_usd.is_finite()
            || self.estimated_cost_usd < 0.
            || self.input_tokens.saturating_add(self.output_tokens) > i64::MAX as u64
            || (self.blocked()
                && (self.input_tokens > 0
                    || self.output_tokens > 0
                    || self.estimated_cost_usd != 0.))
        {
            return Err(StoreError::Invalid);
        }
        usage_buckets(self.created_at_ms)?;
        Ok(())
    }
    fn blocked(&self) -> bool {
        matches!(
            self.status,
            UsageStatus::RateLimited | UsageStatus::BudgetBlocked
        )
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize)]
pub struct UsageTotals {
    pub daily_tokens: u64,
    pub monthly_tokens: u64,
    pub daily_usd: f64,
    pub monthly_usd: f64,
    pub rpm: u64,
    pub rph: u64,
}

pub trait UsageLedgerStore: Send + Sync {
    fn append_usage(&self, record: &UsageRecord) -> Result<(), StoreError>;
    fn usage_record(&self, id: &str) -> Result<Option<UsageRecord>, StoreError>;
    /// None selects the global ledger. Rate windows are (now-duration, now].
    fn usage_totals(&self, provider: Option<&str>, now_ms: i64) -> Result<UsageTotals, StoreError>;
}
#[derive(Default)]
pub struct InMemoryUsageLedgerStore(Mutex<Vec<UsageRecord>>);
impl UsageLedgerStore for InMemoryUsageLedgerStore {
    fn append_usage(&self, r: &UsageRecord) -> Result<(), StoreError> {
        r.validate()?;
        let mut rows = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        if rows.iter().any(|row| row.id == r.id) {
            return Err(StoreError::Invalid);
        }
        rows.push(r.clone());
        Ok(())
    }
    fn usage_record(&self, id: &str) -> Result<Option<UsageRecord>, StoreError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .iter()
            .find(|r| r.id == id)
            .cloned())
    }
    fn usage_totals(&self, provider: Option<&str>, now_ms: i64) -> Result<UsageTotals, StoreError> {
        let (day, month) = usage_buckets(now_ms)?;
        // Compensated summation keeps decimal charges at their thresholds
        // (SQLite TOTAL also uses compensated summation).
        fn add(sum: &mut f64, correction: &mut f64, cost: f64) {
            let y = cost - *correction;
            let next = *sum + y;
            *correction = (next - *sum) - y;
            *sum = next;
        }
        let mut daily_error = 0.;
        let mut monthly_error = 0.;
        let mut total = UsageTotals::default();
        for r in self.0.lock().map_err(|_| StoreError::Unavailable)?.iter() {
            if r.blocked()
                || r.created_at_ms > now_ms
                || provider.is_some_and(|id| id != r.provider_id)
            {
                continue;
            }
            let (d, m) = usage_buckets(r.created_at_ms)?;
            let tokens = r.input_tokens + r.output_tokens;
            if day == d {
                total.daily_tokens = total.daily_tokens.saturating_add(tokens);
                add(&mut total.daily_usd, &mut daily_error, r.estimated_cost_usd);
            }
            if month == m {
                total.monthly_tokens = total.monthly_tokens.saturating_add(tokens);
                add(
                    &mut total.monthly_usd,
                    &mut monthly_error,
                    r.estimated_cost_usd,
                );
            }
            total.rpm += u64::from(r.created_at_ms > now_ms - 60_000);
            total.rph += u64::from(r.created_at_ms > now_ms - 3_600_000);
        }
        Ok(total)
    }
}

#[derive(Clone, Copy, Default, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetLimits {
    pub daily_tokens: Option<u64>,
    pub monthly_tokens: Option<u64>,
    pub daily_usd: Option<f64>,
    pub monthly_usd: Option<f64>,
    pub rpm: Option<u64>,
    pub rph: Option<u64>,
}

/// Ordered by severity for combining independent global and provider checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BudgetCheckResult {
    Allowed,
    AllowedWithWarning80Pct,
    RateLimited,
    Blocked100Pct,
}
use BudgetCheckResult::*;

impl BudgetLimits {
    pub fn check(&self, t: UsageTotals) -> BudgetCheckResult {
        let mut result = Allowed;
        for (used, limit, blocked) in [
            (t.rpm, self.rpm, RateLimited),
            (t.rph, self.rph, RateLimited),
            (t.daily_tokens, self.daily_tokens, Blocked100Pct),
            (t.monthly_tokens, self.monthly_tokens, Blocked100Pct),
        ] {
            if let Some(limit) = limit {
                if used >= limit {
                    result = result.max(blocked)
                } else if u128::from(used) * 5 >= u128::from(limit) * 4 {
                    result = result.max(AllowedWithWarning80Pct)
                }
            }
        }
        for (used, limit) in [
            (t.daily_usd, self.daily_usd),
            (t.monthly_usd, self.monthly_usd),
        ] {
            if let Some(limit) = limit {
                // Round toward the safe side by one representable step where
                // decimal costs or the 80% threshold are inexact in binary.
                if !limit.is_finite() || !used.is_finite() || used < 0. || used >= limit.next_down()
                {
                    return Blocked100Pct;
                }
                if used >= (limit * 0.8).next_down() {
                    result = result.max(AllowedWithWarning80Pct)
                }
            }
        }
        result
    }
}

pub struct BudgetLedger<'a> {
    pub store: &'a dyn UsageLedgerStore,
    pub global: BudgetLimits,
    pub per_provider: HashMap<String, BudgetLimits>,
}
impl<'a> BudgetLedger<'a> {
    pub fn new(store: &'a dyn UsageLedgerStore, global: BudgetLimits) -> Self {
        Self {
            store,
            global,
            per_provider: HashMap::new(),
        }
    }
    /// Snapshot check. The router must serialize admission and accounting for
    /// concurrent calls. A storage error must never be treated as authorization.
    pub fn check(&self, provider: &str, now_ms: i64) -> Result<BudgetCheckResult, StoreError> {
        let mut result = self.global.check(self.store.usage_totals(None, now_ms)?);
        if let Some(limits) = self.per_provider.get(provider) {
            result = result.max(limits.check(self.store.usage_totals(Some(provider), now_ms)?));
        }
        Ok(result)
    }

    /// Record locally blocked attempts without charging them to either window.
    /// The caller appends actual usage only after an admitted request.
    pub fn preflight(&self, attempt: &UsageRecord) -> Result<BudgetCheckResult, StoreError> {
        attempt.validate()?;
        let result = self.check(&attempt.provider_id, attempt.created_at_ms)?;
        let status = match result {
            RateLimited => UsageStatus::RateLimited,
            Blocked100Pct => UsageStatus::BudgetBlocked,
            _ => return Ok(result),
        };
        self.store.append_usage(&UsageRecord {
            status,
            input_tokens: 0,
            output_tokens: 0,
            estimated_cost_usd: 0.,
            ..attempt.clone()
        })?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackDecision {
    CheckCandidateBudget,
    OfflineLocalTemplateWithAlert,
}

pub fn evaluate_fallback(
    primary: BillingSource,
    candidate: BillingSource,
    allow_paid_fallback: bool,
    has_explicit_paid_opt_in: bool,
) -> FallbackDecision {
    use BillingSource::*;
    // A new pay-as-you-go endpoint always needs consent, even from another paid API.
    match (primary, candidate) {
        (_, ApiPayAsYouGo) if !(allow_paid_fallback && has_explicit_paid_opt_in) => {
            FallbackDecision::OfflineLocalTemplateWithAlert
        }
        _ => FallbackDecision::CheckCandidateBudget,
    }
}

impl PermissionGateway<'_> {
    pub fn fallback(
        &self,
        primary: BillingSource,
        candidate: BillingSource,
        provider: &str,
        allow_paid_fallback: bool,
        now_ms: i64,
    ) -> FallbackDecision {
        let opted_in = allow_paid_fallback
            && candidate == BillingSource::ApiPayAsYouGo
            && self.has_paid_opt_in(provider, now_ms).unwrap_or(false);
        evaluate_fallback(primary, candidate, allow_paid_fallback, opted_in)
    }
}
