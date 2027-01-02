//! [V1-Optional] Local detached helper service lifecycle and named user-level autostart helpers.
//!
//! All Win32 registry and hidden-process calls live under `crate::win32`.

use crate::PlatformError;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const MAX_SERVICE_IDENTIFIER_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalServicePaths {
    pub root_dir: PathBuf,
    pub executable: PathBuf,
    pub script: PathBuf,
}

/// Validates a Windows Scheduled Task name against a strict ASCII allowlist.
pub fn validate_task_name(name: &str) -> Result<&str, PlatformError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SERVICE_IDENTIFIER_LEN
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(PlatformError::OsFailure(format!(
            "invalid scheduled task name '{trimmed}'"
        )));
    }
    Ok(trimmed)
}

/// Validates an `HKCU\...\Run` value name against a strict ASCII allowlist.
pub fn validate_autostart_entry_name(name: &str) -> Result<&str, PlatformError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SERVICE_IDENTIFIER_LEN
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        return Err(PlatformError::OsFailure(format!(
            "invalid autostart entry name '{trimmed}'"
        )));
    }
    Ok(trimmed)
}

/// Spawns a local background service process detached from any console window.
pub fn spawn_detached_service(paths: &LocalServicePaths) -> Result<u32, PlatformError> {
    if !paths.executable.is_file() {
        return Err(PlatformError::OsFailure(format!(
            "service executable not found: {}",
            paths.executable.display()
        )));
    }
    if !paths.script.is_file() {
        return Err(PlatformError::OsFailure(format!(
            "service script not found: {}",
            paths.script.display()
        )));
    }

    let mut cmd = Command::new(&paths.executable);
    cmd.arg(&paths.script)
        .current_dir(&paths.root_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    let child = cmd
        .spawn()
        .map_err(|e| PlatformError::OsFailure(format!("failed to spawn local service: {e}")))?;
    Ok(child.id())
}

/// Terminates running processes whose command line executes `script_path`.
pub fn stop_matching_service_processes(script_path: &Path) -> Result<usize, PlatformError> {
    #[cfg(windows)]
    {
        crate::win32::stop_matching_service_processes(script_path)
    }
    #[cfg(not(windows))]
    {
        let _ = script_path;
        Err(PlatformError::Unsupported(
            "local TTS process management is only supported on Windows",
        ))
    }
}

/// Reports whether named user-level autostart is supported on the current OS.
pub fn local_service_autostart_supported() -> bool {
    cfg!(windows)
}

/// Reads whether a named autostart entry (or legacy Scheduled Task) is enabled for login.
pub fn get_named_autostart(
    entry_name: &str,
    legacy_task_name: Option<&str>,
) -> Result<bool, PlatformError> {
    let valid_entry = validate_autostart_entry_name(entry_name)?;
    let valid_task = legacy_task_name.map(validate_task_name).transpose()?;
    #[cfg(windows)]
    {
        crate::win32::get_named_autostart(valid_entry, valid_task)
    }
    #[cfg(not(windows))]
    {
        let _ = (valid_entry, valid_task);
        Ok(false)
    }
}

/// Updates a named `HKCU\...\Run` autostart entry and disables any matching legacy Scheduled Task
/// so services never double-launch on login. Verifies the final state before returning.
pub fn set_named_autostart(
    entry_name: &str,
    command_line: &str,
    legacy_task_name: Option<&str>,
    enabled: bool,
) -> Result<bool, PlatformError> {
    let valid_entry = validate_autostart_entry_name(entry_name)?;
    let valid_task = legacy_task_name.map(validate_task_name).transpose()?;
    if enabled && command_line.trim().is_empty() {
        return Err(PlatformError::OsFailure(
            "autostart command line cannot be empty".into(),
        ));
    }
    #[cfg(windows)]
    {
        crate::win32::set_named_autostart(valid_entry, command_line, valid_task, enabled)
    }
    #[cfg(not(windows))]
    {
        let _ = (valid_entry, command_line, valid_task, enabled);
        Err(PlatformError::Unsupported(
            "开机自启仅在 Windows 桌面版可用",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_task_and_autostart_entry_names_strictly() {
        assert_eq!(
            validate_task_name("PokemonLocalTTS").unwrap(),
            "PokemonLocalTTS"
        );
        assert_eq!(validate_task_name(" my_task-01 ").unwrap(), "my_task-01");
        assert!(validate_task_name("").is_err());
        assert!(validate_task_name("   ").is_err());
        assert!(validate_task_name("task;whoami").is_err());
        assert!(validate_task_name("a/b").is_err());
        assert!(validate_task_name("a\\b").is_err());
        assert!(validate_task_name(&"a".repeat(MAX_SERVICE_IDENTIFIER_LEN + 1)).is_err());

        assert_eq!(
            validate_autostart_entry_name("Pokemon.Local_TTS-1").unwrap(),
            "Pokemon.Local_TTS-1"
        );
        assert!(validate_autostart_entry_name("bad name").is_err());
        assert!(validate_autostart_entry_name("bad\"name").is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_reports_unsupported_honestly() {
        assert!(!local_service_autostart_supported());
        assert!(!get_named_autostart("PokemonLocalTTS", Some("PokemonLocalTTS")).unwrap());
        assert!(matches!(
            stop_matching_service_processes(Path::new("/tmp/server.py")),
            Err(PlatformError::Unsupported(_))
        ));
        assert!(matches!(
            set_named_autostart(
                "PokemonLocalTTS",
                "python server.py",
                Some("PokemonLocalTTS"),
                true
            ),
            Err(PlatformError::Unsupported(_))
        ));
    }

    #[test]
    fn spawn_detached_service_rejects_missing_paths() {
        let missing = LocalServicePaths {
            root_dir: PathBuf::from("/nonexistent-pet-dir"),
            executable: PathBuf::from("/nonexistent-pet-dir/python"),
            script: PathBuf::from("/nonexistent-pet-dir/server.py"),
        };
        assert!(matches!(
            spawn_detached_service(&missing),
            Err(PlatformError::OsFailure(_))
        ));
    }
}
