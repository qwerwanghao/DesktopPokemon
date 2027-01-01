use crate::{Redactor, StoreError};
use pet_core::{InterventionMode, RiskLevel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Mutex;

pub const LOCK_SCREEN: &str = "system.lock_screen";

/// A positive hint must be verified by the host during review. Server review
/// itself is mandatory in PermissionGateway even when the risk is L2.
pub fn mcp_tool_default_risk(read_only_hint: Option<bool>, server_reviewed: bool) -> RiskLevel {
    if server_reviewed && read_only_hint == Some(true) {
        RiskLevel::L0
    } else {
        RiskLevel::L2
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionSource {
    Agent,
    Skill,
    Mcp,
    Scheduler,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillTrustLevel {
    #[default]
    Untrusted,
    Reviewed,
    Trusted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantScope {
    Tool,
    McpServer,
    Skill,
    LockScreenOptIn,
    PaidFallbackOptIn,
    CliTemplate,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantDecision {
    Allow,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionGrantRecord {
    pub id: String,
    pub scope_type: GrantScope,
    /// Exact tool scope from PermissionRequest::rule_pattern, LOCK_SCREEN,
    /// or the exact provider/server/skill/template ID. No glob expansion.
    pub scope_pattern: String,
    pub risk_level: RiskLevel,
    pub decision: GrantDecision,
    pub note: Option<String>,
    pub expires_at_ms: Option<i64>,
    pub created_at_ms: i64,
}

fn narrow(s: &str) -> bool {
    !s.trim().is_empty()
        && !s.contains(['*', '?'])
        && !s.chars().any(char::is_control)
        && !s.split(['/', '\\']).any(|part| part == "..")
}
impl PermissionGrantRecord {
    pub fn validate(&self) -> Result<(), StoreError> {
        if !narrow(&self.id)
            || !narrow(&self.scope_pattern)
            || self
                .expires_at_ms
                .is_some_and(|end| end <= self.created_at_ms)
            || [self.id.as_str(), self.scope_pattern.as_str()]
                .into_iter()
                .any(|s| Redactor::default().redact(s) != s)
        {
            return Err(StoreError::Invalid);
        }
        Ok(())
    }
    pub fn active(&self, now_ms: i64) -> bool {
        self.created_at_ms <= now_ms && self.expires_at_ms.is_none_or(|expiry| now_ms < expiry)
    }
}

pub trait PermissionGrantStore: Send + Sync {
    fn save_grant(&self, grant: &PermissionGrantRecord) -> Result<(), StoreError>;
    fn revoke_grant(&self, id: &str) -> Result<bool, StoreError>;
    fn active_grants(&self, now_ms: i64) -> Result<Vec<PermissionGrantRecord>, StoreError>;
}

#[derive(Default)]
pub struct InMemoryGrantStore(Mutex<Vec<PermissionGrantRecord>>);
impl PermissionGrantStore for InMemoryGrantStore {
    fn save_grant(&self, grant: &PermissionGrantRecord) -> Result<(), StoreError> {
        grant.validate()?;
        let mut records = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        records.retain(|g| g.id != grant.id);
        records.push(grant.clone());
        Ok(())
    }
    fn revoke_grant(&self, id: &str) -> Result<bool, StoreError> {
        let mut records = self.0.lock().map_err(|_| StoreError::Unavailable)?;
        let n = records.len();
        records.retain(|g| g.id != id);
        Ok(records.len() != n)
    }
    fn active_grants(&self, now_ms: i64) -> Result<Vec<PermissionGrantRecord>, StoreError> {
        Ok(self
            .0
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .iter()
            .filter(|g| g.active(now_ms))
            .cloned()
            .collect())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Rung {
    #[default]
    R0,
    R1,
    R2,
    R3,
    R4,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustomPolicy {
    pub max_rung: Rung,
    pub allow_minimize: bool,
    pub allow_lock_screen: bool,
}

/// The trusted host supplies classification, current trust and identity, never
/// model arguments. target_scope must identify the complete canonical impact
/// (e.g. exact executable AND command for a shell operation).
pub struct PermissionRequest<'a> {
    pub source: PermissionSource,
    pub principal: &'a str,
    pub skill_trust: SkillTrustLevel,
    pub mcp_server_reviewed: bool,
    pub mcp_read_only: Option<bool>,
    pub tool_id: &'a str,
    pub target_scope: &'a str,
    pub args: &'a Value,
    pub risk: RiskLevel,
    pub rung: Rung,
    pub mode: InterventionMode,
    pub custom: CustomPolicy,
    pub focus_or_fullscreen_dnd: bool,
    pub now_ms: i64,
}
impl PermissionRequest<'_> {
    pub fn rule_pattern(&self) -> Option<String> {
        let target = self.target_scope.trim().trim_end_matches(['/', '\\']);
        if target.is_empty() || target == "." || (target.len() == 2 && target.ends_with(':')) {
            return None;
        }
        if ![self.principal, self.tool_id, self.target_scope]
            .into_iter()
            .all(narrow)
        {
            return None;
        }
        // Match the original scope, not a redacted path that could alias
        // another user's directory. Do not persist private command text.
        let scope =
            serde_json::to_vec(&(self.source, self.principal, self.tool_id, self.target_scope))
                .ok()?;
        Some(format!("exact-v1-{}", hex::encode(Sha256::digest(scope))))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApprovalPrompt {
    pub source: PermissionSource,
    pub principal: String,
    pub tool_id: String,
    pub target_scope: String,
    pub argument_summary: Value,
    pub risk_explanation: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    PrivilegeInsufficientUipi,
    LockScreenNotOptedIn,
    L2Denied,
    SkillUntrusted,
    ModeLimit,
    DoNotDisturb,
    ExplicitDeny,
    UnreviewedServer,
    InvalidRequest,
    StoreUnavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackAction {
    QuietBadge,
    BubbleAndToast,
    ClickThroughVfx,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    Allowed,
    ApprovedRule,
    RequiresApproval(ApprovalPrompt),
    Downgraded {
        max_rung: Rung,
        fallback_action: FallbackAction,
        reason: Reason,
    },
    Denied {
        reason: Reason,
    },
}
use PermissionDecision::*;
use Rung::*;

/// Fallback actions must still pass the current mode and gateway before dispatch.
/// There is deliberately no blocking action in FallbackAction.
fn lower(original: Rung, cap: Rung, reason: Reason) -> PermissionDecision {
    let (max_rung, fallback_action) = match original {
        R0 => return Denied { reason },
        R3 | R4 if cap >= R2 => (R2, FallbackAction::ClickThroughVfx),
        R2 | R3 | R4 if cap >= R1 => (R1, FallbackAction::BubbleAndToast),
        _ => (R0, FallbackAction::QuietBadge),
    };
    Downgraded {
        max_rung,
        fallback_action,
        reason,
    }
}

pub fn downgrade_on_failure(original_rung: Rung, reason: Reason) -> PermissionDecision {
    match reason {
        Reason::PrivilegeInsufficientUipi => lower(original_rung, R2, reason),
        Reason::LockScreenNotOptedIn => lower(original_rung, R1, reason),
        _ => Denied { reason },
    }
}

pub struct PermissionGateway<'a> {
    store: Box<dyn Fn(i64) -> Result<Vec<PermissionGrantRecord>, StoreError> + Send + Sync + 'a>,
}
impl<'a> PermissionGateway<'a> {
    pub fn new(store: &'a dyn PermissionGrantStore) -> Self {
        Self {
            store: Box::new(move |ts| store.active_grants(ts)),
        }
    }
    pub fn owned(store: std::sync::Arc<dyn PermissionGrantStore>) -> Self {
        Self {
            store: Box::new(move |ts| store.active_grants(ts)),
        }
    }

    pub fn has_paid_opt_in(&self, provider: &str, now_ms: i64) -> Result<bool, StoreError> {
        let mut allowed = false;
        for g in (self.store)(now_ms)? {
            if g.active(now_ms)
                && g.scope_type == GrantScope::PaidFallbackOptIn
                && g.scope_pattern == provider
            {
                if g.decision == GrantDecision::Deny {
                    return Ok(false);
                }
                allowed |= g.risk_level == RiskLevel::L2 && g.validate().is_ok();
            }
        }
        Ok(allowed)
    }

    /// docs/08 prohibits activation of untrusted skills, including L0. Other
    /// L0 operations pass automatically unless an explicit deny matches.
    pub fn evaluate(&self, req: &PermissionRequest<'_>) -> PermissionDecision {
        use PermissionSource::*;
        use RiskLevel::*;
        if req.source == Skill && req.skill_trust == SkillTrustLevel::Untrusted {
            return Denied {
                reason: Reason::SkillUntrusted,
            };
        }
        let mut risk = req.risk;
        if req.source == Mcp {
            if !req.mcp_server_reviewed {
                return Denied {
                    reason: Reason::UnreviewedServer,
                };
            }
            if crate::mcp_tool_default_risk(req.mcp_read_only, true) == L2 {
                risk = L2
            }
        }
        let lock = req.tool_id == LOCK_SCREEN;
        let minimize = matches!(
            req.tool_id,
            "minimize_foreground_window" | "system.minimize_foreground_window" | "window_minimize"
        );
        let r3 = minimize
            || matches!(
                req.tool_id,
                "volume_adjust" | "rest_overlay" | "media_pause"
            );
        if !narrow(req.tool_id)
            || !narrow(req.principal)
            || Redactor::default().redact(req.tool_id) != req.tool_id
            || lock != (risk == L1OptIn)
            || lock != (req.rung == R4)
            || (risk == L0 && req.rung > R1)
            || (risk == L1 && req.rung == R0)
            || (r3 && (risk != L1 || req.rung != R3))
        {
            return Denied {
                reason: Reason::InvalidRequest,
            };
        }
        let Ok(grants) = (self.store)(req.now_ms) else {
            return Denied {
                reason: Reason::StoreUnavailable,
            };
        };
        let pattern = req.rule_pattern();
        let mut allow = false;
        for g in grants.iter().filter(|g| g.active(req.now_ms)) {
            let exact = match g.scope_type {
                GrantScope::Tool => pattern.as_ref() == Some(&g.scope_pattern),
                GrantScope::LockScreenOptIn => lock && g.scope_pattern == LOCK_SCREEN,
                GrantScope::McpServer => req.source == Mcp && g.scope_pattern == req.principal,
                GrantScope::Skill => req.source == Skill && g.scope_pattern == req.principal,
                _ => false,
            };
            let tool_deny = g.scope_type == GrantScope::Tool && g.scope_pattern == req.tool_id;
            if g.decision == GrantDecision::Deny && (exact || tool_deny) {
                return Denied {
                    reason: Reason::ExplicitDeny,
                };
            }
            if exact
                && g.decision == GrantDecision::Allow
                && g.risk_level == risk
                && g.validate().is_ok()
            {
                allow |= matches!(
                    (risk, g.scope_type),
                    (L2, GrantScope::Tool) | (L1OptIn, GrantScope::LockScreenOptIn)
                );
            }
        }
        let quiet = req.focus_or_fullscreen_dnd || req.mode == InterventionMode::Dnd;
        match risk {
            L0 => Allowed,
            L1 => evaluate_intervention(req, quiet, minimize),
            L1OptIn => {
                let mode = req.mode == InterventionMode::SelfDiscipline
                    || (req.mode == InterventionMode::Custom
                        && req.custom.allow_lock_screen
                        && req.custom.max_rung == R4);
                if !allow {
                    Denied {
                        reason: Reason::LockScreenNotOptedIn,
                    }
                } else if quiet {
                    lower(R4, R0, Reason::DoNotDisturb)
                } else if !mode {
                    Denied {
                        reason: Reason::ModeLimit,
                    }
                } else {
                    ApprovedRule
                }
            }
            L2 if allow && (req.source != Skill || req.skill_trust == SkillTrustLevel::Trusted) => {
                ApprovedRule
            }
            L2 => {
                let redactor = Redactor::default();
                let risk_explanation = "L2 操作可能修改文件、执行命令或产生外部副作用，请核对目标和参数后仅批准本次执行。";
                RequiresApproval(ApprovalPrompt {
                    source: req.source,
                    principal: redactor.redact(req.principal),
                    tool_id: req.tool_id.into(),
                    target_scope: redactor.redact(req.target_scope),
                    argument_summary: redactor.redact_json(req.args),
                    risk_explanation,
                })
            }
        }
    }
}

fn evaluate_intervention(
    req: &PermissionRequest<'_>,
    quiet: bool,
    minimize: bool,
) -> PermissionDecision {
    use InterventionMode::*;
    if quiet {
        return lower(req.rung, R0, Reason::DoNotDisturb);
    }
    let cap = match req.mode {
        Dnd => R0,
        Gentle => R1,
        Standard if minimize || req.tool_id == "media_pause" => R2,
        Standard | Strict | SelfDiscipline => R3,
        Custom if minimize && !req.custom.allow_minimize => req.custom.max_rung.min(R2),
        Custom => req.custom.max_rung.min(R3),
    };
    if req.rung > cap {
        lower(req.rung, cap, Reason::ModeLimit)
    } else {
        Allowed
    }
}
