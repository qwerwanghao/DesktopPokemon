use crate::PresenceSnapshot;
use pet_core::{
    PresenceState::{self, *},
    VerificationClass,
};
use serde_json::Value;

/// Only credit an interval if both ends indicate active sitting. A gap in
/// evidence interrupts an away streak without deleting accumulated work.
pub struct SittingTracker {
    reset_after_ms: u64,
    last: Option<(i64, PresenceState)>,
    sitting_ms: u64,
    away_ms: u64,
}

impl SittingTracker {
    pub fn new(reset_after_ms: u64) -> Self {
        Self {
            reset_after_ms,
            last: None,
            sitting_ms: 0,
            away_ms: 0,
        }
    }

    pub fn sitting_ms(&self) -> u64 {
        self.sitting_ms
    }

    pub fn observe(&mut self, sample: &PresenceSnapshot) -> u64 {
        let now = sample.now_ms;
        if let Some((last, previous)) = self.last {
            if now < last {
                return self.sitting_ms;
            }
            let elapsed = now.abs_diff(last);
            if matches!(sample.state, Present | LikelyPresent)
                && matches!(previous, Present | LikelyPresent)
            {
                self.sitting_ms = self.sitting_ms.saturating_add(elapsed);
            }
            if matches!(sample.state, Away | Locked) && matches!(previous, Away | Locked) {
                self.away_ms = self.away_ms.saturating_add(elapsed);
            } else {
                self.away_ms = 0;
            }
        }
        if matches!(sample.state, Away | Locked) && self.away_ms >= self.reset_after_ms {
            self.sitting_ms = 0;
        }
        self.last = Some((now, sample.state));
        self.sitting_ms
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RestEvent {
    CheatDetected {
        evidence: Value,
        reset_timer: bool,
    },
    InferredRestCompleted {
        class: VerificationClass,
        confidence: f64,
        needs_user_confirm: bool,
    },
    Settled {
        class: VerificationClass,
    },
}

/// Observe from the first sample onward. Gentle mode retains the original
/// deadline but cannot infer continuous rest after contradictory evidence.
pub struct RestObservationWindow {
    duration_ms: u64,
    reset_timer: bool,
    start: Option<i64>,
    previous: Option<(i64, PresenceState, Option<u64>)>,
    interrupted: bool,
    outcome: Option<VerificationClass>,
}

impl RestObservationWindow {
    pub fn new(duration_ms: u64, reset_timer: bool) -> Self {
        Self {
            duration_ms,
            reset_timer,
            start: None,
            previous: None,
            interrupted: false,
            outcome: None,
        }
    }

    pub fn outcome(&self) -> Option<VerificationClass> {
        self.outcome
    }

    pub fn observe(&mut self, sample: &PresenceSnapshot) -> Option<RestEvent> {
        let now = sample.now_ms;
        if self.outcome.is_some() || self.previous.is_some_and(|(last, ..)| now <= last) {
            return None;
        }
        let start = *self.start.get_or_insert(now);
        let elapsed = now.abs_diff(start);
        let previous = self.previous.replace((now, sample.state, sample.idle_ms));
        if self.interrupted && elapsed >= self.duration_ms {
            return self.settle(VerificationClass::Unverifiable);
        }

        if matches!(sample.state, Unknown | Suspended) {
            self.interrupted = true;
        } else if let Some((last_ms, last_state, last_idle)) = previous {
            // A single click keeps Present latched for ~30 seconds. Detect
            // its leading edge or fresh input, not every tick of that latch.
            let active = (sample.state == Present && last_state != Present)
                || sample.idle_ms.is_some_and(|idle| {
                    last_idle.is_some_and(|last| idle < last) || idle < now.abs_diff(last_ms)
                });
            if sample.state != Locked && active {
                if self.reset_timer {
                    self.start = Some(now);
                    self.interrupted = false;
                } else {
                    self.interrupted = true;
                    if elapsed >= self.duration_ms {
                        self.outcome = Some(VerificationClass::Unverifiable);
                    }
                }
                return Some(RestEvent::CheatDetected {
                    evidence: sample.evidence_json.clone(),
                    reset_timer: self.reset_timer,
                });
            }
        }

        if elapsed < self.duration_ms {
            return None;
        }
        if self.interrupted {
            return self.settle(VerificationClass::Unverifiable);
        }
        let class = VerificationClass::SystemInferred;
        self.outcome = Some(class);
        Some(RestEvent::InferredRestCompleted {
            class,
            confidence: sample.confidence.min(0.88),
            needs_user_confirm: true,
        })
    }

    pub fn confirm_by_user(&mut self) -> Option<RestEvent> {
        self.settle(VerificationClass::UserConfirmed)
    }

    pub fn skip(&mut self) -> Option<RestEvent> {
        self.settle(VerificationClass::Skipped)
    }

    fn settle(&mut self, class: VerificationClass) -> Option<RestEvent> {
        if !matches!(self.outcome, None | Some(VerificationClass::SystemInferred)) {
            return None;
        }
        self.outcome = Some(class);
        Some(RestEvent::Settled { class })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrinkReminderStatus {
    Confirmed,
    Skipped,
    Ignored,
    TimedOut,
    Unknown,
}

impl DrinkReminderStatus {
    pub fn class(self) -> VerificationClass {
        match self {
            Self::Confirmed => VerificationClass::UserConfirmed,
            Self::Skipped => VerificationClass::Skipped,
            Self::Ignored | Self::TimedOut | Self::Unknown => VerificationClass::Unverifiable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookAwayStatus {
    Confirmed,
    CountdownFinished,
    Skipped,
    Ignored,
    TimedOut,
    Unknown,
}

impl LookAwayStatus {
    pub fn class(self) -> VerificationClass {
        match self {
            Self::Confirmed => VerificationClass::UserConfirmed,
            Self::CountdownFinished => VerificationClass::CountdownCompleted,
            Self::Skipped => VerificationClass::Skipped,
            Self::Ignored | Self::TimedOut | Self::Unknown => VerificationClass::Unverifiable,
        }
    }
}
