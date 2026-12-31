use super::*;
use serde::de::DeserializeOwned;
use serde_json::{from_value, json, to_value, Value};
use std::fmt::Debug;

fn assert_wire<T: Serialize + DeserializeOwned + Debug + PartialEq>(value: T, expected: Value) {
    assert_eq!(to_value(&value).unwrap(), expected);
    assert_eq!(from_value::<T>(expected).unwrap(), value);
}

#[test]
fn ids_validate_both_at_construction_and_on_input() {
    macro_rules! check_id {
        ($id:ident) => {
            for invalid in ["", "  ", "\t\n\u{3000}"] {
                let error = $id::new(invalid).unwrap_err();
                assert_wire(error, json!({"code":"empty_id","kind":stringify!($id)}));
                assert!(from_value::<$id>(json!(invalid)).is_err());
            }
            let id = $id::new(" key-猫 ").unwrap();
            assert_eq!(id.as_str(), " key-猫 ");
            assert_wire(id, json!(" key-猫 "));
        };
    }
    check_id!(PetId);
    check_id!(ProviderId);
    check_id!(RuleId);
    check_id!(TaskId);
    check_id!(IdempotencyKey);
}

#[test]
fn persisted_enum_names() {
    assert_wire(RiskLevel::L0, json!("L0"));
    assert_wire(RiskLevel::L1, json!("L1"));
    assert_wire(RiskLevel::L1OptIn, json!("L1_OPT_IN"));
    assert_wire(RiskLevel::L2, json!("L2"));
    assert_wire(VerificationClass::UserConfirmed, json!("user_confirmed"));
    assert_wire(VerificationClass::SystemInferred, json!("system_inferred"));
    assert_wire(
        VerificationClass::CountdownCompleted,
        json!("countdown_completed"),
    );
    assert_wire(VerificationClass::Skipped, json!("skipped"));
    assert_wire(VerificationClass::Unverifiable, json!("unverifiable"));
    assert_wire(VerificationClass::NotApplicable, json!("not_applicable"));
    assert_wire(RouteTier::LocalDeterministic, json!("local_deterministic"));
    assert_wire(RouteTier::FastBanter, json!("fast_banter"));
    assert_wire(RouteTier::StrongPlanner, json!("strong_planner"));
    assert_wire(BillingSource::ApiPayAsYouGo, json!("api_pay_as_you_go"));
    assert_wire(BillingSource::SubscriptionCli, json!("subscription_cli"));
    assert_wire(BillingSource::LocalFree, json!("local_free"));
    assert_wire(InterventionMode::Gentle, json!("gentle"));
    assert_wire(InterventionMode::Standard, json!("standard"));
    assert_wire(InterventionMode::Strict, json!("strict"));
    assert_wire(InterventionMode::SelfDiscipline, json!("self_discipline"));
    assert_wire(InterventionMode::Dnd, json!("dnd"));
    assert_wire(InterventionMode::Custom, json!("custom"));
    assert_wire(PresenceState::Present, json!("Present"));
    assert_wire(PresenceState::LikelyPresent, json!("LikelyPresent"));
    assert_wire(PresenceState::LikelyAway, json!("LikelyAway"));
    assert_wire(PresenceState::Away, json!("Away"));
    assert_wire(PresenceState::Locked, json!("Locked"));
    assert_wire(PresenceState::Suspended, json!("Suspended"));
    assert_wire(PresenceState::Unknown, json!("Unknown"));
    assert!(from_value::<RiskLevel>(json!("L3")).is_err());
}

#[test]
fn config_defaults_and_partial_input_keep_both_opt_ins_off() {
    let defaults = AppConfig::default();
    assert_eq!(from_value::<AppConfig>(json!({})).unwrap(), defaults);
    assert_wire(
        defaults.clone(),
        json!({
            "config_version": CURRENT_CONFIG_VERSION,
            "allow_paid_fallback": false,
            "lock_screen_opt_in": false,
            "intervention_mode": "standard"
        }),
    );
    let partial = from_value::<AppConfig>(json!({"intervention_mode":"strict"})).unwrap();
    assert_eq!(
        partial,
        AppConfig {
            intervention_mode: InterventionMode::Strict,
            ..defaults
        }
    );
    assert!(from_value::<AppConfig>(json!({"lock_screen_opt_in": "true"})).is_err());
}

#[test]
fn ipc_metadata_contract() {
    assert_wire(
        AppInfo {
            name: "DesktopPokemonPet".into(),
            version: "0.1.0".into(),
            config_version: CURRENT_CONFIG_VERSION,
            allow_paid_fallback: false,
            crates: vec![CRATE_NAME.into()],
        },
        json!({
            "name":"DesktopPokemonPet", "version":"0.1.0", "config_version": CURRENT_CONFIG_VERSION,
            "allow_paid_fallback":false, "crates":["pet-core"]
        }),
    );
}

#[test]
fn event_preserves_negative_verification() {
    assert_wire(
        DomainEvent::TaskVerificationRecorded {
            task_id: TaskId::new("task-1").unwrap(),
            class: VerificationClass::Unverifiable,
        },
        json!({"type":"task_verification_recorded","task_id":"task-1","class":"unverifiable"}),
    );
}
