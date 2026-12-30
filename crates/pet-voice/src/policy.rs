//! Share one policy across voice routes using the same ledger.
use crate::{http::TIMEOUT, VoiceError};
use pet_core::{BillingSource, ProviderId, RouteTier};
use pet_security::{
    BudgetCheckResult, BudgetLedger, FallbackDecision, PermissionGateway, UsageRecord, UsageStatus,
};
use std::{
    future::Future,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub struct VoicePolicy<'a> {
    pub(crate) gateway: PermissionGateway<'a>,
    ledger: BudgetLedger<'a>,
    accounting_failed: Mutex<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceAttempt {
    pub preflight: Option<BudgetCheckResult>,
    pub after: Option<BudgetCheckResult>,
    pub error: Option<VoiceError>,
}

pub(crate) struct Charge<'a> {
    pub id: &'a ProviderId,
    pub billing: BillingSource,
    pub tokens: u64,
    pub cost: f64,
    pub fallback: Option<Fallback>,
}

pub(crate) struct Fallback {
    pub primary: BillingSource,
    pub allow_paid: bool,
}

impl<'a> VoicePolicy<'a> {
    pub fn new(ledger: BudgetLedger<'a>, gateway: PermissionGateway<'a>) -> Self {
        Self {
            ledger,
            gateway,
            accounting_failed: Mutex::new(false),
        }
    }

    fn check_fallback(&self, charge: &Charge<'_>) -> Result<(), VoiceError> {
        if let Some(fallback) = &charge.fallback {
            if self.gateway.fallback(
                fallback.primary,
                charge.billing,
                charge.id.as_str(),
                fallback.allow_paid,
                now(),
            ) != FallbackDecision::CheckCandidateBudget
            {
                return Err(VoiceError::PaidFallbackDenied);
            }
        }
        Ok(())
    }

    /// Serialize admission through accounting, rejecting competing dispatches.
    pub(crate) async fn run<T>(
        &self,
        charge: Charge<'_>,
        attempt: &mut VoiceAttempt,
        cancel: &CancellationToken,
        dispatch: impl Future<Output = Result<T, VoiceError>>,
    ) -> Result<T, VoiceError> {
        use VoiceError::AccountingUnavailable;
        if cancel.is_cancelled() {
            return Err(VoiceError::Cancelled);
        }
        let mut failed = self
            .accounting_failed
            .try_lock()
            .map_err(|_| VoiceError::Busy)?;
        if *failed || !charge.cost.is_finite() || charge.cost < 0. {
            return Err(AccountingUnavailable);
        }
        self.check_fallback(&charge)?;
        let mut record = UsageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            provider_id: charge.id.to_string(),
            billing_source: charge.billing,
            route_tier: if charge.billing == BillingSource::LocalFree {
                RouteTier::LocalDeterministic
            } else {
                RouteTier::FastBanter
            },
            input_tokens: 0,
            output_tokens: 0,
            estimated_cost_usd: 0.,
            status: UsageStatus::Error,
            created_at_ms: now(),
        };
        let check = self
            .ledger
            .preflight(&record)
            .map_err(|_| AccountingUnavailable)?;
        attempt.preflight = Some(check);
        if check >= BudgetCheckResult::RateLimited {
            return Err(VoiceError::Budget(check));
        }
        // Store reads may block long enough for an opt-in to expire or be revoked.
        self.check_fallback(&charge)?;

        // If the caller drops the future or the write fails, require reconciliation.
        *failed = true;
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(VoiceError::Cancelled),
            r = tokio::time::timeout(TIMEOUT, dispatch) => r.unwrap_or(Err(VoiceError::Timeout)),
        };
        if result.is_ok() {
            record.status = UsageStatus::Ok;
            record.input_tokens = charge.tokens;
            record.estimated_cost_usd = charge.cost;
        }
        self.ledger
            .store
            .append_usage(&record)
            .map_err(|_| AccountingUnavailable)?;
        attempt.after = Some(
            self.ledger
                .check(&record.provider_id, now())
                .map_err(|_| AccountingUnavailable)?,
        );
        *failed = false;
        result
    }
}
