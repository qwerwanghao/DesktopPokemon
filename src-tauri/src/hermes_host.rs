//! [V1-Must] Tauri host orchestration for Hermes Agent gateway client,
//! loopback reverse MCP bridge, Spotlight Bot Chat sessions, and background
//! pet-stage reply/approval bubbles.
use super::*;
use async_trait::async_trait;
use pet_agent::hermes_bridge::{AgentPetControlBridge, DirectorBridgeDriver, DirectorBridgeState};
use pet_agent::workspace::{HermesSettings, Workspace};
use pet_agent::{PausePreset as AgentPausePreset, ReminderEdit};
use pet_hermes::{
    decode_base64_bounded, infer_media_ext_and_mime, register_desktoppokemon_mcp,
    reset_profile_memory, resolve_profile_display_name, sanitize_attachment_filename,
    strip_base64_data_url_prefix, unregister_desktoppokemon_mcp, ApprovalChoice, AttachBytesResult,
    BridgeError, CanonicalAttachment, ClarifyOutcome, CompleteSlashResult, ConfigureProfileParams,
    ConfigureProfileResult, ConnectionState, CreateProfileParams, CreateSessionParams,
    GatewayServiceStatus, HermesClient, HermesClientConfig, HermesError, HermesEvent, HermesProbe,
    InterruptSessionResult, ListSessionsParams, McpBridgeServer, MemoryResetTarget,
    PendingServerRequest, ProfileRow, RedactedSecret, ServerRequestKind, ServerRequestResponse,
    SessionSnapshot, SessionSummary, SubmitPromptParams, SubmitPromptResult, TranscriptMessage,
    TurnStatus, VoiceProviderLocality, VoiceRecordAction, VoiceRecordResult, VoiceRecordStatus,
    VoiceToggleAction, VoiceTtsResult, MAX_TEXT_ATTACH_BYTES,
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
    pub active_profile_display_name: Option<String>,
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
    pub running: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiSlashExecResult {
    pub output: String,
    pub handled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directive_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct UiHermesVoiceState {
    pub available: bool,
    pub voice_mode_enabled: bool,
    pub recording: bool,
    pub speaking: bool,
    pub level: f64,
    pub partial: String,
    pub remote: bool,
    pub provider_label: Option<String>,
    pub fee_notice: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub error: Option<String>,
}

impl Default for UiHermesVoiceState {
    fn default() -> Self {
        Self {
            available: true,
            voice_mode_enabled: false,
            recording: false,
            speaking: false,
            level: 0.0,
            partial: String::new(),
            remote: false,
            provider_label: None,
            fee_notice: None,
            details: None,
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
    /// True once Hermes `/voice on` has been primed (required by both single-shot PTT and
    /// continuous voice chat to avoid RPC `4015`). Kept distinct from `continuous_voice_chat`
    /// so single-shot PTT never falsely activates the continuous Voice Chat banner.
    hermes_voice_primed: bool,
    /// True ONLY when the user explicitly toggled continuous Voice Chat ON via
    /// `hermes_voice_mode_toggle(true)`. Reset on toggle off, stop phrase, silence limit,
    /// emergency stop, or disconnect.
    continuous_voice_chat: bool,
    running_sessions: HashSet<String>,
    pending_profile_switch: Option<String>,
    active_bubble_request_id: Option<String>,
    profile_display_names: HashMap<String, String>,
}

pub(super) struct HermesHost {
    state: AsyncMutex<InnerState>,
    spotlight_focused: AtomicBool,
    spotlight_pinned: AtomicBool,
    voice_cancelled: AtomicBool,
}

impl HermesHost {
    pub(super) fn new() -> Self {
        Self {
            state: AsyncMutex::new(InnerState::default()),
            spotlight_focused: AtomicBool::new(false),
            spotlight_pinned: AtomicBool::new(false),
            voice_cancelled: AtomicBool::new(false),
        }
    }

    pub(super) fn is_spotlight_pinned(&self) -> bool {
        self.spotlight_pinned.load(Ordering::Acquire)
    }

    pub(super) fn set_spotlight_pinned(&self, app: &AppHandle, pinned: bool) -> bool {
        self.spotlight_pinned.store(pinned, Ordering::Release);
        let any_focused = self.is_chat_ui_focused(app);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let host = handle.state::<HermesHost>();
            let inner = host.state.lock().await;
            if let Some(conn) = inner.connection.as_ref() {
                conn.client.set_ui_backgrounded(!any_focused);
            }
        });
        pinned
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
        let spotlight_visible = app
            .get_webview_window(SPOTLIGHT)
            .is_some_and(|w| w.is_visible().unwrap_or(false));
        spotlight_visible
            && (self.spotlight_focused.load(Ordering::Acquire)
                || self.spotlight_pinned.load(Ordering::Acquire))
    }

    pub(super) fn on_window_focus_changed(&self, app: &AppHandle, label: &str, focused: bool) {
        if label == SPOTLIGHT {
            self.spotlight_focused.store(focused, Ordering::Release);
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
                // Best-effort cache profile display names so `active_profile_display_name`
                // reflects `ui_meta["hermes-bots"]["title"]` immediately on connect.
                if let Ok(list) = client.list_profiles(false).await {
                    let mut inner = self.state.lock().await;
                    cache_profile_display_names(&mut inner.profile_display_names, &list.profiles);
                }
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
                inner.last_error = Some(format_hermes_error_zh(&err));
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
                "active_profile_display_name": status.active_profile_display_name,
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
                "active_profile_display_name": Value::Null,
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
            inner.hermes_voice_primed = false;
            inner.continuous_voice_chat = false;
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
                    "active_profile_display_name": status.active_profile_display_name,
                    "mcp_bridge_running": status.mcp_bridge_running,
                    "error": status.error,
                }),
            );
        }
    }

    /// Switch Hermes profile cleanly when the active pet changes and bound profile differs.
    pub(super) async fn on_active_pet_changed(&self, app: &AppHandle, pet_id: &str) {
        let _ = app.emit_to(SPOTLIGHT, "pet-changed", pet_id);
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
            let mut inner = self.state.lock().await;
            inner.continuous_voice_chat = false;
            inner.voice_state.voice_mode_enabled = false;
            inner.voice_state.recording = false;
            inner.voice_state.speaking = false;
            inner.voice_state.partial.clear();
            inner.voice_state.level = 0.0;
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
                let (mcp_running, display_name) = {
                    let mut inner = host.state.lock().await;
                    if let Some(ref e) = err_opt {
                        inner.last_error = Some(e.clone());
                    } else if matches!(state, ConnectionState::Connected { .. }) {
                        inner.last_error = None;
                    }
                    let dn = resolve_cached_display_name(&inner.profile_display_names, &profile);
                    (inner.mcp_bridge.is_some(), dn)
                };
                emit_hermes_event(
                    &app,
                    &json!({
                        "type": "connection_changed",
                        "connection_state": conn_str,
                        "gateway_state": gw_str,
                        "active_profile": profile,
                        "active_profile_display_name": display_name,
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
                no_speech_limit,
                ..
            } => {
                let cancelled = app
                    .state::<HermesHost>()
                    .voice_cancelled
                    .swap(false, Ordering::AcqRel);
                let voice_snapshot = {
                    let host = app.state::<HermesHost>();
                    let mut inner = host.state.lock().await;
                    inner.voice_state.recording = false;
                    inner.voice_state.partial.clear();
                    inner.voice_state.level = 0.0;
                    if stop_phrase || no_speech_limit {
                        inner.continuous_voice_chat = false;
                        inner.hermes_voice_primed = false;
                        inner.voice_state.voice_mode_enabled = false;
                    }
                    inner.voice_state.clone()
                };
                if stop_phrase || no_speech_limit {
                    emit_hermes_event(
                        &app,
                        &json!({
                            "type": "voice_state",
                            "voice": voice_snapshot,
                        }),
                    );
                }
                if cancelled || stop_phrase || no_speech_limit {
                    emit_hermes_event(
                        &app,
                        &json!({
                            "type": "voice_interrupted",
                            "reason": if no_speech_limit { Value::String("no_speech_limit".into()) } else { Value::Null },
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
    sanitize_user_text(raw)
}

/// Redact secrets, gateway tickets, and OS file paths from any user-visible string.
fn sanitize_user_text(raw: &str) -> String {
    let redacted = Redactor::default().redact(raw);
    let mut tokens = Vec::new();
    for token in redacted.split_whitespace() {
        let stripped = token.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\'' | '`' | ',' | ';' | ':'
            )
        });
        let lower = stripped.to_ascii_lowercase();
        let is_ticket = lower.contains("hermes-gateway-ticket.");
        let is_unix_path = stripped.contains("/home/")
            || lower.contains("/users/")
            || stripped.contains("/tmp/")
            || stripped.contains("/var/")
            || stripped.contains("/etc/")
            || stripped.contains("/opt/")
            || stripped.starts_with("~/.");
        let is_windows_path = stripped.contains("\\\\?\\")
            || stripped.as_bytes().windows(3).any(|w| {
                w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'\\' | b'/')
            });
        if is_ticket {
            tokens.push("[REDACTED]");
        } else if is_unix_path || is_windows_path {
            tokens.push("[path]");
        } else {
            tokens.push(token);
        }
    }
    tokens.join(" ")
}

/// Map `HermesError` into a clear, sanitized Chinese user-facing message without leaking
/// filesystem paths, tickets, or internal tokens.
fn format_hermes_error_zh(err: &HermesError) -> String {
    match err {
        HermesError::NotConnected | HermesError::Disconnected(_) => {
            "Hermes 网关未连接或已断开，请检查连接后重试。".into()
        }
        HermesError::RpcTimeout { .. } | HermesError::CommandTimeout { .. } => {
            "Hermes 响应超时，请稍后重试。".into()
        }
        HermesError::ContentTooLarge { max, .. } => {
            let max_mb = (*max / (1024 * 1024)).max(1);
            format!("附件体积超过上限（最大 {max_mb} MB），请压缩后再试。")
        }
        HermesError::PathTraversal(_) => "文件路径无效，已拒绝访问。".into(),
        HermesError::InvalidProfileName(_) | HermesError::InvalidProfilePath(_) => {
            "智能体配置名称或路径无效。".into()
        }
        HermesError::BinaryNotFound(_) => "未检测到本机 Hermes CLI，请先安装并启动 Hermes。".into(),
        HermesError::AttachRefused { .. } => {
            "无法连接本机 Hermes 网关，请确认 Hermes 后台服务已启动。".into()
        }
        HermesError::ProtocolMismatch { .. } | HermesError::Transport(_) => {
            "Hermes 网关连接异常，请稍后重试。".into()
        }
        HermesError::InvalidSecret(_) | HermesError::InvalidUrl(_) => {
            "Hermes 连接凭据或地址无效。".into()
        }
        HermesError::Rpc(rpc) => {
            let reason = rpc.reason().unwrap_or("");
            let msg_lower = rpc.message.to_ascii_lowercase();
            if rpc.code == 4015 || msg_lower.contains("voice mode is off") {
                return "语音模式尚未开启，正在尝试启用，请再试一次。".into();
            }
            if rpc.code == 4016 && msg_lower.contains("busy") {
                return "麦克风正被其他会话占用，请稍后重试。".into();
            }
            if rpc.code == 4016 {
                return "不支持该文件格式，请选择常见图片、PDF 或音视频文件。".into();
            }
            if rpc.code == 4017 {
                return "附件内容无效或为空，请重新选择文件。".into();
            }
            if rpc.code == 4018 {
                return "附件体积超过 Hermes 限制，请压缩后再试。".into();
            }
            if matches!(rpc.code, 5025 | 5026) {
                return "本机 Hermes 语音模块不可用或缺少音频依赖。".into();
            }
            if rpc.code == 5028 {
                if msg_lower.contains("pdf_attach_canonical_unsupported") {
                    return "当前 Hermes 会话暂不支持直接上传 PDF，建议转为图片或复制文字后发送。"
                        .into();
                }
                return "PDF 解析失败，本机 Hermes 可能缺少 pdftoppm 组件。".into();
            }
            if rpc.is_method_not_found() {
                return "当前版本的 Hermes 网关暂不支持此功能。".into();
            }
            if rpc.code == 4001 && msg_lower.contains("session not found") {
                return "目标会话不存在或已过期，请重新打开对话后重试。".into();
            }
            match reason {
                "invalid_params" => "请求参数无效，请检查输入内容后重试。".into(),
                "not_found" => "目标会话或智能体不存在，请刷新后重试。".into(),
                "session_busy" => "智能体正在回复上一条消息，请稍候或先停止当前回复。".into(),
                "profile_mismatch" => "当前智能体配置已切换，请重新连接后再试。".into(),
                "permission_denied" => "当前会话未就绪或权限不足，请重新打开对话后重试。".into(),
                "runtime_draining" | "runtime_retired" => {
                    "Hermes 服务正在重启，请稍后重试。".into()
                }
                "storage_unavailable" => "Hermes 本地存储暂不可用，请检查磁盘空间后重试。".into(),
                "unsupported_command" => {
                    let detail = rpc
                        .data
                        .as_ref()
                        .and_then(|d| d.get("detail"))
                        .and_then(Value::as_str)
                        .map(sanitize_user_text)
                        .filter(|s| !s.trim().is_empty());
                    match detail {
                        Some(d) => format!("当前快捷对话不支持该命令：{d}"),
                        None => "当前快捷对话不支持该斜杠命令。".into(),
                    }
                }
                _ if rpc.code == 4000
                    || (rpc.code == 4001 && msg_lower.contains("invalid_params")) =>
                {
                    "请求参数无效，请检查输入内容后重试。".into()
                }
                _ if rpc.code == pet_hermes::HERMES_NOT_FOUND_CODE => {
                    "目标会话或智能体不存在，请刷新后重试。".into()
                }
                _ if rpc.code == 5001 => "Hermes 本地存储暂不可用，请检查磁盘空间后重试。".into(),
                _ => {
                    let safe = sanitize_user_text(&rpc.message);
                    if safe.trim().is_empty() {
                        "Hermes 请求未完成，请稍后重试。".into()
                    } else {
                        format!("Hermes 操作失败：{safe}")
                    }
                }
            }
        }
        HermesError::CommandFailed { .. }
        | HermesError::Serialization(_)
        | HermesError::McpBridge(_)
        | HermesError::Io(_) => {
            let safe = sanitize_user_text(&err.to_string());
            if safe.trim().is_empty() {
                "Hermes 操作失败，请稍后重试。".into()
            } else {
                format!("Hermes 操作失败：{safe}")
            }
        }
    }
}

fn map_hermes_error(err: &HermesError) -> PlatformError {
    PlatformError::OsFailure(format_hermes_error_zh(err))
}

fn cache_profile_display_names(cache: &mut HashMap<String, String>, rows: &[ProfileRow]) {
    for row in rows {
        let resolved =
            resolve_profile_display_name(&row.name, &row.display_name, row.ui_meta.as_ref());
        cache.insert(row.name.clone(), resolved);
    }
}

fn resolve_cached_display_name(cache: &HashMap<String, String>, profile: &str) -> String {
    cache
        .get(profile)
        .cloned()
        .unwrap_or_else(|| resolve_profile_display_name(profile, "", None))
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
    for label in ["main", SPOTLIGHT] {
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
    let active_profile_display_name = active_profile
        .as_deref()
        .map(|p| resolve_cached_display_name(&inner.profile_display_names, p));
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
        active_profile_display_name,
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
    let display_name =
        resolve_profile_display_name(&row.name, &row.display_name, row.ui_meta.as_ref());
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
    if !matches!(window.label(), "main" | SPOTLIGHT) {
        return Err(PlatformError::Unsupported("wrong calling window"));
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

// ── Tauri IPC Commands ──────────────────────────────────────────────────────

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
    let host = window.state::<HermesHost>();
    let (client, _) = host.require_client().await?;
    let list = client
        .list_profiles(true)
        .await
        .map_err(|e| map_hermes_error(&e))?;
    {
        let mut inner = host.state.lock().await;
        cache_profile_display_names(&mut inner.profile_display_names, &list.profiles);
    }
    Ok(list.profiles.into_iter().map(map_profile_row).collect())
}

#[tauri::command]
pub(super) async fn hermes_profile_create(
    window: WebviewWindow,
    input: CreateHermesProfileInput,
) -> Result<UiHermesProfile> {
    require(&window, "main")?;
    pet_hermes::validate_profile_name(&input.name).map_err(|e| map_hermes_error(&e))?;
    let host = window.state::<HermesHost>();
    let (client, _) = host.require_client().await?;
    let created = client
        .create_profile(CreateProfileParams {
            name: input.name.clone(),
            description: input.description.clone(),
            model: input.model.clone(),
            provider: input.provider.clone(),
            ..CreateProfileParams::default()
        })
        .await
        .map_err(|e| map_hermes_error(&e))?;

    if let Some(display_name) = input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut ui_meta = BTreeMap::new();
        ui_meta.insert(
            "display_name".into(),
            Value::String(display_name.to_owned()),
        );
        ui_meta.insert("hermes-bots".into(), json!({ "title": display_name }));
        let _ = client
            .configure_profile(ConfigureProfileParams {
                name: Some(created.name.clone()),
                ui_meta: Some(ui_meta),
                ..ConfigureProfileParams::default()
            })
            .await;
    }

    let list = client
        .list_profiles(true)
        .await
        .map_err(|e| map_hermes_error(&e))?;
    {
        let mut inner = host.state.lock().await;
        cache_profile_display_names(&mut inner.profile_display_names, &list.profiles);
    }
    if let Some(row) = list.profiles.into_iter().find(|r| r.name == created.name) {
        return Ok(map_profile_row(row));
    }
    let resolved_display = resolve_profile_display_name(
        &created.name,
        input.display_name.as_deref().unwrap_or(""),
        None,
    );
    Ok(UiHermesProfile {
        name: created.name,
        display_name: resolved_display,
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
    client
        .configure_profile(params)
        .await
        .map_err(|e| map_hermes_error(&e))
}

async fn load_persona_memory(
    client: &HermesClient,
    profile: &str,
) -> Result<UiHermesPersonaMemory> {
    pet_hermes::validate_profile_name(profile).map_err(|e| map_hermes_error(&e))?;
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
    pet_hermes::validate_profile_name(&profile).map_err(|e| map_hermes_error(&e))?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    client
        .write_profile_soul(&profile, &soul_markdown)
        .await
        .map_err(|e| map_hermes_error(&e))?;
    load_persona_memory(&client, &profile).await
}

#[tauri::command]
pub(super) async fn hermes_memory_reset(
    window: WebviewWindow,
    profile: String,
    target: Option<MemoryResetTarget>,
) -> Result<UiHermesPersonaMemory> {
    require(&window, "main")?;
    pet_hermes::validate_profile_name(&profile).map_err(|e| map_hermes_error(&e))?;
    let (client, _) = window.state::<HermesHost>().require_client().await?;
    reset_profile_memory(Some(&profile), target.unwrap_or(MemoryResetTarget::Memory))
        .await
        .map_err(|e| map_hermes_error(&e))?;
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
        .map_err(|e| map_hermes_error(&e))?;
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
        .map_err(|e| map_hermes_error(&e))?;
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

async fn build_resume_payload(
    app: &AppHandle,
    client: &HermesClient,
    snap: SessionSnapshot,
    target: &str,
    requested_session_id: Option<&str>,
) -> UiSessionResumePayload {
    client.mark_session_read(&snap.session_id);
    emit_stage_bubble(app, &StageHermesBubble::Clear);

    let running = snap.running.unwrap_or(false);
    if running {
        let host = app.state::<HermesHost>();
        let mut inner = host.state.lock().await;
        inner.running_sessions.insert(snap.session_id.clone());
    }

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
        .unwrap_or("Bot Chat")
        .to_owned();
    let preview = messages
        .last()
        .map(|m| pet_hermes::make_preview(&m.content))
        .unwrap_or_default();
    let ts = (now() as f64) / 1000.0;
    let open_requests = client
        .open_server_requests()
        .iter()
        .filter(|r| {
            r.session_id == snap.session_id
                || requested_session_id.is_some_and(|req_sid| r.session_id == req_sid)
        })
        .map(map_pending_request)
        .collect();

    UiSessionResumePayload {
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
        running,
    }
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
        .map_err(|e| map_hermes_error(&e))?;
    Ok(build_resume_payload(
        window.app_handle(),
        &client,
        snap,
        target,
        Some(&session_id),
    )
    .await)
}

#[tauri::command]
pub(super) async fn hermes_bot_chat_open(
    window: WebviewWindow,
    profile: Option<String>,
) -> Result<UiSessionResumePayload> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let snap = client
        .open_bot_chat(profile_opt(target))
        .await
        .map_err(|e| map_hermes_error(&e))?;
    Ok(build_resume_payload(window.app_handle(), &client, snap, target, None).await)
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
        .map_err(|e| map_hermes_error(&e))?;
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
        .map_err(|e| map_hermes_error(&e))?;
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
        .map_err(|e| map_hermes_error(&e))?;
    Ok(())
}

#[tauri::command]
pub(super) async fn hermes_prompt_submit(
    window: WebviewWindow,
    session_id: String,
    text: String,
    profile: Option<String>,
    regenerate_from_row_id: Option<i64>,
    attachments: Option<Vec<CanonicalAttachment>>,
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
            surface: None,
            attachments,
            ..SubmitPromptParams::default()
        })
        .await
        .map_err(|e| map_hermes_error(&e))
}

#[tauri::command]
pub(super) async fn hermes_complete_slash(
    window: WebviewWindow,
    text: String,
    session_id: Option<String>,
    profile: Option<String>,
) -> Result<CompleteSlashResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let effective_sid = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| client.active_session_id());
    client
        .complete_slash(&text, effective_sid.as_deref(), profile_opt(target))
        .await
        .map_err(|e| map_hermes_error(&e))
}

#[tauri::command]
pub(super) async fn hermes_slash_exec(
    window: WebviewWindow,
    command: String,
    session_id: String,
    profile: Option<String>,
) -> Result<UiSlashExecResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let prof = profile_opt(target);
    let res = client
        .exec_slash(&command, &session_id, prof)
        .await
        .map_err(|e| map_hermes_error(&e))?;

    let directive = res.directive_type.as_deref();
    if matches!(directive, Some("send" | "skill")) {
        if let Some(prompt_text) = res.message.as_deref().filter(|s| !s.trim().is_empty()) {
            client
                .submit_prompt(SubmitPromptParams {
                    session_id: session_id.clone(),
                    text: prompt_text.to_owned(),
                    profile: prof.map(str::to_string),
                    surface: None,
                    ..SubmitPromptParams::default()
                })
                .await
                .map_err(|e| map_hermes_error(&e))?;
        }
        let mut parts = Vec::new();
        if let Some(notice) = res.notice.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(sanitize_user_text(notice));
        }
        if let Some(warn) = res.warning.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(sanitize_user_text(warn));
        }
        return Ok(UiSlashExecResult {
            output: parts.join("\n"),
            handled: true,
            error: None,
            directive_type: res.directive_type,
            display: res.display,
        });
    }

    let mut parts = Vec::new();
    if let Some(out) = res.output.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(sanitize_user_text(out));
    }
    if let Some(notice) = res.notice.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(sanitize_user_text(notice));
    }
    if let Some(warn) = res.warning.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(sanitize_user_text(warn));
    }
    Ok(UiSlashExecResult {
        output: parts.join("\n"),
        handled: true,
        error: None,
        directive_type: res.directive_type,
        display: res.display,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttachmentCategory {
    Image,
    Pdf,
    Media,
    Text,
    Unsupported,
}

fn classify_attachment_kind(filename: &str, mime: &str) -> AttachmentCategory {
    let lower_mime = mime.trim().to_ascii_lowercase();
    let ext = filename
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase());
    if lower_mime.starts_with("image/")
        || matches!(
            ext.as_deref(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp")
        )
    {
        return AttachmentCategory::Image;
    }
    if lower_mime == "application/pdf" || ext.as_deref() == Some("pdf") {
        return AttachmentCategory::Pdf;
    }
    if lower_mime.starts_with("audio/")
        || lower_mime.starts_with("video/")
        || infer_media_ext_and_mime(filename).is_some()
    {
        return AttachmentCategory::Media;
    }
    if lower_mime.starts_with("text/")
        || matches!(
            lower_mime.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/typescript"
                | "application/x-yaml"
                | "application/yaml"
                | "application/toml"
        )
        || matches!(
            ext.as_deref(),
            Some(
                "txt"
                    | "md"
                    | "markdown"
                    | "rs"
                    | "ts"
                    | "tsx"
                    | "js"
                    | "jsx"
                    | "mjs"
                    | "cjs"
                    | "py"
                    | "json"
                    | "toml"
                    | "yaml"
                    | "yml"
                    | "css"
                    | "scss"
                    | "html"
                    | "xml"
                    | "sql"
                    | "sh"
                    | "ps1"
                    | "csv"
                    | "log"
                    | "ini"
                    | "cfg"
                    | "go"
                    | "java"
                    | "c"
                    | "cpp"
                    | "h"
                    | "hpp"
            )
        )
    {
        return AttachmentCategory::Text;
    }
    AttachmentCategory::Unsupported
}

fn build_text_preview(text: &str) -> String {
    const MAX_PREVIEW_CHARS: usize = 4000;
    let mut out: String = text.chars().take(MAX_PREVIEW_CHARS).collect();
    if text.chars().count() > MAX_PREVIEW_CHARS {
        out.push_str("\n…（内容已截断预览）");
    }
    out
}

#[tauri::command]
pub(super) async fn hermes_attach_bytes(
    window: WebviewWindow,
    session_id: Option<String>,
    filename: String,
    mime: String,
    content_base64: String,
    profile: Option<String>,
) -> Result<AttachBytesResult> {
    require_hermes_caller(&window)?;
    let (client, conn_profile) = window.state::<HermesHost>().require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let prof = profile_opt(target);
    let clean_name = sanitize_attachment_filename(&filename);
    let effective_sid = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| client.active_session_id());

    match classify_attachment_kind(&clean_name, &mime) {
        AttachmentCategory::Image => {
            let sid = effective_sid.ok_or_else(|| failure("请先打开对话会话后再添加图片附件。"))?;
            client
                .attach_image_bytes(&sid, Some(&clean_name), &content_base64, prof)
                .await
                .map_err(|e| map_hermes_error(&e))
        }
        AttachmentCategory::Pdf => {
            let sid =
                effective_sid.ok_or_else(|| failure("请先打开对话会话后再添加 PDF 附件。"))?;
            client
                .attach_pdf_bytes(&sid, Some(&clean_name), &content_base64, prof)
                .await
                .map_err(|e| map_hermes_error(&e))
        }
        AttachmentCategory::Media => {
            let sid =
                effective_sid.ok_or_else(|| failure("请先打开对话会话后再添加音视频附件。"))?;
            client
                .attach_media_bytes(&sid, Some(&clean_name), Some(&mime), &content_base64, prof)
                .await
                .map_err(|e| map_hermes_error(&e))
        }
        AttachmentCategory::Text => {
            let decoded = decode_base64_bounded(&content_base64, MAX_TEXT_ATTACH_BYTES)
                .map_err(|e| map_hermes_error(&e))?;
            let text = std::str::from_utf8(&decoded)
                .map_err(|_| failure("该文本文件不是有效的 UTF-8 编码，无法读取。"))?;
            let preview = build_text_preview(text);
            let effective_mime = if mime.trim().is_empty() {
                "text/plain"
            } else {
                mime.trim()
            };
            if let Some(sid) = effective_sid.as_deref() {
                let compact_b64: String = strip_base64_data_url_prefix(&content_base64)
                    .chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect();
                match client
                    .attach_file_bytes(
                        sid,
                        &clean_name,
                        effective_mime,
                        &compact_b64,
                        decoded.len(),
                        prof,
                    )
                    .await
                {
                    Ok(mut staged) => {
                        // Text/code files ride prompt text via `@file:` ref (never canonical
                        // `prompt.submit.attachments`, which only admits image/audio/video).
                        staged.path = None;
                        staged.text_preview = Some(preview);
                        return Ok(staged);
                    }
                    Err(HermesError::Rpc(ref rpc)) if is_text_attach_fallback_error(rpc) => {}
                    Err(err) => return Err(map_hermes_error(&err)),
                }
            }
            let inline_message = format_inline_text_attachment(&clean_name, &preview);
            Ok(AttachBytesResult {
                attached: true,
                path: None,
                mime: Some(effective_mime.to_owned()),
                name: Some(clean_name),
                bytes: Some(decoded.len()),
                message: Some(inline_message),
                kind: Some("file".into()),
                ref_text: None,
                text_preview: Some(preview),
                pages: None,
            })
        }
        AttachmentCategory::Unsupported => Err(failure(
            "暂不支持上传该类型的文件，支持图片、PDF、音视频及常见文本/代码文件。",
        )),
    }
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
        .map_err(|e| map_hermes_error(&e))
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
        .map_err(|e| map_hermes_error(&e))?;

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

fn is_text_attach_fallback_error(rpc: &pet_hermes::RpcError) -> bool {
    rpc.is_method_not_found()
        || rpc.reason() == Some("not_found")
        || (rpc.code == 4001
            && rpc
                .message
                .to_ascii_lowercase()
                .contains("session not found"))
}

fn format_inline_text_attachment(name: &str, preview: &str) -> String {
    format!("[附件文本: {name}]\n{preview}")
}

fn apply_ptt_record_started(inner: &mut InnerState, status: VoiceRecordStatus) {
    inner.hermes_voice_primed = true;
    // CRITICAL: Single-shot PTT priming must NEVER flip continuous Voice Chat UI on.
    inner.voice_state.voice_mode_enabled = inner.continuous_voice_chat;
    if status == VoiceRecordStatus::Recording {
        inner.voice_state.recording = true;
        inner.voice_state.available = true;
        inner.voice_state.error = None;
    } else if status == VoiceRecordStatus::Busy {
        inner.voice_state.recording = false;
        inner.voice_state.error = Some("麦克风正被其他功能占用，请稍后重试。".into());
    }
}

fn apply_voice_disclosure_state(
    inner: &mut InnerState,
    available: bool,
    hermes_voice_on: bool,
    remote: bool,
    provider_label: Option<String>,
    fee_notice: Option<String>,
    details: Option<String>,
) {
    inner.hermes_voice_primed = hermes_voice_on;
    if !hermes_voice_on {
        inner.continuous_voice_chat = false;
    }
    inner.voice_state.available = available;
    inner.voice_state.voice_mode_enabled = inner.continuous_voice_chat && hermes_voice_on;
    inner.voice_state.remote = remote;
    inner.voice_state.provider_label = provider_label;
    inner.voice_state.fee_notice = fee_notice;
    inner.voice_state.details = details;
    if available {
        inner.voice_state.error = None;
    }
}

async fn enable_hermes_voice_mode(
    client: &HermesClient,
    session_id: Option<&str>,
    profile: Option<&str>,
) -> std::result::Result<bool, HermesError> {
    let mut enabled = false;
    match client.voice_toggle(VoiceToggleAction::On, profile).await {
        Ok(res) => enabled = res.enabled,
        Err(HermesError::Rpc(ref rpc)) if rpc.is_method_not_found() => {}
        Err(err) => return Err(err),
    }
    // Canonical session-authority gateways gate `voice.record(start, session_id)` on the
    // per-session `/voice` mode (`gateway/session_config.py:local_voice_enabled`).
    if client.is_session_authority() {
        if let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) {
            if client.exec_slash("/voice on", sid, profile).await.is_ok() {
                enabled = true;
            }
        }
    }
    Ok(enabled)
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
    let prof = profile_opt(target);
    let effective_sid = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| client.active_session_id());

    let already_primed = host.state.lock().await.hermes_voice_primed;
    if !already_primed
        && enable_hermes_voice_mode(&client, effective_sid.as_deref(), prof)
            .await
            .is_ok()
    {
        host.state.lock().await.hermes_voice_primed = true;
    }

    let first_attempt = client
        .voice_record(VoiceRecordAction::Start, effective_sid.as_deref(), prof)
        .await;

    let final_result = match first_attempt {
        Err(HermesError::Rpc(ref rpc)) if rpc.code == 4015 => {
            enable_hermes_voice_mode(&client, effective_sid.as_deref(), prof)
                .await
                .map_err(|e| map_hermes_error(&e))?;
            host.state.lock().await.hermes_voice_primed = true;
            client
                .voice_record(VoiceRecordAction::Start, effective_sid.as_deref(), prof)
                .await
        }
        other => other,
    };

    match final_result {
        Ok(res) => {
            let voice = {
                let mut inner = host.state.lock().await;
                apply_ptt_record_started(&mut inner, res.status);
                inner.voice_state.clone()
            };
            emit_hermes_event(
                window.app_handle(),
                &json!({ "type": "voice_state", "voice": voice }),
            );
            Ok(res)
        }
        Err(err) => {
            let msg = format_hermes_error_zh(&err);
            let voice = {
                let mut inner = host.state.lock().await;
                inner.voice_state.recording = false;
                inner.voice_state.error = Some(msg);
                inner.voice_state.clone()
            };
            emit_hermes_event(
                window.app_handle(),
                &json!({ "type": "voice_state", "voice": voice }),
            );
            Err(map_hermes_error(&err))
        }
    }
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
    let effective_sid = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| client.active_session_id());
    let res = client
        .voice_record(
            VoiceRecordAction::Stop,
            effective_sid.as_deref(),
            profile_opt(target),
        )
        .await
        .map_err(|e| map_hermes_error(&e))?;
    let voice = {
        let mut inner = host.state.lock().await;
        inner.voice_state.recording = false;
        inner.voice_state.partial.clear();
        inner.voice_state.level = 0.0;
        inner.voice_state.clone()
    };
    emit_hermes_event(
        window.app_handle(),
        &json!({ "type": "voice_state", "voice": voice }),
    );
    Ok(res)
}

#[tauri::command]
pub(super) async fn hermes_voice_mode_toggle(
    window: WebviewWindow,
    enabled: bool,
    session_id: Option<String>,
    profile: Option<String>,
) -> Result<UiHermesVoiceState> {
    require_hermes_caller(&window)?;
    let host = window.state::<HermesHost>();
    let (client, conn_profile) = host.require_client().await?;
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let prof = profile_opt(target);
    let effective_sid = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| client.active_session_id());

    if enabled {
        host.voice_cancelled.store(false, Ordering::Release);
        let toggled = enable_hermes_voice_mode(&client, effective_sid.as_deref(), prof)
            .await
            .map_err(|e| map_hermes_error(&e))?;
        let probe = client
            .voice_toggle(VoiceToggleAction::Status, prof)
            .await
            .ok();
        let start_res = match client
            .voice_record(VoiceRecordAction::Start, effective_sid.as_deref(), prof)
            .await
        {
            Err(HermesError::Rpc(ref rpc)) if rpc.code == 4015 => {
                if let Some(sid) = effective_sid.as_deref() {
                    let _ = client.exec_slash("/voice on", sid, prof).await;
                }
                client
                    .voice_record(VoiceRecordAction::Start, effective_sid.as_deref(), prof)
                    .await
            }
            other => other,
        };

        let voice = {
            let mut inner = host.state.lock().await;
            let voice_on = toggled || probe.as_ref().is_some_and(|p| p.enabled);
            inner.hermes_voice_primed = voice_on;
            inner.continuous_voice_chat = voice_on;
            inner.voice_state.voice_mode_enabled = voice_on;
            if let Some(ref p) = probe {
                if let Some(avail) = p.available.or(p.audio_available) {
                    inner.voice_state.available = avail;
                }
                inner.voice_state.details = p
                    .details
                    .as_deref()
                    .map(sanitize_user_text)
                    .filter(|s| !s.trim().is_empty());
            }
            match start_res {
                Ok(r) if r.status == VoiceRecordStatus::Recording => {
                    inner.voice_state.recording = true;
                    inner.voice_state.available = true;
                    inner.voice_state.error = None;
                }
                Ok(r) if r.status == VoiceRecordStatus::Busy => {
                    inner.voice_state.recording = false;
                    inner.voice_state.error = Some("麦克风正被其他功能占用，请稍后重试。".into());
                }
                Ok(_) => {
                    inner.voice_state.recording = false;
                    inner.voice_state.error = None;
                }
                Err(err) => {
                    inner.voice_state.recording = false;
                    inner.voice_state.error = Some(format_hermes_error_zh(&err));
                }
            }
            inner.voice_state.clone()
        };
        emit_hermes_event(
            window.app_handle(),
            &json!({ "type": "voice_state", "voice": voice }),
        );
        Ok(voice)
    } else {
        host.voice_cancelled.store(true, Ordering::Release);
        let _ = client
            .voice_record(VoiceRecordAction::Stop, effective_sid.as_deref(), prof)
            .await;
        let _ = client.voice_tts("", true, prof).await;
        if client.is_session_authority() {
            if let Some(sid) = effective_sid.as_deref() {
                let _ = client.exec_slash("/voice off", sid, prof).await;
            }
        }
        match client.voice_toggle(VoiceToggleAction::Off, prof).await {
            Ok(_) => {}
            Err(HermesError::Rpc(ref rpc)) if rpc.is_method_not_found() => {}
            Err(err) => return Err(map_hermes_error(&err)),
        }
        let voice = {
            let mut inner = host.state.lock().await;
            inner.continuous_voice_chat = false;
            inner.hermes_voice_primed = false;
            inner.voice_state.voice_mode_enabled = false;
            inner.voice_state.recording = false;
            inner.voice_state.speaking = false;
            inner.voice_state.partial.clear();
            inner.voice_state.level = 0.0;
            inner.voice_state.error = None;
            inner.voice_state.clone()
        };
        emit_hermes_event(
            window.app_handle(),
            &json!({ "type": "voice_state", "voice": voice }),
        );
        Ok(voice)
    }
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
        .map_err(|e| map_hermes_error(&e))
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
            voice_mode_enabled: false,
            ..UiHermesVoiceState::default()
        });
    };
    let target = profile
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&conn_profile);
    let prof = profile_opt(target);

    // ALWAYS perform a fresh `voice.toggle(Status)` probe so a previously unplugged mic
    // recovers immediately without sticking on stale `available = false`.
    let toggle = client
        .voice_toggle(VoiceToggleAction::Status, prof)
        .await
        .ok();
    let disclosure = client.inspect_voice_disclosure(prof).await.ok();

    let session_voice_on = if client.is_session_authority() {
        if let Some(sid) = client.active_session_id() {
            client
                .config_get("voice", prof, Some(&sid))
                .await
                .ok()
                .and_then(|c| c.value.and_then(|v| v.as_str().map(|s| s != "off")))
        } else {
            None
        }
    } else {
        None
    };

    let available = toggle
        .as_ref()
        .and_then(|t| t.available.or(t.audio_available))
        .unwrap_or(true);
    let hermes_voice_on =
        session_voice_on.unwrap_or_else(|| toggle.as_ref().is_some_and(|t| t.enabled));
    let details = toggle
        .as_ref()
        .and_then(|t| t.details.as_deref())
        .map(sanitize_user_text)
        .filter(|s| !s.trim().is_empty());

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
    apply_voice_disclosure_state(
        &mut inner,
        available,
        hermes_voice_on,
        remote,
        provider_label,
        fee_notice,
        details,
    );
    Ok(inner.voice_state.clone())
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

    #[test]
    fn maps_hermes_rpc_errors_to_clear_sanitized_chinese() {
        let invalid = HermesError::Rpc(pet_hermes::RpcError {
            code: 4001,
            message: "invalid_params".into(),
            data: Some(json!({ "reason": "invalid_params" })),
        });
        assert!(format_hermes_error_zh(&invalid).contains("请求参数无效"));

        let voice_off = HermesError::Rpc(pet_hermes::RpcError {
            code: 4015,
            message: "voice mode is off — enable with /voice on".into(),
            data: None,
        });
        let voice_msg = format_hermes_error_zh(&voice_off);
        assert!(voice_msg.contains("语音模式"));
        assert!(!voice_msg.contains("麦克风不可用"));

        let not_found = HermesError::Rpc(pet_hermes::RpcError {
            code: 4001,
            message: "not_found".into(),
            data: Some(json!({ "reason": "not_found" })),
        });
        assert!(format_hermes_error_zh(&not_found).contains("不存在"));

        let busy = HermesError::Rpc(pet_hermes::RpcError {
            code: 4001,
            message: "session_busy".into(),
            data: Some(json!({ "reason": "session_busy" })),
        });
        assert!(format_hermes_error_zh(&busy).contains("正在回复"));

        let mismatch = HermesError::Rpc(pet_hermes::RpcError {
            code: 4001,
            message: "profile_mismatch".into(),
            data: Some(json!({ "reason": "profile_mismatch" })),
        });
        assert!(format_hermes_error_zh(&mismatch).contains("已切换"));

        let timeout = HermesError::RpcTimeout {
            method: "prompt.submit".into(),
            timeout_ms: 30_000,
        };
        assert!(format_hermes_error_zh(&timeout).contains("超时"));

        let disconnected = HermesError::Disconnected("ws dropped".into());
        assert!(format_hermes_error_zh(&disconnected).contains("断开"));

        let leaky = HermesError::Rpc(pet_hermes::RpcError {
            code: 5099,
            message:
                "failed at (C:\\Users\\alice\\secret.txt) path=/home/alice/x \"hermes-gateway-ticket.abc123\""
                    .into(),
            data: None,
        });
        let safe = format_hermes_error_zh(&leaky);
        assert!(!safe.contains("alice"));
        assert!(!safe.contains("abc123"));
        assert!(!safe.contains("hermes-gateway-ticket."));
    }

    #[test]
    fn maps_profile_row_display_name_from_ui_meta_and_slug() {
        let row_meta = ProfileRow {
            name: "u76ae-u5361-u4e18".into(),
            path: "/nonexistent/profile".into(),
            is_default: false,
            model: None,
            provider: None,
            description: String::new(),
            display_name: "u76ae-u5361-u4e18".into(),
            display_name_from_machine: false,
            skill_count: 1,
            previous_names: Vec::new(),
            last_session: None,
            canonical_session: None,
            has_avatar: false,
            ui_meta: Some(json!({ "hermes-bots": { "title": "十万伏特皮卡丘" } })),
        };
        assert_eq!(map_profile_row(row_meta).display_name, "十万伏特皮卡丘");

        let row_slug = ProfileRow {
            name: "u76ae-u5361-u4e18".into(),
            path: "/nonexistent/profile".into(),
            is_default: false,
            model: None,
            provider: None,
            description: String::new(),
            display_name: String::new(),
            display_name_from_machine: false,
            skill_count: 0,
            previous_names: Vec::new(),
            last_session: None,
            canonical_session: None,
            has_avatar: false,
            ui_meta: None,
        };
        assert_eq!(map_profile_row(row_slug).display_name, "皮卡丘");
    }

    #[test]
    fn classifies_attachments_cleanly() {
        assert_eq!(
            classify_attachment_kind("shot.png", "image/png"),
            AttachmentCategory::Image
        );
        assert_eq!(
            classify_attachment_kind("spec.pdf", "application/pdf"),
            AttachmentCategory::Pdf
        );
        assert_eq!(
            classify_attachment_kind("clip.mp3", "audio/mpeg"),
            AttachmentCategory::Media
        );
        assert_eq!(
            classify_attachment_kind("main.rs", "text/plain"),
            AttachmentCategory::Text
        );
        assert_eq!(
            classify_attachment_kind("payload.exe", "application/octet-stream"),
            AttachmentCategory::Unsupported
        );
    }

    #[test]
    fn spotlight_pinned_defaults_false_and_toggles_cleanly() {
        let host = HermesHost::new();
        assert!(!host.is_spotlight_pinned());
        host.spotlight_pinned.store(true, Ordering::Release);
        assert!(host.is_spotlight_pinned());
        host.spotlight_pinned.store(false, Ordering::Release);
        assert!(!host.is_spotlight_pinned());
    }

    #[test]
    fn ptt_priming_never_activates_continuous_voice_chat_banner() {
        let mut inner = InnerState::default();
        assert!(!inner.continuous_voice_chat);
        assert!(!inner.voice_state.voice_mode_enabled);

        // Single-shot PTT primes Hermes `/voice on` but keeps `voice_mode_enabled == false`.
        apply_ptt_record_started(&mut inner, VoiceRecordStatus::Recording);
        assert!(inner.hermes_voice_primed);
        assert!(!inner.continuous_voice_chat);
        assert!(!inner.voice_state.voice_mode_enabled);
        assert!(inner.voice_state.recording);

        // Fresh disclosure seeing Hermes `/voice on` still keeps `voice_mode_enabled == false`
        // unless `continuous_voice_chat` was explicitly toggled on.
        apply_voice_disclosure_state(
            &mut inner,
            true,
            true,
            false,
            None,
            None,
            Some("ready".into()),
        );
        assert!(!inner.voice_state.voice_mode_enabled);
        assert!(inner.hermes_voice_primed);

        // Explicit continuous voice chat toggle ON lights up `voice_mode_enabled == true`.
        inner.continuous_voice_chat = true;
        apply_voice_disclosure_state(&mut inner, true, true, false, None, None, None);
        assert!(inner.voice_state.voice_mode_enabled);

        // External `/voice off` turns continuous mode off cleanly on next probe.
        apply_voice_disclosure_state(&mut inner, true, false, false, None, None, None);
        assert!(!inner.continuous_voice_chat);
        assert!(!inner.voice_state.voice_mode_enabled);
    }

    #[test]
    fn maps_legacy_4001_session_not_found_and_pdf_fallback_cleanly() {
        let legacy_miss = pet_hermes::RpcError {
            code: 4001,
            message: "session not found".into(),
            data: None,
        };
        assert!(is_text_attach_fallback_error(&legacy_miss));
        let msg = format_hermes_error_zh(&HermesError::Rpc(legacy_miss));
        assert!(msg.contains("目标会话不存在"));
        assert!(!msg.contains("session not found"));

        let pdf_unsupported = HermesError::Rpc(pet_hermes::RpcError {
            code: 5028,
            message: "pdf_attach_canonical_unsupported".into(),
            data: Some(json!({ "reason": "pdf_attach_canonical_unsupported" })),
        });
        assert!(format_hermes_error_zh(&pdf_unsupported).contains("暂不支持直接上传 PDF"));

        let inline = format_inline_text_attachment("notes.md", "hello world");
        assert!(inline.contains("notes.md") && inline.contains("hello world"));
    }
}
