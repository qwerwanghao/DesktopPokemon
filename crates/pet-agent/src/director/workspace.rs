//! [V1-Must] Trusted host operations. No planner, skill or tool bindings.
use super::*;
use pet_core::RiskLevel;
use pet_memory::{LocalPath, Pet, RenderMode};
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, LOCK_SCREEN,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize)]
pub struct ActiveReminderItem {
    pub run_id: String,
    pub rule_id: String,
    pub rule_type: RuleType,
    pub title: String,
    pub verification_class: Option<VerificationClass>,
    pub interval_minutes: Option<u32>,
    pub settled: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ActiveReminderSummary {
    pub run_id: String,
    pub rule_id: String,
    pub rule_type: RuleType,
    pub title: String,
    pub rung: i64,
    pub verification_class: Option<VerificationClass>,
    pub started_at_ms: i64,
    pub interval_minutes: Option<u32>,
    pub rest_started: bool,
    pub items: Vec<ActiveReminderItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleScheduleState {
    Scheduled,
    Snoozed,
    OutsideSchedule,
    Paused,
    ActiveNow,
    Disabled,
}

#[derive(Clone, Debug, Serialize)]
pub struct RuleScheduleSummary {
    pub rule_id: String,
    pub rule_type: RuleType,
    pub title: String,
    pub enabled: bool,
    pub interval_minutes: Option<u32>,
    pub credited_ms: u64,
    pub interval_ms: Option<u64>,
    pub next_due_ms: Option<i64>,
    pub remaining_ms: Option<u64>,
    pub state: RuleScheduleState,
    pub work_schedule: Option<WorkSchedule>,
    pub snooze_until_ms: Option<i64>,
    pub triggered_today: u32,
    pub confirmed_today: u32,
    pub inferred_today: u32,
    pub countdown_today: u32,
    pub skipped_today: u32,
}

pub fn ensure_default_workspace_seed(db: &MemoryDb, now_ms: i64) -> Result<()> {
    let pikachu = Pet {
        pet_id: "pikachu".into(),
        display_name: "皮卡丘".into(),
        render_mode: RenderMode::Procedural,
        pack_path: LocalPath("builtin:pikachu".into()),
        soul_path: LocalPath(String::new()),
        soul_sha256: String::new(),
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
        soul_path: LocalPath(String::new()),
        soul_sha256: String::new(),
        slot_index: 1,
        is_active: false,
        ..pikachu.clone()
    };
    // Persona SOUL.md is managed externally by Hermes Agent in v0.5.0+.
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
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        work_schedule: Option<WorkSchedule>,
    },
    Update {
        id: String,
        minutes: u32,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        work_schedule: Option<WorkSchedule>,
        #[serde(default)]
        clear_work_schedule: bool,
    },
    Custom {
        id: Option<String>,
        title: String,
        minutes: u32,
        condition: bool,
        repeat: bool,
        #[serde(default)]
        work_schedule: Option<WorkSchedule>,
        #[serde(default)]
        clear_work_schedule: bool,
    },
    Toggle {
        id: String,
        enabled: bool,
    },
}

fn normalized_schedule(work_schedule: Option<WorkSchedule>) -> Result<Option<WorkSchedule>> {
    match work_schedule {
        Some(mut ws) => {
            ws.validate_and_normalize()?;
            Ok(Some(ws))
        }
        None => Ok(None),
    }
}

fn apply_work_schedule(
    schedule_json: &mut Value,
    work_schedule: Option<WorkSchedule>,
    clear_work_schedule: bool,
) {
    if !schedule_json.is_object() {
        *schedule_json = json!({});
    }
    if let Some(obj) = schedule_json.as_object_mut() {
        if clear_work_schedule {
            obj.remove("work_schedule");
        } else if let Some(ws) = work_schedule {
            obj.insert("work_schedule".into(), json!(ws));
        }
    }
}

pub fn save_reminder_rule(db: &MemoryDb, edit: ReminderEdit, now: i64) -> Result<()> {
    save_reminder_rule_returning_rule(db, edit, now).map(|_| ())
}

pub fn save_reminder_rule_returning_rule(
    db: &MemoryDb,
    edit: ReminderEdit,
    now: i64,
) -> Result<Rule> {
    let mut rule = match edit {
        ReminderEdit::Create {
            rule_type,
            minutes,
            title,
            work_schedule,
        } => {
            if !(1..=1440).contains(&minutes) {
                return Err(MemoryError::Invalid("minutes"));
            }
            let default_title = match rule_type {
                RuleType::DrinkWater => "喝杯水吧",
                RuleType::StandUp => "起来活动一下吧",
                RuleType::LookAway => "放松双眼，看看远处",
                _ => return Err(MemoryError::Invalid("reminder type")),
            };
            let title = match title {
                Some(custom) if !custom.trim().is_empty() => {
                    let trimmed = custom.trim();
                    if trimmed.len() > 256 {
                        return Err(MemoryError::Invalid("title"));
                    }
                    trimmed.to_owned()
                }
                _ => default_title.to_owned(),
            };
            let mut schedule_json = json!({"minutes":minutes});
            let ws = normalized_schedule(work_schedule)?;
            apply_work_schedule(&mut schedule_json, ws, false);
            Rule {
                id: crate::uid(),
                rule_type,
                title,
                description: None,
                schedule_json,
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
        ReminderEdit::Update {
            id,
            minutes,
            title,
            work_schedule,
            clear_work_schedule,
        } => {
            if !(1..=1440).contains(&minutes) {
                return Err(MemoryError::Invalid("minutes"));
            }
            let mut existing = db.rule(&id)?;
            if !matches!(
                existing.rule_type,
                RuleType::DrinkWater | RuleType::StandUp | RuleType::LookAway
            ) {
                return Err(MemoryError::Invalid("built-in rule"));
            }
            if let Some(new_title) = title {
                let trimmed = new_title.trim();
                if trimmed.is_empty() || trimmed.len() > 256 {
                    return Err(MemoryError::Invalid("title"));
                }
                existing.title = trimmed.to_owned();
            }
            let ws = normalized_schedule(work_schedule)?;
            if !existing.schedule_json.is_object() {
                existing.schedule_json = json!({});
            }
            if let Some(obj) = existing.schedule_json.as_object_mut() {
                obj.remove("interval_ms");
                obj.remove("snooze_until_ms");
                obj.insert("minutes".into(), json!(minutes));
            }
            apply_work_schedule(&mut existing.schedule_json, ws, clear_work_schedule);
            existing.next_due_ms = None;
            existing
        }
        ReminderEdit::Custom {
            id,
            title,
            minutes,
            condition,
            repeat,
            work_schedule,
            clear_work_schedule,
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
            let ws = normalized_schedule(work_schedule)?;
            let mut schedule_json = json!({"minutes":minutes,"repeat":repeat,"condition":condition.then_some("active_minutes")});
            if let Some(prev) = &previous {
                if let Some(prev_ws) = prev.schedule_json.get("work_schedule") {
                    if !prev_ws.is_null() {
                        schedule_json["work_schedule"] = prev_ws.clone();
                    }
                }
            }
            apply_work_schedule(&mut schedule_json, ws, clear_work_schedule);
            let enabled = previous.as_ref().is_none_or(|r| r.enabled);
            let last_triggered_ms = previous.as_ref().and_then(|r| r.last_triggered_ms);
            let created_at_ms = previous.map_or(now, |r| r.created_at_ms);
            Rule {
                id: id.unwrap_or_else(crate::uid),
                rule_type: if condition {
                    RuleType::CustomCondition
                } else {
                    RuleType::CustomSchedule
                },
                title: title.trim().to_owned(),
                description: None,
                schedule_json,
                verification_json: json!({}),
                intervention_mode: None,
                max_escalation_rung: 4,
                enabled,
                last_triggered_ms,
                next_due_ms: None,
                created_by: "user".into(),
                created_at_ms,
                updated_at_ms: now,
            }
        }
        ReminderEdit::Toggle { id, enabled } => {
            let mut rule = db.rule(&id)?;
            rule.enabled = enabled;
            if !enabled {
                schedule::set_snooze_until(&mut rule, None);
            }
            rule
        }
    };
    rule.updated_at_ms = now;
    db.save_rule(&rule)?;
    Ok(rule)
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
    pub fn for_workspace(services: &'a HostServices, now: i64) -> Result<Self> {
        let pet = services.db.active_pet()?;
        Self::new(
            services,
            &pet.pet_id,
            species(&pet.pet_id)?,
            DirectorPolicy::default(),
            now,
        )
    }

    /// Visual selection only. The desktop gateway still authorizes each intervention.
    pub fn signature_skill(&self) -> &'static str {
        let ghost = self.pet_id == "gengar";
        let active = self.active.as_ref();
        let rung = active.map_or(0, |b| b.escalation_rung);
        let rule_type = active.map(|b| b.primary_item().rule.rule_type);
        match (ghost, active.is_some()) {
            (true, true) if rung >= 3 => "hypnosis_night_shade",
            (false, true) if rung >= 3 => "thunder_wave",
            (true, true) if rule_type == Some(RuleType::StandUp) => "will_o_wisp",
            (false, true) if rule_type == Some(RuleType::StandUp) => "quick_attack",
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
        let matching_run = self.active.as_ref().and_then(|b| {
            b.items
                .iter()
                .find(|i| i.rule.id == id && !i.settled())
                .map(|i| i.run.id.clone())
        });
        let actions = match matching_run {
            Some(run_id) => self.skip_reminder(&run_id, now).await?,
            None => vec![],
        };
        self.desktop.db.delete_rule(id)?;
        self.invalidate_reminder_stats();
        Ok(actions)
    }
}
