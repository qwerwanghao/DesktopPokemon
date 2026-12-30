use crate::traits::*;
use pet_core::{BillingSource, ProviderId, RouteTier};
use pet_security::{
    BudgetCheckResult, BudgetLedger, FallbackDecision, PermissionGateway, UsageRecord, UsageStatus,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

pub struct OfflineDialogueFallback {
    lines: Vec<String>,
    cursor: usize,
}
impl OfflineDialogueFallback {
    /// Inject persona lines from soul.md. Shuffle without repeating at the boundary.
    pub fn new(mut lines: Vec<String>) -> Result<Self, ProviderError> {
        lines.retain(|l| !l.trim().is_empty());
        lines.sort();
        lines.dedup();
        if lines.len() < 2 {
            return Err(ProviderError::Configuration);
        }
        fastrand::shuffle(&mut lines);
        Ok(Self { lines, cursor: 0 })
    }
    pub fn next_line(&mut self) -> String {
        if self.cursor == self.lines.len() {
            let previous = self.lines.last().unwrap().clone();
            fastrand::shuffle(&mut self.lines);
            if self.lines[0] == previous {
                self.lines.swap(0, 1);
            }
            self.cursor = 0;
        }
        self.cursor += 1;
        self.lines[self.cursor - 1].clone()
    }
}

#[derive(Clone, Copy)]
pub struct ModelRoute<'a> {
    pub provider: &'a dyn ModelProvider,
    pub model: &'a str,
    pub input_usd_per_million: f64,
    pub output_usd_per_million: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Degradation {
    Budget(BudgetCheckResult),
    Provider(ProviderError),
    AccountingUnavailable,
    PaidFallbackDenied,
}
#[derive(Debug, Clone)]
pub struct Attempt {
    pub provider: ProviderId,
    pub billing_source: BillingSource,
    pub preflight: Option<BudgetCheckResult>,
    pub after: Option<BudgetCheckResult>,
    pub usage_estimated: bool,
    pub alert: Option<Degradation>,
}
#[derive(Debug)]
pub struct RoutedResponse {
    pub response: ChatResponse,
    pub offline: bool,
    pub attempts: Vec<Attempt>,
}

/// Keep one router per global ledger. Exclusive access spans preflight through
/// accounting, including a potential second, independently admitted attempt.
pub struct Router<'a> {
    pub fast: ModelRoute<'a>,
    pub strong: ModelRoute<'a>,
    pub fallback: Option<ModelRoute<'a>>,
    pub allow_paid_fallback: bool,
    ledger: BudgetLedger<'a>,
    gateway: PermissionGateway<'a>,
    dialogue: OfflineDialogueFallback,
    accounting_failed: bool,
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
impl<'a> Router<'a> {
    pub fn new(
        fast: ModelRoute<'a>,
        strong: ModelRoute<'a>,
        ledger: BudgetLedger<'a>,
        gateway: PermissionGateway<'a>,
        dialogue: OfflineDialogueFallback,
    ) -> Self {
        Self {
            fast,
            strong,
            ledger,
            gateway,
            dialogue,
            fallback: None,
            allow_paid_fallback: false,
            accounting_failed: false,
        }
    }
    pub async fn route(
        &mut self,
        tier: RouteTier,
        mut req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<RoutedResponse, ProviderError> {
        let mut attempts = vec![];
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let primary = match tier {
            RouteTier::LocalDeterministic => return Ok(self.local(attempts)),
            RouteTier::FastBanter => self.fast,
            RouteTier::StrongPlanner => self.strong,
        };
        for (index, route) in [Some(primary), self.fallback]
            .into_iter()
            .flatten()
            .enumerate()
        {
            if cancel.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            let descriptor = route.provider.descriptor();
            let mut attempt = Attempt {
                provider: descriptor.id.clone(),
                billing_source: descriptor.billing_source,
                preflight: None,
                after: None,
                usage_estimated: false,
                alert: None,
            };
            if index > 0
                && self.gateway.fallback(
                    primary.provider.descriptor().billing_source,
                    descriptor.billing_source,
                    descriptor.id.as_str(),
                    self.allow_paid_fallback,
                    now(),
                ) != FallbackDecision::CheckCandidateBudget
            {
                attempt.alert = Some(Degradation::PaidFallbackDenied);
                attempts.push(attempt);
                break;
            }
            req.model = route.model.into();
            let result = self.call(route, tier, &req, &cancel, &mut attempt).await;
            attempt.alert = result.as_ref().err().cloned();
            attempts.push(attempt);
            match result {
                Ok(response) => {
                    return Ok(RoutedResponse {
                        response,
                        attempts,
                        offline: false,
                    })
                }
                Err(Degradation::Provider(ProviderError::Cancelled)) => {
                    return Err(ProviderError::Cancelled)
                }
                Err(
                    Degradation::AccountingUnavailable
                    | Degradation::Provider(ProviderError::Privacy),
                ) => break,
                Err(_) => {}
            }
        }
        Ok(self.local(attempts))
    }
    fn local(&mut self, attempts: Vec<Attempt>) -> RoutedResponse {
        RoutedResponse {
            response: ChatResponse {
                text: self.dialogue.next_line(),
                ..Default::default()
            },
            attempts,
            offline: true,
        }
    }
    async fn call(
        &mut self,
        route: ModelRoute<'a>,
        tier: RouteTier,
        req: &ChatRequest,
        cancel: &CancellationToken,
        attempt: &mut Attempt,
    ) -> Result<ChatResponse, Degradation> {
        use Degradation::*;
        if self.accounting_failed {
            return Err(AccountingUnavailable);
        }
        if [route.input_usd_per_million, route.output_usd_per_million]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(Provider(ProviderError::Configuration));
        }
        let mut record = UsageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            provider_id: attempt.provider.to_string(),
            billing_source: attempt.billing_source,
            route_tier: tier,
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
            return Err(Budget(check));
        }
        // If this future is dropped or recording fails, fail closed until reconciliation.
        self.accounting_failed = true;
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(ProviderError::Cancelled),
            r=tokio::time::timeout(Duration::from_secs(60),route.provider.complete(req.clone(),cancel.child_token()))=>r.unwrap_or(Err(ProviderError::Timeout)),
        };
        if let Ok(response) = &result {
            record.status = UsageStatus::Ok;
            let usage = response
                .usage
                .filter(|u| u.input_tokens > 0 || u.output_tokens > 0)
                .unwrap_or_else(|| {
                    attempt.usage_estimated = true;
                    TokenUsage {
                        input_tokens: serde_json::json!(req).to_string().len() as u64,
                        output_tokens: (response.text.len()
                            + serde_json::json!(response.tool_calls).to_string().len())
                            as u64,
                    }
                });
            record.input_tokens = usage.input_tokens;
            record.output_tokens = usage.output_tokens;
            record.estimated_cost_usd = (usage.input_tokens as f64 * route.input_usd_per_million
                + usage.output_tokens as f64 * route.output_usd_per_million)
                / 1_000_000.;
        }
        self.ledger
            .store
            .append_usage(&record)
            .map_err(|_| AccountingUnavailable)?;
        self.accounting_failed = false;
        attempt.after = Some(
            self.ledger
                .check(&record.provider_id, now())
                .map_err(|_| AccountingUnavailable)?,
        );
        result.map_err(Provider)
    }
}
