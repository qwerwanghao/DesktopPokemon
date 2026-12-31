use super::*;
use pet_memory::{Origin, RuleType::*};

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
    fn limits(self) -> (i64, Rung, bool) {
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

// Reminder intervals are measured in observed active time. Stand-up additionally
// loses its credit after a sustained absence. Custom schedules use wall time.
#[derive(Default)]
pub(super) struct Scheduler {
    credited: HashMap<String, u64>,
    last_sitting: u64,
}

fn interval(rule: &Rule) -> Option<u64> {
    let schedule = &rule.schedule_json;
    let ms = if let Some(value) = schedule.get("interval_ms") {
        value.as_u64()?
    } else if let Some(value) = schedule.get("minutes") {
        value.as_u64()?.checked_mul(60_000)?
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

impl Scheduler {
    pub fn observe(&mut self, sitting: u64, rules: &[Rule]) {
        let delta = sitting.saturating_sub(self.last_sitting);
        self.last_sitting = sitting;
        self.credited
            .retain(|id, _| rules.iter().any(|r| &r.id == id));
        for rule in rules {
            let credit = self.credited.entry(rule.id.clone()).or_default();
            *credit = credit.saturating_add(delta);
            if rule.rule_type == StandUp {
                *credit = (*credit).min(sitting);
            }
        }
    }

    pub fn due(&self, rules: Vec<Rule>, now: i64) -> Option<Rule> {
        rules
            .into_iter()
            .filter(|rule| {
                if rule.next_due_ms.is_some_and(|at| now < at) {
                    return false;
                }
                match rule.rule_type {
                    CustomCondition => {
                        rule.schedule_json["condition"] == "active_minutes"
                            && interval(rule).is_some_and(|ms| self.credited[&rule.id] >= ms)
                    }
                    CustomSchedule => {
                        rule.next_due_ms.is_some()
                            || interval(rule).is_some_and(|ms| {
                                now >= rule
                                    .last_triggered_ms
                                    .unwrap_or(rule.created_at_ms)
                                    .saturating_add_unsigned(ms)
                            })
                    }
                    _ => interval(rule).is_some_and(|ms| self.credited[&rule.id] >= ms),
                }
            })
            .min_by_key(|r| (r.last_triggered_ms, r.next_due_ms))
    }

    pub fn triggered(&mut self, db: &MemoryDb, rule: &mut Rule, now: i64) -> Result<()> {
        let repeat = rule.schedule_json["repeat"].as_bool().unwrap_or(true);
        rule.last_triggered_ms = Some(now);
        rule.updated_at_ms = now;
        rule.next_due_ms = interval(rule)
            .filter(|_| repeat)
            .map(|ms| now.saturating_add_unsigned(ms));
        rule.enabled = rule.next_due_ms.is_some();
        db.save_rule(rule)?;
        self.credited.remove(&rule.id);
        Ok(())
    }
}

pub(super) struct Reminder {
    pub task: Task,
    pub run: TaskRun,
    pub rule: Rule,
    pub policy: DirectorPolicy,
    pub cap: Rung,
    pub grace: i64,
    pub next_step: i64,
    pub quiet: bool,
    pub prompt_pending: bool,
    pub rest: Option<RestObservationWindow>,
    pub overlay_since: Option<i64>,
    pub duration: u64,
    pub cancel: CancellationToken,
}

impl Reminder {
    pub fn new(
        rule: Rule,
        pet: &str,
        global: DirectorPolicy,
        sample: &PresenceSnapshot,
        quiet: bool,
    ) -> Self {
        let now = sample.now_ms;
        let policy = DirectorPolicy {
            mode: rule.intervention_mode.unwrap_or(global.mode),
            ..global
        };
        let (grace, cap, reset) = policy.limits();
        let cap = cap
            .min(global.limits().1)
            .min([R0, R1, R2, R3, R4][rule.max_escalation_rung.clamp(0, 4) as usize]);
        let duration = rule.verification_json["duration_ms"]
            .as_u64()
            .filter(|&d| d > 0)
            .unwrap_or(if rule.rule_type == LookAway {
                20_000
            } else {
                180_000
            });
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
            policy,
            cap,
            grace,
            next_step: now.saturating_add(grace),
            quiet,
            prompt_pending: false,
            rest,
            overlay_since: None,
            duration,
            cancel: CancellationToken::new(),
        }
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
}
