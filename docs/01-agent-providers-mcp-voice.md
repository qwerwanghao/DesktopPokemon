# 01. Agent 执行闭环、多协议模型、MCP 与语音规格

> **v0.5.0 / v0.5.1 架构变更声明（Hermes-Only，8 领域 Crate 已集成）**：自 `v0.5.0` 起，DesktopPokemon 已移除 `pet-providers`、`pet-mcp`、`pet-skills`、`pet-voice` 及 `AgentRuntime` / `LivePlanner` / 自建工具执行闭环；配置版本升至 `v4`（自动备份 `v1`–`v3` `app.json` 并迁移清理旧 `providers`/`routes`/`servers`/`voice` 字段，新增默认关闭的 `hermes` 配置块）。
> - **Hermes Gateway 协议（`crates/pet-hermes`）**：通过只读探针 `hermes --version` / `hermes gateway service-status --json` 检测本机安装；开启后通过 `hermes [-p <profile>] gateway attach --json` 获取单次 WebSocket ticket 与 `hermes-gateway-v1` 子协议（`ticket` 与 `protocols` 均以 `RedactedTicket` 内存零化，严禁落盘或打印），支持 `client.hello` / `client.capabilities` + watermark 断线重放、流式回复、工具进度、服务端审批卡片（`approval`/`clarify`/`sudo`/`secret`）、多智能体档案与 `SOUL.md`/`MEMORY.md`/`USER.md` 安全读写。自 `v0.5.1` 起：
>   - `prompt.submit` 严格校验 canonical `surface` 白名单（默认发送 `surface: None`，彻底避免 `4001 invalid_params`），并附带合法 `attachments: [{ path, mime }]`；
>   - 统一收敛至 Spotlight 常驻 `"Bot Chat"` 会话（`hermes_bot_chat_open` 优先复用 `canonical_session.resolved_id` -> `session.resume` -> `session.create`，并移除独立 `chat` 窗口与临时会话关闭命令）；
>   - 多智能体档案名称解析支持 `ui_meta["hermes-bots"]["title"]`、`"default" -> "默认智能体"` 与安全 `uXXXX` Unicode slug 解码，前端仅显示友好名称；
>   - 新增 `/` 斜杠命令补全与执行（`complete.slash` 与 `slash.exec` + `-32601` 降级 `command.dispatch`）、图片/PDF/音视频/UTF-8 文本附件上传与安全降级（`hermes_attach_bytes`），以及语音 `4015` 自动 `/voice on` 预热（与显式连续语音聊天 `hermes_voice_mode_toggle` 严格解耦）和实时语音设备探测（`hermes_voice_disclosure`）。
> - **反向本地 MCP 桥接（`crates/pet-hermes::mcp_bridge` + `crates/pet-agent::hermes_bridge`）**：`hermes.mcp_bridge_enabled` 默认 `false`；开启且连接后在 `127.0.0.1:0` 启动 Streamable-HTTP MCP 服务端，使用每会话 CSPRNG 256-bit Bearer Token 与严格 `Host`/`Origin` 校验，并通过网关 JSON-RPC `mcp.servers.remove` + `mcp.servers.add` 注册 `desktoppokemon`（关闭或退出时自动注销并停机）。暴露 5 个经 `PermissionGateway` 与 `VerificationGate` 核验的确定性工具：`pet_status`、`list_reminders`、`create_reminder`、`pause_reminders`、`switch_pet`。
> - **`pet-agent` 职责**：保留 `HostServices`、`PetDirector`（全部 v0.4.0 智能提醒）、`AgentPetControlBridge`、`VerificationGate`、`reconcile_on_startup`、`packs`、`release` 与精简版 `Workspace`。下文为历史 V1 设计存档，供追溯核验与恢复语义使用。
>
> **权威范围**：`pet-agent` 11 步执行闭环与核验门禁、`pet-providers` HTTP/SSE 与纯推理 CLI 桥接、多模型路由与零 Token 降级、`pet-mcp` 客户端、`pet-voice` Push-to-Talk 语音管线。  
> **关联文档**：安全/沙箱/预算不变量见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)；SQL 只读/写接口见 [02-sqlite-memory-and-soul.md](./02-sqlite-memory-and-soul.md)；Skills 渐进加载见 [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md)；核验分类在提醒领域的映射见 [03-presence-reminders-permissions.md](./03-presence-reminders-permissions.md)。

---

## 一、完整 Agent Runtime 执行闭环（`crates/pet-agent`）`[V1-Must]`

Agent Runtime 必须是一个可持久化、可取消、可恢复、可审计的确定性状态机。**禁止**在未通过 `VerificationGate` 前向用户或上层状态报告任务成功。

### 1.1 状态机流转图

```mermaid
stateDiagram-v2
    [*] --> Received
    Received --> IdempotencyCheck
    IdempotencyCheck --> Deduplicated: 命中已完成 idempotency_key
    Deduplicated --> [*]
    IdempotencyCheck --> Classifying: 新请求

    Classifying --> ContextRetrieval: 确定性本地指令 / Fast路由 / Strong路由
    ContextRetrieval --> Planning
    Planning --> AwaitingPermission: 存在待审批 L1-OptIn/L2 步骤
    AwaitingPermission --> Cancelled: 用户拒绝 / 审批超时
    AwaitingPermission --> Executing: 用户授权或白名单命中
    Planning --> Executing: 全部步骤已授权或 L0

    Executing --> Verifying: 工具返回结果
    Executing --> RetryWait: 瞬时错误且可重试且未达上限
    RetryWait --> Executing: 退避到期
    Executing --> Degrading: 权限不足/UIPI/配额耗尽（仅向下退化）
    Executing --> Failed: 不可恢复错误 / 超时 / 重试耗尽

    Verifying --> StepSucceeded: VerificationGate 通过
    Verifying --> RetryWait: 核验未过且可安全重试
    Verifying --> Failed: 核验失败 / 无法验证且任务要求强核验
    StepSucceeded --> Executing: 存在下一步
    StepSucceeded --> Completed: 全部步骤已核验

    Degrading --> CompletedWithFallback: 已降级并记录真实核验状态
    Received --> Cancelled: CancellationToken 触发
    Executing --> Cancelled: CancellationToken 触发
    Verifying --> Cancelled: CancellationToken 触发

    Executing --> Interrupted: 进程异常重启
    Verifying --> Interrupted: 进程异常重启
    Interrupted --> Reconciling: 下次启动恢复
    Reconciling --> Executing: 仅限幂等未完成步骤
    Reconciling --> Failed: 非幂等步骤需人工复核

    Completed --> [*]
    CompletedWithFallback --> [*]
    Failed --> [*]
    Cancelled --> [*]
```

### 1.2 11 步闭环细则

1. **意图识别（Intent Classification）**：
   - 优先级 1（0 Token）：本地正则/关键字确定性分类器（如“提醒我 45 分钟后喝水”、“静音”、“暂停提醒”、“我喝过水了”、“切到耿鬼”、“现在音量是多少”）。
   - 优先级 2（`FastBanter` 路由）：自然语言模糊表达或闲聊分流。
   - 优先级 3（`StrongPlanner` 路由）：复杂多步系统指令、跨表 SQL 历史回忆或带条件自动化规则。
2. **记忆与上下文检索（Context & Memory Retrieval）**：
   - 加载当前出战宠物 `soul.md`（已校验哈希的热重载快照）。
   - 注入精简版动态关系账本（来自 `pet_state` 与当前心情摘要）。
   - 检索相关长期记忆（结构化过滤 + FTS5 检索 Top-K，排除 `local_only` 除非当前路由为本地 Ollama/确定性执行；敏感字段经脱敏器清洗）。
   - 注入已启用 `SKILL.md` 的阶段 1 轻量索引（仅 metadata）；命中触发词时按需加载阶段 2 正文（见 [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md)）。
   - 注入受限只读 SQL Schema 摘要（仅当路由为 `StrongPlanner` 且意图涉及历史任务细节时）。
3. **计划生成（Plan Generation）**：
   - 输出强类型 `TaskPlan` JSON：包含目标摘要、步骤数组（`step_id`、`tool_id`、`args`、`depends_on`、`idempotency_key`、`side_effect_class`、`verification_spec`、`max_retries`、`timeout_ms`）。
   - 对 Schema 不合法或引用未知工具的计划最多允许 1 次结构修正重试，否则进入 `Failed`。
4. **权限检查（Permission Check）**：
   - 每一步工具调用前**必须**调用 `PermissionGateway::evaluate(...)`。
   - 涉及 `L2` 审批时，挂起任务状态为 `AwaitingPermission`（持久化至 SQLite，支持超时自动取消），推送审批卡片至 `spotlight`/`dashboard`。
   - 若权限被拒或受 UIPI 限制，严禁自动重试或升级至更强干预。
5. **工具执行（Tool Execution）**：
   - 通过统一 `ToolRegistry` 调度：内置系统工具、强类型记忆写工具、只读 SQL 沙箱工具 `memory_sql_query`、MCP 工具（`mcp.<server>.<tool>`）、Skill 引用工具。
   - 每次调用前置写入 `tool_calls`（`status = 'running'`），执行后回填原始摘要、耗时、退出码/错误类型与脱敏输出。
6. **结果验证门禁（Result Verification Gate — 强制）**：
   - 每步工具必须声明 `VerificationSpec`（例如：音量设置后回读系统音量误差 `<= 2%`；创建规则后回查 SQLite 行存在且字段匹配；启动应用后检查进程 PID 存活或系统返回成功句柄；喝水确认检查用户显式点击事件；只读查询校验返回行数与无截断错误标记）。
   - 统一盖章 `VerificationResult { passed, class: VerificationClass, evidence_summary }`。
   - **铁律**：当工具返回 `ok` 但后置状态核验失败时，该步骤必须判定为失败或 `unverifiable`，Agent 回答文本必须如实反映该状态（例如“我尝试调整音量，但系统回读值未变化，暂无法确认已生效”）。
7. **有限重试（Bounded Retry）**：
   - 仅允许对标记为 `Transient`（网络抖动、超时、SQLite `SQLITE_BUSY`、临时连接断开）且幂等安全的错误重试。
   - 默认参数：工具步 `max_retries = 2`（指数退避 `250ms` -> `1000ms` + 抖动），HTTP LLM `max_retries = 2`；单任务总步骤调用上限 `max_steps = 12`，防死循环。
   - **禁止**重试：权限拒绝、`PrivilegeInsufficientUipi`、预算超限、参数校验错误、非幂等副作用结果未知的操作。
8. **任务取消与硬超时（Cancellation & Timeouts）**：
   - 默认超时 budget：只读 SQL `<= 500ms`、普通内置工具 `<= 5s`、MCP 单次调用 `<= 15s`、HTTP LLM `<= 30s`（流式首包 `<= 15s`）、CLI 纯推理 `<= 60s`、整条交互 `TaskRun` `<= 120s`。
   - `CancellationToken` 触发后，立即终止 HTTP 请求、关闭 MCP 请求并向 CLI 子进程 Job Object 发送终止信号。
9. **检查点、持久化与重启恢复（Persistence & Crash Recovery）**：
   - 每次状态转换同步写入 `tasks` / `task_runs` / `tool_calls`。
   - 应用启动时扫描所有 `status IN ('running', 'verifying', 'awaiting_permission')` 的历史 `task_runs`：
     - 首先检查并恢复未还原的 `intervention_snapshots`（音量/窗口遮罩）。
     - 标记未完成运行为 `interrupted`；若某未完成步骤标记为 `idempotent = true` 且仍在有效时间窗口内（如提醒规则落库），允许安全续跑或重验证；其余非幂等步骤（如发通知、执行脚本）一律转为 `failed(reason='process_restarted')`，并在通知栏提示用户复核，绝不盲目重复执行。
10. **幂等性与并发控制（Idempotency & Concurrency）**：
    - `tasks.idempotency_key`（UNIQUE）与 `tool_calls.idempotency_key`（UNIQUE）保障重复提交或重试时不产生双倍规则、双倍记账或双倍通知。
    - 细粒度资源互斥锁（`tokio::sync::Mutex`）：`resource:audio`、`resource:overlay`、`resource:window_focus`、`resource:pet_action`、`resource:sqlite_writer`。
    - 交互对话通道默认串行（单活跃交互回合 + 队列上限 4，新指令可选打断旧回复）；后台定时规则调度并行运行，不阻塞用户输入，仅在争用 `overlay`/`audio` 时遵循优先级（Emergency > Active Reminder > Direct Chat > Autonomous Behavior）。
11. **完整审计（Audit Trail）**：
    - 全部执行记录、审批结果、降级事件、核验分类、Token/费用消耗均持久化至 `task_runs`、`tool_calls`、`audit_events`、`provider_usage_ledger`，敏感信息在落盘前经过 `Redactor`。

### 1.3 核心 Rust 接口契约

```rust
// crates/pet-agent/src/contracts.rs
use async_trait::async_trait;
use pet_core::{AppError, IdempotencyKey, RiskLevel, VerificationClass};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    async fn execute(&self, args: Value, cancel: CancellationToken) -> Result<ToolExecutionResult, AppError>;
    async fn verify(&self, args: &Value, result: &ToolExecutionResult, spec: &VerificationSpec) -> Result<VerificationResult, AppError>;
}
```

---

## 二、多协议 Model Provider（`crates/pet-providers`）`[V1-Must]`

### 2.1 统一 `ModelProvider` Trait 与计费元信息

```rust
// crates/pet-providers/src/traits.rs
use async_trait::async_trait;
use pet_core::{AppError, BillingSource, ProviderId};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    NoneLocal,        // Ollama 等无认证本地模型
    ApiKeyDpapi,      // API Key 存 Windows Credential Manager
    LocalCliSession,  // 复用本机已登录 CLI 会话（应用本身不接触订阅令牌）
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub supports_streaming: bool,
    pub supports_tool_calling: bool,
    pub supports_json_mode: bool,
    pub supports_vision: bool,
    pub max_context_tokens: u32,
    pub pure_inference_only: bool, // CLI 桥接器强制为 true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderDescriptor {
    pub id: ProviderId,
    pub display_name: String,
    pub protocol: String, // "openai_compat" | "anthropic" | "gemini" | "ollama" | "cli_codex" | "cli_claude" | "cli_gemini" | "cli_custom"
    pub auth_mode: AuthMode,
    pub billing_source: BillingSource, // ApiPayAsYouGo | SubscriptionCli | LocalFree
    pub subscription_scope_note: String,
    pub tos_compliance_note: String,
    pub capabilities: ProviderCapabilities,
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn descriptor(&self) -> &ProviderDescriptor;
    async fn health_check(&self, cancel: CancellationToken) -> Result<(), AppError>;
    async fn complete(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
    ) -> Result<ChatResponse, AppError>;
    async fn stream(
        &self,
        req: ChatRequest,
        cancel: CancellationToken,
        on_delta: Box<dyn FnMut(StreamDelta) + Send>,
    ) -> Result<ChatResponse, AppError>;
}
```

### 2.2 直接 HTTP/SSE 协议适配器（`[V1-Must]`）

| 协议标识 | 目标接口 | 关键兼容点 |
| :--- | :--- | :--- |
| `openai_compat` | `POST {base_url}/chat/completions`（可选 `/responses`） | 兼容 OpenAI、DeepSeek、Azure OpenAI 网关、OneAPI/NewAPI、vLLM；支持 SSE 流式与 Tool Calls |
| `anthropic` | `POST {base_url}/v1/messages` | `x-api-key` + `anthropic-version`、`system` 独立字段、Tool Use block 映射 |
| `gemini` | `POST {base_url}/v1beta/models/{model}:generateContent` / `:streamGenerateContent` | `contents`/`parts`/`functionDeclarations` 转换 |
| `ollama` | `POST {base_url}/api/chat` | 默认 `http://127.0.0.1:11434`，零费用本地模型，允许处理 `local_only` 隐私记忆 |

> **安全规则**：所有远程 Provider URL 默认校验为 `https://`（仅允许 `localhost` / `127.0.0.1` 使用 `http://` 用于本地 Ollama/代理，UI 显式提示风险）。API Key 一律运行时从 DPAPI 读取，禁止缓存至磁盘或日志。

### 2.3 本机 AI 订阅 CLI 纯推理桥接（`[V1-Must]`）

> 安全隔离细则、禁用工具参数与环境变量白名单见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md#二cli-mcp-skills-与模型路由安全边界)。

1. **内置优先适配器**：
   - **Codex CLI**（`cli_codex`）：通过非交互子进程参数调用本机已登录 `codex`，强制只读/禁用 shell 与写入权限、空沙箱目录、解析 JSONL/最终 JSON 输出。
   - **Claude Code CLI**（`cli_claude`）：通过非交互 `-p` 模式 + JSON 输出，禁用全部内置执行工具（`--disallowedTools` / `--tools ""` 按实际安装版本探测校验）。
   - **Gemini CLI**（`cli_gemini`）：非交互单轮提示 + 禁用文件/shell 执行扩展，解析 JSON 输出。
   - **兼容性探测**：每个 CLI 适配器在启用与健康检查时必须执行 `<bin> --version` 与参数能力探测；**禁止**猜测或硬编码未验证的 CLI flags，遇到版本不兼容时明确报错并提示用户更新或改用自定义模板。
2. **自定义 CLI Adapter 模板（`cli_custom`）**：
   允许用户在 `providers.toml` 或 Dashboard 中配置任意新订阅 CLI，配置 Schema：

   ```toml
   [[providers]]
   id = "custom-my-cli"
   protocol = "cli_custom"
   display_name = "我的自定义订阅 CLI"
   billing_source = "subscription_cli"
   binary_path = "C:\\Tools\\my-ai.exe"
   args_template = ["ask", "--json", "--no-tools", "--prompt-stdin"]
   input_mode = "stdin_text"          # "stdin_text" | "stdin_json" | "arg_placeholder"
   output_mode = "json_path"          # "stdout_text" | "json_path" | "jsonl_last_event"
   output_text_path = "$.response.text"
   output_usage_tokens_path = "$.usage.total_tokens"
   timeout_ms = 60000
   max_stdout_bytes = 262144
   max_stderr_bytes = 65536
   env_allowlist = ["PATH", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"]
   pure_inference_verified = false    # 用户需勾选确认该模板不会触发原生文件/命令执行
   ```

3. **协议桥接限制声明**：CLI 纯推理模式输出文本与结构化 JSON 计划（Tool Calling 由我们自身的 Rust `ToolRegistry` + `PermissionGateway` 执行，CLI 本身不持有任何工具执行权），严禁将其描述为“CLI 直接拥有系统权限”。

---

## 三、多模型路由、零 Token 心跳与降级策略 `[V1-Must]`

| 路由等级（`RouteTier`） | 典型任务 | 默认选择策略 | 失败/超预算降级 |
| :--- | :--- | :--- | :--- |
| `LocalDeterministic` | 定时提醒触发、在席检测、自主行为、喝水点击确认、正则命中指令 | 0 LLM 调用（纯 Rust） | 不受网络与预算影响 |
| `FastBanter` | 个性化吐槽润色、简短闲聊、模糊意图初筛 | 本地 Ollama 或用户指定轻量模型/CLI | 退化为 `soul.md` 本地离线台词库（随机不重复池） |
| `StrongPlanner` | 多步系统指令、跨表只读 SQL 生成、复杂记忆归纳 | 用户指定强模型或主力订阅 CLI | 提示用户失败原因与预算状态；**严禁自动切付费 API** |

**铁律（`allow_paid_fallback = false`）**：
- 若当前主路由为 `LocalFree` 或 `SubscriptionCli`，即使配置了 `ApiPayAsYouGo` 的备用 Key，**除非**用户在设置中显式开启 `allow_paid_fallback = true` 并确认风险告警，否则路由层在主 Provider 失败、限流或超额度时必须直接退化为本地离线台词并发送额度/故障告警，绝不静默产生按量计费。

---

## 四、MCP Client（`crates/pet-mcp`）`[V1-Must]`

1. **传输协议**：
   - `stdio`：通过 `PlatformAdapter`（Windows Job Object）托管子进程，支持启动/停止/崩溃退避重连（`1s` -> `2s` -> `5s` -> `15s` -> 熔断）。
   - `streamable_http`（含 SSE 响应兼容）：`reqwest` 异步长连接 + 指数退避 + 可选 DPAPI 注入认证头。
2. **工具命名与校验**：
   - 命名空间强制为 `mcp.<server_id>.<tool_name>`（禁止覆盖内置工具 ID）。
   - 启动同步时拉取 `tools/list`，缓存 JSON Schema；执行前严格校验参数。
   - **默认风险定级**：未知或未明确标注 `readOnlyHint: true` 的 MCP 工具一律归为 `L2`（需用户实时确认或显式规则授权）；即便标为 `readOnlyHint: true`，首次接入新 Server 时仍需用户审阅启用，**严禁绕过 `PermissionGateway`**。
3. **资源限制**：单次响应体上限 `512 KB`，默认超时 `15s`，超长文本自动截断并附带 `truncated: true` 标记。

---

## 五、Push-to-Talk 语音管线（`crates/pet-voice`）

1. **隐私优先触发机制（`[V1-Must]`）**：
   - **严禁**常驻打开麦克风或本地监听唤醒词。
   - 默认通过可配置全局热键 **Push-to-Talk（按住说话，松开结束）**（如 `Ctrl+Shift+Space`）打开音频采集流（`cpal`，单声道 16 kHz PCM/WAV），松键立即释放麦克风句柄；最长单次录音硬上限 `30s`（防卡键）。
2. **TTS（语音播报）**：
   - `TtsProvider` Trait：
     - **Windows 原生 SAPI / WinRT SpeechSynthesizer** `[V1-Must]`：离线零费用保底，支持语速/音调/音量与宠物差异化配置，可被紧急热键立即中断。
     - **外接 HTTP TTS（OpenAI `/v1/audio/speech` / Edge / 自定义 API）** `[V1-Optional]`：需显式配置且受隐私传输告知与预算控制。
3. **ASR（语音转文字）**：
   - `AsrProvider` Trait：
     - **Whisper 兼容 HTTP API**（`POST {base_url}/audio/transcriptions`）`[V1-Must]`：将 PTT 临时内存 WAV 上传（**不落盘**，识别完成即清零内存缓冲；受预算与 `allow_paid_fallback` 约束）。
     - **本地离线 `whisper.cpp`** `[Future]`：预留 Trait 与配置枚举，不打包模型权重；未编译启用时 UI 显式显示 `Not Configured`。
