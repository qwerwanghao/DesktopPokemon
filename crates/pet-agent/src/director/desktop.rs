use super::*;
use crate::{
    recovery::{VOLUME_RESTORE, WINDOW_RESTORE},
    tools::matches_volume,
    VerificationGate, VerificationKind, VerificationResult, VerificationSpec,
};
use pet_core::RiskLevel;
use pet_memory::{ActionType, InterventionSnapshot};
use pet_platform::{PlatformError, VolumeSnapshot, WindowSnapshot};
use pet_security::{
    downgrade_on_failure, PermissionDecision, PermissionGateway, PermissionRequest,
    PermissionSource, Reason, LOCK_SCREEN,
};
use tokio::sync::{Mutex, MutexGuard};
use tokio::time::{timeout, timeout_at, Duration};

#[derive(Clone, Copy)]
pub(super) struct Desktop<'a> {
    pub db: &'a MemoryDb,
    pub platform: &'a dyn PlatformAdapter,
    pub resources: &'a HashMap<Resource, Mutex<()>>,
    pub global: DirectorPolicy,
    pub policy: DirectorPolicy,
    pub quiet: bool,
    pub now: i64,
}

impl Desktop<'_> {
    // A rule can restrict the host policy but cannot grant itself new powers.
    fn allowed(&self, tool: &str, rung: Rung) -> bool {
        let risk = match rung {
            R0 | R1 => RiskLevel::L0,
            R2 | R3 => RiskLevel::L1,
            R4 => RiskLevel::L1OptIn,
        };
        let check = |policy: DirectorPolicy| {
            let decision = PermissionGateway::new(self.db).evaluate(&PermissionRequest {
                source: PermissionSource::Scheduler,
                principal: "director",
                tool_id: tool,
                target_scope: tool,
                args: &Value::Null,
                skill_trust: Default::default(),
                mcp_server_reviewed: false,
                mcp_read_only: None,
                risk,
                rung,
                mode: policy.mode,
                custom: policy.custom,
                focus_or_fullscreen_dnd: self.quiet,
                now_ms: self.now,
            });
            if rung == R4 {
                decision == PermissionDecision::ApprovedRule
            } else {
                decision == PermissionDecision::Allowed
            }
        };
        check(self.policy) && (self.policy.mode == self.global.mode || check(self.global))
    }

    pub fn bubble(&self, text: &str, actions: &mut Vec<DirectorAction>) -> bool {
        if self.quiet {
            return false;
        }
        if !self.allowed("bubble", R0) {
            actions.push(DirectorAction::Denied("bubble"));
            return false;
        }
        actions.push(DirectorAction::Bubble(text.into()));
        true
    }

    pub async fn toast(&self, text: &str, actions: &mut Vec<DirectorAction>) -> bool {
        if self.quiet {
            return false;
        }
        let action = if !self.allowed("toast", R1) {
            DirectorAction::Denied("toast")
        } else if matches!(
            timeout(
                Duration::from_millis(25),
                self.platform.send_toast("桌宠", text)
            )
            .await,
            Ok(Ok(()))
        ) {
            DirectorAction::Toast(text.into())
        } else {
            DirectorAction::Failed("toast")
        };
        let sent = matches!(action, DirectorAction::Toast(_));
        actions.push(action);
        sent
    }

    pub fn initial(&self, batch: &mut ActiveBatch, actions: &mut Vec<DirectorAction>) {
        if self.quiet {
            if self.allowed("quiet_badge", R0) {
                actions.push(DirectorAction::QuietBadge);
            }
        } else if !self.bubble(&batch.bubble_text(), actions) {
            batch.cap = R0;
        }
    }

    async fn acquire(&self) -> [MutexGuard<'_, ()>; 3] {
        use Resource::*;
        [
            self.resources[&Audio].lock().await,
            self.resources[&WindowFocus].lock().await,
            self.resources[&Overlay].lock().await,
        ]
    }

    pub async fn advance(
        &self,
        batch: &mut ActiveBatch,
        audio_active: bool,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<()> {
        let next = match batch.escalation_rung {
            0 => R1,
            1 => R2,
            2 => R3,
            3 => R4,
            _ => return Ok(()),
        };
        if self.quiet
            || batch.rest_started
            || !batch.any_needs_attention()
            || next > batch.cap
            || self.now < batch.next_step
            || batch.cancel.is_cancelled()
        {
            return Ok(());
        }
        batch.next_step = self.now.saturating_add(batch.grace);
        // Do not replay a partially dispatched step on an I/O failure.
        let cap = batch.cap;
        batch.cap = Rung::R0;
        let run_ids = batch.run_ids();
        let reached = match next {
            R1 => {
                let text = batch.bubble_text();
                if self.bubble(&text, actions) && self.toast(&text, actions).await {
                    R1
                } else {
                    R0
                }
            }
            R2 if self.allowed("click_through_vfx", R2) => {
                actions.push(DirectorAction::ClickThroughVfx);
                R2
            }
            R3 => {
                let pause = audio_active
                    && (self.global.mode != InterventionMode::Custom
                        || self.global.allow_media_pause)
                    && self.policy.mode != InterventionMode::Standard
                    && self.global.mode != InterventionMode::Standard;
                let locks = tokio::select! {
                    biased;
                    _ = batch.cancel.cancelled()=>return Ok(()),
                    guards = self.acquire()=>guards,
                };
                let result = self.intervene(batch, pause, actions).await;
                drop(locks);
                // A denial after minimize must not strand a window or leave
                // the volume down for the rest of the reminder.
                if !matches!(result, Ok(R3)) {
                    let refs: Vec<&str> = run_ids.iter().map(String::as_str).collect();
                    self.restore(Some(&refs), "intervention_aborted", actions)
                        .await?;
                }
                result?
            }
            R4 => {
                let _window = tokio::select! {
                    biased;
                    _ = batch.cancel.cancelled()=>return Ok(()),
                    guard = self.resources[&Resource::WindowFocus].lock()=>guard,
                };
                if batch.cancel.is_cancelled() {
                    return Ok(());
                }
                if !self.allowed(LOCK_SCREEN, R4) {
                    self.bubble("锁屏未获授权，已保留较低强度提醒", actions);
                    actions.push(DirectorAction::Denied(LOCK_SCREEN));
                    R3
                } else if self.platform.lock_workstation().await.is_ok() {
                    actions.push(DirectorAction::LockRequested);
                    R4
                } else {
                    actions.push(DirectorAction::Failed(LOCK_SCREEN));
                    R3
                }
            }
            _ => {
                actions.push(DirectorAction::Denied("click_through_vfx"));
                R1
            }
        };
        batch.cap = if reached == next { cap } else { reached };
        batch.escalation_rung = reached as i64;
        batch.sync_escalation_rung(self.db, self.now)
    }

    pub async fn start_rest_overlay(
        &self,
        batch: &mut ActiveBatch,
        target_run_id: &str,
        duration_ms: u64,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<bool> {
        if self.quiet || !self.allowed("rest_overlay", R3) {
            actions.push(DirectorAction::Denied("rest_overlay"));
            return Ok(false);
        }
        let _overlay = self.resources[&Resource::Overlay].lock().await;
        if batch.cancel.is_cancelled() {
            return Ok(false);
        }
        if !self.allowed("rest_overlay", R3) {
            actions.push(DirectorAction::Denied("rest_overlay"));
            return Ok(false);
        }
        self.snapshot(
            target_run_id,
            ActionType::RestOverlay,
            json!({"visible":false}),
        )?;
        batch.overlay_run_id = Some(target_run_id.to_owned());
        batch.overlay_duration = duration_ms;
        batch.overlay_since = None;
        actions.push(DirectorAction::RestOverlay { duration_ms });
        Ok(true)
    }

    fn snapshot(
        &self,
        run_id: &str,
        action: ActionType,
        before: Value,
    ) -> Result<InterventionSnapshot> {
        let snap = InterventionSnapshot {
            id: crate::uid(),
            task_run_id: Some(run_id.to_owned()),
            action_type: action,
            before_state_json: before,
            restored: false,
            restored_at_ms: None,
            restore_reason: None,
            created_at_ms: self.now,
        };
        self.db.save_snapshot(&snap)?;
        Ok(snap)
    }

    fn close(&self, snap: &mut InterventionSnapshot, reason: &str) -> Result<()> {
        snap.restored = true;
        snap.restored_at_ms = Some(self.now);
        snap.restore_reason = Some(reason.into());
        self.db.save_snapshot(snap)
    }

    async fn intervene(
        &self,
        batch: &mut ActiveBatch,
        pause: bool,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<Rung> {
        let primary_run_id = batch.primary_item().run.id.clone();
        // Check the whole group before touching the desktop, then re-evaluate
        // at dispatch after any awaits (a grant may have been revoked).
        for tool in ["volume_adjust", "rest_overlay"]
            .into_iter()
            .chain(pause.then_some("media_pause"))
        {
            if !self.allowed(tool, R3) {
                actions.push(DirectorAction::Denied(tool));
                return Ok(R2);
            }
        }
        // Try the privileged operation first. UIPI must leave no other R3 effect.
        let minimize = |p: DirectorPolicy| {
            matches!(
                p.mode,
                InterventionMode::Strict | InterventionMode::SelfDiscipline
            ) || (p.mode == InterventionMode::Custom && p.custom.allow_minimize)
        };
        if minimize(self.policy) && minimize(self.global) {
            if !self.allowed("window_minimize", R3) {
                actions.push(DirectorAction::Denied("window_minimize"));
                return Ok(R2);
            }
            // PlatformAdapter exposes the opaque token only as the result of
            // minimize. Journal intent first; never guess a handle on recovery.
            let mut snap = self.snapshot(
                &primary_run_id,
                ActionType::WindowMinimize,
                json!({"target":"foreground","handle_pending":true}),
            )?;
            match self.platform.minimize_for_reminder(&batch.cancel).await {
                Ok(window) => {
                    snap.before_state_json = json!(window);
                    if let Err(error) = self.db.save_snapshot(&snap) {
                        if self.allowed(WINDOW_RESTORE, R0) {
                            self.platform
                                .restore_window(&window)
                                .await
                                .map_err(|_| MemoryError::Invalid("window rollback failed"))?;
                        }
                        return Err(error);
                    }
                    if batch.cancel.is_cancelled() {
                        return Ok(R2);
                    }
                    actions.push(DirectorAction::WindowMinimized);
                }
                Err(PlatformError::PrivilegeInsufficientUipi) => {
                    let decision = downgrade_on_failure(R3, Reason::PrivilegeInsufficientUipi);
                    self.close(&mut snap, "privilege_insufficient_uipi")?;
                    let notice = "当前窗口权限较高，已改为温和提醒";
                    self.warn(
                        notice,
                        json!({"decision":"downgraded","reason":"privilege_insufficient_uipi","run_id":primary_run_id}),
                    )?;
                    self.bubble(notice, actions);
                    self.toast(notice, actions).await;
                    if matches!(
                        decision,
                        PermissionDecision::Downgraded { max_rung: R2, .. }
                    ) && self.allowed("click_through_vfx", R2)
                    {
                        actions.push(DirectorAction::ClickThroughVfx);
                        return Ok(R2);
                    }
                    return Ok(R1);
                }
                Err(_) => {
                    self.close(&mut snap, "minimize_failed")?;
                    actions.push(DirectorAction::Failed("window_minimize"));
                    return Ok(R2);
                }
            }
        }
        if batch.cancel.is_cancelled() {
            return Ok(R2);
        }
        if !self.allowed("volume_adjust", R3) {
            actions.push(DirectorAction::Denied("volume_adjust"));
            return Ok(R2);
        }
        let Ok(before) = self.platform.get_master_volume().await else {
            actions.push(DirectorAction::Failed("volume_adjust"));
            return Ok(R2);
        };
        if batch.cancel.is_cancelled() {
            return Ok(R2);
        }
        self.snapshot(&primary_run_id, ActionType::VolumeAdjust, json!(before))?;
        let target = VolumeSnapshot {
            master_scalar: before.master_scalar
                * if self.global.mode == InterventionMode::Custom {
                    1.0 - f32::from(self.global.volume_dim_percent) / 100.
                } else {
                    0.5
                },
            ..before
        };
        if !self.set_volume(&target).await {
            actions.push(DirectorAction::Failed("volume_adjust"));
            return Ok(R2);
        }
        actions.push(DirectorAction::VolumeAdjusted(target.master_scalar));

        // Play/pause is a toggle. Never issue it on silence or an unknown sensor.
        if pause && !batch.cancel.is_cancelled() {
            if !self.allowed("media_pause", R3) {
                actions.push(DirectorAction::Denied("media_pause"));
                return Ok(R2);
            }
            let mut media = self.snapshot(
                &primary_run_id,
                ActionType::MediaPause,
                json!({"audio_active":true}),
            )?;
            if self.platform.media_play_pause().await.is_err() {
                self.close(&mut media, "media_pause_failed")?;
                actions.push(DirectorAction::Failed("media_pause"));
                return Ok(R2);
            }
            actions.push(DirectorAction::MediaPauseRequested);
        }

        if batch.cancel.is_cancelled() {
            return Ok(R2);
        }
        if !self.allowed("rest_overlay", R3) {
            actions.push(DirectorAction::Denied("rest_overlay"));
            return Ok(R2);
        }
        let (target_run_id, duration_ms) = batch.overlay_target();
        let target_run_id = target_run_id.to_owned();
        self.snapshot(
            &target_run_id,
            ActionType::RestOverlay,
            json!({"visible":false}),
        )?;
        batch.overlay_run_id = Some(target_run_id);
        batch.overlay_duration = duration_ms;
        actions.push(DirectorAction::RestOverlay { duration_ms });
        Ok(R3)
    }

    async fn set_volume(&self, target: &VolumeSnapshot) -> bool {
        let passed = (0.0..=1.0).contains(&target.master_scalar)
            && self
                .platform
                .set_master_volume(target.master_scalar, target.muted)
                .await
                .is_ok()
            && self
                .platform
                .get_master_volume()
                .await
                .is_ok_and(|v| matches_volume(target, &v));
        VerificationGate::accepts(
            &VerificationSpec {
                kind: VerificationKind::PostConditionReadback,
                expected: json!(target),
                strict: true,
            },
            &VerificationResult {
                passed,
                class: if passed { SystemInferred } else { Unverifiable },
                evidence: "volume readback".into(),
                checked_at_ms: self.now,
            },
        )
    }

    pub fn warn(&self, summary: &str, data: Value) -> Result<()> {
        self.db.append_audit_event(&audit_event(
            self.now,
            "security",
            Severity::Warn,
            summary,
            data,
        ))
    }

    async fn restore_one(&self, snap: &InterventionSnapshot) -> bool {
        match snap.action_type {
            ActionType::VolumeAdjust if self.allowed(VOLUME_RESTORE, R0) => {
                let Ok(before) =
                    serde_json::from_value::<VolumeSnapshot>(snap.before_state_json.clone())
                else {
                    return false;
                };
                self.set_volume(&before).await
            }
            ActionType::WindowMinimize if self.allowed(WINDOW_RESTORE, R0) => {
                let Ok(window) =
                    serde_json::from_value::<WindowSnapshot>(snap.before_state_json.clone())
                else {
                    return false;
                };
                self.platform.restore_window(&window).await.is_ok()
            }
            // Host clears overlay/audio on cancellation. Never blindly toggle playback.
            ActionType::RestOverlay | ActionType::MediaPause => true,
            _ => false,
        }
    }

    pub async fn restore(
        self,
        runs: Option<&[&str]>,
        reason: &str,
        actions: &mut Vec<DirectorAction>,
    ) -> Result<(Vec<String>, Vec<String>)> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        let locks = timeout(Duration::from_millis(40), self.acquire()).await;
        let mut pending = self.db.pending_snapshots()?;
        pending.retain(|s| {
            runs.is_none_or(|ids| s.task_run_id.as_deref().is_some_and(|id| ids.contains(&id)))
        });
        if reason != "intervention_aborted" || !pending.is_empty() {
            actions.push(DirectorAction::ClearIntervention);
        }
        // UUIDv7 generation order breaks ties for effects in one virtual tick.
        pending.sort_by(|a, b| b.created_at_ms.cmp(&a.created_at_ms).then(b.id.cmp(&a.id)));
        let mut restored = vec![];
        let mut failed = vec![];
        for mut snap in pending {
            let now = tokio::time::Instant::now();
            let ok = locks.is_ok()
                && now < deadline
                && timeout_at(
                    deadline.min(now + Duration::from_millis(70)),
                    self.restore_one(&snap),
                )
                .await
                .unwrap_or(false);
            if ok && self.close(&mut snap, reason).is_ok() {
                restored.push(snap.id);
            } else {
                failed.push(snap.id);
            }
        }
        if !failed.is_empty() {
            self.warn("部分干预状态未能恢复", json!({"failed_ids":failed}))?;
            actions.push(DirectorAction::Failed("restore"));
        }
        Ok((restored, failed))
    }
}
