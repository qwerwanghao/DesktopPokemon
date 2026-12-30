//! [V1-Must] Content-free presence estimates and local reminder verification.
//! The caller supplies the clock for both scripted and platform samples.

mod reminders;
pub use reminders::*;

use pet_core::PresenceState::{self, *};
use pet_platform::{PlatformAdapter, PlatformError, PresenceSignals};
use serde_json::{json, Value};

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME, pet_platform::CRATE_NAME];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresenceTransition {
    pub from: PresenceState,
    pub to: PresenceState,
    /// Close the previous session and open the next with the snapshot's evidence.
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PresenceSnapshot {
    pub state: PresenceState,
    pub confidence: f64,
    pub now_ms: i64,
    pub idle_ms: Option<u64>,
    pub focus_or_fullscreen_dnd: bool,
    pub evidence_json: Value,
    pub transition: Option<PresenceTransition>,
}

#[derive(Default)]
enum Recovery {
    #[default]
    Normal,
    WaitingForResume,
    GraceSince(i64),
}

pub struct PresenceEngine {
    state: PresenceState,
    pending: Option<PresenceState>,
    recovery: Recovery,
}

impl Default for PresenceEngine {
    fn default() -> Self {
        Self {
            state: Unknown,
            pending: None,
            recovery: Recovery::Normal,
        }
    }
}

impl PresenceEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> PresenceState {
        self.state
    }

    pub async fn sample_from(
        &mut self,
        adapter: &dyn PlatformAdapter,
        now_ms: i64,
    ) -> PresenceSnapshot {
        let sample = adapter.sample_presence().await;
        match sample {
            Ok(signals) => self.step(Ok(signals), now_ms),
            Err(error) => self.step(Err(&error), now_ms),
        }
    }

    pub fn step(
        &mut self,
        signals: Result<PresenceSignals, &PlatformError>,
        now_ms: i64,
    ) -> PresenceSnapshot {
        // Never serialize platform errors or copy the whole adapter payload.
        let signals = signals.ok();
        let sample = signals.as_ref();
        let idle_ms = sample.and_then(|s| s.idle_ms);
        let focus = sample
            .and_then(|s| s.fullscreen_or_presentation)
            .unwrap_or(false);
        let evidence_json = json!({
            "idle_ms": idle_ms,
            "audio_active": sample.and_then(|s| s.audio_active),
            "session_locked": sample.and_then(|s| s.session_locked),
            "display_off": sample.and_then(|s| s.display_off),
            "suspended": sample.and_then(|s| s.suspended),
            "focus_dnd": focus,
        });
        let candidate = sample.map_or(Unknown, |s| self.classify(s, now_ms));
        let from = self.state;
        let rising = matches!(
            (from, candidate),
            (Present, LikelyPresent | LikelyAway | Away)
                | (LikelyPresent, LikelyAway | Away)
                | (LikelyAway, Away)
        );
        if rising && self.pending != Some(candidate) {
            self.pending = Some(candidate);
        } else {
            self.pending = None;
            self.state = candidate;
        }
        PresenceSnapshot {
            state: self.state,
            confidence: match self.state {
                Present => 0.95,
                LikelyPresent => 0.70,
                LikelyAway => 0.68,
                Away => 0.84,
                Locked => 0.95,
                Suspended => 0.98,
                Unknown => 0.0,
            },
            now_ms,
            idle_ms,
            focus_or_fullscreen_dnd: focus,
            evidence_json,
            transition: (from != self.state).then_some(PresenceTransition {
                from,
                to: self.state,
                at_ms: now_ms,
            }),
        }
    }

    fn classify(&mut self, sample: &PresenceSignals, now_ms: i64) -> PresenceState {
        if sample.suspended == Some(true) || sample.session_locked == Some(true) {
            self.recovery = Recovery::WaitingForResume;
            return if sample.suspended == Some(true) {
                Suspended
            } else {
                Locked
            };
        }
        match self.recovery {
            Recovery::WaitingForResume => {
                self.recovery = Recovery::GraceSince(now_ms);
                return Unknown;
            }
            Recovery::GraceSince(start) if now_ms.saturating_sub(start) < 10_000 => return Unknown,
            _ => self.recovery = Recovery::Normal,
        }
        if sample.display_off == Some(true) {
            return Unknown;
        }
        match (sample.idle_ms, sample.audio_active) {
            (None, _) => Unknown,
            (Some(0..30_000), _) => Present,
            (Some(30_000..120_000), _) => LikelyPresent,
            (_, None) => Unknown,
            (Some(idle), Some(true)) if idle < 1_800_000 => LikelyPresent,
            (Some(idle), _) if idle < 300_000 => LikelyAway,
            _ => Away,
        }
    }
}
