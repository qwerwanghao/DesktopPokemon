use super::*;
use pet_mcp::{HttpAuth, McpClient, Review, StdioConfig};
use pet_providers::*;
use std::io::Write;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub mode: InterventionMode,
    pub max_rung: Rung,
    pub volume_dim_percent: u8,
    pub grace_seconds: u32,
    pub allow_media_pause: bool,
    pub allow_minimize: bool,
    pub allow_overlay: bool,
    pub allow_lock_screen: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: InterventionMode::Standard,
            max_rung: Rung::R2,
            volume_dim_percent: 50,
            grace_seconds: 300,
            allow_media_pause: false,
            allow_minimize: false,
            allow_overlay: true,
            allow_lock_screen: false,
        }
    }
}
impl Policy {
    pub(super) fn director(&self) -> DirectorPolicy {
        DirectorPolicy {
            mode: self.mode,
            custom: CustomPolicy {
                max_rung: self.max_rung,
                allow_minimize: self.allow_minimize,
                allow_lock_screen: self.allow_lock_screen,
            },
            custom_grace_ms: i64::from(self.grace_seconds) * 1000,
            volume_dim_percent: self.volume_dim_percent,
            allow_media_pause: self.allow_media_pause,
            allow_overlay: self.allow_overlay,
            ..Default::default()
        }
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    OpenaiCompat,
    Anthropic,
    Gemini,
    Ollama,
    CodexCli,
    ClaudeCli,
    GeminiCli,
    CliCustom,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    pub id: String,
    pub protocol: Protocol,
    pub endpoint: String,
    pub model: String,
    pub custom: Option<CliConfig>,
    #[serde(default)]
    pub input_usd_per_million: f64,
    #[serde(default)]
    pub output_usd_per_million: f64,
    #[serde(default)]
    pub limits: BudgetLimits,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Routes {
    pub fast: Option<String>,
    pub strong: Option<String>,
    pub fallback: Option<String>,
    pub allow_paid_fallback: bool,
    pub limits: BudgetLimits,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Stdio,
    StreamableHttp,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub id: String,
    pub transport: Transport,
    pub endpoint: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub auth: Option<String>,
    #[serde(default)]
    pub server_reviewed: bool,
    #[serde(default)]
    pub read_only: Vec<String>,
}
fn default_spotlight_hotkey() -> String {
    pet_platform::DEFAULT_SPOTLIGHT_HOTKEY.to_owned()
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutSettings {
    #[serde(default = "default_spotlight_hotkey")]
    pub spotlight: String,
}
impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            spotlight: default_spotlight_hotkey(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettings {
    pub auto_check: bool,
}
impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_check: true }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    pub config_version: u32,
    pub providers: BTreeMap<String, Provider>,
    pub routes: Routes,
    pub policy: Policy,
    pub servers: BTreeMap<String, Server>,
    pub retention: [u16; 3],
    pub voice: VoiceSettings,
    #[serde(default)]
    pub updates: UpdateSettings,
    #[serde(default)]
    pub shortcuts: ShortcutSettings,
    #[serde(default)]
    pub stage: StageSettings,
    #[serde(default)]
    pub stage_anchor: Option<pet_platform::StageAnchor>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            config_version: pet_core::CURRENT_CONFIG_VERSION,
            providers: Default::default(),
            routes: Default::default(),
            policy: Default::default(),
            servers: Default::default(),
            retention: [90, 90, 180],
            voice: Default::default(),
            updates: Default::default(),
            shortcuts: Default::default(),
            stage: Default::default(),
            stage_anchor: None,
        }
    }
}
pub(super) fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_replace(path, bytes, true)
}

// Reconstructible files in a strict skill tree cannot have .bak siblings.
pub(super) fn atomic_replace(path: &Path, bytes: &[u8], backup: bool) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("目录无效")?)?;
    let tmp = path.with_extension(format!("{}.tmp", uid()));
    let mut f = fs::File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        if backup && path.try_exists()? {
            let mut bak = path.as_os_str().to_owned();
            bak.push(".bak");
            let copy = tmp.with_extension("bak");
            fs::copy(path, &copy)?;
            fs::rename(copy, bak)?;
        }
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}
fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != "whisper"
        && id != "windows-native"
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}
fn budget_valid(l: BudgetLimits) -> bool {
    [l.daily_usd, l.monthly_usd]
        .into_iter()
        .flatten()
        .all(|n| n.is_finite() && n >= 0.)
}
fn arguments(args: &[String]) -> Result<()> {
    if args.iter().any(|v| {
        let lower = v.to_ascii_lowercase();
        [
            "secret",
            "password",
            "api-key",
            "api_key",
            "apikey",
            "authorization",
            "token",
            "bearer",
            "--header",
        ]
        .iter()
        .any(|k| lower.contains(k))
            || v.contains(['@', '?', '\0'])
    }) {
        return Err("命令行禁止携带凭据".into());
    }
    Ok(())
}
fn migrate_v1_to_v2(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.entry("updates".to_owned())
            .or_insert_with(|| json!({ "auto_check": true }));
        obj.insert("config_version".to_owned(), json!(2));
    }
    value
}

fn migrate_v2_to_v3(mut value: Value) -> Value {
    if let Some(obj) = value.as_object_mut() {
        obj.entry("stage")
            .or_insert_with(|| json!(StageSettings::default()));
        obj.entry("stage_anchor").or_insert(Value::Null);
        obj.insert("config_version".to_owned(), json!(3));
    }
    value
}

fn salvage_config(value: &Value) -> Config {
    let mut cfg = Config::default();
    if let Some(obj) = value.as_object() {
        if let Some(v) = obj.get("providers") {
            if let Ok(providers) = serde_json::from_value(v.clone()) {
                cfg.providers = providers;
            }
        }
        if let Some(v) = obj.get("routes") {
            if let Ok(mut routes) = serde_json::from_value::<Routes>(v.clone()) {
                for slot in [&mut routes.fast, &mut routes.strong, &mut routes.fallback] {
                    if slot
                        .as_ref()
                        .is_some_and(|id| !cfg.providers.contains_key(id))
                    {
                        *slot = None;
                    }
                }
                if routes.allow_paid_fallback && routes.fallback.is_none() {
                    routes.allow_paid_fallback = false;
                }
                cfg.routes = routes;
            }
        }
        if let Some(v) = obj.get("policy") {
            if let Ok(policy) = serde_json::from_value(v.clone()) {
                cfg.policy = policy;
            }
        }
        if let Some(v) = obj.get("servers") {
            if let Ok(servers) = serde_json::from_value(v.clone()) {
                cfg.servers = servers;
            }
        }
        if let Some(v) = obj.get("retention") {
            if let Ok(days) = serde_json::from_value::<[u16; 3]>(v.clone()) {
                if RetentionPolicy::new(days[0], days[1], days[2]).is_ok() {
                    cfg.retention = days;
                }
            }
        }
        if let Some(v) = obj.get("voice") {
            if let Ok(voice) = serde_json::from_value(v.clone()) {
                cfg.voice = voice;
            }
        }
        if let Some(v) = obj.get("updates") {
            if let Ok(updates) = serde_json::from_value(v.clone()) {
                cfg.updates = updates;
            }
        }
        if let Some(v) = obj.get("shortcuts") {
            if let Ok(shortcuts) = serde_json::from_value::<ShortcutSettings>(v.clone()) {
                if pet_platform::HotkeySpec::parse(&shortcuts.spotlight).is_ok() {
                    cfg.shortcuts = shortcuts;
                }
            }
        }
        if let Some(v) = obj.get("stage") {
            if let Ok(stage) = serde_json::from_value::<StageSettings>(v.clone()) {
                if stage.validate().is_ok() {
                    cfg.stage = stage;
                }
            }
        }
    }
    cfg
}

impl Workspace {
    pub(super) fn current(&self) -> Config {
        self.config.read().unwrap().clone()
    }
    fn set_warning(&self, detail: Option<String>) {
        self.warning.store(detail.is_some(), Ordering::Release);
        *self.warning_detail.write().unwrap() = detail;
    }
    pub(super) fn load(&self) -> Result<()> {
        let path = self.root.join("config/app.json");
        if !path.try_exists()? {
            return self.change(|_| {});
        }
        let raw = fs::read(&path)?;
        let Ok(value) = serde_json::from_slice::<Value>(&raw) else {
            self.set_warning(Some(
                "配置文件 JSON 语法损坏，已使用默认值（原文件未覆盖）".into(),
            ));
            return Ok(());
        };
        let version = value.get("config_version").and_then(Value::as_u64);
        match version {
            Some(v) if v > u64::from(pet_core::CURRENT_CONFIG_VERSION) => {
                self.config_too_new.store(true, Ordering::Release);
                self.set_warning(Some(format!(
                    "配置文件版本 v{v} 高于当前应用支持的版本 v{}，已拒绝写入以防损坏，请升级应用",
                    pet_core::CURRENT_CONFIG_VERSION
                )));
                Ok(())
            }
            Some(v @ (1 | 2)) => {
                let bak = path.with_extension(format!("json.v{v}.bak"));
                if !bak.try_exists()? {
                    atomic_replace(&bak, &raw, false)?;
                }
                let v2 = if v == 1 {
                    migrate_v1_to_v2(value)
                } else {
                    value
                };
                let migrated = migrate_v2_to_v3(v2);
                if let Ok(c) = serde_json::from_value::<Config>(migrated.clone()) {
                    if self.validate(&c).is_ok() {
                        atomic(&path, &serde_json::to_vec_pretty(&c)?)?;
                        *self.config.write().unwrap() = c;
                        self.set_warning(None);
                        return Ok(());
                    }
                }
                let salvaged = salvage_config(&migrated);
                if self.validate(&salvaged).is_ok() {
                    *self.config.write().unwrap() = salvaged;
                }
                self.set_warning(Some(
                    "旧版配置部分字段无效，已安全降级默认值（原文件已保留）".into(),
                ));
                Ok(())
            }
            Some(v) if v == u64::from(pet_core::CURRENT_CONFIG_VERSION) => {
                if let Ok(c) = serde_json::from_value::<Config>(value.clone()) {
                    if self.validate(&c).is_ok() {
                        *self.config.write().unwrap() = c;
                        self.set_warning(None);
                        return Ok(());
                    }
                }
                let salvaged = salvage_config(&value);
                if self.validate(&salvaged).is_ok() {
                    *self.config.write().unwrap() = salvaged;
                }
                self.set_warning(Some(
                    "配置存在未知或损坏字段，已降级为安全默认值并保留原文件".into(),
                ));
                Ok(())
            }
            _ => {
                self.set_warning(Some(
                    "配置文件版本缺失或无效，已使用默认值（原文件已保留）".into(),
                ));
                Ok(())
            }
        }
    }
    pub(super) fn change(&self, edit: impl FnOnce(&mut Config)) -> Result<()> {
        self.running()?;
        if self.config_too_new.load(Ordering::Acquire) {
            return Err("配置文件版本高于当前应用，拒绝覆盖，请先升级应用".into());
        }
        let mut state = self.config.write().unwrap();
        let mut next = state.clone();
        edit(&mut next);
        self.validate(&next)?;
        let path = self.root.join("config/app.json");
        if self.warning.load(Ordering::Acquire) {
            fs::copy(&path, path.with_extension(format!("{}.invalid", uid())))?;
        }
        atomic(&path, &serde_json::to_vec_pretty(&next)?)?;
        *state = next;
        self.set_warning(None);
        Ok(())
    }
    pub(super) fn validate(&self, c: &Config) -> Result<()> {
        c.stage.validate()?;
        if c.stage_anchor.as_ref().is_some_and(|a| !a.valid()) {
            return Err("显示器或桌宠位置无效".into());
        }
        let [a, b, d] = c.retention;
        RetentionPolicy::new(a, b, d)?;
        let r = &c.routes;
        if c.config_version != pet_core::CURRENT_CONFIG_VERSION
            || c.policy.volume_dim_percent > 100
            || !(1..=86400).contains(&c.policy.grace_seconds)
            || !budget_valid(r.limits)
            || [&r.fast, &r.strong, &r.fallback]
                .into_iter()
                .flatten()
                .any(|id| !c.providers.contains_key(id))
            || (r.allow_paid_fallback && r.fallback.is_none())
        {
            return Err("配置或路由无效".into());
        }
        for (id, p) in &c.providers {
            if id != &p.id
                || !identifier(id)
                || p.model.trim().is_empty()
                || p.input_usd_per_million < 0.
                || p.output_usd_per_million < 0.
                || !budget_valid(p.limits)
            {
                return Err("模型配置无效".into());
            }
            self.provider(p)?;
        }
        for (id, s) in &c.servers {
            if id != &s.id || !identifier(id) || c.providers.contains_key(id) {
                return Err("服务器标识无效或重复".into());
            }
            self.client(s)?;
        }
        self.validate_voice(&c.voice)?;
        pet_platform::HotkeySpec::parse(&c.shortcuts.spotlight)
            .map_err(|e| format!("快捷对话快捷键无效：{e}"))?;
        let value = serde_json::to_value(c)?;
        let sanitized = Redactor::json_with(&value, &|s| {
            // Local executable paths may include the current account.
            let neutral = s.replace(['\\', '/'], "|");
            if Redactor::default().redact(&neutral) != neutral
                || s.to_lowercase().contains("bearer ")
            {
                String::new()
            } else {
                s.to_owned()
            }
        });
        if sanitized != value {
            return Err("配置中禁止包含凭据".into());
        }
        Ok(())
    }
    pub(super) fn provider(&self, p: &Provider) -> Result<Box<dyn ModelProvider>> {
        use Protocol::*;
        let id = ProviderId::new(&p.id)?;
        let base = &p.endpoint;
        let store = self.secrets.clone();
        if p.protocol != CliCustom && p.custom.is_some() {
            return Err("不支持自定义命令".into());
        }
        Ok(match p.protocol {
            OpenaiCompat => Box::new(OpenAiCompatProvider::new(id, base, store)?),
            Anthropic => Box::new(AnthropicProvider::new(id, base, store)?),
            Gemini => Box::new(GeminiProvider::new(id, base, store)?),
            Ollama => Box::new(OllamaProvider::new(id, base)?),
            CliCustom => {
                let cfg = p.custom.clone().ok_or("缺少 CLI 模板")?;
                arguments(&cfg.args_template)?;
                if cfg.id != id
                    || cfg.binary_path != Path::new(base)
                    || !cfg.binary_path.is_absolute()
                {
                    return Err("CLI 路径或标识无效".into());
                }
                Box::new(CustomCliProvider::new(cfg, self.platform.clone())?)
            }
            kind => {
                if !Path::new(base).is_absolute() {
                    return Err("CLI 需要绝对路径".into());
                }
                Box::new(CustomCliProvider::builtin(
                    match kind {
                        CodexCli => BuiltinCli::Codex,
                        ClaudeCli => BuiltinCli::Claude,
                        _ => BuiltinCli::Gemini,
                    },
                    id,
                    base.into(),
                    self.platform.clone(),
                ))
            }
        })
    }
    pub(super) fn client(&self, s: &Server) -> Result<McpClient<'static>> {
        let gateway = PermissionGateway::owned(self.db.clone());
        let review = Review {
            server_reviewed: s.server_reviewed,
            read_only: s.read_only.iter().cloned().collect(),
            ..Default::default()
        };
        arguments(&s.args)?;
        Ok(match s.transport {
            Transport::Stdio => {
                if s.auth.is_some() || !Path::new(&s.endpoint).is_absolute() {
                    return Err("stdio 需要绝对路径且不得携带凭据".into());
                }
                McpClient::stdio(
                    &s.id,
                    StdioConfig {
                        binary_path: s.endpoint.clone().into(),
                        args: s.args.clone(),
                        env_allowlist: vec![],
                        platform: self.platform.clone(),
                    },
                    review,
                    gateway,
                )?
            }
            Transport::StreamableHttp => {
                if !s.args.is_empty() {
                    return Err("HTTP 服务器不支持命令行参数".into());
                }
                let auth = match s.auth.as_deref() {
                    None => None,
                    Some("bearer") => Some(HttpAuth::Bearer),
                    Some(v)
                        if v.starts_with("x-")
                            && v.bytes().all(|b| {
                                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'
                            }) =>
                    {
                        Some(HttpAuth::Header(v.into()))
                    }
                    _ => return Err("仅支持 bearer 或小写 x- 请求头".into()),
                };
                McpClient::streamable_http(
                    &s.id,
                    &s.endpoint,
                    auth.map(|a| (self.secrets.clone(), a)),
                    review,
                    gateway,
                )?
            }
        })
    }
    pub(super) fn ledger(&self, c: &Config) -> BudgetLedger<'_> {
        let mut ledger = BudgetLedger::new(&*self.db, c.routes.limits);
        for p in c.providers.values() {
            ledger.per_provider.insert(p.id.clone(), p.limits);
        }
        ledger
    }
}
