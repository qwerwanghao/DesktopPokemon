pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME];

mod adapter;
mod stage;
pub use stage::*;
mod host;
pub use host::*;
mod local_service;
pub use local_service::*;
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
pub use win32::{
    configure_stage_window, show_overlay_without_activation, stage_is_moving, JobProbe,
    Win32PlatformAdapter,
};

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

/// Synchronously restore master volume without requiring a Tokio runtime (safe in panic hooks).
pub fn emergency_restore_volume_sync(level: f32, muted: bool) -> Result<(), PlatformError> {
    #[cfg(windows)]
    {
        win32::emergency_restore_volume_sync(level, muted)
    }
    #[cfg(not(windows))]
    {
        let _ = (level, muted);
        Err(PlatformError::Unsupported("sync volume restore"))
    }
}

/// Installed Microsoft Edge WebView2 Runtime version, if detectable.
pub fn webview2_runtime_version() -> Option<String> {
    #[cfg(windows)]
    {
        win32::webview2_runtime_version()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// One-time migration of legacy credentials and autostart registry entry on Windows.
pub fn migrate_legacy_windows_state() -> Result<(), PlatformError> {
    #[cfg(windows)]
    {
        win32::migrate_legacy_windows_state()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// OS version identifier for redacted diagnostics (never includes hostname or username).
pub fn host_os_version() -> String {
    #[cfg(windows)]
    {
        win32::host_os_version()
    }
    #[cfg(not(windows))]
    {
        format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
    }
}
