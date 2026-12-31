use async_trait::async_trait;
use pet_core::{AppError, IdempotencyKey, RiskLevel, VerificationClass};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationSpec {
    pub kind: VerificationKind,
    pub expected: Value,
    pub strict: bool, // true 时 unverifiable 视为失败，禁止报告成功
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationKind {
    PostConditionReadback,
    SqliteRowExists,
    UserExplicitConfirm,
    CountdownCompleted,
    ProcessAliveCheck,
    SchemaOnlyRead,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationResult {
    pub passed: bool,
    pub class: VerificationClass, // user_confirmed | system_inferred | countdown_completed | skipped | unverifiable | not_applicable
    pub evidence: String,
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanStep {
    pub step_id: String,
    pub tool_id: String,
    pub args: Value,
    pub depends_on: Vec<String>,
    pub idempotency_key: IdempotencyKey,
    pub side_effect_idempotent: bool,
    pub verification: VerificationSpec,
    pub max_retries: u8,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPlan {
    pub goal: String,
    pub route_tier: pet_core::RouteTier,
    pub steps: Vec<PlanStep>,
}

#[derive(Debug, Clone)]
pub struct ToolExecutionResult {
    pub raw_summary: Value,
    pub retryable_error: bool,
    pub privilege_insufficient: bool,
    pub duration_ms: u64,
}

#[async_trait]
pub trait ToolHandler: Send + Sync {
    fn tool_id(&self) -> &str;
    fn risk_level(&self) -> RiskLevel;
    fn input_schema(&self) -> Value;
    fn is_idempotent(&self) -> bool;
    fn supports_verification(&self, _kind: &VerificationKind) -> bool {
        true
    }
    fn resource(&self) -> Option<Resource> {
        None
    }
    async fn execute(
        &self,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<ToolExecutionResult, AppError>;
    /// Called only after consuming a matching pending user decision.
    async fn execute_approved(
        &self,
        args: Value,
        cancel: CancellationToken,
        _prompt: pet_security::ApprovalPrompt,
    ) -> Result<ToolExecutionResult, AppError> {
        self.execute(args, cancel).await
    }
    async fn verify(
        &self,
        args: &Value,
        result: &ToolExecutionResult,
        spec: &VerificationSpec,
    ) -> Result<VerificationResult, AppError>;
}

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Resource {
    Audio,
    Overlay,
    WindowFocus,
    PetAction,
    SqliteWriter,
}

impl ToolExecutionResult {
    pub fn output(summary: Value) -> Self {
        Self {
            raw_summary: summary,
            retryable_error: false,
            privilege_insufficient: false,
            duration_ms: 0,
        }
    }
    /// Reserved top-level error envelope. Tool data belongs under a separate key.
    pub fn failure(code: &str) -> Self {
        Self {
            retryable_error: code == "transient",
            privilege_insufficient: code == "privilege_insufficient_uipi",
            ..Self::output(serde_json::json!({"error_code":code}))
        }
    }
}

pub struct VerificationGate;
impl VerificationGate {
    pub fn accepts(spec: &VerificationSpec, result: &VerificationResult) -> bool {
        result.passed && !(spec.strict && result.class == VerificationClass::Unverifiable)
    }
}

#[derive(Clone, Default)]
pub struct ToolRegistry<'a> {
    handlers: HashMap<String, Arc<dyn ToolHandler + 'a>>,
}
impl<'a> ToolRegistry<'a> {
    pub fn register(&mut self, h: Arc<dyn ToolHandler + 'a>) -> Result<(), &'static str> {
        let id = h.tool_id();
        if id.trim().is_empty()
            || self.handlers.contains_key(id)
            || jsonschema::validator_for(&h.input_schema()).is_err()
        {
            return Err("invalid or duplicate tool");
        }
        self.handlers.insert(id.into(), h);
        Ok(())
    }
    pub(crate) fn remove_namespace(&mut self, prefix: &str) {
        self.handlers.retain(|id, _| !id.starts_with(prefix));
    }
    pub fn ids(&self) -> HashSet<String> {
        self.handlers.keys().cloned().collect()
    }
    pub fn get(&self, id: &str) -> Option<&(dyn ToolHandler + 'a)> {
        self.handlers.get(id).map(Arc::as_ref)
    }

    pub fn parse_plan(&self, json: &str) -> Result<TaskPlan, &'static str> {
        let mut plan: TaskPlan = serde_json::from_str(json).map_err(|_| "invalid plan JSON")?;
        if plan.goal.trim().is_empty() || plan.steps.is_empty() || plan.steps.len() > 12 {
            return Err("invalid plan size");
        }
        let mut ids = HashSet::new();
        let mut keys = HashSet::new();
        for s in &mut plan.steps {
            let h = self.get(&s.tool_id).ok_or("unknown tool")?;
            if s.step_id.trim().is_empty()
                || !ids.insert(s.step_id.clone())
                || !keys.insert(s.idempotency_key.clone())
                || s.timeout_ms == 0
                || !h.supports_verification(&s.verification.kind)
                || !s.args.is_object()
                || !jsonschema::is_valid(&h.input_schema(), &s.args)
            {
                return Err("invalid step or arguments");
            }
            s.max_retries = s.max_retries.min(2);
            s.side_effect_idempotent &= h.is_idempotent();
        }
        if plan
            .steps
            .iter()
            .flat_map(|s| &s.depends_on)
            .any(|id| !ids.contains(id))
        {
            return Err("unknown dependency");
        }
        let mut sorted = Vec::new();
        while !plan.steps.is_empty() {
            let index = plan
                .steps
                .iter()
                .position(|s| s.depends_on.iter().all(|id| !ids.contains(id)))
                .ok_or("dependency cycle")?;
            let step = plan.steps.remove(index);
            ids.remove(&step.step_id);
            sorted.push(step);
        }
        plan.steps = sorted;
        Ok(plan)
    }
}
