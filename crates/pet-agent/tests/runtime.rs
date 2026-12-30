use async_trait::async_trait;
use pet_agent::*;
use pet_core::{AppError, IdempotencyKey, RiskLevel, RouteTier, VerificationClass};
use pet_memory::*;
use pet_platform::{mock::MockPlatformAdapter, PlatformAdapter};
use pet_security::{
    GrantDecision, GrantScope, PermissionGrantRecord, PermissionGrantStore, PermissionSource,
};
use serde_json::{json, Value};
use std::{
    fs,
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        Arc,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

fn fixture() -> (
    tempfile::TempDir,
    Arc<MemoryDb>,
    Arc<MockPlatformAdapter>,
    AgentRuntime<'static>,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(MemoryDb::open(dir.path().join("test.db")).unwrap());
    let platform = Arc::new(MockPlatformAdapter::default());
    let mut rt = AgentRuntime::new(db.clone(), platform.clone());
    rt.config.backoff = |_| Duration::ZERO;
    (dir, db, platform, rt)
}
fn request(text: &str, key: &str) -> Request {
    Request::new(text, IdempotencyKey::new(key).unwrap())
}
fn finished(out: Outcome, status: RunStatus) -> (String, String, Option<Value>) {
    match out {
        Outcome::Finished {
            run_id,
            status: s,
            message,
            output,
        } => {
            assert_eq!(s, status, "{message}");
            (run_id, message, output)
        }
        _ => panic!("{out:?}"),
    }
}
fn step(id: &str) -> PlanStep {
    PlanStep {
        step_id: id.into(),
        tool_id: "test".into(),
        args: json!({"password":"private","value":2}),
        depends_on: vec![],
        idempotency_key: IdempotencyKey::new(format!("tool-{id}")).unwrap(),
        side_effect_idempotent: true,
        verification: VerificationSpec {
            kind: VerificationKind::PostConditionReadback,
            expected: json!(2),
            strict: true,
        },
        max_retries: 99,
        timeout_ms: 5000,
    }
}
fn plan(steps: Vec<PlanStep>) -> String {
    json!(TaskPlan {
        goal: "sample".into(),
        route_tier: RouteTier::StrongPlanner,
        steps
    })
    .to_string()
}
struct Plans {
    calls: AtomicUsize,
    invalid: usize,
}
#[async_trait]
impl Planner for Plans {
    async fn plan(
        &self,
        ctx: &PlannerContext,
        repair: Option<&str>,
        _: CancellationToken,
    ) -> Result<String, &'static str> {
        let n = self.calls.fetch_add(1, SeqCst);
        if n < self.invalid {
            return Ok("{}".into());
        }
        if self.invalid == 1 {
            assert!(repair.is_some())
        }
        Ok(plan(vec![step(&ctx.input)]))
    }
}

#[derive(Default)]
struct Probe {
    behavior: &'static str,
    calls: AtomicUsize,
    verifies: AtomicUsize,
    live: AtomicUsize,
    peak: AtomicUsize,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
#[async_trait]
impl ToolHandler for Probe {
    fn tool_id(&self) -> &str {
        "test"
    }
    fn input_schema(&self) -> Value {
        json!({"type":"object","required":["value"],"properties":{"value":{"type":"integer"}}})
    }
    fn risk_level(&self) -> RiskLevel {
        if self.behavior == "approve" {
            RiskLevel::L2
        } else {
            RiskLevel::L0
        }
    }
    fn is_idempotent(&self) -> bool {
        self.behavior != "unsafe"
    }
    fn resource(&self) -> Option<Resource> {
        Some(Resource::Audio)
    }
    async fn execute(
        &self,
        _: Value,
        _: CancellationToken,
    ) -> Result<ToolExecutionResult, AppError> {
        let n = self.calls.fetch_add(1, SeqCst);
        let live = self.live.fetch_add(1, SeqCst) + 1;
        self.peak.fetch_max(live, SeqCst);
        self.entered.notify_one();
        match self.behavior {
            "block" if n == 0 => self.release.notified().await,
            "delay" => tokio::time::sleep(Duration::from_millis(20)).await,
            _ => {}
        }
        self.live.fetch_sub(1, SeqCst);
        Ok(match self.behavior {
            "unsafe" | "retry" => ToolExecutionResult::failure("transient"),
            "recover" if n < 2 => ToolExecutionResult::failure("transient"),
            "uipi" => ToolExecutionResult {
                retryable_error: true,
                ..ToolExecutionResult::failure("privilege_insufficient_uipi")
            },
            "budget" => ToolExecutionResult {
                retryable_error: true,
                ..ToolExecutionResult::failure("budget_denied")
            },
            "invalid" => ToolExecutionResult {
                retryable_error: true,
                ..ToolExecutionResult::failure("validation")
            },
            _ => ToolExecutionResult::output(
                json!({"password":"private","readback":if self.behavior=="mismatch"{1}else{2}}),
            ),
        })
    }
    async fn verify(
        &self,
        _: &Value,
        r: &ToolExecutionResult,
        s: &VerificationSpec,
    ) -> Result<VerificationResult, AppError> {
        self.verifies.fetch_add(1, SeqCst);
        Ok(VerificationResult {
            passed: r.raw_summary["readback"] == s.expected,
            class: if self.behavior == "unknown" {
                VerificationClass::Unverifiable
            } else {
                VerificationClass::SystemInferred
            },
            evidence: "sk-private".into(),
            checked_at_ms: 1,
        })
    }
}
fn install(
    rt: &mut AgentRuntime<'_>,
    behavior: &'static str,
    invalid: usize,
) -> (Arc<Probe>, Arc<Plans>) {
    let probe = Arc::new(Probe {
        behavior,
        ..Probe::default()
    });
    let plans = Arc::new(Plans {
        invalid,
        calls: AtomicUsize::new(0),
    });
    rt.tools.register(probe.clone()).unwrap();
    rt.planner = Some(plans.clone());
    (probe, plans)
}

#[tokio::test]
async fn hydration_no_provider_and_verified_stats() {
    let (_dir, db, _, rt) = fixture();
    let (run, _, _) = finished(
        rt.run(request("提醒我 45 分钟后喝水", "a")).await.unwrap(),
        RunStatus::Completed,
    );
    let calls = db.tool_calls_for_run(&run).unwrap();
    assert!(calls[0].verified);
    assert_eq!(db.list_rules(true).unwrap()[0].schedule_json["minutes"], 45);
    assert!(matches!(
        rt.run(request("提醒我 45 分钟后喝水", "a")).await.unwrap(),
        Outcome::Deduplicated {
            status: TaskStatus::Completed,
            ..
        }
    ));
    assert_eq!(db.list_rules(true).unwrap().len(), 1);
    for (input, key, n) in [("暂停提醒", "b", 0), ("恢复提醒", "c", 1)] {
        finished(
            rt.run(request(input, key)).await.unwrap(),
            RunStatus::Completed,
        );
        assert_eq!(db.list_rules(true).unwrap().len(), n);
    }
    for (key, n) in [("before", 0), ("after", 1)] {
        if n == 1 {
            finished(
                rt.run(request("我喝过水了", "d")).await.unwrap(),
                RunStatus::Completed,
            );
        }
        let (_, _, stats) = finished(
            rt.run(request("今天喝了多少水", key)).await.unwrap(),
            RunStatus::Completed,
        );
        assert_eq!(stats.unwrap()["rows"][0][0], n);
    }
    finished(
        rt.run(request("今日复盘", "e")).await.unwrap(),
        RunStatus::Completed,
    );
}

#[tokio::test]
async fn verification_is_mandatory_and_secrets_redacted() {
    for mode in ["mismatch", "unknown", "ok"] {
        let (_dir, db, _, mut rt) = fixture();
        let (p, _) = install(&mut rt, mode, 0);
        let ok = mode == "ok";
        let (run, msg, _) = finished(
            rt.run(request("test", "a")).await.unwrap(),
            if ok {
                RunStatus::Completed
            } else {
                RunStatus::Failed
            },
        );
        assert_eq!(p.verifies.load(SeqCst), 1);
        let c = db.tool_calls_for_run(&run).unwrap().remove(0);
        assert_eq!(c.verified, ok);
        if !ok {
            assert!(msg.contains("无法确认"))
        }
        assert!(!json!([
            c,
            db.task_run(&run).unwrap(),
            db.recent_audit_events("tool", 10).unwrap()
        ])
        .to_string()
        .contains("private"));
    }
}

#[tokio::test]
async fn approval_resume_reject_and_expiry() {
    let (_dir, db, _, mut rt) = fixture();
    let (p, _) = install(&mut rt, "approve", 0);
    for key in ["reject", "approve", "expire"] {
        if key == "expire" {
            rt.config.approval = Duration::from_millis(10)
        }
        let Outcome::AwaitingPermission { run_id, prompt } =
            rt.run(request(key, key)).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(prompt.source, PermissionSource::Agent);
        assert_eq!(
            db.task_run(&run_id).unwrap().status,
            RunStatus::AwaitingPermission
        );
        assert_eq!(
            db.task_by_idempotency_key(key).unwrap().unwrap().status,
            TaskStatus::AwaitingPermission
        );
        match key {
            "approve" => {
                finished(
                    rt.approve_pending_run(&run_id).await.unwrap(),
                    RunStatus::Completed,
                );
            }
            "reject" => {
                finished(
                    rt.reject_pending_run(&run_id).await.unwrap(),
                    RunStatus::Cancelled,
                );
            }
            _ => {
                tokio::time::sleep(Duration::from_millis(40)).await;
                assert_eq!(db.task_run(&run_id).unwrap().status, RunStatus::Cancelled);
            }
        }
        let c = db.tool_calls_for_run(&run_id).unwrap().remove(0);
        assert_eq!(c.verified, key == "approve");
        assert_eq!(
            c.permission_decision,
            if key == "approve" {
                Decision::ApprovedOnce
            } else {
                Decision::Denied
            }
        );
        assert!(rt.approve_pending_run(&run_id).await.is_err());
    }
    assert_eq!(p.calls.load(SeqCst), 1);
}

#[tokio::test]
async fn validation_and_one_repair() {
    let (_dir, _, _, mut rt) = fixture();
    let (_, planner) = install(&mut rt, "ok", 1);
    let a = step("a");
    let mut b = step("b");
    b.depends_on.push("a".into());
    let sorted = rt
        .tools
        .parse_plan(&plan(vec![b.clone(), a.clone()]))
        .unwrap();
    assert_eq!(sorted.steps[0].step_id, "a");
    assert_eq!(sorted.steps[0].max_retries, 2);
    let mut bad = a.clone();
    bad.depends_on.push("b".into());
    assert!(rt.tools.parse_plan(&plan(vec![bad, b.clone()])).is_err());
    for bad in [
        vec![b],
        vec![a.clone(), a.clone()],
        vec![PlanStep {
            args: json!({}),
            ..a.clone()
        }],
        vec![PlanStep {
            tool_id: "missing".into(),
            ..a
        }],
        (0..13).map(|i| step(&i.to_string())).collect(),
    ] {
        assert!(rt.tools.parse_plan(&plan(bad)).is_err());
    }
    finished(
        rt.run(request("test", "a")).await.unwrap(),
        RunStatus::Completed,
    );
    assert_eq!(planner.calls.load(SeqCst), 2);
    let planner = Arc::new(Plans {
        invalid: 3,
        calls: AtomicUsize::new(0),
    });
    rt.planner = Some(planner.clone());
    finished(
        rt.run(request("bad", "b")).await.unwrap(),
        RunStatus::Failed,
    );
    assert_eq!(planner.calls.load(SeqCst), 2);
}

#[tokio::test]
async fn retry_whitelist_and_denial() {
    for (behavior, count) in [
        ("unsafe", 1),
        ("retry", 3),
        ("recover", 3),
        ("uipi", 1),
        ("denied", 0),
        ("budget", 1),
        ("invalid", 1),
    ] {
        let (_dir, db, _, mut rt) = fixture();
        let (probe, _) = install(&mut rt, behavior, 0);
        if behavior == "denied" {
            db.save_grant(&PermissionGrantRecord {
                id: "deny".into(),
                scope_type: GrantScope::Tool,
                scope_pattern: "test".into(),
                risk_level: RiskLevel::L0,
                decision: GrantDecision::Deny,
                note: None,
                expires_at_ms: None,
                created_at_ms: 1,
            })
            .unwrap();
        }
        let (run, _, _) = finished(
            rt.run(request("test", "a")).await.unwrap(),
            if behavior == "recover" {
                RunStatus::Completed
            } else {
                RunStatus::Failed
            },
        );
        assert_eq!(probe.calls.load(SeqCst), count);
        let calls = db.tool_calls_for_run(&run).unwrap();
        assert_eq!(calls.len(), 1);
        if behavior == "denied" {
            assert_eq!(calls[0].permission_decision, Decision::Denied)
        }
    }
}

#[tokio::test]
async fn resource_serialization_and_tool_dedup() {
    let (_dir, _, _, mut rt) = fixture();
    let (probe, _) = install(&mut rt, "delay", 0);
    let background = |s: &str, key: &str| Request {
        interactive: false,
        ..request(s, key)
    };
    let (a, b, c) = tokio::join!(
        rt.run(background("one", "a")),
        rt.run(background("two", "b")),
        rt.run(background("one", "c"))
    );
    for o in [a, b, c] {
        finished(o.unwrap(), RunStatus::Completed);
    }
    assert_eq!(probe.peak.load(SeqCst), 1);
    assert_eq!(probe.calls.load(SeqCst), 2);
}

#[tokio::test]
async fn cancellation_timeout_and_bounded_turns() {
    for timeout in [true, false] {
        let (_dir, db, _, mut rt) = fixture();
        let (probe, _) = install(&mut rt, "block", 0);
        if timeout {
            rt.config.builtin = Duration::from_millis(15)
        }
        let rt = Arc::new(rt);
        let req = request("one", "a");
        let cancel = req.cancel.clone();
        let task = tokio::spawn({
            let rt = rt.clone();
            async move { rt.run(req).await }
        });
        probe.entered.notified().await;
        let mut turns = vec![];
        if !timeout {
            for i in 0..4 {
                let rt = rt.clone();
                turns.push(tokio::spawn(async move {
                    rt.run(request(&i.to_string(), &i.to_string())).await
                }));
            }
            tokio::task::yield_now().await;
            assert!(matches!(
                rt.run(request("extra", "x")).await,
                Err(RuntimeError::QueueFull)
            ));
            cancel.cancel();
        }
        let (run, _, _) = finished(
            task.await.unwrap().unwrap(),
            if timeout {
                RunStatus::Failed
            } else {
                RunStatus::Cancelled
            },
        );
        assert_eq!(
            db.tool_calls_for_run(&run).unwrap()[0].status,
            if timeout {
                CallStatus::Failed
            } else {
                CallStatus::Cancelled
            }
        );
        for t in turns {
            finished(t.await.unwrap().unwrap(), RunStatus::Completed);
        }
    }
}

#[tokio::test]
async fn skill_activation_and_persistent_tamper_audit() {
    let (dir, db, _, mut rt) = fixture();
    let id = "health-hydration-coach";
    let base = dir.path().join("builtin");
    let path = base.join(id).join("SKILL.md");
    let text = include_str!("../../../assets-builtin/skills/health-hydration-coach/SKILL.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    let skills = Arc::new(pet_skills::SkillRegistry::new(
        base,
        dir.path().join("user"),
        Arc::new(MemorySkillRegistryStore(db.clone())),
    ));
    skills.discover().unwrap();
    rt.skills = Some(skills);
    finished(
        rt.run(request("提醒我 30 分钟后喝水", "one"))
            .await
            .unwrap(),
        RunStatus::Completed,
    );
    assert_eq!(
        db.task_by_idempotency_key("one").unwrap().unwrap().origin,
        Origin::Skill
    );
    fs::write(path, format!("{text}\n")).unwrap();
    finished(
        rt.run(request("提醒我 30 分钟后喝水", "two"))
            .await
            .unwrap(),
        RunStatus::Failed,
    );
    assert_eq!(db.list_rules(true).unwrap().len(), 1);
    assert_eq!(
        db.skill_record(id).unwrap().trust_level,
        SkillTrust::Untrusted
    );
    assert_eq!(
        db.recent_audit_events("skill", 1).unwrap()[0].severity,
        Severity::Warn
    );
}

#[tokio::test]
async fn recovery_never_replays_side_effects() {
    let (_dir, db, platform, mut rt) = fixture();
    finished(
        rt.run(request("静音", "vol")).await.unwrap(),
        RunStatus::Completed,
    );
    assert!(platform.get_master_volume().await.unwrap().muted);
    let mut overlay = db.pending_snapshots().unwrap().remove(0);
    overlay.id = "overlay".into();
    overlay.action_type = ActionType::RestOverlay;
    overlay.created_at_ms = 1;
    db.save_snapshot(&overlay).unwrap();
    let (p, _) = install(&mut rt, "ok", 0);
    for (id, status) in [
        ("unsafe", RunStatus::Running),
        ("safe", RunStatus::Verifying),
        ("stale", RunStatus::AwaitingPermission),
    ] {
        let (run, _, _) = finished(rt.run(request(id, id)).await.unwrap(), RunStatus::Completed);
        let mut r = db.task_run(&run).unwrap();
        r.status = status;
        r.finished_at_ms = None;
        if id == "stale" {
            r.started_at_ms = 1
        }
        if id == "unsafe" {
            r.plan_json.as_mut().unwrap()["steps"][0]["side_effect_idempotent"] = json!(false)
        }
        db.save_task_run(&r).unwrap();
        let mut c = db.tool_calls_for_run(&run).unwrap().remove(0);
        c.status = CallStatus::Running;
        c.verified = false;
        c.finished_at_ms = None;
        db.save_tool_call(&c).unwrap();
    }
    let report = rt.reconcile_on_startup().await.unwrap();
    assert_eq!(p.calls.load(SeqCst), 3);
    assert_eq!(report.interrupted.len(), 3);
    for id in report.interrupted {
        assert_eq!(db.task_run(&id).unwrap().status, RunStatus::Interrupted)
    }
    assert_eq!(report.reverify.len(), 1);
    assert_eq!(report.reverify[0].step_id, "safe");
    for key in ["tool-unsafe", "tool-stale"] {
        let c = db.tool_call_by_idempotency_key(key).unwrap().unwrap();
        assert_eq!(c.status, CallStatus::Failed);
        assert_eq!(c.error_code.as_deref(), Some("process_restarted"));
    }
    assert!(!platform.get_master_volume().await.unwrap().muted);
    assert!(db.pending_snapshots().unwrap().is_empty());
    assert_eq!(
        db.snapshot("overlay").unwrap().restore_reason.as_deref(),
        Some("app_restarted_cleanup")
    );
}

struct ContextPlanner(Backend);
#[async_trait]
impl Planner for ContextPlanner {
    fn backend(&self) -> Backend {
        self.0
    }
    async fn plan(
        &self,
        ctx: &PlannerContext,
        _: Option<&str>,
        _: CancellationToken,
    ) -> Result<String, &'static str> {
        let local = self.0 == Backend::LocalOllama;
        assert_eq!(ctx.tier, RouteTier::StrongPlanner);
        assert_eq!(
            ctx.sql_schema
                .as_ref()
                .unwrap()
                .contains("v_agent_memories_local"),
            local
        );
        assert!(!ctx.soul.as_ref().unwrap().is_empty());
        assert_eq!(ctx.mood.as_deref(), Some("[REDACTED_SECRET]"));
        assert!(ctx.memories.iter().any(|v| v.contains("public")));
        assert_eq!(ctx.memories.iter().any(|v| v.contains("private")), local);
        assert!(!ctx.memories.iter().any(|v| v.contains("restricted")));
        let mut s = step("search");
        s.tool_id = "memory_search".into();
        s.args = json!({"query":ctx.input});
        s.verification.kind = VerificationKind::SchemaOnlyRead;
        Ok(plan(vec![s]))
    }
}

#[tokio::test]
async fn scoped_recall_and_schema_with_no_private_summary_leak() {
    for backend in [Backend::Http, Backend::Cli, Backend::LocalOllama] {
        let (_dir, db, _, mut rt) = fixture();
        for (sensitivity, label) in [
            (Sensitivity::Normal, "public"),
            (Sensitivity::LocalOnly, "private"),
            (Sensitivity::Restricted, "restricted"),
        ] {
            let mut data = MemoryInput::new(Category::Fact, format!("历史查询 {label}"));
            data.sensitivity = sensitivity;
            db.remember(data, Source::UserExplicit, None, 1).unwrap();
        }
        rt.planner = Some(Arc::new(ContextPlanner(backend)));
        let mut req = request("历史查询", "history");
        req.mood = Some("sk-private".into());
        req.soul = Some(Arc::new(
            soul::Soul::parse(soul::PIKACHU.as_bytes()).unwrap(),
        ));
        let (run, _, out) = finished(rt.run(req).await.unwrap(), RunStatus::Completed);
        let text = out.unwrap().to_string();
        assert_eq!(text.contains("private"), backend == Backend::LocalOllama);
        assert!(!text.contains("restricted"));
        assert!(!json!(db.tool_calls_for_run(&run).unwrap())
            .to_string()
            .contains("private"));
    }
}

#[tokio::test]
async fn downgrade_is_a_notice_only_and_context_deny_blocks_recall() {
    let (_dir, db, p, mut rt) = fixture();
    rt.config.focus = true;
    let (run, _, _) = finished(
        rt.run(request("静音", "vol")).await.unwrap(),
        RunStatus::CompletedWithFallback,
    );
    assert_eq!(
        db.tool_calls_for_run(&run).unwrap()[0].permission_decision,
        Decision::Downgraded
    );
    assert!(db.pending_snapshots().unwrap().is_empty());
    assert!(!p.get_master_volume().await.unwrap().muted);
    db.save_grant(&PermissionGrantRecord {
        id: "deny".into(),
        scope_type: GrantScope::Tool,
        scope_pattern: "memory_search".into(),
        risk_level: RiskLevel::L0,
        decision: GrantDecision::Deny,
        note: None,
        expires_at_ms: None,
        created_at_ms: 1,
    })
    .unwrap();
    let (_, planner) = install(&mut rt, "ok", 0);
    finished(
        rt.run(request("历史查询", "q")).await.unwrap(),
        RunStatus::Failed,
    );
    assert_eq!(planner.calls.load(SeqCst), 0);
}

struct FixedPlan(String);
#[async_trait]
impl Planner for FixedPlan {
    async fn plan(
        &self,
        _: &PlannerContext,
        _: Option<&str>,
        _: CancellationToken,
    ) -> Result<String, &'static str> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn skill_approval_rechecks_hash_before_side_effect() {
    let (dir, db, _, mut rt) = fixture();
    let (probe, _) = install(&mut rt, "approve", 0);
    let root = dir.path().join("builtin");
    let path = root.join("approved").join("SKILL.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text="---\nid: approved\nname: approved\nversion: 1.0.0\nmin_app_version: 0.1.0\ndescription: test\ntriggers: [select]\nrequired_tools: [test]\nrequested_permissions: [L2]\nmax_risk_level: L2\npreferred_route_tier: strong_planner\npet_compatibility: ['*']\n---\nbody";
    fs::write(&path, text).unwrap();
    let reg = Arc::new(pet_skills::SkillRegistry::new(
        root,
        dir.path().join("empty"),
        Arc::new(MemorySkillRegistryStore(db.clone())),
    ));
    reg.discover().unwrap();
    rt.skills = Some(reg);
    let Outcome::AwaitingPermission { run_id, prompt } =
        rt.run(request("select", "sel")).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(prompt.source, PermissionSource::Skill);
    assert_eq!(prompt.principal, "approved");
    fs::write(path, format!("{text}!")).unwrap();
    finished(
        rt.approve_pending_run(&run_id).await.unwrap(),
        RunStatus::Failed,
    );
    assert_eq!(probe.calls.load(SeqCst), 0);
    assert_eq!(
        db.skill_record("approved").unwrap().trust_level,
        SkillTrust::Untrusted
    );
}

#[tokio::test]
async fn approval_is_single_step_and_failed_predecessor_stops_plan() {
    let (_dir, db, _, mut rt) = fixture();
    let (probe, _) = install(&mut rt, "approve", 0);
    let mut second = step("second");
    second.depends_on.push("first".into());
    rt.planner = Some(Arc::new(FixedPlan(plan(vec![second, step("first")]))));
    let Outcome::AwaitingPermission { run_id, .. } = rt.run(request("go", "go")).await.unwrap()
    else {
        panic!()
    };
    assert!(matches!(
        rt.approve_pending_run(&run_id).await.unwrap(),
        Outcome::AwaitingPermission { .. }
    ));
    finished(
        rt.reject_pending_run(&run_id).await.unwrap(),
        RunStatus::Cancelled,
    );
    assert_eq!(probe.calls.load(SeqCst), 1);
    let calls = db.tool_calls_for_run(&run_id).unwrap();
    assert_eq!(calls[0].step_id, "first");
    assert_eq!(calls[1].permission_decision, Decision::Denied);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn reviewed_stdio_mcp_via_runtime() {
    use pet_mcp::{McpClient, Review, StdioConfig};
    let (dir, db, platform, _) = fixture();
    let config = StdioConfig {
        platform: platform.clone(),
        binary_path: "/usr/bin/python3".into(),
        args: vec![
            "-I".into(),
            format!("{}/../pet-mcp/tests/fixture.py", env!("CARGO_MANIFEST_DIR")),
            "ok".into(),
            dir.path().display().to_string(),
        ],
        env_allowlist: vec![],
    };
    let review = Review {
        server_reviewed: true,
        read_only: ["read".to_owned()].into(),
        ..Default::default()
    };
    let mut client = McpClient::stdio(
        "s",
        config,
        review,
        pet_security::PermissionGateway::new(&*db),
    )
    .unwrap();
    client.initialize(CancellationToken::new()).await.unwrap();
    let client = Arc::new(tokio::sync::Mutex::new(client));
    let handler = McpToolHandler::new(client.clone(), "mcp.s.read")
        .await
        .unwrap();
    let mut rt = AgentRuntime::new(db.clone(), platform);
    rt.tools.register(Arc::new(handler)).unwrap();
    let mut s = step("read");
    s.tool_id = "mcp.s.read".into();
    s.args = json!({"n":1});
    s.verification.kind = VerificationKind::SchemaOnlyRead;
    rt.planner = Some(Arc::new(FixedPlan(plan(vec![s]))));
    let (_, _, out) = finished(
        rt.run(request("read", "mcp")).await.unwrap(),
        RunStatus::Completed,
    );
    let data = out.unwrap();
    assert!(data["data"]
        .as_str()
        .unwrap()
        .starts_with("<untrusted_tool_output>"));
    client.lock().await.shutdown().await.unwrap();
}

#[tokio::test]
async fn startup_rollback_ignores_intervention_ceiling_but_honors_explicit_denials() {
    use pet_core::InterventionMode::*;
    for (mode, focus, deny) in [
        (Gentle, false, false),
        (Dnd, false, false),
        (Custom, false, false),
        (Strict, true, false),
        (Strict, false, true),
    ] {
        let (_dir, db, platform, mut rt) = fixture();
        let original = platform.get_master_volume().await.unwrap();
        platform.set_master_volume(0.1, true).await.unwrap();
        let window = platform.minimize_foreground_window().await.unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        for (id, action_type, before_state_json) in [
            ("vol", ActionType::VolumeAdjust, json!(original)),
            ("win", ActionType::WindowMinimize, json!(window)),
            ("ovr", ActionType::RestOverlay, json!({"visible":false})),
        ] {
            db.save_snapshot(&InterventionSnapshot {
                id: id.into(),
                task_run_id: None,
                action_type,
                before_state_json,
                restored: false,
                restored_at_ms: None,
                restore_reason: None,
                created_at_ms: now,
            })
            .unwrap();
        }
        if deny {
            db.save_grant(&PermissionGrantRecord {
                id: "deny-vol-restore".into(),
                scope_type: GrantScope::Tool,
                scope_pattern: "volume_restore".into(),
                risk_level: RiskLevel::L0,
                decision: GrantDecision::Deny,
                note: None,
                expires_at_ms: None,
                created_at_ms: 0,
            })
            .unwrap();
        }
        rt.config.mode = mode;
        rt.config.focus = focus;
        let report = rt.reconcile_on_startup().await.unwrap();
        // Per docs/03 §5.3, restart NEVER calls restore_window on stale post-crash HWNDs.
        assert!(platform.is_minimized());
        for cleanup_id in ["win", "ovr"] {
            let snap = db.snapshot(cleanup_id).unwrap();
            assert!(snap.restored && snap.restored_at_ms.is_some());
            assert_eq!(
                snap.restore_reason.as_deref(),
                Some("app_restarted_cleanup")
            );
        }
        if deny {
            assert_eq!(report.manual_review, ["vol"]);
            assert!(!db.snapshot("vol").unwrap().restored);
            assert!(platform.get_master_volume().await.unwrap().muted);
        } else {
            assert!(
                report.manual_review.is_empty(),
                "{mode:?} focus={focus}: {report:?}"
            );
            assert_eq!(platform.get_master_volume().await.unwrap(), original);
            let vol = db.snapshot("vol").unwrap();
            assert!(vol.restored && vol.restored_at_ms.is_some());
            assert_eq!(vol.restore_reason.as_deref(), Some("app_restarted_restore"));
        }
    }
}
