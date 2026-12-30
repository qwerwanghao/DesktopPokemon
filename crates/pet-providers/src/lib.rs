pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_platform::CRATE_NAME,
];

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-providers");
    }
}
