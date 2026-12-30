use crate::{BehaviorContext, BehaviorEvent, BehaviorId, PetSpecies};
use pet_core::PresenceState::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum cumulative negative adjustment per pet and calendar day.
pub const DAILY_BOND_PENALTY_LIMIT: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Emotion {
    Happy,
    Content,
    Playful,
    Mischievous,
    Sleepy,
    Bored,
    Concerned,
    Annoyed,
    Proud,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cooldown {
    pub last_triggered_ms: Option<i64>,
    pub count_today: u32,
}

/// The database default for cooldowns_json is {}. Day numbers increase by
/// one per calendar day. Never erase cooldown timestamps at midnight.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CooldownState {
    pub behaviors: BTreeMap<BehaviorId, Cooldown>,
    pub day_bucket: Option<u64>,
    pub bond_penalty_today: f64,
    cheats_by_day: BTreeMap<u64, i64>,
}

impl CooldownState {
    pub(crate) fn allows(&self, id: BehaviorId, now_ms: i64) -> bool {
        self.behaviors.get(&id).is_none_or(|entry| {
            entry
                .last_triggered_ms
                .is_none_or(|last| now_ms.saturating_sub(last) >= id.cooldown_ms())
                && id.daily_cap().is_none_or(|limit| entry.count_today < limit)
        })
    }

    pub(crate) fn record(&mut self, id: BehaviorId, now_ms: i64) {
        let entry = self.behaviors.entry(id).or_default();
        entry.last_triggered_ms = Some(now_ms);
        entry.count_today = entry.count_today.saturating_add(1);
    }

    fn advance_day(&mut self, day: u64) {
        if self.day_bucket.is_some_and(|previous| day > previous) {
            for entry in self.behaviors.values_mut() {
                entry.count_today = 0;
            }
            self.bond_penalty_today = 0.0;
            self.cheats_by_day.retain(|&d, _| day.saturating_sub(d) < 7);
        }
        // Avoid granting another budget when the clock moves backwards.
        self.day_bucket = Some(self.day_bucket.unwrap_or(day).max(day));
    }
}

/// One row per pet. The host supplies pet_id as the repository key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PetBehaviorState {
    pub valence: f64,
    pub arousal: f64,
    pub primary_emotion: Emotion,
    pub energy: f64,
    pub bond_score: f64,
    pub curiosity: f64,
    pub boredom: f64,
    pub attention: f64,
    pub compliance_streak: i64,
    pub cheat_count_7d: i64,
    #[serde(rename = "cooldowns_json")]
    pub cooldowns: CooldownState,
    pub last_interaction_ms: Option<i64>,
    pub updated_at_ms: i64,
}

impl Default for PetBehaviorState {
    fn default() -> Self {
        Self {
            valence: 0.35,
            arousal: 0.45,
            primary_emotion: Emotion::Content,
            energy: 80.0,
            bond_score: 100.0,
            curiosity: 50.0,
            boredom: 15.0,
            attention: 60.0,
            compliance_streak: 0,
            cheat_count_7d: 0,
            cooldowns: CooldownState::default(),
            last_interaction_ms: None,
            updated_at_ms: 0,
        }
    }
}

impl PetBehaviorState {
    pub(crate) fn normalize(&mut self) {
        // max/min also replace NaN in a caller-supplied in-memory snapshot.
        fn bounded(value: f64, low: f64, high: f64) -> f64 {
            if value.is_nan() {
                low
            } else {
                value.clamp(low, high)
            }
        }
        self.valence = bounded(self.valence, -0.6, 1.0);
        self.arousal = bounded(self.arousal, 0.0, 1.0);
        self.energy = bounded(self.energy, 0.0, 100.0);
        self.bond_score = bounded(self.bond_score, 0.0, 1000.0);
        self.curiosity = bounded(self.curiosity, 0.0, 100.0);
        self.boredom = bounded(self.boredom, 0.0, 100.0);
        self.attention = bounded(self.attention, 0.0, 100.0);
        self.compliance_streak = self.compliance_streak.max(0);
        self.cheat_count_7d = self.cheat_count_7d.max(0);
        self.cooldowns.bond_penalty_today = bounded(
            self.cooldowns.bond_penalty_today,
            0.0,
            DAILY_BOND_PENALTY_LIMIT,
        );
    }

    pub(crate) fn advance(
        &mut self,
        ctx: &BehaviorContext,
        sleeping: bool,
        event: Option<BehaviorEvent>,
    ) {
        use BehaviorEvent::*;
        let minutes = ctx.now_ms.saturating_sub(self.updated_at_ms).max(0) as f64 / 60_000.0;
        self.updated_at_ms = ctx.now_ms.max(self.updated_at_ms);
        let c = &mut self.cooldowns;
        if c.day_bucket.is_none() && self.cheat_count_7d > 0 {
            // An older row may have only the aggregate.
            c.cheats_by_day.insert(ctx.day_bucket, self.cheat_count_7d);
        }
        c.advance_day(ctx.day_bucket);
        let away = matches!(ctx.presence, Away | Locked | Suspended);
        if away || sleeping {
            self.energy += 1.2 * minutes;
        }
        self.arousal -= minutes
            * if away || sleeping || ctx.late_night() {
                0.04
            } else {
                0.012
            };
        if ctx.presence == Present && !sleeping {
            self.boredom += 1.2 * minutes;
            self.curiosity += 0.9 * minutes;
            if self.boredom > 65.0 {
                self.valence -= 0.003 * minutes;
            }
        } else {
            self.boredom -= 0.8 * minutes;
        }
        let attention_target = if matches!(ctx.presence, Present | LikelyPresent) {
            80.0 * ctx.confidence.clamp(0.0, 1.0)
        } else {
            10.0
        };
        self.attention += (attention_target - self.attention) * minutes.min(1.0);
        self.normalize();

        if event.and_then(BehaviorEvent::reaction).is_some() {
            self.last_interaction_ms = Some(ctx.now_ms);
            self.bond_score += 0.5;
            self.valence += 0.12;
            self.arousal += 0.25;
            self.boredom = 0.0;
            self.attention = 100.0;
        }
        match event {
            Some(ReminderConfirmed) => {
                self.compliance_streak = self.compliance_streak.saturating_add(1);
                self.bond_score += 1.0 + 0.1 * self.compliance_streak.min(10) as f64;
                self.valence += 0.15;
                self.arousal += 0.15;
            }
            Some(ReminderSkipped | CheatCaught) => {
                self.compliance_streak = 0;
                let caught = event == Some(CheatCaught);
                if caught {
                    let day = self.cooldowns.day_bucket.unwrap_or(ctx.day_bucket);
                    let count = self.cooldowns.cheats_by_day.entry(day).or_default();
                    *count = count.saturating_add(1);
                }
                let penalty = (DAILY_BOND_PENALTY_LIMIT - self.cooldowns.bond_penalty_today)
                    .min(if caught { 1.0 } else { 0.5 })
                    .min(self.bond_score);
                self.cooldowns.bond_penalty_today += penalty;
                self.bond_score -= penalty;
                self.valence -= if caught { 0.18 } else { 0.10 };
                self.arousal += if caught { 0.25 } else { 0.05 };
            }
            Some(SwitchPet) => self.curiosity += 15.0,
            _ => {}
        }
        self.cheat_count_7d = self
            .cooldowns
            .cheats_by_day
            .values()
            .copied()
            .fold(0, i64::saturating_add);
        if ctx.quiet() {
            self.attention = self.attention.min(10.0);
        }
        self.normalize();
    }

    pub(crate) fn emotion(&self, species: &PetSpecies) -> Emotion {
        use Emotion::*;
        if self.energy < 20.0 {
            Sleepy
        } else if self.valence < -0.25 && self.arousal > 0.55 {
            Annoyed
        } else if self.valence < 0.0 {
            Concerned
        } else if self.compliance_streak >= 3 && self.valence >= 0.65 && self.arousal >= 0.5 {
            Proud
        } else if self.boredom >= 70.0 {
            Bored
        } else if self.arousal >= 0.60 && self.valence >= 0.35 {
            if *species == PetSpecies::Gengar {
                Mischievous
            } else {
                Playful
            }
        } else if self.valence >= 0.5 {
            Happy
        } else {
            Content
        }
    }
}
