//! [V1-Must] Virtual time, real SQLite and gateway, scripted platform.
use async_trait::async_trait;
use pet_agent::{
    AgentRuntime, DirectorAction::*, DirectorContext, DirectorPolicy, DirectorTick, PetDirector,
};
use pet_behavior::{BehaviorEvent, FpsTier, PetSpecies};
use pet_core::{
    InterventionMode::{self, *},
    PresenceState, RiskLevel,
    VerificationClass::*,
};
use pet_memory::{
    ActionType::{self, MediaPause, VolumeAdjust, WindowMinimize},
    LocalPath, MemoryDb, Pet, RenderMode, Rule,
    RuleType::{self, *},
    RunStatus, Severity,
};
use pet_platform::{mock::MockPlatformAdapter, *};
use pet_security::{
    CustomPolicy, GrantDecision, GrantScope, PermissionGrantRecord, PermissionGrantStore, Rung,
    UsageLedgerStore, UsageTotals, LOCK_SCREEN,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

struct Probe {
    mock: MockPlatformAdapter,
    db: Arc<MemoryDb>,
    calls: Mutex<Vec<&'static str>>,
}

impl Probe {
    fn log(&self, name: &'static str, kind: ActionType) {
        assert!(self
            .db
            .pending_snapshots()
            .unwrap()
            .iter()
            .any(|s| s.action_type == kind && !s.restored));
        self.calls.lock().unwrap().push(name);
    }
    fn count(&self, name: &str) -> usize {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|&&v| v == name)
            .count()
    }
}

type PlatformResult<T> = Result<T, PlatformError>;
#[async_trait]
impl PlatformAdapter for Probe {
    fn platform_kind(&self) -> &'static str {
        self.mock.platform_kind()
    }
    async fn sample_presence(&self) -> PlatformResult<PresenceSignals> {
        self.mock.sample_presence().await
    }
    async fn get_master_volume(&self) -> PlatformResult<VolumeSnapshot> {
        self.mock.get_master_volume().await
    }
    async fn set_master_volume(&self, v: f32, m: bool) -> PlatformResult<()> {
        self.log("volume", VolumeAdjust);
        self.mock.set_master_volume(v, m).await
    }
    async fn media_play_pause(&self) -> PlatformResult<()> {
        self.log("media", MediaPause);
        self.mock.media_play_pause().await
    }
    async fn minimize_foreground_window(&self) -> PlatformResult<WindowSnapshot> {
        self.log("minimize", WindowMinimize);
        self.mock.minimize_foreground_window().await
    }
    async fn restore_window(&self, w: &WindowSnapshot) -> PlatformResult<()> {
        self.log("restore", WindowMinimize);
        self.mock.restore_window(w).await
    }
    async fn lock_workstation(&self) -> PlatformResult<()> {
        self.calls.lock().unwrap().push("lock");
        self.mock.lock_workstation().await
    }
    async fn send_toast(&self, title: &str, body: &str) -> PlatformResult<()> {
        self.mock.send_toast(title, body).await
    }
    async fn check_foreground_privilege(&self) -> PlatformResult<()> {
        self.mock.check_foreground_privilege().await
    }
    async fn dpapi_smoke_probe(&self) -> PlatformResult<DpapiSmokeResult> {
        self.mock.dpapi_smoke_probe().await
    }
    async fn list_monitors(&self) -> PlatformResult<Vec<MonitorRect>> {
        self.mock.list_monitors().await
    }
    async fn set_autostart(&self, v: bool) -> PlatformResult<()> {
        self.mock.set_autostart(v).await
    }
    async fn get_autostart(&self) -> PlatformResult<bool> {
        self.mock.get_autostart().await
    }
    async fn run_sandboxed_command(
        &self,
        s: SandboxedProcessSpec,
        c: CancellationToken,
    ) -> PlatformResult<SandboxedProcessOutput> {
        self.mock.run_sandboxed_command(s, c).await
    }
}

struct Fixture {
    runtime: AgentRuntime<'static>,
    db: Arc<MemoryDb>,
    platform: Arc<Probe>,
    _dir: tempfile::TempDir,
}

const DUE: i64 = 60_000;
impl Fixture {
    fn new(kind: RuleType) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(MemoryDb::open(dir.path().join("director.db")).unwrap());
        db.save_pet(&Pet {
            pet_id: "p".into(),
            display_name: "pet".into(),
            render_mode: RenderMode::Procedural,
            pack_path: LocalPath("pack".into()),
            soul_path: LocalPath("soul.md".into()),
            soul_sha256: "hash".into(),
            is_active: true,
            slot_index: 0,
            enabled: true,
            created_at_ms: 0,
            updated_at_ms: 0,
        })
        .unwrap();
        db.save_rule(&Rule {
            id: "rule".into(),
            rule_type: kind,
            title: "休息提醒".into(),
            description: None,
            schedule_json: json!({"minutes":1,"repeat":true}),
            verification_json: json!({}),
            intervention_mode: None,
            max_escalation_rung: 4,
            enabled: true,
            last_triggered_ms: None,
            next_due_ms: Some(DUE),
            created_by: "user".into(),
            created_at_ms: 0,
            updated_at_ms: 0,
        })
        .unwrap();
        let platform = Arc::new(Probe {
            mock: MockPlatformAdapter::default(),
            db: db.clone(),
            calls: Mutex::default(),
        });
        let runtime = AgentRuntime::new(db.clone(), platform.clone());
        Self {
            runtime,
            db,
            platform,
            _dir: dir,
        }
    }
    fn director(&self, mode: InterventionMode) -> PetDirector<'_> {
        PetDirector::new(
            &self.runtime,
            "p",
            PetSpecies::Pikachu,
            DirectorPolicy {
                mode,
                ..Default::default()
            },
            0,
        )
        .unwrap()
    }
    fn grant(&self) {
        self.db
            .save_grant(&PermissionGrantRecord {
                id: "opt".into(),
                scope_type: GrantScope::LockScreenOptIn,
                scope_pattern: LOCK_SCREEN.into(),
                risk_level: RiskLevel::L1OptIn,
                decision: GrantDecision::Allow,
                note: None,
                expires_at_ms: None,
                created_at_ms: 0,
            })
            .unwrap();
    }
    fn sample(&self, idle: Option<u64>, audio: bool, focus: bool) {
        self.platform.mock.script_presence([PresenceSignals {
            idle_ms: idle,
            session_locked: Some(false),
            display_off: Some(false),
            suspended: Some(false),
            audio_active: Some(audio),
            fullscreen_or_presentation: Some(focus),
            sampled_at_ms: 0,
        }]);
    }
}

async fn tick(d: &mut PetDirector<'_>, now: i64) -> DirectorTick {
    d.tick(now, DirectorContext::default(), None).await.unwrap()
}

async fn trigger(d: &mut PetDirector<'_>) -> String {
    assert!(tick(d, 0).await.actions.is_empty());
    assert!(tick(d, DUE - 1).await.actions.is_empty());
    let first = tick(d, DUE).await;
    assert_eq!(first.sitting_ms, DUE as u64);
    assert_eq!(first.actions, [Bubble("休息提醒".into())]);
    assert_eq!(first.directive.animation_state, "intervention_yield");
    d.active_run().unwrap().id.clone()
}

async fn r3(d: &mut PetDirector<'_>, grace: i64) -> DirectorTick {
    assert!(tick(d, DUE + grace - 1).await.actions.is_empty());
    assert!(tick(d, DUE + grace)
        .await
        .actions
        .iter()
        .any(|a| matches!(a, Toast(_))));
    assert_eq!(tick(d, DUE + grace * 2).await.actions, [ClickThroughVfx]);
    tick(d, DUE + grace * 3).await
}

#[tokio::test]
async fn rest_input_and_explicit_confirmation_are_distinct_evidence() {
    for mode in [Strict, Gentle, Standard, SelfDiscipline] {
        let f = Fixture::new(StandUp);
        let mut d = f.director(mode);
        let id = trigger(&mut d).await;
        let reset = matches!(mode, Strict | SelfDiscipline);
        f.sample(Some(45_000), false, false);
        tick(&mut d, DUE + 45_000).await;
        f.sample(Some(0), false, false);
        let caught = tick(&mut d, DUE + 60_000).await;
        assert!(caught.actions.contains(&CheatCaught { reset_timer: reset }));
        assert_eq!(f.db.pet_state("p").unwrap().cheat_count_7d, 1);
        f.sample(Some(120_000), false, false);
        tick(&mut d, DUE + 180_000).await;
        if reset {
            assert_eq!(f.db.task_run(&id).unwrap().verification_class, None);
            f.sample(Some(180_000), false, false);
            let inferred = tick(&mut d, DUE + 240_000).await;
            assert!(inferred.actions.iter().any(|a|matches!(a,Verification{class:SystemInferred,confidence:Some(c),..} if *c>0.0&&*c<1.0)));
            let run = f.db.task_run(&id).unwrap();
            assert_eq!(run.verification_class, Some(SystemInferred));
            assert_eq!(run.status, RunStatus::Verifying);
            assert_eq!(
                f.db.task(&run.task_id).unwrap().verification_class,
                Some(SystemInferred)
            );
            assert!(d.confirm_reminder("stale", DUE + 241_000).await.is_err());
            d.confirm_reminder(&id, DUE + 241_000).await.unwrap();
            assert_eq!(
                f.db.task_run(&id).unwrap().verification_class,
                Some(UserConfirmed)
            );
            assert_eq!(
                f.db.task(&run.task_id).unwrap().verification_class,
                Some(UserConfirmed)
            );
            assert_eq!(f.db.pet_state("p").unwrap().compliance_streak, 1);
        } else {
            assert_eq!(
                f.db.task_run(&id).unwrap().verification_class,
                Some(Unverifiable)
            );
            assert!(d.active_run().is_none());
        }
    }
}

#[tokio::test]
async fn stand_up_escalation_and_gentle_ceiling() {
    for (mode, grace) in [(Strict, 180_000), (Gentle, 600_000)] {
        let f = Fixture::new(StandUp);
        let mut rule = f.db.rule("rule").unwrap();
        rule.verification_json = json!({"duration_ms":1_500_000});
        f.db.save_rule(&rule).unwrap();
        let mut d = f.director(mode);
        trigger(&mut d).await;
        let max = if mode == Strict { 3 } else { 1 };
        for i in 1..=max + 1 {
            tick(&mut d, DUE + i * grace - 1).await;
            assert_eq!(d.active_run().unwrap().escalation_rung, i - 1);
            tick(&mut d, DUE + i * grace).await;
            assert_eq!(d.active_run().unwrap().escalation_rung, i.min(max));
            if mode == Strict && i >= 2 {
                assert_eq!(
                    d.signature_skill(),
                    if i == 2 {
                        "quick_attack"
                    } else {
                        "thunder_wave"
                    }
                );
            }
        }
        assert_eq!(f.platform.mock.is_minimized(), mode == Strict);
    }
}

#[tokio::test]
async fn uipi_downgrade_is_permanent_for_this_run() {
    for (mode, grace) in [(Strict, 180_000), (SelfDiscipline, 90_000)] {
        let f = Fixture::new(DrinkWater);
        f.grant();
        f.platform.mock.inject_uipi_error(true);
        let mut d = f.director(mode);
        trigger(&mut d).await;
        let denied = r3(&mut d, grace).await;
        let msg = "当前窗口权限较高，已改为温和提醒";
        assert_eq!(
            denied.actions,
            [Bubble(msg.into()), Toast(msg.into()), ClickThroughVfx]
        );
        for step in 4..=6 {
            assert!(tick(&mut d, DUE + step * grace).await.actions.is_empty());
        }
        assert_eq!(d.active_run().unwrap().escalation_rung, 2);
        assert_eq!(f.platform.count("minimize"), 1);
        assert_eq!(f.platform.count("lock"), 0);
        assert_eq!(f.platform.count("volume"), 0);
        assert!(f.db.pending_snapshots().unwrap().is_empty());
        assert!(f
            .db
            .recent_audit_events("security", 4)
            .unwrap()
            .iter()
            .any(|e| e.severity == Severity::Warn && e.summary_redacted == msg));
    }
}

#[tokio::test]
async fn only_live_opt_in_with_permitted_mode_and_no_focus_can_lock() {
    for (mode, grace, grant, focus, expected) in [
        (SelfDiscipline, 90_000, false, false, 0),
        (SelfDiscipline, 90_000, true, false, 1),
        (Strict, 180_000, true, false, 0),
        (Standard, 300_000, true, false, 0),
        (SelfDiscipline, 90_000, true, true, 0),
        (Dnd, 90_000, true, false, 0),
    ] {
        let f = Fixture::new(DrinkWater);
        if grant {
            f.grant();
        }
        f.sample(Some(0), true, focus);
        let mut d = f.director(mode);
        if focus || mode == Dnd {
            tick(&mut d, 0).await;
            let first = tick(&mut d, DUE).await;
            assert_eq!(first.actions, [QuietBadge]);
            assert_eq!(first.directive.target_fps_tier, FpsTier::PausedZero);
            for i in 1..=4 {
                assert!(tick(&mut d, DUE + i * grace).await.actions.is_empty());
            }
            assert!(f.platform.mock.take_toasts().is_empty());
            assert_eq!(f.platform.count("volume"), 0);
            assert_eq!(d.active_run().unwrap().escalation_rung, 0);
        } else {
            trigger(&mut d).await;
            let third = r3(&mut d, grace).await;
            assert!(third
                .actions
                .iter()
                .any(|a| matches!(a, RestOverlay { .. })));
            assert_eq!(f.platform.count("minimize"), usize::from(mode != Standard));
            assert_eq!(f.platform.count("media"), usize::from(mode != Standard));
            let last = tick(&mut d, DUE + grace * 4).await;
            assert_eq!(last.actions.contains(&LockRequested), expected == 1);
            assert_eq!(d.active_run().unwrap().escalation_rung, 3 + expected as i64);
        }
        assert_eq!(f.platform.count("lock"), expected);
    }
}

#[tokio::test]
async fn emergency_rolls_back_in_reverse_and_suppresses_for_fifteen_minutes() {
    let f = Fixture::new(DrinkWater);
    f.sample(Some(0), true, false);
    let mut d = f.director(Strict);
    let run = trigger(&mut d).await;
    let third = r3(&mut d, 180_000).await;
    assert!(third
        .actions
        .iter()
        .any(|a| matches!(a, RestOverlay { .. })));
    assert!(f.platform.mock.is_minimized());
    assert_eq!(
        f.platform.get_master_volume().await.unwrap().master_scalar,
        0.25
    );
    let pending = f.db.pending_snapshots().unwrap();
    assert_eq!(pending.len(), 4);
    let token = d.active_token().unwrap();
    let now = DUE + 540_001;
    let start = std::time::Instant::now();
    let report = d.emergency_recover(&token, now).await.unwrap();
    assert!(start.elapsed().as_millis() < 200 && report.elapsed_ms < 200);
    assert!(token.is_cancelled() && d.active_run().is_none());
    assert!(report.failed_ids.is_empty());
    assert_eq!(report.actions.first(), Some(&ClearIntervention));
    let order = report
        .restored_ids
        .iter()
        .map(|id| {
            let snap = f.db.snapshot(id).unwrap();
            assert!(snap.restored);
            assert_eq!(snap.restore_reason.as_deref(), Some("emergency_hotkey"));
            assert_eq!(snap.restored_at_ms, Some(now));
            snap.action_type
        })
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        [
            ActionType::RestOverlay,
            MediaPause,
            VolumeAdjust,
            WindowMinimize
        ]
    );
    assert_eq!(
        *f.platform.calls.lock().unwrap(),
        ["minimize", "volume", "media", "volume", "restore"]
    );
    assert!(f.db.pending_snapshots().unwrap().is_empty());
    assert!(!f.platform.mock.is_minimized());
    assert_eq!(
        f.platform.get_master_volume().await.unwrap().master_scalar,
        0.5
    );
    assert_eq!(
        f.db.task_run(&run).unwrap().verification_class,
        Some(Skipped)
    );
    assert_eq!(
        f.platform.mock.take_toasts().last().unwrap().1,
        "已紧急恢复系统状态"
    );
    assert_eq!(
        f.db.recent_audit_events("security", 1).unwrap()[0].severity,
        Severity::Warn
    );
    assert_eq!(report.cooldown_until_ms, now + 900_000);
    assert!(tick(&mut d, now + 899_999).await.actions.is_empty());
    assert!(d.active_run().is_none());
    assert!(!tick(&mut d, now + 900_000).await.actions.is_empty());
}

#[tokio::test]
async fn local_day_has_no_model_usage_and_persists_only_on_edges_or_flush() {
    let f = Fixture::new(DrinkWater);
    assert!(f.runtime.planner.is_none());
    let mut d = f.director(Gentle);
    let first = tick(&mut d, 0).await;
    tick(&mut d, 59_999).await;
    assert!(f.db.pet_state("p").is_err());
    let mut edges = 0;
    let mut previous = first.session_id;
    for minute in 1..=1440 {
        let now = minute * 60_000;
        f.sample(
            Some(if minute % 60 < 10 { 360_000 } else { 0 }),
            false,
            false,
        );
        let step = d
            .tick(
                now,
                DirectorContext {
                    local_hour: ((minute / 60) % 24) as u8,
                    local_minute: (minute % 60) as u8,
                    day_bucket: (minute / 1440) as u64,
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        if step.presence.transition.is_some() {
            assert_eq!(
                f.db.presence_session(&previous).unwrap().ended_at_ms,
                Some(now)
            );
            let open = f.db.presence_session(&step.session_id).unwrap();
            assert_eq!(open.state, step.presence.state);
            assert_eq!(open.evidence_json, step.presence.evidence_json);
            assert!(open.ended_at_ms.is_none());
            previous = step.session_id;
            edges += 1;
        }
    }
    assert!(edges >= 47);
    assert!(!f.db.recent_tasks(1).unwrap().is_empty());
    assert_eq!(f.db.pet_state("p").unwrap().updated_at_ms, 86_400_000);
    d.tick(
        86_400_001,
        DirectorContext {
            day_bucket: 1,
            ..Default::default()
        },
        Some(BehaviorEvent::PetHead),
    )
    .await
    .unwrap();
    assert_eq!(
        f.db.pet_state("p").unwrap().last_interaction_ms,
        Some(86_400_001)
    );
    assert_eq!(
        f.db.usage_totals(None, 86_400_001).unwrap(),
        UsageTotals::default()
    );
    assert_eq!(
        f.db.usage_totals(None, 86_399_999).unwrap(),
        UsageTotals::default()
    );
}

#[tokio::test]
async fn custom_policy_respects_revocation_and_its_own_switch() {
    for (allow_lock_screen, revoke, expected) in
        [(true, false, 1), (false, false, 0), (true, true, 0)]
    {
        let f = Fixture::new(CustomSchedule);
        let mut rule = f.db.rule("rule").unwrap();
        rule.schedule_json = json!({});
        f.db.save_rule(&rule).unwrap();
        f.grant();
        let policy = DirectorPolicy {
            mode: Custom,
            custom_grace_ms: 1_000,
            custom: CustomPolicy {
                max_rung: Rung::R4,
                allow_minimize: false,
                allow_lock_screen,
            },
            ..Default::default()
        };
        let mut d = PetDirector::new(&f.runtime, "p", PetSpecies::Pikachu, policy, 0).unwrap();
        let id = trigger(&mut d).await;
        assert!(f.db.list_rules(true).unwrap().is_empty());
        r3(&mut d, 1_000).await;
        if revoke {
            assert!(f.db.revoke_grant("opt").unwrap());
        }
        tick(&mut d, DUE + 4_000).await;
        assert_eq!(f.platform.count("lock"), expected);
        assert_eq!(f.platform.count("minimize"), 0);
        d.skip_reminder(&id, DUE + 5_000).await.unwrap();
        assert_eq!(
            f.db.task_run(&id).unwrap().verification_class,
            Some(Skipped)
        );
        assert!(f.db.pending_snapshots().unwrap().is_empty());
    }
}

#[tokio::test]
async fn focus_after_overlay_restores_and_prevents_lock() {
    let f = Fixture::new(DrinkWater);
    f.grant();
    let mut d = f.director(SelfDiscipline);
    trigger(&mut d).await;
    r3(&mut d, 90_000).await;
    let quiet = d
        .tick(
            DUE + 360_000,
            DirectorContext {
                focus_or_fullscreen_dnd: true,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(quiet.actions, [ClearIntervention, QuietBadge]);
    assert_eq!(quiet.directive.target_fps_tier, FpsTier::PausedZero);
    assert!(f.db.pending_snapshots().unwrap().is_empty());
    assert!(!f.platform.mock.is_minimized());
    assert_eq!(f.platform.count("lock"), 0);
    assert_eq!(d.active_run().unwrap().escalation_rung, 0);
}

#[tokio::test]
async fn countdown_requires_display_and_unknown_cannot_prove_rest() {
    let f = Fixture::new(LookAway);
    let mut d = f.director(Standard);
    let id = trigger(&mut d).await;
    r3(&mut d, 300_000).await;
    tick(&mut d, DUE + 921_000).await;
    assert_eq!(d.active_run().unwrap().verification_class, None);
    d.overlay_started(&id, DUE + 921_000).unwrap();
    tick(&mut d, DUE + 940_999).await;
    assert_eq!(d.active_run().unwrap().verification_class, None);
    tick(&mut d, DUE + 941_000).await;
    assert_eq!(
        f.db.task_run(&id).unwrap().verification_class,
        Some(CountdownCompleted)
    );
    assert!(f.db.pending_snapshots().unwrap().is_empty());

    let f = Fixture::new(StandUp);
    let mut d = f.director(Gentle);
    let id = trigger(&mut d).await;
    f.sample(None, false, false);
    assert_eq!(
        tick(&mut d, DUE + 180_000).await.presence.state,
        PresenceState::Unknown
    );
    assert_eq!(
        f.db.task_run(&id).unwrap().verification_class,
        Some(Unverifiable)
    );
}

#[tokio::test]
async fn failed_restore_stays_pending_without_false_success() {
    let f = Fixture::new(DrinkWater);
    let mut d = f.director(Strict);
    trigger(&mut d).await;
    r3(&mut d, 180_000).await;
    f.platform.mock.inject_uipi_error(true);
    let token = d.active_token().unwrap();
    let report = d.emergency_recover(&token, DUE + 541_000).await.unwrap();
    let pending = f.db.pending_snapshots().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].action_type, WindowMinimize);
    assert_eq!(report.failed_ids, [pending[0].id.clone()]);
    assert!(report.actions.contains(&Failed("restore")));
    assert!(!f
        .platform
        .mock
        .take_toasts()
        .iter()
        .any(|(_, body)| body == "已紧急恢复系统状态"));
    f.platform.mock.inject_uipi_error(false);
    let retry = d.emergency_recover(&token, DUE + 542_000).await.unwrap();
    assert_eq!(retry.restored_ids, report.failed_ids);
    assert!(!f.platform.mock.is_minimized());
}

#[tokio::test]
async fn explicit_tool_denials_close_the_escalation_path() {
    for tool in [
        "bubble",
        "toast",
        "click_through_vfx",
        "window_minimize",
        "volume_adjust",
        "media_pause",
        "rest_overlay",
        LOCK_SCREEN,
    ] {
        let f = Fixture::new(DrinkWater);
        f.grant();
        f.sample(Some(0), true, false);
        f.db.save_grant(&PermissionGrantRecord {
            id: "deny".into(),
            scope_type: GrantScope::Tool,
            scope_pattern: tool.into(),
            risk_level: RiskLevel::L1,
            decision: GrantDecision::Deny,
            note: None,
            expires_at_ms: None,
            created_at_ms: 0,
        })
        .unwrap();
        let mut d = f.director(SelfDiscipline);
        tick(&mut d, 0).await;
        let mut actions = vec![];
        for step in 0..=4 {
            actions.extend(tick(&mut d, DUE + 90_000 * step).await.actions);
        }
        assert!(actions.contains(&Denied(tool)), "{tool}: {actions:?}");
        assert_eq!(f.platform.count("lock"), 0);
        if tool != LOCK_SCREEN {
            assert_eq!(f.platform.count("minimize"), 0);
            assert_eq!(f.platform.count("volume"), 0);
            assert!(f.db.pending_snapshots().unwrap().is_empty());
        }
    }
}

#[tokio::test]
async fn quiet_gentle_rest_is_only_an_inference_even_after_return() {
    let f = Fixture::new(StandUp);
    let mut d = f.director(Gentle);
    let run = trigger(&mut d).await;
    f.sample(Some(180_000), false, false);
    tick(&mut d, DUE + 180_000).await;
    f.sample(Some(0), false, false);
    tick(&mut d, DUE + 181_000).await;
    assert_eq!(
        f.db.task_run(&run).unwrap().verification_class,
        Some(SystemInferred)
    );
    d.confirm_reminder(&run, DUE + 182_000).await.unwrap();
    assert_eq!(
        f.db.task_run(&run).unwrap().verification_class,
        Some(UserConfirmed)
    );
    let mut restarted = f.director(Gentle);
    restarted
        .tick(
            DUE + 183_000,
            DirectorContext::default(),
            Some(BehaviorEvent::PetHead),
        )
        .await
        .unwrap();
    assert_eq!(f.db.pet_state("p").unwrap().compliance_streak, 1);
}

#[tokio::test]
async fn shutdown_at_lock_deadline_only_restores() {
    let f = Fixture::new(DrinkWater);
    f.grant();
    let mut d = f.director(SelfDiscipline);
    let run = trigger(&mut d).await;
    r3(&mut d, 90_000).await;
    let end = DUE + 360_000;
    let result = d
        .tick(
            end,
            DirectorContext::default(),
            Some(BehaviorEvent::Shutdown),
        )
        .await
        .unwrap();
    assert_eq!(f.platform.count("lock"), 0);
    assert!(result.actions.contains(&ClearIntervention));
    assert!(f.db.pending_snapshots().unwrap().is_empty());
    assert_eq!(
        f.db.presence_session(&result.session_id)
            .unwrap()
            .ended_at_ms,
        Some(end)
    );
    assert_eq!(f.db.pet_state("p").unwrap().updated_at_ms, end);
    assert_eq!(
        f.db.task_run(&run).unwrap().verification_class,
        Some(Unverifiable)
    );
}

#[tokio::test]
async fn emergency_rollback_ignores_intervention_ceiling_but_honors_explicit_denials() {
    for (mode, focus, deny) in [
        (Gentle, false, false),
        (Dnd, false, false),
        (Custom, false, false),
        (Strict, true, false),
        (Strict, false, true),
    ] {
        let mut f = Fixture::new(DrinkWater);
        let original = f.platform.get_master_volume().await.unwrap();
        {
            let mut strict = f.director(Strict);
            trigger(&mut strict).await;
            r3(&mut strict, 180_000).await;
        }
        assert!(f.platform.mock.is_minimized());
        assert_ne!(f.platform.get_master_volume().await.unwrap(), original);
        let pending = f.db.pending_snapshots().unwrap();
        assert_eq!(pending.len(), 3);
        f.runtime.config.focus = focus;
        if deny {
            for tool in ["volume_restore", "window_restore"] {
                f.db.save_grant(&PermissionGrantRecord {
                    id: tool.into(),
                    scope_type: GrantScope::Tool,
                    scope_pattern: tool.into(),
                    risk_level: RiskLevel::L0,
                    decision: GrantDecision::Deny,
                    note: None,
                    expires_at_ms: None,
                    created_at_ms: 0,
                })
                .unwrap();
            }
        }
        let mut director = f.director(mode);
        let start = std::time::Instant::now();
        let report = director
            .emergency_recover(&CancellationToken::new(), DUE + 540_001)
            .await
            .unwrap();
        assert!(start.elapsed().as_millis() < 200 && report.elapsed_ms < 200);
        if deny {
            assert_eq!(report.failed_ids.len(), 2);
            assert_eq!(f.db.pending_snapshots().unwrap().len(), 2);
            assert!(f.platform.mock.is_minimized());
            assert_eq!(f.platform.count("restore"), 0);
            assert_eq!(f.platform.count("volume"), 1);
        } else {
            assert!(
                report.failed_ids.is_empty(),
                "{mode:?} focus={focus}: {report:?}"
            );
            assert_eq!(f.platform.get_master_volume().await.unwrap(), original);
            assert!(!f.platform.mock.is_minimized());
            assert_eq!(f.platform.count("restore"), 1);
            for snap in pending {
                let saved = f.db.snapshot(&snap.id).unwrap();
                assert!(saved.restored && saved.restored_at_ms.is_some());
                assert_eq!(saved.restore_reason.as_deref(), Some("emergency_hotkey"));
            }
        }
    }
}

#[tokio::test]
async fn upgrade_m7_pair_keeps_active_pet_and_switches_to_gengar() {
    use pet_agent::ensure_default_workspace_seed;
    let dir = tempfile::tempdir().unwrap();
    let seed = MemoryDb::open(dir.path().join("fresh.db")).unwrap();
    ensure_default_workspace_seed(&seed, 1).unwrap();
    let db = Arc::new(MemoryDb::open(dir.path().join("legacy.db")).unwrap());
    let mut pika = seed.pet("pikachu").unwrap();
    pika.is_active = false;
    let mut maple = seed.pet("maple").unwrap();
    assert_eq!(maple.slot_index, 2);
    maple.is_active = true;
    maple.slot_index = 1;
    maple.display_name = "保留".into();
    db.seed_pets_if_empty(&[pika.clone(), maple.clone()])
        .unwrap();
    assert!(db.pet("gengar").is_err());

    ensure_default_workspace_seed(&db, 1).unwrap();
    maple.slot_index = 2;
    assert_eq!(db.active_pet().unwrap(), maple);
    assert_eq!(db.pet("pikachu").unwrap(), pika);
    let ghost = db.pet("gengar").unwrap();
    assert_eq!(ghost, seed.pet("gengar").unwrap());
    assert_eq!(ghost.slot_index, 1);
    assert!(!ghost.is_active);
    assert_eq!(ghost.soul_sha256.len(), 64);
    let runtime = AgentRuntime::new(db.clone(), Arc::new(MockPlatformAdapter::default()));
    let mut d = PetDirector::for_workspace(&runtime, 2).unwrap();
    d.switch_pet("gengar", 3, Default::default()).await.unwrap();
    assert_eq!(d.pet_id(), "gengar");
    assert_eq!(d.signature_skill(), "shadow_ball");
    let active = db.active_pet().unwrap();
    assert_eq!(active.pet_id, "gengar");
    ensure_default_workspace_seed(&db, 4).unwrap();
    assert_eq!(db.active_pet().unwrap(), active);
    assert!(db.pet_state("maple").is_ok());
}

#[tokio::test]
async fn workspace_seed_is_atomic_and_does_not_resurrect_data() {
    use pet_agent::{ensure_default_workspace_seed, save_reminder_rule, ReminderEdit};
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(MemoryDb::open(dir.path().join("memory.db")).unwrap());
    ensure_default_workspace_seed(&db, 1).unwrap();
    assert_eq!(db.active_pet().unwrap().pet_id, "pikachu");
    let mut maple = db.pet("maple").unwrap();
    maple.display_name = "custom".into();
    db.save_pet(&maple).unwrap();
    let runtime = AgentRuntime::new(db.clone(), Arc::new(MockPlatformAdapter::default()));
    let mut d = PetDirector::for_workspace(&runtime, 1).unwrap();
    d.switch_pet("maple", 2, Default::default()).await.unwrap();
    assert!(db.pet_state("pikachu").is_ok());
    assert_eq!(d.pet_id(), "maple");
    assert!(d.behavior_state().energy > 0.);
    save_reminder_rule(
        &db,
        ReminderEdit::Create {
            rule_type: LookAway,
            minutes: 1,
        },
        3,
    )
    .unwrap();
    tick(&mut d, 3).await;
    tick(&mut d, 60_003).await;
    let active = d.active_summary().unwrap();
    assert_eq!(active.rule_type, LookAway);
    d.delete_reminder_rule(&active.rule_id, 60_004)
        .await
        .unwrap();
    assert!(d.active_summary().is_none());
    ensure_default_workspace_seed(&db, 60_005).unwrap();
    assert!(db.list_rules(false).unwrap().is_empty());
    assert_eq!(db.active_pet().unwrap().display_name, "custom");
    assert_eq!(db.pet("pikachu").unwrap().created_at_ms, 1);
    let other = Fixture::new(DrinkWater);
    ensure_default_workspace_seed(&other.db, 42).unwrap();
    assert!(other.db.pet("pikachu").is_err());
}

#[tokio::test]
async fn host_mode_and_revocation_do_not_bypass_live_lock_gate() {
    use pet_agent::{lock_screen_opt_in, set_lock_screen_opt_in};
    for authorized in [true, false] {
        let f = Fixture::new(DrinkWater);
        let mut d = f.director(Standard);
        d.set_policy(DirectorPolicy {
            mode: SelfDiscipline,
            ..d.policy()
        });
        assert_eq!(d.policy().mode, SelfDiscipline);
        assert!(!lock_screen_opt_in(&f.db, 0));
        set_lock_screen_opt_in(&f.db, true, 1).unwrap();
        assert!(lock_screen_opt_in(&f.db, 1));
        trigger(&mut d).await;
        r3(&mut d, 90_000).await;
        if !authorized {
            f.grant();
            set_lock_screen_opt_in(&f.db, false, DUE + 300_000).unwrap();
        }
        assert_eq!(lock_screen_opt_in(&f.db, DUE + 360_000), authorized);
        tick(&mut d, DUE + 360_000).await;
        assert_eq!(f.platform.count("lock"), usize::from(authorized));
        d.set_policy(DirectorPolicy {
            mode: Dnd,
            ..d.policy()
        });
        let quiet = tick(&mut d, DUE + 360_001).await;
        assert_eq!(quiet.directive.target_fps_tier, FpsTier::PausedZero);
        assert!(d.active_run().is_none());
        assert!(f.db.pending_snapshots().unwrap().is_empty());
        assert_eq!(
            f.db.recent_audit_events("security", 10)
                .unwrap()
                .iter()
                .filter(|e| e.actor == "user")
                .count(),
            if authorized { 1 } else { 2 }
        );
        assert_eq!(
            f.db.usage_totals(None, DUE + 360_001).unwrap(),
            UsageTotals::default()
        );
    }
}

#[tokio::test]
async fn failed_display_and_non_eye_timers_do_not_claim_success() {
    for failed in [false, true] {
        let f = Fixture::new(if failed { LookAway } else { DrinkWater });
        let mut d = f.director(Standard);
        let id = trigger(&mut d).await;
        r3(&mut d, 300_000).await;
        let at = DUE + 900_001;
        if failed {
            assert!(d.overlay_failed("stale", at).await.is_err());
            let actions = d.overlay_failed(&id, at).await.unwrap();
            assert!(actions.contains(&ClearIntervention));
            assert_eq!(
                f.db.task_run(&id).unwrap().verification_class,
                Some(Unverifiable)
            );
        } else {
            d.overlay_started(&id, at).unwrap();
            let elapsed = tick(&mut d, at + 180_000).await;
            assert!(elapsed.actions.contains(&ClearIntervention));
            assert_eq!(d.active_run().unwrap().verification_class, None);
        }
        assert!(f.db.pending_snapshots().unwrap().is_empty());
    }
}
