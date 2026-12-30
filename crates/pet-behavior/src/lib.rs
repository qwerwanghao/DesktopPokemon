//! [V1-Must] Per-pet, synchronous local behavior. The only output of a tick
//! is rendering data. The host owns persistence, the clock and pet selection.

mod catalog;
mod state;
pub use catalog::BehaviorId;
pub use state::*;

use pet_core::PresenceState::{self, *};
use serde::{Deserialize, Serialize};

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");
pub const DOMAIN_DEPENDENCIES: &[&str] = &[pet_core::CRATE_NAME];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PetSpecies {
    Pikachu,
    Gengar,
    Custom(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FpsTier {
    PausedZero,
    LowSleep,
    Idle,
    Interactive,
}

#[derive(Clone, Copy, Debug)]
pub struct BehaviorContext {
    pub presence: PresenceState,
    pub confidence: f64,
    pub local_hour: u8,
    pub local_minute: u8,
    /// Consecutive day number in the caller's chosen time zone.
    pub day_bucket: u64,
    pub focus_or_fullscreen_dnd: bool,
    pub hidden: bool,
    pub reminder_active: bool,
    pub sitting_ms: u64,
    pub now_ms: i64,
}

impl BehaviorContext {
    fn quiet(&self) -> bool {
        self.focus_or_fullscreen_dnd || self.hidden
    }

    fn late_night(&self) -> bool {
        self.local_hour == 23 && self.local_minute >= 30
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BehaviorEvent {
    PetHead,
    DragStart,
    DragRelease,
    DoubleClick,
    ChatMessage,
    VoicePtt,
    ReminderConfirmed,
    ReminderSkipped,
    CheatCaught,
    PresenceChanged {
        from: PresenceState,
        to: PresenceState,
    },
    /// Flush the outgoing engine before selecting the next pet's own state.
    SwitchPet,
    Shutdown,
}

impl BehaviorEvent {
    fn reaction(self) -> Option<&'static str> {
        match self {
            Self::PetHead => Some("pet_head"),
            Self::DragStart => Some("drag_start"),
            Self::DragRelease => Some("drag_release"),
            Self::DoubleClick => Some("double_click"),
            Self::ChatMessage => Some("chat"),
            Self::VoicePtt => Some("listen"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BehaviorDirective {
    pub behavior_id: Option<BehaviorId>,
    pub animation_state: String,
    pub expression: Emotion,
    pub sfx_id: Option<String>,
    pub bubble_text: Option<String>,
    pub target_offset_x: Option<f32>,
    pub target_fps_tier: FpsTier,
}

impl BehaviorDirective {
    fn new(animation: &str, expression: Emotion, tier: FpsTier) -> Self {
        Self {
            behavior_id: None,
            animation_state: animation.into(),
            expression,
            sfx_id: None,
            bubble_text: None,
            target_offset_x: None,
            target_fps_tier: tier,
        }
    }
}

pub struct BehaviorEngine {
    species: PetSpecies,
    state: PetBehaviorState,
    rng: fastrand::Rng,
    last_known: PresenceState,
    sleeping: bool,
    started_ms: i64,
    last_persisted_ms: i64,
    flush_requested: bool,
}

impl BehaviorEngine {
    pub fn new(species: PetSpecies, now_ms: i64) -> Self {
        Self::with_seed(species, now_ms, fastrand::u64(..))
    }

    pub fn with_seed(species: PetSpecies, now_ms: i64, seed: u64) -> Self {
        Self::from_state(
            species,
            PetBehaviorState {
                updated_at_ms: now_ms,
                ..Default::default()
            },
            seed,
        )
    }

    pub fn from_state(species: PetSpecies, mut state: PetBehaviorState, seed: u64) -> Self {
        state.normalize();
        let now = state.updated_at_ms;
        Self {
            species,
            state,
            rng: fastrand::Rng::with_seed(seed),
            last_known: Unknown,
            sleeping: false,
            started_ms: now,
            last_persisted_ms: now,
            flush_requested: false,
        }
    }

    pub fn state(&self) -> &PetBehaviorState {
        &self.state
    }

    pub fn needs_persist(&self, now_ms: i64) -> bool {
        self.flush_requested || now_ms.saturating_sub(self.last_persisted_ms) >= 60_000
    }

    /// Call only after a successful write of the current snapshot.
    pub fn mark_persisted(&mut self, now_ms: i64) {
        self.last_persisted_ms = now_ms;
        self.flush_requested = false;
    }

    pub fn prompt_mood_summary(&self) -> String {
        let s = &self.state;
        format!(
            "心情 {:?}，精力 {:.0}/100，亲密度 {:.0}/1000，好奇心 {:.0}/100，连续配合 {} 次。",
            s.primary_emotion, s.energy, s.bond_score, s.curiosity, s.compliance_streak
        )
        .chars()
        .take(120)
        .collect()
    }

    /// A tick can also be driven immediately by a single user or system event.
    pub fn tick(
        &mut self,
        ctx: &BehaviorContext,
        event: Option<BehaviorEvent>,
    ) -> BehaviorDirective {
        use BehaviorEvent::*;
        self.flush_requested |= matches!(event, Some(e) if !matches!(e, PresenceChanged {..}));
        self.state.advance(ctx, self.sleeping, event);
        // The recovery grace emits Locked -> Unknown -> Present. Retain the
        // last known state across that gap, and accept explicit edge events.
        let returned = ctx.presence == Present
            && (matches!(self.last_known, Away | Locked)
                || matches!(
                    event,
                    Some(PresenceChanged {
                        from: Away | Locked,
                        to: Present
                    })
                ));
        if ctx.presence != Unknown {
            self.last_known = ctx.presence;
        }
        if returned {
            self.state.curiosity = (self.state.curiosity + 25.0).min(100.0);
        }
        let mood = self.state.emotion(&self.species);
        self.state.primary_emotion = mood;
        if ctx.quiet() || matches!(event, Some(SwitchPet | Shutdown)) {
            return BehaviorDirective::new("quiet", mood, FpsTier::PausedZero);
        }
        if ctx.reminder_active {
            return BehaviorDirective::new("intervention_yield", mood, FpsTier::Interactive);
        }
        if let Some(reaction) = event.and_then(BehaviorEvent::reaction) {
            self.sleeping = false;
            return BehaviorDirective::new(reaction, mood, FpsTier::Interactive);
        }
        let last = self.state.last_interaction_ms.unwrap_or(self.started_ms);
        let night_rest = ctx.late_night() && ctx.now_ms.saturating_sub(last) >= 30 * 60_000;
        // Wake at 35 to avoid repeatedly crossing the entry threshold.
        let was_asleep = self.sleeping;
        self.sleeping = night_rest || self.state.energy < if was_asleep { 35.0 } else { 20.0 };
        if !matches!(ctx.presence, Present | LikelyPresent) {
            return BehaviorDirective::new("rest", mood, FpsTier::LowSleep);
        }
        if self.sleeping {
            self.state.primary_emotion = Emotion::Sleepy;
            let yawn = BehaviorId::StretchYawn;
            if !was_asleep && self.state.cooldowns.allows(yawn, ctx.now_ms) {
                return yawn.fire(&mut self.state, &mut self.rng);
            }
            return BehaviorDirective::new("sleep", Emotion::Sleepy, FpsTier::LowSleep);
        }
        if let Some(id) =
            BehaviorId::choose(ctx, &self.state, &self.species, returned, &mut self.rng)
        {
            let directive = id.fire(&mut self.state, &mut self.rng);
            self.state.primary_emotion = self.state.emotion(&self.species);
            return directive;
        }
        BehaviorDirective::new("idle", mood, FpsTier::Idle)
    }
}
