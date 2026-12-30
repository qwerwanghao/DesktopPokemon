use pet_core::RiskLevel;
use std::{path::Path, time::Duration};

/// A positive hint must be verified by the host during review. Server review
/// itself is mandatory in PermissionGateway even when the risk is L2.
pub fn mcp_tool_default_risk(read_only_hint: Option<bool>, server_reviewed: bool) -> RiskLevel {
    if server_reviewed && read_only_hint == Some(true) {
        RiskLevel::L0
    } else {
        RiskLevel::L2
    }
}

/// Validate the actual launch settings after the version-specific flag probe.
/// Process creation and kill-on-close enforcement belong to pet-platform.
pub struct CliIsolationPolicy<'a> {
    pub pure_inference_only: bool,
    pub native_tools_disabled: bool,
    pub kill_tree_on_close: bool,
    pub sandbox_cwd: &'a Path,
    pub env_cleared: bool,
    pub env_keys: &'a [&'a str],
    pub timeout: Duration,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
}
impl CliIsolationPolicy<'_> {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.pure_inference_only || !self.native_tools_disabled || !self.kill_tree_on_close {
            return Err("CLI isolation not verified");
        }
        if !self.sandbox_cwd.is_absolute()
            || self.sandbox_cwd.is_symlink()
            || self
                .sandbox_cwd
                .read_dir()
                .map_err(|_| "sandbox missing")?
                .next()
                .is_some()
        {
            return Err("expected empty sandbox");
        }
        #[cfg(windows)]
        {
            let root = std::path::PathBuf::from(
                std::env::var_os("LOCALAPPDATA").ok_or("missing LOCALAPPDATA")?,
            )
            .join(r"DesktopPokemonPet\sandbox\cli-empty");
            if !self
                .sandbox_cwd
                .canonicalize()
                .map_err(|_| "invalid sandbox")?
                .starts_with(root.canonicalize().map_err(|_| "invalid sandbox root")?)
            {
                return Err("outside CLI sandbox");
            }
        }
        const ALLOWED: [&str; 8] = [
            "PATH",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "SystemRoot",
            "PATHEXT",
        ];
        if !self.env_cleared
            || self
                .env_keys
                .iter()
                .any(|key| !ALLOWED.iter().any(|name| key.eq_ignore_ascii_case(name)))
        {
            return Err("unsafe CLI environment");
        }
        if self.timeout.is_zero()
            || self.timeout > Duration::from_secs(60)
            || self.stdout_limit > 256 * 1024
            || self.stderr_limit > 64 * 1024
        {
            return Err("invalid CLI limits");
        }
        Ok(())
    }
}
