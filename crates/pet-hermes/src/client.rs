//! Persistent WebSocket JSON-RPC 2.0 client for Hermes Gateway (`hermes-gateway-v1`).
//!
//! Features:
//! - Dials with `Sec-WebSocket-Protocol: hermes-gateway-v1, hermes-gateway-ticket.<ticket>`
//!   and verifies echoed `hermes-gateway-v1`.
//! - Performs `gateway.ready` -> `client.hello` handshake (carrying `server_requests: true`,
//!   `watermarks`, `session_epochs`, `session_profiles`) with automatic same-socket fallback
//!   to `client.capabilities` + `session.events.since` when the backend answers `-32601`.
//! - Bounded exponential-backoff reconnect loop that mints a fresh single-use ticket via
//!   [`GatewayConnector`] and replays missed events without duplicates.
//! - Tracks active session, streaming buffers, background/unread completions, open
//!   server→client requests, and ephemeral sessions (auto `session.delete` on switch/close/disconnect).

use crate::discover::{
    attach_gateway_with_options, validate_gateway_ws_url, AttachOptions, AttachResult,
};
use crate::error::{HermesError, RpcError, JSON_RPC_METHOD_NOT_FOUND};
use crate::persona::{self, ProfileMemoryFiles};
use crate::protocol::{
    decode_base64_bounded, disclosure_from_config_show, disclosure_from_full_config,
    infer_image_mime_from_bytes_or_name, infer_media_ext_and_mime, infer_media_ext_from_mime,
    is_admissible_attachment_mime, is_valid_hermes_surface, sanitize_attachment_filename,
    strip_base64_data_url_prefix, ApprovalRequestPayload, AttachBytesResult,
    CanonicalClientIdentity, ClarifyRequestPayload, ClientCapabilitiesParams,
    ClientCapabilitiesResult, ClientHelloParams, CompleteSlashResult, ConfigGetResult,
    ConfigShowResult, ConfigureProfileParams, ConfigureProfileResult, CreateProfileParams,
    CreateProfileResult, CreateSessionParams, DeleteSessionResult, GatewayReadyPayload,
    InboundJsonRpcFrame, InterruptSessionResult, JsonRpcRequestFrame, JsonRpcResponseFrame,
    ListSessionsParams, McpServersAddResult, McpServersRemoveResult, McpServersTestResult,
    OpenRequestEntry, PdfPage, PersistedTurn, ProfileDescription, ProfilesListResult,
    RawGatewayEvent, RenameSessionResult, SecretRequestPayload, ServerRequestResponse,
    SessionEventsSinceResult, SessionHistory, SessionListScope, SessionReplaySnapshot,
    SessionResumedResult, SessionSnapshot, SessionSummary, SlashExecResult, SubmitPromptParams,
    SubmitPromptResult, SudoRequestPayload, TranscriptMessage, TurnStatus, UsageSnapshot,
    VoicePrivacyDisclosure, VoiceRecordAction, VoiceRecordResult, VoiceToggleAction,
    VoiceToggleResult, VoiceTtsResult, GATEWAY_WS_PROTOCOL, MAX_IMAGE_ATTACH_BYTES,
    MAX_MEDIA_ATTACH_BYTES, MAX_PDF_ATTACH_BYTES, MAX_PROMPT_ATTACHMENTS,
};
use crate::secret::RedactedTicket;
use crate::state::{
    make_preview, ClientState, ConnectionState, EphemeralSessionEntry, HermesEvent,
    PendingServerRequest, ServerRequestKind, UnreadCompletion,
};
use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot, Notify};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const MAX_WS_FRAME_BYTES: usize = 8 * 1024 * 1024;
const MAX_WS_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
const EVENT_CHANNEL_CAPACITY: usize = 1024;

/// Bounded exponential backoff policy for reconnect attempts.
#[derive(Debug, Clone)]
pub struct ReconnectPolicy {
    pub enabled: bool,
    pub initial_delay: Duration,
    pub max_delay: Duration,
    pub max_attempts: Option<u32>,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            initial_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(15),
            max_attempts: None,
        }
    }
}

impl ReconnectPolicy {
    /// Compute bounded exponential backoff delay for 1-based `attempt`.
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(16);
        let base_ms = self
            .initial_delay
            .as_millis()
            .saturating_mul(1u128 << shift)
            .min(self.max_delay.as_millis());
        Duration::from_millis(base_ms as u64)
    }
}

/// Configuration for [`HermesClient`].
#[derive(Debug, Clone)]
pub struct HermesClientConfig {
    pub request_timeout: Duration,
    pub handshake_timeout: Duration,
    pub heartbeat_interval: Duration,
    pub heartbeat_deadline: Duration,
    pub reconnect: ReconnectPolicy,
    pub client_identity: Option<CanonicalClientIdentity>,
}

impl Default for HermesClientConfig {
    fn default() -> Self {
        Self {
            request_timeout: Duration::from_secs(30),
            handshake_timeout: Duration::from_secs(10),
            heartbeat_interval: Duration::from_secs(15),
            heartbeat_deadline: Duration::from_secs(45),
            reconnect: ReconnectPolicy::default(),
            client_identity: Some(CanonicalClientIdentity {
                name: "desktop-pokemon".into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                kind: Some("desktop".into()),
            }),
        }
    }
}

/// Supplies fresh WebSocket URL + single-use ticket on initial connect and every reconnect.
#[async_trait]
pub trait GatewayConnector: Send + Sync {
    async fn attach(&self) -> Result<AttachResult, HermesError>;
}

/// Default connector invoking `hermes [-p <profile>] gateway attach --json [--recover]`.
#[derive(Debug, Clone)]
pub struct CliGatewayConnector {
    pub options: AttachOptions,
}

impl CliGatewayConnector {
    pub fn new(profile: Option<String>, recover: bool, binary_override: Option<PathBuf>) -> Self {
        Self {
            options: AttachOptions {
                binary_override,
                profile,
                recover,
                timeout_secs: None,
            },
        }
    }
}

#[async_trait]
impl GatewayConnector for CliGatewayConnector {
    async fn attach(&self) -> Result<AttachResult, HermesError> {
        attach_gateway_with_options(&self.options).await
    }
}

/// Direct URL + ticket connector (useful for explicit gateway URLs and integration tests).
pub struct DirectGatewayConnector {
    url: String,
    ticket: RedactedTicket,
}

impl DirectGatewayConnector {
    pub fn new(url: impl Into<String>, ticket: RedactedTicket) -> Result<Self, HermesError> {
        let url = url.into();
        validate_gateway_ws_url(&url)?;
        Ok(Self { url, ticket })
    }
}

#[async_trait]
impl GatewayConnector for DirectGatewayConnector {
    async fn attach(&self) -> Result<AttachResult, HermesError> {
        Ok(AttachResult {
            url: self.url.clone(),
            protocol: GATEWAY_WS_PROTOCOL.into(),
            extra_protocols: Vec::new(),
            ticket: self.ticket.clone(),
            state: "ready".into(),
            reason_code: None,
            detail: None,
            endpoint: None,
            client_code_sha: None,
            windows_service_session: None,
        })
    }
}

type PendingMap = HashMap<String, oneshot::Sender<Result<Value, HermesError>>>;
type ReplayHoldMap = HashMap<String, Vec<RawGatewayEvent>>;

struct ClientInner {
    state: Mutex<ClientState>,
    events_tx: broadcast::Sender<HermesEvent>,
    outbound_tx: Mutex<Option<mpsc::UnboundedSender<String>>>,
    pending: Mutex<PendingMap>,
    outstanding_pings: Mutex<HashSet<String>>,
    replay_hold: Mutex<Option<ReplayHoldMap>>,
    next_rpc_id: AtomicU64,
    connected_notify: Notify,
    cancel: CancellationToken,
    config: HermesClientConfig,
    connector: Arc<dyn GatewayConnector>,
    bg_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl ClientInner {
    fn emit(&self, event: HermesEvent) {
        let _ = self.events_tx.send(event);
    }

    fn set_connection_state(&self, new_state: ConnectionState) {
        let changed = {
            let mut st = self.state.lock().expect("state lock");
            if st.connection_state.0 == new_state {
                false
            } else {
                st.connection_state.0 = new_state.clone();
                true
            }
        };
        if changed {
            self.emit(HermesEvent::ConnectionChanged {
                state: new_state.clone(),
            });
            if matches!(new_state, ConnectionState::Connected { .. }) {
                self.connected_notify.notify_waiters();
            }
        }
    }

    fn send_raw_frame(&self, frame: String) -> Result<(), HermesError> {
        let tx = self.outbound_tx.lock().expect("outbound lock").clone();
        match tx {
            Some(sender) => sender
                .send(frame)
                .map_err(|_| HermesError::Disconnected("websocket writer closed".into())),
            None => Err(HermesError::NotConnected),
        }
    }

    fn reject_all_pending(&self, reason: &str) {
        let mut pending = self.pending.lock().expect("pending lock");
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err(HermesError::Disconnected(reason.to_string())));
        }
        self.outstanding_pings.lock().expect("pings lock").clear();
    }

    async fn raw_rpc(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, HermesError> {
        let id = format!(
            "pet-{}",
            self.next_rpc_id.fetch_add(1, Ordering::Relaxed) + 1
        );
        let frame = JsonRpcRequestFrame {
            jsonrpc: "2.0",
            id: &id,
            method,
            params,
        };
        let encoded = serde_json::to_string(&frame)?;

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().expect("pending lock");
            pending.insert(id.clone(), tx);
        }

        if let Err(err) = self.send_raw_frame(encoded) {
            self.pending.lock().expect("pending lock").remove(&id);
            return Err(err);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(HermesError::Disconnected("pending RPC dropped".into())),
            Err(_) => {
                self.pending.lock().expect("pending lock").remove(&id);
                Err(HermesError::RpcTimeout {
                    method: method.to_string(),
                    timeout_ms: timeout.as_millis() as u64,
                })
            }
        }
    }

    fn send_server_request_reply(
        &self,
        request_id: &str,
        response: ServerRequestResponse,
    ) -> Result<(), HermesError> {
        let frame = match response.into_wire() {
            Ok(result) => JsonRpcResponseFrame {
                jsonrpc: "2.0",
                id: request_id,
                result: Some(result),
                error: None,
            },
            Err(error) => JsonRpcResponseFrame {
                jsonrpc: "2.0",
                id: request_id,
                result: None,
                error: Some(error),
            },
        };
        let encoded = serde_json::to_string(&frame)?;
        self.send_raw_frame(encoded)?;
        self.state
            .lock()
            .expect("state lock")
            .open_requests
            .remove(request_id);
        Ok(())
    }
}

/// Persistent Hermes gateway client with automatic reconnect, event replay, and typed RPCs.
#[derive(Clone)]
pub struct HermesClient {
    inner: Arc<ClientInner>,
}

impl HermesClient {
    /// Start a managed client backed by `hermes [-p <profile>] gateway attach --json`.
    pub fn start_managed(
        profile: Option<String>,
        recover: bool,
        binary_override: Option<PathBuf>,
        config: HermesClientConfig,
    ) -> Self {
        let connector = Arc::new(CliGatewayConnector::new(profile, recover, binary_override));
        Self::start_with_connector(connector, config)
    }

    /// Start a client connecting directly to `url` with `ticket`.
    pub fn start_direct(
        url: impl Into<String>,
        ticket: RedactedTicket,
        config: HermesClientConfig,
    ) -> Result<Self, HermesError> {
        let connector = Arc::new(DirectGatewayConnector::new(url, ticket)?);
        Ok(Self::start_with_connector(connector, config))
    }

    /// Start a client with any custom [`GatewayConnector`].
    pub fn start_with_connector(
        connector: Arc<dyn GatewayConnector>,
        config: HermesClientConfig,
    ) -> Self {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let inner = Arc::new(ClientInner {
            state: Mutex::new(ClientState::default()),
            events_tx,
            outbound_tx: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            outstanding_pings: Mutex::new(HashSet::new()),
            replay_hold: Mutex::new(None),
            next_rpc_id: AtomicU64::new(0),
            connected_notify: Notify::new(),
            cancel: CancellationToken::new(),
            config,
            connector,
            bg_task: tokio::sync::Mutex::new(None),
        });

        let task_inner = Arc::clone(&inner);
        let handle = tokio::spawn(async move {
            connection_loop(task_inner).await;
        });

        // Store the handle synchronously via try_lock (freshly constructed, uncontended).
        if let Ok(mut slot) = inner.bg_task.try_lock() {
            *slot = Some(handle);
        }

        Self { inner }
    }

    /// Subscribe to the broadcast stream of typed [`HermesEvent`] notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<HermesEvent> {
        self.inner.events_tx.subscribe()
    }

    /// Current connection state snapshot.
    pub fn connection_state(&self) -> ConnectionState {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .connection_state
            .0
            .clone()
    }

    /// True when the connected gateway advertised canonical `session_authority`.
    pub fn is_session_authority(&self) -> bool {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .session_authority
    }

    /// Wait until the WebSocket connection and `gateway.ready` + `client.hello`/capabilities
    /// handshake complete, or until `timeout` elapses.
    pub async fn wait_connected(&self, timeout: Duration) -> Result<(), HermesError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.inner.connected_notify.notified();
            if matches!(self.connection_state(), ConnectionState::Connected { .. }) {
                return Ok(());
            }
            if self.inner.cancel.is_cancelled() {
                return Err(HermesError::Disconnected("client cancelled".into()));
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(HermesError::RpcTimeout {
                    method: "connect".into(),
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            tokio::select! {
                _ = notified => {}
                _ = self.inner.cancel.cancelled() => {
                    return Err(HermesError::Disconnected("client cancelled".into()));
                }
                _ = tokio::time::sleep(remaining) => {
                    return Err(HermesError::RpcTimeout {
                        method: "connect".into(),
                        timeout_ms: timeout.as_millis() as u64,
                    });
                }
            }
        }
    }

    /// Cleanly shut down the client, best-effort deleting any tracked ephemeral sessions first.
    pub async fn disconnect(&self) {
        self.cleanup_ephemeral_sessions().await;
        self.inner.cancel.cancel();
        let handle = self.inner.bg_task.lock().await.take();
        if let Some(h) = handle {
            let _ = tokio::time::timeout(Duration::from_secs(3), h).await;
        }
        self.inner
            .set_connection_state(ConnectionState::Disconnected);
    }

    /// Set whether the host UI is hidden/unfocused (used to tag background/unread completions).
    pub fn set_ui_backgrounded(&self, backgrounded: bool) {
        self.inner.state.lock().expect("state lock").ui_backgrounded = backgrounded;
    }

    /// Current active/focused session ID, if any.
    pub fn active_session_id(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .active_session_id
            .clone()
    }

    /// Set the active session ID and mark it read. If switching away from a tracked ephemeral
    /// session, automatically deletes the old ephemeral session on the gateway.
    pub async fn switch_active_session(&self, session_id: Option<&str>) {
        let ephemeral_to_delete = {
            let mut st = self.inner.state.lock().expect("state lock");
            let prev = st.active_session_id.clone();
            st.active_session_id = session_id.map(str::to_string);
            if let Some(sid) = session_id {
                st.unread.remove(sid);
            }
            match prev {
                Some(old_id) if Some(old_id.as_str()) != session_id => {
                    st.untrack_ephemeral(&old_id)
                }
                _ => None,
            }
        };

        if let Some(ephemeral) = ephemeral_to_delete {
            let _ = self
                .delete_ephemeral_entry(&ephemeral, Duration::from_secs(5))
                .await;
        }
    }

    /// Mark a session's unread background completion as read.
    pub fn mark_session_read(&self, session_id: &str) {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .unread
            .remove(session_id);
    }

    /// Snapshot of all unread background completions.
    pub fn unread_completions(&self) -> Vec<UnreadCompletion> {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .unread
            .values()
            .cloned()
            .collect()
    }

    /// Snapshot of currently unanswered server→client requests (`approval`/`clarify`/`sudo`/`secret`).
    pub fn open_server_requests(&self) -> Vec<PendingServerRequest> {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .open_requests
            .values()
            .cloned()
            .collect()
    }

    /// Snapshot of tracked per-session replay watermarks.
    pub fn watermarks(&self) -> BTreeMap<String, u64> {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .watermarks_snapshot()
    }

    /// Snapshot of currently tracked ephemeral session IDs.
    pub fn tracked_ephemeral_sessions(&self) -> Vec<String> {
        self.inner
            .state
            .lock()
            .expect("state lock")
            .ephemeral_sessions
            .keys()
            .cloned()
            .collect()
    }

    /// Explicitly close and delete a tracked ephemeral session.
    pub async fn close_ephemeral_session(
        &self,
        session_id: &str,
    ) -> Result<Option<DeleteSessionResult>, HermesError> {
        let entry = {
            let mut st = self.inner.state.lock().expect("state lock");
            if st.active_session_id.as_deref() == Some(session_id) {
                st.active_session_id = None;
            }
            st.untrack_ephemeral(session_id)
        };
        match entry {
            Some(e) => self
                .delete_ephemeral_entry(&e, self.inner.config.request_timeout)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    /// Best-effort delete all currently tracked ephemeral sessions (called automatically on `disconnect`).
    pub async fn cleanup_ephemeral_sessions(&self) {
        let entries = self
            .inner
            .state
            .lock()
            .expect("state lock")
            .take_all_ephemeral();
        for entry in entries {
            let _ = self
                .delete_ephemeral_entry(&entry, Duration::from_secs(3))
                .await;
        }
    }

    async fn delete_ephemeral_entry(
        &self,
        entry: &EphemeralSessionEntry,
        timeout: Duration,
    ) -> Result<DeleteSessionResult, HermesError> {
        let target_id = if entry.stored_session_id.is_empty() {
            entry.session_id.as_str()
        } else {
            entry.stored_session_id.as_str()
        };
        self.delete_session_with_timeout(target_id, entry.profile.as_deref(), timeout)
            .await
    }

    // ── Generic typed RPC ────────────────────────────────────────────────────

    /// Invoke an arbitrary JSON-RPC method on the active gateway connection.
    pub async fn call_rpc<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T, HermesError> {
        let val = self
            .inner
            .raw_rpc(method, params, self.inner.config.request_timeout)
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    /// Invoke an arbitrary JSON-RPC method with an explicit timeout.
    pub async fn call_rpc_with_timeout<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<T, HermesError> {
        let val = self.inner.raw_rpc(method, params, timeout).await?;
        Ok(serde_json::from_value(val)?)
    }

    // ── Profiles / Agents RPCs ───────────────────────────────────────────────

    pub async fn list_profiles(
        &self,
        include_sessions: bool,
    ) -> Result<ProfilesListResult, HermesError> {
        self.call_rpc(
            "profiles.list",
            json!({ "include_sessions": include_sessions }),
        )
        .await
    }

    pub async fn create_profile(
        &self,
        params: CreateProfileParams,
    ) -> Result<CreateProfileResult, HermesError> {
        self.call_rpc("profiles.create", serde_json::to_value(params)?)
            .await
    }

    pub async fn configure_profile(
        &self,
        params: ConfigureProfileParams,
    ) -> Result<ConfigureProfileResult, HermesError> {
        self.call_rpc("profiles.configure", serde_json::to_value(params)?)
            .await
    }

    pub async fn describe_profile(
        &self,
        name: Option<&str>,
        profile: Option<&str>,
    ) -> Result<ProfileDescription, HermesError> {
        let mut map = serde_json::Map::new();
        if let Some(n) = name {
            map.insert("name".into(), Value::String(n.into()));
        }
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("profiles.describe", Value::Object(map)).await
    }

    /// Resolve a profile's directory strictly from `profiles.list` and read its `SOUL.md`.
    pub async fn read_profile_soul(
        &self,
        profile_name: &str,
    ) -> Result<Option<String>, HermesError> {
        let list = self.list_profiles(false).await?;
        let dir = persona::resolve_profile_dir(&list.profiles, profile_name)?;
        persona::read_profile_soul(&dir)
    }

    /// Resolve a profile's directory strictly from `profiles.list` and atomically write its `SOUL.md`.
    pub async fn write_profile_soul(
        &self,
        profile_name: &str,
        content: &str,
    ) -> Result<(), HermesError> {
        let list = self.list_profiles(false).await?;
        let dir = persona::resolve_profile_dir(&list.profiles, profile_name)?;
        persona::write_profile_soul(&dir, content)
    }

    /// Resolve a profile's directory strictly from `profiles.list` and read its `MEMORY.md` / `USER.md`.
    pub async fn read_profile_memory(
        &self,
        profile_name: &str,
    ) -> Result<ProfileMemoryFiles, HermesError> {
        let list = self.list_profiles(false).await?;
        let dir = persona::resolve_profile_dir(&list.profiles, profile_name)?;
        persona::read_profile_memory(&dir)
    }

    // ── Session RPCs ─────────────────────────────────────────────────────────

    pub async fn list_sessions(
        &self,
        params: ListSessionsParams,
    ) -> Result<Vec<SessionSummary>, HermesError> {
        let is_canonical = self
            .inner
            .state
            .lock()
            .expect("state lock")
            .session_authority;
        let mut map = serde_json::Map::new();
        if let Some(p) = params.profile {
            map.insert("profile".into(), Value::String(p));
        }
        if let Some(t) = params.title {
            map.insert("title".into(), Value::String(t));
        }
        if let Some(limit) = params.limit {
            map.insert("limit".into(), json!(limit));
        }
        if params.include_hidden {
            map.insert("include_hidden".into(), Value::Bool(true));
        }
        if is_canonical && !map.contains_key("title") {
            let scope = match params.scope.unwrap_or(SessionListScope::Stored) {
                SessionListScope::Stored => "stored",
                SessionListScope::Live => "live",
            };
            map.insert("scope".into(), Value::String(scope.into()));
        }

        let raw: Value = self.call_rpc("session.list", Value::Object(map)).await?;
        let rows = raw
            .get("sessions")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        Ok(serde_json::from_value(rows)?)
    }

    pub async fn create_session(
        &self,
        params: CreateSessionParams,
    ) -> Result<SessionSnapshot, HermesError> {
        let is_canonical = self
            .inner
            .state
            .lock()
            .expect("state lock")
            .session_authority;
        let mut map = serde_json::Map::new();
        if let Some(p) = &params.profile {
            map.insert("profile".into(), Value::String(p.clone()));
        }
        if let Some(t) = &params.title {
            map.insert("title".into(), Value::String(t.clone()));
        }
        if let Some(cwd) = &params.cwd {
            map.insert("cwd".into(), Value::String(cwd.clone()));
        }
        if let Some(model) = &params.model {
            map.insert("model".into(), Value::String(model.clone()));
        }
        if let Some(provider) = &params.provider {
            map.insert("provider".into(), Value::String(provider.clone()));
        }

        if is_canonical {
            map.insert("source".into(), Value::String("gui".into()));
            map.insert(
                "request_id".into(),
                Value::String(Uuid::new_v4().to_string()),
            );
            if let Some(effort) = &params.reasoning_effort {
                map.insert("reasoning".into(), Value::String(effort.clone()));
            }
            if params.ephemeral || params.hidden {
                map.insert("hidden".into(), Value::Bool(true));
            }
        } else {
            map.insert("source".into(), Value::String("gui".into()));
            if let Some(effort) = &params.reasoning_effort {
                map.insert("reasoning_effort".into(), Value::String(effort.clone()));
            }
            if params.ephemeral {
                map.insert("hidden".into(), Value::Bool(true));
                map.insert("close_on_disconnect".into(), Value::Bool(true));
            } else if params.hidden {
                map.insert("hidden".into(), Value::Bool(true));
            }
        }

        let snapshot: SessionSnapshot = self.call_rpc("session.create", Value::Object(map)).await?;

        self.record_snapshot_state(&snapshot, params.profile.as_deref());
        // Switch active session first so any previous ephemeral session is auto-deleted.
        self.switch_active_session(Some(&snapshot.session_id)).await;

        if params.ephemeral {
            let stored = snapshot
                .stored_session_id
                .clone()
                .unwrap_or_else(|| snapshot.session_id.clone());
            self.inner
                .state
                .lock()
                .expect("state lock")
                .track_ephemeral(EphemeralSessionEntry {
                    session_id: snapshot.session_id.clone(),
                    stored_session_id: stored,
                    profile: params.profile,
                });
        }

        Ok(snapshot)
    }

    pub async fn resume_session(
        &self,
        session_id: &str,
        profile: Option<&str>,
    ) -> Result<SessionSnapshot, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(session_id.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        let snapshot: SessionSnapshot = self.call_rpc("session.resume", Value::Object(map)).await?;
        self.record_snapshot_state(&snapshot, profile);
        self.switch_active_session(Some(&snapshot.session_id)).await;
        Ok(snapshot)
    }

    /// Open (or create) the canonical `"Bot Chat"` forever-session for `profile`:
    /// 1. Query `profiles.list(include_sessions=true)` for `canonical_session.resolved_id`
    ///    and resume it if present.
    /// 2. Otherwise try `session.resume` with `{ title: "Bot Chat", profile }` (falling back
    ///    to `session.list(title="Bot Chat")` on legacy gateways that refuse `title` on resume).
    /// 3. If still not found, create it with `session.create { title: "Bot Chat", source: "gui", profile }`.
    pub async fn open_bot_chat(
        &self,
        profile: Option<&str>,
    ) -> Result<SessionSnapshot, HermesError> {
        const BOT_CHAT_TITLE: &str = "Bot Chat";
        let target_profile = profile.map(str::trim).filter(|s| !s.is_empty());

        // Step 1: check `profiles.list(true)` -> `canonical_session.resolved_id`.
        if let Ok(list) = self.list_profiles(true).await {
            let matched = list.profiles.iter().find(|row| match target_profile {
                Some("default") | None => row.is_default || row.name == "default",
                Some(name) => row.name == name,
            });
            if let Some(resolved_id) = matched
                .and_then(|row| row.canonical_session.as_ref())
                .map(|cs| {
                    if !cs.resolved_id.trim().is_empty() {
                        cs.resolved_id.as_str()
                    } else {
                        cs.id.as_str()
                    }
                })
                .filter(|s| !s.trim().is_empty())
            {
                match self.resume_session(resolved_id, target_profile).await {
                    Ok(snap) => return Ok(snap),
                    Err(HermesError::Rpc(err))
                        if err.reason() == Some("not_found")
                            || err.code == crate::error::HERMES_NOT_FOUND_CODE => {}
                    Err(err) => return Err(err),
                }
            }
        }

        // Step 2: try `session.resume` with `{ title: "Bot Chat", profile }`.
        let mut resume_map = serde_json::Map::new();
        resume_map.insert("title".into(), Value::String(BOT_CHAT_TITLE.into()));
        if let Some(p) = target_profile {
            resume_map.insert("profile".into(), Value::String(p.into()));
        }
        match self
            .call_rpc::<SessionSnapshot>("session.resume", Value::Object(resume_map))
            .await
        {
            Ok(snap) => {
                self.record_snapshot_state(&snap, target_profile);
                self.switch_active_session(Some(&snap.session_id)).await;
                return Ok(snap);
            }
            Err(HermesError::Rpc(err))
                if err.reason() == Some("not_found")
                    || err.code == crate::error::HERMES_NOT_FOUND_CODE => {}
            Err(HermesError::Rpc(err))
                if err.reason() == Some("invalid_params")
                    || err.code == 4000
                    || err.code == 4001 =>
            {
                // Legacy standalone gateways require `session_id` on `session.resume` and reject
                // `title` via `extra="forbid"`. Look up the existing titled session first.
                if let Ok(rows) = self
                    .list_sessions(ListSessionsParams {
                        profile: target_profile.map(str::to_string),
                        title: Some(BOT_CHAT_TITLE.into()),
                        limit: Some(10),
                        include_hidden: true,
                        scope: None,
                    })
                    .await
                {
                    if let Some(existing) = rows.first() {
                        let target_id = existing
                            .resolved_id
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| existing.effective_id());
                        if let Ok(snap) = self.resume_session(target_id, target_profile).await {
                            return Ok(snap);
                        }
                    }
                }
            }
            Err(err) => return Err(err),
        }

        // Step 3: create canonical `"Bot Chat"` with `source: "gui"`.
        self.create_session(CreateSessionParams {
            profile: target_profile.map(str::to_string),
            title: Some(BOT_CHAT_TITLE.into()),
            ephemeral: false,
            hidden: false,
            ..CreateSessionParams::default()
        })
        .await
    }

    pub async fn session_history(
        &self,
        session_id: &str,
        profile: Option<&str>,
    ) -> Result<SessionHistory, HermesError> {
        let is_canonical = self
            .inner
            .state
            .lock()
            .expect("state lock")
            .session_authority;
        if is_canonical {
            let mut map = serde_json::Map::new();
            map.insert("session_id".into(), Value::String(session_id.into()));
            if let Some(p) = profile {
                map.insert("profile".into(), Value::String(p.into()));
            }
            map.insert("limit".into(), json!(200));
            map.insert("order".into(), Value::String("oldest".into()));
            match self
                .call_rpc::<Value>("session.transcript", Value::Object(map))
                .await
            {
                Ok(raw) => {
                    let rows: Vec<TranscriptMessage> = serde_json::from_value(
                        raw.get("rows")
                            .cloned()
                            .unwrap_or_else(|| Value::Array(Vec::new())),
                    )?;
                    let next_cursor = raw
                        .get("next_cursor")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return Ok(SessionHistory {
                        count: rows.len(),
                        messages: rows,
                        fork_after_row_id: None,
                        next_cursor,
                    });
                }
                Err(HermesError::Rpc(err)) if err.is_method_not_found() => {
                    // Fall through to legacy `session.history`.
                }
                Err(err) => return Err(err),
            }
        }

        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(session_id.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("session.history", Value::Object(map)).await
    }

    pub async fn rename_session(
        &self,
        session_id: &str,
        title: &str,
        profile: Option<&str>,
    ) -> Result<RenameSessionResult, HermesError> {
        let (is_canonical, revision) = {
            let st = self.inner.state.lock().expect("state lock");
            (
                st.session_authority,
                st.canonical_fences.get(session_id).and_then(|f| f.revision),
            )
        };

        if is_canonical {
            if let Some(expected_revision) = revision {
                let mut map = serde_json::Map::new();
                map.insert("session_id".into(), Value::String(session_id.into()));
                map.insert(
                    "request_id".into(),
                    Value::String(Uuid::new_v4().to_string()),
                );
                map.insert("expected_revision".into(), json!(expected_revision));
                map.insert("operation".into(), Value::String("rename".into()));
                map.insert("payload".into(), json!({ "title": title }));
                match self
                    .call_rpc::<Value>("session.mutate", Value::Object(map))
                    .await
                {
                    Ok(raw) => {
                        if let Some(rev) = raw.get("revision").and_then(Value::as_u64) {
                            self.inner.state.lock().expect("state lock").update_fences(
                                session_id,
                                Some(rev),
                                None,
                            );
                        }
                        let new_title = raw
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or(title)
                            .to_string();
                        return Ok(RenameSessionResult {
                            title: new_title,
                            session_key: Some(session_id.to_string()),
                            pending: None,
                        });
                    }
                    Err(HermesError::Rpc(err)) if err.is_method_not_found() => {}
                    Err(err) => return Err(err),
                }
            }
        }

        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(session_id.into()));
        map.insert("title".into(), Value::String(title.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("session.title", Value::Object(map)).await
    }

    pub async fn delete_session(
        &self,
        session_id: &str,
        profile: Option<&str>,
    ) -> Result<DeleteSessionResult, HermesError> {
        self.delete_session_with_timeout(session_id, profile, self.inner.config.request_timeout)
            .await
    }

    async fn delete_session_with_timeout(
        &self,
        session_id: &str,
        profile: Option<&str>,
        timeout: Duration,
    ) -> Result<DeleteSessionResult, HermesError> {
        let (is_canonical, fences) = {
            let st = self.inner.state.lock().expect("state lock");
            (
                st.session_authority,
                st.canonical_fences.get(session_id).cloned(),
            )
        };

        let result = if is_canonical {
            if let Some(f) = fences.as_ref().filter(|f| f.revision.is_some()) {
                let mut map = serde_json::Map::new();
                map.insert("session_id".into(), Value::String(session_id.into()));
                map.insert(
                    "request_id".into(),
                    Value::String(Uuid::new_v4().to_string()),
                );
                map.insert("expected_revision".into(), json!(f.revision.unwrap_or(0)));
                if let Some(gen) = f.execution_generation {
                    map.insert("expected_generation".into(), json!(gen));
                }
                map.insert("operation".into(), Value::String("delete".into()));
                map.insert("payload".into(), json!({}));
                match self
                    .call_rpc_with_timeout::<Value>("session.mutate", Value::Object(map), timeout)
                    .await
                {
                    Ok(_) => Ok(DeleteSessionResult {
                        deleted: session_id.to_string(),
                    }),
                    Err(HermesError::Rpc(err)) if err.is_method_not_found() => {
                        self.call_legacy_delete(session_id, profile, timeout).await
                    }
                    Err(err) => Err(err),
                }
            } else {
                match self.call_legacy_delete(session_id, profile, timeout).await {
                    Ok(res) => Ok(res),
                    Err(HermesError::Rpc(err)) if err.is_method_not_found() => {
                        let val: Value = self
                            .call_rpc_with_timeout(
                                "session.prune",
                                json!({ "ids": [session_id] }),
                                timeout,
                            )
                            .await?;
                        let deleted_count = val.get("deleted").and_then(Value::as_u64).unwrap_or(0);
                        let was_skipped = val
                            .get("skipped_ids")
                            .and_then(Value::as_array)
                            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(session_id)));
                        if deleted_count == 0 || was_skipped {
                            return Err(HermesError::Rpc(RpcError {
                                code: 4001,
                                message: format!(
                                    "session '{session_id}' was not deleted (skipped by gateway)"
                                ),
                                data: Some(val),
                            }));
                        }
                        Ok(DeleteSessionResult {
                            deleted: session_id.to_string(),
                        })
                    }
                    Err(err) => Err(err),
                }
            }
        } else {
            self.call_legacy_delete(session_id, profile, timeout).await
        };

        if result.is_ok() {
            let mut st = self.inner.state.lock().expect("state lock");
            st.untrack_ephemeral(session_id);
            st.remove_watermark(session_id);
            st.unread.remove(session_id);
            st.canonical_fences.remove(session_id);
            if st.active_session_id.as_deref() == Some(session_id) {
                st.active_session_id = None;
            }
        }
        result
    }

    async fn call_legacy_delete(
        &self,
        session_id: &str,
        profile: Option<&str>,
        timeout: Duration,
    ) -> Result<DeleteSessionResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(session_id.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        match self
            .call_rpc_with_timeout::<DeleteSessionResult>(
                "session.delete",
                Value::Object(map.clone()),
                timeout,
            )
            .await
        {
            Ok(res) => Ok(res),
            Err(HermesError::Rpc(err))
                if err.message.to_ascii_lowercase().contains("live")
                    || err.message.to_ascii_lowercase().contains("active") =>
            {
                // Legacy `session.delete` refuses while live; close first and retry once.
                let _ = self
                    .call_rpc_with_timeout::<Value>(
                        "session.close",
                        Value::Object(map.clone()),
                        timeout,
                    )
                    .await;
                self.call_rpc_with_timeout("session.delete", Value::Object(map), timeout)
                    .await
            }
            Err(err) => Err(err),
        }
    }

    // ── Prompts & Controls ───────────────────────────────────────────────────

    pub async fn submit_prompt(
        &self,
        params: SubmitPromptParams,
    ) -> Result<SubmitPromptResult, HermesError> {
        let (is_canonical, fences) = {
            let mut st = self.inner.state.lock().expect("state lock");
            st.set_session_profile(&params.session_id, params.profile.as_deref());
            (
                st.session_authority,
                st.canonical_fences.get(&params.session_id).cloned(),
            )
        };

        // On canonical authority sockets, regenerate/truncate travels as a revision-fenced
        // `session.mutate` rewind followed by plain `prompt.submit`.
        if is_canonical {
            if let Some(row_id) = params.regenerate_from_row_id {
                let mut cur_fences = fences.clone().unwrap_or_default();
                if cur_fences.revision.is_none() {
                    let _ = self
                        .resume_session(&params.session_id, params.profile.as_deref())
                        .await?;
                    cur_fences = self
                        .inner
                        .state
                        .lock()
                        .expect("state lock")
                        .canonical_fences
                        .get(&params.session_id)
                        .cloned()
                        .unwrap_or_default();
                }
                if cur_fences.revision.is_some() {
                    let mut attempt = 0;
                    loop {
                        let mut rewind = serde_json::Map::new();
                        rewind.insert(
                            "session_id".into(),
                            Value::String(params.session_id.clone()),
                        );
                        rewind.insert(
                            "request_id".into(),
                            Value::String(Uuid::new_v4().to_string()),
                        );
                        rewind.insert(
                            "expected_revision".into(),
                            json!(cur_fences.revision.unwrap_or(0)),
                        );
                        if let Some(gen) = cur_fences.execution_generation {
                            rewind.insert("expected_generation".into(), json!(gen));
                        }
                        rewind.insert("operation".into(), Value::String("rewind".into()));
                        rewind.insert("payload".into(), json!({ "target_message_id": row_id }));
                        match self
                            .call_rpc::<Value>("session.mutate", Value::Object(rewind))
                            .await
                        {
                            Ok(rewound) => {
                                self.inner.state.lock().expect("state lock").update_fences(
                                    &params.session_id,
                                    rewound.get("revision").and_then(Value::as_u64),
                                    rewound.get("execution_generation").and_then(Value::as_u64),
                                );
                                break;
                            }
                            Err(HermesError::Rpc(ref err)) if attempt == 0 => {
                                let msg_lower = err.message.to_ascii_lowercase();
                                let data_lower = err
                                    .data
                                    .as_ref()
                                    .map(|v| v.to_string().to_ascii_lowercase())
                                    .unwrap_or_default();
                                let stale_fence = err.code == 4009
                                    || msg_lower.contains("revision_conflict")
                                    || msg_lower.contains("generation_conflict")
                                    || msg_lower.contains("revision")
                                    || msg_lower.contains("generation")
                                    || data_lower.contains("revision_conflict")
                                    || data_lower.contains("generation_conflict");
                                if !stale_fence {
                                    return Err(HermesError::Rpc(err.clone()));
                                }
                                attempt += 1;
                                let _ = self
                                    .resume_session(&params.session_id, params.profile.as_deref())
                                    .await?;
                                cur_fences = self
                                    .inner
                                    .state
                                    .lock()
                                    .expect("state lock")
                                    .canonical_fences
                                    .get(&params.session_id)
                                    .cloned()
                                    .unwrap_or_default();
                            }
                            Err(err) => return Err(err),
                        }
                    }
                }
            }
        }

        let mut map = serde_json::Map::new();
        map.insert(
            "session_id".into(),
            Value::String(params.session_id.clone()),
        );
        map.insert("text".into(), Value::String(params.text));
        if let Some(p) = params.profile {
            map.insert("profile".into(), Value::String(p));
        }
        // Only send `surface` when it is an explicitly supported Hermes surface
        // (`desktop`/`cli`/`tui`/`hud`/`voice-live`). Arbitrary window labels such as
        // `"spotlight"` are rejected by Hermes `gateway/session_surface.py:37` with 4001.
        if let Some(surface) = params
            .surface
            .as_deref()
            .map(str::trim)
            .filter(|s| is_valid_hermes_surface(s))
        {
            map.insert("surface".into(), Value::String(surface.to_owned()));
        }
        if let Some(kind) = params.display_kind {
            map.insert("display_kind".into(), Value::String(kind));
        }
        if let Some(vt) = params.voice_turn {
            map.insert("voice_turn".into(), Value::Bool(vt));
        }
        if let Some(q) = params.queued {
            map.insert("queued".into(), Value::Bool(q));
        }

        if is_canonical {
            let sub_id = params
                .submission_id
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            map.insert("submission_id".into(), Value::String(sub_id));
            if let Some(attachments) = params.attachments {
                let admissible: Vec<_> = attachments
                    .into_iter()
                    .filter(|a| !a.path.trim().is_empty() && is_admissible_attachment_mime(&a.mime))
                    .collect();
                if !admissible.is_empty() {
                    if admissible.len() > MAX_PROMPT_ATTACHMENTS {
                        return Err(HermesError::Rpc(RpcError {
                            code: 4001,
                            message: "invalid_params".into(),
                            data: Some(
                                json!({ "reason": "invalid_params", "field": "attachments" }),
                            ),
                        }));
                    }
                    let wire: Vec<Value> = admissible
                        .into_iter()
                        .map(|a| json!({ "path": a.path, "mime": a.mime }))
                        .collect();
                    map.insert("attachments".into(), Value::Array(wire));
                }
            }
        } else if let Some(row_id) = params.regenerate_from_row_id {
            map.insert("truncate_before_row_id".into(), json!(row_id));
            map.insert("confirm_truncate".into(), Value::Bool(true));
        }

        let result: SubmitPromptResult = self.call_rpc("prompt.submit", Value::Object(map)).await?;
        if let Some(gen) = result.execution_generation {
            self.inner.state.lock().expect("state lock").update_fences(
                &params.session_id,
                None,
                Some(gen),
            );
        }
        Ok(result)
    }

    // ── Slash Commands (`complete.slash`, `slash.exec`, `command.dispatch`) ──

    /// Fetch ranked slash-command and skill completions matching `text` (`complete.slash`).
    pub async fn complete_slash(
        &self,
        text: &str,
        session_id: Option<&str>,
        profile: Option<&str>,
    ) -> Result<CompleteSlashResult, HermesError> {
        // Hermes `gateway/session_discovery.py:13` rejects non-string/null param values.
        let mut map = serde_json::Map::new();
        map.insert("text".into(), Value::String(text.to_owned()));
        if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("session_id".into(), Value::String(sid.to_owned()));
        }
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }
        self.call_rpc("complete.slash", Value::Object(map)).await
    }

    /// Execute a slash command against `session_id` via `slash.exec` (falling back to
    /// `command.dispatch` if the gateway responds `-32601`).
    pub async fn exec_slash(
        &self,
        command: &str,
        session_id: &str,
        profile: Option<&str>,
    ) -> Result<SlashExecResult, HermesError> {
        let trimmed_cmd = command.trim();
        let trimmed_sid = session_id.trim();
        if trimmed_cmd.is_empty() || trimmed_sid.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 4001,
                message: "invalid_params".into(),
                data: Some(json!({ "reason": "invalid_params" })),
            }));
        }
        let normalized = if trimmed_cmd.starts_with('/') {
            trimmed_cmd.to_owned()
        } else {
            format!("/{trimmed_cmd}")
        };
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
        map.insert("command".into(), Value::String(normalized.clone()));
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }
        match self
            .call_rpc::<SlashExecResult>("slash.exec", Value::Object(map))
            .await
        {
            Ok(res) => Ok(res),
            Err(HermesError::Rpc(err)) if err.is_method_not_found() => {
                let without_slash = normalized.trim_start_matches('/');
                let mut parts = without_slash.splitn(2, char::is_whitespace);
                let name = parts.next().unwrap_or_default().trim();
                let arg = parts.next().map(str::trim).unwrap_or_default();
                let mut dispatch_map = serde_json::Map::new();
                dispatch_map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
                dispatch_map.insert("name".into(), Value::String(name.to_owned()));
                if !arg.is_empty() {
                    dispatch_map.insert("arg".into(), Value::String(arg.to_owned()));
                }
                if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
                    dispatch_map.insert("profile".into(), Value::String(p.to_owned()));
                }
                self.call_rpc("command.dispatch", Value::Object(dispatch_map))
                    .await
            }
            Err(err) => Err(err),
        }
    }

    // ── Attachments (`image.attach_bytes`, `media.attach_bytes`, `pdf.attach`, `file.attach`) ──

    /// Upload base64 image bytes (`<= 16 MiB` decoded) to `image.attach_bytes`.
    pub async fn attach_image_bytes(
        &self,
        session_id: &str,
        filename: Option<&str>,
        content_base64: &str,
        profile: Option<&str>,
    ) -> Result<AttachBytesResult, HermesError> {
        let trimmed_sid = session_id.trim();
        if trimmed_sid.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 4001,
                message: "invalid_params".into(),
                data: Some(json!({ "reason": "invalid_params", "field": "session_id" })),
            }));
        }
        let decoded = decode_base64_bounded(content_base64, MAX_IMAGE_ATTACH_BYTES)?;
        let clean_name = filename
            .map(sanitize_attachment_filename)
            .filter(|s| !s.is_empty());
        let inferred = infer_image_mime_from_bytes_or_name(
            &decoded,
            clean_name.as_deref().unwrap_or_default(),
        );
        let Some((ext, inferred_mime)) = inferred else {
            return Err(HermesError::Rpc(RpcError {
                code: 4016,
                message: "unsupported image format".into(),
                data: Some(json!({ "reason": "invalid_params" })),
            }));
        };
        let compact_b64: String = strip_base64_data_url_prefix(content_base64)
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
        map.insert("content_base64".into(), Value::String(compact_b64));
        if let Some(name) = clean_name.as_deref() {
            map.insert("filename".into(), Value::String(name.to_owned()));
        }
        map.insert("ext".into(), Value::String(ext.to_owned()));
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }

        let raw: Value = self
            .call_rpc("image.attach_bytes", Value::Object(map))
            .await?;
        Ok(AttachBytesResult {
            attached: raw.get("attached").and_then(Value::as_bool).unwrap_or(true),
            path: raw.get("path").and_then(Value::as_str).map(str::to_string),
            mime: raw
                .get("mime")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some(inferred_mime.to_owned())),
            name: raw
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(clean_name),
            bytes: raw
                .get("bytes")
                .and_then(Value::as_u64)
                .map(|b| b as usize)
                .or(Some(decoded.len())),
            message: raw
                .get("message")
                .or_else(|| raw.get("text"))
                .and_then(Value::as_str)
                .map(str::to_string),
            kind: Some("image".into()),
            ref_text: None,
            text_preview: None,
            pages: None,
        })
    }

    /// Upload base64 audio/video bytes (`<= 64 MiB` decoded) to `media.attach_bytes`.
    /// When `filename` lacks an extension (e.g. a pasted blob), `mime` is used to derive
    /// the canonical media extension.
    pub async fn attach_media_bytes(
        &self,
        session_id: &str,
        filename: Option<&str>,
        mime: Option<&str>,
        content_base64: &str,
        profile: Option<&str>,
    ) -> Result<AttachBytesResult, HermesError> {
        let trimmed_sid = session_id.trim();
        if trimmed_sid.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 4001,
                message: "invalid_params".into(),
                data: Some(json!({ "reason": "invalid_params", "field": "session_id" })),
            }));
        }
        let decoded = decode_base64_bounded(content_base64, MAX_MEDIA_ATTACH_BYTES)?;
        let clean_name = filename
            .map(sanitize_attachment_filename)
            .filter(|s| !s.is_empty());
        let Some((ext, inferred_mime)) = clean_name
            .as_deref()
            .and_then(infer_media_ext_and_mime)
            .or_else(|| mime.and_then(infer_media_ext_from_mime))
        else {
            return Err(HermesError::Rpc(RpcError {
                code: 4016,
                message: "unsupported media extension".into(),
                data: Some(json!({ "reason": "invalid_params" })),
            }));
        };
        let effective_name = clean_name.map(|name| {
            if infer_media_ext_and_mime(&name).is_some() {
                name
            } else {
                format!("{name}.{ext}")
            }
        });
        let compact_b64: String = strip_base64_data_url_prefix(content_base64)
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
        map.insert("content_base64".into(), Value::String(compact_b64));
        if let Some(name) = effective_name.as_deref() {
            map.insert("filename".into(), Value::String(name.to_owned()));
        }
        map.insert("ext".into(), Value::String(ext.to_owned()));
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }

        let raw: Value = self
            .call_rpc("media.attach_bytes", Value::Object(map))
            .await?;
        Ok(AttachBytesResult {
            attached: raw.get("attached").and_then(Value::as_bool).unwrap_or(true),
            path: raw.get("path").and_then(Value::as_str).map(str::to_string),
            mime: raw
                .get("mime")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some(inferred_mime.to_owned())),
            name: raw
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(effective_name),
            bytes: raw
                .get("bytes")
                .and_then(Value::as_u64)
                .map(|b| b as usize)
                .or(Some(decoded.len())),
            message: raw
                .get("message")
                .or_else(|| raw.get("text"))
                .and_then(Value::as_str)
                .map(str::to_string),
            kind: raw
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some("media".into())),
            ref_text: None,
            text_preview: None,
            pages: None,
        })
    }

    /// Upload base64 PDF bytes (`<= 16 MiB` decoded) to `pdf.attach`, falling back to
    /// `file.attach` when a canonical gateway answers `-32601` or routes to legacy
    /// `4001 "session not found"` (`tui_gateway/ws.py:501`).
    pub async fn attach_pdf_bytes(
        &self,
        session_id: &str,
        filename: Option<&str>,
        content_base64: &str,
        profile: Option<&str>,
    ) -> Result<AttachBytesResult, HermesError> {
        let trimmed_sid = session_id.trim();
        if trimmed_sid.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 4001,
                message: "invalid_params".into(),
                data: Some(json!({ "reason": "invalid_params", "field": "session_id" })),
            }));
        }
        let decoded = decode_base64_bounded(content_base64, MAX_PDF_ATTACH_BYTES)?;
        let clean_name = filename
            .map(sanitize_attachment_filename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "document.pdf".into());
        let compact_b64: String = strip_base64_data_url_prefix(content_base64)
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
        map.insert("content_base64".into(), Value::String(compact_b64.clone()));
        map.insert("filename".into(), Value::String(clean_name.clone()));
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }

        match self
            .call_rpc_with_timeout::<Value>(
                "pdf.attach",
                Value::Object(map),
                Duration::from_secs(60),
            )
            .await
        {
            Ok(raw) => {
                let pages: Vec<PdfPage> = raw
                    .get("pages")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let first_path = pages.first().map(|p| p.path.clone());
                let mime = if first_path.is_some() {
                    Some("image/png".into())
                } else {
                    Some("application/pdf".into())
                };
                Ok(AttachBytesResult {
                    attached: raw.get("attached").and_then(Value::as_bool).unwrap_or(true),
                    path: first_path,
                    mime,
                    name: raw
                        .get("filename")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or(Some(clean_name)),
                    bytes: Some(decoded.len()),
                    message: raw
                        .get("text")
                        .or_else(|| raw.get("message"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    kind: Some("pdf".into()),
                    ref_text: None,
                    text_preview: None,
                    pages: (!pages.is_empty()).then_some(pages),
                })
            }
            Err(HermesError::Rpc(ref err)) if is_legacy_attach_fallback_error(err) => {
                match self
                    .attach_file_bytes(
                        trimmed_sid,
                        &clean_name,
                        "application/pdf",
                        &compact_b64,
                        decoded.len(),
                        profile,
                    )
                    .await
                {
                    Ok(mut res) => {
                        res.kind = Some("pdf".into());
                        // `file.attach` returns an `@file:` ref rather than a native image/media
                        // path; clear `path` so callers pass `ref_text`/`message` in prompt text
                        // instead of canonical `prompt.submit.attachments`.
                        res.path = None;
                        Ok(res)
                    }
                    Err(HermesError::Rpc(ref fb_err))
                        if is_legacy_attach_fallback_error(fb_err) =>
                    {
                        Err(HermesError::Rpc(RpcError {
                            code: 5028,
                            message: "pdf_attach_canonical_unsupported".into(),
                            data: Some(json!({ "reason": "pdf_attach_canonical_unsupported" })),
                        }))
                    }
                    Err(fb_err) => Err(fb_err),
                }
            }
            Err(err) => Err(err),
        }
    }

    /// Stage a non-image file via Hermes `file.attach` (`data_url` upload), returning its
    /// `@file:` ref in `ref_text` and `message`.
    pub async fn attach_file_bytes(
        &self,
        session_id: &str,
        filename: &str,
        mime: &str,
        compact_base64: &str,
        decoded_bytes: usize,
        profile: Option<&str>,
    ) -> Result<AttachBytesResult, HermesError> {
        let trimmed_sid = session_id.trim();
        if trimmed_sid.is_empty() {
            return Err(HermesError::Rpc(RpcError {
                code: 4001,
                message: "invalid_params".into(),
                data: Some(json!({ "reason": "invalid_params", "field": "session_id" })),
            }));
        }
        let clean_name = sanitize_attachment_filename(filename);
        let safe_mime = mime
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '+' | '.' | '-'))
            .collect::<String>();
        let safe_mime = if safe_mime.is_empty() {
            "application/octet-stream".to_owned()
        } else {
            safe_mime
        };
        let data_url = format!("data:{safe_mime};base64,{compact_base64}");
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(trimmed_sid.to_owned()));
        map.insert("data_url".into(), Value::String(data_url));
        map.insert("name".into(), Value::String(clean_name.clone()));
        if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty()) {
            map.insert("profile".into(), Value::String(p.to_owned()));
        }
        let raw: Value = self.call_rpc("file.attach", Value::Object(map)).await?;
        let ref_text = raw
            .get("ref_text")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(AttachBytesResult {
            attached: raw.get("attached").and_then(Value::as_bool).unwrap_or(true),
            path: raw.get("path").and_then(Value::as_str).map(str::to_string),
            mime: Some(safe_mime),
            name: raw
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or(Some(clean_name)),
            bytes: Some(decoded_bytes),
            message: ref_text.clone(),
            kind: Some("file".into()),
            ref_text,
            text_preview: None,
            pages: None,
        })
    }

    pub async fn interrupt_session(
        &self,
        session_id: &str,
        profile: Option<&str>,
    ) -> Result<InterruptSessionResult, HermesError> {
        let (is_canonical, generation) = {
            let st = self.inner.state.lock().expect("state lock");
            (
                st.session_authority,
                st.canonical_fences
                    .get(session_id)
                    .and_then(|f| f.execution_generation),
            )
        };
        let mut map = serde_json::Map::new();
        map.insert("session_id".into(), Value::String(session_id.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        if is_canonical {
            if let Some(gen) = generation {
                map.insert("execution_generation".into(), json!(gen));
            }
        }
        self.call_rpc("session.interrupt", Value::Object(map)).await
    }

    /// Answer an open server→client request (`approval`, `clarify`, `sudo`, `secret`)
    /// by sending a JSON-RPC 2.0 response frame with the matching `request_id`.
    pub async fn respond_server_request(
        &self,
        request_id: &str,
        response: ServerRequestResponse,
    ) -> Result<(), HermesError> {
        self.inner.send_server_request_reply(request_id, response)
    }

    // ── Voice & Config RPCs ──────────────────────────────────────────────────

    pub async fn voice_toggle(
        &self,
        action: VoiceToggleAction,
        profile: Option<&str>,
    ) -> Result<VoiceToggleResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("action".into(), serde_json::to_value(action)?);
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("voice.toggle", Value::Object(map)).await
    }

    pub async fn voice_record(
        &self,
        action: VoiceRecordAction,
        session_id: Option<&str>,
        profile: Option<&str>,
    ) -> Result<VoiceRecordResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("action".into(), serde_json::to_value(action)?);
        if let Some(sid) = session_id {
            map.insert("session_id".into(), Value::String(sid.into()));
        }
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("voice.record", Value::Object(map)).await
    }

    pub async fn voice_tts(
        &self,
        text: &str,
        stop: bool,
        profile: Option<&str>,
    ) -> Result<VoiceTtsResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("text".into(), Value::String(text.into()));
        map.insert("stop".into(), Value::Bool(stop));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("voice.tts", Value::Object(map)).await
    }

    pub async fn config_get(
        &self,
        key: &str,
        profile: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<ConfigGetResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("key".into(), Value::String(key.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        if let Some(sid) = session_id {
            map.insert("session_id".into(), Value::String(sid.into()));
        }
        self.call_rpc("config.get", Value::Object(map)).await
    }

    pub async fn config_show(
        &self,
        profile: Option<&str>,
    ) -> Result<ConfigShowResult, HermesError> {
        let mut map = serde_json::Map::new();
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("config.show", Value::Object(map)).await
    }

    /// Inspect configured ASR (STT) & TTS providers (local vs remote) via `config.get` / `config.show`.
    pub async fn inspect_voice_disclosure(
        &self,
        profile: Option<&str>,
    ) -> Result<VoicePrivacyDisclosure, HermesError> {
        if let Ok(full) = self.config_get("full", profile, None).await {
            if let Some(cfg) = full.config.as_ref() {
                let disclosure = disclosure_from_full_config(cfg);
                if disclosure.stt_provider.is_some()
                    || disclosure.tts_provider.is_some()
                    || disclosure.stt_enabled.is_some()
                {
                    return Ok(disclosure);
                }
            }
        }
        let shown = self.config_show(profile).await?;
        Ok(disclosure_from_config_show(&shown))
    }

    // ── MCP server management RPCs (used by mcp_bridge registration helper) ──

    pub async fn mcp_servers_add(
        &self,
        name: &str,
        profile: Option<&str>,
        config: Value,
        bearer_token: Option<&crate::secret::RedactedSecret>,
    ) -> Result<McpServersAddResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("name".into(), Value::String(name.into()));
        map.insert("config".into(), config);
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        if let Some(token) = bearer_token {
            map.insert("bearer_token".into(), Value::String(token.expose().into()));
        }
        self.call_rpc("mcp.servers.add", Value::Object(map)).await
    }

    pub async fn mcp_servers_remove(
        &self,
        name: &str,
        profile: Option<&str>,
    ) -> Result<McpServersRemoveResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("name".into(), Value::String(name.into()));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("mcp.servers.remove", Value::Object(map))
            .await
    }

    pub async fn mcp_servers_test(
        &self,
        name: &str,
        profile: Option<&str>,
        refresh: bool,
    ) -> Result<McpServersTestResult, HermesError> {
        let mut map = serde_json::Map::new();
        map.insert("name".into(), Value::String(name.into()));
        map.insert("refresh".into(), Value::Bool(refresh));
        if let Some(p) = profile {
            map.insert("profile".into(), Value::String(p.into()));
        }
        self.call_rpc("mcp.servers.test", Value::Object(map)).await
    }

    // ── Snapshot state helper ────────────────────────────────────────────────

    fn record_snapshot_state(&self, snapshot: &SessionSnapshot, profile: Option<&str>) {
        {
            let mut st = self.inner.state.lock().expect("state lock");
            st.set_session_profile(&snapshot.session_id, profile);
            st.update_fences(
                &snapshot.session_id,
                snapshot.revision,
                snapshot.execution_generation,
            );
            if let Some(ep) = snapshot.replay_epoch.as_deref() {
                st.adopt_session_epoch(&snapshot.session_id, ep);
            }
            if let Some(seq) = snapshot.last_sequence {
                st.advance_watermark(&snapshot.session_id, seq);
            }
        }
        for req in &snapshot.open_requests {
            deliver_server_request(&self.inner, &req.id, &req.method, req.params.clone(), true);
        }
    }
}

// ── Background WebSocket Connection & Reconnect Loop ────────────────────────

/// True when a Hermes gateway does not implement an attachment RPC on canonical sessions
/// (`-32601 unknown_method` OR legacy fallback `4001 "session not found"` from
/// `tui_gateway/ws.py:501` -> `session_registry.py:348`).
fn is_legacy_attach_fallback_error(rpc: &RpcError) -> bool {
    rpc.is_method_not_found()
        || rpc.reason() == Some("not_found")
        || (rpc.code == 4001
            && rpc
                .message
                .to_ascii_lowercase()
                .contains("session not found"))
}

async fn connection_loop(inner: Arc<ClientInner>) {
    let mut attempt: u32 = 0;

    loop {
        if inner.cancel.is_cancelled() {
            break;
        }

        if attempt == 0 {
            inner.set_connection_state(ConnectionState::Connecting);
        }

        let attach_res = tokio::select! {
            _ = inner.cancel.cancelled() => break,
            res = inner.connector.attach() => res,
        };

        let attach = match attach_res {
            Ok(a) => a,
            Err(err) => {
                attempt = attempt.saturating_add(1);
                if !should_retry(&inner.config.reconnect, attempt) {
                    inner.set_connection_state(ConnectionState::Error {
                        message: err.to_string(),
                    });
                    break;
                }
                let delay = inner.config.reconnect.delay_for_attempt(attempt);
                inner.set_connection_state(ConnectionState::Reconnecting {
                    attempt,
                    next_retry_ms: delay.as_millis() as u64,
                    reason: err.to_string(),
                });
                tokio::select! {
                    _ = inner.cancel.cancelled() => break,
                    _ = tokio::time::sleep(delay) => continue,
                }
            }
        };

        match run_single_connection(Arc::clone(&inner), attach).await {
            Ok(()) => {
                // Clean cancellation.
                break;
            }
            Err(reason) => {
                if inner.cancel.is_cancelled() {
                    break;
                }
                // Reset attempt counter if we had reached Connected on this socket.
                if matches!(
                    inner.state.lock().expect("state lock").connection_state.0,
                    ConnectionState::Connected { .. }
                ) {
                    attempt = 0;
                }
                attempt = attempt.saturating_add(1);
                if !should_retry(&inner.config.reconnect, attempt) {
                    inner.set_connection_state(ConnectionState::Error { message: reason });
                    break;
                }
                let delay = inner.config.reconnect.delay_for_attempt(attempt);
                inner.set_connection_state(ConnectionState::Reconnecting {
                    attempt,
                    next_retry_ms: delay.as_millis() as u64,
                    reason,
                });
                tokio::select! {
                    _ = inner.cancel.cancelled() => break,
                    _ = tokio::time::sleep(delay) => {}
                }
            }
        }
    }

    inner.set_connection_state(ConnectionState::Disconnected);
}

fn should_retry(policy: &ReconnectPolicy, attempt: u32) -> bool {
    if !policy.enabled {
        return false;
    }
    match policy.max_attempts {
        Some(max) => attempt <= max,
        None => true,
    }
}

async fn run_single_connection(
    inner: Arc<ClientInner>,
    attach: AttachResult,
) -> Result<(), String> {
    let mut request = attach
        .url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("invalid websocket request: {e}"))?;

    let subprotocols_header = attach.dial_subprotocols().join(", ");
    let header_value = http::HeaderValue::from_str(&subprotocols_header)
        .map_err(|e| format!("invalid subprotocol header: {e}"))?;
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", header_value);

    let mut ws_cfg = WebSocketConfig::default();
    ws_cfg.max_frame_size = Some(MAX_WS_FRAME_BYTES);
    ws_cfg.max_message_size = Some(MAX_WS_MESSAGE_BYTES);

    let (ws_stream, response) = tokio::select! {
        _ = inner.cancel.cancelled() => return Ok(()),
        res = tokio_tungstenite::connect_async_with_config(request, Some(ws_cfg), true) => {
            res.map_err(|e| format!("websocket dial failed: {e}"))?
        }
    };

    // Verify the server echoed the canonical subprotocol `hermes-gateway-v1`.
    let negotiated = response
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if negotiated != Some(attach.protocol.as_str()) {
        return Err(HermesError::ProtocolMismatch {
            expected: attach.protocol,
            actual: negotiated.map(str::to_string),
        }
        .to_string());
    }

    let (mut ws_sink, mut ws_read) = ws_stream.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    *inner.outbound_tx.lock().expect("outbound lock") = Some(out_tx.clone());

    // Arm replay hold for every session with an existing watermark before reading live frames.
    {
        let watermarks = inner
            .state
            .lock()
            .expect("state lock")
            .watermarks_snapshot();
        if !watermarks.is_empty() {
            let hold: ReplayHoldMap = watermarks
                .keys()
                .map(|sid| (sid.clone(), Vec::new()))
                .collect();
            *inner.replay_hold.lock().expect("replay_hold lock") = Some(hold);
        } else {
            *inner.replay_hold.lock().expect("replay_hold lock") = None;
        }
    }

    let writer_cancel = CancellationToken::new();
    let writer_cancel_clone = writer_cancel.clone();
    let (pong_tx, mut pong_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let writer_handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = writer_cancel_clone.cancelled() => {
                    let _ = ws_sink.send(Message::Close(None)).await;
                    break;
                }
                Some(payload) = pong_rx.recv() => {
                    if ws_sink.send(Message::Pong(payload.into())).await.is_err() {
                        break;
                    }
                }
                maybe_text = out_rx.recv() => {
                    let Some(text) = maybe_text else { break; };
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let conn_cancel = CancellationToken::new();
    let mut handshake_started = false;
    let mut handshake_task: Option<JoinHandle<()>> = None;
    let mut last_liveness = Instant::now();
    let mut last_ping_sent: Option<Instant> = None;
    let mut heartbeat_seq: u64 = 0;

    let hb_interval = if inner.config.heartbeat_interval.is_zero() {
        Duration::from_secs(3600)
    } else {
        inner.config.heartbeat_interval
    };
    let mut heartbeat_tick = tokio::time::interval(hb_interval);
    heartbeat_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Consume the immediate first tick so we wait one full interval before pinging.
    heartbeat_tick.tick().await;

    let mut ready_deadline = Box::pin(tokio::time::sleep(inner.config.handshake_timeout));

    let disconnect_reason: Result<(), String> = loop {
        tokio::select! {
            _ = inner.cancel.cancelled() => {
                break Ok(());
            }
            _ = &mut ready_deadline, if !handshake_started => {
                break Err("timed out waiting for gateway.ready".into());
            }
            _ = heartbeat_tick.tick() => {
                let hb_on = inner.state.lock().expect("state lock").heartbeat_enabled;
                if hb_on && !inner.config.heartbeat_interval.is_zero() {
                    let unanswered = last_ping_sent.is_some_and(|sent| sent > last_liveness);
                    if unanswered && last_liveness.elapsed() >= inner.config.heartbeat_deadline {
                        break Err("heartbeat acknowledgement timed out".into());
                    }
                    heartbeat_seq = heartbeat_seq.saturating_add(1);
                    let ping_id = format!("heartbeat-{heartbeat_seq}");
                    {
                        let mut pings = inner.outstanding_pings.lock().expect("pings lock");
                        if pings.len() >= 8 {
                            pings.clear();
                        }
                        pings.insert(ping_id.clone());
                    }
                    let frame = json!({
                        "jsonrpc": "2.0",
                        "id": ping_id,
                        "method": "ping",
                        "params": {}
                    });
                    if out_tx.send(frame.to_string()).is_err() {
                        break Err("failed to send ping".into());
                    }
                    last_ping_sent = Some(Instant::now());
                }
            }
            maybe_msg = ws_read.next() => {
                match maybe_msg {
                    Some(Ok(Message::Text(text))) => {
                        last_liveness = Instant::now();
                        if let Some(ready) = handle_inbound_text(&inner, text.as_str()) {
                            if !handshake_started {
                                handshake_started = true;
                                let hs_inner = Arc::clone(&inner);
                                let hs_cancel = conn_cancel.clone();
                                handshake_task = Some(tokio::spawn(async move {
                                    perform_handshake(hs_inner, ready, hs_cancel).await;
                                }));
                            }
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        last_liveness = Instant::now();
                        if let Ok(text) = std::str::from_utf8(&bytes) {
                            if let Some(ready) = handle_inbound_text(&inner, text) {
                                if !handshake_started {
                                    handshake_started = true;
                                    let hs_inner = Arc::clone(&inner);
                                    let hs_cancel = conn_cancel.clone();
                                    handshake_task = Some(tokio::spawn(async move {
                                        perform_handshake(hs_inner, ready, hs_cancel).await;
                                    }));
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_liveness = Instant::now();
                        let _ = pong_tx.send(payload.to_vec());
                    }
                    Some(Ok(Message::Pong(_))) => {
                        last_liveness = Instant::now();
                    }
                    Some(Ok(Message::Close(frame))) => {
                        let reason = frame
                            .map(|f| format!("closed ({}): {}", f.code, f.reason))
                            .unwrap_or_else(|| "websocket closed by peer".into());
                        break Err(reason);
                    }
                    Some(Ok(Message::Frame(_))) => {}
                    Some(Err(err)) => {
                        break Err(format!("websocket read error: {err}"));
                    }
                    None => {
                        break Err("websocket stream ended".into());
                    }
                }
            }
        }
    };

    // Tear down this socket generation cleanly.
    conn_cancel.cancel();
    if let Some(task) = handshake_task {
        task.abort();
    }
    *inner.outbound_tx.lock().expect("outbound lock") = None;
    *inner.replay_hold.lock().expect("replay_hold lock") = None;
    writer_cancel.cancel();
    let _ = tokio::time::timeout(Duration::from_millis(500), writer_handle).await;

    let err_msg = disconnect_reason
        .as_ref()
        .err()
        .cloned()
        .unwrap_or_else(|| "disconnected".into());
    inner.reject_all_pending(&err_msg);

    disconnect_reason
}

/// Process one inbound JSON-RPC text frame. Returns `Some(GatewayReadyPayload)` when a
/// `gateway.ready` notification is received.
fn handle_inbound_text(inner: &Arc<ClientInner>, text: &str) -> Option<GatewayReadyPayload> {
    let frame: InboundJsonRpcFrame = serde_json::from_str(text).ok()?;

    // 1. Server→client request (`id` is string AND `method` is string != "event").
    if let (Some(Value::String(req_id)), Some(method)) = (&frame.id, &frame.method) {
        if method != "event" {
            let params = frame.params.unwrap_or_else(|| json!({}));
            deliver_server_request(inner, req_id, method, params, false);
            return None;
        }
    }

    // 2. Response to a client→server RPC or `gateway.ping`.
    if let Some(id_val) = &frame.id {
        if !id_val.is_null() {
            let id_str = match id_val {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if inner
                .outstanding_pings
                .lock()
                .expect("pings lock")
                .remove(&id_str)
            {
                return None;
            }
            if let Some(tx) = inner.pending.lock().expect("pending lock").remove(&id_str) {
                if let Some(err) = frame.error {
                    let _ = tx.send(Err(HermesError::Rpc(err)));
                } else {
                    let _ = tx.send(Ok(frame.result.unwrap_or(Value::Null)));
                }
            }
            return None;
        }
    }

    // 3. Server→client `event` notification.
    if frame.method.as_deref() == Some("event") {
        if let Some(params) = frame.params {
            if let Ok(event) = serde_json::from_value::<RawGatewayEvent>(params) {
                if event.event_type == "gateway.ready" {
                    let ready: GatewayReadyPayload =
                        serde_json::from_value(event.payload.clone()).unwrap_or_default();
                    return Some(ready);
                }

                // If a replay hold is active for this session and the frame carries a seq,
                // park it until the replay window is applied so we never reorder or duplicate.
                if let (Some(sid), Some(_seq)) = (event.session_id.as_deref(), event.seq) {
                    let mut hold_guard = inner.replay_hold.lock().expect("replay_hold lock");
                    if let Some(map) = hold_guard.as_mut() {
                        if let Some(parked) = map.get_mut(sid) {
                            parked.push(event);
                            return None;
                        }
                    }
                }

                dispatch_gateway_event(inner, event, false);
            }
        }
    }

    None
}

async fn perform_handshake(
    inner: Arc<ClientInner>,
    ready: GatewayReadyPayload,
    conn_cancel: CancellationToken,
) {
    let session_authority = ready.session_authority.unwrap_or(false);
    let heartbeat = ready.heartbeat.unwrap_or(false);
    let resumed_handshake_flag = ready.resumed_handshake;

    let (process_epoch_changed, watermarks, session_epochs, session_profiles, process_epoch) = {
        let mut st = inner.state.lock().expect("state lock");
        st.session_authority = session_authority;
        st.heartbeat_enabled = heartbeat;
        st.reply_surface = ready.reply_surface.unwrap_or(false);
        let changed = ready
            .replay_epoch
            .as_deref()
            .is_some_and(|ep| st.adopt_process_epoch(ep));
        let (wm, epochs, profiles) = st.hello_replay_maps();
        let cur_epoch = st.replay_epoch.clone();
        (changed, wm, epochs, profiles, cur_epoch)
    };

    inner.emit(HermesEvent::GatewayReady {
        replay_epoch: ready.replay_epoch.clone(),
        session_authority,
        resumed_handshake: resumed_handshake_flag.unwrap_or(false),
        heartbeat,
        skin_etag: ready.skin_etag.clone(),
    });

    if process_epoch_changed {
        // Flush any parked frames for sessions whose process epoch rotated.
        let held_sids: Vec<String> = inner
            .replay_hold
            .lock()
            .expect("replay_hold lock")
            .as_ref()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for sid in held_sids {
            if !watermarks.contains_key(&sid) {
                flush_replay_hold_for_session(&inner, &sid);
            }
        }
    }

    let timeout = inner.config.handshake_timeout;
    let try_hello = resumed_handshake_flag != Some(false);

    let mut hello_succeeded = false;
    if try_hello {
        let hello_params = ClientHelloParams {
            capabilities: ClientCapabilitiesParams {
                server_requests: true,
                desktop_local: None,
                client: None,
            },
            replay_epoch: process_epoch.clone(),
            watermarks: watermarks.clone(),
            session_epochs: session_epochs.clone(),
            session_profiles: session_profiles.clone(),
        };

        if let Ok(params_val) = serde_json::to_value(&hello_params) {
            match inner.raw_rpc("client.hello", params_val, timeout).await {
                Ok(raw_res) => {
                    hello_succeeded = true;
                    if let Ok(resumed) = serde_json::from_value::<SessionResumedResult>(raw_res) {
                        if let Some(caps) = resumed.capabilities_result {
                            adopt_capabilities(&inner, caps);
                        }
                        for window in resumed.per_session_replay {
                            apply_replay_window(&inner, window);
                        }
                        flush_all_replay_holds(&inner);
                        deliver_open_requests(&inner, &resumed.open_requests);
                    } else {
                        flush_all_replay_holds(&inner);
                    }
                }
                Err(HermesError::Rpc(err)) if err.is_method_not_found() => {
                    // Graceful same-socket fallback to `client.capabilities` + `session.events.since`.
                }
                Err(HermesError::Disconnected(_) | HermesError::NotConnected) => {
                    flush_all_replay_holds(&inner);
                    return;
                }
                Err(_) => {
                    // Other refusal / timeout on hello: fall back on same socket rather than redialing.
                }
            }
        }
    }

    if !hello_succeeded {
        // Legacy capabilities announcement.
        match inner
            .raw_rpc(
                "client.capabilities",
                json!({ "server_requests": true }),
                timeout,
            )
            .await
        {
            Ok(raw_caps) => {
                if let Ok(caps) = serde_json::from_value::<ClientCapabilitiesResult>(raw_caps) {
                    adopt_capabilities(&inner, caps);
                }
            }
            Err(
                HermesError::Disconnected(_)
                | HermesError::NotConnected
                | HermesError::RpcTimeout { .. },
            ) => {
                flush_all_replay_holds(&inner);
                return;
            }
            Err(HermesError::Rpc(_)) | Err(_) => {
                // Older backend may refuse `client.capabilities` with -32601; continue on same socket.
            }
        }

        // Per-session watermark replay via `session.events.since`.
        for (sid, last_seen) in &watermarks {
            let mut req_map = serde_json::Map::new();
            req_map.insert("session_id".into(), Value::String(sid.clone()));
            req_map.insert("last_seen".into(), json!(last_seen));
            if let Some(ep) = session_epochs.get(sid) {
                req_map.insert("replay_epoch".into(), Value::String(ep.clone()));
            }
            if let Some(prof) = session_profiles.get(sid) {
                req_map.insert("profile".into(), Value::String(prof.clone()));
            }

            match inner
                .raw_rpc("session.events.since", Value::Object(req_map), timeout)
                .await
            {
                Ok(raw) => {
                    if let Ok(since) = serde_json::from_value::<SessionEventsSinceResult>(raw) {
                        let window = SessionReplaySnapshot {
                            session_id: sid.clone(),
                            events: since.events,
                            latest_seq: since.latest_seq,
                            last_sequence: since.last_sequence,
                            epoch: since.epoch,
                            replay_epoch: since.replay_epoch,
                            truncated: since.truncated,
                            snapshot_required: since.snapshot_required,
                            count: since.count,
                            error: None,
                        };
                        apply_replay_window(&inner, window);
                        deliver_open_requests(&inner, &since.open_requests);
                    }
                }
                Err(HermesError::Rpc(err)) if err.reason() == Some("not_found") => {
                    inner
                        .state
                        .lock()
                        .expect("state lock")
                        .remove_watermark(sid);
                }
                Err(_) => {}
            }
            flush_replay_hold_for_session(&inner, sid);
        }
        flush_all_replay_holds(&inner);
    }

    // Best-effort client attribution in its own call (older backends may refuse the field).
    if let Some(client_id) = &inner.config.client_identity {
        if let Ok(val) = serde_json::to_value(client_id) {
            let _ = inner
                .raw_rpc("client.capabilities", json!({ "client": val }), timeout)
                .await;
        }
    }

    if conn_cancel.is_cancelled() || inner.cancel.is_cancelled() {
        return;
    }

    let final_epoch = inner.state.lock().expect("state lock").replay_epoch.clone();
    inner.set_connection_state(ConnectionState::Connected {
        session_authority,
        replay_epoch: final_epoch,
    });
}

fn adopt_capabilities(inner: &Arc<ClientInner>, caps: ClientCapabilitiesResult) {
    let mut st = inner.state.lock().expect("state lock");
    st.server_request_methods = caps.server_requests;
}

fn apply_replay_window(inner: &Arc<ClientInner>, window: SessionReplaySnapshot) {
    let sid = window.session_id.clone();

    if let Some(err_reason) = window.error.as_deref() {
        if err_reason == "not_found" {
            inner
                .state
                .lock()
                .expect("state lock")
                .remove_watermark(&sid);
        }
        flush_replay_hold_for_session(inner, &sid);
        return;
    }

    if window.snapshot_required == Some(true) {
        {
            let mut st = inner.state.lock().expect("state lock");
            st.remove_watermark(&sid);
        }
        inner.emit(HermesEvent::SessionReplayGap {
            session_id: sid.clone(),
            replay_epoch: window.replay_epoch.or(window.epoch),
            latest_seq: Some(window.latest_seq),
        });
        flush_replay_hold_for_session(inner, &sid);
        return;
    }

    if let Some(session_epoch) = window.replay_epoch.as_deref() {
        let changed = inner
            .state
            .lock()
            .expect("state lock")
            .adopt_session_epoch(&sid, session_epoch);
        if changed {
            inner.emit(HermesEvent::SessionReplayGap {
                session_id: sid.clone(),
                replay_epoch: Some(session_epoch.to_string()),
                latest_seq: Some(window.latest_seq),
            });
            flush_replay_hold_for_session(inner, &sid);
            return;
        }
    }

    if window.truncated {
        let head = window
            .events
            .iter()
            .filter_map(|e| e.seq)
            .fold(window.latest_seq, u64::max);
        if head > 0 {
            inner
                .state
                .lock()
                .expect("state lock")
                .advance_watermark(&sid, head);
        }
        inner.emit(HermesEvent::SessionReplayGap {
            session_id: sid.clone(),
            replay_epoch: window.replay_epoch.or(window.epoch),
            latest_seq: Some(head),
        });
        flush_replay_hold_for_session(inner, &sid);
        return;
    }

    for mut ev in window.events {
        if ev.session_id.is_none() {
            ev.session_id = Some(sid.clone());
        }
        dispatch_gateway_event(inner, ev, true);
    }

    flush_replay_hold_for_session(inner, &sid);
}

fn flush_replay_hold_for_session(inner: &Arc<ClientInner>, sid: &str) {
    let parked = {
        let mut guard = inner.replay_hold.lock().expect("replay_hold lock");
        let events = guard.as_mut().and_then(|map| map.remove(sid));
        if guard.as_ref().is_some_and(HashMap::is_empty) {
            *guard = None;
        }
        events
    };
    if let Some(events) = parked {
        for ev in events {
            dispatch_gateway_event(inner, ev, true);
        }
    }
}

fn flush_all_replay_holds(inner: &Arc<ClientInner>) {
    let all = inner.replay_hold.lock().expect("replay_hold lock").take();
    if let Some(map) = all {
        for (_, events) in map {
            for ev in events {
                dispatch_gateway_event(inner, ev, true);
            }
        }
    }
}

fn deliver_open_requests(inner: &Arc<ClientInner>, open: &[OpenRequestEntry]) {
    let mut seen = HashSet::new();
    for entry in open {
        if seen.insert(entry.id.clone()) {
            deliver_server_request(inner, &entry.id, &entry.method, entry.params.clone(), true);
        }
    }
}

fn deliver_server_request(
    inner: &Arc<ClientInner>,
    request_id: &str,
    method: &str,
    params: Value,
    replayed: bool,
) {
    let session_id = params
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    let parsed_kind = match method {
        "approval" => {
            let mut payload: ApprovalRequestPayload =
                serde_json::from_value(params.clone()).unwrap_or_default();
            if payload.request_id.is_empty() {
                payload.request_id = request_id.to_string();
            }
            Some(ServerRequestKind::Approval(Box::new(payload)))
        }
        "clarify" => {
            let payload: ClarifyRequestPayload =
                serde_json::from_value(params.clone()).unwrap_or_default();
            Some(ServerRequestKind::Clarify(payload))
        }
        "sudo" => {
            let payload: SudoRequestPayload =
                serde_json::from_value(params.clone()).unwrap_or_default();
            Some(ServerRequestKind::Sudo(payload))
        }
        "secret" => {
            let payload: SecretRequestPayload =
                serde_json::from_value(params.clone()).unwrap_or_default();
            Some(ServerRequestKind::Secret(payload))
        }
        _ => None,
    };

    let Some(kind) = parsed_kind else {
        // Unsupported GUI/device/vault bridge request: fail fast with -32601 so the Hermes
        // agent never blocks waiting out its 300s-3600s deadline.
        let _ = inner.send_server_request_reply(
            request_id,
            ServerRequestResponse::Error {
                code: JSON_RPC_METHOD_NOT_FOUND,
                message: format!("no handler for server request: {method}"),
            },
        );
        return;
    };

    let req = PendingServerRequest {
        request_id: request_id.to_string(),
        session_id,
        kind,
        raw_params: params,
    };

    {
        let mut st = inner.state.lock().expect("state lock");
        st.open_requests.insert(request_id.to_string(), req.clone());
    }

    inner.emit(HermesEvent::ServerRequestOpened {
        request: req,
        replayed,
    });
}

fn dispatch_gateway_event(inner: &Arc<ClientInner>, event: RawGatewayEvent, replayed: bool) {
    // Adopt per-session epoch, execution_generation, and gate on monotonic seq when present.
    let evicted = {
        let mut st = inner.state.lock().expect("state lock");
        if let Some(sid) = event.session_id.as_deref() {
            if let Some(ep) = event.replay_epoch.as_deref() {
                st.adopt_session_epoch(sid, ep);
            }
            if let Some(gen) = event.execution_generation {
                st.update_fences(sid, None, Some(gen));
            }
            if let Some(seq) = event.seq {
                let (advanced, evicted) = st.advance_watermark(sid, seq);
                if !advanced {
                    return;
                }
                evicted
            } else {
                None
            }
        } else {
            None
        }
    };

    if let Some((evicted_sid, evicted_ep, evicted_seq)) = evicted {
        inner.emit(HermesEvent::SessionReplayGap {
            session_id: evicted_sid,
            replay_epoch: evicted_ep,
            latest_seq: Some(evicted_seq),
        });
    }

    let sid = event.session_id.clone().unwrap_or_default();
    let payload = event.payload;

    match event.event_type.as_str() {
        "message.start" => {
            {
                let mut st = inner.state.lock().expect("state lock");
                st.running_sessions.insert(sid.clone());
                st.streaming_buffers.insert(sid.clone(), String::new());
            }
            inner.emit(HermesEvent::MessageStart {
                session_id: sid,
                turn_id: payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                display_kind: payload
                    .get("display_kind")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                display_text: payload
                    .get("display_text")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                replayed,
            });
        }
        "message.delta" => {
            let text = payload
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(chunk) = text.as_deref() {
                let mut st = inner.state.lock().expect("state lock");
                st.streaming_buffers
                    .entry(sid.clone())
                    .or_default()
                    .push_str(chunk);
            }
            inner.emit(HermesEvent::MessageDelta {
                session_id: sid,
                text,
                rendered: payload
                    .get("rendered")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                turn_id: payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                segment: payload.get("segment").and_then(Value::as_u64),
                offset: payload.get("offset").and_then(Value::as_u64),
                replayed,
            });
        }
        "message.interim" => {
            let text = payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let already_streamed = payload
                .get("already_streamed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            inner.emit(HermesEvent::MessageInterim {
                session_id: sid,
                text,
                already_streamed,
                turn_id: payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                segment: payload.get("segment").and_then(Value::as_u64),
                replayed,
            });
        }
        "message.complete" => {
            let raw_text = payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let status = payload
                .get("status")
                .and_then(|v| serde_json::from_value::<TurnStatus>(v.clone()).ok())
                .unwrap_or_else(|| {
                    if payload.get("error").and_then(Value::as_str).is_some() {
                        TurnStatus::Error
                    } else {
                        TurnStatus::Complete
                    }
                });
            let usage = payload
                .get("usage")
                .and_then(|v| serde_json::from_value::<UsageSnapshot>(v.clone()).ok());
            let persisted_turn = payload
                .get("persisted_turn")
                .and_then(|v| serde_json::from_value::<PersistedTurn>(v.clone()).ok());
            let error = payload
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string);
            let warning = payload
                .get("warning")
                .and_then(Value::as_str)
                .map(str::to_string);
            let paused = payload
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let (final_text, background, unread, preview) = {
                let mut st = inner.state.lock().expect("state lock");
                st.running_sessions.remove(&sid);
                let buffered = st.streaming_buffers.remove(&sid).unwrap_or_default();
                let final_text = if raw_text.is_empty() {
                    buffered
                } else {
                    raw_text
                };
                let preview = if final_text.is_empty() {
                    error.as_deref().map(make_preview).unwrap_or_default()
                } else {
                    make_preview(&final_text)
                };
                let background = st.is_background_completion(&sid);
                let unread = background && !paused;
                if unread {
                    st.unread.insert(
                        sid.clone(),
                        UnreadCompletion {
                            session_id: sid.clone(),
                            preview: preview.clone(),
                            status,
                        },
                    );
                }
                (final_text, background, unread, preview)
            };

            inner.emit(HermesEvent::MessageComplete {
                session_id: sid,
                text: final_text,
                status,
                background,
                unread,
                preview,
                usage,
                error,
                warning,
                paused,
                persisted_turn,
                replayed,
            });
        }
        "tool.start" => {
            inner.emit(HermesEvent::ToolStart {
                session_id: sid,
                tool_id: payload
                    .get("tool_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                context: payload
                    .get("context")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                args: payload.get("args").cloned(),
                preview: payload
                    .get("preview")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                replayed,
            });
        }
        "tool.progress" => {
            inner.emit(HermesEvent::ToolProgress {
                session_id: sid,
                tool_id: payload
                    .get("tool_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                progress: payload
                    .get("progress")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                total: payload.get("total").and_then(Value::as_f64),
                percent: payload
                    .get("percent")
                    .and_then(Value::as_u64)
                    .map(|p| p as u32),
                message: payload
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                replayed,
            });
        }
        "tool.complete" => {
            inner.emit(HermesEvent::ToolComplete {
                session_id: sid,
                tool_id: payload
                    .get("tool_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                duration_s: payload.get("duration_s").and_then(Value::as_f64),
                summary: payload
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                result: payload.get("result").cloned(),
                inline_diff: payload
                    .get("inline_diff")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                replayed,
            });
        }
        "session.title" => {
            let target_sid = payload
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or(sid);
            let title = payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            inner.emit(HermesEvent::SessionTitleUpdated {
                session_id: target_sid,
                title,
                replayed,
            });
        }
        "session.usage" => {
            let usage = payload
                .get("usage")
                .and_then(|v| serde_json::from_value::<UsageSnapshot>(v.clone()).ok())
                .or_else(|| serde_json::from_value::<UsageSnapshot>(payload.clone()).ok())
                .unwrap_or_default();
            inner.emit(HermesEvent::SessionUsage {
                session_id: sid,
                usage,
                replayed,
            });
        }
        "session.info" | "session.updated" => {
            if let Some(rev) = payload.get("revision").and_then(Value::as_u64) {
                let target_sid = payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or(&sid);
                if !target_sid.is_empty() {
                    inner.state.lock().expect("state lock").update_fences(
                        target_sid,
                        Some(rev),
                        payload.get("execution_generation").and_then(Value::as_u64),
                    );
                }
            }
        }
        "request.cancel" => {
            let req_id = payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let method = payload
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let reason = payload
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("cancelled")
                .to_string();
            inner
                .state
                .lock()
                .expect("state lock")
                .open_requests
                .remove(&req_id);
            inner.emit(HermesEvent::ServerRequestCancelled {
                request_id: req_id,
                method,
                reason,
                session_id: event.session_id,
            });
        }
        "approval.cancelled" => {
            let reason = payload
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("cancelled")
                .to_string();
            if let Some(ids) = payload.get("request_ids").and_then(Value::as_array) {
                for id_val in ids {
                    if let Some(req_id) = id_val.as_str() {
                        inner
                            .state
                            .lock()
                            .expect("state lock")
                            .open_requests
                            .remove(req_id);
                        inner.emit(HermesEvent::ServerRequestCancelled {
                            request_id: req_id.to_string(),
                            method: "approval".into(),
                            reason: reason.clone(),
                            session_id: event.session_id.clone(),
                        });
                    }
                }
            }
        }
        "voice.status" => {
            let state = payload
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            inner.emit(HermesEvent::VoiceStatus {
                session_id: event.session_id,
                state,
            });
        }
        "voice.partial" => {
            let text = payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            inner.emit(HermesEvent::VoicePartial {
                session_id: event.session_id,
                text,
            });
        }
        "voice.transcript" => {
            inner.emit(HermesEvent::VoiceTranscript {
                session_id: event.session_id,
                text: payload
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                stop_phrase: payload
                    .get("stop_phrase")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                typed: payload
                    .get("typed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                no_speech_limit: payload
                    .get("no_speech_limit")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            });
        }
        "voice.interrupted" => {
            inner.emit(HermesEvent::VoiceInterrupted {
                session_id: event.session_id,
            });
        }
        "error" => {
            inner.emit(HermesEvent::SessionError {
                session_id: event.session_id,
                message: payload
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_string(),
                code: payload
                    .get("code")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
        _ => {}
    }
}
