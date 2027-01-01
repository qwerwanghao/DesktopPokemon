//! [V1-Must] Tauri host orchestration for Hermes Agent gateway client,
//! loopback reverse MCP bridge, dedicated `chat` window, and background
//! pet-stage reply/approval bubbles.
use super::*;
use async_trait::async_trait;
use pet_agent::hermes_bridge::{AgentPetControlBridge, DirectorBridgeDriver, DirectorBridgeState};
use pet_agent::workspace::{HermesSettings, Workspace};
use pet_agent::{PausePreset as AgentPausePreset, ReminderEdit};
use pet_hermes::{
    register_desktoppokemon_mcp, reset_profile_memory, unregister_desktoppokemon_mcp,
    ApprovalChoice, BridgeError, ClarifyOutcome, ConfigureProfileParams, ConfigureProfileResult,
    ConnectionState, CreateProfileParams, CreateSessionParams, GatewayServiceStatus, HermesClient,
    HermesClientConfig, HermesEvent, HermesProbe, InterruptSessionResult, ListSessionsParams,
    McpBridgeServer, MemoryResetTarget, PendingServerRequest, ProfileRow, RedactedSecret,
    ServerRequestKind, ServerRequestResponse, SessionSummary, SubmitPromptParams,
    SubmitPromptResult, TranscriptMessage, TurnStatus, VoiceProviderLocality, VoiceRecordAction,
    VoiceRecordResult, VoiceToggleAction, VoiceTtsResult,
};
use pet_memory::MemoryDb;
use pet_security::Redactor;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

pub(super) const CHAT: &str = "chat";

// ── UI DTOs matching src/windows/shared/hermesTypes.ts ──────────────────────

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesStatus {
    pub enabled: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub gateway_state: String,
    pub connection_state: String,
    pub active_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_pet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_session_id: Option<String>,
    pub error: Option<String>,
    pub mcp_bridge_running: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesProfile {
    pub name: String,
    pub display_name: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub description: String,
    pub skill_count: usize,
    pub is_default: bool,
    pub has_soul: bool,
    pub last_session_preview: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct CreateHermesProfileInput {
    pub name: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesPersonaMemory {
    pub profile: String,
    pub soul_markdown: String,
    pub memory_markdown: String,
    pub user_markdown: String,
    pub memory_provider: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesSessionSummary {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub started_at: f64,
    pub last_active: f64,
    pub message_count: usize,
    pub ephemeral: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiToolActivity {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiChatMessage {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_id: Option<i64>,
    pub role: String,
    pub content: String,
    pub created_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub streaming: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interim: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<UiToolActivity>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiApprovalChoice {
    pub id: String,
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiApprovalRequest {
    pub request_id: String,
    pub kind: String,
    pub command: Option<String>,
    pub description: String,
    pub path: Option<String>,
    pub host: Option<String>,
    pub risk: String,
    pub choices: Vec<UiApprovalChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiSessionResumePayload {
    pub session: UiHermesSessionSummary,
    pub messages: Vec<UiChatMessage>,
    pub open_requests: Vec<UiApprovalRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesVoiceState {
    pub available: bool,
    pub recording: bool,
    pub speaking: bool,
    pub level: f64,
    pub partial: String,
    pub remote: bool,
    pub provider_label: Option<String>,
    pub fee_notice: Option<String>,
    pub error: Option<String>,
}

impl Default for UiHermesVoiceState {
    fn default() -> Self {
        Self {
            available: true,
            recording: false,
            speaking: false,
            level: 0.0,
            partial: String::new(),
            remote: false,
            provider_label: None,
            fee_notice: None,
            error: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum StageHermesBubble {
    ReplyReady {
        preview: String,
        session_id: String,
    },
    ApprovalNeeded {
        summary: String,
        request_id: String,
        session_id: String,
    },
    Clear,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct FocusSessionPayload {
    pub session_id: Option<String>,
    pub request_id: Option<String>,
}

// ── Tauri DirectorBridgeDriver ──────────────────────────────────────────────

struct TauriDirectorDriver {
    app: AppHandle,
}

#[async_trait]
impl DirectorBridgeDriver for TauriDirectorDriver {
    async fn bridge_state(&self) -> std::result::Result<DirectorBridgeState, BridgeError> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        request(&self.app, Control::BridgeState(tx))
            .await
            .map_err(|e| BridgeError::Unavailable(e.to_string()))?;
        rx.await
            .map_err(|e| BridgeError::Unavailable(e.to_string()))
    }

    async fn create_rule(&self, edit: ReminderEdit) -> std::result::Result<String, BridgeError> {
        let value = request(&self.app, Control::CreateRuleReturningId(edit))
            .await
            .map_err(|e| BridgeError::InvalidArgument(e.to_string()))?;
        value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| BridgeError::Internal("missing created rule id".into()))
    }

    async fn pause_reminders(
        &self,
        preset: AgentPausePreset,
    ) -> std::result::Result<i64, BridgeError> {
        let value = request(&self.app, Control::Pause(preset))
            .await
            .map_err(|e| BridgeError::Internal(e.to_string()))?;
        value
            .get("paused_until_ms")
            .and_then(Value::as_i64)
            .ok_or_else(|| BridgeError::Internal("missing paused_until_ms".into()))
    }

    async fn resume_reminders(&self) -> std::result::Result<(), BridgeError> {
        request(&self.app, Control::ResumePause)
            .await
            .map(|_| ())
            .map_err(|e| BridgeError::Internal(e.to_string()))
    }

    async fn switch_pet(&self, pet_id: &str) -> std::result::Result<(), BridgeError> {
        request(
            &self.app,
            Control::Behavior(Interaction::SwitchPet(pet_id.to_owned())),
        )
        .await
        .map(|_| ())
        .map_err(|e| BridgeError::InvalidArgument(e.to_string()))
    }
}

// ── HermesHost state & lifecycle ────────────────────────────────────────────

struct ActiveMcpBridge {
    server: McpBridgeServer,
    profile: String,
    cancel: CancellationToken,
}

struct ActiveConnection {
    profile: String,
    client: HermesClient,
    pump: tauri::async_runtime::JoinHandle<()>,
}

#[derive(Default)]
struct InnerState {
    probe: Option<HermesProbe>,
    connection: Option<ActiveConnection>,
    mcp_bridge: Option<ActiveMcpBridge>,
    last_error: Option<String>,
    voice_state: UiHermesVoiceState,
    running_sessions: HashSet<String>,
    pending_profile_switch: Option<String>,
    active_bubble_request_id: Option<String>,
}

pub(super) struct HermesHost {
    state: AsyncMutex<InnerState>,
    spotlight_focused: AtomicBool,
    chat_focused: AtomicBool,
    voice_cancelled: AtomicBool,
}

impl HermesHost {
    pub(super) fn new() -> Self {
        Self {
            state: AsyncMutex::new(InnerState::default()),
            spotlight_focused: AtomicBool::new(false),
            chat_focused: AtomicBool::new(false),
            voice_cancelled: AtomicBool::new(false),
        }
    }

    /// Startup hook: strictly does NOTHING when `HermesSettings.enabled == false`.
    pub(super) fn maybe_start_on_boot(app: &AppHandle) {
        let settings = app.state::<Workspace>().hermes_settings();
        if !settings.enabled {
            return;
        }
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let profile = resolve_active_pet_profile(&handle, &settings);
            let _ = handle
                .state::<HermesHost>()
                .connect(&handle, Some(profile))
                .await;
        });
    }

    fn is_chat_ui_focused(&self, app: &AppHandle) -> bool {
        let is_visible = |label: &str| {
            app.get_webview_window(label)
                .is_some_and(|w| w.is_visible().unwrap_or(false))
        };
        (self.spotlight_focused.load(Ordering::Acquire) && is_visible(SPOTLIGHT))
            || (self.chat_focused.load(Ordering::Acquire) && is_visible(CHAT))
    }

    pub(super) fn on_window_focus_changed(&self, app: &AppHandle, label: &str, focused: bool) {
        if label == SPOTLIGHT {
            self.spotlight_focused.store(focused, Ordering::Release);
        } else if label == CHAT {
            self.chat_focused.store(focused, Ordering::Release);
        }
        let any_focused = self.is_chat_ui_focused(app);
        if any_focused {
            emit_stage_bubble(app, &StageHermesBubble::Clear);
        }
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let host = handle.state::<HermesHost>();
            let mut inner = host.state.lock().await;
            if any_focused {
                inner.active_bubble_request_id = None;
            }
            if let Some(conn) = inner.connection.as_ref() {
                conn.client.set_ui_backgrounded(!any_focused);
            }
        });
    }

    pub(super) async fn probe(&self, app: &AppHandle) -> UiHermesStatus {
        let probe = pet_hermes::probe_hermes(None).await;
        let mut inner = self.state.lock().await;
        inner.probe = Some(probe);
        build_status(app, &inner)
    }

    pub(super) async fn status(&self, app: &AppHandle) -> UiHermesStatus {
        let inner = self.state.lock().await;
        build_status(app, &inner)
    }

    pub(super) async fn connect(
        &self,
        app: &AppHandle,
        requested_profile: Option<String>,
    ) -> UiHermesStatus {
        let settings = app.state::<Workspace>().hermes_settings();
        if !settings.enabled {
            return self.status(app).await;
        }
        let target_profile = requested_profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| resolve_active_pet_profile(app, &settings));

        if let Err(err) = pet_hermes::validate_profile_name(&target_profile) {
            let mut inner = self.state.lock().await;
            inner.last_error = Some(redact_error(&err.to_string()));
            return build_status(app, &inner);
        }

        // Reuse existing connection if already targeting the same profile.
        let existing_client = {
            let mut inner = self.state.lock().await;
            if inner.probe.is_none() {
                drop(inner);
                let p = pet_hermes::probe_hermes(None).await;
                inner = self.state.lock().await;
                inner.probe = Some(p);
            }
            if let Some(conn) = inner.connection.as_ref() {
                if conn.profile == target_profile
                    && !matches!(
                        conn.client.connection_state(),
                        ConnectionState::Disconnected | ConnectionState::Error { .. }
                    )
                {
                    Some(conn.client.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };

        let client = if let Some(client) = existing_client {
            client
        } else {
            self.disconnect_internal(app, false).await;

            let profile_arg = if target_profile == "default" {
                None
            } else {
                Some(target_profile.clone())
            };
            let config = HermesClientConfig {
                client_identity: Some(pet_hermes::CanonicalClientIdentity {
                    name: "desktop-pokemon".into(),
                    version: Some(app.package_info().version.to_string()),
                    kind: Some("desktop".into()),
                }),
                ..HermesClientConfig::default()
            };
            let client = HermesClient::start_managed(profile_arg, false, None, config);
            client.set_ui_backgrounded(!self.is_chat_ui_focused(app));

            let rx = client.subscribe();
            let pump_app = app.clone();
            let pump_profile = target_profile.clone();
            let pump = spawn_event_pump(pump_app, pump_profile, rx);

            let mut inner = self.state.lock().await;
            inner.last_error = None;
            inner.pending_profile_switch = None;
            inner.running_sessions.clear();
            inner.connection = Some(ActiveConnection {
                profile: target_profile.clone(),
                client: client.clone(),
                pump,
            });
            client
        };

        let wait_res = client.wait_connected(Duration::from_secs(15)).await;
        match wait_res {
            Ok(()) => {
                if settings.mcp_bridge_enabled {
                    if let Err(err) = self
                        .ensure_mcp_bridge_started(app, &client, &target_profile)
                        .await
                    {
                        let mut inner = self.state.lock().await;
                        inner.last_error = Some(redact_error(&err));
                    }
                } else {
                    self.stop_mcp_bridge_internal(Some(&client)).await;
                }
            }
            Err(err) => {
                let mut inner = self.state.lock().await;
                inner.last_error = Some(redact_error(&err.to_string()));
            }
        }

        let status = self.status(app).await;
        emit_hermes_event(
            app,
            &json!({
                "type": "connection_changed",
                "connection_state": status.connection_state,
                "gateway_state": status.gateway_state,
                "active_profile": status.active_profile,
                "mcp_bridge_running": status.mcp_bridge_running,
                "error": status.error,
            }),
        );
        status
    }

    pub(super) async fn disconnect(&self, app: &AppHandle) -> UiHermesStatus {
        self.disconnect_internal(app, true).await;
        let status = self.status(app).await;
        emit_hermes_event(
            app,
            &json!({
                "type": "connection_changed",
                "connection_state": "disconnected",
                "gateway_state": status.gateway_state,
                "active_profile": Value::Null,
                "mcp_bridge_running": false,
                "error": Value::Null,
            }),
        );
        status
    }

    async fn disconnect_internal(&self, app: &AppHandle, clear_bubble: bool) {
        let (conn, bridge) = {
            let mut inner = self.state.lock().await;
            inner.running_sessions.clear();
            inner.pending_profile_switch = None;
            inner.active_bubble_request_id = None;
            inner.voice_state = UiHermesVoiceState::default();
            (inner.connection.take(), inner.mcp_bridge.take())
        };

        if let Some(active_bridge) = bridge {
            if let Some(c) = conn.as_ref() {
                let prof = profile_opt(&active_bridge.profile);
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    unregister_desktoppokemon_mcp(&c.client, prof),
                )
                .await;
            }
            active_bridge.cancel.cancel();
            active_bridge.server.shutdown().await;
        }

        if let Some(active_conn) = conn {
            active_conn.client.disconnect().await;
            active_conn.pump.abort();
        }

        if clear_bubble {
            emit_stage_bubble(app, &StageHermesBubble::Clear);
        }
    }

    async fn ensure_mcp_bridge_started(
        &self,
        app: &AppHandle,
        client: &HermesClient,
        profile: &str,
    ) -> std::result::Result<(), String> {
        {
            let inner = self.state.lock().await;
            if let Some(existing) = inner.mcp_bridge.as_ref() {
                if existing.profile == profile {
                    return Ok(());
                }
            }
        }
        self.stop_mcp_bridge_internal(Some(client)).await;

        let db = app.state::<Arc<MemoryDb>>().inner().clone();
        let driver = Arc::new(TauriDirectorDriver { app: app.clone() });
        let bridge = Arc::new(AgentPetControlBridge::new(db, driver));
        let cancel = CancellationToken::new();
        let server = McpBridgeServer::start(bridge, cancel.clone())
            .await
            .map_err(|e| format!("启动本地 MCP 桥接失败：{e}"))?;
        let url = server.endpoint_url();
        let prof = profile_opt(profile);
        if let Err(err) = register_desktoppokemon_mcp(client, prof, &url, server.token()).await {
            cancel.cancel();
            server.shutdown().await;
            return Err(format!("向 Hermes 注册本地 MCP 桥接失败：{err}"));
        }
        let mut inner = self.state.lock().await;
        inner.mcp_bridge = Some(ActiveMcpBridge {
            server,
            profile: profile.to_owned(),
            cancel,
        });
        Ok(())
    }

    async fn stop_mcp_bridge_internal(&self, client: Option<&HermesClient>) {
        let bridge = {
            let mut inner = self.state.lock().await;
            inner.mcp_bridge.take()
        };
        if let Some(active) = bridge {
            if let Some(c) = client {
                let prof = profile_opt(&active.profile);
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    unregister_desktoppokemon_mcp(c, prof),
                )
                .await;
            }
            active.cancel.cancel();
            active.server.shutdown().await;
        }
    }

    /// Reconcile live Hermes connection and MCP bridge after settings change.
    pub(super) async fn sync_settings(
        &self,
        app: &AppHandle,
        prev_enabled: bool,
        settings: &HermesSettings,
    ) {
        if !settings.enabled {
            let _ = self.disconnect(app).await;
            return;
        }
        let target_profile = resolve_active_pet_profile(app, settings);
        let current = {
            let inner = self.state.lock().await;
            inner
                .connection
                .as_ref()
                .map(|c| (c.profile.clone(), c.client.clone()))
        };
        let Some((current_profile, client)) = current else {
            if !prev_enabled {
                let _ = self.connect(app, Some(target_profile)).await;
            }
            return;
        };
        if current_profile != target_profile {
            let _ = self.connect(app, Some(target_profile)).await;
            return;
        }
        if matches!(client.connection_state(), ConnectionState::Connected { .. }) {
            if settings.mcp_bridge_enabled {
                if let Err(err) = self
                    .ensure_mcp_bridge_started(app, &client, &current_profile)
                    .await
                {
                    let mut inner = self.state.lock().await;
                    inner.last_error = Some(redact_error(&err));
                }
            } else {
                self.stop_mcp_bridge_internal(Some(&client)).await;
            }
            let status = self.status(app).await;
            emit_hermes_event(
                app,
                &json!({
                    "type": "connection_changed",
                    "connection_state": status.connection_state,
                    "gateway_state": status.gateway_state,
                    "active_profile": status.active_profile,
                    "mcp_bridge_running": status.mcp_bridge_running,
                    "error": status.error,
                }),
            );
        }
    }

    /// Switch Hermes profile cleanly when the active pet changes and bound profile differs.
    pub(super) async fn on_active_pet_changed(&self, app: &AppHandle, pet_id: &str) {
        for label in [SPOTLIGHT, CHAT] {
            let _ = app.emit_to(label, "pet-changed", pet_id);
        }
        let settings = app.state::<Workspace>().hermes_settings();
        if !settings.enabled {
            return;
        }
        let target_profile = settings
            .pet_profiles
            .get(pet_id)
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "default".into());
        let defer = {
            let mut inner = self.state.lock().await;
            let Some(conn) = inner.connection.as_ref() else {
                return;
            };
            if conn.profile == target_profile {
                inner.pending_profile_switch = None;
                return;
            }
            if !inner.running_sessions.is_empty() {
                inner.pending_profile_switch = Some(target_profile.clone());
                true
            } else {
                false
            }
        };
        if !defer {
            let _ = self.connect(app, Some(target_profile)).await;
        }
    }

    /// Interrupt active Hermes turn(s) and stop TTS immediately on Emergency Stop.
    pub(super) async fn emergency_stop(&self, app: &AppHandle) {
        let (client, profile, sessions) = {
            let inner = self.state.lock().await;
            let Some(conn) = inner.connection.as_ref() else {
                return;
            };
            let mut sids: Vec<String> = inner.running_sessions.iter().cloned().collect();
            if let Some(active) = conn.client.active_session_id() {
                if !sids.contains(&active) {
                    sids.push(active);
                }
            }
            (conn.client.clone(), conn.profile.clone(), sids)
        };

        let prof = profile_opt(&profile);
        for sid in sessions {
            let _ =
                tokio::time::timeout(Duration::from_secs(2), client.interrupt_session(&sid, prof))
                    .await;
        }
        let _ =
            tokio::time::timeout(Duration::from_secs(2), client.voice_tts("", true, prof)).await;
        emit_stage_bubble(app, &StageHermesBubble::Clear);
    }

    pub(super) async fn shutdown(&self, app: &AppHandle) {
        self.disconnect_internal(app, true).await;
    }

    async fn require_client(&self) -> Result<(HermesClient, String)> {
        let inner = self.state.lock().await;
        let conn = inner
            .connection
            .as_ref()
            .ok_or_else(|| failure("Hermes 尚未连接"))?;
        Ok((conn.client.clone(), conn.profile.clone()))
    }
}

// ── Event pump: pet_hermes::HermesEvent -> UI event + pet-stage bubble ──────

fn spawn_event_pump(
    app: AppHandle,
    profile: String,
    rx: tokio::sync::broadcast::Receiver<HermesEvent>,
) -> tauri::async_runtime::JoinHandle<()> {
    let fut: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> =
        Box::pin(run_event_pump(app, profile, rx));
    tauri::async_runtime::spawn(fut)
}

async fn run_event_pump(
    app: AppHandle,
    profile: String,
    mut rx: tokio::sync::broadcast::Receiver<HermesEvent>,
) {
    let mut turn_msg_ids: HashMap<String, String> = HashMap::new();
    let mut seq: u64 = 0;

    loop {
        let event = match rx.recv().await {
            Ok(ev) => ev,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        };

        let next_msg_id = |map: &mut HashMap<String, String>,
                           sid: &str,
                           turn_id: Option<&str>,
                           seq_counter: &mut u64|
         -> String {
            if let Some(tid) = turn_id.filter(|s| !s.is_empty()) {
                let id = tid.to_owned();
                map.insert(sid.to_owned(), id.clone());
                return id;
            }
            if let Some(existing) = map.get(sid) {
                return existing.clone();
            }
            *seq_counter += 1;
            let id = format!("m-{}-{}-{}", now(), sid, *seq_counter);
            map.insert(sid.to_owned(), id.clone());
            id
        };

        match event {
            HermesEvent::ConnectionChanged { state } => {
                let (conn_str, gw_str, err_opt) = map_connection_state(&state);
                let host = app.state::<HermesHost>();
                if matches!(state, ConnectionState::Connected { .. }) {
                    let settings = app.state::<Workspace>().hermes_settings();
                    if settings.enabled && settings.mcp_bridge_enabled {
                        let client_opt = {
                            let inner = host.state.lock().await;
                            inner.connection.as_ref().map(|c| c.client.clone())
                        };
                        if let Some(client) = client_opt {
                            if let Err(err) = host
                                .ensure_mcp_bridge_started(&app, &client, &profile)
                                .await
                            {
                                let mut inner = host.state.lock().await;
                                inner.last_error = Some(redact_error(&err));
                            }
                        }
                    }
                }
                let mcp_running = {
                    let mut inner = host.state.lock().await;
                    if let Some(ref e) = err_opt {
                        inner.last_error = Some(e.clone());
                    } else if matches!(state, ConnectionState::Connected { .. }) {
                        inner.last_error = None;
                    }
                    inner.mcp_bridge.is_some()
                };
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "connection_changed",
                        "connection_state": conn_str,
                        "gateway_state": gw_str,
                        "active_profile": profile,
                        "mcp_bridge_running": mcp_running,
                        "error": err_opt,
                    }),
                );
            }
            HermesEvent::GatewayReady { .. } => {}
            HermesEvent::MessageStart {
                session_id,
                turn_id,
                ..
            } => {
                seq += 1;
                let msg_id = turn_id
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("m-{}-{}-{}", now(), session_id, seq));
                turn_msg_ids.insert(session_id.clone(), msg_id.clone());
                {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    inner.running_sessions.insert(session_id.clone());
                }
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "message_start",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "profile": profile,
                    }),
                );
            }
            HermesEvent::MessageDelta {
                session_id,
                text,
                rendered,
                turn_id,
                ..
            } => {
                let delta = text.or(rendered).unwrap_or_default();
                if delta.is_empty() {
                    continue;
                }
                let msg_id =
                    next_msg_id(&mut turn_msg_ids, &session_id, turn_id.as_deref(), &mut seq);
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "message_delta",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "delta": delta,
                    }),
                );
            }
            HermesEvent::MessageInterim {
                session_id,
                text,
                turn_id,
                ..
            } => {
                let msg_id =
                    next_msg_id(&mut turn_msg_ids, &session_id, turn_id.as_deref(), &mut seq);
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "message_interim",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "content": text,
                    }),
                );
            }
            HermesEvent::MessageComplete {
                session_id,
                text,
                status,
                preview,
                error,
                persisted_turn,
                replayed,
                ..
            } => {
                let msg_id = turn_msg_ids.remove(&session_id).unwrap_or_else(|| {
                    seq += 1;
                    format!("m-{}-{}-{}", now(), session_id, seq)
                });
                let host = app.state::<HermesHost>();
                let backgrounded = !host.is_chat_ui_focused(&app);
                let pending_switch = {
                    let mut inner = host.state.lock().await;
                    inner.running_sessions.remove(&session_id);
                    if inner.running_sessions.is_empty() {
                        inner.pending_profile_switch.take()
                    } else {
                        None
                    }
                };
                let sanitized_error = error.map(|e| redact_error(&e)).or_else(|| {
                    (status == TurnStatus::Error).then(|| "回复生成失败，请重试。".into())
                });
                let row_id = persisted_turn.and_then(|t| t.final_assistant_row_id);
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "message_complete",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "row_id": row_id,
                        "content": text,
                        "error": sanitized_error,
                        "unread": backgrounded,
                        "preview": preview,
                    }),
                );
                if backgrounded && !replayed && status != TurnStatus::Interrupted {
                    let bubble_preview = if preview.trim().is_empty() {
                        pet_hermes::make_preview(&text)
                    } else {
                        preview
                    };
                    emit_stage_bubble(
                        &app,
                        &StageHermesBubble::ReplyReady {
                            preview: bubble_preview,
                            session_id,
                        },
                    );
                }
                if let Some(next_profile) = pending_switch {
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = handle
                            .state::<HermesHost>()
                            .connect(&handle, Some(next_profile))
                            .await;
                    });
                }
            }
            HermesEvent::ToolStart {
                session_id,
                tool_id,
                name,
                context,
                args,
                preview,
                ..
            } => {
                let msg_id = next_msg_id(&mut turn_msg_ids, &session_id, None, &mut seq);
                let args_preview = preview.or_else(|| args.map(|v| redact_error(&v.to_string())));
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "tool_start",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "tool": UiToolActivity {
                            id: tool_id,
                            name,
                            status: "running".into(),
                            summary: context,
                            args_preview,
                            result_preview: None,
                            started_at: Some(now()),
                            duration_ms: None,
                        },
                    }),
                );
            }
            HermesEvent::ToolProgress {
                session_id,
                tool_id,
                message,
                ..
            } => {
                let msg_id = next_msg_id(&mut turn_msg_ids, &session_id, None, &mut seq);
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "tool_progress",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "tool_id": tool_id,
                        "summary": message,
                    }),
                );
            }
            HermesEvent::ToolComplete {
                session_id,
                tool_id,
                duration_s,
                summary,
                result,
                inline_diff,
                ..
            } => {
                let msg_id = next_msg_id(&mut turn_msg_ids, &session_id, None, &mut seq);
                let result_preview =
                    inline_diff.or_else(|| result.map(|v| redact_error(&v.to_string())));
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "tool_complete",
                        "session_id": session_id,
                        "message_id": msg_id,
                        "tool_id": tool_id,
                        "status": "completed",
                        "summary": summary,
                        "result_preview": result_preview,
                        "duration_ms": duration_s.map(|s| (s * 1000.0).max(0.0).round() as u64),
                    }),
                );
            }
            HermesEvent::SessionTitleUpdated {
                session_id, title, ..
            } => {
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "session_title_updated",
                        "session_id": session_id,
                        "title": title,
                    }),
                );
            }
            HermesEvent::ServerRequestOpened { request, .. } => {
                let ui_req = map_pending_request(&request);
                let host = app.state::<HermesHost>();
                let backgrounded = !host.is_chat_ui_focused(&app);
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "approval_opened",
                        "session_id": request.session_id,
                        "request": ui_req,
                    }),
                );
                if backgrounded {
                    {
                        let mut inner = host.state.lock().await;
                        inner.active_bubble_request_id = Some(request.request_id.clone());
                    }
                    emit_stage_bubble(
                        &app,
                        &StageHermesBubble::ApprovalNeeded {
                            summary: summarize_request(&request),
                            request_id: request.request_id,
                            session_id: request.session_id,
                        },
                    );
                }
            }
            HermesEvent::ServerRequestCancelled { request_id, .. } => {
                let should_clear = {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    if inner.active_bubble_request_id.as_deref() == Some(request_id.as_str()) {
                        inner.active_bubble_request_id = None;
                        true
                    } else {
                        false
                    }
                };
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "approval_cancelled",
                        "request_id": request_id,
                    }),
                );
                if should_clear {
                    emit_stage_bubble(&app, &StageHermesBubble::Clear);
                }
            }
            HermesEvent::VoiceStatus { state, .. } => {
                let voice = {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    let lower = state.to_ascii_lowercase();
                    inner.voice_state.recording =
                        matches!(lower.as_str(), "recording" | "listening");
                    inner.voice_state.speaking =
                        matches!(lower.as_str(), "speaking" | "tts" | "playing");
                    if !inner.voice_state.recording {
                        inner.voice_state.partial.clear();
                        inner.voice_state.level = 0.0;
                    }
                    inner.voice_state.clone()
                };
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "voice_state",
                        "voice": voice,
                    }),
                );
            }
            HermesEvent::VoicePartial { text, .. } => {
                if app
                    .state::<HermesHost>()
                    .voice_cancelled
                    .load(Ordering::Acquire)
                {
                    continue;
                }
                {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    inner.voice_state.recording = true;
                    inner.voice_state.partial = text.clone();
                }
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "voice_partial",
                        "partial": text,
                    }),
                );
            }
            HermesEvent::VoiceTranscript {
                session_id,
                text,
                stop_phrase,
                ..
            } => {
                let cancelled = app
                    .state::<HermesHost>()
                    .voice_cancelled
                    .swap(false, Ordering::AcqRel);
                {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    inner.voice_state.recording = false;
                    inner.voice_state.partial.clear();
                    inner.voice_state.level = 0.0;
                }
                if cancelled || stop_phrase {
                    emit_hermes_event(
                        &app,
                        &json!({
                            "type": "voice_interrupted",
                            "reason": Value::Null,
                        }),
                    );
                    continue;
                }
                if let Some(transcript) = text.filter(|s| !s.trim().is_empty()) {
                    emit_hermes_event(
                        &app,
                        &json!({
                            "type": "voice_transcript",
                            "session_id": session_id,
                            "transcript": transcript,
                        }),
                    );
                }
            }
            HermesEvent::VoiceInterrupted { .. } => {
                {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    inner.voice_state.recording = false;
                    inner.voice_state.speaking = false;
                    inner.voice_state.partial.clear();
                    inner.voice_state.level = 0.0;
                }
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "voice_interrupted",
                        "reason": Value::Null,
                    }),
                );
            }
            HermesEvent::SessionError {
                session_id,
                message,
                ..
            } => {
                let safe = redact_error(&message);
                if let Some(sid) = session_id {
                    let msg_id = turn_msg_ids.remove(&sid).unwrap_or_else(|| {
                        seq += 1;
                        format!("m-{}-{}-{}", now(), sid, seq)
                    });
                    {
                        let host = app.state::<HermesHost>();
                        let mut inner = host.state.lock().await;
                        inner.running_sessions.remove(&sid);
                    }
                    emit_hermes_event(
                        &app,
                        &json!({
                            "type": "message_complete",
                            "session_id": sid,
                            "message_id": msg_id,
                            "error": safe,
                        }),
                    );
                }
            }
            HermesEvent::SessionUsage { .. } | HermesEvent::SessionReplayGap { .. } => {}
        }
    }
}

// ── Mapping & helper functions ──────────────────────────────────────────────

fn redact_error(raw: &str) -> String {
    Redactor::default().redact(raw)
}

fn profile_opt(profile: &str) -> Option<&str> {
    if profile.is_empty() || profile == "default" {
        None
    } else {
        Some(profile)
    }
}

fn resolve_active_pet_profile(app: &AppHandle, settings: &HermesSettings) -> String {
    let pet_id = app
        .state::<Arc<MemoryDb>>()
        .active_pet()
        .map(|p| p.pet_id)
        .unwrap_or_else(|_| "pikachu".into());
    settings
        .pet_profiles
        .get(&pet_id)
        .cloned()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "default".into())
}

fn emit_hermes_event(app: &AppHandle, payload: &Value) {
    for label in ["main", SPOTLIGHT, CHAT] {
        let _ = app.emit_to(label, "hermes-event", payload);
    }
}

fn emit_stage_bubble(app: &AppHandle, payload: &StageHermesBubble) {
    let _ = app.emit_to(STAGE, "hermes-bubble", payload);
}

fn map_connection_state(state: &ConnectionState) -> (&'static str, &'static str, Option<String>) {
    match state {
        ConnectionState::Disconnected => ("disconnected", "stopped", None),
        ConnectionState::Connecting => ("connecting", "unknown", None),
        ConnectionState::Connected { .. } => ("connected", "running", None),
        ConnectionState::Reconnecting { reason, .. } => {
            ("reconnecting", "running", Some(redact_error(reason)))
        }
        ConnectionState::Error { message } => ("error", "error", Some(redact_error(message))),
    }
}

fn gateway_state_from_probe(probe: Option<&HermesProbe>, conn: Option<&ConnectionState>) -> String {
    match conn {
        Some(ConnectionState::Connected { .. }) => return "running".into(),
        Some(ConnectionState::Error { .. }) => return "error".into(),
        _ => {}
    }
    let Some(p) = probe else {
        return "unknown".into();
    };
    if !p.installed {
        return "not_installed".into();
    }
    match p.service_status.as_ref() {
        Some(GatewayServiceStatus {
            available: true,
            installed: true,
            enabled: true,
            ..
        }) => "running".into(),
        Some(GatewayServiceStatus {
            installed: false, ..
        }) => "stopped".into(),
        Some(_) => "stopped".into(),
        None if p.error.is_some() => "error".into(),
        None => "unknown".into(),
    }
}

fn build_status(app: &AppHandle, inner: &InnerState) -> UiHermesStatus {
    let settings = app.state::<Workspace>().hermes_settings();
    let conn_state_enum = inner
        .connection
        .as_ref()
        .map(|c| c.client.connection_state());
    let (conn_str, _, conn_err) = conn_state_enum
        .as_ref()
        .map(map_connection_state)
        .unwrap_or(("disconnected", "unknown", None));
    let gateway_state = gateway_state_from_probe(inner.probe.as_ref(), conn_state_enum.as_ref());
    let installed = inner
        .probe
        .as_ref()
        .map(|p| p.installed)
        .unwrap_or_else(|| inner.connection.is_some());
    let version = inner.probe.as_ref().and_then(|p| p.version.clone());
    let active_pet = app
        .state::<Arc<MemoryDb>>()
        .active_pet()
        .ok()
        .map(|p| p.pet_id);
    let active_profile = inner
        .connection
        .as_ref()
        .map(|c| c.profile.clone())
        .or_else(|| {
            settings
                .enabled
                .then(|| resolve_active_pet_profile(app, &settings))
        });
    let active_session_id = inner
        .connection
        .as_ref()
        .and_then(|c| c.client.active_session_id());
    let error = inner.last_error.clone().or(conn_err).or_else(|| {
        inner
            .probe
            .as_ref()
            .and_then(|p| p.error.clone())
            .map(|e| redact_error(&e))
    });

    UiHermesStatus {
        enabled: settings.enabled,
        installed,
        version,
        gateway_state,
        connection_state: conn_str.into(),
        active_profile,
        active_pet,
        active_session_id,
        error,
        mcp_bridge_running: inner.mcp_bridge.is_some(),
    }
}

fn map_profile_row(row: ProfileRow) -> UiHermesProfile {
    let dir = std::path::Path::new(&row.path);
    let has_soul = pet_hermes::read_profile_soul(dir)
        .ok()
        .flatten()
        .is_some_and(|s| !s.trim().is_empty());
    let display_name = if row.display_name.trim().is_empty() {
        row.name.clone()
    } else {
        row.display_name
    };
    UiHermesProfile {
        name: row.name,
        display_name,
        model: row.model,
        provider: row.provider,
        description: row.description,
        skill_count: row.skill_count,
        is_default: row.is_default,
        has_soul,
        last_session_preview: row.last_session.map(|s| {
            if !s.preview.trim().is_empty() {
                s.preview
            } else {
                s.title
            }
        }),
    }
}

fn map_session_summary(
    s: SessionSummary,
    profile: Option<&str>,
    ephemeral_ids: &HashSet<String>,
    unread_ids: &HashSet<String>,
) -> UiHermesSessionSummary {
    let id = s.effective_id().to_owned();
    let ts = s.started_at.unwrap_or_else(|| (now() as f64) / 1000.0);
    UiHermesSessionSummary {
        ephemeral: ephemeral_ids.contains(&id) || ephemeral_ids.contains(&s.id),
        unread: Some(unread_ids.contains(&id) || unread_ids.contains(&s.id)),
        id,
        title: s.title,
        preview: s.preview,
        started_at: ts,
        last_active: ts,
        message_count: s.live_message_count.unwrap_or(s.message_count),
        profile: profile.map(str::to_string),
    }
}

fn extract_transcript_text(msg: &TranscriptMessage) -> String {
    if let Some(t) = &msg.text {
        return t.clone();
    }
    match &msg.content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(str::to_string)
                    .or_else(|| item.get("text").and_then(Value::as_str).map(str::to_string))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn map_transcript_messages(
    rows: Vec<TranscriptMessage>,
    profile: Option<&str>,
) -> Vec<UiChatMessage> {
    rows.into_iter()
        .enumerate()
        .filter_map(|(idx, msg)| {
            let role = match msg.role.to_ascii_lowercase().as_str() {
                "user" => "user",
                "assistant" => "assistant",
                "system" => "system",
                _ => return None,
            };
            let content = extract_transcript_text(&msg);
            if content.trim().is_empty() && role != "assistant" {
                return None;
            }
            Some(UiChatMessage {
                id: msg
                    .row_id
                    .map(|r| format!("row-{r}"))
                    .unwrap_or_else(|| format!("hist-{idx}")),
                row_id: msg.row_id,
                role: role.into(),
                content,
                created_at: msg.timestamp.unwrap_or_else(|| (now() as f64) / 1000.0),
                streaming: Some(false),
                interim: Some(false),
                error: None,
                tools: None,
                profile: profile.map(str::to_string),
            })
        })
        .collect()
}

fn normalize_risk(risk: Option<&str>) -> String {
    match risk.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => "low".into(),
        Some("high") => "high".into(),
        Some("critical") => "critical".into(),
        _ => "medium".into(),
    }
}

fn map_pending_request(req: &PendingServerRequest) -> UiApprovalRequest {
    match &req.kind {
        ServerRequestKind::Approval(p) => {
            let choices = if p.choices.is_empty() {
                vec![
                    UiApprovalChoice {
                        id: "once".into(),
                        label: "单次允许".into(),
                        value: "once".into(),
                        tone: Some("primary".into()),
                    },
                    UiApprovalChoice {
                        id: "session".into(),
                        label: "本次会话允许".into(),
                        value: "session".into(),
                        tone: Some("default".into()),
                    },
                    UiApprovalChoice {
                        id: "always".into(),
                        label: "始终允许".into(),
                        value: "always".into(),
                        tone: Some("default".into()),
                    },
                    UiApprovalChoice {
                        id: "deny".into(),
                        label: "拒绝".into(),
                        value: "deny".into(),
                        tone: Some("danger".into()),
                    },
                ]
            } else {
                p.choices
                    .iter()
                    .map(|c| match c {
                        ApprovalChoice::Once => UiApprovalChoice {
                            id: "once".into(),
                            label: "单次允许".into(),
                            value: "once".into(),
                            tone: Some("primary".into()),
                        },
                        ApprovalChoice::Session => UiApprovalChoice {
                            id: "session".into(),
                            label: "本次会话允许".into(),
                            value: "session".into(),
                            tone: Some("default".into()),
                        },
                        ApprovalChoice::Always => UiApprovalChoice {
                            id: "always".into(),
                            label: "始终允许".into(),
                            value: "always".into(),
                            tone: Some("default".into()),
                        },
                        ApprovalChoice::Deny => UiApprovalChoice {
                            id: "deny".into(),
                            label: "拒绝".into(),
                            value: "deny".into(),
                            tone: Some("danger".into()),
                        },
                    })
                    .collect()
            };
            let description = if !p.description.trim().is_empty() {
                p.description.clone()
            } else {
                p.why
                    .clone()
                    .or_else(|| p.label.clone())
                    .unwrap_or_else(|| "Hermes 请求执行一项需要确认的操作。".into())
            };
            UiApprovalRequest {
                request_id: req.request_id.clone(),
                kind: "approval".into(),
                command: (!p.command.trim().is_empty()).then(|| p.command.clone()),
                description,
                path: p.path.clone(),
                host: p.host.clone(),
                risk: normalize_risk(p.risk.as_deref()),
                choices,
            }
        }
        ServerRequestKind::Clarify(p) => {
            let description = p
                .questions
                .iter()
                .map(|q| q.question.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let mut choices: Vec<UiApprovalChoice> = p
                .questions
                .first()
                .and_then(|q| q.choices.as_ref())
                .map(|list| {
                    list.iter()
                        .enumerate()
                        .map(|(i, label)| UiApprovalChoice {
                            id: format!("opt-{i}"),
                            label: label.clone(),
                            value: label.clone(),
                            tone: (i == 0).then(|| "primary".into()),
                        })
                        .collect()
                })
                .unwrap_or_default();
            if choices.is_empty() {
                choices.push(UiApprovalChoice {
                    id: "submit".into(),
                    label: "提交答复".into(),
                    value: "submit".into(),
                    tone: Some("primary".into()),
                });
            }
            choices.push(UiApprovalChoice {
                id: "cancel".into(),
                label: "取消".into(),
                value: "cancel".into(),
                tone: Some("danger".into()),
            });
            UiApprovalRequest {
                request_id: req.request_id.clone(),
                kind: "clarify".into(),
                command: None,
                description: if description.is_empty() {
                    "Hermes 需要你的补充确认。".into()
                } else {
                    description
                },
                path: None,
                host: None,
                risk: "low".into(),
                choices,
            }
        }
        ServerRequestKind::Sudo(p) => UiApprovalRequest {
            request_id: req.request_id.clone(),
            kind: "sudo".into(),
            command: (!p.command.trim().is_empty()).then(|| p.command.clone()),
            description: "需要输入管理员密码以继续执行（仅本次传输，不保存）。".into(),
            path: None,
            host: None,
            risk: "high".into(),
            choices: vec![
                UiApprovalChoice {
                    id: "submit".into(),
                    label: "确认提交".into(),
                    value: "submit".into(),
                    tone: Some("primary".into()),
                },
                UiApprovalChoice {
                    id: "reject".into(),
                    label: "拒绝".into(),
                    value: "reject".into(),
                    tone: Some("danger".into()),
                },
            ],
        },
        ServerRequestKind::Secret(p) => UiApprovalRequest {
            request_id: req.request_id.clone(),
            kind: "secret".into(),
            command: None,
            description: if p.prompt.trim().is_empty() {
                format!("需要提供敏感信息（{}），仅本次传输，不保存。", p.env_var)
            } else {
                p.prompt.clone()
            },
            path: None,
            host: None,
            risk: "high".into(),
            choices: vec![
                UiApprovalChoice {
                    id: "submit".into(),
                    label: "提交".into(),
                    value: "submit".into(),
                    tone: Some("primary".into()),
                },
                UiApprovalChoice {
                    id: "reject".into(),
                    label: "拒绝".into(),
                    value: "reject".into(),
                    tone: Some("danger".into()),
                },
            ],
        },
    }
}

fn summarize_request(req: &PendingServerRequest) -> String {
    match &req.kind {
        ServerRequestKind::Approval(p) => {
            if !p.description.trim().is_empty() {
                pet_hermes::make_preview(&p.description)
            } else if !p.command.trim().is_empty() {
                pet_hermes::make_preview(&p.command)
            } else {
                "有待确认的操作审批".into()
            }
        }
        ServerRequestKind::Clarify(p) => p
            .questions
            .first()
            .map(|q| pet_hermes::make_preview(&q.question))
            .unwrap_or_else(|| "需要你补充确认".into()),
        ServerRequestKind::Sudo(_) => "需要确认提权密码".into(),
        ServerRequestKind::Secret(p) => format!("需要提供 {}", p.env_var),
    }
}

fn require_hermes_caller(window: &WebviewWindow) -> Result<()> {
    if !matches!(window.label(), "main" | SPOTLIGHT | CHAT) {
        return Err(PlatformError::Unsupported("wrong calling window"));
    }
    Ok(())
}

// ── Dedicated `chat` window helpers ─────────────────────────────────────────

pub(super) fn open_chat_window_internal(
    app: &AppHandle,
    session_id: Option<String>,
    request_id: Option<String>,
) -> tauri::Result<()> {
    emit_stage_bubble(app, &StageHermesBubble::Clear);
    if let Some(w) = app.get_webview_window(CHAT) {
        let _ = w.unminimize();
        w.show()?;
        w.set_focus()?;
        w.emit(
            "chat-focus-session",
            FocusSessionPayload {
                session_id,
                request_id,
            },
        )?;
    } else {
        let mut route = String::from("index.html?window=chat");
        if let Some(sid) = session_id.as_deref().filter(|s| !s.is_empty()) {
            route.push_str("&session=");
            route.push_str(&encode_query_component(sid));
        }
        if let Some(rid) = request_id.as_deref().filter(|s| !s.is_empty()) {
            route.push_str("&request=");
            route.push_str(&encode_query_component(rid));
        }
        WebviewWindowBuilder::new(app, CHAT, WebviewUrl::App(route.into()))
            .title("DesktopPokemon 对话")
            .inner_size(960., 680.)
            .min_inner_size(420., 460.)
            .resizable(true)
            .center()
            .focused(true)
            .build()?;
    }
    if let Some(host) = app.try_state::<HermesHost>() {
        host.on_window_focus_changed(app, CHAT, true);
    }
    Ok(())
}

pub(super) fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ── Tauri IPC Commands (26 commands) ────────────────────────────────────────

#[tauri::command]
pub(super) async fn hermes_probe(window: WebviewWindow) -> Result<UiHermesStatus> {
    require_hermes_caller(&window)?;
    Ok(window
        .state::<HermesHost>()
        .probe(window.app_handle())
        .await)
}

#[tauri::command]
pub(super) async fn hermes_status(window: WebviewWindow) -> Result<UiHermesStatus> {
    if window.label() != STAGE {
        require_hermes_caller(&window)?;
    }
    Ok(window
        .state::<HermesHost>()
        .status(window.app_handle())
        .await)
}

#[tauri::command]
pub(super) async fn hermes_connect(
    window: WebviewWindow,
    profile: Option<String>,
) -> Result<UiHermesStatus> {
    require_hermes_caller(&window)?;
    Ok(window
        .state::<HermesHost>()
        .connect(window.app_handle(), profile)
        .await)
}

#[tauri::command]
pub(super) async fn hermes_disconnect(window: WebviewWindow) -> Result<UiHermesStatus> {
    require_hermes_caller(&window)?;
    Ok(window
        .state::<HermesHost>()
        .disconnect(window.app_handle())
        .await)
}

#[tauri::command]
pub(super) async fn hermes_profiles_list(window: WebviewWindow) -> Result<Vec<UiHermesProfile>> {
    require_hermes_caller(&window)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    let list = client.list_profiles(true).await.map_err(failure)?;
    Ok(list.profiles.into_iter().map(map_profile_row).collect())
}

#[tauri::command]
pub(super) async fn hermes_profile_create(
    window: WebviewWindow,
    input: CreateHermesProfileInput,
) -> Result<UiHermesProfile> {
    require(&window, "main")?;
    pet_hermes::validate_profile_name(&input.name).map_err(failure)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    let created = client
        .create_profile(CreateProfileParams {
            name: input.name.clone(),
            description: input.description.clone(),
            model: input.model.clone(),
            provider: input.provider.clone(),
            ..CreateProfileParams::default()
        })
        .await
        .map_err(failure)?;

    if let Some(display_name) = input.display_name.filter(|s| !s.trim().is_empty()) {
        let mut ui_meta = BTreeMap::new();
        ui_meta.insert("display_name".into(), Value::String(display_name));
        let _ = client
            .configure_profile(ConfigureProfileParams {
                name: Some(created.name.clone()),
                ui_meta: Some(ui_meta),
                ..ConfigureProfileParams::default()
            })
            .await;
    }

    let list = client.list_profiles(true).await.map_err(failure)?;
    if let Some(row) = list.profiles.into_iter().find(|r| r.name == created.name) {
        return Ok(map_profile_row(row));
    }
    Ok(UiHermesProfile {
        name: created.name.clone(),
        display_name: created.name,
        model: input.model,
        provider: input.provider,
        description: input.description.unwrap_or_default(),
        skill_count: 0,
        is_default: false,
        has_soul: created.soul_written,
        last_session_preview: None,
    })
}

#[tauri::command]
pub(super) async fn hermes_profile_configure(
    window: WebviewWindow,
    params: ConfigureProfileParams,
) -> Result<ConfigureProfileResult> {
    require(&window, "main")?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    client.configure_profile(params).await.map_err(failure)
}

async fn load_persona_memory(
    client: &HermesClient,
    profile: &str,
) -> Result<UiHermesPersonaMemory> {
    pet_hermes::validate_profile_name(profile).map_err(failure)?;
    let soul_from_file = client.read_profile_soul(profile).await.ok().flatten();
    let mem_files = client.read_profile_memory(profile).await.ok();
    let described = client
        .describe_profile(Some(profile), profile_opt(profile))
        .await
        .ok();
    let memory_provider = client
        .config_get("memory", profile_opt(profile), None)
        .await
        .ok()
        .and_then(|c| {
            c.value
                .as_ref()
                .and_then(|v| v.get("provider").and_then(Value::as_str))
                .map(str::to_string)
                .or(c.display)
        });
    let soul_markdown = soul_from_file
        .or_else(|| described.map(|d| d.soul))
        .unwrap_or_default();
    Ok(UiHermesPersonaMemory {
        profile: profile.to_owned(),
        soul_markdown,
        memory_markdown: mem_files
            .as_ref()
            .and_then(|m| m.memory_md.clone())
            .unwrap_or_default(),
        user_markdown: mem_files
            .as_ref()
            .and_then(|m| m.user_md.clone())
            .unwrap_or_default(),
        memory_provider,
    })
}

#[tauri::command]
pub(super) async fn hermes_persona_get(
    window: WebviewWindow,
    profile: String,
) -> Result<UiHermesPersonaMemory> {
    require_hermes_caller(&window)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    load_persona_memory(&client, &profile).await
}

#[tauri::command]
pub(super) async fn hermes_soul_save(
    window: WebviewWindow,
    profile: String,
    soul_markdown: String,
) -> Result<UiHermesPersonaMemory> {
    require(&window, "main")?;
    pet_hermes::validate_profile_name(&profile).map_err(failure)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    client
        .write_profile_soul(&profile, &soul_markdown)
        .await
        .map_err(failure)?;
    load_persona_memory(&client, &profile).await
}

#[tauri::command]
pub(super) async fn hermes_memory_reset(
    window: WebviewWindow,
    profile: String,
    target: Option<MemoryResetTarget>,
) -> Result<UiHermesPersonaMemory> {
    require(&window, "main")?;
    pet_hermes::validate_profile_name(&profile).map_err(failure)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    reset_profile_memory(Some(&profile), target.unwrap_or(MemoryResetTarget::Memory))
        .await
        .map_err(failure)?;
    load_persona_memory(&client, &profile).await
}

#[tauri::command]
pub(super) async fn hermes_sessions_list(
    window: WebviewWindow,
    profile: Option<String>,
) -> Result<Vec<UiHermesSessionSummary>> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let rows = client
        .list_sessions(ListSessionsParams {
            profile: profile_opt(target).map(str::to_string),
            limit: Some(100),
            ..ListSessionsParams::default()
        })
        .await
        .map_err(failure)?;
    let ephemeral_ids: HashSet<String> = client.tracked_ephemeral_sessions().into_iter().collect();
    let unread_ids: HashSet<String> = client
        .unread_completions()
        .into_iter()
        .map(|u| u.session_id)
        .collect();
    Ok(rows
        .into_iter()
        .map(|s| map_session_summary(s, Some(target), &ephemeral_ids, &unread_ids))
        .collect())
}

#[tauri::command]
pub(super) async fn hermes_session_create(
    window: WebviewWindow,
    profile: Option<String>,
    ephemeral: Option<bool>,
    title: Option<String>,
) -> Result<UiHermesSessionSummary> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let is_ephemeral = ephemeral.unwrap_or(false);
    let snap = client
        .create_session(CreateSessionParams {
            profile: profile_opt(target).map(str::to_string),
            title: title.clone(),
            ephemeral: is_ephemeral,
            hidden: is_ephemeral,
            ..CreateSessionParams::default()
        })
        .await
        .map_err(failure)?;
    let ts = (now() as f64) / 1000.0;
    Ok(UiHermesSessionSummary {
        id: snap.session_id,
        title: title.unwrap_or_else(|| "新对话".into()),
        preview: String::new(),
        started_at: ts,
        last_active: ts,
        message_count: snap.message_count,
        ephemeral: is_ephemeral,
        profile: Some(target.to_owned()),
        unread: Some(false),
    })
}

#[tauri::command]
pub(super) async fn hermes_session_resume(
    window: WebviewWindow,
    session_id: String,
    profile: Option<String>,
) -> Result<UiSessionResumePayload> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let snap = client
        .resume_session(&session_id, profile_opt(target))
        .await
        .map_err(failure)?;
    client.mark_session_read(&snap.session_id);
    emit_stage_bubble(window.app_handle(), &StageHermesBubble::Clear);

    let raw_messages = if snap.messages.is_empty() {
        client
            .session_history(&snap.session_id, profile_opt(target))
            .await
            .map(|h| h.messages)
            .unwrap_or_default()
    } else {
        snap.messages.clone()
    };
    let messages = map_transcript_messages(raw_messages, Some(target));
    let ephemeral_ids: HashSet<String> = client.tracked_ephemeral_sessions().into_iter().collect();
    let title = snap
        .info
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("对话")
        .to_owned();
    let preview = messages
        .last()
        .map(|m| pet_hermes::make_preview(&m.content))
        .unwrap_or_default();
    let ts = (now() as f64) / 1000.0;
    let open_requests = client
        .open_server_requests()
        .iter()
        .filter(|r| r.session_id == snap.session_id || r.session_id == session_id)
        .map(map_pending_request)
        .collect();

    Ok(UiSessionResumePayload {
        session: UiHermesSessionSummary {
            ephemeral: ephemeral_ids.contains(&snap.session_id),
            id: snap.session_id,
            title,
            preview,
            started_at: ts,
            last_active: ts,
            message_count: messages.len().max(snap.message_count),
            profile: Some(target.to_owned()),
            unread: Some(false),
        },
        messages,
        open_requests,
    })
}

#[tauri::command]
pub(super) async fn hermes_session_history(
    window: WebviewWindow,
    session_id: String,
    profile: Option<String>,
) -> Result<Vec<UiChatMessage>> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let history = client
        .session_history(&session_id, profile_opt(target))
        .await
        .map_err(failure)?;
    Ok(map_transcript_messages(history.messages, Some(target)))
}

#[tauri::command]
pub(super) async fn hermes_session_rename(
    window: WebviewWindow,
    session_id: String,
    title: String,
    profile: Option<String>,
) -> Result<UiHermesSessionSummary> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let renamed = client
        .rename_session(&session_id, &title, profile_opt(target))
        .await
        .map_err(failure)?;
    let ts = (now() as f64) / 1000.0;
    Ok(UiHermesSessionSummary {
        id: session_id,
        title: renamed.title,
        preview: String::new(),
        started_at: ts,
        last_active: ts,
        message_count: 0,
        ephemeral: false,
        profile: Some(target.to_owned()),
        unread: Some(false),
    })
}

#[tauri::command]
pub(super) async fn hermes_session_delete(
    window: WebviewWindow,
    session_id: String,
    profile: Option<String>,
) -> Result<()> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .delete_session(&session_id, profile_opt(target))
        .await
        .map_err(failure)?;
    Ok(())
}

#[tauri::command]
pub(super) async fn hermes_session_close_ephemeral(
    window: WebviewWindow,
    session_id: String,
) -> Result<()> {
    require_hermes_caller(&window)?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    client
        .close_ephemeral_session(&session_id)
        .await
        .map_err(failure)?;
    Ok(())
}

#[tauri::command]
pub(super) async fn hermes_prompt_submit(
    window: WebviewWindow,
    session_id: String,
    text: String,
    profile: Option<String>,
    regenerate_from_row_id: Option<i64>,
) -> Result<SubmitPromptResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .submit_prompt(SubmitPromptParams {
            session_id,
            text,
            profile: profile_opt(target).map(str::to_string),
            regenerate_from_row_id,
            surface: Some(window.label().to_owned()),
            ..SubmitPromptParams::default()
        })
        .await
        .map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_session_interrupt(
    window: WebviewWindow,
    session_id: String,
    profile: Option<String>,
) -> Result<InterruptSessionResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .interrupt_session(&session_id, profile_opt(target))
        .await
        .map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_approval_respond(
    window: WebviewWindow,
    request_id: String,
    decision: String,
    extra_value: Option<String>,
) -> Result<()> {
    require_hermes_caller(&window)?;
    let host = window.state::<HermesHost>();
    let (client, _) = host.require_client().await?;
    let pending = client
        .open_server_requests()
        .into_iter()
        .find(|r| r.request_id == request_id);

    let lower = decision.trim().to_ascii_lowercase();
    let is_reject = matches!(lower.as_str(), "deny" | "reject" | "cancel");

    let response = match pending.as_ref().map(|p| &p.kind) {
        Some(ServerRequestKind::Clarify(clarify)) => {
            if is_reject {
                ServerRequestResponse::Clarify {
                    answers: None,
                    outcome: Some(ClarifyOutcome::Cancelled),
                }
            } else {
                let mut answers = BTreeMap::new();
                let answer_val = extra_value
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| (lower != "submit").then(|| decision.clone()));
                if let Some(first) = clarify.questions.first() {
                    answers.insert(first.qid.clone(), answer_val);
                } else {
                    answers.insert("answer".into(), answer_val);
                }
                ServerRequestResponse::Clarify {
                    answers: Some(answers),
                    outcome: Some(ClarifyOutcome::Submitted),
                }
            }
        }
        Some(ServerRequestKind::Sudo(_)) => {
            if is_reject {
                ServerRequestResponse::Error {
                    code: 4003,
                    message: "user denied sudo request".into(),
                }
            } else {
                let secret = RedactedSecret::new(extra_value.unwrap_or_default());
                ServerRequestResponse::Sudo { value: secret }
            }
        }
        Some(ServerRequestKind::Secret(_)) => {
            if is_reject {
                ServerRequestResponse::Error {
                    code: 4003,
                    message: "user denied secret request".into(),
                }
            } else {
                let secret = RedactedSecret::new(extra_value.unwrap_or_default());
                ServerRequestResponse::Secret { value: secret }
            }
        }
        _ => {
            let choice = match lower.as_str() {
                "once" | "approve_once" => ApprovalChoice::Once,
                "session" | "approve_session" => ApprovalChoice::Session,
                "always" | "approve_always" => ApprovalChoice::Always,
                _ => ApprovalChoice::Deny,
            };
            ServerRequestResponse::Approval {
                choice,
                all: None,
                reason: None,
                include: None,
            }
        }
    };

    client
        .respond_server_request(&request_id, response)
        .await
        .map_err(failure)?;

    let should_clear = {
        let mut inner = host.state.lock().await;
        if inner.active_bubble_request_id.as_deref() == Some(request_id.as_str()) {
            inner.active_bubble_request_id = None;
            true
        } else {
            false
        }
    };
    if should_clear {
        emit_stage_bubble(window.app_handle(), &StageHermesBubble::Clear);
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn hermes_voice_record_start(
    window: WebviewWindow,
    session_id: Option<String>,
    profile: Option<String>,
) -> Result<VoiceRecordResult> {
    require_hermes_caller(&window)?;
    let host = window.state::<HermesHost>();
    let (client, conn_profile) = host.require_client().await?;
    host.voice_cancelled.store(false, Ordering::Release);
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .voice_record(
            VoiceRecordAction::Start,
            session_id.as_deref(),
            profile_opt(target),
        )
        .await
        .map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_voice_record_stop(
    window: WebviewWindow,
    session_id: Option<String>,
    cancel: Option<bool>,
    profile: Option<String>,
) -> Result<VoiceRecordResult> {
    require_hermes_caller(&window)?;
    let host = window.state::<HermesHost>();
    let (client, conn_profile) = host.require_client().await?;
    if cancel.unwrap_or(false) {
        host.voice_cancelled.store(true, Ordering::Release);
    }
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .voice_record(
            VoiceRecordAction::Stop,
            session_id.as_deref(),
            profile_opt(target),
        )
        .await
        .map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_voice_tts(
    window: WebviewWindow,
    text: String,
    stop: Option<bool>,
    profile: Option<String>,
) -> Result<VoiceTtsResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    client
        .voice_tts(&text, stop.unwrap_or(false), profile_opt(target))
        .await
        .map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_voice_disclosure(
    window: WebviewWindow,
    profile: Option<String>,
) -> Result<UiHermesVoiceState> {
    require_hermes_caller(&window)?;
    let host = window.state::<HermesHost>();
    let Ok((client, conn_profile)) = host.require_client().await else {
        return Ok(UiHermesVoiceState {
            available: false,
            ..UiHermesVoiceState::default()
        });
    };
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let disclosure = client
        .inspect_voice_disclosure(profile_opt(target))
        .await
        .ok();
    let toggle = client
        .voice_toggle(VoiceToggleAction::Status, profile_opt(target))
        .await
        .ok();

    let available = toggle
        .as_ref()
        .and_then(|t| t.available.or(t.audio_available))
        .unwrap_or(true);
    let remote = disclosure.as_ref().is_some_and(|d| {
        d.stt_locality == VoiceProviderLocality::Remote
            || d.tts_locality == VoiceProviderLocality::Remote
    });
    let provider_label = disclosure.as_ref().and_then(|d| {
        let parts: Vec<&str> = [d.stt_provider.as_deref(), d.tts_provider.as_deref()]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" / "))
    });
    let fee_notice = remote
        .then(|| "当前 Hermes 配置使用远程语音服务，录音片段可能上传至云端并产生费用。".into());

    let mut inner = host.state.lock().await;
    inner.voice_state.available = available;
    inner.voice_state.remote = remote;
    inner.voice_state.provider_label = provider_label;
    inner.voice_state.fee_notice = fee_notice;
    Ok(inner.voice_state.clone())
}

#[tauri::command]
pub(super) async fn open_chat_window(
    window: WebviewWindow,
    session_id: Option<String>,
    request_id: Option<String>,
) -> Result<()> {
    if window.label() != STAGE {
        require_hermes_caller(&window)?;
    }
    if let Some(sid) = session_id.as_deref() {
        let host = window.state::<HermesHost>();
        let inner = host.state.lock().await;
        if let Some(conn) = inner.connection.as_ref() {
            conn.client.mark_session_read(sid);
        }
    }
    open_chat_window_internal(window.app_handle(), session_id, request_id).map_err(failure)
}

#[tauri::command]
pub(super) async fn hermes_mark_read(
    window: WebviewWindow,
    session_id: Option<String>,
) -> Result<()> {
    if window.label() != STAGE {
        require_hermes_caller(&window)?;
    }
    let host = window.state::<HermesHost>();
    let mut inner = host.state.lock().await;
    inner.active_bubble_request_id = None;
    if let Some(conn) = inner.connection.as_ref() {
        if let Some(sid) = session_id.as_deref() {
            conn.client.mark_session_read(sid);
        } else {
            for unread in conn.client.unread_completions() {
                conn.client.mark_session_read(&unread.session_id);
            }
        }
    }
    drop(inner);
    emit_stage_bubble(window.app_handle(), &StageHermesBubble::Clear);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pet_hermes::{
        ApprovalRequestPayload, ClarifyQuestion, ClarifyRequestPayload, SecretRequestPayload,
        SudoRequestPayload,
    };

    #[test]
    fn encodes_query_components_safely() {
        assert_eq!(encode_query_component("u76ae-u5361_1.0"), "u76ae-u5361_1.0");
        assert_eq!(
            encode_query_component("s1&evil=1 /a"),
            "s1%26evil%3D1%20%2Fa"
        );
    }

    #[test]
    fn redacts_secrets_from_host_error_strings() {
        let raw = "auth failed: Bearer sk-live-secret-token-1234567890";
        let safe = redact_error(raw);
        assert!(!safe.contains("sk-live-secret-token-1234567890"));
    }

    #[test]
    fn maps_all_four_server_request_kinds() {
        let approval = PendingServerRequest {
            request_id: "srq-1".into(),
            session_id: "sess-1".into(),
            kind: ServerRequestKind::Approval(Box::new(ApprovalRequestPayload {
                command: "git status".into(),
                description: "Inspect repository".into(),
                risk: Some("low".into()),
                ..Default::default()
            })),
            raw_params: Value::Null,
        };
        let ui_approval = map_pending_request(&approval);
        assert_eq!(ui_approval.kind, "approval");
        assert_eq!(ui_approval.risk, "low");
        assert_eq!(ui_approval.choices.len(), 4);

        let clarify = PendingServerRequest {
            request_id: "srq-2".into(),
            session_id: "sess-1".into(),
            kind: ServerRequestKind::Clarify(ClarifyRequestPayload {
                questions: vec![ClarifyQuestion {
                    qid: "q1".into(),
                    question: "选择目标分支？".into(),
                    choices: Some(vec!["master".into(), "dev".into()]),
                    multi_select: false,
                }],
                answers: None,
                owner: None,
            }),
            raw_params: Value::Null,
        };
        let ui_clarify = map_pending_request(&clarify);
        assert_eq!(ui_clarify.kind, "clarify");
        assert_eq!(ui_clarify.choices.len(), 3);

        let sudo = PendingServerRequest {
            request_id: "srq-3".into(),
            session_id: "sess-1".into(),
            kind: ServerRequestKind::Sudo(SudoRequestPayload {
                command: "apt update".into(),
            }),
            raw_params: Value::Null,
        };
        assert_eq!(map_pending_request(&sudo).kind, "sudo");

        let secret = PendingServerRequest {
            request_id: "srq-4".into(),
            session_id: "sess-1".into(),
            kind: ServerRequestKind::Secret(SecretRequestPayload {
                env_var: "MY_TOKEN".into(),
                prompt: "Enter token".into(),
                metadata: None,
            }),
            raw_params: Value::Null,
        };
        let ui_secret = map_pending_request(&secret);
        assert_eq!(ui_secret.kind, "secret");
        assert_eq!(ui_secret.description, "Enter token");
    }

    #[test]
    fn maps_probe_to_gateway_state() {
        let not_installed = HermesProbe {
            installed: false,
            binary_path: None,
            version: None,
            raw_version: None,
            service_status: None,
            error: None,
        };
        assert_eq!(
            gateway_state_from_probe(Some(&not_installed), None),
            "not_installed"
        );
        let running = HermesProbe {
            installed: true,
            binary_path: None,
            version: Some("1.1.2".into()),
            raw_version: None,
            service_status: Some(GatewayServiceStatus {
                available: true,
                backend: Some("windows".into()),
                installed: true,
                enabled: true,
                choice: Some("install".into()),
                managed: false,
                reason: None,
            }),
            error: None,
        };
        assert_eq!(gateway_state_from_probe(Some(&running), None), "running");
        assert_eq!(
            gateway_state_from_probe(
                Some(&running),
                Some(&ConnectionState::Error {
                    message: "gateway unreachable".into()
                })
            ),
            "error"
        );
    }

    #[test]
    fn maps_transcript_messages_from_text_and_content_blocks() {
        let rows = vec![
            TranscriptMessage {
                role: "user".into(),
                text: Some("你好".into()),
                content: None,
                tool_call_id: None,
                timestamp: Some(100.0),
                row_id: Some(1),
                display_kind: None,
                name: None,
                context: None,
                args: None,
                reasoning: None,
                row_kind: None,
            },
            TranscriptMessage {
                role: "assistant".into(),
                text: None,
                content: Some(json!([{ "type": "text", "text": "皮卡丘收到！" }])),
                tool_call_id: None,
                timestamp: Some(101.0),
                row_id: Some(2),
                display_kind: None,
                name: None,
                context: None,
                args: None,
                reasoning: None,
                row_kind: None,
            },
            TranscriptMessage {
                role: "tool".into(),
                text: Some("ignored".into()),
                content: None,
                tool_call_id: None,
                timestamp: None,
                row_id: None,
                display_kind: None,
                name: None,
                context: None,
                args: None,
                reasoning: None,
                row_kind: None,
            },
        ];
        let mapped = map_transcript_messages(rows, Some("u76ae-u5361-u4e18"));
        assert_eq!(mapped.len(), 2);
        assert_eq!(mapped[0].id, "row-1");
        assert_eq!(mapped[1].content, "皮卡丘收到！");
    }
}
