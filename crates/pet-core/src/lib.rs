//! Shared domain types and IPC contracts.

mod ids;
pub use ids::{IdempotencyKey, PetId, ProviderId, RuleId, TaskId};

#[cfg(feature = "sidecar-ext")]
pub mod sidecar;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const CURRENT_CONFIG_VERSION: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum AppError {
    #[error("{kind} cannot be empty or whitespace")]
    EmptyId { kind: String },
}

// Persisted names follow the CHECK constraints in docs/02.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RiskLevel {
    L0,
    L1,
    L1OptIn,
    L2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationClass {
    UserConfirmed,
    SystemInferred,
    CountdownCompleted,
    Skipped,
    Unverifiable,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteTier {
    LocalDeterministic,
    FastBanter,
    StrongPlanner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingSource {
    ApiPayAsYouGo,
    SubscriptionCli,
    LocalFree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InterventionMode {
    Gentle,
    Standard,
    Strict,
    SelfDiscipline,
    Dnd,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PresenceState {
    Present,
    LikelyPresent,
    LikelyAway,
    Away,
    Locked,
    Suspended,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub config_version: u32,
    pub allow_paid_fallback: bool,
    pub lock_screen_opt_in: bool,
    pub intervention_mode: InterventionMode,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CURRENT_CONFIG_VERSION,
            allow_paid_fallback: false,
            lock_screen_opt_in: false,
            intervention_mode: InterventionMode::Standard,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub config_version: u32,
    pub allow_paid_fallback: bool,
    pub crates: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DomainEvent {
    TaskVerificationRecorded {
        task_id: TaskId,
        class: VerificationClass,
    },
}

#[cfg(test)]
mod tests;
