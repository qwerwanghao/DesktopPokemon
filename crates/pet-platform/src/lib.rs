pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME];

mod adapter;
mod host;
pub use host::*;
pub mod mock;
mod sandbox;
mod secrets;
pub use secrets::*;
#[cfg(windows)]
mod win32;
pub use adapter::*;
pub use sandbox::{
    sandbox_dir, SandboxedProcessOutput, SandboxedProcessSpec, SandboxedStdio, SAFE_ENV,
};
#[cfg(windows)]
pub use win32::{show_overlay_without_activation, JobProbe, Win32PlatformAdapter};

pub fn create_platform_adapter() -> Box<dyn PlatformAdapter> {
    #[cfg(windows)]
    {
        Box::new(Win32PlatformAdapter::default())
    }
    #[cfg(not(windows))]
    {
        Box::new(mock::MockPlatformAdapter::default())
    }
}

#[cfg(windows)]
pub mod speech;
