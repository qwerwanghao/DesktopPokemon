//! [V1-Must] Local scheduler. Drive from a background task, never the UI
//! thread (typed SQLite repositories are synchronous). No planner dependency.
//! Rules accept schedule_json.minutes or interval_ms, optional repeat, and
//! verification_json.duration_ms. Custom schedules can also use next_due_ms
//! alone for a one-shot reminder. Rule text is display data, never executable.
mod desktop;
mod workspace;
pub use workspace::*;
mod schedule;
use desktop::Desktop;
pub use schedule::DirectorPolicy;
use schedule::{Reminder, Scheduler};

use crate::{AgentRuntime, Resource};
use pet_behavior::{BehaviorContext, BehaviorDirective, BehaviorEngine, BehaviorEvent, PetSpecies};
use pet_core::{
    InterventionMode,
    PresenceState::*,
    VerificationClass::{self, *},
};
use pet_memory::{
    AuditEvent, MemoryDb, MemoryError, PetState, PresenceSession, Rule, RuleType, RunStatus,
    Severity, Task, TaskRun, TaskStatus,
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
    active: Option<Reminder>,
    cooldown_until: i64,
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
            cooldown_until: i64::MIN,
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
        if self.desktop.global.mode != policy.mode {
            if let Some(rem) = &self.active {
                rem.cancel.cancel();
            }
        }
        self.desktop.global = policy;
        self.desktop.policy = policy;
    }

    pub fn pet_id(&self) -> &str {
        &self.pet_id
    }

    pub fn behavior_state(&self) -> &pet_behavior::PetBehaviorState {
        self.behavior.state()
    }

    pub fn active_summary(&self) -> Option<ActiveReminderSummary> {
        self.active.as_ref().map(|r| ActiveReminderSummary {
            run_id: r.run.id.clone(),
            rule_id: r.rule.id.clone(),
            rule_type: r.rule.rule_type,
            title: r.rule.title.clone(),
            rung: r.run.escalation_rung,
            verification_class: r.run.verification_class,
            started_at_ms: r.run.started_at_ms,
        })
    }

    pub fn active_run(&self) -> Option<&TaskRun> {
        self.active.as_ref().map(|r| &r.run)
    }
    pub fn active_token(&self) -> Option<CancellationToken> {
        self.active.as_ref().map(|r| r.cancel.clone())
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
        let session_id = self.persist_presence(&sample)?;
        let sitting_ms = self.sitting.observe(&sample);
        let mut actions = Vec::new();
        let rules = self.desktop.db.list_rules(true)?;
        self.scheduler.observe(sitting_ms, &rules);
        let mut io = self.desktop;
        io.now = now_ms;
        io.quiet |= local.focus_or_fullscreen_dnd
            || local.hidden
            || sample.focus_or_fullscreen_dnd
            || io.global.mode == InterventionMode::Dnd;
        if let Some(rem) = &self.active {
            io.policy = rem.policy;
            io.quiet |= rem.policy.mode == InterventionMode::Dnd;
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
            if let Some(rem) = &self.active {
                if rem.run.verification_class == Some(SystemInferred) {
                    self.finish_inference(now_ms)?;
                } else {
                    self.settle(Unverifiable, None, now_ms, &mut actions)
                        .await?;
                }
            }
        } else if let Some(rem) = &self.active {
            let revoked = rem.rule.enabled && !rules.iter().any(|r| r == &rem.rule);
            if revoked || rem.cancel.is_cancelled() {
                self.settle(Skipped, None, now_ms, &mut actions).await?;
                feedback = Some(BehaviorEvent::ReminderSkipped);
            } else {
                feedback = self.observe(io, &sample, &mut actions).await?;
            }
        } else if now_ms >= self.cooldown_until && matches!(sample.state, Present | LikelyPresent) {
            if let Some(mut rule) = self.scheduler.due(rules, now_ms) {
                io.policy.mode = rule.intervention_mode.unwrap_or(io.global.mode);
                io.quiet |= io.policy.mode == InterventionMode::Dnd;
                self.context.focus_or_fullscreen_dnd = io.quiet;
                self.scheduler.triggered(io.db, &mut rule, now_ms)?;
                let mut rem = Reminder::new(rule, &self.pet_id, io.global, &sample, io.quiet);
                rem.checkpoint(io.db, now_ms)?;
                io.initial(&mut rem, &mut actions);
                self.active = Some(rem);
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

    // Preserve inference when the confirmation window closes without a reply.
    fn finish_inference(&mut self, now: i64) -> Result<()> {
        let rem = self.active.as_mut().ok_or(MemoryError::InvalidState)?;
        rem.cancel.cancel();
        rem.task.status = TaskStatus::CompletedWithFallback;
        rem.run.status = RunStatus::CompletedWithFallback;
        rem.run.finished_at_ms = Some(now);
        rem.checkpoint(self.desktop.db, now)?;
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
        let rem = self.active.as_mut().ok_or(MemoryError::InvalidState)?;
        let elapsed = now.saturating_sub(rem.run.started_at_ms);
        let timeout = rem.rule.verification_json["timeout_ms"]
            .as_i64()
            .filter(|&t| t > 0)
            .unwrap_or(1_800_000);
        if rem.run.verification_class == Some(SystemInferred) {
            if elapsed >= timeout {
                self.finish_inference(now)?;
            } else if rem.prompt_pending && sample.state == Present && !io.quiet {
                rem.prompt_pending = false;
                io.bubble("系统推测你可能休息过了，要确认一下吗？", actions);
            }
            return Ok(None);
        }
        if matches!(sample.state, Unknown | Suspended) || elapsed >= timeout {
            self.settle(Unverifiable, None, now, actions).await?;
            return Ok(None);
        }
        if io.quiet != rem.quiet {
            if io.quiet {
                io.restore(Some(&rem.run.id), "focus", actions).await?;
                rem.overlay_since = None;
            }
            rem.quiet = io.quiet;
            rem.run.escalation_rung = 0;
            rem.next_step = now.saturating_add(rem.grace);
            rem.checkpoint(io.db, now)?;
            io.initial(rem, actions);
        }
        let mut feedback = None;
        if let Some(rest) = &mut rem.rest {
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
                    Some(RestEvent::InferredRestCompleted { confidence, .. }) => Some(confidence),
                    _ => None,
                };
                rem.prompt_pending =
                    class == SystemInferred && (io.quiet || sample.state != Present);
                if class == SystemInferred && !rem.prompt_pending {
                    io.bubble("系统推测你可能休息过了，要确认一下吗？", actions);
                }
                self.settle(class, confidence, now, actions).await?;
                return Ok(feedback);
            }
        }
        if rem
            .overlay_since
            .is_some_and(|start| now >= start.saturating_add_unsigned(rem.duration))
        {
            if rem.rule.rule_type == RuleType::LookAway {
                self.settle(
                    LookAwayStatus::CountdownFinished.class(),
                    None,
                    now,
                    actions,
                )
                .await?;
            } else {
                // An elapsed mask never verifies drinking or standing. Release
                // reversible effects without promoting the reminder to success.
                io.restore(Some(&rem.run.id), "overlay_elapsed", actions)
                    .await?;
                rem.overlay_since = None;
            }
        } else if matches!(sample.state, Present | LikelyPresent) {
            io.advance(rem, sample.evidence_json["audio_active"] == true, actions)
                .await?;
        }
        Ok(feedback)
    }

    /// A webview creation/paint failure is neither a skip nor a completed timer.
    pub async fn overlay_failed(&mut self, run_id: &str, now: i64) -> Result<Vec<DirectorAction>> {
        if self.active_run().is_none_or(|run| run.id != run_id) {
            return Err(MemoryError::InvalidState);
        }
        let mut actions = Vec::new();
        self.settle(Unverifiable, None, now, &mut actions).await?;
        Ok(actions)
    }

    /// Only the trusted host can acknowledge a displayed overlay. An emitted
    /// request by itself is not evidence of a completed countdown.
    pub fn overlay_started(&mut self, run_id: &str, now: i64) -> Result<()> {
        let rem = self
            .active
            .as_mut()
            .filter(|r| {
                r.run.id == run_id
                    && r.run.escalation_rung == 3
                    && !r.quiet
                    && !r.cancel.is_cancelled()
            })
            .ok_or(MemoryError::InvalidState)?;
        rem.overlay_since.get_or_insert(now);
        Ok(())
    }

    async fn settle(
        &mut self,
        class: VerificationClass,
        confidence: Option<f64>,
        now: i64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let rem = self.active.as_mut().ok_or(MemoryError::InvalidState)?;
        if class != SystemInferred {
            rem.cancel.cancel();
        }
        let io = Desktop {
            now,
            policy: rem.policy,
            ..self.desktop
        };
        io.restore(Some(&rem.run.id), "reminder_ended", actions)
            .await?;
        self.record(class, confidence, now, actions)
    }

    fn record(
        &mut self,
        class: VerificationClass,
        confidence: Option<f64>,
        now: i64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let rem = self.active.as_mut().ok_or(MemoryError::InvalidState)?;
        rem.overlay_since = None;
        rem.classify(class, confidence, now);
        rem.checkpoint(self.desktop.db, now)?;
        actions.push(DirectorAction::Verification {
            run_id: rem.run.id.clone(),
            class,
            confidence,
        });
        if class != SystemInferred {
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

    async fn respond(
        &mut self,
        run_id: &str,
        now: i64,
        class: VerificationClass,
        event: BehaviorEvent,
    ) -> Result<Vec<DirectorAction>> {
        let rem = self
            .active
            .as_mut()
            .filter(|r| r.run.id == run_id && !r.cancel.is_cancelled())
            .ok_or(MemoryError::InvalidState)?;
        if let Some(rest) = &mut rem.rest {
            let result = if class == Skipped {
                rest.skip()
            } else {
                rest.confirm_by_user()
            };
            result.ok_or(MemoryError::InvalidState)?;
        }
        let mut actions = vec![];
        self.settle(class, None, now, &mut actions).await?;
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
        if let Some(rem) = &mut self.active {
            rem.cancel.cancel();
            rem.overlay_since = None;
            io.policy = rem.policy;
        }
        let mut actions = vec![];
        let (restored_ids, failed_ids) = io.restore(None, "emergency_hotkey", &mut actions).await?;
        if self.active.is_some() {
            self.record(Skipped, None, now, &mut actions)?;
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
