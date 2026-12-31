use crate::*;
use async_trait::async_trait;
use pet_core::{AppError, RiskLevel, VerificationClass};
use pet_mcp::{McpClient, McpError};
use pet_memory::{
    ActionType, InterventionSnapshot, MemoryDb, Rule, SandboxCallerScope, Visibility,
};
use pet_platform::{PlatformAdapter, PlatformError, VolumeSnapshot};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub(crate) struct Bindings {
    pub db: Arc<MemoryDb>,
    pub platform: Arc<dyn PlatformAdapter>,
    pub run_id: String,
    pub scope: SandboxCallerScope,
    pub pet: Option<String>,
    pub drink_confirmed: bool,
}
impl Bindings {
    pub fn install(&self, tools: &mut ToolRegistry<'_>) -> Result<(), &'static str> {
        for id in [
            "rule_create_or_update",
            "memory_write",
            "rule_delete",
            "rules_list",
            "reply",
            "memory_search",
            "memory_get_health_stats",
            "memory_sql_query",
            "system_volume_set",
            "system_volume_get",
            "rules_set_enabled",
            "pet_switch",
            "confirm_drink",
        ] {
            tools.register(Arc::new(Builtin {
                id,
                b: self.clone(),
            }))?;
        }
        Ok(())
    }
}
pub(crate) fn visibility(scope: SandboxCallerScope) -> Visibility {
    match scope {
        SandboxCallerScope::RemoteLlm => Visibility::NormalOnly,
        SandboxCallerScope::LocalOnlyLlm => Visibility::IncludeLocalOnly,
    }
}

struct Builtin {
    id: &'static str,
    b: Bindings,
}

fn platform_error(e: PlatformError) -> &'static str {
    match e {
        PlatformError::PrivilegeInsufficientUipi => "privilege_insufficient_uipi",
        _ => "platform_error",
    }
}
pub(crate) fn matches_volume(expected: &VolumeSnapshot, actual: &VolumeSnapshot) -> bool {
    expected.muted == actual.muted && (expected.master_scalar - actual.master_scalar).abs() <= 0.02
}
fn checked(ok: bool, class: VerificationClass, evidence: &str) -> VerificationResult {
    VerificationResult {
        passed: ok,
        class: if ok {
            class
        } else {
            VerificationClass::Unverifiable
        },
        evidence: evidence.into(),
        checked_at_ms: now(),
    }
}
impl Builtin {
    async fn execute_inner(&self, args: Value) -> Result<Value, &'static str> {
        let db = self.b.db.clone();
        let p = &self.b.platform;
        let scope = self.b.scope;
        match self.id {
            "system_volume_get" => Ok(json!(p
                .get_master_volume()
                .await
                .map_err(platform_error)?)),
            "system_volume_set" => {
                let before = p.get_master_volume().await.map_err(platform_error)?;
                let expected = VolumeSnapshot {
                    master_scalar: args["level"]
                        .as_f64()
                        .map_or(before.master_scalar, |v| v as f32),
                    muted: args["muted"].as_bool().unwrap_or(before.muted),
                };
                let snap = InterventionSnapshot {
                    id: uid(),
                    task_run_id: Some(self.b.run_id.clone()),
                    action_type: ActionType::VolumeAdjust,
                    before_state_json: json!(before),
                    restored: false,
                    restored_at_ms: None,
                    restore_reason: None,
                    created_at_ms: now(),
                };
                db.save_snapshot(&snap).map_err(|_| "snapshot_failed")?;
                p.set_master_volume(expected.master_scalar, expected.muted)
                    .await
                    .map_err(platform_error)?;
                Ok(json!({"target":expected,"snapshot_id":snap.id}))
            }
            "rule_create_or_update" => {
                let id = args["id"].as_str().ok_or("validation")?.to_owned();
                let old = match db.rule(&id) {
                    Ok(r) => Some(r),
                    Err(pet_memory::MemoryError::InvalidState) => None,
                    Err(_) => return Err("database"),
                };
                let ms = now();
                let minutes = args["minutes"].as_i64().ok_or("validation")?;
                let mut rule = old.unwrap_or(Rule {
                    id,
                    rule_type: pet_memory::RuleType::DrinkWater,
                    title: String::new(),
                    description: None,
                    schedule_json: Value::Null,
                    verification_json: json!({"kind":"user_explicit_confirm"}),
                    intervention_mode: None,
                    max_escalation_rung: 1,
                    enabled: true,
                    last_triggered_ms: None,
                    next_due_ms: None,
                    created_by: "user".into(),
                    created_at_ms: ms,
                    updated_at_ms: ms,
                });
                rule.rule_type =
                    serde_json::from_value(args["rule_type"].clone()).map_err(|_| "validation")?;
                rule.title = args["title"].as_str().ok_or("validation")?.into();
                rule.schedule_json =
                    json!({"minutes":minutes,"repeat":args["repeat"].as_bool().unwrap_or(false)});
                rule.next_due_ms = Some(ms + minutes * 60000);
                rule.updated_at_ms = ms;
                rule.enabled = true;
                db.save_rule(&rule).map_err(|_| "database")?;
                Ok(json!(rule))
            }
            "rules_set_enabled" => {
                let enabled = args["enabled"].as_bool().ok_or("validation")?;
                let ids = db
                    .set_reminders_enabled(enabled, now())
                    .map_err(|_| "database")?;
                if ids.is_empty() {
                    return Err("no_rules");
                }
                Ok(json!({"ids":ids}))
            }
            "reply" => Ok(args),
            "rules_list" => Ok(json!({"rules":db.list_rules(false).map_err(|_|"database")?})),
            "rule_delete" => {
                db.delete_rule(args["id"].as_str().ok_or("validation")?)
                    .map_err(|_| "database")?;
                Ok(args)
            }
            "memory_write" => {
                let data = pet_memory::MemoryInput::new(
                    pet_memory::Category::Fact,
                    args["content"].as_str().ok_or("validation")?,
                );
                let id = db
                    .remember(
                        data,
                        pet_memory::Source::ChatExtract,
                        Some(&self.b.run_id),
                        now(),
                    )
                    .map_err(|_| "database")?;
                Ok(json!({"id":id}))
            }
            "pet_switch" => {
                db.activate_pet(args["id"].as_str().ok_or("validation")?, now())
                    .map_err(|_| "pet_unavailable")?;
                Ok(args)
            }
            "confirm_drink" if self.b.drink_confirmed => {
                // Only the exact local user intent can issue this event. The verified
                // tool call itself is the durable event used by health statistics.
                Ok(json!({"event":"drink_water","run_id":self.b.run_id}))
            }
            "memory_search" => {
                let pet = self.b.pet.clone();
                tokio::task::spawn_blocking(move || {
                    let hits = db
                        .memory_search(
                            args["query"].as_str().ok_or("validation")?,
                            visibility(scope),
                            pet.as_deref(),
                            8,
                        )
                        .map_err(|_| "database")?;
                    Ok(json!({"items":hits.into_iter().map(|m|m.data.content).collect::<Vec<_>>() }))
                })
                .await
                .map_err(|_| "database")?
            }
            "memory_sql_query" | "memory_get_health_stats" => {
                let stats = self.id == "memory_get_health_stats";
                const TODAY: &str =
                    "SELECT count(*) AS confirmed_drinks, max(finished_at_ms) AS latest_ms
                    FROM tool_calls
                    WHERE tool_id='confirm_drink' AND status='succeeded'
                      AND verified=1 AND verification_class='user_confirmed'
                      AND datetime(finished_at_ms/1000,'unixepoch','localtime')
                          >= datetime('now','localtime','start of day')";
                tokio::task::spawn_blocking(move || {
                    let sql = if stats {
                        TODAY
                    } else {
                        args["sql"].as_str().ok_or("validation")?
                    };
                    let rows = db
                        .execute_readonly_sql(sql, scope)
                        .map_err(|_| "query_rejected")?;
                    Ok(json!(rows))
                })
                .await
                .map_err(|_| "database")?
            }
            _ => Err("validation"),
        }
    }
}

#[async_trait]
impl ToolHandler for Builtin {
    fn tool_id(&self) -> &str {
        self.id
    }
    fn risk_level(&self) -> RiskLevel {
        match self.id {
            "memory_write" | "rule_delete" => RiskLevel::L2,
            "rule_create_or_update" | "rules_set_enabled" | "pet_switch" | "system_volume_set" => {
                RiskLevel::L1
            }
            _ => RiskLevel::L0,
        }
    }
    fn supports_verification(&self, kind: &VerificationKind) -> bool {
        use VerificationKind::*;
        match self.id {
            "memory_write"
            | "rule_delete"
            | "rule_create_or_update"
            | "rules_set_enabled"
            | "pet_switch" => {
                matches!(kind, SqliteRowExists)
            }
            "system_volume_set" => matches!(kind, PostConditionReadback),
            "confirm_drink" => matches!(kind, UserExplicitConfirm),
            _ => matches!(kind, SchemaOnlyRead),
        }
    }
    fn resource(&self) -> Option<Resource> {
        match self.id {
            "system_volume_set" | "system_volume_get" => Some(Resource::Audio),
            "memory_write" | "rule_delete" | "rule_create_or_update" | "rules_set_enabled" => {
                Some(Resource::SqliteWriter)
            }
            "pet_switch" => Some(Resource::PetAction),
            _ => None,
        }
    }
    fn is_idempotent(&self) -> bool {
        !matches!(
            self.id,
            "memory_write" | "rule_delete" | "confirm_drink" | "system_volume_set"
        )
    }
    fn input_schema(&self) -> Value {
        let text = json!({"type":"string","minLength":1,"maxLength":8192});
        let (properties, required) = match self.id {
            "rule_create_or_update" => (
                json!({
                    "id":{"type":"string","pattern":"^[a-zA-Z0-9_-]{1,128}$"},"title":text,
                    "rule_type":{"enum":["drink_water","stand_up","look_away"]},
                    "minutes":{"type":"integer","minimum":1,"maximum":10080},
                    "repeat":{"type":"boolean"}
                }),
                vec!["id", "title", "rule_type", "minutes"],
            ),
            "memory_write" => (json!({"content":text}), vec!["content"]),
            "reply" => (json!({"text":text}), vec!["text"]),
            "rule_delete" => (json!({"id":text}), vec!["id"]),
            "memory_search" => (json!({"query":text}), vec!["query"]),
            "memory_sql_query" => (json!({"sql":text,"purpose":text}), vec!["sql", "purpose"]),
            "system_volume_set" => (
                json!({"level":{"type":"number","minimum":0,"maximum":1},"muted":{"type":"boolean"}}),
                vec![],
            ),
            "rules_set_enabled" => (json!({"enabled":{"type":"boolean"}}), vec!["enabled"]),
            "pet_switch" => (json!({"id":text}), vec!["id"]),
            _ => (json!({}), vec![]),
        };
        json!({
            "type":"object","properties":properties,"additionalProperties":false,
            "required":required,"minProperties":if self.id=="system_volume_set"{1}else{0}
        })
    }
    async fn execute(
        &self,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<ToolExecutionResult, AppError> {
        if cancel.is_cancelled() {
            return Ok(ToolExecutionResult::failure("cancelled"));
        }
        Ok(match self.execute_inner(args).await {
            Ok(v) => ToolExecutionResult::output(v),
            Err(e) => ToolExecutionResult::failure(e),
        })
    }
    async fn verify(
        &self,
        args: &Value,
        result: &ToolExecutionResult,
        spec: &VerificationSpec,
    ) -> Result<VerificationResult, AppError> {
        use VerificationClass::{SystemInferred, UserConfirmed};
        use VerificationKind::*;
        let db = &self.b.db;
        let output = &result.raw_summary;
        let passed = match (self.id, &spec.kind) {
            ("rule_create_or_update", SqliteRowExists) => db
                .rule(args["id"].as_str().unwrap_or_default())
                .is_ok_and(|r| json!(r) == *output),
            ("rules_set_enabled", SqliteRowExists) => output["ids"].as_array().is_some_and(|ids| {
                !ids.is_empty()
                    && ids.iter().all(|id| {
                        db.rule(id.as_str().unwrap_or_default())
                            .is_ok_and(|r| Some(r.enabled) == args["enabled"].as_bool())
                    })
            }),
            ("memory_write", SqliteRowExists) => db
                .memory(output["id"].as_str().unwrap_or_default())
                .is_ok_and(|r| {
                    r.data.content == args["content"].as_str().unwrap_or_default().trim()
                }),
            ("rule_delete", SqliteRowExists) => matches!(
                db.rule(args["id"].as_str().unwrap_or_default()),
                Err(pet_memory::MemoryError::InvalidState)
            ),
            ("rules_list", SchemaOnlyRead) => output["rules"].is_array(),
            ("reply", SchemaOnlyRead) => output["text"].is_string(),
            ("pet_switch", SqliteRowExists) => db
                .pet(args["id"].as_str().unwrap_or_default())
                .is_ok_and(|p| p.enabled && p.is_active),
            ("system_volume_set", PostConditionReadback) => {
                let expected = serde_json::from_value::<VolumeSnapshot>(output["target"].clone());
                match (expected, self.b.platform.get_master_volume().await) {
                    (Ok(a), Ok(b)) => matches_volume(&a, &b),
                    _ => false,
                }
            }
            ("system_volume_get", SchemaOnlyRead) => {
                output["master_scalar"]
                    .as_f64()
                    .is_some_and(|v| (0.0..=1.0).contains(&v))
                    && output["muted"].is_boolean()
            }
            ("memory_search", SchemaOnlyRead) => {
                output["items"].as_array().is_some_and(|v| v.len() <= 8)
            }
            ("memory_sql_query" | "memory_get_health_stats", SchemaOnlyRead) => {
                output["truncated"] == false
                    && output["rows"].as_array().is_some_and(|v| v.len() <= 200)
            }
            ("confirm_drink", UserExplicitConfirm) => {
                self.b.drink_confirmed
                    && output["event"] == "drink_water"
                    && output["run_id"] == self.b.run_id
            }
            _ => false,
        };
        Ok(checked(
            passed,
            if self.id == "reply" {
                VerificationClass::NotApplicable
            } else if self.id == "confirm_drink" {
                UserConfirmed
            } else {
                SystemInferred
            },
            if passed {
                "readback matched"
            } else {
                "postcondition or result schema mismatch"
            },
        ))
    }
}

/// Construct only from an initialized client's reviewed tool catalogue.
pub struct McpToolHandler<'a> {
    client: Arc<Mutex<McpClient<'a>>>,
    id: String,
    schema: Value,
    risk: RiskLevel,
}
impl<'a> McpToolHandler<'a> {
    pub async fn new(client: Arc<Mutex<McpClient<'a>>>, id: &str) -> Result<Self, McpError> {
        let (schema, risk) = {
            let guard = client.lock().await;
            let t = guard
                .tools()
                .find(|t| t.id == id)
                .ok_or(McpError::Namespace)?;
            (t.input_schema.clone(), t.risk)
        };
        Ok(Self {
            client,
            id: id.into(),
            schema,
            risk,
        })
    }
}
#[async_trait]
impl ToolHandler for McpToolHandler<'_> {
    fn tool_id(&self) -> &str {
        &self.id
    }
    fn risk_level(&self) -> RiskLevel {
        self.risk
    }
    fn is_idempotent(&self) -> bool {
        self.risk == RiskLevel::L0
    }
    fn input_schema(&self) -> Value {
        self.schema.clone()
    }
    async fn execute(
        &self,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<ToolExecutionResult, AppError> {
        self.invoke(args, cancel, None).await
    }
    async fn execute_approved(
        &self,
        args: Value,
        cancel: CancellationToken,
        prompt: pet_security::ApprovalPrompt,
    ) -> Result<ToolExecutionResult, AppError> {
        self.invoke(args, cancel, Some(prompt)).await
    }

    async fn verify(
        &self,
        _: &Value,
        result: &ToolExecutionResult,
        spec: &VerificationSpec,
    ) -> Result<VerificationResult, AppError> {
        let ok = self.is_idempotent()
            && matches!(spec.kind, VerificationKind::SchemaOnlyRead)
            && result.raw_summary["has_content"] == true;
        Ok(checked(
            ok,
            VerificationClass::SystemInferred,
            if ok {
                "MCP content received"
            } else {
                "MCP postcondition not confirmed"
            },
        ))
    }
}

impl McpToolHandler<'_> {
    async fn invoke(
        &self,
        args: Value,
        cancel: CancellationToken,
        approved: Option<pet_security::ApprovalPrompt>,
    ) -> Result<ToolExecutionResult, AppError> {
        let mut client = self.client.lock().await;
        let out = client
            .invoke_checked(&self.id, args, cancel, approved)
            .await;
        Ok(match out {
            Ok(v) if !v.truncated && v.untrusted_tool_output["isError"] != true => {
                ToolExecutionResult::output(
                    json!({"data":v.prompt_data(),"has_content":v.untrusted_tool_output["content"].is_array()}),
                )
            }
            Err(McpError::Disconnected | McpError::Timeout) => {
                ToolExecutionResult::failure("transient")
            }
            Err(McpError::Permission(_)) => ToolExecutionResult::failure("permission_denied"),
            _ => ToolExecutionResult::failure("mcp_error"),
        })
    }
}
