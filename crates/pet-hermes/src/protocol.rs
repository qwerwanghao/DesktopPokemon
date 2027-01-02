//! Exact Hermes `hermes-gateway-v1` JSON-RPC 2.0 wire types.
//!
//! Derived directly from the authoritative Hermes gateway contracts:
//! `tui_gateway/contracts/{canonical_hello,canonical_sessions,sessions,prompt_voice,
//! server_requests,profiles_vault_complete_foreign_subagents,events,config_free_tier_control,
//! tools_mcp_plugins,liveness}.py` and `apps/shared/src/json-rpc-{channel,gateway}.ts`.

use crate::error::{HermesError, RpcError};
use crate::secret::RedactedSecret;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// Valid Hermes per-turn `prompt.submit` surfaces (`gateway/session_surface.py:18`,
/// `persistence/authority/vocabulary.py:75`). Any other value (such as `"spotlight"`)
/// is rejected by canonical gateways with `4001 invalid_params`.
pub const VALID_HERMES_SURFACES: &[&str] = &["desktop", "cli", "tui", "hud", "voice-live"];

/// Strict decoded byte cap for image uploads (`image.attach_bytes`, 16 MiB).
pub const MAX_IMAGE_ATTACH_BYTES: usize = 16 * 1024 * 1024;
/// Strict decoded byte cap for PDF uploads (`pdf.attach`, 16 MiB).
pub const MAX_PDF_ATTACH_BYTES: usize = 16 * 1024 * 1024;
/// Strict decoded byte cap for audio/video uploads (`media.attach_bytes`, 64 MiB).
pub const MAX_MEDIA_ATTACH_BYTES: usize = 64 * 1024 * 1024;
/// Strict decoded byte cap for plain text/code file uploads (2 MiB).
pub const MAX_TEXT_ATTACH_BYTES: usize = 2 * 1024 * 1024;
/// Maximum attachments allowed on a single canonical `prompt.submit` (`_ATTACHMENT_LIMIT = 10`).
pub const MAX_PROMPT_ATTACHMENTS: usize = 10;

/// Returns true iff `surface` is one of Hermes's accepted `prompt.submit` surface values.
pub fn is_valid_hermes_surface(surface: &str) -> bool {
    VALID_HERMES_SURFACES.contains(&surface)
}

/// Deserialize a field as `T::default()` when missing OR explicitly JSON `null`.
fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Canonical WebSocket subprotocol name echoed by Hermes gateway on `/api/ws`.
pub const GATEWAY_WS_PROTOCOL: &str = "hermes-gateway-v1";
/// Prefix for the single-use ticket subprotocol entry sent during WebSocket upgrade.
pub const GATEWAY_WS_TICKET_PREFIX: &str = "hermes-gateway-ticket.";

// ── JSON-RPC 2.0 transport envelopes ────────────────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub(crate) struct JsonRpcRequestFrame<'a> {
    pub jsonrpc: &'static str,
    pub id: &'a str,
    pub method: &'a str,
    pub params: Value,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct JsonRpcResponseFrame<'a> {
    pub jsonrpc: &'static str,
    pub id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct InboundJsonRpcFrame {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Option<Value>,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

/// Raw `event` notification envelope (`frame.method == "event"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawGatewayEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub authority_epoch: Option<u64>,
    #[serde(default)]
    pub execution_generation: Option<u64>,
    #[serde(default)]
    pub payload: Value,
}

// ── Handshake & capabilities (`gateway.ready`, `client.hello`, `client.capabilities`) ──

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GatewayReadyPayload {
    #[serde(default)]
    pub skin: Option<Value>,
    #[serde(default)]
    pub change_events: Option<bool>,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub heartbeat: Option<bool>,
    #[serde(default)]
    pub session_authority: Option<bool>,
    #[serde(default)]
    pub reply_surface: Option<bool>,
    #[serde(default)]
    pub observe_computer: Option<bool>,
    #[serde(default)]
    pub skin_etag: Option<String>,
    #[serde(default)]
    pub skin_profile: Option<String>,
    #[serde(default)]
    pub resumed_handshake: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalClientIdentity {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientCapabilitiesParams {
    pub server_requests: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desktop_local: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<CanonicalClientIdentity>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ClientCapabilitiesResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub server_requests: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub declines_not_shown: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub canonical_clarify_batch: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub client_activity: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub client_activity_connection: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub project_sessions_paging: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub device_bridge: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHelloParams {
    pub capabilities: ClientCapabilitiesParams,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub watermarks: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub session_epochs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub session_profiles: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenRequestEntry {
    pub id: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionReplaySnapshot {
    pub session_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub events: Vec<RawGatewayEvent>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub latest_seq: u64,
    #[serde(default)]
    pub last_sequence: Option<u64>,
    #[serde(default)]
    pub epoch: Option<String>,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub truncated: bool,
    #[serde(default)]
    pub snapshot_required: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub count: usize,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionResumedResult {
    #[serde(default)]
    pub capabilities_result: Option<ClientCapabilitiesResult>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub skin_etag: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub per_session_replay: Vec<SessionReplaySnapshot>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub open_requests: Vec<OpenRequestEntry>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionEventsSinceResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub events: Vec<RawGatewayEvent>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub latest_seq: u64,
    #[serde(default)]
    pub last_sequence: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub truncated: bool,
    #[serde(default)]
    pub snapshot_required: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub count: usize,
    #[serde(default)]
    pub epoch: Option<String>,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub open_requests: Vec<OpenRequestEntry>,
}

// ── Profiles (`profiles.list`, `profiles.create`, `profiles.configure`, `profiles.describe`) ──

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileSessionPreview {
    pub id: String,
    #[serde(default)]
    pub resolved_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub preview: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub started_at: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub last_active: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub message_count: usize,
    #[serde(default)]
    pub live_message_count: Option<usize>,
}

/// The profile's canonical `"Bot Chat"` forever-session pointer (`ProfileCanonicalSession`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileCanonicalSession {
    pub id: String,
    pub resolved_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub root_title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub preview: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub started_at: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub last_active: f64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub message_count: usize,
    #[serde(default)]
    pub live_message_count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileRow {
    pub name: String,
    pub path: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub is_default: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display_name_from_machine: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub skill_count: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub previous_names: Vec<String>,
    #[serde(default)]
    pub last_session: Option<ProfileSessionPreview>,
    #[serde(default)]
    pub canonical_session: Option<ProfileCanonicalSession>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub has_avatar: bool,
    #[serde(default)]
    pub ui_meta: Option<Value>,
}

/// Decode a Hermes Unicode profile slug such as `u76ae-u5361-u4e18` into `"皮卡丘"`.
///
/// Returns `Some` only when every `-`-separated segment matches `^u[0-9a-fA-F]{4,6}$`
/// and every code point parses as a valid Unicode scalar value (`char`).
pub fn decode_unicode_profile_slug(slug: &str) -> Option<String> {
    let trimmed = slug.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut out = String::new();
    let mut count = 0usize;
    for segment in trimmed.split('-') {
        let hex = segment.strip_prefix('u')?;
        if !(4..=6).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let code_point = u32::from_str_radix(hex, 16).ok()?;
        let ch = char::from_u32(code_point)?;
        if ch.is_control() {
            return None;
        }
        out.push(ch);
        count += 1;
    }
    (count > 0).then_some(out)
}

/// Resolve the human-friendly display name for a Hermes profile.
///
/// Priority order:
/// 1. `display_name` if non-empty (trimmed) and `!= name`
/// 2. `ui_meta["hermes-bots"]["title"]` if non-empty string
/// 3. `ui_meta["display_name"]` if non-empty string
/// 4. If `name == "default"` -> `"默认智能体"`
/// 5. Decode Hermes `uXXXX-uXXXX` Unicode slug (e.g. `u76ae-u5361-u4e18` -> `"皮卡丘"`)
/// 6. Fallback: `name`.
pub fn resolve_profile_display_name(
    name: &str,
    display_name: &str,
    ui_meta: Option<&Value>,
) -> String {
    let trimmed_name = name.trim();
    let trimmed_display = display_name.trim();
    if !trimmed_display.is_empty() && trimmed_display != trimmed_name {
        return trimmed_display.to_owned();
    }
    if let Some(meta) = ui_meta {
        if let Some(title) = meta
            .get("hermes-bots")
            .and_then(|bots| bots.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return title.to_owned();
        }
        if let Some(meta_display) = meta
            .get("display_name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return meta_display.to_owned();
        }
    }
    if trimmed_name == "default" {
        return "默认智能体".to_owned();
    }
    if let Some(decoded) = decode_unicode_profile_slug(trimmed_name) {
        return decoded;
    }
    trimmed_name.to_owned()
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProfilesListResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub profiles: Vec<ProfileRow>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub bot_mode_protocol: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub install_id: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CreateProfileParams {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_auth: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror_credentials: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_skills: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CreateProfileResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ok: bool,
    pub name: String,
    pub path: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub soul_written: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub model_set: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConfigureProfileParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_expensive_model: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_skills: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_toolsets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_mcp_servers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_meta: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConfigureProfileResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub applied: Value,
    #[serde(default)]
    pub confirm_required: Option<bool>,
    #[serde(default)]
    pub confirm_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProfileModelPin {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub provider: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileCapabilityEntry {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileMcpEntry {
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub transport: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProfileDescription {
    pub name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub soul: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub model: ProfileModelPin,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub skills: Vec<ProfileCapabilityEntry>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub toolsets: Vec<Value>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub toolsets_pinned: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub mcp_servers: Vec<ProfileMcpEntry>,
}

fn default_true() -> bool {
    true
}

// ── Sessions (`session.*`) ──────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionListScope {
    Stored,
    Live,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ListSessionsParams {
    pub profile: Option<String>,
    pub title: Option<String>,
    pub limit: Option<u32>,
    pub include_hidden: bool,
    /// Used when talking to a canonical `session_authority` socket (defaults to `Stored`).
    pub scope: Option<SessionListScope>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub resolved_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub preview: String,
    #[serde(default)]
    pub started_at: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub message_count: usize,
    #[serde(default)]
    pub live_message_count: Option<usize>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default)]
    pub model: Option<String>,
}

impl SessionSummary {
    /// Canonical identifier usable with `session.resume` / `session.delete`.
    pub fn effective_id(&self) -> &str {
        self.session_id.as_deref().unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CreateSessionParams {
    pub profile: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub reasoning_effort: Option<String>,
    /// When true, sets `hidden: true` (and `close_on_disconnect: true` on legacy gateways)
    /// and tracks the session for automatic `session.delete` on switch/close/disconnect.
    pub ephemeral: bool,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptMessage {
    pub role: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub content: Option<Value>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub timestamp: Option<f64>,
    #[serde(default)]
    pub row_id: Option<i64>,
    #[serde(default)]
    pub display_kind: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub row_kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub session_id: String,
    #[serde(default)]
    pub stored_session_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub message_count: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub messages: Vec<TranscriptMessage>,
    #[serde(default)]
    pub info: Value,
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub revision: Option<u64>,
    #[serde(default)]
    pub execution_generation: Option<u64>,
    #[serde(default)]
    pub authority_epoch: Option<u64>,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub last_sequence: Option<u64>,
    #[serde(default)]
    pub subscription_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub open_requests: Vec<OpenRequestEntry>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SessionHistory {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub count: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub messages: Vec<TranscriptMessage>,
    #[serde(default)]
    pub fork_after_row_id: Option<i64>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameSessionResult {
    pub title: String,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub pending: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSessionResult {
    pub deleted: String,
}

// ── Prompts & Turn Events (`prompt.submit`, `session.interrupt`, usage) ─────

/// Explicit staged media attachment carried on canonical `prompt.submit`
/// (`tui_gateway/contracts/canonical_sessions.py:CanonicalAttachment`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalAttachment {
    pub path: String,
    pub mime: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SubmitPromptParams {
    pub session_id: String,
    pub text: String,
    pub profile: Option<String>,
    /// If set, truncates/rewinds before this durable row ID before submitting
    /// (`truncate_before_row_id` + `confirm_truncate: true` on legacy; canonical rewind + submit).
    pub regenerate_from_row_id: Option<i64>,
    pub surface: Option<String>,
    pub display_kind: Option<String>,
    pub voice_turn: Option<bool>,
    pub queued: Option<bool>,
    pub submission_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<CanonicalAttachment>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SubmitPromptResult {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub voice_stopped: Option<bool>,
    #[serde(default)]
    pub user_row_id: Option<i64>,
    #[serde(default)]
    pub admission_id: Option<String>,
    #[serde(default)]
    pub sequence: Option<u64>,
    #[serde(default)]
    pub execution_generation: Option<u64>,
    #[serde(default)]
    pub authority_epoch: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct InterruptSessionResult {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub interrupted: Option<bool>,
    #[serde(default)]
    pub execution_state: Option<String>,
    #[serde(default)]
    pub execution_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    #[default]
    Complete,
    Error,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PersistedTurn {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub row_ids: Vec<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub complete: bool,
    #[serde(default)]
    pub user_row_id: Option<i64>,
    #[serde(default)]
    pub final_assistant_row_id: Option<i64>,
    #[serde(default)]
    pub submission_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UsageSnapshot {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default)]
    pub reasoning: Option<u64>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub calls: Option<u64>,
    #[serde(default)]
    pub context_used: Option<u64>,
    #[serde(default)]
    pub context_max: Option<u64>,
    #[serde(default)]
    pub context_percent: Option<u64>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
}

// ── Server→Client Requests (`approval`, `clarify`, `sudo`, `secret`) ────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalChoice {
    Once,
    Session,
    Always,
    Deny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalJob {
    pub index: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ApprovalRequestPayload {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub request_id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub command: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub choices: Vec<ApprovalChoice>,
    #[serde(default)]
    pub allow_permanent: Option<bool>,
    #[serde(default)]
    pub allow_session: Option<bool>,
    #[serde(default)]
    pub smart_denied: Option<bool>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub access: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub risk: Option<String>,
    #[serde(default)]
    pub jobs: Option<Vec<ApprovalJob>>,
    #[serde(default)]
    pub runs_on: Option<String>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub effect: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClarifyQuestion {
    pub qid: String,
    pub question: String,
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ClarifyRequestPayload {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub questions: Vec<ClarifyQuestion>,
    #[serde(default)]
    pub answers: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)]
    pub owner: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SudoRequestPayload {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SecretRequestPayload {
    pub env_var: String,
    pub prompt: String,
    #[serde(default)]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClarifyOutcome {
    Submitted,
    TimedOut,
    Cancelled,
}

/// Client's answer to an open Hermes server→client request (`srq-*`).
///
/// SECURITY: `Sudo` and `Secret` variants hold [`RedactedSecret`] so passwords and
/// secrets are never exposed via `Debug` logs.
#[derive(Clone)]
pub enum ServerRequestResponse {
    Approval {
        choice: ApprovalChoice,
        all: Option<bool>,
        reason: Option<String>,
        include: Option<Vec<u32>>,
    },
    Clarify {
        answers: Option<BTreeMap<String, Option<String>>>,
        outcome: Option<ClarifyOutcome>,
    },
    Sudo {
        value: RedactedSecret,
    },
    Secret {
        value: RedactedSecret,
    },
    Raw(Value),
    Error {
        code: i32,
        message: String,
    },
}

impl fmt::Debug for ServerRequestResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Approval {
                choice,
                all,
                reason,
                include,
            } => f
                .debug_struct("Approval")
                .field("choice", choice)
                .field("all", all)
                .field("reason", reason)
                .field("include", include)
                .finish(),
            Self::Clarify { answers, outcome } => f
                .debug_struct("Clarify")
                .field("answers", answers)
                .field("outcome", outcome)
                .finish(),
            Self::Sudo { value } => f.debug_struct("Sudo").field("value", value).finish(),
            Self::Secret { value } => f.debug_struct("Secret").field("value", value).finish(),
            Self::Raw(v) => f.debug_tuple("Raw").field(v).finish(),
            Self::Error { code, message } => f
                .debug_struct("Error")
                .field("code", code)
                .field("message", message)
                .finish(),
        }
    }
}

impl ServerRequestResponse {
    /// Convert into the JSON-RPC `result` or `error` payload for wire transmission.
    pub(crate) fn into_wire(self) -> Result<Value, RpcError> {
        match self {
            Self::Approval {
                choice,
                all,
                reason,
                include,
            } => {
                let mut map = serde_json::Map::new();
                map.insert(
                    "choice".into(),
                    serde_json::to_value(choice).unwrap_or(Value::String("deny".into())),
                );
                if let Some(a) = all {
                    map.insert("all".into(), Value::Bool(a));
                }
                if let Some(r) = reason {
                    map.insert("reason".into(), Value::String(r));
                }
                if let Some(inc) = include {
                    map.insert("include".into(), serde_json::json!(inc));
                }
                Ok(Value::Object(map))
            }
            Self::Clarify { answers, outcome } => {
                let mut map = serde_json::Map::new();
                if let Some(ans) = answers {
                    map.insert(
                        "answers".into(),
                        serde_json::to_value(ans).unwrap_or(Value::Null),
                    );
                }
                if let Some(o) = outcome {
                    map.insert(
                        "outcome".into(),
                        serde_json::to_value(o).unwrap_or(Value::Null),
                    );
                }
                Ok(Value::Object(map))
            }
            Self::Sudo { value } | Self::Secret { value } => {
                Ok(serde_json::json!({ "value": value.expose() }))
            }
            Self::Raw(v) => Ok(v),
            Self::Error { code, message } => Err(RpcError {
                code,
                message,
                data: None,
            }),
        }
    }
}

// ── Voice & Config (`voice.toggle`, `voice.record`, `voice.tts`, `config.get`/`show`) ──

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceToggleAction {
    Status,
    On,
    Off,
    Tts,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VoiceToggleResult {
    pub enabled: bool,
    #[serde(default)]
    pub record_key: String,
    #[serde(default)]
    pub tts: bool,
    #[serde(default)]
    pub stop_hint: Option<String>,
    #[serde(default)]
    pub available: Option<bool>,
    #[serde(default)]
    pub audio_available: Option<bool>,
    #[serde(default)]
    pub stt_available: Option<bool>,
    #[serde(default)]
    pub details: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceRecordAction {
    Start,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceRecordStatus {
    Recording,
    Stopped,
    Busy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceRecordResult {
    pub status: VoiceRecordStatus,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceTtsResult {
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConfigGetResult {
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub home: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub config: Option<Value>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub mtime: Option<f64>,
    #[serde(default)]
    pub mcp_rev: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSection {
    pub title: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConfigShowResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub sections: Vec<ConfigSection>,
}

/// Classification of whether an ASR (STT) or TTS engine runs locally or remotely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceProviderLocality {
    Local,
    Remote,
    Disabled,
    Unknown,
}

/// Privacy disclosure summary for Hermes voice providers (ASR/STT & TTS).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoicePrivacyDisclosure {
    pub stt_enabled: Option<bool>,
    pub stt_provider: Option<String>,
    #[serde(default)]
    pub stt_language: Option<String>,
    #[serde(default)]
    pub stt_local_model: Option<String>,
    #[serde(default)]
    pub stt_idle_unload_seconds: Option<u64>,
    pub stt_locality: VoiceProviderLocality,
    pub tts_provider: Option<String>,
    #[serde(default)]
    pub tts_voice: Option<String>,
    pub tts_locality: VoiceProviderLocality,
    pub auto_tts: Option<bool>,
    pub source: String,
}

/// Classify a Hermes STT/ASR provider identifier as local vs remote.
pub fn classify_stt_provider(
    provider: Option<&str>,
    enabled: Option<bool>,
) -> VoiceProviderLocality {
    if enabled == Some(false) {
        return VoiceProviderLocality::Disabled;
    }
    let Some(raw) = provider.map(str::trim).filter(|s| !s.is_empty()) else {
        return VoiceProviderLocality::Unknown;
    };
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "local"
        | "local_command"
        | "faster-whisper"
        | "faster_whisper"
        | "whisper-local"
        | "local faster-whisper" => VoiceProviderLocality::Local,
        "openai" | "groq" | "mistral" | "xai" | "elevenlabs" | "deepinfra" | "gemini"
        | "google" | "azure" | "deepgram" => VoiceProviderLocality::Remote,
        _ if lower.starts_with("local") => VoiceProviderLocality::Local,
        _ => VoiceProviderLocality::Unknown,
    }
}

/// Classify a Hermes TTS provider identifier as local vs remote.
pub fn classify_tts_provider(provider: Option<&str>) -> VoiceProviderLocality {
    let Some(raw) = provider.map(str::trim).filter(|s| !s.is_empty()) else {
        return VoiceProviderLocality::Unknown;
    };
    let lower = raw.to_ascii_lowercase();
    match lower.as_str() {
        "piper" | "neutts" | "kittentts" | "local" | "local_command" | "system" | "sapi"
        | "espeak" => VoiceProviderLocality::Local,
        "edge" | "openai" | "elevenlabs" | "gemini" | "xai" | "mistral" | "deepinfra" | "nous"
        | "azure" | "google" => VoiceProviderLocality::Remote,
        _ if lower.starts_with("local") => VoiceProviderLocality::Local,
        _ => VoiceProviderLocality::Unknown,
    }
}

/// Extract voice privacy disclosure from `config.get { key: "full" }` JSON object.
pub fn disclosure_from_full_config(config: &Value) -> VoicePrivacyDisclosure {
    let stt = config.get("stt");
    let stt_enabled = stt.and_then(|s| s.get("enabled")).and_then(Value::as_bool);
    let stt_provider = stt
        .and_then(|s| s.get("provider"))
        .and_then(Value::as_str)
        .map(str::to_string);
    // Match Hermes precedence: non-empty `stt.local.language` wins over `stt.language`;
    // preserve explicit `Some("")` so UI distinguishes auto-detect from unset (`None`).
    let stt_language = stt.and_then(|s| {
        let local_lang = s
            .get("local")
            .and_then(|l| l.get("language"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if let Some(lang) = local_lang {
            return Some(lang.to_ascii_lowercase());
        }
        s.get("language")
            .and_then(Value::as_str)
            .map(|v| v.trim().to_ascii_lowercase())
    });
    let stt_local_model = stt
        .and_then(|s| s.get("local"))
        .and_then(|l| l.get("model"))
        .and_then(Value::as_str)
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty());
    let stt_idle_unload_seconds = stt
        .and_then(|s| s.get("local"))
        .and_then(|l| l.get("unload_after_idle_seconds"))
        .and_then(|v| {
            if let Some(n) = v.as_u64() {
                Some(n)
            } else if let Some(n) = v.as_i64() {
                Some(n.max(0) as u64)
            } else {
                v.as_str()
                    .and_then(|raw| raw.trim().parse::<i64>().ok())
                    .map(|n| n.max(0) as u64)
            }
        });

    let tts = config.get("tts");
    let tts_provider = tts
        .and_then(|t| t.get("provider"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let tts_voice = tts
        .and_then(|t| {
            let from_provider = tts_provider
                .as_deref()
                .map(|p| p.trim().to_ascii_lowercase())
                .filter(|p| !p.is_empty())
                .and_then(|p| t.get(&p))
                .and_then(|sec| sec.get("voice"))
                .and_then(Value::as_str);
            from_provider.or_else(|| {
                t.get("edge")
                    .and_then(|sec| sec.get("voice"))
                    .and_then(Value::as_str)
            })
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let auto_tts = config
        .get("voice")
        .and_then(|v| v.get("auto_tts"))
        .and_then(Value::as_bool);

    let stt_locality = classify_stt_provider(stt_provider.as_deref(), stt_enabled);
    let tts_locality = classify_tts_provider(tts_provider.as_deref());

    VoicePrivacyDisclosure {
        stt_enabled,
        stt_provider,
        stt_language,
        stt_local_model,
        stt_idle_unload_seconds,
        stt_locality,
        tts_provider,
        tts_voice,
        tts_locality,
        auto_tts,
        source: "config.get(full)".into(),
    }
}

/// Fallback voice privacy disclosure extracted from `config.show` display sections.
pub fn disclosure_from_config_show(show: &ConfigShowResult) -> VoicePrivacyDisclosure {
    let mut stt_provider = None;
    let mut tts_provider = None;
    for section in &show.sections {
        for row in &section.rows {
            if row.len() >= 2 {
                let key = row[0].to_ascii_lowercase();
                let val = row[1].trim();
                if val.is_empty() || val.starts_with('(') {
                    continue;
                }
                if key.contains("stt") || key.contains("asr") || key.contains("transcription") {
                    stt_provider = Some(val.to_string());
                } else if key.contains("tts") || key.contains("speech") {
                    tts_provider = Some(val.to_string());
                }
            }
        }
    }
    let stt_locality = classify_stt_provider(stt_provider.as_deref(), None);
    let tts_locality = classify_tts_provider(tts_provider.as_deref());
    VoicePrivacyDisclosure {
        stt_enabled: None,
        stt_provider,
        stt_language: None,
        stt_local_model: None,
        stt_idle_unload_seconds: None,
        stt_locality,
        tts_provider,
        tts_voice: None,
        tts_locality,
        auto_tts: None,
        source: "config.show".into(),
    }
}

// ── MCP server management RPCs (`mcp.servers.*`) ────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServersAddResult {
    #[serde(default)]
    pub ok: bool,
    pub name: String,
    #[serde(default)]
    pub server: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServersRemoveResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpProbeTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct McpServersTestResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ok: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tools: Vec<McpProbeTool>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub oauth_needed: bool,
}

// ── Slash commands (`complete.slash`, `slash.exec`, `command.dispatch`) ─────

/// One popover row returned by `complete.slash` (`CompletionItem`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SlashCompletionItem {
    pub text: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub display: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub meta: String,
    #[serde(default)]
    pub kind: Option<String>,
}

/// Ranked slash-command / skill completions returned by `complete.slash`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CompleteSlashResult {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub items: Vec<SlashCompletionItem>,
    #[serde(default)]
    pub replace_from: Option<usize>,
}

/// Structured result returned by `slash.exec` or `command.dispatch`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SlashExecResult {
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default, rename = "type")]
    pub directive_type: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub goal_resume: Option<String>,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub attachments_used: Option<bool>,
}

// ── Attachments (`image.attach_bytes`, `media.attach_bytes`, `pdf.attach`, `file.attach`) ──

/// Rendered PNG page entry returned by `pdf.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfPage {
    pub path: String,
    pub page: u32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub token_estimate: Option<u64>,
}

/// Normalized result returned by `attach_image_bytes`, `attach_media_bytes`,
/// `attach_pdf_bytes`, and `attach_file_bytes`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AttachBytesResult {
    pub attached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<Vec<PdfPage>>,
}

/// Sanitize a user-provided attachment filename to a safe basename (no path separators,
/// traversal segments, NUL, or control characters).
pub fn sanitize_attachment_filename(raw: &str) -> String {
    let trimmed = raw.trim();
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let mut cleaned = String::with_capacity(basename.len().min(128));
    for ch in basename.chars() {
        if cleaned.len() >= 128 {
            break;
        }
        if ch.is_control() || matches!(ch, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            cleaned.push('_');
        } else {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.trim().trim_matches('.');
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." || cleaned.contains("..") {
        let stripped = cleaned.replace("..", "_");
        let final_name = stripped.trim().trim_matches('.');
        if final_name.is_empty() {
            return "attachment".to_owned();
        }
        return final_name.to_owned();
    }
    cleaned.to_owned()
}

/// Strip an optional `data:<mime>;base64,` URI prefix and surrounding whitespace.
pub fn strip_base64_data_url_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("data:")
        .or_else(|| trimmed.strip_prefix("DATA:"))
    {
        if let Some((header, payload)) = rest.split_once(',') {
            if header.to_ascii_lowercase().ends_with(";base64") {
                return payload.trim();
            }
        }
    }
    trimmed
}

/// Strictly decode standard RFC 4648 base64 (stripping an optional `data:...;base64,`
/// prefix and ASCII whitespace) while enforcing a non-empty payload and `max_bytes`
/// cap before allocating the decoded buffer.
pub fn decode_base64_bounded(raw: &str, max_bytes: usize) -> Result<Vec<u8>, HermesError> {
    let body = strip_base64_data_url_prefix(raw);
    let compact: Vec<u8> = body.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if compact.is_empty() {
        return Err(HermesError::Rpc(RpcError {
            code: 4017,
            message: "empty attachment payload".into(),
            data: Some(serde_json::json!({ "reason": "invalid_params" })),
        }));
    }
    if compact.len() % 4 != 0 {
        return Err(HermesError::Rpc(RpcError {
            code: 4017,
            message: "invalid base64 length".into(),
            data: Some(serde_json::json!({ "reason": "invalid_params" })),
        }));
    }
    let padding = compact
        .iter()
        .rev()
        .take(2)
        .take_while(|&&b| b == b'=')
        .count();
    let estimated_bytes = (compact.len() / 4) * 3 - padding;
    if estimated_bytes == 0 {
        return Err(HermesError::Rpc(RpcError {
            code: 4017,
            message: "empty attachment payload".into(),
            data: Some(serde_json::json!({ "reason": "invalid_params" })),
        }));
    }
    if estimated_bytes > max_bytes {
        return Err(HermesError::ContentTooLarge {
            actual: estimated_bytes,
            max: max_bytes,
        });
    }

    let decode_char = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };

    let mut out = Vec::with_capacity(estimated_bytes);
    let (chunks, _) = compact.as_chunks::<4>();
    let total_chunks = chunks.len();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        let a = decode_char(chunk[0]).ok_or_else(invalid_b64_err)?;
        let b = decode_char(chunk[1]).ok_or_else(invalid_b64_err)?;
        let c_pad = chunk[2] == b'=';
        let d_pad = chunk[3] == b'=';
        if (c_pad || d_pad) && !is_last {
            return Err(invalid_b64_err());
        }
        if c_pad && !d_pad {
            return Err(invalid_b64_err());
        }
        out.push((a << 2) | (b >> 4));
        if !c_pad {
            let c = decode_char(chunk[2]).ok_or_else(invalid_b64_err)?;
            out.push((b << 4) | (c >> 2));
            if !d_pad {
                let d = decode_char(chunk[3]).ok_or_else(invalid_b64_err)?;
                out.push((c << 6) | d);
            }
        }
    }

    if out.len() > max_bytes {
        return Err(HermesError::ContentTooLarge {
            actual: out.len(),
            max: max_bytes,
        });
    }
    Ok(out)
}

fn invalid_b64_err() -> HermesError {
    HermesError::Rpc(RpcError {
        code: 4017,
        message: "data is not valid base64".into(),
        data: Some(serde_json::json!({ "reason": "invalid_params" })),
    })
}

/// Sniff canonical image `(ext, mime)` from magic bytes, falling back to the filename extension.
pub fn infer_image_mime_from_bytes_or_name(
    bytes: &[u8],
    filename: &str,
) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", "image/png"));
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(("gif", "image/gif"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => Some(("png", "image/png")),
        Some("jpg" | "jpeg") => Some(("jpg", "image/jpeg")),
        Some("gif") => Some(("gif", "image/gif")),
        Some("webp") => Some(("webp", "image/webp")),
        _ => None,
    }
}

/// Map a media filename extension (matching Hermes `gateway/session_images.py:_MEDIA_MIMES`)
/// to `(ext_without_dot, mime)`.
pub fn infer_media_ext_and_mime(filename: &str) -> Option<(&'static str, &'static str)> {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase())?;
    match ext.as_str() {
        "mp3" => Some(("mp3", "audio/mpeg")),
        "wav" => Some(("wav", "audio/wav")),
        "m4a" => Some(("m4a", "audio/mp4")),
        "aac" => Some(("aac", "audio/aac")),
        "ogg" => Some(("ogg", "audio/ogg")),
        "oga" => Some(("oga", "audio/ogg")),
        "opus" => Some(("opus", "audio/opus")),
        "flac" => Some(("flac", "audio/flac")),
        "weba" => Some(("weba", "audio/webm")),
        "aiff" => Some(("aiff", "audio/aiff")),
        "aif" => Some(("aif", "audio/aiff")),
        "amr" => Some(("amr", "audio/amr")),
        "mp4" => Some(("mp4", "video/mp4")),
        "m4v" => Some(("m4v", "video/mp4")),
        "mov" => Some(("mov", "video/quicktime")),
        "mkv" => Some(("mkv", "video/x-matroska")),
        "avi" => Some(("avi", "video/x-msvideo")),
        "mpeg" => Some(("mpeg", "video/mpeg")),
        "mpg" => Some(("mpg", "video/mpeg")),
        "3gp" => Some(("3gp", "video/3gpp")),
        "wmv" => Some(("wmv", "video/x-ms-wmv")),
        "flv" => Some(("flv", "video/x-flv")),
        "webm" => Some(("webm", "video/webm")),
        _ => None,
    }
}

/// Map a media MIME type (e.g., `audio/webm;codecs=opus`, `audio/mpeg`, `video/mp4`) to
/// `(ext_without_dot, canonical_mime)` for extensionless pasted blobs.
pub fn infer_media_ext_from_mime(mime: &str) -> Option<(&'static str, &'static str)> {
    let base = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "audio/mpeg" | "audio/mp3" => Some(("mp3", "audio/mpeg")),
        "audio/wav" | "audio/wave" | "audio/x-wav" => Some(("wav", "audio/wav")),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => Some(("m4a", "audio/mp4")),
        "audio/aac" => Some(("aac", "audio/aac")),
        "audio/ogg" => Some(("ogg", "audio/ogg")),
        "audio/opus" => Some(("opus", "audio/opus")),
        "audio/flac" | "audio/x-flac" => Some(("flac", "audio/flac")),
        "audio/webm" => Some(("weba", "audio/webm")),
        "audio/aiff" | "audio/x-aiff" => Some(("aiff", "audio/aiff")),
        "audio/amr" => Some(("amr", "audio/amr")),
        "video/mp4" => Some(("mp4", "video/mp4")),
        "video/quicktime" => Some(("mov", "video/quicktime")),
        "video/x-matroska" => Some(("mkv", "video/x-matroska")),
        "video/x-msvideo" => Some(("avi", "video/x-msvideo")),
        "video/mpeg" => Some(("mpeg", "video/mpeg")),
        "video/3gpp" => Some(("3gp", "video/3gpp")),
        "video/x-ms-wmv" => Some(("wmv", "video/x-ms-wmv")),
        "video/x-flv" => Some(("flv", "video/x-flv")),
        "video/webm" => Some(("webm", "video/webm")),
        _ => None,
    }
}

/// True iff `mime` is admissible on canonical `prompt.submit` `attachments`
/// (`gateway/session_ingress_media.py:_admissible_mime`).
pub fn is_admissible_attachment_mime(mime: &str) -> bool {
    let lower = mime.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    ) || lower.starts_with("audio/")
        || lower.starts_with("video/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_hermes_surfaces_strictly() {
        for valid in ["desktop", "cli", "tui", "hud", "voice-live"] {
            assert!(is_valid_hermes_surface(valid), "expected valid: {valid}");
        }
        for invalid in ["spotlight", "chat", "main", "pet-stage", "", "DESKTOP"] {
            assert!(
                !is_valid_hermes_surface(invalid),
                "expected invalid: {invalid}"
            );
        }
    }

    #[test]
    fn resolves_profile_display_names_with_exact_priority() {
        let meta_both = json!({
            "hermes-bots": { "title": "电鼠皮卡丘" },
            "display_name": "备用名字"
        });
        // 1. explicit display_name != name wins
        assert_eq!(
            resolve_profile_display_name("u76ae-u5361-u4e18", "小皮", Some(&meta_both)),
            "小皮"
        );
        // 2. ui_meta["hermes-bots"]["title"] wins when display_name empty or == name
        assert_eq!(
            resolve_profile_display_name(
                "u76ae-u5361-u4e18",
                "u76ae-u5361-u4e18",
                Some(&meta_both)
            ),
            "电鼠皮卡丘"
        );
        // 3. ui_meta["display_name"] when hermes-bots.title absent
        let meta_dn = json!({ "display_name": "耿鬼伙伴" });
        assert_eq!(
            resolve_profile_display_name("gengar-bot", "", Some(&meta_dn)),
            "耿鬼伙伴"
        );
        // 4. "default" -> "默认智能体"
        assert_eq!(
            resolve_profile_display_name("default", "default", None),
            "默认智能体"
        );
        assert_eq!(
            resolve_profile_display_name("default", "", None),
            "默认智能体"
        );
        // 5. Decode Hermes uXXXX-uXXXX slug
        assert_eq!(
            resolve_profile_display_name("u76ae-u5361-u4e18", "", None),
            "皮卡丘"
        );
        assert_eq!(
            resolve_profile_display_name("u803f-u9b3c", "u803f-u9b3c", None),
            "耿鬼"
        );
        // 6. Fallback to raw name when slug is not valid uXXXX format
        assert_eq!(
            resolve_profile_display_name("work-assistant", "", None),
            "work-assistant"
        );
        assert_eq!(decode_unicode_profile_slug("u76ae-nothex"), None);
        assert_eq!(decode_unicode_profile_slug("u123"), None);
        assert_eq!(
            decode_unicode_profile_slug("uD800"), // surrogate, invalid scalar
            None
        );
        assert_eq!(
            decode_unicode_profile_slug("u0000"), // NUL control char rejected
            None
        );
        assert_eq!(
            decode_unicode_profile_slug("u001b-u0041"), // ESC control char rejected
            None
        );
    }

    #[test]
    fn infers_media_ext_from_mime_and_validates_admissible_mimes() {
        assert_eq!(
            infer_media_ext_from_mime("audio/webm;codecs=opus"),
            Some(("weba", "audio/webm"))
        );
        assert_eq!(
            infer_media_ext_from_mime("video/mp4"),
            Some(("mp4", "video/mp4"))
        );
        assert_eq!(infer_media_ext_from_mime("text/plain"), None);
        assert!(is_admissible_attachment_mime("image/png"));
        assert!(is_admissible_attachment_mime("audio/mpeg"));
        assert!(is_admissible_attachment_mime("video/webm"));
        assert!(!is_admissible_attachment_mime("text/plain"));
        assert!(!is_admissible_attachment_mime("application/pdf"));
    }

    #[test]
    fn decodes_base64_bounded_and_rejects_oversize_or_invalid() {
        assert_eq!(decode_base64_bounded("SGVsbG8=", 16).unwrap(), b"Hello");
        assert_eq!(
            decode_base64_bounded("data:image/png;base64, SGVs\nbG8= ", 16).unwrap(),
            b"Hello"
        );
        assert!(decode_base64_bounded("", 16).is_err());
        assert!(decode_base64_bounded("not!valid", 16).is_err());
        assert!(decode_base64_bounded("SGVsbG8", 16).is_err());
        let err = decode_base64_bounded("SGVsbG8=", 4).unwrap_err();
        assert!(matches!(
            err,
            HermesError::ContentTooLarge { actual: 5, max: 4 }
        ));
    }

    #[test]
    fn sanitizes_attachment_filenames_against_traversal() {
        assert_eq!(sanitize_attachment_filename("../../etc/passwd"), "passwd");
        assert_eq!(
            sanitize_attachment_filename(r"C:\Users\alice\pic.png"),
            "pic.png"
        );
        assert_eq!(sanitize_attachment_filename(".."), "attachment");
        assert_eq!(sanitize_attachment_filename("a\x00b.txt"), "a_b.txt");
    }

    #[test]
    fn sniffs_image_magic_bytes() {
        assert_eq!(
            infer_image_mime_from_bytes_or_name(b"\x89PNG\r\n\x1a\nrest", "x.bin"),
            Some(("png", "image/png"))
        );
        assert_eq!(
            infer_image_mime_from_bytes_or_name(b"\xff\xd8\xff\xe0", "x"),
            Some(("jpg", "image/jpeg"))
        );
        assert_eq!(
            infer_image_mime_from_bytes_or_name(b"RIFF1234WEBPdata", ""),
            Some(("webp", "image/webp"))
        );
    }

    #[test]
    fn extracts_tts_voice_from_full_config_and_defaults_none_on_show() {
        let full = json!({
            "stt": { "enabled": true, "provider": "local" },
            "tts": {
                "provider": "edge",
                "edge": { "voice": "zh-CN-XiaoxiaoNeural" }
            },
            "voice": { "auto_tts": false }
        });
        let disc = disclosure_from_full_config(&full);
        assert_eq!(disc.tts_provider.as_deref(), Some("edge"));
        assert_eq!(disc.tts_voice.as_deref(), Some("zh-CN-XiaoxiaoNeural"));
        assert_eq!(disc.stt_locality, VoiceProviderLocality::Local);
        assert_eq!(disc.tts_locality, VoiceProviderLocality::Remote);

        let fallback = json!({
            "tts": {
                "provider": "openai",
                "edge": { "voice": "en-US-AriaNeural" }
            }
        });
        assert_eq!(
            disclosure_from_full_config(&fallback).tts_voice.as_deref(),
            Some("en-US-AriaNeural")
        );

        let shown = disclosure_from_config_show(&ConfigShowResult {
            sections: vec![ConfigSection {
                title: "Audio".into(),
                rows: vec![vec!["TTS".into(), "edge".into()]],
            }],
        });
        assert_eq!(shown.tts_voice, None);
        assert_eq!(shown.stt_language, None);
    }

    #[test]
    fn extracts_stt_language_with_local_override_and_preserves_auto() {
        let zh = disclosure_from_full_config(&json!({
            "stt": { "language": "zh", "local": { "language": "" } }
        }));
        assert_eq!(zh.stt_language.as_deref(), Some("zh"));

        let auto = disclosure_from_full_config(&json!({
            "stt": { "language": "", "local": { "language": "" } }
        }));
        assert_eq!(auto.stt_language.as_deref(), Some(""));

        let overridden = disclosure_from_full_config(&json!({
            "stt": { "language": "en", "local": { "language": "ZH" } }
        }));
        assert_eq!(overridden.stt_language.as_deref(), Some("zh"));

        let missing = disclosure_from_full_config(&json!({}));
        assert_eq!(missing.stt_language, None);
    }

    #[test]
    fn extracts_stt_enabled_local_model_and_idle_unload_seconds() {
        let configured = disclosure_from_full_config(&json!({
            "stt": {
                "enabled": false,
                "local": {
                    "model": " TURBO ",
                    "unload_after_idle_seconds": 300
                }
            }
        }));
        assert_eq!(configured.stt_enabled, Some(false));
        assert_eq!(configured.stt_local_model.as_deref(), Some("turbo"));
        assert_eq!(configured.stt_idle_unload_seconds, Some(300));

        let zero_val = disclosure_from_full_config(&json!({
            "stt": { "local": { "unload_after_idle_seconds": 0 } }
        }));
        assert_eq!(zero_val.stt_idle_unload_seconds, Some(0));

        let negative_clamped = disclosure_from_full_config(&json!({
            "stt": { "local": { "unload_after_idle_seconds": -30 } }
        }));
        assert_eq!(negative_clamped.stt_idle_unload_seconds, Some(0));

        let string_val = disclosure_from_full_config(&json!({
            "stt": { "local": { "unload_after_idle_seconds": "900" } }
        }));
        assert_eq!(string_val.stt_idle_unload_seconds, Some(900));

        let missing = disclosure_from_full_config(&json!({}));
        assert_eq!(missing.stt_enabled, None);
        assert_eq!(missing.stt_local_model, None);
        assert_eq!(missing.stt_idle_unload_seconds, None);

        let shown = disclosure_from_config_show(&ConfigShowResult { sections: vec![] });
        assert_eq!(shown.stt_local_model, None);
        assert_eq!(shown.stt_idle_unload_seconds, None);
    }
}
