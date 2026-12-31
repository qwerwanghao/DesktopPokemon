use crate::*;
use async_trait::async_trait;
use pet_core::{IdempotencyKey, RouteTier};
use pet_memory::{sandbox_schema_prompt, SandboxCallerScope};
use pet_security::Redactor;
use pet_skills::{Activation, SkillIndex};
use regex::Regex;
use serde_json::{json, Value};
use std::sync::{Arc, LazyLock};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    Hydration { minutes: u32, repeat: bool },
    Remember(String),
    Recall(String),
    ListRules,
    DeleteRule(String),
    DrinkConfirmed,
    Reminders(bool),
    Mute(bool),
    VolumeGet,
    VolumeSet(u8),
    Switch(&'static str),
    DailyRecap,
    HealthStats,
    History,
    Complex,
    Banter,
}
impl Intent {
    pub fn tier(&self) -> RouteTier {
        match self {
            Self::Banter => RouteTier::FastBanter,
            Self::Complex | Self::History => RouteTier::StrongPlanner,
            _ => RouteTier::LocalDeterministic,
        }
    }
}
pub fn classify(input: &str) -> Intent {
    use Intent::*;
    static DRINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:请)?(?:提醒我|每隔|每|设置)?\s*(?:每隔|每)?\s*([0-9]{1,5})\s*分钟(?:后|一次)?(?:提醒我|提醒)?喝水$").unwrap()
    });
    static VOLUME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:把)?音量(?:设为|设置为|调到|调至)?\s*([0-9]{1,3})[%％]?$").unwrap()
    });
    let text = input.trim().trim_end_matches(['。', '！', '？', '?', '!']);
    if let Some(m) = DRINK.captures(text) {
        return Hydration {
            minutes: m[1].parse().unwrap_or(0),
            repeat: text.contains('每'),
        };
    }
    if let Some(v) = VOLUME.captures(text).and_then(|m| m[1].parse::<u8>().ok()) {
        return VolumeSet(v);
    }
    match text {
        "提醒列表" | "查看提醒" => ListRules,
        _ if text.starts_with("记住") => {
            Remember(text.trim_start_matches("记住").trim().to_owned())
        }
        _ if text.starts_with("回忆") => {
            Recall(text.trim_start_matches("回忆").trim().to_owned())
        }
        _ if text.starts_with("删除提醒") => {
            DeleteRule(text.trim_start_matches("删除提醒").trim().to_owned())
        }
        "我喝过水了" | "我喝水了" | "已喝水" => DrinkConfirmed,
        "暂停提醒" => Reminders(false),
        "恢复提醒" | "继续提醒" => Reminders(true),
        "静音" | "开启静音" => Mute(true),
        "取消静音" | "解除静音" => Mute(false),
        "音量" | "当前音量" | "现在音量是多少" | "音量是多少" => VolumeGet,
        "切到耿鬼" | "切换到耿鬼" => Switch("gengar"),
        "切到皮卡丘" | "切换到皮卡丘" => Switch("pikachu"),
        "今日复盘" | "今日总结" | "专注回顾" => DailyRecap,
        "今天喝了多少水" | "今天喝水几次" => HealthStats,
        _ if text.to_ascii_lowercase().contains("sql")
            || ["历史", "记录", "任务明细"]
                .iter()
                .any(|w| text.contains(w)) =>
        {
            History
        }
        _ if ["如果", "然后", "计划", "提醒", "设置", "帮我"]
            .iter()
            .any(|w| text.contains(w)) =>
        {
            Complex
        }
        _ => Banter,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    #[default]
    Http,
    Cli,
    LocalOllama,
}
pub struct Request {
    pub input: String,
    pub key: IdempotencyKey,
    pub cancel: CancellationToken,
    pub interactive: bool,
    pub soul: Option<Arc<pet_memory::soul::Soul>>,
    pub mood: Option<String>,
    pub skill_id: Option<String>,
}
impl Request {
    pub fn new(input: impl Into<String>, key: IdempotencyKey) -> Self {
        Self {
            input: input.into(),
            key,
            cancel: CancellationToken::new(),
            interactive: true,
            soul: None,
            mood: None,
            skill_id: None,
        }
    }
}

pub struct PlannerContext {
    pub input: String,
    pub tier: RouteTier,
    pub soul: Option<String>,
    pub mood: Option<String>,
    pub memories: Vec<String>,
    pub index: Vec<SkillIndex>,
    pub skill: Option<String>,
    pub sql_schema: Option<String>,
    pub tools: Value,
}
#[async_trait]
pub trait Planner: Send + Sync {
    fn backend(&self) -> Backend {
        Backend::Http
    }
    async fn plan(
        &self,
        context: &PlannerContext,
        repair: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<String, &'static str>;
}

impl AgentRuntime<'_> {
    pub(crate) async fn prepare(
        &self,
        req: &Request,
        intent: &Intent,
        tools: &ToolRegistry<'_>,
        scope: SandboxCallerScope,
    ) -> Result<(TaskPlan, Option<Activation>), &'static str> {
        let tier = intent.tier();
        let red = Redactor::default();
        let (index, active) = if let Some(skills) = &self.skills {
            let skills = skills.clone();
            let ids = tools.ids();
            let input = req.input.clone();
            let explicit = req.skill_id.clone();
            tokio::task::spawn_blocking(move || {
                let index = skills.index()?;
                let activation = match explicit {
                    Some(id) => Some(skills.activate(&id, &ids)?),
                    None => skills.match_trigger(&input, &ids)?,
                };
                Ok::<_, pet_skills::Error>((index, activation))
            })
            .await
            .map_err(|_| "skill_blocked")?
            .map_err(|_| "skill_blocked")?
        } else if req.skill_id.is_some() {
            return Err("skill_blocked");
        } else {
            (vec![], None)
        };
        let pet = req.soul.as_ref().map(|s| s.meta.pet_id.clone());
        if let Some(a) = &active {
            if !a
                .manifest
                .pet_compatibility
                .iter()
                .any(|id| id == "*" || Some(id) == pet.as_ref())
            {
                return Err("skill_incompatible");
            }
        }
        // Context retrieval is a host read, subject to the same explicit denies
        // as a planner-selected search. Only scoped, redacted hits reach the planner.
        let search = tools.get("memory_search").ok_or("validation")?;
        if !matches!(
            self.permission(active.as_ref(), search, &json!({"query":req.input})),
            pet_security::PermissionDecision::Allowed
                | pet_security::PermissionDecision::ApprovedRule
        ) {
            return Err("permission_denied");
        }
        let db = self.db.clone();
        let query = req.input.clone();
        let memories = tokio::task::spawn_blocking(move || {
            db.memory_search(&query, tools::visibility(scope), pet.as_deref(), 5)
        })
        .await
        .map_err(|_| "memory")?
        .map_err(|_| "memory")?
        .into_iter()
        .map(|m| red.redact(&m.data.content))
        .collect();
        let index =
            serde_json::from_value(red.redact_json(&json!(index))).map_err(|_| "skill_blocked")?;
        let ctx = PlannerContext {
            input: red.redact(&req.input),
            tier,
            soul: req.soul.as_ref().map(|s| red.redact(&s.prompt)),
            mood: req.mood.as_ref().map(|s| red.redact(s)),
            memories,
            index,
            skill: active.as_ref().map(|s| red.redact(&s.body)),
            sql_schema: matches!(intent, Intent::History).then(|| sandbox_schema_prompt(scope)),
            tools: red.redact_json(&Value::Object(
                tools
                    .ids()
                    .iter()
                    .filter(|id| {
                        id.as_str() != "confirm_drink"
                            && active
                                .as_ref()
                                .is_none_or(|a| a.manifest.required_tools.contains(id))
                    })
                    .filter_map(|id| tools.get(id).map(|h| (id.clone(), h.input_schema())))
                    .collect(),
            )),
        };
        let plan = if let Some(local) = local_plan(intent, req) {
            tools
                .parse_plan(&json!(local).to_string())
                .map_err(|_| "validation")?
        } else {
            let planner = self.planner.as_ref().ok_or("planner_unavailable")?;
            let mut repair = None;
            loop {
                let token = req.cancel.child_token();
                let _guard = token.clone().drop_guard();
                let limit = if planner.backend() == Backend::Cli {
                    self.config.cli
                } else {
                    self.config.http
                };
                let plan = tokio::time::timeout(limit, planner.plan(&ctx, repair, token))
                    .await
                    .map_err(|_| "planner_timeout")??;
                match tools.parse_plan(&plan) {
                    Ok(mut p) => {
                        p.route_tier = tier;
                        break p;
                    }
                    Err(e) if repair.is_none() => repair = Some(e),
                    Err(_) => return Err("validation"),
                }
            }
        };
        if *intent != Intent::DrinkConfirmed
            && plan.steps.iter().any(|s| s.tool_id == "confirm_drink")
        {
            return Err("validation");
        }
        if let Some(a) = &active {
            for step in &plan.steps {
                let h = tools.get(&step.tool_id).ok_or("validation")?;
                if !a.manifest.required_tools.contains(&step.tool_id)
                    || !a.manifest.requests(h.risk_level())
                {
                    return Err("undeclared_skill_tool");
                }
            }
        }
        Ok((plan, active))
    }
}

fn local_plan(intent: &Intent, req: &Request) -> Option<TaskPlan> {
    use Intent::*;
    use VerificationKind::*;
    let (tool, args, kind) = match intent {
        Hydration { minutes, repeat } => (
            "rule_create_or_update",
            json!({"id":uid(),"rule_type":"drink_water","title":"喝水提醒","minutes":minutes,"repeat":repeat}),
            SqliteRowExists,
        ),
        Remember(content) => ("memory_write", json!({"content":content}), SqliteRowExists),
        Recall(query) => ("memory_search", json!({"query":query}), SchemaOnlyRead),
        ListRules => ("rules_list", json!({}), SchemaOnlyRead),
        DeleteRule(id) => ("rule_delete", json!({"id":id}), SqliteRowExists),
        DrinkConfirmed => ("confirm_drink", json!({}), UserExplicitConfirm),
        Reminders(enabled) => (
            "rules_set_enabled",
            json!({"enabled":enabled}),
            SqliteRowExists,
        ),
        Mute(value) => (
            "system_volume_set",
            json!({"muted":value}),
            PostConditionReadback,
        ),
        VolumeSet(value) => (
            "system_volume_set",
            json!({"level":f64::from(*value)/100.0}),
            PostConditionReadback,
        ),
        VolumeGet => ("system_volume_get", json!({}), SchemaOnlyRead),
        Switch(id) => ("pet_switch", json!({"id":id}), SqliteRowExists),
        HealthStats => ("memory_get_health_stats", json!({}), SchemaOnlyRead),
        DailyRecap => (
            "memory_sql_query",
            json!({"purpose":"今日提醒核验分类","sql":
                "SELECT verification_class, count(*) AS total FROM tasks
                 WHERE origin='rule_trigger' AND datetime(created_at_ms/1000,'unixepoch','localtime')
                     >= datetime('now','localtime','start of day')
                 GROUP BY verification_class"}),
            SchemaOnlyRead,
        ),
        _ => return None,
    };
    Some(TaskPlan {
        goal: req.input.clone(),
        route_tier: intent.tier(),
        steps: vec![PlanStep {
            step_id: "local".into(),
            tool_id: tool.into(),
            args,
            depends_on: vec![],
            idempotency_key: IdempotencyKey::new(format!("{}:local", req.key)).ok()?,
            side_effect_idempotent: true,
            verification: VerificationSpec {
                kind,
                expected: Value::Null,
                strict: true,
            },
            max_retries: 2,
            timeout_ms: 5000,
        }],
    })
}
