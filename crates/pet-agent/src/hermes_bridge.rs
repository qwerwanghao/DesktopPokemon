//! [V1-Must] Reverse MCP control bridge implementation backed by PetDirector,
//! SQLite, PermissionGateway, and VerificationGate.
use crate::{
    audit, now, save_reminder_rule_returning_rule, DirectorContext,
    PausePreset as AgentPausePreset, ReminderEdit, RuleScheduleSummary, TimeWindow,
    VerificationGate, VerificationKind, VerificationResult, VerificationSpec, WorkSchedule,
};
use async_trait::async_trait;
use pet_core::{InterventionMode, RiskLevel, VerificationClass};
use pet_hermes::{
    BridgeError, CreateReminderInput, PausePreset as McpPausePreset, PauseRemindersResult,
    PetControlBridge, PetKind, PetStatusSnapshot, ReminderCompletionSummary, ReminderListSnapshot,
    ReminderRuleSummary, SwitchPetResult, WorkScheduleInput,
};
use pet_memory::{MemoryDb, RuleType, Severity};
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, Rung,
};
use serde_json::{json, Value};
use std::sync::Arc;

/// Live snapshot returned by the host director actor to serve MCP queries.
#[derive(Clone, Debug)]
pub struct DirectorBridgeState {
    pub active_pet: String,
    pub mode: InterventionMode,
    pub paused_until_ms: Option<i64>,
    pub reminders: Vec<RuleScheduleSummary>,
    pub mcp_bridge_enabled: bool,
}

/// Narrow host interface bridging `AgentPetControlBridge` to the background
/// `PetDirector` actor so state changes update SQLite, tray, stage, and dashboard.
#[async_trait]
pub trait DirectorBridgeDriver: Send + Sync {
    async fn bridge_state(&self) -> Result<DirectorBridgeState, BridgeError>;
    async fn create_rule(&self, edit: ReminderEdit) -> Result<String, BridgeError>;
    async fn pause_reminders(&self, preset: AgentPausePreset) -> Result<i64, BridgeError>;
    async fn resume_reminders(&self) -> Result<(), BridgeError>;
    async fn switch_pet(&self, pet_id: &str) -> Result<(), BridgeError>;
}

/// Pure Rust domain implementation of [`PetControlBridge`].
///
/// Every tool call passes [`PermissionGateway`], mutating calls verify state via
/// [`VerificationGate`] readback, and every action records a redacted audit event.
pub struct AgentPetControlBridge {
    db: Arc<MemoryDb>,
    driver: Arc<dyn DirectorBridgeDriver>,
}

impl AgentPetControlBridge {
    pub fn new(db: Arc<MemoryDb>, driver: Arc<dyn DirectorBridgeDriver>) -> Self {
        Self { db, driver }
    }

    fn authorize(
        &self,
        tool_id: &str,
        args: &Value,
        mode: InterventionMode,
        enabled: bool,
        at: i64,
    ) -> Result<(), BridgeError> {
        if !enabled {
            return Err(BridgeError::Unavailable(
                "local MCP bridge is disabled in settings".into(),
            ));
        }
        let decision = PermissionGateway::new(&*self.db).evaluate(&PermissionRequest {
            source: PermissionSource::Agent,
            principal: "hermes-mcp-bridge",
            skill_trust: Default::default(),
            mcp_server_reviewed: true,
            mcp_read_only: None,
            tool_id,
            target_scope: "workspace",
            args,
            risk: RiskLevel::L0,
            rung: Rung::R0,
            mode,
            custom: Default::default(),
            focus_or_fullscreen_dnd: false,
            now_ms: at,
        });
        if decision != PermissionDecision::Allowed {
            return Err(BridgeError::Unavailable(format!(
                "permission gateway denied {tool_id}"
            )));
        }
        Ok(())
    }

    fn local_day_start_ms(&self, at: i64) -> i64 {
        let (local_hour, local_minute, day_bucket, utc_offset_ms) =
            pet_platform::local_calendar_with_offset(at);
        let ctx = DirectorContext {
            local_hour,
            local_minute,
            day_bucket,
            utc_offset_ms,
            ..Default::default()
        };
        let cur_min = i64::from(ctx.local_hour) * 60 + i64::from(ctx.local_minute);
        let sub_ms = at.saturating_add(ctx.utc_offset_ms).rem_euclid(60_000);
        at.saturating_sub(cur_min * 60_000).saturating_sub(sub_ms)
    }
}

fn pet_kind_to_id(kind: PetKind) -> &'static str {
    match kind {
        PetKind::Pikachu => "pikachu",
        PetKind::Gengar => "gengar",
        PetKind::Maple => "maple",
    }
}

fn pet_display_name(pet_id: &str) -> &'static str {
    match pet_id {
        "pikachu" => "皮卡丘",
        "gengar" => "耿鬼",
        "maple" => "枫糖",
        _ => "桌面伙伴",
    }
}

fn rule_type_label(rule_type: RuleType) -> &'static str {
    match rule_type {
        RuleType::DrinkWater => "drink_water",
        RuleType::StandUp => "stand_up",
        RuleType::LookAway => "look_away",
        RuleType::CustomSchedule => "custom_schedule",
        RuleType::CustomCondition => "custom_condition",
    }
}

/// Format Unix epoch milliseconds as an ISO-8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn format_epoch_ms_iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let second = sod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

// Howard Hinnant's civil-from-days algorithm (UTC).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn work_schedule_from_input(
    input: Option<WorkScheduleInput>,
) -> Result<Option<WorkSchedule>, BridgeError> {
    let Some(ws) = input else {
        return Ok(None);
    };
    if ws.start_hour > 23 || ws.end_hour > 24 || ws.start_hour >= ws.end_hour {
        return Err(BridgeError::InvalidArgument(
            "work_schedule requires 0 <= start_hour < end_hour <= 24".into(),
        ));
    }
    let days = if ws.days_of_week.is_empty() {
        vec![1, 2, 3, 4, 5, 6, 7]
    } else {
        ws.days_of_week
    };
    let mut schedule = WorkSchedule {
        days,
        windows: vec![TimeWindow {
            start_minute: u16::from(ws.start_hour) * 60,
            end_minute: u16::from(ws.end_hour) * 60,
        }],
    };
    schedule
        .validate_and_normalize()
        .map_err(|e| BridgeError::InvalidArgument(format!("invalid work_schedule: {e}")))?;
    Ok(Some(schedule))
}

fn work_schedule_to_input(ws: &WorkSchedule) -> Option<WorkScheduleInput> {
    let first = ws.windows.first()?;
    Some(WorkScheduleInput {
        start_hour: (first.start_minute / 60).min(23) as u8,
        end_hour: (first.end_minute / 60).min(24) as u8,
        days_of_week: ws.days.clone(),
    })
}

fn reminder_edit_from_input(input: &CreateReminderInput) -> Result<ReminderEdit, BridgeError> {
    let title = input.title.trim();
    if title.is_empty() || title.len() > 256 {
        return Err(BridgeError::InvalidArgument(
            "title must be 1..=256 characters".into(),
        ));
    }
    let ws = work_schedule_from_input(input.work_schedule.clone())?;
    let kind = input.kind.trim().to_ascii_lowercase();
    match kind.as_str() {
        "drink_water" => Ok(ReminderEdit::Create {
            rule_type: RuleType::DrinkWater,
            minutes: input.interval_minutes,
            title: Some(title.to_owned()),
            work_schedule: ws,
        }),
        "stand_up" => Ok(ReminderEdit::Create {
            rule_type: RuleType::StandUp,
            minutes: input.interval_minutes,
            title: Some(title.to_owned()),
            work_schedule: ws,
        }),
        "look_away" => Ok(ReminderEdit::Create {
            rule_type: RuleType::LookAway,
            minutes: input.interval_minutes,
            title: Some(title.to_owned()),
            work_schedule: ws,
        }),
        "custom_schedule" | "custom" => Ok(ReminderEdit::Custom {
            id: None,
            title: title.to_owned(),
            minutes: input.interval_minutes,
            condition: false,
            repeat: true,
            work_schedule: ws,
            clear_work_schedule: false,
        }),
        "custom_condition" => Ok(ReminderEdit::Custom {
            id: None,
            title: title.to_owned(),
            minutes: input.interval_minutes,
            condition: true,
            repeat: true,
            work_schedule: ws,
            clear_work_schedule: false,
        }),
        _ => Err(BridgeError::InvalidArgument(format!(
            "unsupported reminder kind '{kind}'"
        ))),
    }
}

/// Convenience helper for direct SQLite rule creation when driving `PetDirector`.
pub fn create_rule_in_db(
    db: &MemoryDb,
    edit: ReminderEdit,
    at: i64,
) -> Result<String, BridgeError> {
    save_reminder_rule_returning_rule(db, edit, at)
        .map(|rule| rule.id)
        .map_err(|e| BridgeError::InvalidArgument(e.to_string()))
}

#[async_trait]
impl PetControlBridge for AgentPetControlBridge {
    async fn pet_status(&self) -> Result<PetStatusSnapshot, BridgeError> {
        let at = now();
        let state = self.driver.bridge_state().await?;
        self.authorize(
            "hermes.mcp.pet_status",
            &Value::Null,
            state.mode,
            state.mcp_bridge_enabled,
            at,
        )?;

        let paused_until_ms = state.paused_until_ms.filter(|&ts| ts > at);
        let paused = paused_until_ms.is_some();
        let active_reminders_count = state.reminders.iter().filter(|r| r.enabled).count();
        let next_fire_ms = state
            .reminders
            .iter()
            .filter(|r| r.enabled)
            .filter_map(|r| r.next_due_ms)
            .min();
        let paused_until = paused_until_ms.map(format_epoch_ms_iso);
        let next_fire_at = next_fire_ms.map(format_epoch_ms_iso);
        let pet_name = pet_display_name(&state.active_pet);
        let summary = if paused {
            format!(
                "当前桌宠：{pet_name}（{}），提醒已暂停，共有 {active_reminders_count} 条已启用规则。",
                state.active_pet
            )
        } else {
            format!(
                "当前桌宠：{pet_name}（{}），共有 {active_reminders_count} 条已启用提醒规则。",
                state.active_pet
            )
        };

        Ok(PetStatusSnapshot {
            active_pet: state.active_pet,
            paused,
            paused_until,
            active_reminders_count,
            next_fire_at,
            summary,
        })
    }

    async fn list_reminders(&self) -> Result<ReminderListSnapshot, BridgeError> {
        let at = now();
        let state = self.driver.bridge_state().await?;
        self.authorize(
            "hermes.mcp.list_reminders",
            &Value::Null,
            state.mode,
            state.mcp_bridge_enabled,
            at,
        )?;

        let rules = state
            .reminders
            .iter()
            .map(|r| ReminderRuleSummary {
                id: r.rule_id.clone(),
                title: r.title.clone(),
                kind: rule_type_label(r.rule_type).into(),
                interval_minutes: r.interval_minutes.unwrap_or(0),
                enabled: r.enabled,
                next_fire_at: r.next_due_ms.map(format_epoch_ms_iso),
                work_schedule: r.work_schedule.as_ref().and_then(work_schedule_to_input),
            })
            .collect();

        let day_start = self.local_day_start_ms(at);
        let completions = self
            .db
            .today_completed_reminders(day_start, 50)
            .map_err(|e| BridgeError::Internal(e.to_string()))?;
        let today_completions = completions
            .into_iter()
            .map(|c| ReminderCompletionSummary {
                rule_id: c.rule_id,
                title: c.title,
                completed_at: format_epoch_ms_iso(c.completed_at_ms),
            })
            .collect();

        Ok(ReminderListSnapshot {
            rules,
            today_completions,
        })
    }

    async fn create_reminder(
        &self,
        input: CreateReminderInput,
    ) -> Result<ReminderRuleSummary, BridgeError> {
        let at = now();
        let state = self.driver.bridge_state().await?;
        let args = serde_json::to_value(&input).unwrap_or(Value::Null);
        self.authorize(
            "hermes.mcp.create_reminder",
            &args,
            state.mode,
            state.mcp_bridge_enabled,
            at,
        )?;

        let edit = reminder_edit_from_input(&input)?;
        let rule_id = self.driver.create_rule(edit).await?;

        // Mandatory VerificationGate readback from SQLite.
        let readback = self.db.rule(&rule_id).ok();
        let spec = VerificationSpec {
            kind: VerificationKind::SqliteRowExists,
            expected: json!({ "rule_id": rule_id }),
            strict: true,
        };
        let verified = match &readback {
            Some(row) if row.id == rule_id => VerificationResult {
                passed: true,
                class: VerificationClass::SystemInferred,
                evidence: format!("sqlite rule '{}' readback ok", row.id),
                checked_at_ms: now(),
            },
            _ => VerificationResult {
                passed: false,
                class: VerificationClass::Unverifiable,
                evidence: "created rule not found on SQLite readback".into(),
                checked_at_ms: now(),
            },
        };
        if !VerificationGate::accepts(&spec, &verified) {
            return Err(BridgeError::Internal(
                "verification gate failed for create_reminder".into(),
            ));
        }

        let row = readback.expect("verified above");
        let _ = audit(
            &self.db,
            "mcp_bridge",
            Severity::Info,
            "hermes mcp created reminder rule",
            json!({
                "tool": "create_reminder",
                "rule_id": row.id,
                "rule_type": rule_type_label(row.rule_type),
                "verified": true,
            }),
        );

        let refreshed = self.driver.bridge_state().await.ok();
        let next_fire_at = refreshed
            .and_then(|s| s.reminders.into_iter().find(|r| r.rule_id == row.id))
            .and_then(|r| r.next_due_ms)
            .map(format_epoch_ms_iso);

        Ok(ReminderRuleSummary {
            id: row.id,
            title: row.title,
            kind: rule_type_label(row.rule_type).into(),
            interval_minutes: input.interval_minutes,
            enabled: row.enabled,
            next_fire_at,
            work_schedule: input.work_schedule,
        })
    }

    async fn pause_reminders(
        &self,
        preset: McpPausePreset,
    ) -> Result<PauseRemindersResult, BridgeError> {
        let at = now();
        let state = self.driver.bridge_state().await?;
        let args = json!({ "preset": preset });
        self.authorize(
            "hermes.mcp.pause_reminders",
            &args,
            state.mode,
            state.mcp_bridge_enabled,
            at,
        )?;

        let expected_paused = !matches!(preset, McpPausePreset::Resume);
        match preset {
            McpPausePreset::ThirtyMinutes => {
                self.driver
                    .pause_reminders(AgentPausePreset::Minutes30)
                    .await?;
            }
            McpPausePreset::TwoHours => {
                self.driver
                    .pause_reminders(AgentPausePreset::Hours2)
                    .await?;
            }
            McpPausePreset::RestOfToday => {
                self.driver
                    .pause_reminders(AgentPausePreset::RestOfToday)
                    .await?;
            }
            McpPausePreset::Resume => {
                self.driver.resume_reminders().await?;
            }
        }

        // Mandatory VerificationGate post-condition readback.
        let after = self.driver.bridge_state().await?;
        let actual_until = after.paused_until_ms.filter(|&ts| ts > now());
        let actual_paused = actual_until.is_some();
        let spec = VerificationSpec {
            kind: VerificationKind::PostConditionReadback,
            expected: json!({ "paused": expected_paused }),
            strict: true,
        };
        let verified = VerificationResult {
            passed: actual_paused == expected_paused,
            class: if actual_paused == expected_paused {
                VerificationClass::SystemInferred
            } else {
                VerificationClass::Unverifiable
            },
            evidence: format!("paused={actual_paused}, expected={expected_paused}"),
            checked_at_ms: now(),
        };
        if !VerificationGate::accepts(&spec, &verified) {
            return Err(BridgeError::Internal(
                "verification gate failed for pause_reminders".into(),
            ));
        }

        let _ = audit(
            &self.db,
            "mcp_bridge",
            Severity::Info,
            "hermes mcp updated reminder pause state",
            json!({
                "tool": "pause_reminders",
                "preset": preset,
                "paused": actual_paused,
                "verified": true,
            }),
        );

        let paused_until = actual_until.map(format_epoch_ms_iso);
        let message = if actual_paused {
            "已暂停提醒，到期后将自动恢复。".into()
        } else {
            "已恢复桌面提醒。".into()
        };

        Ok(PauseRemindersResult {
            preset,
            paused: actual_paused,
            paused_until,
            message,
        })
    }

    async fn switch_pet(&self, pet_id: PetKind) -> Result<SwitchPetResult, BridgeError> {
        let at = now();
        let state = self.driver.bridge_state().await?;
        let target_id = pet_kind_to_id(pet_id);
        let args = json!({ "pet_id": target_id });
        self.authorize(
            "hermes.mcp.switch_pet",
            &args,
            state.mode,
            state.mcp_bridge_enabled,
            at,
        )?;

        let previous_pet = self
            .db
            .active_pet()
            .ok()
            .map(|p| p.pet_id)
            .or_else(|| Some(state.active_pet.clone()));

        self.driver.switch_pet(target_id).await?;

        // Mandatory VerificationGate readback from SQLite active pet.
        let active_after = self.db.active_pet().ok().map(|p| p.pet_id);
        let spec = VerificationSpec {
            kind: VerificationKind::PostConditionReadback,
            expected: json!({ "active_pet": target_id }),
            strict: true,
        };
        let passed = active_after.as_deref() == Some(target_id);
        let verified = VerificationResult {
            passed,
            class: if passed {
                VerificationClass::SystemInferred
            } else {
                VerificationClass::Unverifiable
            },
            evidence: format!("active_pet={active_after:?}, expected={target_id}"),
            checked_at_ms: now(),
        };
        if !VerificationGate::accepts(&spec, &verified) {
            return Err(BridgeError::Internal(
                "verification gate failed for switch_pet".into(),
            ));
        }

        let _ = audit(
            &self.db,
            "mcp_bridge",
            Severity::Info,
            "hermes mcp switched active pet",
            json!({
                "tool": "switch_pet",
                "previous_pet": previous_pet,
                "active_pet": target_id,
                "verified": true,
            }),
        );

        Ok(SwitchPetResult {
            active_pet: pet_id,
            previous_pet,
            message: format!("已切换到{}。", pet_display_name(target_id)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ensure_default_workspace_seed, RuleScheduleState};
    use pet_security::{GrantDecision, GrantScope, PermissionGrantRecord, PermissionGrantStore};
    use std::sync::Mutex;

    struct FakeDriver {
        db: Arc<MemoryDb>,
        paused_until: Mutex<Option<i64>>,
        enabled: Mutex<bool>,
    }

    impl FakeDriver {
        fn new(db: Arc<MemoryDb>) -> Self {
            Self {
                db,
                paused_until: Mutex::new(None),
                enabled: Mutex::new(true),
            }
        }
    }

    #[async_trait]
    impl DirectorBridgeDriver for FakeDriver {
        async fn bridge_state(&self) -> Result<DirectorBridgeState, BridgeError> {
            let pet = self
                .db
                .active_pet()
                .map_err(|e| BridgeError::Internal(e.to_string()))?;
            let rules = self
                .db
                .list_rules(false)
                .map_err(|e| BridgeError::Internal(e.to_string()))?;
            let reminders = rules
                .into_iter()
                .map(|r| RuleScheduleSummary {
                    rule_id: r.id,
                    rule_type: r.rule_type,
                    title: r.title,
                    enabled: r.enabled,
                    interval_minutes: r
                        .schedule_json
                        .get("minutes")
                        .and_then(Value::as_u64)
                        .map(|m| m as u32),
                    credited_ms: 0,
                    interval_ms: None,
                    next_due_ms: r.next_due_ms,
                    remaining_ms: None,
                    state: RuleScheduleState::Scheduled,
                    work_schedule: None,
                    snooze_until_ms: None,
                    triggered_today: 0,
                    confirmed_today: 0,
                    inferred_today: 0,
                    countdown_today: 0,
                    skipped_today: 0,
                })
                .collect();
            Ok(DirectorBridgeState {
                active_pet: pet.pet_id,
                mode: InterventionMode::Standard,
                paused_until_ms: *self.paused_until.lock().unwrap(),
                reminders,
                mcp_bridge_enabled: *self.enabled.lock().unwrap(),
            })
        }

        async fn create_rule(&self, edit: ReminderEdit) -> Result<String, BridgeError> {
            create_rule_in_db(&self.db, edit, now())
        }

        async fn pause_reminders(&self, preset: AgentPausePreset) -> Result<i64, BridgeError> {
            let add_ms = match preset {
                AgentPausePreset::Minutes30 => 30 * 60_000,
                AgentPausePreset::Hours2 => 120 * 60_000,
                AgentPausePreset::RestOfToday => 240 * 60_000,
            };
            let until = now() + add_ms;
            *self.paused_until.lock().unwrap() = Some(until);
            Ok(until)
        }

        async fn resume_reminders(&self) -> Result<(), BridgeError> {
            *self.paused_until.lock().unwrap() = None;
            Ok(())
        }

        async fn switch_pet(&self, pet_id: &str) -> Result<(), BridgeError> {
            self.db
                .activate_pet(pet_id, now())
                .map_err(|e| BridgeError::Internal(e.to_string()))
        }
    }

    #[tokio::test]
    async fn all_five_tools_execute_with_verification_and_permission_enforcement() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(MemoryDb::open(dir.path().join("memory.db")).unwrap());
        ensure_default_workspace_seed(&db, now()).unwrap();
        let driver = Arc::new(FakeDriver::new(db.clone()));
        let bridge = AgentPetControlBridge::new(db.clone(), driver.clone());

        // 1. pet_status
        let st = bridge.pet_status().await.unwrap();
        assert_eq!(st.active_pet, "pikachu");
        assert!(!st.paused);

        // 2. create_reminder + SQLite VerificationGate readback
        let created = bridge
            .create_reminder(CreateReminderInput {
                title: "喝温水".into(),
                kind: "drink_water".into(),
                interval_minutes: 45,
                work_schedule: Some(WorkScheduleInput {
                    start_hour: 9,
                    end_hour: 18,
                    days_of_week: vec![1, 2, 3, 4, 5],
                }),
            })
            .await
            .unwrap();
        assert_eq!(created.title, "喝温水");
        assert_eq!(created.kind, "drink_water");
        assert_eq!(created.interval_minutes, 45);
        assert!(db.rule(&created.id).is_ok());

        // 3. list_reminders reflects persisted rule
        let list = bridge.list_reminders().await.unwrap();
        assert!(list.rules.iter().any(|r| r.id == created.id));

        // 4. pause_reminders & resume
        let paused = bridge
            .pause_reminders(McpPausePreset::ThirtyMinutes)
            .await
            .unwrap();
        assert!(paused.paused);
        assert!(paused.paused_until.is_some());

        let resumed = bridge
            .pause_reminders(McpPausePreset::Resume)
            .await
            .unwrap();
        assert!(!resumed.paused);
        assert!(resumed.paused_until.is_none());

        // 5. switch_pet + SQLite active_pet readback
        let switched = bridge.switch_pet(PetKind::Gengar).await.unwrap();
        assert_eq!(switched.active_pet, PetKind::Gengar);
        assert_eq!(switched.previous_pet.as_deref(), Some("pikachu"));
        assert_eq!(db.active_pet().unwrap().pet_id, "gengar");

        // Disabled bridge must refuse calls
        *driver.enabled.lock().unwrap() = false;
        assert!(bridge.pet_status().await.is_err());
        *driver.enabled.lock().unwrap() = true;

        // Explicit PermissionGateway deny grant must refuse tool
        db.save_grant(&PermissionGrantRecord {
            id: "deny-switch".into(),
            scope_type: GrantScope::Tool,
            scope_pattern: "hermes.mcp.switch_pet".into(),
            risk_level: RiskLevel::L0,
            decision: GrantDecision::Deny,
            note: Some("test deny".into()),
            expires_at_ms: None,
            created_at_ms: 0,
        })
        .unwrap();
        assert!(bridge.switch_pet(PetKind::Pikachu).await.is_err());

        // Audit trail recorded for mutating calls
        let audits = db.recent_audit_events("mcp_bridge", 20).unwrap();
        assert!(audits.len() >= 3);
    }

    #[test]
    fn formats_iso_utc_timestamps() {
        assert_eq!(format_epoch_ms_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            format_epoch_ms_iso(1_735_689_600_000),
            "2025-01-01T00:00:00Z"
        );
    }
}
