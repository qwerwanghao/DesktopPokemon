use crate::traits::*;
use async_trait::async_trait;
use pet_core::{BillingSource, ProviderId};
use pet_platform::{sandbox_dir, PlatformAdapter, PlatformError, SandboxedProcessSpec, SAFE_ENV};
use pet_security::{CliIsolationPolicy, Redactor};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use ProviderError::*;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum InputMode {
    StdinText,
    StdinJson,
    ArgPlaceholder,
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    StdoutText,
    JsonPath,
    JsonlLastEvent,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct CliConfig {
    pub id: ProviderId,
    pub protocol: String,
    pub display_name: String,
    pub billing_source: BillingSource,
    pub binary_path: PathBuf,
    /// ArgPlaceholder replaces exactly one standalone {prompt} argument.
    pub args_template: Vec<String>,
    pub input_mode: InputMode,
    pub output_mode: OutputMode,
    pub output_text_path: Option<String>,
    pub output_usage_tokens_path: Option<String>,
    pub timeout_ms: u64,
    pub max_stdout_bytes: usize,
    pub max_stderr_bytes: usize,
    pub env_allowlist: Vec<String>,
    #[serde(default)]
    pub pure_inference_verified: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum BuiltinCli {
    Codex,
    Claude,
    Gemini,
}
pub struct CustomCliProvider {
    config: CliConfig,
    descriptor: ProviderDescriptor,
    platform: Arc<dyn PlatformAdapter>,
    builtin: Option<BuiltinCli>,
}
impl CustomCliProvider {
    pub fn new(
        config: CliConfig,
        platform: Arc<dyn PlatformAdapter>,
    ) -> Result<Self, ProviderError> {
        if config.protocol != "cli_custom"
            || config.billing_source != BillingSource::SubscriptionCli
        {
            return Err(Configuration);
        }
        Ok(Self::build(config, platform, None))
    }

    /// The no-tools profiles are conditional on the executable advertising
    /// those exact switches. A read-only filesystem alone is insufficient.
    pub fn builtin(
        kind: BuiltinCli,
        id: ProviderId,
        binary_path: PathBuf,
        platform: Arc<dyn PlatformAdapter>,
    ) -> Self {
        let (protocol, name, args, path) = match kind {
            BuiltinCli::Codex => (
                "cli_codex",
                "Codex CLI",
                vec![
                    "exec",
                    "--ignore-user-config",
                    "--no-tools",
                    "--sandbox",
                    "read-only",
                    "--ephemeral",
                    "--skip-git-repo-check",
                    "--json",
                    "-",
                ],
                "$.item.text",
            ),
            BuiltinCli::Claude => (
                "cli_claude",
                "Claude Code",
                vec![
                    "-p",
                    "--restricted",
                    "--strict-mcp-config",
                    "--tools",
                    "",
                    "--disallowedTools",
                    "mcp__*",
                    "--output-format",
                    "json",
                ],
                "$.result",
            ),
            BuiltinCli::Gemini => (
                "cli_gemini",
                "Gemini CLI",
                vec![
                    "--no-tools",
                    "--extensions",
                    "none",
                    "--output-format",
                    "json",
                    "--prompt",
                    "Respond only to the input on stdin.",
                ],
                "$.response",
            ),
        };
        Self::build(
            CliConfig {
                id,
                protocol: protocol.into(),
                display_name: name.into(),
                billing_source: BillingSource::SubscriptionCli,
                binary_path,
                args_template: args.into_iter().map(String::from).collect(),
                input_mode: InputMode::StdinText,
                output_mode: if kind == BuiltinCli::Codex {
                    OutputMode::JsonlLastEvent
                } else {
                    OutputMode::JsonPath
                },
                output_text_path: Some(path.into()),
                output_usage_tokens_path: None,
                timeout_ms: 60000,
                max_stdout_bytes: 262144,
                max_stderr_bytes: 65536,
                env_allowlist: SAFE_ENV.map(String::from).to_vec(),
                pure_inference_verified: true,
            },
            platform,
            Some(kind),
        )
    }
    fn build(
        config: CliConfig,
        platform: Arc<dyn PlatformAdapter>,
        builtin: Option<BuiltinCli>,
    ) -> Self {
        let descriptor = ProviderDescriptor {
            id: config.id.clone(),
            display_name: config.display_name.clone(),
            protocol: config.protocol.clone(),
            auth_mode: AuthMode::LocalCliSession,
            billing_source: BillingSource::SubscriptionCli,
            subscription_scope_note: "使用本机 CLI 订阅，不提取或转售凭证。请遵守服务条款和限额。"
                .into(),
            tos_compliance_note: "仅纯推理。工具由 Rust ToolRegistry 与 PermissionGateway 管理。"
                .into(),
            capabilities: ProviderCapabilities {
                supports_streaming: false,
                supports_tool_calling: false,
                supports_json_mode: false,
                supports_vision: false,
                max_context_tokens: 0,
                pure_inference_only: true,
            },
        };
        Self {
            config,
            descriptor,
            platform,
            builtin,
        }
    }

    async fn run(
        &self,
        args: Vec<String>,
        stdin: Option<Vec<u8>>,
        cancel: &CancellationToken,
    ) -> Result<String, ProviderError> {
        let c = &self.config;
        let dir = sandbox_dir().map_err(|_| Configuration)?;
        let keys: Vec<_> = c.env_allowlist.iter().map(String::as_str).collect();
        let timeout = Duration::from_millis(c.timeout_ms);
        // Probes are fixed metadata commands with no prompt. Inference is
        // reachable only after the executable and template pass probe().
        CliIsolationPolicy {
            pure_inference_only: c.pure_inference_verified,
            native_tools_disabled: matches!(args.as_slice(),[flag] if flag=="--help" || flag=="--version")
                || matches!(args.as_slice(),[command,flag] if command=="exec" && flag=="--help")
                || disables_tools(&args),
            kill_tree_on_close: true,
            sandbox_cwd: dir.path(),
            env_cleared: true,
            env_keys: &keys,
            timeout,
            stdout_limit: c.max_stdout_bytes,
            stderr_limit: c.max_stderr_bytes,
        }
        .validate()
        .map_err(|_| Configuration)?;
        let mut spec = SandboxedProcessSpec::new(&c.binary_path, args);
        spec.stdin = stdin;
        spec.env_allowlist = Some(c.env_allowlist.clone());
        spec.working_dir = Some(dir.path().into());
        spec.timeout = timeout;
        spec.stdout_limit = c.max_stdout_bytes;
        spec.stderr_limit = c.max_stderr_bytes;
        let out = self
            .platform
            .run_sandboxed_command(spec, cancel.clone())
            .await
            .map_err(|err| match err {
                PlatformError::OsFailure(s) if s == "cancelled" => Cancelled,
                PlatformError::OsFailure(s) if s == "timeout" => Timeout,
                PlatformError::OsFailure(s) if s.ends_with("limit exceeded") => OutputLimit,
                _ => Cli,
            })?;
        if out.exit_code != Some(0) {
            return Err(Cli);
        }
        String::from_utf8(out.stdout).map_err(|_| Protocol)
    }
    async fn probe(&self, cancel: &CancellationToken) -> Result<(), ProviderError> {
        let c = &self.config;
        if !c.pure_inference_verified {
            return Err(Unverified);
        }
        let args = &c.args_template;
        if !c.binary_path.is_absolute()
            || args.iter().filter(|arg| *arg == "{prompt}").count()
                != usize::from(c.input_mode == InputMode::ArgPlaceholder)
            || (c.output_mode != OutputMode::StdoutText && c.output_text_path.is_none())
            || args.iter().any(|a| a.contains('\0'))
        {
            return Err(Configuration);
        }
        let probe_error = |e| {
            if matches!(e, Cli | Protocol) {
                IncompatibleVersion
            } else {
                e
            }
        };
        let version = self
            .run(vec!["--version".into()], None, cancel)
            .await
            .map_err(probe_error)?;
        let mut help = self
            .run(vec!["--help".into()], None, cancel)
            .await
            .map_err(probe_error)?;
        if !version.split_whitespace().any(|word| {
            let mut parts = word.trim_start_matches('v').split(['.', '-', '+']);
            (0..2).all(|_| parts.next().is_some_and(|v| v.parse::<u32>().is_ok()))
        }) {
            return Err(IncompatibleVersion);
        }
        if self.builtin == Some(BuiltinCli::Codex) {
            if !help.split_whitespace().any(|s| s == "exec") {
                return Err(IncompatibleVersion);
            }
            help = self
                .run(vec!["exec".into(), "--help".into()], None, cancel)
                .await
                .map_err(probe_error)?;
        }
        // Ignore prose mentioning retired flags. Only option declarations
        // and explicit usage lines can establish a capability.
        let flags: Vec<_> = help
            .lines()
            .map(str::trim_start)
            .filter(|line| {
                line.starts_with('-') || line.starts_with("Usage:") || line.starts_with("Options:")
            })
            .flat_map(|line| line.split(|c: char| c.is_whitespace() || ",[]=<>|".contains(c)))
            .collect();
        if !disables_tools(args)
            || (self.builtin.is_some() && !flags.contains(&"--model"))
            || args.iter().any(|s| {
                let flag = s.split('=').next().unwrap_or_default();
                (flag.starts_with('-') && flag != "-" && !flags.contains(&flag))
                    || matches!(
                        flag,
                        "--" | "--yolo"
                            | "-y"
                            | "--approval-mode"
                            | "--permission-mode"
                            | "--dangerously-bypass-hook-trust"
                            | "--approve-for-me"
                            | "--allowed-tools"
                            | "--allow-tools"
                            | "--allow-all"
                            | "--enable"
                            | "--enable-tools"
                            | "--allowedTools"
                            | "--auto-approve"
                            | "--dangerously-skip-permissions"
                            | "--dangerously-bypass-approvals-and-sandbox"
                            | "--mcp-config"
                            | "--plugin-dir"
                    )
                    || matches!(flag, "--tools" | "--no-tools") && s != flag
            })
        {
            return Err(IncompatibleVersion);
        }
        Ok(())
    }

    async fn infer(
        &self,
        req: ChatRequest,
        cancel: &CancellationToken,
    ) -> Result<ChatResponse, ProviderError> {
        req.validate(false)?;
        self.probe(cancel).await?;
        let config = &self.config;
        let clean = Redactor::default().redact_json(&serde_json::json!(req));
        let prompt = if config.input_mode == InputMode::StdinJson {
            clean.to_string()
        } else if req.tools.is_empty()
            && req.messages.len() == 1
            && req.messages[0].role == MessageRole::User
        {
            clean["messages"][0]["content"]
                .as_str()
                .ok_or(Configuration)?
                .to_owned()
        } else {
            format!("Return text or a JSON plan only. Do not execute tools.\n{clean}")
        };
        let mut args = config.args_template.clone();
        if self.builtin.is_some() {
            if req.model.starts_with('-') || req.model.chars().any(char::is_control) {
                return Err(Configuration);
            }
            let pos = usize::from(self.builtin == Some(BuiltinCli::Codex));
            args.splice(pos..pos, ["--model".into(), req.model.clone()]);
        }
        let stdin = if config.input_mode == InputMode::ArgPlaceholder {
            if prompt.trim_start().starts_with('-') {
                return Err(Configuration);
            }
            *args
                .iter_mut()
                .find(|s| *s == "{prompt}")
                .ok_or(Configuration)? = prompt;
            None
        } else {
            Some(prompt.into_bytes())
        };
        let raw = self.run(args, stdin, cancel).await?;
        self.parse(&raw)
    }

    fn parse(&self, raw: &str) -> Result<ChatResponse, ProviderError> {
        let c = &self.config;
        let mut result = ChatResponse::default();
        if c.output_mode == OutputMode::StdoutText {
            result.text = raw.trim().into();
        } else {
            let events = if c.output_mode == OutputMode::JsonlLastEvent {
                raw.lines()
                    .filter(|l| !l.trim().is_empty())
                    .collect::<Vec<_>>()
            } else {
                vec![raw]
            };
            for line in events {
                let v: Value = serde_json::from_str(line).map_err(|_| Protocol)?;
                if v["is_error"] == true || !v["error"].is_null() || v["type"] == "turn.failed" {
                    return Err(Cli);
                }
                if let Some(text) = lookup(&v, c.output_text_path.as_deref().ok_or(Configuration)?)
                    .and_then(Value::as_str)
                {
                    result.text = text.into();
                }
                if let Some(n) = c
                    .output_usage_tokens_path
                    .as_deref()
                    .and_then(|p| lookup(&v, p))
                    .and_then(Value::as_u64)
                {
                    result.usage = Some(TokenUsage {
                        input_tokens: n,
                        output_tokens: 0,
                    });
                } else if let (Some(input_tokens), Some(output_tokens)) = (
                    v["usage"]["input_tokens"].as_u64(),
                    v["usage"]["output_tokens"].as_u64(),
                ) {
                    result.usage = Some(TokenUsage {
                        input_tokens,
                        output_tokens,
                    });
                }
            }
        }
        if result.text.trim().is_empty() {
            return Err(Protocol);
        }
        Ok(result)
    }
}
fn disables_tools(args: &[String]) -> bool {
    let mut disabled = false;
    for (i, arg) in args.iter().enumerate() {
        match arg.as_str() {
            "--no-tools" => disabled = true,
            "--tools" if args.get(i + 1).is_some_and(String::is_empty) => disabled = true,
            "--tools" | "--" => return false,
            _ => {}
        }
    }
    disabled
}
fn lookup<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.strip_prefix("$.")?.split('.').try_fold(v, |v, k| {
        if v.is_array() {
            v.get(k.parse::<usize>().ok()?)
        } else {
            v.get(k)
        }
    })
}
#[async_trait]
impl ModelProvider for CustomCliProvider {
    fn descriptor(&self) -> &ProviderDescriptor {
        &self.descriptor
    }
    async fn health_check(&self, cancel: CancellationToken) -> Result<(), ProviderError> {
        tokio::time::timeout(
            Duration::from_millis(self.config.timeout_ms),
            self.probe(&cancel),
        )
        .await
        .map_err(|_| Timeout)?
    }
    async fn complete(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<ChatResponse, ProviderError> {
        tokio::time::timeout(
            Duration::from_millis(self.config.timeout_ms),
            self.infer(req, &cancel),
        )
        .await
        .map_err(|_| Timeout)?
    }
    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
        mut sink: DeltaSink,
    ) -> Result<ChatResponse, ProviderError> {
        let response = self.complete(req, cancel).await?;
        sink(StreamDelta::Text(response.text.clone()));
        Ok(response)
    }
}
