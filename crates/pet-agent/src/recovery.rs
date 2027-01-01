use crate::*;
use pet_core::{RiskLevel, VerificationClass};
use pet_memory::{ActionType, CallStatus, MemoryError, RunStatus, Severity, TaskStatus, ToolCall};
use pet_platform::VolumeSnapshot;
use pet_security::{
    PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource, Rung,
};
use serde_json::json;

// Private rollback capabilities. Only persisted snapshots may supply targets.
pub(crate) const VOLUME_RESTORE: &str = "volume_restore";
pub(crate) const WINDOW_RESTORE: &str = "window_restore";

pub(crate) fn matches_volume(expected: &VolumeSnapshot, actual: &VolumeSnapshot) -> bool {
    expected.muted == actual.muted && (expected.master_scalar - actual.master_scalar).abs() <= 0.02
}

#[derive(Default, Debug)]
pub struct RecoveryReport {
    pub restored: Vec<String>,
    pub interrupted: Vec<String>,
    pub reverify: Vec<ToolCall>,
    pub manual_review: Vec<String>,
}

async fn restore_volume(services: &HostServices, before: &VolumeSnapshot) -> bool {
    let _guard = services.resources[&Resource::Audio].lock().await;
    let args = json!(before);
    let decision = PermissionGateway::new(&*services.db).evaluate(&PermissionRequest {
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
        mode: services.mode,
        custom: Default::default(),
        focus_or_fullscreen_dnd: services.focus,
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
        services
            .platform
            .set_master_volume(before.master_scalar, before.muted)
            .await?;
        services.platform.get_master_volume().await
    };
    let passed = matches!(
        tokio::time::timeout(services.builtin_timeout, restore).await,
        Ok(Ok(ref actual)) if matches_volume(before, actual)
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

/// Run once during startup before admitting new work. Restores pending
/// intervention snapshots and marks stale unfinished runs as interrupted.
pub async fn reconcile_on_startup(services: &HostServices) -> Result<RecoveryReport, MemoryError> {
    let mut report = RecoveryReport::default();
    let db = &services.db;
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
                        restore_volume(services, &v).await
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
        for mut call in db.tool_calls_for_run(&run.id)? {
            if call.status != CallStatus::Running {
                continue;
            }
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
