//! Client state machine, typed `HermesEvent` broadcast stream, replay watermarks,
//! ephemeral session lifecycle tracking, and background/unread completion state.

use crate::protocol::{
    ApprovalRequestPayload, ClarifyRequestPayload, PersistedTurn, SecretRequestPayload,
    SudoRequestPayload, TurnStatus, UsageSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Maximum number of per-session replay watermarks retained (mirrors `MAX_HELLO_SESSIONS = 256`).
pub const MAX_REPLAY_CURSORS: usize = 256;
/// Maximum preview length in Unicode scalar values for `MessageComplete.preview`.
pub const MESSAGE_PREVIEW_CHARS: usize = 160;

/// Connection lifecycle states emitted via [`HermesEvent::ConnectionChanged`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected {
        session_authority: bool,
        replay_epoch: Option<String>,
    },
    Reconnecting {
        attempt: u32,
        next_retry_ms: u64,
        reason: String,
    },
    Error {
        message: String,
    },
}

/// Structured payload of an open Hermes server→client request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerRequestKind {
    Approval(Box<ApprovalRequestPayload>),
    Clarify(ClarifyRequestPayload),
    Sudo(SudoRequestPayload),
    Secret(SecretRequestPayload),
}

/// An unanswered server→client request awaiting user input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingServerRequest {
    pub request_id: String,
    pub session_id: String,
    pub kind: ServerRequestKind,
    pub raw_params: Value,
}

/// Clean typed event stream emitted over `HermesClient`'s broadcast channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HermesEvent {
    ConnectionChanged {
        state: ConnectionState,
    },
    GatewayReady {
        replay_epoch: Option<String>,
        session_authority: bool,
        resumed_handshake: bool,
        heartbeat: bool,
        skin_etag: Option<String>,
    },
    MessageStart {
        session_id: String,
        turn_id: Option<String>,
        display_kind: Option<String>,
        display_text: Option<String>,
        replayed: bool,
    },
    MessageDelta {
        session_id: String,
        text: Option<String>,
        rendered: Option<String>,
        turn_id: Option<String>,
        segment: Option<u64>,
        offset: Option<u64>,
        replayed: bool,
    },
    MessageInterim {
        session_id: String,
        text: String,
        already_streamed: bool,
        turn_id: Option<String>,
        segment: Option<u64>,
        replayed: bool,
    },
    MessageComplete {
        session_id: String,
        text: String,
        status: TurnStatus,
        background: bool,
        unread: bool,
        preview: String,
        usage: Option<UsageSnapshot>,
        error: Option<String>,
        warning: Option<String>,
        paused: bool,
        persisted_turn: Option<PersistedTurn>,
        replayed: bool,
    },
    ToolStart {
        session_id: String,
        tool_id: String,
        name: String,
        context: Option<String>,
        args: Option<Value>,
        preview: Option<String>,
        replayed: bool,
    },
    ToolProgress {
        session_id: String,
        tool_id: String,
        name: String,
        progress: f64,
        total: Option<f64>,
        percent: Option<u32>,
        message: Option<String>,
        replayed: bool,
    },
    ToolComplete {
        session_id: String,
        tool_id: String,
        name: String,
        duration_s: Option<f64>,
        summary: Option<String>,
        result: Option<Value>,
        inline_diff: Option<String>,
        replayed: bool,
    },
    SessionTitleUpdated {
        session_id: String,
        title: String,
        replayed: bool,
    },
    SessionUsage {
        session_id: String,
        usage: UsageSnapshot,
        replayed: bool,
    },
    SessionReplayGap {
        session_id: String,
        replay_epoch: Option<String>,
        latest_seq: Option<u64>,
    },
    ServerRequestOpened {
        request: PendingServerRequest,
        replayed: bool,
    },
    ServerRequestCancelled {
        request_id: String,
        method: String,
        reason: String,
        session_id: Option<String>,
    },
    VoiceStatus {
        session_id: Option<String>,
        state: String,
    },
    VoicePartial {
        session_id: Option<String>,
        text: String,
    },
    VoiceTranscript {
        session_id: Option<String>,
        text: Option<String>,
        stop_phrase: bool,
        typed: bool,
        no_speech_limit: bool,
    },
    VoiceInterrupted {
        session_id: Option<String>,
    },
    SessionError {
        session_id: Option<String>,
        message: String,
        code: Option<String>,
    },
}

/// Summary of a completed background turn waiting to be read by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCompletion {
    pub session_id: String,
    pub preview: String,
    pub status: TurnStatus,
}

/// Tracked metadata for an ephemeral session that must be auto-deleted on switch/close/disconnect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EphemeralSessionEntry {
    pub session_id: String,
    pub stored_session_id: String,
    pub profile: Option<String>,
}

/// Per-session canonical authority fences (`revision` & `execution_generation`).
#[derive(Debug, Clone, Default)]
pub struct CanonicalSessionFences {
    pub revision: Option<u64>,
    pub execution_generation: Option<u64>,
}

/// Shared client state protected by a `Mutex` inside `HermesClient`.
#[derive(Debug, Default)]
pub struct ClientState {
    pub connection_state: ConnectionStateHolder,
    pub session_authority: bool,
    pub heartbeat_enabled: bool,
    pub reply_surface: bool,
    pub server_request_methods: Vec<String>,
    pub replay_epoch: Option<String>,
    pub active_session_id: Option<String>,
    /// True when the host UI is hidden/unfocused so completions count as background/unread.
    pub ui_backgrounded: bool,
    /// Ordered LRU cursor tracking for per-session replay watermarks (bounded to 256).
    watermarks: BTreeMap<String, u64>,
    watermark_order: VecDeque<String>,
    session_epochs: BTreeMap<String, String>,
    session_profiles: BTreeMap<String, String>,
    /// Canonical revision + execution_generation per session.
    pub canonical_fences: HashMap<String, CanonicalSessionFences>,
    /// Accumulated streaming text for in-flight turns (fallback preview if `message.complete` reuses text).
    pub streaming_buffers: HashMap<String, String>,
    /// Sessions with active in-flight turns.
    pub running_sessions: HashSet<String>,
    /// Open server→client requests keyed by `request_id`.
    pub open_requests: BTreeMap<String, PendingServerRequest>,
    /// Background completions not yet acknowledged as read.
    pub unread: BTreeMap<String, UnreadCompletion>,
    /// Ephemeral sessions created with `ephemeral: true` pending automatic `session.delete`.
    pub ephemeral_sessions: BTreeMap<String, EphemeralSessionEntry>,
}

#[derive(Debug, Clone)]
pub struct ConnectionStateHolder(pub ConnectionState);

impl Default for ConnectionStateHolder {
    fn default() -> Self {
        Self(ConnectionState::Disconnected)
    }
}

impl ClientState {
    /// Adopt the server process replay epoch. If it changed from a previously adopted epoch,
    /// clear watermarks for sessions that don't have their own per-session epoch.
    pub fn adopt_process_epoch(&mut self, epoch: &str) -> bool {
        if epoch.is_empty() {
            return false;
        }
        if self.replay_epoch.as_deref() == Some(epoch) {
            return false;
        }
        let changed = self.replay_epoch.is_some();
        self.replay_epoch = Some(epoch.to_string());
        if changed {
            let to_remove: Vec<String> = self
                .watermarks
                .keys()
                .filter(|sid| !self.session_epochs.contains_key(*sid))
                .cloned()
                .collect();
            for sid in to_remove {
                self.remove_watermark(&sid);
            }
        }
        changed
    }

    /// Adopt a per-session replay epoch. Returns `true` if the epoch changed from an earlier value.
    pub fn adopt_session_epoch(&mut self, session_id: &str, epoch: &str) -> bool {
        if epoch.is_empty() {
            return false;
        }
        let changed = self
            .session_epochs
            .get(session_id)
            .is_some_and(|prev| prev != epoch);
        if changed {
            self.remove_watermark(session_id);
        }
        self.session_epochs
            .insert(session_id.to_string(), epoch.to_string());
        changed
    }

    /// Record the owning profile for a session so `client.hello` sends `session_profiles`.
    pub fn set_session_profile(&mut self, session_id: &str, profile: Option<&str>) {
        if let Some(p) = profile.filter(|s| !s.is_empty() && *s != "default") {
            self.session_profiles
                .insert(session_id.to_string(), p.to_string());
        }
    }

    /// Advance a session's watermark if `seq` is strictly greater than previously seen.
    /// Returns `(advanced, evicted)` where `evicted` contains any cursor dropped over `MAX_REPLAY_CURSORS`.
    pub fn advance_watermark(
        &mut self,
        session_id: &str,
        seq: u64,
    ) -> (bool, Option<(String, Option<String>, u64)>) {
        let prev = self.watermarks.get(session_id).copied().unwrap_or(0);
        if seq <= prev {
            return (false, None);
        }
        self.watermarks.insert(session_id.to_string(), seq);
        self.watermark_order.retain(|s| s != session_id);
        self.watermark_order.push_back(session_id.to_string());

        let mut evicted = None;
        while self.watermarks.len() > MAX_REPLAY_CURSORS {
            if let Some(oldest) = self.watermark_order.pop_front() {
                if let Some(latest_seq) = self.watermarks.remove(&oldest) {
                    let ep = self.session_epochs.remove(&oldest);
                    self.session_profiles.remove(&oldest);
                    evicted = Some((oldest, ep, latest_seq));
                }
            } else {
                break;
            }
        }
        (true, evicted)
    }

    /// Remove a session's watermark & epoch (e.g., on `not_found`, `snapshot_required`, or delete).
    pub fn remove_watermark(&mut self, session_id: &str) {
        self.watermarks.remove(session_id);
        self.watermark_order.retain(|s| s != session_id);
        self.session_epochs.remove(session_id);
        self.session_profiles.remove(session_id);
    }

    /// Current last-seen seq for `session_id`, if any.
    pub fn watermark(&self, session_id: &str) -> Option<u64> {
        self.watermarks.get(session_id).copied()
    }

    /// Snapshot `(watermarks, session_epochs, session_profiles)` for `client.hello`.
    pub fn hello_replay_maps(
        &self,
    ) -> (
        BTreeMap<String, u64>,
        BTreeMap<String, String>,
        BTreeMap<String, String>,
    ) {
        let watermarks = self.watermarks.clone();
        let epochs: BTreeMap<String, String> = self
            .session_epochs
            .iter()
            .filter(|(sid, _)| watermarks.contains_key(*sid))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let profiles: BTreeMap<String, String> = self
            .session_profiles
            .iter()
            .filter(|(sid, _)| watermarks.contains_key(*sid))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        (watermarks, epochs, profiles)
    }

    /// Snapshot of current watermarks (for diagnostics & tests).
    pub fn watermarks_snapshot(&self) -> BTreeMap<String, u64> {
        self.watermarks.clone()
    }

    /// Update canonical fences monotonically for `session_id`.
    pub fn update_fences(
        &mut self,
        session_id: &str,
        revision: Option<u64>,
        execution_generation: Option<u64>,
    ) {
        let entry = self
            .canonical_fences
            .entry(session_id.to_string())
            .or_default();
        if let Some(rev) = revision {
            if entry.revision.is_none_or(|cur| rev >= cur) {
                entry.revision = Some(rev);
            }
        }
        if let Some(generation) = execution_generation {
            if entry
                .execution_generation
                .is_none_or(|cur| generation >= cur)
            {
                entry.execution_generation = Some(generation);
            }
        }
    }

    /// Register an ephemeral session for automatic deletion on switch/close/disconnect.
    pub fn track_ephemeral(&mut self, entry: EphemeralSessionEntry) {
        self.ephemeral_sessions
            .insert(entry.session_id.clone(), entry);
    }

    /// Remove and return a tracked ephemeral session if present.
    pub fn untrack_ephemeral(&mut self, session_id: &str) -> Option<EphemeralSessionEntry> {
        if let Some(entry) = self.ephemeral_sessions.remove(session_id) {
            return Some(entry);
        }
        let key = self
            .ephemeral_sessions
            .iter()
            .find(|(_, v)| v.stored_session_id == session_id)
            .map(|(k, _)| k.clone());
        key.and_then(|k| self.ephemeral_sessions.remove(&k))
    }

    /// Take all tracked ephemeral sessions (used on disconnect cleanup).
    pub fn take_all_ephemeral(&mut self) -> Vec<EphemeralSessionEntry> {
        let entries: Vec<_> = self.ephemeral_sessions.values().cloned().collect();
        self.ephemeral_sessions.clear();
        entries
    }

    /// True if a completion for `session_id` happened in the background (non-active session or UI hidden).
    pub fn is_background_completion(&self, session_id: &str) -> bool {
        if self.ui_backgrounded {
            return true;
        }
        match self.active_session_id.as_deref() {
            Some(active) => active != session_id,
            None => true,
        }
    }
}

/// Build a single-line, UTF-8 safe preview snippet (up to [`MESSAGE_PREVIEW_CHARS`]).
pub fn make_preview(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let preview: String = chars.by_ref().take(MESSAGE_PREVIEW_CHARS).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_truncates_utf8_safely() {
        let long = "皮卡丘".repeat(80);
        let preview = make_preview(&long);
        assert!(preview.ends_with('…'));
        assert_eq!(preview.chars().count(), MESSAGE_PREVIEW_CHARS + 1);
    }

    #[test]
    fn watermark_monotonic_and_bounded() {
        let mut st = ClientState::default();
        assert_eq!(st.advance_watermark("s1", 5), (true, None));
        assert_eq!(st.advance_watermark("s1", 3), (false, None));
        assert_eq!(st.advance_watermark("s1", 5), (false, None));
        assert_eq!(st.advance_watermark("s1", 9), (true, None));
        assert_eq!(st.watermark("s1"), Some(9));

        for i in 0..(MAX_REPLAY_CURSORS + 5) {
            st.advance_watermark(&format!("sess-{i}"), 1);
        }
        assert_eq!(st.watermarks_snapshot().len(), MAX_REPLAY_CURSORS);
    }
}
