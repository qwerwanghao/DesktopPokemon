use crate::*;
use pet_core::{RiskLevel, VerificationClass};
use pet_memory::{ActionType, CallStatus, RunStatus, Severity, TaskStatus, ToolCall};
use pet_platform::VolumeSnapshot;
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, Rung,
};
use serde_json::json;
use std::time::Duration;

// Private rollback capabilities. Only persisted snapshots may supply targets.
// Never register these as general-purpose tools or use them for forward effects.
pub(crate) const VOLUME_RESTORE: &str = "volume_restore";
pub(crate) const WINDOW_RESTORE: &str = "window_restore";

#[derive(Default, Debug)]
pub struct RecoveryReport {
    pub restored: Vec<String>,
    pub interrupted: Vec<String>,
    pub reverify: Vec<ToolCall>,
    pub manual_review: Vec<String>,
}

impl AgentRuntime<'_> {
    async fn restore_volume(&self, before: &VolumeSnapshot) -> bool {
        let _guard = self.resources[&Resource::Audio].lock().await;
        let args = json!(before);
        let decision = PermissionGateway::new(&*self.db).evaluate(&PermissionRequest {
            source: PermissionSource::Agent,
            principal: "recovery",
            skill_trust: Default::default(),
            mcp_server_reviewed: false,
            mcp_read_only: None,
            tool_id: VOLUME_RESTORE,
            target_scope: VOLUME_RESTORE,
            args: &args,
            risk: RiskLevel::L0,
            rung: Rung::R0,
            mode: self.config.mode,
            custom: Default::default(),
            focus_or_fullscreen_dnd: self.config.focus,
            now_ms: now(),
        });
        if decision != PermissionDecision::Allowed {
            return false;
        }
        let restore = async {
            if !(0.0..=1.0).contains(&before.master_scalar) {
                return Err(pet_platform::PlatformError::OsFailure(
                    "invalid volume".into(),
                ));
            }
            self.platform
                .set_master_volume(before.master_scalar, before.muted)
                .await?;
            self.platform.get_master_volume().await
        };
        let passed = matches!(
            tokio::time::timeout(self.config.builtin, restore).await,
            Ok(Ok(ref actual)) if tools::matches_volume(before, actual)
        );
        VerificationGate::accepts(
            &VerificationSpec {
                kind: VerificationKind::PostConditionReadback,
                expected: args,
                strict: true,
            },
            &VerificationResult {
                passed,
                class: if passed {
                    VerificationClass::SystemInferred
                } else {
                    VerificationClass::Unverifiable
                },
                evidence: "volume restore readback".into(),
                checked_at_ms: now(),
            },
        )
    }

    /// Run once during startup, before admitting new work. Recovery never invokes
    /// a plan step. Only live, explicitly idempotent checkpoints can be reviewed.
    pub async fn reconcile_on_startup(&self) -> Result<RecoveryReport, RuntimeError> {
        let mut report = RecoveryReport::default();
        let db = &self.db;
        let ts = now();
        for mut snap in db.pending_snapshots()? {
            let age = ts.saturating_sub(snap.created_at_ms);
            let reason = match snap.action_type {
                ActionType::RestOverlay | ActionType::WindowMinimize => "app_restarted_cleanup",
                ActionType::VolumeAdjust if (0..21_600_000).contains(&age) => {
                    let volume =
                        serde_json::from_value::<VolumeSnapshot>(snap.before_state_json.clone());
                    let restored = match volume {
                        Ok(v) if (0.0..=1.0).contains(&v.master_scalar) => {
                            self.restore_volume(&v).await
                        }
                        _ => false,
                    };
                    if !restored {
                        audit(
                            db,
                            "crash",
                            Severity::Warn,
                            "volume restoration failed",
                            json!({"snapshot":snap.id,"class":"unverifiable"}),
                        )?;
                        report.manual_review.push(snap.id);
                        continue;
                    }
                    "app_restarted_restore"
                }
                _ => {
                    audit(
                        db,
                        "crash",
                        Severity::Warn,
                        "snapshot requires manual review",
                        json!({"snapshot":snap.id}),
                    )?;
                    report.manual_review.push(snap.id);
                    continue;
                }
            };
            snap.restored = true;
            snap.restored_at_ms = Some(now());
            snap.restore_reason = Some(reason.into());
            db.save_snapshot(&snap)?;
            report.restored.push(snap.id.clone());
            audit(
                db,
                "crash",
                Severity::Warn,
                reason,
                json!({"snapshot":snap.id,"action":snap.action_type}),
            )?;
        }
        for mut run in db.unfinished_task_runs()? {
            let mut task = db.task(&run.task_id)?;
            let plan = run
                .plan_json
                .clone()
                .and_then(|v| serde_json::from_value::<TaskPlan>(v).ok());
            for mut call in db.tool_calls_for_run(&run.id)? {
                if call.status != CallStatus::Running {
                    continue;
                }
                let live = ts >= run.started_at_ms
                    && Duration::from_millis(ts.saturating_sub(run.started_at_ms) as u64)
                        < self.config.run;
                let safe = plan.as_ref().is_some_and(|p| {
                    p.steps.iter().any(|s| {
                        s.step_id == call.step_id
                            && s.tool_id == call.tool_id
                            && s.side_effect_idempotent
                            && Some(s.idempotency_key.as_str()) == call.idempotency_key.as_deref()
                    })
                });
                if live && safe {
                    audit(
                        db,
                        "crash",
                        Severity::Warn,
                        "pending re-verification",
                        json!({"call":call.id}),
                    )?;
                    report.reverify.push(call);
                } else {
                    call.status = CallStatus::Failed;
                    call.verified = false;
                    call.finished_at_ms = Some(ts);
                    call.error_code = Some("process_restarted".into());
                    call.verification_class = Some(VerificationClass::Unverifiable);
                    call.verification_note = Some("需人工复核，未重试".into());
                    call.duration_ms = Some(ts.saturating_sub(call.started_at_ms).max(0));
                    db.save_call_checkpoint(
                        &call,
                        &event(
                            "crash",
                            Severity::Warn,
                            "process_restarted",
                            json!({"call":call.id}),
                        ),
                    )?;
                    report.manual_review.push(call.id);
                }
            }
            task.status = TaskStatus::Interrupted;
            task.updated_at_ms = ts;
            task.verification_class = Some(VerificationClass::Unverifiable);
            run.status = RunStatus::Interrupted;
            run.finished_at_ms = Some(ts);
            run.error_code = Some("process_restarted".into());
            run.verification_class = task.verification_class;
            db.save_agent_checkpoint(
                &task,
                &run,
                &event(
                    "crash",
                    Severity::Warn,
                    "interrupted",
                    json!({"run_id":run.id}),
                ),
            )?;
            report.interrupted.push(run.id);
        }
        Ok(report)
    }
}
