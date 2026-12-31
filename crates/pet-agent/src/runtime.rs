use crate::*;
use pet_core::{InterventionMode, RiskLevel, RouteTier, VerificationClass};
use pet_memory::{
    CallStatus, Decision, MemoryDb, MemoryError, Origin, RunStatus, SandboxCallerScope, Severity,
    Task, TaskRun, TaskStatus, ToolCall,
};
use pet_platform::PlatformAdapter;
use pet_security::{
    ApprovalPrompt, PermissionDecision, PermissionGateway, PermissionRequest, PermissionSource,
    Redactor, Rung,
};
use pet_skills::{Activation, SkillRegistry};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::{Mutex, Semaphore};
use tokio::time::{sleep_until, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RuntimeConfig {
    pub approval: Duration,
    pub sql: Duration,
    pub builtin: Duration,
    pub mcp: Duration,
    pub http: Duration,
    pub cli: Duration,
    pub run: Duration,
    pub mode: InterventionMode,
    pub focus: bool,
    pub backoff: fn(u8) -> Duration,
}
impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            approval: Duration::from_secs(60),
            sql: Duration::from_millis(500),
            builtin: Duration::from_secs(5),
            mcp: Duration::from_secs(15),
            http: Duration::from_secs(30),
            cli: Duration::from_secs(60),
            run: Duration::from_secs(120),
            mode: InterventionMode::Standard,
            focus: false,
            backoff: |n| {
                Duration::from_millis(if n == 0 { 250 } else { 1000 } + fastrand::u64(0..51))
            },
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("checkpoint unavailable")]
    Database(#[from] MemoryError),
    #[error("interactive queue full")]
    QueueFull,
    #[error("approval not pending")]
    NotPending,
    #[error("invalid registry or key")]
    Invalid,
    #[error("cancelled before admission")]
    Cancelled,
}
type Result<T> = std::result::Result<T, RuntimeError>;

#[derive(Debug)]
pub enum Outcome {
    Deduplicated {
        task_id: String,
        status: TaskStatus,
    },
    AwaitingPermission {
        run_id: String,
        prompt: ApprovalPrompt,
    },
    Finished {
        run_id: String,
        status: RunStatus,
        message: String,
        output: Option<Value>,
    },
}

pub struct AgentRuntime<'a> {
    pub(crate) db: Arc<MemoryDb>,
    pub(crate) platform: Arc<dyn PlatformAdapter>,
    pub config: RuntimeConfig,
    pub tools: ToolRegistry<'a>,
    pub skills: Option<Arc<SkillRegistry>>,
    pub planner: Option<Arc<dyn Planner + 'a>>,
    pub(crate) resources: Arc<HashMap<Resource, Mutex<()>>>,
    pub(crate) custom: pet_security::CustomPolicy,
    turn: Mutex<()>,
    slots: Semaphore,
    admission: Mutex<()>,
    pending: Arc<Mutex<HashMap<String, Pending>>>,
}
struct Pending {
    state: State,
    call: ToolCall,
    expires: Instant,
    prompt: ApprovalPrompt,
    wake: CancellationToken,
}
struct State {
    approval: Option<ApprovalPrompt>,
    task: Task,
    run: TaskRun,
    plan: Vec<PlanStep>,
    index: usize,
    attempts: usize,
    skill: Option<Activation>,
    bindings: tools::Bindings,
    cancel: CancellationToken,
    deadline: Instant,
    interactive: bool,
    output: Option<Value>,
}

fn task_status(s: RunStatus) -> TaskStatus {
    match s {
        RunStatus::Running => TaskStatus::Running,
        RunStatus::AwaitingPermission => TaskStatus::AwaitingPermission,
        RunStatus::Verifying => TaskStatus::Verifying,
        RunStatus::Completed => TaskStatus::Completed,
        RunStatus::CompletedWithFallback => TaskStatus::CompletedWithFallback,
        RunStatus::Failed => TaskStatus::Failed,
        RunStatus::Cancelled => TaskStatus::Cancelled,
        RunStatus::Interrupted => TaskStatus::Interrupted,
    }
}
impl State {
    fn checkpoint(&mut self, status: RunStatus, phase: &str) -> Result<()> {
        let db = &self.bindings.db;
        self.task.updated_at_ms = now();
        self.task.status = task_status(status);
        self.run.status = status;
        self.task.verification_class = self.run.verification_class;
        let ev = event(
            "agent",
            if self.run.error_code.is_some() {
                Severity::Warn
            } else {
                Severity::Info
            },
            phase,
            json!({
                "run_id":self.run.id,"task_id":self.task.id,"status":status,"step":self.index,
                "error":self.run.error_code,"class":self.run.verification_class,
                "skill":self.skill.as_ref().map(|a|&a.manifest.id)
            }),
        );
        db.save_agent_checkpoint(&self.task, &self.run, &ev)?;
        Ok(())
    }
    fn finish(mut self, status: RunStatus, code: Option<&str>) -> Result<Outcome> {
        let message = match (status, code) {
            (RunStatus::Completed, _) => "所有步骤均已通过核验。",
            (RunStatus::CompletedWithFallback, _) => "权限受限，已降级为本地提示，原操作未执行。",
            (RunStatus::Cancelled, _) => "已取消，未确认后续操作。",
            (_, Some("verification_failed")) => "回读或核验未通过，无法确认操作生效。",
            (_, Some("permission_denied" | "privilege_insufficient_uipi")) => {
                "权限不足，已停止操作。"
            }
            (_, Some("skill_blocked")) => "技能未通过信任或完整性检查，未执行。",
            (_, Some("planner_unavailable" | "budget_denied")) => {
                "当前无法使用规划服务，已停止，未切换付费服务。"
            }
            (_, Some("timeout")) => "执行超时，无法确认操作结果。",
            _ => "任务未通过检查或执行失败，无法确认结果。",
        };
        self.run.finished_at_ms = Some(now());
        self.run.error_code = code.map(|s| Redactor::default().redact(s));
        self.run.error_message = code.map(|_| message.into());
        if status != RunStatus::Completed {
            self.run.verification_class = Some(
                if matches!(
                    status,
                    RunStatus::Cancelled | RunStatus::CompletedWithFallback
                ) {
                    VerificationClass::Skipped
                } else {
                    VerificationClass::Unverifiable
                },
            );
        }
        self.checkpoint(status, message)?;
        Ok(Outcome::Finished {
            run_id: self.run.id,
            status,
            message: message.into(),
            output: self.output,
        })
    }
    fn failed(self, code: &str) -> Result<Outcome> {
        self.finish(
            if code == "cancelled" {
                RunStatus::Cancelled
            } else {
                RunStatus::Failed
            },
            Some(code),
        )
    }
}

fn record(db: &MemoryDb, call: &ToolCall) -> Result<()> {
    let ev = event(
        "tool",
        if call.error_code.is_some() {
            Severity::Warn
        } else {
            Severity::Info
        },
        "tool checkpoint",
        json!({"run_id":call.task_run_id,"step":call.step_id,"tool":call.tool_id,"decision":call.permission_decision,
            "status":call.status,"class":call.verification_class,"evidence":call.verification_note,"error":call.error_code}),
    );
    db.save_call_checkpoint(call, &ev)?;
    Ok(())
}
fn stop_call(
    db: &MemoryDb,
    call: &mut ToolCall,
    status: CallStatus,
    decision: Decision,
    code: &str,
) -> Result<()> {
    call.permission_decision = decision;
    call.status = status;
    call.error_code = Some(code.into());
    call.finished_at_ms = Some(now());
    call.duration_ms = Some(now().saturating_sub(call.started_at_ms).max(0));
    call.verification_class = Some(VerificationClass::Skipped);
    call.verification_note = Some("未执行".into());
    record(db, call)
}
impl Pending {
    fn reject(mut self, code: &str) -> Result<Outcome> {
        stop_call(
            &self.state.bindings.db,
            &mut self.call,
            CallStatus::Cancelled,
            Decision::Denied,
            code,
        )?;
        self.state.finish(RunStatus::Cancelled, Some(code))
    }
}

impl<'a> AgentRuntime<'a> {
    pub fn new(db: Arc<MemoryDb>, platform: Arc<dyn PlatformAdapter>) -> Self {
        use Resource::*;
        Self {
            db,
            platform,
            config: RuntimeConfig::default(),
            tools: ToolRegistry::default(),
            skills: None,
            planner: None,
            resources: [Audio, Overlay, WindowFocus, PetAction, SqliteWriter]
                .into_iter()
                .map(|r| (r, Mutex::new(())))
                .collect::<HashMap<_, _>>()
                .into(),
            custom: Default::default(),
            turn: Mutex::new(()),
            slots: Semaphore::new(5),
            admission: Mutex::new(()),
            pending: Default::default(),
        }
    }
    fn registry(&self, b: &tools::Bindings) -> Result<ToolRegistry<'a>> {
        let mut registry = self.tools.clone();
        b.install(&mut registry)
            .map_err(|_| RuntimeError::Invalid)?;
        Ok(registry)
    }
    async fn enter(
        &self,
        interactive: bool,
        cancel: &CancellationToken,
    ) -> Result<
        Option<(
            tokio::sync::SemaphorePermit<'_>,
            tokio::sync::MutexGuard<'_, ()>,
        )>,
    > {
        if !interactive {
            return Ok(None);
        }
        let permit = self
            .slots
            .try_acquire()
            .map_err(|_| RuntimeError::QueueFull)?;
        tokio::select! {
            biased;
            _=cancel.cancelled()=>Err(RuntimeError::Cancelled),
            turn=self.turn.lock()=>Ok(Some((permit,turn)))
        }
    }
    pub async fn run(&self, req: Request) -> Result<Outcome> {
        let _turn = self.enter(req.interactive, &req.cancel).await?;
        let _admission = self.admission.lock().await;
        let key = req.key.as_str();
        let red = Redactor::default();
        if red.redact(key) != key {
            return Err(RuntimeError::Invalid);
        }
        if let Some(t) = self.db.task_by_idempotency_key(key)? {
            audit(
                &self.db,
                "agent",
                Severity::Info,
                "deduplicated",
                json!({"task_id":t.id}),
            )?;
            return Ok(Outcome::Deduplicated {
                task_id: t.id,
                status: t.status,
            });
        }
        let deadline = Instant::now() + self.config.run;
        let ts = now();
        let pet_id = if let Some(soul) = &req.soul {
            match self.db.pet(&soul.meta.pet_id) {
                Ok(p) => Some(p.pet_id),
                Err(MemoryError::InvalidState) => None,
                Err(e) => return Err(e.into()),
            }
        } else {
            None
        };
        let task = Task {
            id: uid(),
            idempotency_key: Some(key.into()),
            origin: Origin::UserPrompt,
            rule_id: None,
            pet_id,
            goal: red.redact(&req.input),
            status: TaskStatus::Running,
            verification_class: None,
            created_at_ms: ts,
            updated_at_ms: ts,
        };
        let run = TaskRun {
            id: uid(),
            task_id: task.id.clone(),
            attempt_no: 1,
            plan_json: None,
            status: RunStatus::Running,
            verification_class: None,
            verification_detail: None,
            escalation_rung: 0,
            error_code: None,
            error_message: None,
            started_at_ms: ts,
            finished_at_ms: None,
        };
        let intent = classify(&req.input);
        let scope = if intent.tier() == RouteTier::LocalDeterministic
            || self
                .planner
                .as_ref()
                .is_some_and(|p| p.backend() == Backend::LocalOllama)
        {
            SandboxCallerScope::LocalOnlyLlm
        } else {
            SandboxCallerScope::RemoteLlm
        };
        let bindings = tools::Bindings {
            db: self.db.clone(),
            platform: self.platform.clone(),
            run_id: run.id.clone(),
            scope,
            pet: req.soul.as_ref().map(|s| s.meta.pet_id.clone()),
            drink_confirmed: intent == Intent::DrinkConfirmed,
        };
        let registry = self.registry(&bindings)?;
        let mut s = State {
            approval: None,
            task,
            run,
            plan: vec![],
            index: 0,
            attempts: 0,
            skill: None,
            bindings,
            cancel: req.cancel.clone(),
            deadline,
            interactive: req.interactive,
            output: None,
        };
        s.checkpoint(RunStatus::Running, "classified")?;
        drop(_admission);
        s.checkpoint(RunStatus::Running, "context retrieval")?;
        let prepared = tokio::select! {
            biased;
            _=req.cancel.cancelled()=>return s.failed("cancelled"),
            _=sleep_until(deadline)=>return s.failed("timeout"),
            res=self.prepare(&req,&intent,&registry,scope)=>res
        };
        let (plan, skill) = match prepared {
            Ok(pair) => pair,
            Err(e) => return s.failed(e),
        };
        if skill.is_some() {
            s.task.origin = Origin::Skill
        }
        s.skill = skill;
        s.run.plan_json = Some(red.redact_json(&json!(plan)));
        s.plan = plan.steps;
        s.checkpoint(RunStatus::Running, "plan validated")?;
        self.drive(s).await
    }

    async fn pause(&self, mut s: State, call: ToolCall, prompt: ApprovalPrompt) -> Result<Outcome> {
        let expires = s.deadline.min(Instant::now() + self.config.approval);
        s.checkpoint(RunStatus::AwaitingPermission, "approval required")?;
        let run_id = s.run.id.clone();
        let id = run_id.clone();
        let pending = self.pending.clone();
        let cancel = s.cancel.clone();
        let wake = CancellationToken::new();
        pending.lock().await.insert(
            id.clone(),
            Pending {
                state: s,
                call,
                expires,
                prompt: prompt.clone(),
                wake: wake.clone(),
            },
        );
        tokio::spawn(async move {
            let code = tokio::select! {
                _=wake.cancelled()=>return,
                _=cancel.cancelled()=>"cancelled",
                _=sleep_until(expires)=>"approval_timeout"
            };
            let mut map = pending.lock().await;
            if map.get(&id).is_some_and(|p| p.expires == expires) {
                if let Some(p) = map.remove(&id) {
                    if p.reject(code).is_err() {
                        eprintln!("approval cancellation checkpoint failed")
                    }
                }
            }
        });
        Ok(Outcome::AwaitingPermission { run_id, prompt })
    }

    async fn take_pending(&self, id: &str) -> Result<Pending> {
        let p = self
            .pending
            .lock()
            .await
            .remove(id)
            .ok_or(RuntimeError::NotPending)?;
        p.wake.cancel();
        Ok(p)
    }
    pub(crate) async fn cancel_pending(&self) -> Result<()> {
        for (_, p) in self.pending.lock().await.drain() {
            p.wake.cancel();
            p.reject("cancelled")?;
        }
        Ok(())
    }
    pub async fn reject_pending_run(&self, id: &str) -> Result<Outcome> {
        self.take_pending(id).await?.reject("approval_rejected")
    }
    pub async fn approve_pending_run(&self, id: &str) -> Result<Outcome> {
        self.approve(id, false).await
    }
    pub(crate) async fn approve(&self, id: &str, rule: bool) -> Result<Outcome> {
        use pet_security::{
            GrantDecision, GrantScope, PermissionGrantRecord, PermissionGrantStore,
        };
        let (interactive, cancel) = {
            let map = self.pending.lock().await;
            let p = map.get(id).ok_or(RuntimeError::NotPending)?;
            (p.state.interactive, p.state.cancel.clone())
        };
        let _turn = self.enter(interactive, &cancel).await?;
        let mut p = self.take_pending(id).await?;
        if p.expires <= Instant::now() || cancel.is_cancelled() {
            return p.reject("approval_expired");
        }
        if rule {
            let q = &p.prompt;
            let request = PermissionRequest {
                source: q.source,
                principal: &q.principal,
                tool_id: &q.tool_id,
                target_scope: &q.target_scope,
                args: &q.argument_summary,
                risk: RiskLevel::L2,
                rung: Rung::R0,
                mode: self.config.mode,
                custom: self.custom,
                skill_trust: p.state.skill.as_ref().map(|s| s.trust).unwrap_or_default(),
                mcp_server_reviewed: true,
                mcp_read_only: Some(false),
                focus_or_fullscreen_dnd: self.config.focus,
                now_ms: now(),
            };
            let Some(pattern) = request.rule_pattern() else {
                return p.reject("invalid_scope");
            };
            if !matches!(
                PermissionGateway::new(&*self.db).evaluate(&request),
                PermissionDecision::RequiresApproval(_)
            ) || self
                .db
                .save_grant(&PermissionGrantRecord {
                    id: uid(),
                    scope_type: GrantScope::Tool,
                    scope_pattern: pattern,
                    risk_level: RiskLevel::L2,
                    decision: GrantDecision::Allow,
                    note: Some(q.tool_id.clone()),
                    expires_at_ms: None,
                    created_at_ms: now(),
                })
                .is_err()
            {
                return p.reject("grant_failed");
            }
        }
        p.state.approval = Some(p.prompt);
        self.drive(p.state).await
    }
    pub(crate) fn permission(
        &self,
        skill: Option<&Activation>,
        h: &dyn ToolHandler,
        args: &Value,
    ) -> PermissionDecision {
        let risk = h.risk_level();
        let id = h.tool_id();
        let rung = match (risk, id) {
            (RiskLevel::L1OptIn, _) => Rung::R4,
            (
                RiskLevel::L1,
                "system_volume_set"
                | "volume_adjust"
                | "window_minimize"
                | "minimize_foreground_window"
                | "rest_overlay"
                | "media_pause",
            ) => Rung::R3,
            (RiskLevel::L1, _) => Rung::R1,
            _ => Rung::R0,
        };
        let scope = format!(
            "args-{}",
            hex::encode(Sha256::digest(json!([args, h.input_schema()]).to_string()))
        );
        let server = id
            .strip_prefix("mcp.")
            .and_then(|v| v.split_once('.'))
            .map(|(server, _)| server);
        let gateway = PermissionGateway::new(&*self.db);
        let req = PermissionRequest {
            source: if server.is_some() {
                PermissionSource::Mcp
            } else {
                PermissionSource::Agent
            },
            principal: server.unwrap_or("agent"),
            skill_trust: Default::default(),
            mcp_server_reviewed: server.is_some(),
            mcp_read_only: Some(risk == RiskLevel::L0),
            tool_id: id,
            target_scope: &scope,
            args,
            risk,
            rung,
            mode: self.config.mode,
            focus_or_fullscreen_dnd: self.config.focus,
            custom: self.custom,
            now_ms: now(),
        };
        match skill {
            Some(skill) => skill.evaluate(&gateway, req),
            None => gateway.evaluate(&req),
        }
    }
}

fn fresh_call(s: &State, step: &PlanStep, risk: RiskLevel) -> ToolCall {
    ToolCall {
        id: uid(),
        task_run_id: s.run.id.clone(),
        step_id: step.step_id.clone(),
        idempotency_key: Some(step.idempotency_key.to_string()),
        tool_id: step.tool_id.clone(),
        risk_level: risk,
        args_redacted_json: Redactor::default().redact_json(&step.args),
        permission_decision: Decision::Allowed,
        status: CallStatus::Running,
        output_summary_json: None,
        verified: false,
        verification_class: None,
        verification_note: None,
        duration_ms: None,
        error_code: None,
        started_at_ms: now(),
        finished_at_ms: None,
    }
}
impl AgentRuntime<'_> {
    async fn drive(&self, mut s: State) -> Result<Outcome> {
        let registry = self.registry(&s.bindings)?;
        while let Some(step) = s.plan.get(s.index).cloned() {
            let h = registry.get(&step.tool_id).ok_or(RuntimeError::Invalid)?;
            let mut call = fresh_call(&s, &step, h.risk_level());
            let mut retries = 0;

            loop {
                if s.attempts >= 12 {
                    return s.failed("step_limit");
                }
                let resource = if let Some(r) = h.resource() {
                    tokio::select! {
                        biased;
                        _=s.cancel.cancelled()=>return s.failed("cancelled"),
                        _=sleep_until(s.deadline)=>return s.failed("timeout"),
                        guard=self.resources[&r].lock()=>Some(guard)
                    }
                } else {
                    None
                };
                if s.cancel.is_cancelled() {
                    return s.failed("cancelled");
                }
                if Instant::now() >= s.deadline {
                    return s.failed("timeout");
                }
                if let Some(active) = &s.skill {
                    let Some(reg) = &self.skills else {
                        return s.failed("skill_blocked");
                    };
                    match reg.activate(&active.manifest.id, &registry.ids()) {
                        Ok(new) if new.sha256 == active.sha256 && new.trust == active.trust => {
                            s.skill = Some(new)
                        }
                        _ => return s.failed("skill_blocked"),
                    }
                }
                let decision = self.permission(s.skill.as_ref(), h, &step.args);
                let key = step.idempotency_key.as_str();
                if Redactor::default().redact(key) != key {
                    return s.failed("validation");
                }
                let fingerprint = hex::encode(Sha256::digest(
                    json!([
                        step.tool_id,
                        step.args,
                        step.verification,
                        s.skill.as_ref().map(|a| &a.sha256)
                    ])
                    .to_string(),
                ));
                let admission = self.admission.lock().await;
                if retries == 0 {
                    if self
                        .pending
                        .lock()
                        .await
                        .values()
                        .any(|p| p.call.idempotency_key.as_deref() == Some(key))
                    {
                        return s.failed("duplicate_pending");
                    }
                    if let Some(previous) = self.db.tool_call_by_idempotency_key(key)? {
                        audit(
                            &self.db,
                            "tool",
                            Severity::Info,
                            "duplicate tool call",
                            json!({"run_id":s.run.id,"original":previous.id}),
                        )?;
                        if !matches!(
                            decision,
                            PermissionDecision::Allowed | PermissionDecision::ApprovedRule
                        ) || previous.status != CallStatus::Succeeded
                            || !previous.verified
                            || previous
                                .output_summary_json
                                .as_ref()
                                .is_none_or(|v| v["fingerprint"] != fingerprint)
                        {
                            return s.failed("duplicate_unconfirmed");
                        }
                        s.run.verification_class = previous.verification_class;
                        s.run.verification_detail = previous.verification_note;
                        s.output = previous.output_summary_json.map(|v| v["summary"].clone());
                        break;
                    }
                }
                call.permission_decision = match decision {
                    PermissionDecision::RequiresApproval(prompt)
                        if s.approval.as_ref() != Some(&prompt) =>
                    {
                        return self.pause(s, call, prompt).await;
                    }
                    PermissionDecision::RequiresApproval(_) => Decision::ApprovedOnce,
                    PermissionDecision::Allowed => Decision::Allowed,
                    PermissionDecision::ApprovedRule => Decision::ApprovedRule,
                    PermissionDecision::Denied { reason } => {
                        stop_call(
                            &self.db,
                            &mut call,
                            CallStatus::Failed,
                            Decision::Denied,
                            "permission_denied",
                        )?;
                        audit(
                            &self.db,
                            "security",
                            Severity::Warn,
                            "denied",
                            json!({"reason":format!("{reason:?}"),"run_id":s.run.id}),
                        )?;
                        return s.failed("permission_denied");
                    }
                    PermissionDecision::Downgraded { reason, .. } => {
                        stop_call(
                            &self.db,
                            &mut call,
                            CallStatus::Skipped,
                            Decision::Downgraded,
                            "downgraded",
                        )?;
                        audit(
                            &self.db,
                            "security",
                            Severity::Warn,
                            "quiet local notice",
                            json!({"reason":format!("{reason:?}"),"run_id":s.run.id}),
                        )?;
                        return s.finish(RunStatus::CompletedWithFallback, Some("downgraded"));
                    }
                };
                call.status = CallStatus::Running;
                call.error_code = None;
                call.finished_at_ms = None;
                call.verification_note = None;
                call.verification_class = None;
                call.output_summary_json = None;
                s.attempts += 1;
                s.checkpoint(RunStatus::Running, "executing")?;
                record(&self.db, &call)?;
                drop(admission);
                let limit = match h.tool_id() {
                    "memory_sql_query" | "memory_get_health_stats" => {
                        self.config.sql.min(Duration::from_millis(500))
                    }
                    id if id.starts_with("mcp.") => self.config.mcp,
                    _ => self.config.builtin,
                }
                .min(Duration::from_millis(step.timeout_ms));
                let token = s.cancel.child_token();
                let stop = token.clone().drop_guard();
                let end = s.deadline.min(Instant::now() + limit);
                let cancel = s.cancel.clone();
                let res = tokio::select! {
                    biased;
                    _=cancel.cancelled()=>Err("cancelled"),
                    _=sleep_until(end)=>Err("timeout"),
                    r=self.attempt(&mut s,h,&step,&mut call,&fingerprint,token)=>r?
                };
                drop(stop);
                drop(resource);
                call.finished_at_ms = Some(now());
                call.duration_ms = Some((now() - call.started_at_ms).max(0));
                match res {
                    Ok(()) => {
                        call.status = CallStatus::Succeeded;
                        record(&self.db, &call)?;
                        s.run.verification_class = call.verification_class;
                        s.run.verification_detail = call.verification_note.clone();
                        s.checkpoint(RunStatus::Running, "step verified")?;
                        break;
                    }
                    Err(code) => {
                        call.status = if code == "cancelled" {
                            CallStatus::Cancelled
                        } else {
                            CallStatus::Failed
                        };
                        call.error_code = Some(code.into());
                        call.verification_class
                            .get_or_insert(VerificationClass::Unverifiable);
                        call.verification_note.get_or_insert_with(|| code.into());
                        record(&self.db, &call)?;
                        s.run.verification_detail = call.verification_note.clone();
                        if code != "transient"
                            || !step.side_effect_idempotent
                            || retries >= step.max_retries
                            || s.attempts >= 12
                        {
                            return s.failed(code);
                        }
                        s.checkpoint(RunStatus::Running, "retry wait")?;
                        tokio::select! {
                            _=s.cancel.cancelled()=>return s.failed("cancelled"),
                            _=sleep_until(s.deadline)=>return s.failed("timeout"),
                            _=tokio::time::sleep((self.config.backoff)(retries))=>{}
                        }
                        retries += 1;
                    }
                }
            }
            s.approval = None;
            s.index += 1;
        }
        s.finish(RunStatus::Completed, None)
    }

    async fn attempt(
        &self,
        s: &mut State,
        h: &dyn ToolHandler,
        step: &PlanStep,
        call: &mut ToolCall,
        fingerprint: &str,
        token: CancellationToken,
    ) -> Result<std::result::Result<(), &'static str>> {
        let result = if call.permission_decision == Decision::ApprovedOnce {
            let Some(prompt) = s.approval.take() else {
                return Ok(Err("permission_denied"));
            };
            h.execute_approved(step.args.clone(), token, prompt).await
        } else {
            h.execute(step.args.clone(), token).await
        };
        let Ok(out) = result else {
            return Ok(Err("execution_error"));
        };
        let red = Redactor::default();
        let data = red.redact_json(&out.raw_summary);
        let summary = if matches!(h.tool_id(), "memory_search" | "memory_sql_query")
            || data.to_string().len() > 16384
        {
            json!({"omitted":true})
        } else {
            data.clone()
        };
        call.output_summary_json = Some(json!({"fingerprint":fingerprint,"summary":summary}));
        s.checkpoint(RunStatus::Verifying, "verifying")?;
        let verification = h.verify(&step.args, &out, &step.verification).await;
        let verified = verification
            .as_ref()
            .is_ok_and(|result| VerificationGate::accepts(&step.verification, result));
        let code = out.raw_summary.get("error_code").and_then(Value::as_str);
        let failure = if out.privilege_insufficient {
            Some("privilege_insufficient_uipi")
        } else if let Some(e) = code.filter(|e| *e != "transient") {
            Some(match e {
                "budget_denied" => "budget_denied",
                "validation" => "validation",
                "permission_denied" => "permission_denied",
                "cancelled" => "cancelled",
                "query_rejected" => "query_rejected",
                "snapshot_failed" => "snapshot_failed",
                "platform_error" => "platform_error",
                "database" => "database",
                "no_rules" => "no_rules",
                "pet_unavailable" => "pet_unavailable",
                "mcp_error" => "mcp_error",
                "privilege_insufficient_uipi" => "privilege_insufficient_uipi",
                _ => "execution_error",
            })
        } else if out.retryable_error {
            Some("transient")
        } else if code.is_some() {
            Some("execution_error")
        } else {
            None
        };
        if let Some(e) = failure {
            return Ok(Err(e));
        }
        let Ok(result) = verification else {
            return Ok(Err("verification_failed"));
        };
        call.verification_class = Some(result.class);
        call.verification_note = Some(red.redact(&result.evidence).chars().take(1024).collect());
        if !verified {
            return Ok(Err("verification_failed"));
        }
        call.verified = !matches!(
            result.class,
            VerificationClass::Unverifiable | VerificationClass::Skipped
        );
        if !call.verified {
            return Ok(Err("verification_failed"));
        }
        s.output = Some(data);
        Ok(Ok(()))
    }
}
