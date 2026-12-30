use pet_core::{
    BillingSource::{self, *},
    ProviderId, RiskLevel,
    RouteTier::*,
};
use pet_providers::*;
use pet_security::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio_util::sync::CancellationToken;

struct Fake {
    descriptor: ProviderDescriptor,
    fail: bool,
    calls: AtomicUsize,
}
impl Fake {
    fn new(name: &str, billing_source: BillingSource, fail: bool) -> Self {
        let mut descriptor =
            OllamaProvider::new(ProviderId::new(name).unwrap(), "http://localhost")
                .unwrap()
                .descriptor()
                .clone();
        descriptor.billing_source = billing_source;
        Self {
            descriptor,
            fail,
            calls: AtomicUsize::new(0),
        }
    }
    fn route(&self) -> ModelRoute<'_> {
        ModelRoute {
            provider: self,
            model: "tiny",
            input_usd_per_million: 1.,
            output_usd_per_million: 2.,
        }
    }
    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
#[async_trait::async_trait]
impl ModelProvider for Fake {
    fn descriptor(&self) -> &ProviderDescriptor {
        &self.descriptor
    }
    async fn health_check(&self, _: CancellationToken) -> Result<(), ProviderError> {
        Ok(())
    }
    async fn complete(
        &self,
        r: ChatRequest,
        _: CancellationToken,
    ) -> Result<ChatResponse, ProviderError> {
        assert_eq!(r.model, "tiny");
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            return Err(ProviderError::Timeout);
        }
        Ok(ChatResponse {
            text: "online".into(),
            usage: Some(TokenUsage {
                input_tokens: 6,
                output_tokens: 2,
            }),
            ..Default::default()
        })
    }
    async fn stream(
        &self,
        r: ChatRequest,
        t: CancellationToken,
        _: DeltaSink,
    ) -> Result<ChatResponse, ProviderError> {
        self.complete(r, t).await
    }
}

fn dialogue() -> OfflineDialogueFallback {
    OfflineDialogueFallback::new(vec!["a".into(), "b".into(), "c".into()]).unwrap()
}
fn request() -> ChatRequest {
    ChatRequest::new(
        "unused",
        vec![ChatMessage::new(
            MessageRole::User,
            "hello",
            DataClass::NormalMemory,
        )],
    )
}
fn grant() -> PermissionGrantRecord {
    PermissionGrantRecord {
        id: "optin".into(),
        scope_type: GrantScope::PaidFallbackOptIn,
        scope_pattern: "paid".into(),
        risk_level: RiskLevel::L2,
        decision: GrantDecision::Allow,
        note: None,
        expires_at_ms: None,
        created_at_ms: 1,
    }
}

#[tokio::test]
async fn deterministic_and_failure_budget_rate_denials_never_charge() {
    for billing in [LocalFree, SubscriptionCli] {
        for limits in [
            BudgetLimits::default(),
            BudgetLimits {
                rpm: Some(0),
                ..Default::default()
            },
            BudgetLimits {
                rph: Some(0),
                ..Default::default()
            },
            BudgetLimits {
                monthly_tokens: Some(0),
                ..Default::default()
            },
        ] {
            let free = Fake::new("free", billing, true);
            let paid = Fake::new("paid", ApiPayAsYouGo, false);
            let store = InMemoryUsageLedgerStore::default();
            let grants = InMemoryGrantStore::default();
            grants.save_grant(&grant()).unwrap();
            let mut ledger = BudgetLedger::new(&store, Default::default());
            ledger.per_provider.insert("free".into(), limits);
            let mut router = Router::new(
                free.route(),
                free.route(),
                ledger,
                PermissionGateway::new(&grants),
                dialogue(),
            );
            router.fallback = Some(paid.route());
            let local = router
                .route(LocalDeterministic, request(), CancellationToken::new())
                .await
                .unwrap();
            assert!(local.attempts.is_empty());
            assert_eq!(free.count(), 0);
            let mut previous = local.response.text;
            for _ in 0..7 {
                let r = router
                    .route(FastBanter, request(), CancellationToken::new())
                    .await
                    .unwrap();
                assert!(r.offline);
                assert_ne!(r.response.text, previous);
                previous = r.response.text;
                assert_eq!(r.attempts[1].alert, Some(Degradation::PaidFallbackDenied));
                let check = limits.check(Default::default());
                assert_eq!(r.attempts[0].preflight, Some(check));
                if check == BudgetCheckResult::Allowed {
                    assert_eq!(
                        r.attempts[0].alert,
                        Some(Degradation::Provider(ProviderError::Timeout))
                    );
                } else {
                    assert_eq!(r.attempts[0].alert, Some(Degradation::Budget(check)));
                    assert_eq!(free.count(), 0);
                }
            }
            assert_eq!(paid.count(), 0);
        }
    }
}
#[tokio::test]
async fn explicit_live_grant_only_and_bounded_fallback_warns_then_blocks() {
    let primary = Fake::new("primary", SubscriptionCli, true);
    let paid = Fake::new("paid", ApiPayAsYouGo, false);
    let store = InMemoryUsageLedgerStore::default();
    let grants = InMemoryGrantStore::default();
    let mut ledger = BudgetLedger::new(&store, Default::default());
    ledger.per_provider.insert(
        "paid".into(),
        BudgetLimits {
            daily_tokens: Some(10),
            ..Default::default()
        },
    );
    let mut router = Router::new(
        primary.route(),
        primary.route(),
        ledger,
        PermissionGateway::new(&grants),
        dialogue(),
    );
    router.allow_paid_fallback = true;
    router.fallback = Some(paid.route());
    grants
        .save_grant(&PermissionGrantRecord {
            expires_at_ms: Some(2),
            ..grant()
        })
        .unwrap();
    assert!(
        router
            .route(StrongPlanner, request(), CancellationToken::new())
            .await
            .unwrap()
            .offline
    );
    assert_eq!(paid.count(), 0);
    grants.save_grant(&grant()).unwrap();
    let r = router
        .route(StrongPlanner, request(), CancellationToken::new())
        .await
        .unwrap();
    assert!(!r.offline);
    assert_eq!(
        r.attempts[1].after,
        Some(BudgetCheckResult::AllowedWithWarning80Pct)
    );
    let r = router
        .route(StrongPlanner, request(), CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        r.attempts[1].preflight,
        Some(BudgetCheckResult::AllowedWithWarning80Pct)
    );
    assert_eq!(r.attempts[1].after, Some(BudgetCheckResult::Blocked100Pct));
    assert!(
        router
            .route(StrongPlanner, request(), CancellationToken::new())
            .await
            .unwrap()
            .offline
    );
    assert_eq!(paid.count(), 2);
}
