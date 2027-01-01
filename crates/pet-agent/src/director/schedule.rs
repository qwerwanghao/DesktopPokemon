use super::*;
use pet_memory::{Origin, RuleType::*, RunStatus, Task, TaskStatus};
use serde::{Deserialize, Serialize};

const DAY_MS: i64 = 86_400_000;
const MINUTE_MS: i64 = 60_000;
const LOOKAHEAD_MS: u64 = 120_000;
const MIN_COALESCE_INTERVAL_MS: u64 = 600_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeWindow {
    pub start_minute: u16,
    pub end_minute: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkSchedule {
    /// ISO weekday numbers: 1 = Monday .. 7 = Sunday.
    pub days: Vec<u8>,
    pub windows: Vec<TimeWindow>,
}

fn day_time_from_context(now_ms: i64, ctx: DirectorContext) -> (u64, u16, i64) {
    let cur_min = u16::from(ctx.local_hour) * 60 + u16::from(ctx.local_minute);
    let sub_ms = now_ms
        .saturating_add(ctx.utc_offset_ms)
        .rem_euclid(MINUTE_MS);
    (ctx.day_bucket, cur_min, sub_ms)
}

fn shifted_day_time(now_ms: i64, target_ms: i64, ctx: DirectorContext) -> (u64, u16, i64) {
    let (base_day, base_min, base_sub) = day_time_from_context(now_ms, ctx);
    let base_total_ms = (i128::from(base_day) * 1440 + i128::from(base_min))
        * i128::from(MINUTE_MS)
        + i128::from(base_sub);
    let target_total_ms = base_total_ms + i128::from(target_ms) - i128::from(now_ms);
    let total_min = target_total_ms.div_euclid(i128::from(MINUTE_MS));
    let sub_ms = target_total_ms.rem_euclid(i128::from(MINUTE_MS)) as i64;
    let day = total_min.div_euclid(1440).max(0) as u64;
    let minute = total_min.rem_euclid(1440) as u16;
    (day, minute, sub_ms)
}

fn iso_weekday(day_bucket: u64) -> u8 {
    // 1970-01-01 (day_bucket 0) was Thursday (4).
    ((day_bucket + 3) % 7) as u8 + 1
}

pub(super) fn local_day_start_ms(now_ms: i64, ctx: DirectorContext) -> i64 {
    let (_, cur_min, sub_ms) = day_time_from_context(now_ms, ctx);
    now_ms
        .saturating_sub(i64::from(cur_min) * MINUTE_MS)
        .saturating_sub(sub_ms)
}

impl WorkSchedule {
    pub fn validate_and_normalize(&mut self) -> Result<()> {
        if self.days.is_empty() || self.days.iter().any(|&d| !(1..=7).contains(&d)) {
            return Err(MemoryError::Invalid("work schedule days"));
        }
        self.days.sort_unstable();
        self.days.dedup();
        if self.windows.is_empty() || self.windows.len() > 6 {
            return Err(MemoryError::Invalid("work schedule windows"));
        }
        for w in &self.windows {
            if w.start_minute >= w.end_minute || w.end_minute > 1440 {
                return Err(MemoryError::Invalid("work schedule window range"));
            }
        }
        self.windows.sort_by_key(|w| (w.start_minute, w.end_minute));
        for pair in self.windows.windows(2) {
            if pair[0].end_minute > pair[1].start_minute {
                return Err(MemoryError::Invalid("overlapping work schedule windows"));
            }
        }
        Ok(())
    }

    pub fn is_active_at(&self, ctx: DirectorContext) -> bool {
        let wd = iso_weekday(ctx.day_bucket);
        if !self.days.contains(&wd) {
            return false;
        }
        let cur_min = u16::from(ctx.local_hour) * 60 + u16::from(ctx.local_minute);
        self.windows
            .iter()
            .any(|w| w.start_minute <= cur_min && cur_min < w.end_minute)
    }

    pub fn next_active_start_ms(&self, now_ms: i64, ctx: DirectorContext) -> Option<i64> {
        self.next_active_start_from(now_ms, now_ms, ctx)
    }

    fn next_active_start_from(
        &self,
        target_ms: i64,
        now_ms: i64,
        ctx: DirectorContext,
    ) -> Option<i64> {
        let (day, cur_min, sub_ms) = shifted_day_time(now_ms, target_ms, ctx);
        let wd = iso_weekday(day);
        if self.days.contains(&wd)
            && self
                .windows
                .iter()
                .any(|w| w.start_minute <= cur_min && cur_min < w.end_minute)
        {
            return Some(target_ms);
        }
        for offset in 0..=7_u64 {
            if !self.days.contains(&iso_weekday(day + offset)) {
                continue;
            }
            for w in &self.windows {
                if offset == 0 && w.start_minute <= cur_min {
                    continue;
                }
                let delta_min =
                    offset as i64 * 1440 + i64::from(w.start_minute) - i64::from(cur_min);
                return Some(
                    target_ms
                        .saturating_add(delta_min * MINUTE_MS)
                        .saturating_sub(sub_ms),
                );
            }
        }
        None
    }

    pub fn project_active_due_ms(
        &self,
        now_ms: i64,
        start_ms: i64,
        remaining_ms: u64,
        ctx: DirectorContext,
    ) -> Option<i64> {
        let mut cursor = start_ms.max(now_ms);
        if remaining_ms == 0 {
            return self.next_active_start_from(cursor, now_ms, ctx);
        }
        let mut rem = remaining_ms;
        for _ in 0..100 {
            let (cur_day, cur_min, cur_sub) = shifted_day_time(now_ms, cursor, ctx);
            let mut found = None;
            'search: for offset in 0..=14_u64 {
                if !self.days.contains(&iso_weekday(cur_day + offset)) {
                    continue;
                }
                for w in &self.windows {
                    if offset == 0 && w.end_minute <= cur_min {
                        continue;
                    }
                    found = Some((offset, *w));
                    break 'search;
                }
            }
            let (offset, w) = found?;
            if offset == 0 && w.start_minute <= cur_min {
                let avail_ms = (u64::from(w.end_minute - cur_min) * MINUTE_MS as u64)
                    .saturating_sub(cur_sub as u64);
                if rem <= avail_ms {
                    return Some(cursor.saturating_add_unsigned(rem));
                }
                rem -= avail_ms;
                cursor = cursor.saturating_add_unsigned(avail_ms);
            } else {
                let delta_min =
                    offset as i64 * 1440 + i64::from(w.start_minute) - i64::from(cur_min);
                cursor = cursor
                    .saturating_add(delta_min * MINUTE_MS)
                    .saturating_sub(cur_sub);
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PausePreset {
    Minutes30,
    Hours2,
    RestOfToday,
}

impl PausePreset {
    pub fn until_ms(self, now_ms: i64, ctx: DirectorContext) -> i64 {
        match self {
            Self::Minutes30 => now_ms.saturating_add(30 * MINUTE_MS),
            Self::Hours2 => now_ms.saturating_add(120 * MINUTE_MS),
            Self::RestOfToday => {
                let day_start = local_day_start_ms(now_ms, ctx);
                let midnight = day_start.saturating_add(DAY_MS);
                if midnight <= now_ms {
                    now_ms.saturating_add(MINUTE_MS)
                } else {
                    midnight
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectorPolicy {
    pub mode: InterventionMode,
    pub custom: CustomPolicy,
    pub custom_grace_ms: i64,
    pub volume_dim_percent: u8,
    pub allow_media_pause: bool,
    pub allow_overlay: bool,
    pub custom_reset_timer: bool,
}

impl Default for DirectorPolicy {
    fn default() -> Self {
        Self {
            mode: InterventionMode::Standard,
            custom: CustomPolicy::default(),
            custom_grace_ms: 300_000,
            volume_dim_percent: 50,
            allow_media_pause: true,
            allow_overlay: true,
            custom_reset_timer: false,
        }
    }
}

impl DirectorPolicy {
    pub(super) fn limits(self) -> (i64, Rung, bool) {
        use InterventionMode::*;
        match self.mode {
            Gentle => (600_000, R1, false),
            Standard => (300_000, R3, false),
            Strict => (180_000, R3, true),
            SelfDiscipline => (90_000, R4, true),
            Dnd => (i64::MAX, R0, false),
            Custom => (
                self.custom_grace_ms.max(1),
                if self.allow_overlay {
                    self.custom.max_rung
                } else {
                    self.custom.max_rung.min(R2)
                },
                self.custom_reset_timer,
            ),
        }
    }
}

pub(super) fn snooze_until(rule: &Rule) -> Option<i64> {
    rule.schedule_json
        .get("snooze_until_ms")
        .and_then(Value::as_i64)
}

pub(super) fn set_snooze_until(rule: &mut Rule, until: Option<i64>) {
    if !rule.schedule_json.is_object() {
        rule.schedule_json = json!({});
    }
    if let Some(obj) = rule.schedule_json.as_object_mut() {
        match until {
            Some(ts) => {
                obj.insert("snooze_until_ms".into(), json!(ts));
            }
            None => {
                obj.remove("snooze_until_ms");
            }
        }
    }
}

pub(super) fn parse_work_schedule(rule: &Rule) -> Option<WorkSchedule> {
    let raw = rule.schedule_json.get("work_schedule")?;
    if raw.is_null() {
        return None;
    }
    let mut schedule = serde_json::from_value::<WorkSchedule>(raw.clone()).ok()?;
    schedule.validate_and_normalize().ok()?;
    Some(schedule)
}

pub(super) fn rule_interval_ms(rule: &Rule) -> Option<u64> {
    let schedule = &rule.schedule_json;
    let ms = if let Some(value) = schedule.get("interval_ms") {
        value.as_u64()?
    } else if let Some(value) = schedule.get("minutes") {
        value.as_u64()?.checked_mul(MINUTE_MS as u64)?
    } else {
        match rule.rule_type {
            DrinkWater => 3_600_000,
            StandUp => 2_700_000,
            LookAway => 1_200_000,
            _ => return None,
        }
    };
    (ms > 0).then_some(ms)
}

pub(super) fn rule_interval_minutes(rule: &Rule) -> Option<u32> {
    rule_interval_ms(rule).map(|ms| (ms / MINUTE_MS as u64).max(1) as u32)
}

pub(super) fn rule_duration_ms(rule: &Rule) -> u64 {
    rule.verification_json["duration_ms"]
        .as_u64()
        .filter(|&d| d > 0)
        .unwrap_or(if rule.rule_type == LookAway {
            20_000
        } else {
            180_000
        })
}

fn rule_priority(rule_type: RuleType) -> u8 {
    match rule_type {
        DrinkWater => 0,
        StandUp => 1,
        LookAway => 2,
        CustomCondition => 3,
        CustomSchedule => 4,
    }
}

// Reminder intervals are measured in observed active time. Stand-up additionally
// loses its credit after a sustained absence. Custom schedules use wall time.
#[derive(Default)]
pub(super) struct Scheduler {
    credited: HashMap<String, u64>,
    last_sitting: u64,
}

pub(super) struct RuleEstimate {
    pub credited_ms: u64,
    pub interval_ms: Option<u64>,
    pub next_due_ms: Option<i64>,
    pub remaining_ms: Option<u64>,
    pub state: RuleScheduleState,
    pub work_schedule: Option<WorkSchedule>,
    pub snooze_until_ms: Option<i64>,
}

impl Scheduler {
    pub fn observe(&mut self, sitting: u64, rules: &[Rule], ctx: DirectorContext, paused: bool) {
        let delta = sitting.saturating_sub(self.last_sitting);
        self.last_sitting = sitting;
        self.credited
            .retain(|id, _| rules.iter().any(|r| &r.id == id));
        for rule in rules {
            let credit = self.credited.entry(rule.id.clone()).or_default();
            if paused || snooze_until(rule).is_some() {
                continue;
            }
            if parse_work_schedule(rule).is_some_and(|ws| !ws.is_active_at(ctx)) {
                continue;
            }
            *credit = credit.saturating_add(delta);
            if rule.rule_type == StandUp {
                *credit = (*credit).min(sitting);
            }
        }
    }

    pub fn due_batch(
        &self,
        rules: &[Rule],
        now: i64,
        ctx: DirectorContext,
        exclude_ids: &[&str],
        allow_lookahead: bool,
    ) -> Vec<Rule> {
        if rules.is_empty() {
            return Vec::new();
        }
        let mut due: Vec<Rule> = rules
            .iter()
            .filter(|rule| {
                if exclude_ids.contains(&rule.id.as_str()) {
                    return false;
                }
                if parse_work_schedule(rule).is_some_and(|ws| !ws.is_active_at(ctx)) {
                    return false;
                }
                if let Some(until) = snooze_until(rule) {
                    return now >= until;
                }
                if rule.next_due_ms.is_some_and(|at| now < at) {
                    return false;
                }
                let credited = self.credited.get(&rule.id).copied().unwrap_or(0);
                match rule.rule_type {
                    CustomCondition => {
                        rule.schedule_json["condition"] == "active_minutes"
                            && rule_interval_ms(rule).is_some_and(|ms| credited >= ms)
                    }
                    CustomSchedule => {
                        rule.next_due_ms.is_some()
                            || rule_interval_ms(rule).is_some_and(|ms| {
                                now >= rule
                                    .last_triggered_ms
                                    .unwrap_or(rule.created_at_ms)
                                    .saturating_add_unsigned(ms)
                            })
                    }
                    _ => rule_interval_ms(rule).is_some_and(|ms| credited >= ms),
                }
            })
            .cloned()
            .collect();
        if due.is_empty() {
            return due;
        }
        due.sort_by_key(|r| {
            (
                rule_priority(r.rule_type),
                r.last_triggered_ms,
                r.next_due_ms,
                r.id.clone(),
            )
        });
        if allow_lookahead {
            let primary_dnd = due[0].intervention_mode == Some(InterventionMode::Dnd);
            let lookahead: Vec<Rule> = rules
                .iter()
                .filter(|rule| {
                    if exclude_ids.contains(&rule.id.as_str())
                        || due.iter().any(|d| d.id == rule.id)
                        || snooze_until(rule).is_some()
                        || rule.rule_type == CustomSchedule
                        || rule.schedule_json["repeat"].as_bool() == Some(false)
                        || (rule.intervention_mode == Some(InterventionMode::Dnd)) != primary_dnd
                    {
                        return false;
                    }
                    if parse_work_schedule(rule).is_some_and(|ws| !ws.is_active_at(ctx)) {
                        return false;
                    }
                    if rule.rule_type == CustomCondition
                        && rule.schedule_json["condition"] != "active_minutes"
                    {
                        return false;
                    }
                    let Some(ms) = rule_interval_ms(rule) else {
                        return false;
                    };
                    if ms < MIN_COALESCE_INTERVAL_MS {
                        return false;
                    }
                    if rule
                        .next_due_ms
                        .is_some_and(|at| at > now.saturating_add_unsigned(LOOKAHEAD_MS))
                    {
                        return false;
                    }
                    let credited = self.credited.get(&rule.id).copied().unwrap_or(0);
                    ms.saturating_sub(credited) <= LOOKAHEAD_MS
                })
                .cloned()
                .collect();
            due.extend(lookahead);
            due.sort_by_key(|r| {
                (
                    rule_priority(r.rule_type),
                    r.last_triggered_ms,
                    r.next_due_ms,
                    r.id.clone(),
                )
            });
        }
        due
    }

    pub fn triggered(&mut self, db: &MemoryDb, rule: &mut Rule, now: i64) -> Result<()> {
        let repeat = rule.schedule_json["repeat"].as_bool().unwrap_or(true);
        set_snooze_until(rule, None);
        rule.last_triggered_ms = Some(now);
        rule.updated_at_ms = now;
        rule.next_due_ms = rule_interval_ms(rule)
            .filter(|_| repeat)
            .map(|ms| now.saturating_add_unsigned(ms));
        rule.enabled = rule.next_due_ms.is_some();
        db.save_rule(rule)?;
        self.credited.remove(&rule.id);
        Ok(())
    }

    pub fn snoozed(&mut self, db: &MemoryDb, rule: &mut Rule, until: i64, now: i64) -> Result<()> {
        rule.enabled = true;
        rule.next_due_ms = Some(until);
        set_snooze_until(rule, Some(until));
        rule.updated_at_ms = now;
        db.save_rule(rule)?;
        self.credited.remove(&rule.id);
        Ok(())
    }

    pub fn estimate_rule(
        &self,
        rule: &Rule,
        now: i64,
        ctx: DirectorContext,
        paused_until: Option<i64>,
        is_active: bool,
    ) -> RuleEstimate {
        let credited_ms = self.credited.get(&rule.id).copied().unwrap_or(0);
        let interval_ms = rule_interval_ms(rule);
        let work_schedule = parse_work_schedule(rule);
        let snooze_until_ms = snooze_until(rule);
        if !rule.enabled {
            return RuleEstimate {
                credited_ms,
                interval_ms,
                next_due_ms: None,
                remaining_ms: None,
                state: RuleScheduleState::Disabled,
                work_schedule,
                snooze_until_ms: None,
            };
        }
        if is_active {
            return RuleEstimate {
                credited_ms,
                interval_ms,
                next_due_ms: Some(now),
                remaining_ms: Some(0),
                state: RuleScheduleState::ActiveNow,
                work_schedule,
                snooze_until_ms,
            };
        }
        let pause_floor = paused_until.filter(|&p| p > now);
        let ws_active = work_schedule.as_ref().is_none_or(|ws| ws.is_active_at(ctx));
        let (next_due_ms, state) = if let Some(until) = snooze_until_ms {
            let floor = until.max(pause_floor.unwrap_or(until));
            let projected = match &work_schedule {
                Some(ws) => ws.next_active_start_from(floor, now, ctx),
                None => Some(floor),
            };
            let state = if pause_floor.is_some_and(|p| p > until) {
                RuleScheduleState::Paused
            } else {
                RuleScheduleState::Snoozed
            };
            (projected, state)
        } else if rule.rule_type == CustomSchedule {
            let target = rule.next_due_ms.or_else(|| {
                interval_ms.map(|ms| {
                    rule.last_triggered_ms
                        .unwrap_or(rule.created_at_ms)
                        .saturating_add_unsigned(ms)
                })
            });
            let projected = target.and_then(|t| {
                let floor = t.max(now).max(pause_floor.unwrap_or(now));
                match &work_schedule {
                    Some(ws) => ws.next_active_start_from(floor, now, ctx),
                    None => Some(floor),
                }
            });
            let state = if pause_floor.is_some() {
                RuleScheduleState::Paused
            } else if !ws_active {
                RuleScheduleState::OutsideSchedule
            } else {
                RuleScheduleState::Scheduled
            };
            (projected, state)
        } else {
            let start = now.max(pause_floor.unwrap_or(now));
            let projected = interval_ms.and_then(|ms| {
                let remaining_active = ms.saturating_sub(credited_ms);
                let by_active = match &work_schedule {
                    Some(ws) => ws.project_active_due_ms(now, start, remaining_active, ctx),
                    None => Some(start.saturating_add_unsigned(remaining_active)),
                };
                match (by_active, rule.next_due_ms) {
                    (Some(a), Some(wall)) if wall > a => match &work_schedule {
                        Some(ws) => ws.next_active_start_from(wall.max(start), now, ctx),
                        None => Some(wall.max(start)),
                    },
                    (a, _) => a,
                }
            });
            let state = if pause_floor.is_some() {
                RuleScheduleState::Paused
            } else if !ws_active {
                RuleScheduleState::OutsideSchedule
            } else {
                RuleScheduleState::Scheduled
            };
            (projected, state)
        };
        let remaining_ms = next_due_ms.map(|due| due.saturating_sub(now).max(0) as u64);
        RuleEstimate {
            credited_ms,
            interval_ms,
            next_due_ms,
            remaining_ms,
            state,
            work_schedule,
            snooze_until_ms,
        }
    }
}

pub(super) struct ReminderItem {
    pub task: Task,
    pub run: TaskRun,
    pub rule: Rule,
    pub prompt_pending: bool,
    pub rest: Option<RestObservationWindow>,
    pub duration: u64,
}

impl ReminderItem {
    pub fn new(rule: Rule, pet: &str, reset: bool, sample: &PresenceSnapshot) -> Self {
        let now = sample.now_ms;
        let duration = rule_duration_ms(&rule);
        let rest = (rule.rule_type == StandUp).then(|| {
            let mut window = RestObservationWindow::new(duration, reset);
            window.observe(sample);
            window
        });
        let task = Task {
            id: crate::uid(),
            idempotency_key: None,
            origin: Origin::RuleTrigger,
            rule_id: Some(rule.id.clone()),
            pet_id: Some(pet.to_owned()),
            goal: rule.title.clone(),
            status: TaskStatus::Running,
            verification_class: None,
            created_at_ms: now,
            updated_at_ms: now,
        };
        let run = TaskRun {
            id: crate::uid(),
            task_id: task.id.clone(),
            attempt_no: 1,
            plan_json: None,
            status: RunStatus::Running,
            verification_class: None,
            verification_detail: None,
            escalation_rung: 0,
            error_code: None,
            error_message: None,
            started_at_ms: now,
            finished_at_ms: None,
        };
        Self {
            task,
            run,
            rule,
            prompt_pending: false,
            rest,
            duration,
        }
    }

    pub fn settled(&self) -> bool {
        self.run.finished_at_ms.is_some()
    }

    pub fn needs_attention(&self) -> bool {
        !self.settled() && self.run.verification_class.is_none()
    }

    pub fn checkpoint(&mut self, db: &MemoryDb, now: i64) -> Result<()> {
        self.task.updated_at_ms = now;
        self.task.verification_class = self.run.verification_class;
        let ev = audit_event(
            now,
            "reminder",
            Severity::Info,
            "reminder checkpoint",
            json!({"run_id": self.run.id,"rung": self.run.escalation_rung,"class":self.run.verification_class}),
        );
        db.save_agent_checkpoint(&self.task, &self.run, &ev)
    }

    pub fn classify(&mut self, class: VerificationClass, confidence: Option<f64>, now: i64) {
        self.run.verification_class = Some(class);
        self.run.verification_detail =
            confidence.map(|c| json!({"confidence":c,"needs_user_confirm":true}).to_string());
        (self.task.status, self.run.status) = match class {
            SystemInferred => (TaskStatus::Verifying, RunStatus::Verifying),
            Skipped => (TaskStatus::Cancelled, RunStatus::Cancelled),
            UserConfirmed | CountdownCompleted => (TaskStatus::Completed, RunStatus::Completed),
            _ => (TaskStatus::Failed, RunStatus::Failed),
        };
        if class != SystemInferred {
            self.run.finished_at_ms = Some(now);
        }
    }

    pub fn cancel_unrecorded(
        &mut self,
        db: &MemoryDb,
        summary: &str,
        detail: Value,
        now: i64,
    ) -> Result<()> {
        self.task.status = TaskStatus::Cancelled;
        self.task.verification_class = None;
        self.task.updated_at_ms = now;
        self.run.status = RunStatus::Cancelled;
        self.run.verification_class = None;
        self.run.verification_detail = Some(detail.to_string());
        self.run.finished_at_ms = Some(now);
        let ev = audit_event(
            now,
            "reminder",
            Severity::Info,
            summary,
            json!({"run_id": self.run.id, "rule_id": self.rule.id, "detail": detail}),
        );
        db.save_agent_checkpoint(&self.task, &self.run, &ev)
    }

    pub fn finish_inference(&mut self, db: &MemoryDb, now: i64) -> Result<()> {
        self.task.status = TaskStatus::CompletedWithFallback;
        self.run.status = RunStatus::CompletedWithFallback;
        self.run.finished_at_ms = Some(now);
        self.checkpoint(db, now)
    }
}

pub(super) struct ActiveBatch {
    pub items: Vec<ReminderItem>,
    pub policy: DirectorPolicy,
    pub cap: Rung,
    pub grace: i64,
    pub next_step: i64,
    pub quiet: bool,
    pub escalation_rung: i64,
    pub overlay_since: Option<i64>,
    pub overlay_run_id: Option<String>,
    pub overlay_duration: u64,
    pub rest_started: bool,
    pub cancel: CancellationToken,
}

impl ActiveBatch {
    pub fn item_cap(rule: &Rule, global: DirectorPolicy) -> (DirectorPolicy, Rung, i64, bool) {
        let policy = DirectorPolicy {
            mode: rule.intervention_mode.unwrap_or(global.mode),
            ..global
        };
        let (grace, cap, reset) = policy.limits();
        let cap = cap
            .min(global.limits().1)
            .min([R0, R1, R2, R3, R4][rule.max_escalation_rung.clamp(0, 4) as usize]);
        (policy, cap, grace, reset)
    }

    pub fn new(
        first_item: ReminderItem,
        policy: DirectorPolicy,
        cap: Rung,
        grace: i64,
        now: i64,
        quiet: bool,
    ) -> Self {
        Self {
            items: vec![first_item],
            policy,
            cap,
            grace,
            next_step: now.saturating_add(grace),
            quiet,
            escalation_rung: 0,
            overlay_since: None,
            overlay_run_id: None,
            overlay_duration: 180_000,
            rest_started: false,
            cancel: CancellationToken::new(),
        }
    }

    pub fn append_item(&mut self, item: ReminderItem, item_cap: Rung) {
        self.cap = self.cap.min(item_cap);
        self.items.push(item);
        self.items
            .sort_by_key(|i| (rule_priority(i.rule.rule_type), i.run.started_at_ms));
    }

    pub fn primary_item(&self) -> &ReminderItem {
        self.items
            .iter()
            .find(|i| i.needs_attention())
            .or_else(|| self.items.iter().find(|i| !i.settled()))
            .unwrap_or(&self.items[0])
    }

    pub fn bubble_text(&self) -> String {
        if self.items.len() == 1 {
            self.items[0].rule.title.clone()
        } else {
            "休息一下吧！".into()
        }
    }

    pub fn all_settled(&self) -> bool {
        self.items.iter().all(ReminderItem::settled)
    }

    pub fn any_needs_attention(&self) -> bool {
        self.items.iter().any(ReminderItem::needs_attention)
    }

    pub fn overlay_target(&self) -> (&str, u64) {
        let target = self
            .items
            .iter()
            .find(|i| i.needs_attention() && i.rule.rule_type == LookAway)
            .unwrap_or_else(|| self.primary_item());
        (&target.run.id, target.duration)
    }

    pub fn run_ids(&self) -> Vec<String> {
        self.items.iter().map(|i| i.run.id.clone()).collect()
    }

    pub fn sync_escalation_rung(&mut self, db: &MemoryDb, now: i64) -> Result<()> {
        for item in &mut self.items {
            if item.needs_attention() {
                item.run.escalation_rung = self.escalation_rung;
                item.checkpoint(db, now)?;
            }
        }
        Ok(())
    }
}
