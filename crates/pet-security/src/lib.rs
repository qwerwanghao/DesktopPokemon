//! [V1-Must] Host-owned authorization, privacy and redaction policies.
mod permission;
mod privacy;
mod redact;

pub use permission::*;
pub use privacy::*;
pub use redact::*;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_platform::CRATE_NAME];

#[derive(Debug, Copy, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("security store unavailable or inconsistent")]
    Unavailable,
    #[error("invalid security record")]
    Invalid,
}

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-security");
    }
}
