use crate::{BehaviorContext, BehaviorDirective, Emotion, FpsTier, PetBehaviorState, PetSpecies};
use pet_core::PresenceState::Present;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BehaviorId {
    TaskbarWander,
    PeekCursor,
    StretchYawn,
    SpeciesSparkSneeze,
    SpeciesShadowFlicker,
    WelcomeBack,
    LateNightConcern,
}

use BehaviorId::*;

impl BehaviorId {
    pub const ALL: [Self; 7] = [
        TaskbarWander,
        PeekCursor,
        StretchYawn,
        SpeciesSparkSneeze,
        SpeciesShadowFlicker,
        WelcomeBack,
        LateNightConcern,
    ];

    pub fn cooldown_ms(self) -> i64 {
        let minutes = match self {
            TaskbarWander => 8,
            PeekCursor => 4,
            StretchYawn => 12,
            SpeciesSparkSneeze | SpeciesShadowFlicker => 15,
            WelcomeBack => 10,
            LateNightConcern => 45,
        };
        minutes * 60_000
    }

    pub fn daily_cap(self) -> Option<u32> {
        match self {
            TaskbarWander => Some(20),
            PeekCursor => Some(30),
            StretchYawn => Some(15),
            SpeciesSparkSneeze | SpeciesShadowFlicker => Some(10),
            WelcomeBack => None,
            LateNightConcern => Some(3),
        }
    }

    fn utility(
        self,
        ctx: &BehaviorContext,
        state: &PetBehaviorState,
        species: &PetSpecies,
        returned: bool,
    ) -> Option<f64> {
        let present = ctx.presence == Present;
        match self {
            WelcomeBack if returned && present => Some(1.5),
            LateNightConcern if present && ctx.late_night() => Some(1.2),
            TaskbarWander if state.boredom > 40.0 && state.energy > 35.0 => {
                Some(0.25 + state.boredom * 0.006)
            }
            PeekCursor if present && state.curiosity > 55.0 => {
                Some(0.20 + state.curiosity * 0.005 + state.attention * 0.001)
            }
            StretchYawn if state.energy < 55.0 || ctx.sitting_ms >= 45 * 60_000 => {
                Some(0.50 + (55.0 - state.energy).max(0.0) * 0.008)
            }
            SpeciesSparkSneeze
                if *species == PetSpecies::Pikachu && state.primary_emotion == Emotion::Playful =>
            {
                Some(0.45 + state.arousal * 0.35)
            }
            SpeciesShadowFlicker
                if *species == PetSpecies::Gengar
                    && state.primary_emotion == Emotion::Mischievous =>
            {
                Some(0.45 + state.arousal * 0.35)
            }
            _ => None,
        }
    }

    pub(crate) fn choose(
        ctx: &BehaviorContext,
        state: &PetBehaviorState,
        species: &PetSpecies,
        returned: bool,
        rng: &mut fastrand::Rng,
    ) -> Option<Self> {
        const THRESHOLD: f64 = 0.55;
        Self::ALL
            .into_iter()
            .filter(|id| state.cooldowns.allows(*id, ctx.now_ms))
            .filter_map(|id| {
                let score = id.utility(ctx, state, species, returned)? + rng.f64() * 0.12;
                (score >= THRESHOLD).then_some((id, score))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }

    pub(crate) fn fire(
        self,
        state: &mut PetBehaviorState,
        rng: &mut fastrand::Rng,
    ) -> BehaviorDirective {
        state.cooldowns.record(self, state.updated_at_ms);
        let mut output = BehaviorDirective::new(
            match self {
                TaskbarWander => "taskbar_wander",
                PeekCursor => "peek_cursor",
                StretchYawn => "stretch_yawn",
                SpeciesSparkSneeze => "species_spark_sneeze",
                SpeciesShadowFlicker => "species_shadow_flicker",
                WelcomeBack => "welcome_back",
                LateNightConcern => "late_night_concern",
            },
            state.primary_emotion,
            FpsTier::Interactive,
        );
        output.behavior_id = Some(self);
        match self {
            TaskbarWander => {
                state.energy -= 3.0;
                state.boredom -= 25.0;
                output.target_offset_x = Some(if rng.bool() { 48.0 } else { -48.0 });
            }
            PeekCursor => {
                state.energy -= 1.0;
                state.curiosity -= 30.0;
            }
            StretchYawn => output.expression = Emotion::Sleepy,
            SpeciesSparkSneeze | SpeciesShadowFlicker => {
                state.energy -= 2.0;
                state.arousal += 0.08;
                output.sfx_id = Some(
                    if self == SpeciesSparkSneeze {
                        "spark"
                    } else {
                        "flicker"
                    }
                    .into(),
                );
            }
            WelcomeBack => {
                output.expression = Emotion::Happy;
                output.bubble_text = Some("欢迎回来！".into());
            }
            LateNightConcern => {
                output.expression = Emotion::Concerned;
                output.bubble_text = Some("夜深了，早点休息吧。".into());
            }
        }
        state.normalize();
        output
    }
}
