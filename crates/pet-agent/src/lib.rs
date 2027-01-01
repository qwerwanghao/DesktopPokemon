pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_platform::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_memory::CRATE_NAME,
    pet_presence::CRATE_NAME,
    pet_behavior::CRATE_NAME,
    pet_hermes::CRATE_NAME,
];

mod contracts;
mod director;
pub mod hermes_bridge;
pub mod packs;
mod recovery;
pub mod release;
pub mod workspace;

pub use contracts::*;
pub use director::*;
pub use recovery::{reconcile_on_startup, RecoveryReport};

use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::Mutex;

/// Shared core services for PetDirector, startup recovery, and Workspace.
pub struct HostServices {
    pub db: Arc<pet_memory::MemoryDb>,
    pub platform: Arc<dyn pet_platform::PlatformAdapter>,
    pub resources: Arc<HashMap<Resource, Mutex<()>>>,
    pub mode: pet_core::InterventionMode,
    pub focus: bool,
    pub builtin_timeout: Duration,
}

impl HostServices {
    pub fn new(
        db: Arc<pet_memory::MemoryDb>,
        platform: Arc<dyn pet_platform::PlatformAdapter>,
    ) -> Self {
        use Resource::*;
        Self {
            db,
            platform,
            resources: [Audio, Overlay, WindowFocus, PetAction, SqliteWriter]
                .into_iter()
                .map(|r| (r, Mutex::new(())))
                .collect::<HashMap<_, _>>()
                .into(),
            mode: pet_core::InterventionMode::Standard,
            focus: false,
            builtin_timeout: Duration::from_secs(5),
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn uid() -> String {
    uuid::Uuid::now_v7().to_string()
}
fn audit(
    db: &pet_memory::MemoryDb,
    category: &str,
    severity: pet_memory::Severity,
    summary: &str,
    data: serde_json::Value,
) -> Result<(), pet_memory::MemoryError> {
    db.append_audit_event(&event(category, severity, summary, data))
}
fn event(
    category: &str,
    severity: pet_memory::Severity,
    summary: &str,
    data: serde_json::Value,
) -> pet_memory::AuditEvent {
    let r = pet_security::Redactor::default();
    pet_memory::AuditEvent {
        id: uid(),
        category: category.into(),
        severity,
        actor: "agent".into(),
        summary_redacted: r.redact(summary),
        metadata_json: r.redact_json(&data),
        created_at_ms: now(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-agent");
    }

    #[test]
    fn host_inventory_contains_all_seven_lower_layer_crates() {
        let names: std::collections::BTreeSet<_> =
            super::DOMAIN_DEPENDENCIES.iter().copied().collect();
        assert_eq!(names.len(), 7);
        assert!(!names.contains(super::CRATE_NAME));
    }
}
