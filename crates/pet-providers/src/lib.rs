//! [V1-Must] Transport adapters expose model proposals only. Tool execution
//! belongs to the host ToolRegistry and PermissionGateway.

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[
    pet_core::CRATE_NAME,
    pet_security::CRATE_NAME,
    pet_platform::CRATE_NAME,
];

mod cli;
mod http;
mod router;
mod traits;
mod wire;
pub use cli::*;
pub use http::*;
pub use router::*;
pub use traits::*;

#[cfg(test)]
mod tests {
    #[test]
    fn identifies_crate() {
        assert_eq!(super::CRATE_NAME, "pet-providers");
    }
}
