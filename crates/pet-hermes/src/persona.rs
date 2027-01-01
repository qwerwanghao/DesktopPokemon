//! Safe profile persona (`SOUL.md`) and memory (`MEMORY.md` / `USER.md`) access,
//! plus non-interactive memory reset via `hermes [-p <profile>] memory reset --yes --target <target>`.
//!
//! Security invariants:
//! - Profile directory MUST be resolved from `profiles.list` (never arbitrary user paths).
//! - Every path component is validated against traversal (`..`, absolute/prefix) and
//!   symlinks (including intermediate directory symlinks and leaf symlinks escaping
//!   the canonical profile root).

use crate::discover::{resolve_hermes_binary, run_hermes_command, validate_profile_name};
use crate::error::HermesError;
use crate::protocol::ProfileRow;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

/// Maximum allowed size of `SOUL.md` when reading or writing (256 KiB).
pub const MAX_SOUL_BYTES: usize = 256 * 1024;
/// Maximum allowed size of `MEMORY.md` / `USER.md` when reading (1 MiB).
pub const MAX_MEMORY_BYTES: usize = 1024 * 1024;

const MEMORY_RESET_TIMEOUT_SECS: u64 = 30;

/// Target store for `hermes memory reset --yes --target <target>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryResetTarget {
    All,
    Memory,
    User,
}

impl MemoryResetTarget {
    pub fn as_cli_arg(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Memory => "memory",
            Self::User => "user",
        }
    }
}

/// Snapshot of a profile's built-in memory files (`memories/MEMORY.md` and `memories/USER.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileMemoryFiles {
    pub memory_md: Option<String>,
    pub user_md: Option<String>,
}

/// Result of invoking `hermes [-p <profile>] memory reset --yes --target <target>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryResetResult {
    pub profile: Option<String>,
    pub target: MemoryResetTarget,
    pub stdout: String,
    pub stderr: String,
}

/// Resolve a profile's directory strictly from a `profiles.list` snapshot.
pub fn resolve_profile_dir(
    profiles: &[ProfileRow],
    profile_name: &str,
) -> Result<PathBuf, HermesError> {
    let target = validate_profile_name(profile_name)?;
    let row = profiles
        .iter()
        .find(|row| row.name == target || (target == "default" && row.is_default))
        .ok_or_else(|| {
            HermesError::InvalidProfilePath(format!(
                "profile '{target}' not present in profiles.list"
            ))
        })?;

    let path = PathBuf::from(&row.path);
    if !path.is_absolute() {
        return Err(HermesError::InvalidProfilePath(format!(
            "profile directory must be absolute: {}",
            path.display()
        )));
    }
    if !path.is_dir() {
        return Err(HermesError::InvalidProfilePath(format!(
            "profile directory does not exist: {}",
            path.display()
        )));
    }
    std::fs::canonicalize(&path).map_err(|e| {
        HermesError::InvalidProfilePath(format!(
            "cannot canonicalize profile directory {}: {e}",
            path.display()
        ))
    })
}

/// Validate a relative path within `profile_dir`, rejecting traversal and ANY symlink
/// along the path or escaping the canonical profile directory.
pub fn validate_path_within_profile(
    profile_dir: &Path,
    relative_path: &Path,
) -> Result<PathBuf, HermesError> {
    if relative_path.is_absolute() {
        return Err(HermesError::PathTraversal(format!(
            "absolute path not allowed: {}",
            relative_path.display()
        )));
    }

    let mut clean_parts = Vec::new();
    for component in relative_path.components() {
        match component {
            Component::Normal(part) => clean_parts.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(HermesError::PathTraversal(format!(
                    "disallowed path component in {}",
                    relative_path.display()
                )));
            }
        }
    }
    if clean_parts.is_empty() {
        return Err(HermesError::PathTraversal(
            "relative file path cannot be empty".into(),
        ));
    }

    if !profile_dir.is_dir() {
        return Err(HermesError::InvalidProfilePath(format!(
            "profile directory does not exist: {}",
            profile_dir.display()
        )));
    }
    let canonical_root = std::fs::canonicalize(profile_dir)?;

    let mut cursor = canonical_root.clone();
    for part in &clean_parts {
        cursor.push(part);
        match std::fs::symlink_metadata(&cursor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(HermesError::PathTraversal(format!(
                        "symlink rejected inside profile directory: {}",
                        cursor.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                // Remaining components do not exist yet; continue building path safely.
            }
            Err(err) => return Err(HermesError::Io(err)),
        }
    }

    // If the target exists, canonicalize and double-check containment.
    if cursor.exists() {
        let canonical_target = std::fs::canonicalize(&cursor)?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(HermesError::PathTraversal(format!(
                "resolved path escapes profile root: {}",
                canonical_target.display()
            )));
        }
        return Ok(canonical_target);
    }

    // For a non-existent file, ensure its nearest existing ancestor is inside canonical_root.
    if let Some(parent) = cursor.parent() {
        if parent.exists() {
            let canonical_parent = std::fs::canonicalize(parent)?;
            if !canonical_parent.starts_with(&canonical_root) {
                return Err(HermesError::PathTraversal(format!(
                    "parent directory escapes profile root: {}",
                    canonical_parent.display()
                )));
            }
        }
    }

    Ok(cursor)
}

/// Safely read a relative file inside `profile_dir` (returns `Ok(None)` if missing).
pub fn read_validated_profile_file(
    profile_dir: &Path,
    relative_path: &Path,
    max_bytes: usize,
) -> Result<Option<String>, HermesError> {
    let resolved = validate_path_within_profile(profile_dir, relative_path)?;
    match std::fs::symlink_metadata(&resolved) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HermesError::PathTraversal(format!(
                    "symlink rejected: {}",
                    resolved.display()
                )));
            }
            if !meta.is_file() {
                return Err(HermesError::InvalidProfilePath(format!(
                    "expected regular file: {}",
                    resolved.display()
                )));
            }
            let len = meta.len() as usize;
            if len > max_bytes {
                return Err(HermesError::ContentTooLarge {
                    actual: len,
                    max: max_bytes,
                });
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(HermesError::Io(err)),
    }

    let bytes = std::fs::read(&resolved)?;
    if bytes.len() > max_bytes {
        return Err(HermesError::ContentTooLarge {
            actual: bytes.len(),
            max: max_bytes,
        });
    }
    let text = String::from_utf8(bytes)
        .map_err(|e| HermesError::InvalidProfilePath(format!("non-UTF-8 file content: {e}")))?;
    Ok(Some(text))
}

/// Safely read `<profile_dir>/SOUL.md`. Returns `Ok(None)` if absent.
pub fn read_profile_soul(profile_dir: &Path) -> Result<Option<String>, HermesError> {
    read_validated_profile_file(profile_dir, Path::new("SOUL.md"), MAX_SOUL_BYTES)
}

/// Safely and atomically write `<profile_dir>/SOUL.md`.
///
/// Rejects symlinks and path escapes before writing and again before atomic rename.
pub fn write_profile_soul(profile_dir: &Path, content: &str) -> Result<(), HermesError> {
    if content.len() > MAX_SOUL_BYTES {
        return Err(HermesError::ContentTooLarge {
            actual: content.len(),
            max: MAX_SOUL_BYTES,
        });
    }

    let target = validate_path_within_profile(profile_dir, Path::new("SOUL.md"))?;
    let parent = target.parent().ok_or_else(|| {
        HermesError::InvalidProfilePath("SOUL.md target has no parent directory".into())
    })?;

    // Create a uniquely named temporary sibling with O_CREAT|O_EXCL and fsync before atomic replace.
    let tmp_name = format!(".SOUL.md.tmp.{}", Uuid::new_v4().simple());
    let tmp_path = parent.join(tmp_name);
    {
        use std::io::Write as _;
        let mut tmp_file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        if let Err(err) = tmp_file
            .write_all(content.as_bytes())
            .and_then(|()| tmp_file.sync_all())
        {
            drop(tmp_file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(HermesError::Io(err));
        }
    }

    // Re-check target is not a symlink right before rename; propagate non-NotFound errors.
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(HermesError::PathTraversal(format!(
                "refusing to overwrite symlink at {}",
                target.display()
            )));
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(HermesError::Io(err));
        }
    }

    if let Err(err) = std::fs::rename(&tmp_path, &target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(HermesError::Io(err));
    }
    Ok(())
}

/// Safely read a profile's `MEMORY.md` and `USER.md`.
///
/// Checks Hermes's canonical `<profile_dir>/memories/{MEMORY,USER}.md` location first,
/// falling back to `<profile_dir>/{MEMORY,USER}.md` only when absent (any symlink in
/// either location is immediately rejected).
pub fn read_profile_memory(profile_dir: &Path) -> Result<ProfileMemoryFiles, HermesError> {
    let memory_md = match read_validated_profile_file(
        profile_dir,
        Path::new("memories/MEMORY.md"),
        MAX_MEMORY_BYTES,
    )? {
        Some(text) => Some(text),
        None => read_validated_profile_file(profile_dir, Path::new("MEMORY.md"), MAX_MEMORY_BYTES)?,
    };

    let user_md = match read_validated_profile_file(
        profile_dir,
        Path::new("memories/USER.md"),
        MAX_MEMORY_BYTES,
    )? {
        Some(text) => Some(text),
        None => read_validated_profile_file(profile_dir, Path::new("USER.md"), MAX_MEMORY_BYTES)?,
    };

    Ok(ProfileMemoryFiles { memory_md, user_md })
}

/// Reset a profile's built-in memory via `hermes [-p <profile>] memory reset --yes --target <target>`.
pub async fn reset_profile_memory(
    profile: Option<&str>,
    target: MemoryResetTarget,
) -> Result<MemoryResetResult, HermesError> {
    reset_profile_memory_with_binary(None, profile, target).await
}

/// Reset a profile's built-in memory with an explicit binary override (for tests or custom installs).
pub async fn reset_profile_memory_with_binary(
    binary_override: Option<&Path>,
    profile: Option<&str>,
    target: MemoryResetTarget,
) -> Result<MemoryResetResult, HermesError> {
    let binary = resolve_hermes_binary(binary_override)?;
    let mut args: Vec<String> = Vec::new();
    let normalized_profile = match profile {
        Some(p) => {
            let valid = validate_profile_name(p)?;
            if valid != "default" {
                args.push("-p".into());
                args.push(valid.into());
            }
            Some(valid.to_string())
        }
        None => None,
    };
    args.push("memory".into());
    args.push("reset".into());
    args.push("--yes".into());
    args.push("--target".into());
    args.push(target.as_cli_arg().into());

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = run_hermes_command(
        &binary,
        &arg_refs,
        Duration::from_secs(MEMORY_RESET_TIMEOUT_SECS),
    )
    .await?;

    if output.exit_code != Some(0) {
        return Err(HermesError::CommandFailed {
            exit_code: output.exit_code,
            message: if output.stderr.trim().is_empty() {
                output.stdout.trim().to_string()
            } else {
                output.stderr.trim().to_string()
            },
        });
    }

    Ok(MemoryResetResult {
        profile: normalized_profile,
        target,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}
