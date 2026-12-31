//! [V1-Must] Trusted host operations. No planner, skill or tool bindings.
use super::*;
use pet_core::RiskLevel;
use pet_memory::{soul, LocalPath, Pet, RenderMode};
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, LOCK_SCREEN,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct ActiveReminderSummary {
    pub run_id: String,
    pub rule_id: String,
    pub rule_type: RuleType,
    pub title: String,
    pub rung: i64,
    pub verification_class: Option<VerificationClass>,
    pub started_at_ms: i64,
}

pub fn ensure_default_workspace_seed(db: &MemoryDb, now_ms: i64) -> Result<()> {
    let pikachu = Pet {
        pet_id: "pikachu".into(),
        display_name: "皮卡丘".into(),
        render_mode: RenderMode::Procedural,
        pack_path: LocalPath("builtin:pikachu".into()),
        soul_path: LocalPath("assets-builtin/souls/pikachu/soul.md".into()),
        soul_sha256: soul::Soul::parse(soul::PIKACHU.as_bytes())?.soul_sha256,
        is_active: true,
        slot_index: 0,
        enabled: true,
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    };
    let gengar = Pet {
        pet_id: "gengar".into(),
        display_name: "耿鬼".into(),
        pack_path: LocalPath("builtin:gengar".into()),
        soul_path: LocalPath("assets-builtin/souls/gengar/soul.md".into()),
        soul_sha256: soul::Soul::parse(soul::GENGAR.as_bytes())?.soul_sha256,
        slot_index: 1,
        is_active: false,
        ..pikachu.clone()
    };
    // Maple only has a procedural rig. Do not advertise a nonexistent soul.
    let maple = Pet {
        pet_id: "maple".into(),
        display_name: "枫糖".into(),
        pack_path: LocalPath("builtin:maple".into()),
        soul_path: LocalPath(String::new()),
        soul_sha256: String::new(),
        slot_index: 2,
        is_active: false,
        ..pikachu.clone()
    };
    db.seed_workspace_pets(&pikachu, &gengar, &maple)
}

/// Independent of the selected preset. Dispatch additionally checks both the
/// current global and rule policies and the current focus state.
pub fn lock_screen_opt_in(db: &MemoryDb, now_ms: i64) -> bool {
    PermissionGateway::new(db).evaluate(&PermissionRequest {
        source: PermissionSource::Scheduler,
        principal: "director",
        tool_id: LOCK_SCREEN,
        target_scope: LOCK_SCREEN,
        args: &Value::Null,
        skill_trust: Default::default(),
        mcp_server_reviewed: false,
        mcp_read_only: None,
        risk: RiskLevel::L1OptIn,
        rung: R4,
        mode: InterventionMode::SelfDiscipline,
        custom: Default::default(),
        focus_or_fullscreen_dnd: false,
        now_ms,
    }) == PermissionDecision::ApprovedRule
}

pub fn set_lock_screen_opt_in(db: &MemoryDb, enabled: bool, now_ms: i64) -> Result<()> {
    let mut event = audit_event(
        now_ms,
        "security",
        Severity::Info,
        if enabled {
            "lock screen opt-in granted"
        } else {
            "lock screen opt-in revoked"
        },
        json!({"tool":LOCK_SCREEN, "enabled":enabled}),
    );
    event.actor = "user".into();
    db.replace_lock_opt_in(enabled, &event)
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReminderEdit {
    Create {
        rule_type: RuleType,
        minutes: u32,
    },
    Custom {
        id: Option<String>,
        title: String,
        minutes: u32,
        condition: bool,
        repeat: bool,
    },
    Toggle {
        id: String,
        enabled: bool,
    },
}

pub fn save_reminder_rule(db: &MemoryDb, edit: ReminderEdit, now: i64) -> Result<()> {
    let mut rule = match edit {
        ReminderEdit::Create { rule_type, minutes } => {
            if !(1..=1440).contains(&minutes) {
                return Err(MemoryError::Invalid("minutes"));
            }
            let title = match rule_type {
                RuleType::DrinkWater => "喝杯水吧",
                RuleType::StandUp => "起来活动一下吧",
                RuleType::LookAway => "放松双眼，看看远处",
                _ => return Err(MemoryError::Invalid("reminder type")),
            };
            Rule {
                id: crate::uid(),
                rule_type,
                title: title.into(),
                description: None,
                schedule_json: json!({"minutes":minutes}),
                verification_json: json!({}),
                intervention_mode: None,
                max_escalation_rung: 4,
                enabled: true,
                last_triggered_ms: None,
                next_due_ms: None,
                created_by: "user".into(),
                created_at_ms: now,
                updated_at_ms: now,
            }
        }
        ReminderEdit::Custom {
            id,
            title,
            minutes,
            condition,
            repeat,
        } => {
            if title.trim().is_empty() || title.len() > 256 || !(1..=10080).contains(&minutes) {
                return Err(MemoryError::Invalid("custom reminder"));
            }
            let previous = id.as_deref().map(|v| db.rule(v)).transpose()?;
            if previous.as_ref().is_some_and(|r| {
                !matches!(
                    r.rule_type,
                    RuleType::CustomSchedule | RuleType::CustomCondition
                )
            }) {
                return Err(MemoryError::Invalid("custom rule"));
            }
            Rule {
                id: id.unwrap_or_else(crate::uid),
                rule_type: if condition {
                    RuleType::CustomCondition
                } else {
                    RuleType::CustomSchedule
                },
                title,
                description: None,
                schedule_json: json!({"minutes":minutes,"repeat":repeat,"condition":condition.then_some("active_minutes")}),
                verification_json: json!({}),
                intervention_mode: None,
                max_escalation_rung: 4,
                enabled: previous.as_ref().is_none_or(|r| r.enabled),
                last_triggered_ms: None,
                next_due_ms: None,
                created_by: "user".into(),
                created_at_ms: previous.map_or(now, |r| r.created_at_ms),
                updated_at_ms: now,
            }
        }
        ReminderEdit::Toggle { id, enabled } => {
            let mut rule = db.rule(&id)?;
            rule.enabled = enabled;
            rule
        }
    };
    rule.updated_at_ms = now;
    db.save_rule(&rule)
}

fn species(id: &str) -> Result<PetSpecies> {
    match id {
        "pikachu" => Ok(PetSpecies::Pikachu),
        "gengar" => Ok(PetSpecies::Gengar),
        "maple" => Ok(PetSpecies::Custom(id.into())),
        _ => Err(MemoryError::Invalid("unsupported stage pet")),
    }
}

impl<'a> PetDirector<'a> {
    pub fn for_workspace(runtime: &'a AgentRuntime<'_>, now: i64) -> Result<Self> {
        let pet = runtime.db.active_pet()?;
        Self::new(
            runtime,
            &pet.pet_id,
            species(&pet.pet_id)?,
            DirectorPolicy::default(),
            now,
        )
    }

    /// Visual selection only. The desktop gateway still authorizes each intervention.
    pub fn signature_skill(&self) -> &'static str {
        let ghost = self.pet_id == "gengar";
        match (ghost, self.active.as_ref()) {
            (true, Some(r)) if r.run.escalation_rung >= 3 => "hypnosis_night_shade",
            (false, Some(r)) if r.run.escalation_rung >= 3 => "thunder_wave",
            (true, Some(r)) if r.rule.rule_type == RuleType::StandUp => "will_o_wisp",
            (false, Some(r)) if r.rule.rule_type == RuleType::StandUp => "quick_attack",
            (true, _) => "shadow_ball",
            (false, _) => "thunderbolt",
        }
    }

    pub async fn switch_pet(
        &mut self,
        id: &str,
        now: i64,
        context: DirectorContext,
    ) -> Result<DirectorTick> {
        let db = self.desktop.db;
        let next = species(id)?;
        if !db.pet(id)?.enabled {
            return Err(MemoryError::InvalidState);
        }
        let tick = self
            .tick(now, context, Some(BehaviorEvent::SwitchPet))
            .await?;
        let engine = Self::load_behavior(db, id, next, now)?;
        db.activate_pet(id, now)?;
        self.pet_id = id.into();
        self.behavior = engine;
        Ok(tick)
    }

    pub async fn delete_reminder_rule(
        &mut self,
        id: &str,
        now: i64,
    ) -> Result<Vec<DirectorAction>> {
        // Settle before ON DELETE SET NULL detaches the historical task.
        let actions = match self.active_summary().filter(|r| r.rule_id == id) {
            Some(r) => self.skip_reminder(&r.run_id, now).await?,
            None => vec![],
        };
        self.desktop.db.delete_rule(id)?;
        Ok(actions)
    }
}
