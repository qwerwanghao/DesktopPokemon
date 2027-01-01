//! [V1-Must] Local scheduler. Drive from a background task, never the UI
//! thread (typed SQLite repositories are synchronous). No planner dependency.
//! Rules accept schedule_json.minutes or interval_ms, optional repeat,
//! optional work_schedule, and verification_json.duration_ms. Custom schedules
//! can also use next_due_ms alone for a one-shot reminder. Rule text is display
//! data, never executable.
mod desktop;
mod workspace;
pub use workspace::*;
mod schedule;
use desktop::Desktop;
use schedule::{
    local_day_start_ms, parse_work_schedule, rule_interval_minutes, ActiveBatch, ReminderItem,
    Scheduler,
};
pub use schedule::{DirectorPolicy, PausePreset, TimeWindow, WorkSchedule};

use crate::{AgentRuntime, Resource};
use pet_behavior::{BehaviorContext, BehaviorDirective, BehaviorEngine, BehaviorEvent, PetSpecies};
use pet_core::{
    InterventionMode,
    PresenceState::*,
    VerificationClass::{self, *},
};
use pet_memory::{
    AuditEvent, MemoryDb, MemoryError, PetState, PresenceSession, Rule, RuleType, Severity,
    TaskRun, TodayRuleStats,
};
use pet_platform::PlatformAdapter;
use pet_presence::{
    LookAwayStatus, PresenceEngine, PresenceSnapshot, RestEvent, RestObservationWindow,
    SittingTracker,
};
use pet_security::{
    CustomPolicy,
    Rung::{self, *},
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Instant};
use tokio_util::sync::CancellationToken;

type Result<T> = std::result::Result<T, MemoryError>;

#[derive(Default, Clone, Copy, Debug)]
pub struct DirectorContext {
    pub local_hour: u8,
    pub local_minute: u8,
    pub day_bucket: u64,
    pub utc_offset_ms: i64,
    pub hidden: bool,
    pub focus_or_fullscreen_dnd: bool,
}

/// Platform effects are observations or requests, not proof of a health outcome.
/// The host renders visual actions and clears overlay, VFX and audio together.
#[derive(Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "data")]
pub enum DirectorAction {
    QuietBadge,
    Bubble(String),
    Toast(String),
    ClickThroughVfx,
    RestOverlay {
        duration_ms: u64,
    },
    WindowMinimized,
    VolumeAdjusted(f32),
    MediaPauseRequested,
    LockRequested,
    ClearIntervention,
    CheatCaught {
        reset_timer: bool,
    },
    Verification {
        run_id: String,
        class: VerificationClass,
        confidence: Option<f64>,
    },
    Denied(&'static str),
    Failed(&'static str),
}

#[derive(Debug)]
pub struct DirectorTick {
    pub presence: PresenceSnapshot,
    pub session_id: String,
    pub sitting_ms: u64,
    pub directive: BehaviorDirective,
    pub actions: Vec<DirectorAction>,
}

#[derive(Debug)]
pub struct EmergencyRecoveryReport {
    pub elapsed_ms: u128,
    pub restored_ids: Vec<String>,
    pub failed_ids: Vec<String>,
    pub cooldown_until_ms: i64,
    pub actions: Vec<DirectorAction>,
}

fn audit_event(
    now: i64,
    category: &str,
    severity: Severity,
    summary: &str,
    metadata: Value,
) -> AuditEvent {
    let mut ev = crate::event(category, severity, summary, metadata);
    ev.actor = "system".into();
    ev.created_at_ms = now;
    ev
}

pub struct PetDirector<'a> {
    desktop: Desktop<'a>,
    pet_id: String,
    presence: PresenceEngine,
    session: Option<PresenceSession>,
    sitting: SittingTracker,
    behavior: BehaviorEngine,
    context: BehaviorContext,
    scheduler: Scheduler,
    active: Option<ActiveBatch>,
    paused_until: Option<i64>,
    cooldown_until: i64,
    today_stats_cache: Option<(u64, Vec<TodayRuleStats>)>,
    last_sample: Option<PresenceSnapshot>,
}

impl<'a> PetDirector<'a> {
    /// Borrow only the runtime's repositories, platform and resource locks.
    /// The pet must already exist. Rehydrate its cooldowns and mood on restart.
    pub fn new(
        runtime: &'a AgentRuntime<'_>,
        pet_id: &str,
        species: PetSpecies,
        policy: DirectorPolicy,
        now_ms: i64,
    ) -> Result<Self> {
        let db = &*runtime.db;
        db.pet(pet_id)?;
        let behavior = Self::load_behavior(db, pet_id, species, now_ms)?;
        Ok(Self {
            desktop: Desktop {
                db,
                platform: &*runtime.platform,
                resources: &runtime.resources,
                global: policy,
                policy,
                quiet: runtime.config.focus,
                now: now_ms,
            },
            pet_id: pet_id.into(),
            presence: PresenceEngine::new(),
            session: None,
            sitting: SittingTracker::new(300_000),
            behavior,
            context: BehaviorContext {
                presence: Unknown,
                confidence: 0.,
                local_hour: 0,
                local_minute: 0,
                day_bucket: 0,
                focus_or_fullscreen_dnd: false,
                hidden: false,
                reminder_active: false,
                sitting_ms: 0,
                now_ms,
            },
            scheduler: Scheduler::default(),
            active: None,
            paused_until: None,
            cooldown_until: i64::MIN,
            today_stats_cache: None,
            last_sample: None,
        })
    }

    fn load_behavior(
        db: &MemoryDb,
        pet_id: &str,
        species: PetSpecies,
        now_ms: i64,
    ) -> Result<BehaviorEngine> {
        Ok(match db.pet_state(pet_id) {
            Ok(row) => BehaviorEngine::from_state(
                species,
                serde_json::from_value(json!(row))?,
                fastrand::u64(..),
            ),
            Err(MemoryError::InvalidState) => BehaviorEngine::new(species, now_ms),
            Err(e) => return Err(e),
        })
    }

    pub fn policy(&self) -> DirectorPolicy {
        self.desktop.policy
    }

    pub fn set_policy(&mut self, policy: DirectorPolicy) {
        // A running reminder must not continue up a ladder authorized by a
        // previous mode. The next tick rolls back before scheduling again.
        if self.desktop.global != policy {
            if let Some(batch) = &self.active {
                batch.cancel.cancel();
            }
        }
        self.desktop.global = policy;
        self.desktop.policy = policy;
    }

    pub fn paused_until(&self) -> Option<i64> {
        self.paused_until
    }

    pub fn set_paused_until(&mut self, until: Option<i64>) {
        self.paused_until = until;
    }

    pub fn invalidate_reminder_stats(&mut self) {
        self.today_stats_cache = None;
    }

    pub fn pet_id(&self) -> &str {
        &self.pet_id
    }

    pub fn behavior_state(&self) -> &pet_behavior::PetBehaviorState {
        self.behavior.state()
    }

    pub fn active_summary(&self) -> Option<ActiveReminderSummary> {
        let batch = self.active.as_ref()?;
        let primary = batch.primary_item();
        let items = batch
            .items
            .iter()
            .map(|i| ActiveReminderItem {
                run_id: i.run.id.clone(),
                rule_id: i.rule.id.clone(),
                rule_type: i.rule.rule_type,
                title: i.rule.title.clone(),
                verification_class: i.run.verification_class,
                interval_minutes: rule_interval_minutes(&i.rule),
                settled: i.settled(),
            })
            .collect();
        Some(ActiveReminderSummary {
            run_id: primary.run.id.clone(),
            rule_id: primary.rule.id.clone(),
            rule_type: primary.rule.rule_type,
            title: batch.bubble_text(),
            rung: batch.escalation_rung,
            verification_class: primary.run.verification_class,
            started_at_ms: primary.run.started_at_ms,
            interval_minutes: (batch.items.len() == 1)
                .then(|| rule_interval_minutes(&primary.rule))
                .flatten(),
            rest_started: batch.rest_started,
            items,
        })
    }

    pub fn active_run(&self) -> Option<&TaskRun> {
        self.active.as_ref().map(|b| &b.primary_item().run)
    }

    pub fn overlay_run_id(&self) -> Option<&str> {
        let batch = self.active.as_ref()?;
        batch
            .overlay_run_id
            .as_deref()
            .or_else(|| Some(batch.primary_item().run.id.as_str()))
    }

    pub fn active_token(&self) -> Option<CancellationToken> {
        self.active.as_ref().map(|b| b.cancel.clone())
    }

    fn close_session(&mut self, now: i64) -> Result<()> {
        if let Some(open) = &mut self.session {
            open.ended_at_ms = Some(now);
            self.desktop.db.save_presence_session(open)?;
            self.session = None;
        }
        Ok(())
    }

    fn persist_presence(&mut self, p: &PresenceSnapshot) -> Result<String> {
        if let Some(open) = &self.session {
            if open.state == p.state {
                return Ok(open.id.clone());
            }
            self.close_session(p.now_ms)?;
        }
        let session = PresenceSession {
            id: crate::uid(),
            state: p.state,
            confidence: p.confidence,
            evidence_json: p.evidence_json.clone(),
            started_at_ms: p.now_ms,
            ended_at_ms: None,
        };
        self.desktop.db.save_presence_session(&session)?;
        let id = session.id.clone();
        self.session = Some(session);
        Ok(id)
    }

    fn behavior_tick(
        &mut self,
        now: i64,
        event: Option<BehaviorEvent>,
    ) -> Result<BehaviorDirective> {
        self.context.now_ms = now;
        self.context.reminder_active = self.active.is_some();
        let directive = self.behavior.tick(&self.context, event);
        if self.behavior.needs_persist(now) {
            let mut state = serde_json::to_value(self.behavior.state())?;
            state["pet_id"] = json!(self.pet_id);
            let row: PetState = serde_json::from_value(state)?;
            self.desktop.db.save_pet_state(&row)?;
            self.behavior.mark_persisted(now);
        }
        Ok(directive)
    }

    fn spawn_batch(
        &mut self,
        due: Vec<Rule>,
        base_io: Desktop<'_>,
        sample: &PresenceSnapshot,
        now_ms: i64,
    ) -> Result<Option<ActiveBatch>> {
        if due.is_empty() {
            return Ok(None);
        }
        let first_mode = due[0].intervention_mode.unwrap_or(base_io.global.mode);
        let first_quiet = base_io.quiet || first_mode == InterventionMode::Dnd;
        let matching: Vec<Rule> = due
            .into_iter()
            .filter(|r| {
                let mode = r.intervention_mode.unwrap_or(base_io.global.mode);
                (base_io.quiet || mode == InterventionMode::Dnd) == first_quiet
            })
            .collect();
        if matching.is_empty() {
            return Ok(None);
        }
        let mut batch_opt: Option<ActiveBatch> = None;
        for mut rule in matching {
            let (item_policy, item_cap, item_grace, reset) =
                ActiveBatch::item_cap(&rule, base_io.global);
            self.scheduler.triggered(base_io.db, &mut rule, now_ms)?;
            let mut item = ReminderItem::new(rule, &self.pet_id, reset, sample);
            item.checkpoint(base_io.db, now_ms)?;
            match &mut batch_opt {
                None => {
                    batch_opt = Some(ActiveBatch::new(
                        item,
                        item_policy,
                        item_cap,
                        item_grace,
                        now_ms,
                        first_quiet,
                    ));
                }
                Some(batch) => {
                    batch.grace = batch.grace.max(item_grace);
                    batch.append_item(item, item_cap);
                }
            }
        }
        self.invalidate_reminder_stats();
        Ok(batch_opt)
    }

    pub async fn tick(
        &mut self,
        now_ms: i64,
        local: DirectorContext,
        event: Option<BehaviorEvent>,
    ) -> Result<DirectorTick> {
        let sample = self
            .presence
            .sample_from(self.desktop.platform, now_ms)
            .await;
        self.last_sample = Some(sample.clone());
        let session_id = self.persist_presence(&sample)?;
        let sitting_ms = self.sitting.observe(&sample);
        if self.paused_until.is_some_and(|until| now_ms >= until) {
            self.paused_until = None;
        }
        let paused = self.paused_until.is_some_and(|until| now_ms < until);
        let mut actions = Vec::new();
        let rules = self.desktop.db.list_rules(true)?;
        self.scheduler.observe(sitting_ms, &rules, local, paused);
        let mut io = self.desktop;
        io.now = now_ms;
        io.quiet |= local.focus_or_fullscreen_dnd
            || local.hidden
            || sample.focus_or_fullscreen_dnd
            || io.global.mode == InterventionMode::Dnd;
        if let Some(batch) = &self.active {
            io.policy = batch.policy;
            io.quiet |= batch.policy.mode == InterventionMode::Dnd;
        }
        self.context = BehaviorContext {
            presence: sample.state,
            confidence: sample.confidence,
            local_hour: local.local_hour,
            local_minute: local.local_minute,
            day_bucket: local.day_bucket,
            focus_or_fullscreen_dnd: io.quiet,
            hidden: local.hidden,
            reminder_active: false,
            sitting_ms,
            now_ms,
        };

        let mut feedback = None;
        let stopping = matches!(
            event,
            Some(BehaviorEvent::SwitchPet | BehaviorEvent::Shutdown)
        );
        if stopping {
            // Lifecycle events take precedence even exactly at a rung deadline.
            self.close_session(now_ms)?;
            if self.active.is_some() {
                self.settle_all_on_stop(now_ms, &mut actions).await?;
            }
        } else if self.active.is_some() {
            let cancelled = self.active.as_ref().unwrap().cancel.is_cancelled();
            if cancelled {
                self.settle_batch_remaining(Skipped, now_ms, &mut actions)
                    .await?;
                feedback = Some(BehaviorEvent::ReminderSkipped);
            } else {
                // Reconcile active items against live rules: in-place edits of
                // interval/title keep the reminder alive, while disabling,
                // deleting, changing security limits, or leaving work hours
                // stops only the affected item.
                let mut to_skip = Vec::new();
                let mut to_unverifiable = Vec::new();
                if let Some(batch) = &mut self.active {
                    for item in &mut batch.items {
                        if !item.needs_attention() {
                            continue;
                        }
                        let live = rules.iter().find(|r| r.id == item.rule.id);
                        match live {
                            Some(live_rule) => {
                                if live_rule.intervention_mode != item.rule.intervention_mode
                                    || live_rule.max_escalation_rung
                                        != item.rule.max_escalation_rung
                                {
                                    to_skip.push(item.run.id.clone());
                                } else if parse_work_schedule(live_rule)
                                    .is_some_and(|ws| !ws.is_active_at(local))
                                {
                                    to_unverifiable.push(item.run.id.clone());
                                } else {
                                    item.rule.title = live_rule.title.clone();
                                    item.rule.schedule_json = live_rule.schedule_json.clone();
                                }
                            }
                            None if item.rule.enabled => {
                                to_skip.push(item.run.id.clone());
                            }
                            None => {
                                // One-shot rules are marked enabled=false immediately on trigger.
                                if parse_work_schedule(&item.rule)
                                    .is_some_and(|ws| !ws.is_active_at(local))
                                {
                                    to_unverifiable.push(item.run.id.clone());
                                }
                            }
                        }
                    }
                }
                for id in &to_skip {
                    self.settle_item(id, Skipped, None, now_ms, &mut actions)
                        .await?;
                    feedback = Some(BehaviorEvent::ReminderSkipped);
                }
                for id in &to_unverifiable {
                    self.settle_item(id, Unverifiable, None, now_ms, &mut actions)
                        .await?;
                }
                if self.active.is_some() {
                    // Merge newly due rules arriving while an early-stage batch is active.
                    let can_merge = {
                        let b = self.active.as_ref().unwrap();
                        !paused
                            && !b.quiet
                            && !b.rest_started
                            && b.escalation_rung < 3
                            && matches!(sample.state, Present | LikelyPresent)
                    };
                    if can_merge {
                        let existing_ids: Vec<String> = self
                            .active
                            .as_ref()
                            .unwrap()
                            .items
                            .iter()
                            .map(|i| i.rule.id.clone())
                            .collect();
                        let existing_refs: Vec<&str> =
                            existing_ids.iter().map(String::as_str).collect();
                        let extra =
                            self.scheduler
                                .due_batch(&rules, now_ms, local, &existing_refs, false);
                        let mut merged_any = false;
                        let batch_quiet = self.active.as_ref().unwrap().quiet;
                        for mut rule in extra {
                            let mode = rule.intervention_mode.unwrap_or(io.global.mode);
                            let rule_quiet = io.quiet || mode == InterventionMode::Dnd;
                            if rule_quiet != batch_quiet {
                                continue;
                            }
                            let (_, item_cap, _, reset) = ActiveBatch::item_cap(&rule, io.global);
                            self.scheduler.triggered(io.db, &mut rule, now_ms)?;
                            let mut item = ReminderItem::new(rule, &self.pet_id, reset, &sample);
                            item.run.escalation_rung =
                                self.active.as_ref().unwrap().escalation_rung;
                            item.checkpoint(io.db, now_ms)?;
                            if let Some(batch) = &mut self.active {
                                batch.append_item(item, item_cap);
                                merged_any = true;
                            }
                        }
                        if merged_any {
                            self.invalidate_reminder_stats();
                            let text = self.active.as_ref().unwrap().bubble_text();
                            io.bubble(&text, &mut actions);
                        }
                    }
                    if let Some(f) = self.observe(io, &sample, &mut actions).await? {
                        feedback = Some(f);
                    }
                }
            }
        } else if !paused
            && now_ms >= self.cooldown_until
            && matches!(sample.state, Present | LikelyPresent)
        {
            let due = self.scheduler.due_batch(&rules, now_ms, local, &[], true);
            if let Some(mut batch) = self.spawn_batch(due, io, &sample, now_ms)? {
                io.policy = batch.policy;
                io.quiet |= batch.quiet;
                self.context.focus_or_fullscreen_dnd = io.quiet;
                io.initial(&mut batch, &mut actions);
                self.active = Some(batch);
            }
        }
        if feedback.is_some() && event.is_some() {
            self.behavior_tick(now_ms, feedback)?;
        }
        let event = event.or(feedback).or_else(|| {
            sample.transition.map(|t| BehaviorEvent::PresenceChanged {
                from: t.from,
                to: t.to,
            })
        });
        let directive = self.behavior_tick(now_ms, event)?;
        Ok(DirectorTick {
            presence: sample,
            session_id,
            sitting_ms,
            directive,
            actions,
        })
    }

    async fn settle_all_on_stop(
        &mut self,
        now: i64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let Some(batch) = self.active.as_mut() else {
            return Ok(());
        };
        batch.cancel.cancel();
        let run_ids = batch.run_ids();
        let policy = batch.policy;
        let io = Desktop {
            now,
            policy,
            ..self.desktop
        };
        let mut had_unsettled = false;
        for item in &mut batch.items {
            if item.settled() {
                continue;
            }
            if item.run.verification_class == Some(SystemInferred) {
                item.finish_inference(io.db, now)?;
            } else {
                had_unsettled = true;
                item.classify(Unverifiable, None, now);
                item.checkpoint(io.db, now)?;
                actions.push(DirectorAction::Verification {
                    run_id: item.run.id.clone(),
                    class: Unverifiable,
                    confidence: None,
                });
            }
        }
        if had_unsettled || !io.db.pending_snapshots()?.is_empty() {
            let refs: Vec<&str> = run_ids.iter().map(String::as_str).collect();
            io.restore(Some(&refs), "reminder_ended", actions).await?;
        }
        self.invalidate_reminder_stats();
        self.active = None;
        Ok(())
    }

    async fn settle_batch_remaining(
        &mut self,
        class: VerificationClass,
        now: i64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let Some(batch) = self.active.as_mut() else {
            return Ok(());
        };
        batch.cancel.cancel();
        let run_ids = batch.run_ids();
        let policy = batch.policy;
        let io = Desktop {
            now,
            policy,
            ..self.desktop
        };
        let refs: Vec<&str> = run_ids.iter().map(String::as_str).collect();
        io.restore(Some(&refs), "reminder_ended", actions).await?;
        for item in &mut batch.items {
            if item.settled() {
                continue;
            }
            if item.run.verification_class == Some(SystemInferred) {
                item.finish_inference(io.db, now)?;
            } else {
                item.classify(class, None, now);
                item.checkpoint(io.db, now)?;
                actions.push(DirectorAction::Verification {
                    run_id: item.run.id.clone(),
                    class,
                    confidence: None,
                });
            }
        }
        self.invalidate_reminder_stats();
        self.active = None;
        Ok(())
    }

    async fn observe(
        &mut self,
        io: Desktop<'_>,
        sample: &PresenceSnapshot,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<Option<BehaviorEvent>> {
        let now = sample.now_ms;
        let mut feedback = None;
        let mut finish_inferred_ids = Vec::new();
        let mut unverifiable_ids = Vec::new();
        let mut inferred_updates: Vec<(String, Option<f64>)> = Vec::new();
        let mut overlay_completed_id = None;
        let mut release_overlay_only = false;

        {
            let batch = self.active.as_mut().ok_or(MemoryError::InvalidState)?;
            let mut has_active_non_inferred = false;
            for item in &mut batch.items {
                if item.settled() {
                    continue;
                }
                let elapsed = now.saturating_sub(item.run.started_at_ms);
                let timeout = item.rule.verification_json["timeout_ms"]
                    .as_i64()
                    .filter(|&t| t > 0)
                    .unwrap_or(1_800_000);
                if item.run.verification_class == Some(SystemInferred) {
                    if elapsed >= timeout {
                        finish_inferred_ids.push(item.run.id.clone());
                    } else if item.prompt_pending && sample.state == Present && !io.quiet {
                        item.prompt_pending = false;
                        io.bubble("系统推测你可能休息过了，要确认一下吗？", actions);
                    }
                    continue;
                }
                has_active_non_inferred = true;
                if matches!(sample.state, Unknown | Suspended) || elapsed >= timeout {
                    unverifiable_ids.push(item.run.id.clone());
                }
            }

            if has_active_non_inferred && unverifiable_ids.is_empty() && io.quiet != batch.quiet {
                if io.quiet {
                    let ids = batch.run_ids();
                    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                    io.restore(Some(&refs), "focus", actions).await?;
                    batch.overlay_since = None;
                    batch.overlay_run_id = None;
                }
                batch.quiet = io.quiet;
                batch.escalation_rung = 0;
                batch.next_step = now.saturating_add(batch.grace);
                batch.sync_escalation_rung(io.db, now)?;
                io.initial(batch, actions);
            }

            if unverifiable_ids.is_empty() {
                for item in &mut batch.items {
                    if !item.needs_attention() {
                        continue;
                    }
                    if let Some(rest) = &mut item.rest {
                        let observed = rest.observe(sample);
                        if let Some(RestEvent::CheatDetected { reset_timer, .. }) = observed {
                            if !io.quiet {
                                feedback = Some(BehaviorEvent::CheatCaught);
                                actions.push(DirectorAction::CheatCaught { reset_timer });
                                io.bubble(
                                    if reset_timer {
                                        "检测到键鼠输入，休息计时已重新开始"
                                    } else {
                                        "检测到键鼠输入，已记录，休息计时不变"
                                    },
                                    actions,
                                );
                            }
                        }
                        if let Some(class) = rest.outcome() {
                            let confidence = match observed {
                                Some(RestEvent::InferredRestCompleted { confidence, .. }) => {
                                    Some(confidence)
                                }
                                _ => None,
                            };
                            if class == SystemInferred {
                                item.prompt_pending = io.quiet || sample.state != Present;
                                if !item.prompt_pending {
                                    io.bubble("系统推测你可能休息过了，要确认一下吗？", actions);
                                }
                                inferred_updates.push((item.run.id.clone(), confidence));
                            } else {
                                unverifiable_ids.push(item.run.id.clone());
                            }
                        }
                    }
                }
            }

            if unverifiable_ids.is_empty() {
                if let Some(start) = batch.overlay_since {
                    if now >= start.saturating_add_unsigned(batch.overlay_duration) {
                        let target_id = batch
                            .overlay_run_id
                            .clone()
                            .unwrap_or_else(|| batch.primary_item().run.id.clone());
                        let is_look_away = batch
                            .items
                            .iter()
                            .find(|i| i.run.id == target_id)
                            .is_some_and(|i| {
                                i.needs_attention() && i.rule.rule_type == RuleType::LookAway
                            });
                        if is_look_away {
                            overlay_completed_id = Some(target_id);
                        } else {
                            // An elapsed mask never verifies drinking or standing. Release
                            // reversible effects without promoting the reminder to success.
                            release_overlay_only = true;
                            batch.overlay_since = None;
                            batch.overlay_run_id = None;
                        }
                    }
                }
            }
        }

        if release_overlay_only {
            let ids = self
                .active
                .as_ref()
                .map(ActiveBatch::run_ids)
                .unwrap_or_default();
            let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
            io.restore(Some(&refs), "overlay_elapsed", actions).await?;
        }
        for id in finish_inferred_ids {
            self.finish_inference_item(&id, now)?;
        }
        for id in unverifiable_ids {
            self.settle_item(&id, Unverifiable, None, now, actions)
                .await?;
        }
        for (id, conf) in inferred_updates {
            self.settle_item(&id, SystemInferred, conf, now, actions)
                .await?;
        }
        if let Some(id) = overlay_completed_id {
            self.settle_item(
                &id,
                LookAwayStatus::CountdownFinished.class(),
                None,
                now,
                actions,
            )
            .await?;
        }

        if let Some(batch) = self.active.as_mut() {
            if !batch.rest_started
                && batch.overlay_since.is_none()
                && batch.any_needs_attention()
                && matches!(sample.state, Present | LikelyPresent)
            {
                io.advance(batch, sample.evidence_json["audio_active"] == true, actions)
                    .await?;
            }
            if batch.all_settled() {
                self.active = None;
            }
        }
        Ok(feedback)
    }

    fn finish_inference_item(&mut self, run_id: &str, now: i64) -> Result<()> {
        let mut invalidated = false;
        let mut clear = false;
        if let Some(batch) = self.active.as_mut() {
            if let Some(item) = batch.items.iter_mut().find(|i| i.run.id == run_id) {
                if !item.settled() {
                    item.finish_inference(self.desktop.db, now)?;
                    invalidated = true;
                }
            }
            clear = batch.all_settled();
        }
        if invalidated {
            self.invalidate_reminder_stats();
        }
        if clear {
            self.active = None;
        }
        Ok(())
    }

    /// A webview creation/paint failure is neither a skip nor a completed timer.
    pub async fn overlay_failed(&mut self, run_id: &str, now: i64) -> Result<Vec<DirectorAction>> {
        let found = self
            .active
            .as_ref()
            .is_some_and(|b| b.items.iter().any(|i| i.run.id == run_id && !i.settled()));
        if !found {
            return Err(MemoryError::InvalidState);
        }
        let mut actions = Vec::new();
        self.settle_item(run_id, Unverifiable, None, now, &mut actions)
            .await?;
        Ok(actions)
    }

    /// Only the trusted host can acknowledge a displayed overlay. An emitted
    /// request by itself is not evidence of a completed countdown.
    pub fn overlay_started(&mut self, run_id: &str, now: i64) -> Result<()> {
        let batch = self
            .active
            .as_mut()
            .filter(|b| {
                !b.quiet
                    && !b.cancel.is_cancelled()
                    && (b.escalation_rung == 3 || b.rest_started)
                    && b.overlay_run_id
                        .as_deref()
                        .unwrap_or_else(|| b.primary_item().run.id.as_str())
                        == run_id
            })
            .ok_or(MemoryError::InvalidState)?;
        batch.overlay_since.get_or_insert(now);
        Ok(())
    }

    async fn settle_item(
        &mut self,
        run_id: &str,
        class: VerificationClass,
        confidence: Option<f64>,
        now: i64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let Some(batch) = self.active.as_mut() else {
            return Err(MemoryError::InvalidState);
        };
        let (policy, is_overlay, will_all_settle, all_run_ids) = {
            let Some(item) = batch.items.iter().find(|i| i.run.id == run_id) else {
                return Err(MemoryError::InvalidState);
            };
            if item.settled() {
                return Err(MemoryError::InvalidState);
            }
            let others_active = batch
                .items
                .iter()
                .any(|i| i.run.id != run_id && !i.settled());
            let is_overlay = batch.overlay_run_id.as_deref() == Some(run_id);
            (
                batch.policy,
                is_overlay,
                class != SystemInferred && !others_active,
                batch.run_ids(),
            )
        };
        let io = Desktop {
            now,
            policy,
            ..self.desktop
        };
        if will_all_settle {
            batch.cancel.cancel();
            batch.overlay_since = None;
            batch.overlay_run_id = None;
            let refs: Vec<&str> = all_run_ids.iter().map(String::as_str).collect();
            io.restore(Some(&refs), "reminder_ended", actions).await?;
        } else if is_overlay || class == SystemInferred {
            if is_overlay {
                batch.overlay_since = None;
                batch.overlay_run_id = None;
            }
            io.restore(Some(&[run_id]), "reminder_ended", actions)
                .await?;
        } else {
            // Releasing the primary item's snapshots prevents an orphan volume/minimize lock.
            io.restore(Some(&[run_id]), "reminder_ended", actions)
                .await?;
        }
        let all_settled = {
            let item = batch
                .items
                .iter_mut()
                .find(|i| i.run.id == run_id)
                .ok_or(MemoryError::InvalidState)?;
            item.classify(class, confidence, now);
            item.checkpoint(io.db, now)?;
            actions.push(DirectorAction::Verification {
                run_id: item.run.id.clone(),
                class,
                confidence,
            });
            batch.all_settled()
        };
        self.invalidate_reminder_stats();
        if all_settled {
            self.active = None;
        }
        Ok(())
    }

    pub async fn confirm_reminder(
        &mut self,
        run_id: &str,
        now: i64,
    ) -> Result<Vec<DirectorAction>> {
        self.respond(run_id, now, UserConfirmed, BehaviorEvent::ReminderConfirmed)
            .await
    }

    pub async fn skip_reminder(&mut self, run_id: &str, now: i64) -> Result<Vec<DirectorAction>> {
        self.respond(run_id, now, Skipped, BehaviorEvent::ReminderSkipped)
            .await
    }

    pub async fn skip_batch(&mut self, run_id: &str, now: i64) -> Result<Vec<DirectorAction>> {
        let belongs = self.active.as_ref().is_some_and(|b| {
            !b.cancel.is_cancelled() && b.items.iter().any(|i| i.run.id == run_id)
        });
        if !belongs {
            return Err(MemoryError::InvalidState);
        }
        let targets: Vec<String> = self
            .active
            .as_ref()
            .unwrap()
            .items
            .iter()
            .filter(|i| !i.settled())
            .map(|i| i.run.id.clone())
            .collect();
        if targets.is_empty() {
            return Err(MemoryError::InvalidState);
        }
        for id in &targets {
            if let Some(rest) = self
                .active
                .as_mut()
                .and_then(|b| b.items.iter_mut().find(|i| i.run.id == *id))
                .and_then(|i| i.rest.as_mut())
            {
                let _ = rest.skip();
            }
        }
        let mut actions = Vec::new();
        self.settle_batch_remaining(Skipped, now, &mut actions)
            .await?;
        self.behavior_tick(now, Some(BehaviorEvent::ReminderSkipped))?;
        Ok(actions)
    }

    /// Postpone one or all unsettled reminders in the active batch. Escalation
    /// is paused and any active intervention snapshots are rolled back; the
    /// deferred run is cancelled with NULL verification_class so it never
    /// counts as completed or skipped.
    pub async fn snooze_reminder(
        &mut self,
        run_id: &str,
        minutes: u32,
        all: bool,
        now: i64,
    ) -> Result<Vec<DirectorAction>> {
        if !(1..=240).contains(&minutes) {
            return Err(MemoryError::Invalid("snooze minutes"));
        }
        let (targets, policy, all_run_ids) = {
            let batch = self
                .active
                .as_ref()
                .filter(|b| !b.cancel.is_cancelled())
                .ok_or(MemoryError::InvalidState)?;
            if !batch
                .items
                .iter()
                .any(|i| i.run.id == run_id && i.needs_attention())
            {
                return Err(MemoryError::InvalidState);
            }
            let targets: Vec<String> = batch
                .items
                .iter()
                .filter(|i| i.needs_attention() && (all || i.run.id == run_id))
                .map(|i| i.run.id.clone())
                .collect();
            (targets, batch.policy, batch.run_ids())
        };
        if targets.is_empty() {
            return Err(MemoryError::InvalidState);
        }
        let mut actions = Vec::new();
        let io = Desktop {
            now,
            policy,
            ..self.desktop
        };
        let restore_refs: Vec<String> = if all { all_run_ids } else { targets.clone() };
        let refs: Vec<&str> = restore_refs.iter().map(String::as_str).collect();
        io.restore(Some(&refs), "reminder_snoozed", &mut actions)
            .await?;

        let until = now.saturating_add(i64::from(minutes) * 60_000);
        if let Some(batch) = self.active.as_mut() {
            batch.escalation_rung = 0;
            batch.next_step = now.saturating_add(batch.grace);
            batch.rest_started = false;
            if all
                || batch
                    .overlay_run_id
                    .as_deref()
                    .is_some_and(|oid| targets.iter().any(|t| t == oid))
            {
                batch.overlay_since = None;
                batch.overlay_run_id = None;
            }
            let detail = json!({"snoozed": true, "minutes": minutes, "snooze_until_ms": until});
            for item in &mut batch.items {
                if !targets.contains(&item.run.id) {
                    continue;
                }
                item.cancel_unrecorded(io.db, "reminder snoozed", detail.clone(), now)?;
                let mut rule = io
                    .db
                    .rule(&item.rule.id)
                    .unwrap_or_else(|_| item.rule.clone());
                self.scheduler.snoozed(io.db, &mut rule, until, now)?;
            }
            if batch.all_settled() {
                batch.cancel.cancel();
                self.active = None;
            }
        }
        self.invalidate_reminder_stats();
        Ok(actions)
    }

    /// Enter rest mode for a reminder batch: release coercive interventions,
    /// restart StandUp observation if present, and request the LookAway mask
    /// through PermissionGateway without marking any item completed.
    pub async fn start_rest(&mut self, run_id: &str, now: i64) -> Result<Vec<DirectorAction>> {
        let (policy, all_run_ids, look_away_target) = {
            let batch = self
                .active
                .as_ref()
                .filter(|b| !b.cancel.is_cancelled() && !b.rest_started)
                .ok_or(MemoryError::InvalidState)?;
            if !batch.items.iter().any(|i| i.run.id == run_id) {
                return Err(MemoryError::InvalidState);
            }
            let look_away = batch
                .items
                .iter()
                .find(|i| i.needs_attention() && i.rule.rule_type == RuleType::LookAway)
                .map(|i| (i.run.id.clone(), i.duration));
            (batch.policy, batch.run_ids(), look_away)
        };
        let mut actions = Vec::new();
        let io = Desktop {
            now,
            policy,
            quiet: self.context.focus_or_fullscreen_dnd
                || self.desktop.quiet
                || policy.mode == InterventionMode::Dnd,
            ..self.desktop
        };
        let refs: Vec<&str> = all_run_ids.iter().map(String::as_str).collect();
        io.restore(Some(&refs), "rest_started", &mut actions)
            .await?;

        let sample = self.last_sample.clone();
        if let Some(batch) = self.active.as_mut() {
            let reset = matches!(
                policy.mode,
                InterventionMode::Strict | InterventionMode::SelfDiscipline
            ) || (policy.mode == InterventionMode::Custom && policy.custom_reset_timer);
            batch.rest_started = true;
            batch.escalation_rung = 0;
            batch.overlay_since = None;
            batch.overlay_run_id = None;
            for item in &mut batch.items {
                if item.needs_attention() && item.rule.rule_type == RuleType::StandUp {
                    let mut window = RestObservationWindow::new(item.duration, reset);
                    if let Some(s) = &sample {
                        window.observe(s);
                    }
                    item.rest = Some(window);
                }
            }
            if let Some((look_id, look_duration)) = look_away_target {
                if io
                    .start_rest_overlay(batch, &look_id, look_duration, &mut actions)
                    .await?
                {
                    if let Some(item) = batch.items.iter_mut().find(|i| i.run.id == look_id) {
                        item.run.escalation_rung = 3;
                        item.checkpoint(io.db, now)?;
                    }
                }
            }
        }
        Ok(actions)
    }

    /// Pause all reminder triggering and credit accumulation until the preset
    /// expires. Any active reminder is rolled back and cancelled without
    /// marking it completed or skipped.
    pub async fn pause_reminders(
        &mut self,
        preset: PausePreset,
        now: i64,
        ctx: DirectorContext,
    ) -> Result<(i64, Vec<DirectorAction>)> {
        let until = preset.until_ms(now, ctx);
        self.paused_until = Some(until);
        let mut actions = Vec::new();
        if let Some(batch) = self.active.as_mut() {
            batch.cancel.cancel();
            let run_ids = batch.run_ids();
            let policy = batch.policy;
            let io = Desktop {
                now,
                policy,
                ..self.desktop
            };
            let refs: Vec<&str> = run_ids.iter().map(String::as_str).collect();
            io.restore(Some(&refs), "reminders_paused", &mut actions)
                .await?;
            let detail = json!({"paused_until_ms": until});
            for item in &mut batch.items {
                if item.settled() {
                    continue;
                }
                if item.run.verification_class == Some(SystemInferred) {
                    item.finish_inference(io.db, now)?;
                } else {
                    item.cancel_unrecorded(io.db, "reminder paused", detail.clone(), now)?;
                }
            }
            self.active = None;
            self.invalidate_reminder_stats();
        }
        Ok((until, actions))
    }

    pub fn resume_reminders(&mut self) {
        self.paused_until = None;
    }

    pub fn reminder_summaries(
        &mut self,
        now: i64,
        ctx: DirectorContext,
    ) -> Result<Vec<RuleScheduleSummary>> {
        let day_start = local_day_start_ms(now, ctx);
        let stats = match &self.today_stats_cache {
            Some((cached_day, rows)) if *cached_day == ctx.day_bucket => rows.clone(),
            _ => {
                let rows = self.desktop.db.today_reminder_stats(day_start)?;
                self.today_stats_cache = Some((ctx.day_bucket, rows.clone()));
                rows
            }
        };
        let mut rules = self.desktop.db.list_rules(false)?;
        rules.sort_by_key(|r| {
            let p = match r.rule_type {
                RuleType::DrinkWater => 0,
                RuleType::StandUp => 1,
                RuleType::LookAway => 2,
                RuleType::CustomCondition => 3,
                RuleType::CustomSchedule => 4,
            };
            (p, r.created_at_ms, r.id.clone())
        });
        let paused_until = self.paused_until.filter(|&u| u > now);
        let out = rules
            .iter()
            .map(|rule| {
                let is_active = self
                    .active
                    .as_ref()
                    .is_some_and(|b| b.items.iter().any(|i| i.rule.id == rule.id && !i.settled()));
                let est = self
                    .scheduler
                    .estimate_rule(rule, now, ctx, paused_until, is_active);
                let row = stats
                    .iter()
                    .find(|s| s.rule_id.as_deref() == Some(rule.id.as_str()));
                RuleScheduleSummary {
                    rule_id: rule.id.clone(),
                    rule_type: rule.rule_type,
                    title: rule.title.clone(),
                    enabled: rule.enabled,
                    interval_minutes: rule_interval_minutes(rule),
                    credited_ms: est.credited_ms,
                    interval_ms: est.interval_ms,
                    next_due_ms: est.next_due_ms,
                    remaining_ms: est.remaining_ms,
                    state: est.state,
                    work_schedule: est.work_schedule,
                    snooze_until_ms: est.snooze_until_ms,
                    triggered_today: row.map_or(0, |s| s.triggered),
                    confirmed_today: row.map_or(0, |s| s.user_confirmed),
                    inferred_today: row.map_or(0, |s| s.system_inferred),
                    countdown_today: row.map_or(0, |s| s.countdown_completed),
                    skipped_today: row.map_or(0, |s| s.skipped),
                }
            })
            .collect();
        Ok(out)
    }

    async fn respond(
        &mut self,
        run_id: &str,
        now: i64,
        class: VerificationClass,
        event: BehaviorEvent,
    ) -> Result<Vec<DirectorAction>> {
        let item = self
            .active
            .as_mut()
            .filter(|b| !b.cancel.is_cancelled())
            .and_then(|b| {
                b.items
                    .iter_mut()
                    .find(|i| i.run.id == run_id && !i.settled())
            })
            .ok_or(MemoryError::InvalidState)?;
        if let Some(rest) = &mut item.rest {
            let result = if class == Skipped {
                rest.skip()
            } else {
                rest.confirm_by_user()
            };
            result.ok_or(MemoryError::InvalidState)?;
        }
        let mut actions = vec![];
        self.settle_item(run_id, class, None, now, &mut actions)
            .await?;
        self.behavior_tick(now, Some(event))?;
        Ok(actions)
    }

    pub async fn emergency_recover(
        &mut self,
        token: &CancellationToken,
        now: i64,
    ) -> Result<EmergencyRecoveryReport> {
        let started = Instant::now();
        token.cancel();
        self.cooldown_until = now.saturating_add(900_000);
        let mut io = Desktop {
            now,
            quiet: self.context.focus_or_fullscreen_dnd || self.desktop.quiet,
            ..self.desktop
        };
        if let Some(batch) = &mut self.active {
            batch.cancel.cancel();
            batch.overlay_since = None;
            batch.overlay_run_id = None;
            io.policy = batch.policy;
        }
        let mut actions = vec![];
        let (restored_ids, failed_ids) = io.restore(None, "emergency_hotkey", &mut actions).await?;
        if let Some(batch) = &mut self.active {
            for item in &mut batch.items {
                if item.settled() {
                    continue;
                }
                item.classify(Skipped, None, now);
                item.checkpoint(io.db, now)?;
                actions.push(DirectorAction::Verification {
                    run_id: item.run.id.clone(),
                    class: Skipped,
                    confidence: None,
                });
            }
            self.active = None;
            self.invalidate_reminder_stats();
            self.behavior_tick(now, Some(BehaviorEvent::ReminderSkipped))?;
        }
        let notice = if failed_ids.is_empty() {
            "已紧急恢复系统状态"
        } else {
            "部分系统状态未能恢复，请检查"
        };
        // The user explicitly requested emergency feedback even during focus.
        io.quiet = false;
        io.toast(notice, &mut actions).await;
        io.warn(
            notice,
            json!({"reason":"emergency_hotkey","restored_ids":restored_ids,"failed_ids":failed_ids,"cooldown_until_ms":self.cooldown_until}),
        )?;
        Ok(EmergencyRecoveryReport {
            elapsed_ms: started.elapsed().as_millis(),
            restored_ids,
            failed_ids,
            cooldown_until_ms: self.cooldown_until,
            actions,
        })
    }
}
