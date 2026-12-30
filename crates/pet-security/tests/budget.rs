use pet_core::{BillingSource::*, RouteTier};
use pet_security::{BudgetCheckResult::*, FallbackDecision::*, *};

fn usage(id: &str, provider: &str, time: i64) -> UsageRecord {
    UsageRecord {
        id: id.into(),
        provider_id: provider.into(),
        billing_source: ApiPayAsYouGo,
        route_tier: RouteTier::FastBanter,
        input_tokens: 6,
        output_tokens: 2,
        estimated_cost_usd: 0.8,
        status: UsageStatus::Ok,
        created_at_ms: time,
    }
}

#[test]
fn daily_monthly_global_and_provider() -> Result<(), StoreError> {
    let store = InMemoryUsageLedgerStore::default();
    let mut ledger = BudgetLedger::new(
        &store,
        BudgetLimits {
            monthly_tokens: Some(20),
            ..Default::default()
        },
    );
    ledger.per_provider.insert(
        "a".into(),
        BudgetLimits {
            daily_usd: Some(1.),
            ..Default::default()
        },
    );
    assert_eq!(ledger.check("a", 0)?, Allowed);
    store.append_usage(&usage("1", "a", 0))?;
    assert_eq!(ledger.check("a", 0)?, AllowedWithWarning80Pct);
    assert_eq!(ledger.check("b", 0)?, Allowed);
    store.append_usage(&usage("2", "a", 0))?;
    assert_eq!(ledger.preflight(&usage("3", "a", 0))?, Blocked100Pct);
    assert_eq!(
        store.usage_record("3")?.unwrap().status,
        UsageStatus::BudgetBlocked
    );
    assert_eq!(ledger.check("b", 0)?, AllowedWithWarning80Pct);
    assert_eq!(ledger.check("a", 86_400_000)?, AllowedWithWarning80Pct);
    store.append_usage(&usage("4", "b", 1))?;
    assert_eq!(ledger.check("other", 1)?, Blocked100Pct);
    assert_eq!(ledger.check("a", 31 * 86_400_000)?, Allowed);
    let totals = store.usage_totals(None, 1)?;
    assert_eq!(totals.rpm, 3);
    assert_eq!(
        BudgetLimits {
            monthly_usd: Some(3.),
            ..Default::default()
        }
        .check(totals),
        AllowedWithWarning80Pct
    );
    assert_eq!(
        BudgetLimits {
            daily_tokens: Some(24),
            ..Default::default()
        }
        .check(totals),
        Blocked100Pct
    );
    assert!(store
        .append_usage(&UsageRecord {
            estimated_cost_usd: f64::NAN,
            ..usage("x", "a", 0)
        })
        .is_err());
    Ok(())
}

#[test]
fn sliding_windows_exclude_blocks_and_expire_at_boundary() -> Result<(), StoreError> {
    let store = InMemoryUsageLedgerStore::default();
    let ledger = BudgetLedger::new(
        &store,
        BudgetLimits {
            rpm: Some(1),
            rph: Some(2),
            ..Default::default()
        },
    );
    store.append_usage(&usage("a", "p", 0))?;
    assert_eq!(ledger.preflight(&usage("b", "p", 59_999))?, RateLimited);
    assert_eq!(
        store.usage_record("b")?.unwrap().status,
        UsageStatus::RateLimited
    );
    assert_eq!(ledger.check("p", 60_000)?, Allowed);
    store.append_usage(&UsageRecord {
        status: UsageStatus::Error,
        ..usage("c", "p", 60_000)
    })?;
    assert_eq!(ledger.check("p", 3_599_999)?, RateLimited);
    assert_eq!(ledger.check("p", 3_600_000)?, Allowed);
    Ok(())
}

#[test]
fn explicit_paid_opt_in_is_scoped_and_revocable() -> Result<(), StoreError> {
    let store = InMemoryGrantStore::default();
    let gateway = PermissionGateway::new(&store);
    for primary in [LocalFree, SubscriptionCli, ApiPayAsYouGo] {
        for enabled in [false, true] {
            for grant in [false, true] {
                assert_eq!(
                    evaluate_fallback(primary, ApiPayAsYouGo, enabled, grant),
                    if enabled && grant {
                        CheckCandidateBudget
                    } else {
                        OfflineLocalTemplateWithAlert
                    }
                );
            }
        }
    }
    let grant = PermissionGrantRecord {
        id: "allow".into(),
        scope_type: GrantScope::PaidFallbackOptIn,
        scope_pattern: "p".into(),
        risk_level: pet_core::RiskLevel::L2,
        decision: GrantDecision::Allow,
        note: None,
        created_at_ms: 0,
        expires_at_ms: Some(20),
    };
    store.save_grant(&grant)?;
    let check = |id, enabled, now| gateway.fallback(LocalFree, ApiPayAsYouGo, id, enabled, now);
    assert_eq!(check("p", true, 1), CheckCandidateBudget);
    assert_eq!(check("q", true, 1), OfflineLocalTemplateWithAlert);
    assert_eq!(check("p", false, 1), OfflineLocalTemplateWithAlert);
    assert_eq!(check("p", true, 20), OfflineLocalTemplateWithAlert);
    store.save_grant(&PermissionGrantRecord {
        id: "deny".into(),
        decision: GrantDecision::Deny,
        ..grant
    })?;
    assert_eq!(check("p", true, 1), OfflineLocalTemplateWithAlert);
    Ok(())
}

#[test]
fn decimal_charges_reach_exact_thresholds() -> Result<(), StoreError> {
    let store = InMemoryUsageLedgerStore::default();
    let ledger = BudgetLedger::new(
        &store,
        BudgetLimits {
            daily_usd: Some(1.0),
            ..Default::default()
        },
    );
    for i in 1..=10 {
        store.append_usage(&UsageRecord {
            estimated_cost_usd: 0.1,
            ..usage(&i.to_string(), "p", 0)
        })?;
        assert_eq!(
            ledger.check("p", 0)?,
            match i {
                10 => Blocked100Pct,
                8 | 9 => AllowedWithWarning80Pct,
                _ => Allowed,
            }
        );
    }
    Ok(())
}
