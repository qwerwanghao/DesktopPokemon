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
