pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_platform::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_memory::CRATE_NAME,
    pet_presence::CRATE_NAME,
    pet_behavior::CRATE_NAME,
    pet_providers::CRATE_NAME,
    pet_mcp::CRATE_NAME,
    pet_skills::CRATE_NAME,
    pet_voice::CRATE_NAME,
];

mod contracts;
mod director;
pub mod packs;
mod planning;
mod recovery;
pub mod release;
mod runtime;
mod skills;
mod tools;
pub use contracts::*;
pub use director::*;
pub use planning::*;
pub use recovery::RecoveryReport;
pub use runtime::*;
pub use skills::MemorySkillRegistryStore;
pub use tools::McpToolHandler;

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
    fn host_inventory_contains_all_ten_lower_layer_crates() {
        let names: std::collections::BTreeSet<_> =
            super::DOMAIN_DEPENDENCIES.iter().copied().collect();
        assert_eq!(names.len(), 10);
        assert!(!names.contains(super::CRATE_NAME));
    }
}
pub mod workspace;
