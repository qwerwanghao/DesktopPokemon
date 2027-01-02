//! Read-only Hermes discovery and safe gateway attach.
//!
//! - `probe_hermes`: locates `hermes` (PATH + Windows MSIX fallback), runs
//!   `hermes --version` and `hermes gateway service-status --json` (read-only;
//!   never spawns a gateway or creates `~/.hermes` files; runs without `-p` so
//!   multiplexed gateway status is reported accurately).
//! - `attach_gateway`: runs `hermes [-p <profile>] gateway attach --json [--recover]`
//!   and wraps the single-use `ticket` in [`RedactedTicket`] while stripping the
//!   `hermes-gateway-ticket.*` subprotocol entry so no ticket ever appears in
//!   `Debug`/`Display` output or logs.

use crate::error::HermesError;
use crate::protocol::{GATEWAY_WS_PROTOCOL, GATEWAY_WS_TICKET_PREFIX};
use crate::secret::RedactedTicket;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use zeroize::Zeroize;

const PROBE_TIMEOUT_SECS: u64 = 10;
const ATTACH_DISCOVER_TIMEOUT_SECS: u64 = 15;
const ATTACH_RECOVER_TIMEOUT_SECS: u64 = 70;

/// Output of `hermes gateway service-status --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayServiceStatus {
    pub available: bool,
    pub backend: Option<String>,
    pub installed: bool,
    pub enabled: bool,
    pub choice: Option<String>,
    pub managed: bool,
    pub reason: Option<String>,
}

/// Read-only probe result for a local Hermes installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HermesProbe {
    pub installed: bool,
    pub binary_path: Option<PathBuf>,
    pub version: Option<String>,
    pub raw_version: Option<String>,
    pub service_status: Option<GatewayServiceStatus>,
    pub error: Option<String>,
}

/// Metadata for the gateway endpoint returned by `hermes gateway attach --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayEndpointInfo {
    pub profile_id: String,
    pub instance_id: String,
    pub authority_epoch: u64,
    pub runtime_protocol: u32,
    pub api_origin: String,
    pub supervisor: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub control_home: Option<String>,
    #[serde(default)]
    pub code_sha: Option<String>,
    #[serde(default)]
    pub sessions_only: Option<bool>,
}

/// Options for [`attach_gateway_with_options`].
#[derive(Debug, Clone, Default)]
pub struct AttachOptions {
    pub binary_override: Option<PathBuf>,
    pub profile: Option<String>,
    pub recover: bool,
    pub timeout_secs: Option<u64>,
}

/// Parsed result of `hermes [-p <profile>] gateway attach --json`.
///
/// SECURITY INVARIANT:
/// - `ticket` is stored in [`RedactedTicket`].
/// - `extra_protocols` NEVER stores `hermes-gateway-ticket.*` entries.
/// - `Debug` prints `[REDACTED]` for `ticket` and never leaks any credential.
#[derive(Clone)]
pub struct AttachResult {
    pub url: String,
    pub protocol: String,
    pub extra_protocols: Vec<String>,
    pub ticket: RedactedTicket,
    pub state: String,
    pub reason_code: Option<String>,
    pub detail: Option<String>,
    pub endpoint: Option<GatewayEndpointInfo>,
    pub client_code_sha: Option<String>,
    pub windows_service_session: Option<bool>,
}

impl AttachResult {
    /// Construct the exact `Sec-WebSocket-Protocol` subprotocol list for dialing `/api/ws`.
    ///
    /// Hermes requires `[GATEWAY_WS_PROTOCOL, "hermes-gateway-ticket.<ticket>"]`
    /// and echoes `GATEWAY_WS_PROTOCOL` on successful upgrade.
    pub fn dial_subprotocols(&self) -> Vec<String> {
        let mut list = Vec::with_capacity(2 + self.extra_protocols.len());
        list.push(self.protocol.clone());
        for proto in &self.extra_protocols {
            if proto != &self.protocol && !proto.starts_with(GATEWAY_WS_TICKET_PREFIX) {
                list.push(proto.clone());
            }
        }
        list.push(format!(
            "{GATEWAY_WS_TICKET_PREFIX}{}",
            self.ticket.expose()
        ));
        list
    }
}

impl fmt::Debug for AttachResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachResult")
            .field("url", &self.url)
            .field("protocol", &self.protocol)
            .field("extra_protocols", &self.extra_protocols)
            .field("ticket", &self.ticket)
            .field("state", &self.state)
            .field("reason_code", &self.reason_code)
            .field("detail", &self.detail)
            .field("endpoint", &self.endpoint)
            .field("client_code_sha", &self.client_code_sha)
            .field("windows_service_session", &self.windows_service_session)
            .finish()
    }
}

/// Validate a Hermes profile selector before passing it as `-p <profile>`.
pub fn validate_profile_name(profile: &str) -> Result<&str, HermesError> {
    let trimmed = profile.trim();
    if trimmed.is_empty() {
        return Err(HermesError::InvalidProfileName(
            "profile name cannot be empty".into(),
        ));
    }
    if trimmed.len() > 128 {
        return Err(HermesError::InvalidProfileName(
            "profile name exceeds 128 characters".into(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(HermesError::InvalidProfileName(
            "profile name cannot start with '-'".into(),
        ));
    }
    if trimmed == "." || trimmed == ".." || trimmed.contains("..") {
        return Err(HermesError::InvalidProfileName(
            "profile name cannot contain '..'".into(),
        ));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c == '/' || c == '\\' || c == '\0')
    {
        return Err(HermesError::InvalidProfileName(
            "profile name contains disallowed path or control characters".into(),
        ));
    }
    Ok(trimmed)
}

/// Resolve the `hermes` executable path without executing it.
///
/// Order:
/// 1. Explicit `binary_override` if provided.
/// 2. `PATH` search (`hermes` on Unix; `hermes.exe`, `hermes.cmd`, `hermes.bat` on Windows).
/// 3. Windows MSIX alias fallback (`%LOCALAPPDATA%\Microsoft\WindowsApps\hermes.exe`) and
///    user-local bin (`%USERPROFILE%\.local\bin\hermes.exe` or `$HOME/.local/bin/hermes`).
pub fn resolve_hermes_binary(binary_override: Option<&Path>) -> Result<PathBuf, HermesError> {
    if let Some(override_path) = binary_override {
        if override_path.is_file() {
            return Ok(override_path.to_path_buf());
        }
        return Err(HermesError::BinaryNotFound(format!(
            "override path does not exist or is not a file: {}",
            override_path.display()
        )));
    }

    let path_var = std::env::var_os("PATH");
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));

    resolve_hermes_binary_with_env(
        path_var.as_deref(),
        local_app_data.as_deref(),
        home.as_deref(),
        cfg!(windows),
    )
}

/// Pure, testable binary resolution given explicit environment variables and platform flag.
pub(crate) fn resolve_hermes_binary_with_env(
    path_var: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
    home: Option<&OsStr>,
    is_windows: bool,
) -> Result<PathBuf, HermesError> {
    let candidates: &[&str] = if is_windows {
        &["hermes.exe", "hermes.cmd", "hermes.bat"]
    } else {
        &["hermes"]
    };

    if let Some(paths) = path_var {
        for dir in std::env::split_paths(paths) {
            for name in candidates {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    if is_windows {
        if let Some(local) = local_app_data {
            let msix_alias = PathBuf::from(local)
                .join("Microsoft")
                .join("WindowsApps")
                .join("hermes.exe");
            if msix_alias.is_file() {
                return Ok(msix_alias);
            }
        }
        if let Some(h) = home {
            for name in candidates {
                let user_bin = PathBuf::from(h).join(".local").join("bin").join(name);
                if user_bin.is_file() {
                    return Ok(user_bin);
                }
            }
        }
    } else if let Some(h) = home {
        let user_bin = PathBuf::from(h).join(".local").join("bin").join("hermes");
        if user_bin.is_file() {
            return Ok(user_bin);
        }
    }

    Err(HermesError::BinaryNotFound(
        "hermes not found in PATH or standard install locations".into(),
    ))
}

/// Read-only probe of Hermes installation and gateway login-service status.
///
/// Never spawns a gateway and never creates `~/.hermes` files.
/// Always runs `gateway service-status --json` without `-p` so multiplexed Windows/Linux
/// gateway installations report accurate service status.
pub async fn probe_hermes(binary_override: Option<&Path>) -> HermesProbe {
    let binary = match resolve_hermes_binary(binary_override) {
        Ok(path) => path,
        Err(err) => {
            return HermesProbe {
                installed: false,
                binary_path: None,
                version: None,
                raw_version: None,
                service_status: None,
                error: Some(err.to_string()),
            };
        }
    };

    let mut errors = Vec::new();
    let (raw_version, version) = match run_hermes_command(
        &binary,
        &["--version"],
        Duration::from_secs(PROBE_TIMEOUT_SECS),
    )
    .await
    {
        Ok(out) if out.exit_code == Some(0) => {
            let raw = out.stdout.trim().to_string();
            let parsed = parse_hermes_version(&raw);
            (Some(raw), parsed)
        }
        Ok(out) => {
            errors.push(format!(
                "hermes --version exited {:?}: {}",
                out.exit_code,
                out.stderr.trim()
            ));
            (None, None)
        }
        Err(err) => {
            errors.push(format!("hermes --version failed: {err}"));
            (None, None)
        }
    };

    // Always probe service-status WITHOUT `-p`: non-default profiles report installed=false
    // even when the default multiplexed gateway serves them.
    let service_status = match run_hermes_command(
        &binary,
        &["gateway", "service-status", "--json"],
        Duration::from_secs(PROBE_TIMEOUT_SECS),
    )
    .await
    {
        Ok(out) => match parse_service_status_json(&out.stdout) {
            Ok(status) => Some(status),
            Err(err) => {
                errors.push(format!("failed to parse service-status JSON: {err}"));
                None
            }
        },
        Err(err) => {
            errors.push(format!("gateway service-status failed: {err}"));
            None
        }
    };

    HermesProbe {
        installed: true,
        binary_path: Some(binary),
        version,
        raw_version,
        service_status,
        error: if errors.is_empty() {
            None
        } else {
            Some(errors.join("; "))
        },
    }
}

/// Attach to a running (or, if `recover == true`, recovered) Hermes gateway for the given profile.
///
/// Runs `hermes [-p <profile>] gateway attach --json [--recover]`.
pub async fn attach_gateway(
    profile: Option<&str>,
    recover: bool,
) -> Result<AttachResult, HermesError> {
    attach_gateway_with_options(&AttachOptions {
        binary_override: None,
        profile: profile.map(str::to_string),
        recover,
        timeout_secs: None,
    })
    .await
}

/// Attach to a Hermes gateway with explicit binary/timeout options.
pub async fn attach_gateway_with_options(
    options: &AttachOptions,
) -> Result<AttachResult, HermesError> {
    let binary = resolve_hermes_binary(options.binary_override.as_deref())?;
    let mut args: Vec<String> = Vec::new();
    if let Some(profile) = options.profile.as_deref() {
        let valid = validate_profile_name(profile)?;
        if valid != "default" {
            args.push("-p".into());
            args.push(valid.into());
        }
    }
    args.push("gateway".into());
    args.push("attach".into());
    args.push("--json".into());
    if options.recover {
        args.push("--recover".into());
    }
    if let Some(t) = options.timeout_secs {
        args.push("--timeout".into());
        args.push(t.to_string());
    }

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let wall_timeout = Duration::from_secs(
        options
            .timeout_secs
            .map(|t| t.saturating_add(10))
            .unwrap_or(if options.recover {
                ATTACH_RECOVER_TIMEOUT_SECS
            } else {
                ATTACH_DISCOVER_TIMEOUT_SECS
            }),
    );

    let mut output = run_hermes_command(&binary, &arg_refs, wall_timeout).await?;
    let parsed = parse_attach_json(&output.stdout, output.exit_code);
    // Wipe raw stdout containing the single-use ticket from process memory immediately.
    output.stdout.zeroize();
    parsed
}

/// Extract a clean semver-like version token from `hermes --version` output.
///
/// Example input: `Hermes Agent v1.1.0 (2026.9.24) · stable · local 064c0c9df2d1`
/// Output: `Some("1.1.0")`
pub fn parse_hermes_version(raw: &str) -> Option<String> {
    let first_line = raw.lines().find(|l| !l.trim().is_empty())?.trim();
    for token in first_line.split_whitespace() {
        let candidate = token.trim_start_matches('v');
        let mut parts = candidate.split('.');
        if let (Some(major), Some(minor)) = (parts.next(), parts.next()) {
            if !major.is_empty()
                && major.chars().all(|c| c.is_ascii_digit())
                && !minor.is_empty()
                && minor.chars().all(|c| c.is_ascii_digit())
            {
                return Some(candidate.to_string());
            }
        }
    }
    Some(first_line.to_string())
}

/// Parse `hermes gateway service-status --json` stdout into [`GatewayServiceStatus`].
pub fn parse_service_status_json(stdout: &str) -> Result<GatewayServiceStatus, HermesError> {
    let json_line = last_json_line(stdout)?;
    Ok(serde_json::from_str(json_line)?)
}

#[derive(Deserialize)]
struct RawStartContext {
    #[serde(default)]
    windows_service_session: Option<bool>,
}

#[derive(Deserialize)]
struct RawAttachPayload {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    reason_code: Option<String>,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    endpoint: Option<GatewayEndpointInfo>,
    #[serde(default)]
    client_code_sha: Option<String>,
    #[serde(default)]
    start_context: Option<RawStartContext>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    protocols: Option<Vec<String>>,
    #[serde(default)]
    ticket: Option<String>,
}

/// Parse `hermes gateway attach --json` stdout into [`AttachResult`] or [`HermesError::AttachRefused`].
pub fn parse_attach_json(
    stdout: &str,
    exit_code: Option<i32>,
) -> Result<AttachResult, HermesError> {
    let json_line = last_json_line(stdout)?;
    let mut raw: RawAttachPayload = serde_json::from_str(json_line)?;

    let state = raw.state.take().unwrap_or_else(|| "unknown".into());
    let windows_service_session = raw
        .start_context
        .as_ref()
        .and_then(|c| c.windows_service_session);

    // Extract ticket either from `ticket` field or `protocols` entry (`hermes-gateway-ticket.<t>`).
    let mut extracted_ticket = raw.ticket.take();
    let mut extra_protocols = Vec::new();
    if let Some(mut protos) = raw.protocols.take() {
        for mut proto in protos.drain(..) {
            if let Some(rest) = proto.strip_prefix(GATEWAY_WS_TICKET_PREFIX) {
                if extracted_ticket.is_none() && !rest.is_empty() {
                    extracted_ticket = Some(rest.to_string());
                }
            } else if !proto.is_empty() {
                extra_protocols.push(proto.clone());
            }
            proto.zeroize();
        }
    }

    if exit_code != Some(0) || extracted_ticket.is_none() || raw.url.is_none() {
        if let Some(mut t) = extracted_ticket {
            t.zeroize();
        }
        let message = raw.message.unwrap_or_else(|| {
            format!(
                "gateway {state}: {}",
                raw.reason_code.as_deref().unwrap_or("not_ready")
            )
        });
        return Err(HermesError::AttachRefused {
            state,
            reason_code: raw.reason_code,
            detail: raw.detail,
            message,
            exit_code,
        });
    }

    let url = raw.url.take().expect("checked is_some above");
    validate_gateway_ws_url(&url)?;

    let mut raw_ticket = extracted_ticket.expect("checked is_some above");
    let ticket = RedactedTicket::new(raw_ticket.clone());
    raw_ticket.zeroize();
    let ticket = ticket?;

    let protocol = raw
        .protocol
        .take()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| GATEWAY_WS_PROTOCOL.to_string());

    extra_protocols.retain(|p| p != &protocol);

    Ok(AttachResult {
        url,
        protocol,
        extra_protocols,
        ticket,
        state,
        reason_code: raw.reason_code,
        detail: raw.detail,
        endpoint: raw.endpoint,
        client_code_sha: raw.client_code_sha,
        windows_service_session,
    })
}

/// Validate that a gateway URL uses `ws://` (loopback only) or `wss://` with a valid host.
///
/// SECURITY: Cleartext `ws://` is restricted strictly to loopback addresses so the
/// single-use session ticket (`hermes-gateway-ticket.<secret>`) is never sent unencrypted
/// over a non-loopback network.
pub fn validate_gateway_ws_url(raw: &str) -> Result<url::Url, HermesError> {
    let parsed = url::Url::parse(raw)
        .map_err(|e| HermesError::InvalidUrl(format!("failed to parse URL: {e}")))?;
    if !matches!(parsed.scheme(), "ws" | "wss") {
        return Err(HermesError::InvalidUrl(format!(
            "unsupported scheme '{}'; expected ws or wss",
            parsed.scheme()
        )));
    }
    let Some(host) = parsed.host() else {
        return Err(HermesError::InvalidUrl("URL is missing host".into()));
    };
    if parsed.scheme() == "ws" {
        let is_loopback = match host {
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
            url::Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        };
        if !is_loopback {
            return Err(HermesError::InvalidUrl(
                "cleartext ws:// is only allowed for loopback hosts; use wss:// for remote gateways"
                    .into(),
            ));
        }
    }
    Ok(parsed)
}

fn last_json_line(stdout: &str) -> Result<&str, HermesError> {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Ok(trimmed);
    }
    stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| line.starts_with('{') && line.ends_with('}'))
        .ok_or_else(|| HermesError::CommandFailed {
            exit_code: None,
            message: "expected JSON object on stdout".into(),
        })
}

/// Validate and normalize a Hermes STT language code against the UI allowlist:
/// `"zh"` -> `"zh"`, `"en"` -> `"en"`, `""` / `"auto"` -> `""` (auto-detect).
pub fn normalize_hermes_stt_language(raw: &str) -> Result<&'static str, HermesError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "zh" => Ok("zh"),
        "en" => Ok("en"),
        "" | "auto" => Ok(""),
        other => Err(HermesError::CommandFailed {
            exit_code: None,
            message: format!("unsupported STT language '{other}'; expected zh, en, or auto"),
        }),
    }
}

pub const VALID_HERMES_LOCAL_STT_MODELS: &[&str] = &[
    "tinyasr", "tiny", "base", "small", "medium", "turbo", "large-v3",
];
pub const MAX_HERMES_STT_IDLE_UNLOAD_SECONDS: u64 = 86_400;

/// Validate and normalize a Hermes local STT model name against the strict allowlist.
pub fn normalize_hermes_stt_model(raw: &str) -> Result<&'static str, HermesError> {
    let lower = raw.trim().to_ascii_lowercase();
    VALID_HERMES_LOCAL_STT_MODELS
        .iter()
        .copied()
        .find(|m| *m == lower)
        .ok_or_else(|| HermesError::CommandFailed {
            exit_code: None,
            message: format!("unsupported local STT model '{lower}'"),
        })
}

/// Validate `stt.local.unload_after_idle_seconds` (`0` = never unload, max 24h).
pub fn validate_hermes_stt_idle_unload_seconds(secs: u64) -> Result<u64, HermesError> {
    if secs > MAX_HERMES_STT_IDLE_UNLOAD_SECONDS {
        return Err(HermesError::CommandFailed {
            exit_code: None,
            message: format!(
                "idle unload timeout {secs}s exceeds max {MAX_HERMES_STT_IDLE_UNLOAD_SECONDS}s"
            ),
        });
    }
    Ok(secs)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HermesSttConfigPatch {
    pub enabled: Option<bool>,
    pub language: Option<String>,
    pub local_model: Option<String>,
    pub idle_unload_seconds: Option<u64>,
}

/// Validated representation of a [`HermesSttConfigPatch`] ready to apply via `hermes config set`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ValidatedSttConfigPatch {
    enabled: Option<bool>,
    language: Option<&'static str>,
    local_model: Option<&'static str>,
    idle_unload_seconds: Option<u64>,
}

fn validate_stt_config_patch(
    patch: &HermesSttConfigPatch,
) -> Result<ValidatedSttConfigPatch, HermesError> {
    if patch.enabled.is_none()
        && patch.language.is_none()
        && patch.local_model.is_none()
        && patch.idle_unload_seconds.is_none()
    {
        return Err(HermesError::CommandFailed {
            exit_code: None,
            message: "empty STT config patch".into(),
        });
    }
    let language = patch
        .language
        .as_deref()
        .map(normalize_hermes_stt_language)
        .transpose()?;
    let local_model = patch
        .local_model
        .as_deref()
        .map(normalize_hermes_stt_model)
        .transpose()?;
    let idle_unload_seconds = patch
        .idle_unload_seconds
        .map(validate_hermes_stt_idle_unload_seconds)
        .transpose()?;
    Ok(ValidatedSttConfigPatch {
        enabled: patch.enabled,
        language,
        local_model,
        idle_unload_seconds,
    })
}

async fn run_hermes_config_set(
    binary: &Path,
    prefix: &[String],
    key: &str,
    value: &str,
    timeout: Duration,
) -> Result<(), HermesError> {
    let mut args = prefix.to_vec();
    args.extend(["config".into(), "set".into(), key.into(), value.into()]);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_hermes_command(binary, &arg_refs, timeout).await?;
    if out.exit_code != Some(0) {
        return Err(HermesError::CommandFailed {
            exit_code: out.exit_code,
            message: if out.stderr.trim().is_empty() {
                out.stdout.trim().to_string()
            } else {
                out.stderr.trim().to_string()
            },
        });
    }
    Ok(())
}

/// Apply one or more validated STT settings for the given Hermes profile via `hermes config set`.
pub async fn set_hermes_stt_config_cli(
    binary_override: Option<&Path>,
    profile: Option<&str>,
    patch: &HermesSttConfigPatch,
) -> Result<(), HermesError> {
    let validated = validate_stt_config_patch(patch)?;
    let binary = resolve_hermes_binary(binary_override)?;
    let mut prefix: Vec<String> = Vec::new();
    if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
        let valid = validate_profile_name(p)?;
        if valid != "default" {
            prefix.push("-p".into());
            prefix.push(valid.into());
        }
    }

    if let Some(enabled) = validated.enabled {
        let val = if enabled { "true" } else { "false" };
        run_hermes_config_set(
            &binary,
            &prefix,
            "stt.enabled",
            val,
            Duration::from_secs(15),
        )
        .await?;
    }
    if let Some(language) = validated.language {
        run_hermes_config_set(
            &binary,
            &prefix,
            "stt.language",
            language,
            Duration::from_secs(15),
        )
        .await?;
        let _ = run_hermes_config_set(
            &binary,
            &prefix,
            "stt.local.language",
            "",
            Duration::from_secs(10),
        )
        .await;
    }
    if let Some(model) = validated.local_model {
        run_hermes_config_set(
            &binary,
            &prefix,
            "stt.local.model",
            model,
            Duration::from_secs(15),
        )
        .await?;
    }
    if let Some(secs) = validated.idle_unload_seconds {
        run_hermes_config_set(
            &binary,
            &prefix,
            "stt.local.unload_after_idle_seconds",
            &secs.to_string(),
            Duration::from_secs(15),
        )
        .await?;
    }
    Ok(())
}

/// Set `stt.language` for the given Hermes profile (or default) via `hermes config set`,
/// and best-effort clear any `stt.local.language` override so the chosen language takes effect.
pub async fn set_hermes_stt_language_cli(
    binary_override: Option<&Path>,
    profile: Option<&str>,
    language: &str,
) -> Result<String, HermesError> {
    let normalized = normalize_hermes_stt_language(language)?;
    set_hermes_stt_config_cli(
        binary_override,
        profile,
        &HermesSttConfigPatch {
            language: Some(normalized.to_owned()),
            ..Default::default()
        },
    )
    .await?;
    Ok(normalized.to_owned())
}

pub(crate) struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) async fn run_hermes_command(
    binary: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<CommandOutput, HermesError> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    {
        // Avoid flashing a console window when invoked from a GUI desktop host.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd.spawn().map_err(|e| HermesError::CommandFailed {
        exit_code: None,
        message: format!("failed to spawn {}: {e}", binary.display()),
    })?;

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| HermesError::CommandTimeout {
            command: format!("{} {}", binary.display(), args.join(" ")),
            timeout_secs: timeout.as_secs(),
        })??;

    Ok(CommandOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_hermes_version_string() {
        let raw = "Hermes Agent v1.1.0 (2026.9.24) · stable · local 064c0c9df2d1\nInstall directory: /home/u/.hermes";
        assert_eq!(parse_hermes_version(raw).as_deref(), Some("1.1.0"));
    }

    #[test]
    fn parses_service_status_json() {
        let raw = r#"{"available":true,"backend":"windows","choice":"install","enabled":true,"installed":true,"managed":false,"reason":null}"#;
        let parsed = parse_service_status_json(raw).expect("valid status");
        assert!(parsed.available);
        assert_eq!(parsed.backend.as_deref(), Some("windows"));
        assert!(parsed.installed);
        assert!(parsed.enabled);
        assert_eq!(parsed.choice.as_deref(), Some("install"));
    }

    #[test]
    fn attach_json_redacts_ticket_and_protocols() {
        let raw = r#"{
            "state": "ready",
            "reason_code": null,
            "endpoint": {
                "profile_id": "C:\\Users\\demo\\.hermes",
                "instance_id": "inst-1",
                "authority_epoch": 2,
                "runtime_protocol": 1,
                "api_origin": "http://127.0.0.1:8642",
                "supervisor": "windows",
                "capabilities": ["session-authority-v1"]
            },
            "client_code_sha": "abcdef",
            "start_context": { "windows_service_session": false },
            "url": "ws://127.0.0.1:8642/api/ws",
            "protocol": "hermes-gateway-v1",
            "protocols": ["hermes-gateway-v1", "hermes-gateway-ticket.tok-secret-xyz"],
            "ticket": "tok-secret-xyz"
        }"#;
        let res = parse_attach_json(raw, Some(0)).expect("attach ok");
        let dbg = format!("{res:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("tok-secret-xyz"));
        assert_eq!(
            res.dial_subprotocols(),
            vec![
                "hermes-gateway-v1".to_string(),
                "hermes-gateway-ticket.tok-secret-xyz".to_string()
            ]
        );
    }

    #[test]
    fn attach_json_handles_refusal() {
        let raw = r#"{"state":"absent","reason_code":"not_running","message":"gateway absent: not_running"}"#;
        let err = parse_attach_json(raw, Some(5)).expect_err("should refuse");
        match err {
            HermesError::AttachRefused {
                state,
                reason_code,
                exit_code,
                ..
            } => {
                assert_eq!(state, "absent");
                assert_eq!(reason_code.as_deref(), Some("not_running"));
                assert_eq!(exit_code, Some(5));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }

    #[test]
    fn windows_msix_fallback_finds_windowsapps_alias() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let alias = tmp
            .path()
            .join("Microsoft")
            .join("WindowsApps")
            .join("hermes.exe");
        std::fs::create_dir_all(alias.parent().unwrap()).unwrap();
        std::fs::write(&alias, b"").unwrap();

        let found = resolve_hermes_binary_with_env(None, Some(tmp.path().as_os_str()), None, true)
            .expect("should find msix alias");
        assert_eq!(found, alias);
    }

    #[test]
    fn profile_name_validation_blocks_injection_and_traversal() {
        assert!(validate_profile_name("default").is_ok());
        assert!(validate_profile_name("u76ae-u5361-u4e18").is_ok());
        assert!(validate_profile_name("皮卡丘").is_ok());
        assert!(validate_profile_name("").is_err());
        assert!(validate_profile_name("-p").is_err());
        assert!(validate_profile_name("--recover").is_err());
        assert!(validate_profile_name("../etc").is_err());
        assert!(validate_profile_name("a/b").is_err());
        assert!(validate_profile_name("a\\b").is_err());
    }

    #[test]
    fn ws_url_validation_restricts_cleartext_ws_to_loopback() {
        assert!(validate_gateway_ws_url("ws://127.0.0.1:8642/api/ws").is_ok());
        assert!(validate_gateway_ws_url("ws://localhost:8642/api/ws").is_ok());
        assert!(validate_gateway_ws_url("ws://[::1]:8642/api/ws").is_ok());
        assert!(validate_gateway_ws_url("wss://hermes.example.com/api/ws").is_ok());

        assert!(matches!(
            validate_gateway_ws_url("ws://192.168.1.50:8642/api/ws"),
            Err(HermesError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_gateway_ws_url("ws://hermes.example.com/api/ws"),
            Err(HermesError::InvalidUrl(_))
        ));
        assert!(matches!(
            validate_gateway_ws_url("http://127.0.0.1:8642/api/ws"),
            Err(HermesError::InvalidUrl(_))
        ));
    }

    #[test]
    fn stt_language_allowlist_validates_strictly() {
        assert_eq!(normalize_hermes_stt_language("zh").unwrap(), "zh");
        assert_eq!(normalize_hermes_stt_language("ZH ").unwrap(), "zh");
        assert_eq!(normalize_hermes_stt_language("en").unwrap(), "en");
        assert_eq!(normalize_hermes_stt_language("auto").unwrap(), "");
        assert_eq!(normalize_hermes_stt_language("").unwrap(), "");
        assert_eq!(normalize_hermes_stt_language("   ").unwrap(), "");
        assert!(normalize_hermes_stt_language("--inject").is_err());
        assert!(normalize_hermes_stt_language("fr").is_err());
        assert!(normalize_hermes_stt_language("zh-CN").is_err());
    }

    #[test]
    fn stt_model_idle_unload_and_patch_validation_are_strict() {
        assert_eq!(normalize_hermes_stt_model("turbo").unwrap(), "turbo");
        assert_eq!(
            normalize_hermes_stt_model(" LARGE-V3 ").unwrap(),
            "large-v3"
        );
        assert_eq!(normalize_hermes_stt_model("tinyasr").unwrap(), "tinyasr");
        assert!(normalize_hermes_stt_model("turbo;rm -rf /").is_err());
        assert!(normalize_hermes_stt_model("whisper-99").is_err());

        assert_eq!(validate_hermes_stt_idle_unload_seconds(0).unwrap(), 0);
        assert_eq!(
            validate_hermes_stt_idle_unload_seconds(MAX_HERMES_STT_IDLE_UNLOAD_SECONDS).unwrap(),
            MAX_HERMES_STT_IDLE_UNLOAD_SECONDS
        );
        assert!(
            validate_hermes_stt_idle_unload_seconds(MAX_HERMES_STT_IDLE_UNLOAD_SECONDS + 1)
                .is_err()
        );

        assert!(validate_stt_config_patch(&HermesSttConfigPatch::default()).is_err());
        assert!(validate_stt_config_patch(&HermesSttConfigPatch {
            local_model: Some("bad-model".into()),
            ..Default::default()
        })
        .is_err());
        assert!(validate_stt_config_patch(&HermesSttConfigPatch {
            enabled: Some(true),
            language: Some("auto".into()),
            local_model: Some("small".into()),
            idle_unload_seconds: Some(300),
        })
        .is_ok());
    }
}
