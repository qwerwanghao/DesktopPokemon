//! Reverse local MCP server bridge exposing DesktopPokemon pet controls to Hermes.
//!
//! - [`PetControlBridge`] trait (implemented in `pet-agent` with `PetDirector` & `Workspace`,
//!   zero circular dependency) defines 5 deterministic tools:
//!   1. `pet_status`
//!   2. `list_reminders`
//!   3. `create_reminder`
//!   4. `pause_reminders`
//!   5. `switch_pet`
//! - [`McpBridgeServer`] runs a lightweight loopback Streamable-HTTP MCP JSON-RPC 2.0 server
//!   bound to `127.0.0.1:0` with a per-session CSPRNG 256-bit Bearer token, strict `Host` and
//!   `Origin` validation, and clean shutdown via [`CancellationToken`].
//! - Registration helpers use Hermes gateway JSON-RPC (`mcp.servers.remove` + `mcp.servers.add`,
//!   verified non-interactive on Hermes v1.1.0 & v1.1.2 because `hermes mcp add`/`remove` CLI
//!   prompt interactively on stdin and abort on EOF).

use crate::client::HermesClient;
use crate::discover::{resolve_hermes_binary, run_hermes_command, validate_profile_name};
use crate::error::{
    HermesError, HERMES_NOT_FOUND_CODE, JSON_RPC_INVALID_PARAMS, JSON_RPC_METHOD_NOT_FOUND,
    JSON_RPC_PARSE_ERROR,
};
use crate::protocol::{McpServersAddResult, McpServersTestResult};
use crate::secret::RedactedSecret;
use async_trait::async_trait;
use http::{HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Registered server name inside a Hermes profile's `mcp_servers`.
pub const DESKTOP_POKEMON_MCP_NAME: &str = "desktoppokemon";
/// Streamable-HTTP MCP endpoint path.
pub const MCP_HTTP_PATH: &str = "/mcp";
/// Supported MCP protocol version matching Hermes `tools/mcp/transport.py`.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Maximum incoming HTTP JSON-RPC request body size (256 KiB).
const MAX_HTTP_BODY_BYTES: usize = 256 * 1024;
/// Bound on reading HTTP headers and body to prevent slowloris stalls.
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(10);

// ── PetControlBridge trait & tool DTOs ──────────────────────────────────────

/// Error returned by a [`PetControlBridge`] implementation.
#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("operation unavailable: {0}")]
    Unavailable(String),
    #[error("bridge failure: {0}")]
    Internal(String),
}

/// Supported pet species identifiers for `switch_pet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PetKind {
    Pikachu,
    Gengar,
    Maple,
}

/// Supported pause presets for `pause_reminders`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausePreset {
    #[serde(rename = "30m")]
    ThirtyMinutes,
    #[serde(rename = "2h")]
    TwoHours,
    #[serde(rename = "rest_of_today")]
    RestOfToday,
    #[serde(rename = "resume")]
    Resume,
}

/// Optional work-schedule window for `create_reminder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkScheduleInput {
    /// Start hour in 24h local time (`0..=23`).
    pub start_hour: u8,
    /// End hour in 24h local time (`0..=23`).
    pub end_hour: u8,
    /// ISO weekday numbers (`1` = Monday .. `7` = Sunday).
    #[serde(default)]
    pub days_of_week: Vec<u8>,
}

/// Input arguments for `create_reminder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateReminderInput {
    pub title: String,
    pub kind: String,
    pub interval_minutes: u32,
    #[serde(default)]
    pub work_schedule: Option<WorkScheduleInput>,
}

/// Output of `pet_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PetStatusSnapshot {
    pub active_pet: String,
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<String>,
    pub active_reminders_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_fire_at: Option<String>,
    pub summary: String,
}

/// One reminder rule in `list_reminders` / `create_reminder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderRuleSummary {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub interval_minutes: u32,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_fire_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_schedule: Option<WorkScheduleInput>,
}

/// One completion entry recorded today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderCompletionSummary {
    pub rule_id: String,
    pub title: String,
    pub completed_at: String,
}

/// Output of `list_reminders`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderListSnapshot {
    pub rules: Vec<ReminderRuleSummary>,
    pub today_completions: Vec<ReminderCompletionSummary>,
}

/// Output of `pause_reminders`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseRemindersResult {
    pub preset: PausePreset,
    pub paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_until: Option<String>,
    pub message: String,
}

/// Output of `switch_pet`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchPetResult {
    pub active_pet: PetKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_pet: Option<String>,
    pub message: String,
}

/// Deterministic control surface implemented by `pet-agent` and exposed to Hermes over MCP.
#[async_trait]
pub trait PetControlBridge: Send + Sync {
    async fn pet_status(&self) -> Result<PetStatusSnapshot, BridgeError>;
    async fn list_reminders(&self) -> Result<ReminderListSnapshot, BridgeError>;
    async fn create_reminder(
        &self,
        input: CreateReminderInput,
    ) -> Result<ReminderRuleSummary, BridgeError>;
    async fn pause_reminders(
        &self,
        preset: PausePreset,
    ) -> Result<PauseRemindersResult, BridgeError>;
    async fn switch_pet(&self, pet_id: PetKind) -> Result<SwitchPetResult, BridgeError>;
}

// ── Loopback Streamable-HTTP MCP Server ─────────────────────────────────────

struct ServerState {
    bridge: Arc<dyn PetControlBridge>,
    token: RedactedSecret,
    session_id: String,
    port: u16,
}

/// Running handle to the local loopback MCP Streamable-HTTP server.
pub struct McpBridgeServer {
    addr: SocketAddr,
    token: RedactedSecret,
    cancel: CancellationToken,
    join: Option<JoinHandle<()>>,
}

impl McpBridgeServer {
    /// Bind on `127.0.0.1:0` with a freshly generated CSPRNG Bearer token and start serving.
    pub async fn start(
        bridge: Arc<dyn PetControlBridge>,
        cancel: CancellationToken,
    ) -> Result<Self, HermesError> {
        let token = RedactedSecret::generate_random_hex_token()?;
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;

        let shared = Arc::new(ServerState {
            bridge,
            token: token.clone(),
            session_id: Uuid::new_v4().to_string(),
            port: addr.port(),
        });

        let accept_cancel = cancel.clone();
        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = accept_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        let (stream, _peer) = match accepted {
                            Ok(pair) => pair,
                            Err(_) => continue,
                        };
                        let state = Arc::clone(&shared);
                        let conn_cancel = accept_cancel.clone();
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = service_fn(move |req: Request<Incoming>| {
                                let st = Arc::clone(&state);
                                async move { Ok::<_, std::convert::Infallible>(handle_http_request(st, req).await) }
                            });
                            let conn = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .header_read_timeout(HTTP_READ_TIMEOUT)
                                .serve_connection(io, svc);
                            tokio::pin!(conn);
                            tokio::select! {
                                _ = conn_cancel.cancelled() => {
                                    conn.as_mut().graceful_shutdown();
                                    let _ = tokio::time::timeout(Duration::from_millis(500), conn).await;
                                }
                                _ = &mut conn => {}
                            }
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            token,
            cancel,
            join: Some(join),
        })
    }

    /// Bound loopback socket address (`127.0.0.1:<port>`).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Full Streamable-HTTP MCP URL (`http://127.0.0.1:<port>/mcp`).
    pub fn endpoint_url(&self) -> String {
        format!("http://127.0.0.1:{}{MCP_HTTP_PATH}", self.addr.port())
    }

    /// Per-session random Bearer token (redacted in `Debug`/`Display`).
    pub fn token(&self) -> &RedactedSecret {
        &self.token
    }

    /// Trigger graceful shutdown and wait for the accept loop to stop.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(handle) = self.join.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), handle).await;
        }
    }
}

impl Drop for McpBridgeServer {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

async fn handle_http_request(
    state: Arc<ServerState>,
    req: Request<Incoming>,
) -> Response<Full<Bytes>> {
    // 1. Strict Host validation (DNS rebinding protection).
    if !validate_host_header(req.headers(), state.port) {
        return json_response(
            StatusCode::FORBIDDEN,
            json!({ "error": "forbidden host" }),
            None,
        );
    }

    // 2. Strict Origin validation (reject non-loopback browser origins).
    if !validate_origin_header(req.headers()) {
        return json_response(
            StatusCode::FORBIDDEN,
            json!({ "error": "forbidden origin" }),
            None,
        );
    }

    // 3. Path check.
    if req.uri().path() != MCP_HTTP_PATH {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "not found" }), None);
    }

    // 4. Constant-time Bearer token authentication.
    if !authorize_bearer(req.headers(), &state.token) {
        return Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header("content-type", "application/json")
            .header("www-authenticate", "Bearer realm=\"desktoppokemon-mcp\"")
            .body(Full::new(Bytes::from(
                r#"{"error":"unauthorized"}"#.to_string(),
            )))
            .expect("static response");
    }

    // 5. Method dispatch.
    match *req.method() {
        Method::DELETE => {
            return Response::builder()
                .status(StatusCode::OK)
                .body(Full::new(Bytes::new()))
                .expect("static response");
        }
        Method::GET => {
            return Response::builder()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .header("allow", "POST, DELETE")
                .body(Full::new(Bytes::new()))
                .expect("static response");
        }
        Method::POST => {}
        _ => {
            return Response::builder()
                .status(StatusCode::METHOD_NOT_ALLOWED)
                .header("allow", "POST, DELETE")
                .body(Full::new(Bytes::new()))
                .expect("static response");
        }
    }

    // 6. Read bounded request body with timeout.
    let body_bytes = match tokio::time::timeout(
        HTTP_READ_TIMEOUT,
        read_bounded_body(req.into_body(), MAX_HTTP_BODY_BYTES),
    )
    .await
    {
        Ok(Ok(b)) => b,
        Ok(Err(BodyReadError::TooLarge)) => {
            return json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({ "error": "payload too large" }),
                None,
            );
        }
        Ok(Err(BodyReadError::Io)) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({ "error": "failed to read request body" }),
                None,
            );
        }
        Err(_) => {
            return json_response(
                StatusCode::REQUEST_TIMEOUT,
                json!({ "error": "request body read timed out" }),
                None,
            );
        }
    };

    let parsed: Value = match serde_json::from_slice(&body_bytes) {
        Ok(v) => v,
        Err(e) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": JSON_RPC_PARSE_ERROR,
                        "message": format!("parse error: {e}")
                    }
                }),
                None,
            );
        }
    };

    dispatch_mcp_rpc(&state, parsed).await
}

enum BodyReadError {
    TooLarge,
    Io,
}

async fn read_bounded_body(mut body: Incoming, max: usize) -> Result<Vec<u8>, BodyReadError> {
    let mut buf = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| BodyReadError::Io)?;
        if let Some(data) = frame.data_ref() {
            if buf.len().saturating_add(data.len()) > max {
                return Err(BodyReadError::TooLarge);
            }
            buf.extend_from_slice(data);
        }
    }
    Ok(buf)
}

fn validate_host_header(headers: &HeaderMap, port: u16) -> bool {
    let mut iter = headers.get_all("host").iter();
    let Some(first) = iter.next() else {
        return false;
    };
    // Reject duplicate Host headers to prevent ambiguity / smuggling.
    if iter.next().is_some() {
        return false;
    }
    let Ok(raw) = first.to_str() else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    let expected_ip = format!("127.0.0.1:{port}");
    let expected_local = format!("localhost:{port}");
    lower == expected_ip || lower == expected_local || lower == "127.0.0.1" || lower == "localhost"
}

fn validate_origin_header(headers: &HeaderMap) -> bool {
    // Non-browser MCP clients (Hermes Python httpx, curl, tests) omit Origin.
    // Fail closed if ANY Origin header is non-UTF8, duplicate-evil, or non-loopback.
    for val in headers.get_all("origin") {
        let Ok(raw) = val.to_str() else {
            return false;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Ok(parsed) = url::Url::parse(trimmed) else {
            return false;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return false;
        }
        if !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
            return false;
        }
    }
    true
}

fn authorize_bearer(headers: &HeaderMap, expected: &RedactedSecret) -> bool {
    let Some(raw) = headers.get("authorization").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let trimmed = raw.trim();
    if trimmed.len() <= 7 {
        return false;
    }
    let (scheme, rest) = trimmed.split_at(7);
    if !scheme.eq_ignore_ascii_case("bearer ") {
        return false;
    }
    expected.ct_eq(rest.trim())
}

async fn dispatch_mcp_rpc(state: &ServerState, request: Value) -> Response<Full<Bytes>> {
    let Some(obj) = request.as_object() else {
        return json_response(
            StatusCode::BAD_REQUEST,
            rpc_error_value(Value::Null, JSON_RPC_INVALID_PARAMS, "expected JSON object"),
            None,
        );
    };

    let method = match obj.get("method").and_then(Value::as_str) {
        Some(m) => m,
        None => {
            return json_response(
                StatusCode::BAD_REQUEST,
                rpc_error_value(Value::Null, JSON_RPC_INVALID_PARAMS, "missing method"),
                None,
            );
        }
    };

    let id = obj.get("id").cloned();
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    // Notifications (no `id` or `notifications/initialized`) return 202 Accepted.
    if id.is_none() || method == "notifications/initialized" {
        return Response::builder()
            .status(StatusCode::ACCEPTED)
            .header("mcp-session-id", &state.session_id)
            .body(Full::new(Bytes::new()))
            .expect("static response");
    }

    let req_id = id.expect("checked above");
    let body = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": DESKTOP_POKEMON_MCP_NAME,
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": mcp_tool_definitions()
            }
        }),
        "tools/call" => handle_tool_call(&state.bridge, req_id, params).await,
        other => rpc_error_value(
            req_id,
            JSON_RPC_METHOD_NOT_FOUND,
            &format!("unknown MCP method: {other}"),
        ),
    };

    json_response(StatusCode::OK, body, Some(&state.session_id))
}

async fn handle_tool_call(
    bridge: &Arc<dyn PetControlBridge>,
    req_id: Value,
    params: Value,
) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error_value(req_id, JSON_RPC_INVALID_PARAMS, "missing tool name");
    };
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let outcome: Result<Value, Result<BridgeError, String>> = match name {
        "pet_status" => match bridge.pet_status().await {
            Ok(v) => Ok(serde_json::to_value(v).unwrap_or_else(|_| json!({}))),
            Err(e) => Err(Ok(e)),
        },
        "list_reminders" => match bridge.list_reminders().await {
            Ok(v) => Ok(serde_json::to_value(v).unwrap_or_else(|_| json!({}))),
            Err(e) => Err(Ok(e)),
        },
        "create_reminder" => match serde_json::from_value::<CreateReminderInput>(args) {
            Ok(input) => match validate_create_reminder_input(&input) {
                Ok(()) => match bridge.create_reminder(input).await {
                    Ok(v) => Ok(serde_json::to_value(v).unwrap_or_else(|_| json!({}))),
                    Err(e) => Err(Ok(e)),
                },
                Err(msg) => Err(Err(msg)),
            },
            Err(e) => Err(Err(format!("invalid create_reminder arguments: {e}"))),
        },
        "pause_reminders" => {
            #[derive(Deserialize)]
            struct PauseArgs {
                preset: PausePreset,
            }
            match serde_json::from_value::<PauseArgs>(args) {
                Ok(parsed) => match bridge.pause_reminders(parsed.preset).await {
                    Ok(v) => Ok(serde_json::to_value(v).unwrap_or_else(|_| json!({}))),
                    Err(e) => Err(Ok(e)),
                },
                Err(e) => Err(Err(format!("invalid pause_reminders arguments: {e}"))),
            }
        }
        "switch_pet" => {
            #[derive(Deserialize)]
            struct SwitchArgs {
                pet_id: PetKind,
            }
            match serde_json::from_value::<SwitchArgs>(args) {
                Ok(parsed) => match bridge.switch_pet(parsed.pet_id).await {
                    Ok(v) => Ok(serde_json::to_value(v).unwrap_or_else(|_| json!({}))),
                    Err(e) => Err(Ok(e)),
                },
                Err(e) => Err(Err(format!("invalid switch_pet arguments: {e}"))),
            }
        }
        other => {
            return rpc_error_value(
                req_id,
                JSON_RPC_INVALID_PARAMS,
                &format!("unknown tool: {other}"),
            );
        }
    };

    match outcome {
        Ok(structured) => {
            let text = serde_json::to_string(&structured).unwrap_or_else(|_| "{}".into());
            json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{ "type": "text", "text": text }],
                    "structuredContent": structured,
                    "isError": false
                }
            })
        }
        Err(Ok(bridge_err)) => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "content": [{ "type": "text", "text": bridge_err.to_string() }],
                "isError": true
            }
        }),
        Err(Err(param_err)) => rpc_error_value(req_id, JSON_RPC_INVALID_PARAMS, &param_err),
    }
}

fn validate_create_reminder_input(input: &CreateReminderInput) -> Result<(), String> {
    if input.title.trim().is_empty() || input.title.chars().count() > 120 {
        return Err("title must be 1..=120 non-whitespace characters".into());
    }
    if input.kind.trim().is_empty() || input.kind.chars().count() > 64 {
        return Err("kind must be 1..=64 non-whitespace characters".into());
    }
    if !(1..=1440).contains(&input.interval_minutes) {
        return Err("interval_minutes must be within 1..=1440".into());
    }
    if let Some(ws) = &input.work_schedule {
        if ws.start_hour > 23 || ws.end_hour > 23 {
            return Err("work_schedule start_hour/end_hour must be within 0..=23".into());
        }
        if ws.days_of_week.iter().any(|&d| !(1..=7).contains(&d)) {
            return Err("work_schedule days_of_week entries must be within 1..=7".into());
        }
    }
    Ok(())
}

/// Deterministic JSON-Schema definitions for all 5 DesktopPokemon MCP tools.
pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "pet_status",
            "description": "Get the active desktop pet, pause state, and reminder summary.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": "list_reminders",
            "description": "List reminder rules, next fire times, and today's completions.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": "create_reminder",
            "description": "Create or update a reminder rule with title, kind, interval_minutes, and optional work_schedule.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "minLength": 1, "maxLength": 120 },
                    "kind": { "type": "string", "minLength": 1, "maxLength": 64 },
                    "interval_minutes": { "type": "integer", "minimum": 1, "maximum": 1440 },
                    "work_schedule": {
                        "type": "object",
                        "properties": {
                            "start_hour": { "type": "integer", "minimum": 0, "maximum": 23 },
                            "end_hour": { "type": "integer", "minimum": 0, "maximum": 23 },
                            "days_of_week": {
                                "type": "array",
                                "items": { "type": "integer", "minimum": 1, "maximum": 7 }
                            }
                        },
                        "required": ["start_hour", "end_hour"]
                    }
                },
                "required": ["title", "kind", "interval_minutes"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        },
        {
            "name": "pause_reminders",
            "description": "Pause or resume desktop pet reminders using a preset (30m, 2h, rest_of_today, resume).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "enum": ["30m", "2h", "rest_of_today", "resume"]
                    }
                },
                "required": ["preset"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": "switch_pet",
            "description": "Switch the active 3D desktop companion pet (pikachu, gengar, maple).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "pet_id": {
                        "type": "string",
                        "enum": ["pikachu", "gengar", "maple"]
                    }
                },
                "required": ["pet_id"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }
    ])
}

fn rpc_error_value(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn json_response(
    status: StatusCode,
    body: Value,
    session_id: Option<&str>,
) -> Response<Full<Bytes>> {
    let payload = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
    let mut builder = Response::builder()
        .status(status)
        .header("content-type", "application/json");
    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }
    builder
        .body(Full::new(Bytes::from(payload)))
        .expect("valid HTTP response")
}

// ── Hermes Profile MCP Registration / Removal Helpers ───────────────────────

/// Register (or rotate port/token for) the `desktoppokemon` MCP server in a Hermes profile
/// via gateway JSON-RPC (`mcp.servers.remove` + `mcp.servers.add`).
///
/// Why JSON-RPC instead of `hermes mcp add`:
/// On Hermes v1.1.0 & v1.1.2, `hermes mcp add` and `hermes mcp remove` prompt interactively
/// on stdin (`input()`) and cancel without saving on EOF. The gateway `mcp.servers.*` RPCs
/// are non-interactive, permitted on any interactive `attach` ticket via `ws_legacy_fallback`,
/// store the Bearer token in the profile's `.env` as `MCP_DESKTOPPOKEMON_API_KEY`, and write
/// only the `${MCP_DESKTOPPOKEMON_API_KEY}` header reference into `config.yaml`.
pub async fn register_desktoppokemon_mcp(
    client: &HermesClient,
    profile: Option<&str>,
    endpoint_url: &str,
    bearer_token: &RedactedSecret,
) -> Result<McpServersAddResult, HermesError> {
    if let Some(p) = profile {
        validate_profile_name(p)?;
    }
    validate_loopback_mcp_url(endpoint_url)?;
    // Cleanly replace any prior registration (port/token changes per session).
    match client
        .mcp_servers_remove(DESKTOP_POKEMON_MCP_NAME, profile)
        .await
    {
        Ok(_) => {}
        Err(HermesError::Rpc(err)) if err.code == HERMES_NOT_FOUND_CODE => {}
        Err(err) => return Err(err),
    }

    client
        .mcp_servers_add(
            DESKTOP_POKEMON_MCP_NAME,
            profile,
            json!({
                "url": endpoint_url,
                "enabled": true
            }),
            Some(bearer_token),
        )
        .await
}

fn validate_loopback_mcp_url(endpoint_url: &str) -> Result<(), HermesError> {
    let parsed = url::Url::parse(endpoint_url)
        .map_err(|e| HermesError::InvalidUrl(format!("invalid MCP endpoint URL: {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(HermesError::InvalidUrl(
            "MCP endpoint URL must use http or https".into(),
        ));
    }
    if !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
        return Err(HermesError::InvalidUrl(
            "refusing to register non-loopback MCP endpoint URL".into(),
        ));
    }
    Ok(())
}

/// Remove the `desktoppokemon` MCP server entry from a Hermes profile via gateway JSON-RPC.
///
/// Returns `Ok(true)` if removed, `Ok(false)` if not present (`4064`).
pub async fn unregister_desktoppokemon_mcp(
    client: &HermesClient,
    profile: Option<&str>,
) -> Result<bool, HermesError> {
    if let Some(p) = profile {
        validate_profile_name(p)?;
    }
    match client
        .mcp_servers_remove(DESKTOP_POKEMON_MCP_NAME, profile)
        .await
    {
        Ok(res) => Ok(res.removed),
        Err(HermesError::Rpc(err)) if err.code == HERMES_NOT_FOUND_CODE => Ok(false),
        Err(err) => Err(err),
    }
}

/// Probe the registered `desktoppokemon` MCP server through the Hermes gateway (`mcp.servers.test`).
pub async fn test_desktoppokemon_mcp(
    client: &HermesClient,
    profile: Option<&str>,
) -> Result<McpServersTestResult, HermesError> {
    if let Some(p) = profile {
        validate_profile_name(p)?;
    }
    client
        .mcp_servers_test(DESKTOP_POKEMON_MCP_NAME, profile, true)
        .await
}

/// Non-interactive offline CLI fallback to remove `mcp_servers.desktoppokemon` when the gateway
/// is not running (`hermes [-p <profile>] config unset mcp_servers.desktoppokemon`).
pub async fn unregister_desktoppokemon_mcp_cli(
    binary_override: Option<&Path>,
    profile: Option<&str>,
) -> Result<(), HermesError> {
    let binary = resolve_hermes_binary(binary_override)?;
    let mut args: Vec<String> = Vec::new();
    if let Some(p) = profile {
        let valid = validate_profile_name(p)?;
        if valid != "default" {
            args.push("-p".into());
            args.push(valid.into());
        }
    }
    args.push("config".into());
    args.push("unset".into());
    args.push(format!("mcp_servers.{DESKTOP_POKEMON_MCP_NAME}"));

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_hermes_command(&binary, &arg_refs, Duration::from_secs(15)).await?;
    if out.exit_code == Some(0)
        || out.stderr.contains("Config key not set")
        || out.stdout.contains("Config key not set")
    {
        return Ok(());
    }
    Err(HermesError::CommandFailed {
        exit_code: out.exit_code,
        message: if out.stderr.trim().is_empty() {
            out.stdout.trim().to_string()
        } else {
            out.stderr.trim().to_string()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn origin_validation_rejects_non_utf8_and_duplicate_evil_headers() {
        // Absent Origin is allowed (non-browser MCP clients).
        let empty = HeaderMap::new();
        assert!(validate_origin_header(&empty));

        // Valid loopback Origin is allowed.
        let mut valid = HeaderMap::new();
        valid.append("origin", HeaderValue::from_static("http://127.0.0.1:5173"));
        assert!(validate_origin_header(&valid));

        // Invalid non-UTF8 Origin MUST fail closed (never treated as absent!).
        let mut non_utf8 = HeaderMap::new();
        non_utf8.append("origin", HeaderValue::from_bytes(b"\xff\xfe").unwrap());
        assert!(!validate_origin_header(&non_utf8));

        // Duplicate Origin where first is loopback and second is evil MUST fail closed.
        let mut dup_evil = HeaderMap::new();
        dup_evil.append("origin", HeaderValue::from_static("http://127.0.0.1:5173"));
        dup_evil.append("origin", HeaderValue::from_static("https://evil.example"));
        assert!(!validate_origin_header(&dup_evil));
    }

    #[test]
    fn host_validation_rejects_duplicate_and_non_utf8_headers() {
        let mut ok = HeaderMap::new();
        ok.append("host", HeaderValue::from_static("127.0.0.1:4321"));
        assert!(validate_host_header(&ok, 4321));

        let mut dup = HeaderMap::new();
        dup.append("host", HeaderValue::from_static("127.0.0.1:4321"));
        dup.append("host", HeaderValue::from_static("evil.example"));
        assert!(!validate_host_header(&dup, 4321));

        let mut non_utf8 = HeaderMap::new();
        non_utf8.append("host", HeaderValue::from_bytes(b"\xff\xfe").unwrap());
        assert!(!validate_host_header(&non_utf8, 4321));
    }
}
