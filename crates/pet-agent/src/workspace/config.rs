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
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    config_version: u32,
    pub providers: BTreeMap<String, Provider>,
    pub routes: Routes,
    pub policy: Policy,
    pub servers: BTreeMap<String, Server>,
    pub retention: [u16; 3],
    pub voice: VoiceSettings,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            config_version: 1,
            providers: Default::default(),
            routes: Default::default(),
            policy: Default::default(),
            servers: Default::default(),
            retention: [90, 90, 180],
            voice: Default::default(),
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
impl Workspace {
    pub(super) fn current(&self) -> Config {
        self.config.read().unwrap().clone()
    }
    pub(super) fn load(&self) -> Result<()> {
        let path = self.root.join("config/app.json");
        if !path.try_exists()? {
            return self.change(|_| {});
        }
        let raw = fs::read(&path)?;
        if let Ok(c) = serde_json::from_slice::<Config>(&raw) {
            if self.validate(&c).is_ok() {
                *self.config.write().unwrap() = c;
                return Ok(());
            }
        }
        self.warning.store(true, Ordering::Release);
        Ok(())
    }
    pub(super) fn change(&self, edit: impl FnOnce(&mut Config)) -> Result<()> {
        self.running()?;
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
        self.warning.store(false, Ordering::Release);
        Ok(())
    }
    pub(super) fn validate(&self, c: &Config) -> Result<()> {
        let [a, b, d] = c.retention;
        RetentionPolicy::new(a, b, d)?;
        let r = &c.routes;
        if c.config_version != 1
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
