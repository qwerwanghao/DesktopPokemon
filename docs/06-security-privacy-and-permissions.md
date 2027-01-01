# 06. 安全边界、统一权限网关与隐私数据治理规格

> **v0.5.0 架构变更声明**：自 `v0.5.0` 起，`pet-security` 已精简并移除自建模型预算账本（`budget.rs`）、自建 CLI 隔离策略（`isolation.rs`）与自建 API Key DPAPI 存储封装（`secrets.rs`），保留 `PermissionGateway`（提醒干预模式、锁屏独立 Opt-In、UIPI 降级与显式拒绝）、`Redactor`（全路径/诊断包脱敏）与隐私保留/清除策略。卸载与恢复出厂仍通过 `pet_platform::SecretBackend` 清理遗留 `DesktopPokemon/*` DPAPI 凭据条目。Hermes 接入默认关闭（`hermes.enabled = false`），关闭时零子进程、零 WebSocket 连接、零本地 MCP 监听；`pet_profiles` 严格限制为首字符字母数字的 `[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}`。`pet-hermes` 强制明文 `ws://` 仅限回环地址，使用 `RedactedTicket` / `RedactedSecret`（`ZeroizeOnDrop`、禁序列化、`Debug`/`Display` 固定 `[REDACTED]`）保护 `attach --json` 返回的 `ticket` 与 `protocols`、`sudo`/`secret` 临时答复与 MCP Bearer Token，严禁落盘或输出到日志；`SOUL.md`/`MEMORY.md`/`USER.md` 读写严格限制于 `profiles.list` 规范目录并拒绝任意路径穿越或符号链接；反向本地 MCP 桥接默认关闭（`mcp_bridge_enabled = false`），开启时仅绑定 `127.0.0.1:0`，强制常时间 Bearer 鉴权、fail-closed `Host`/`Origin` 校验、10s 读超时，且全部 5 个工具经 `PermissionGateway`、`VerificationGate` 与审计日志落地。
>
> **权威范围**：`PermissionGateway` 与 L0/L1/L1-OptIn/L2 风险分级、权限不自动升级不变量、CLI/MCP/Skills/路由安全边界、DPAPI 凭据管理、预算与速率限制、隐私数据分类与脱敏/保留/导出/清除治理。  
> **关联文档**：Agent 调用流见 [01-agent-providers-mcp-voice.md](./01-agent-providers-mcp-voice.md)；SQLite 只读 Authorizer 见 [02-sqlite-memory-and-soul.md](./02-sqlite-memory-and-soul.md)；干预模式与 UIPI 场景见 [03-presence-reminders-permissions.md](./03-presence-reminders-permissions.md)。

---

## 一、统一权限网关（`crates/pet-security::PermissionGateway`）`[V1-Must]`

### 1.1 零旁路原则

内置工具、Win32 系统控制、SQL 工具、MCP 外部工具以及 `SKILL.md` 声明的工具调用，**100% 必须**经过唯一入口 `PermissionGateway::evaluate(req)`；禁止任何模块直接执行系统副作用。

### 1.2 四级风险分类矩阵

| 风险等级 | 定义与典型工具 | 默认决策 | 可否配置白名单 |
| :--- | :--- | :--- | :--- |
| **`L0`** | 只读查询与安全表达：3D 动作/表情、气泡、本地 SFX、读取在席状态、读取规则、强类型记忆搜索、只读 SQL 沙箱查询（`memory_sql_query`） | 自动放行（`allowed`） | 无需 |
| **`L1`** | 可逆桌面干预与常规操作：全屏点击穿透 VFX、可跳过护眼/休息遮罩、调整/恢复音量、媒体暂停、最小化非管理员窗口、启动白名单应用、TTS 播报 | 随当前干预模式 + 专注模式自动降级控制；修改系统前强制拍照 `intervention_snapshots` | 按模式策略管控 |
| **`L1-OptIn`** | 高影响系统干预：`system.lock_screen`（触发 Windows 锁屏） | **默认永久关闭（`denied`）**；需用户在设置页完成**独立显式授权**（弹窗说明锁屏影响与紧急解除方式）且当前处于允许模式时才放行 | 仅限独立 Opt-In 开关（可随时一键撤回） |
| **`L2`** | 高危通用桌面自动化与未知外部副作用：文件写入/移动/删除、终止进程、执行 Shell/PowerShell 脚本、未知或写操作 MCP 工具、非白名单应用启动、Skill 请求的 L2 工具 | **默认强制弹窗人工审批**（显示准确工具 ID、完整参数、影响路径/命令摘要、来源 `agent`/`skill`/`mcp` 与单次风险说明） | 支持用户显式创建**窄范围规则白名单**（如精确可执行文件或特定工作目录前缀，写入 `permission_grants`，可设有效期与一键撤销） |

### 1.3 权限不足禁止自动升级不变量（Formal Table）

| 触发失败场景 | 允许的响应（仅向下退化或停止） | **严禁**的行为 |
| :--- | :--- | :--- |
| `minimize_foreground_window` 返回 `PrivilegeInsufficientUipi` | 向下退化至已授权的 `R2`（点击穿透 VFX）或 `R1`（气泡 + Toast），并记录 `downgraded` | 自动升级为阻塞遮罩或锁屏 |
| `system.lock_screen` 未开启 `L1-OptIn` | 封顶在当前模式已授权的较低阶梯（如 `R3` 可跳过遮罩或 `R1` Toast），提示未开启锁屏授权 | 自行申请 UAC 或强行弹出不可关闭黑屏 |
| `L2` 工具审批被用户拒绝或超时 | 终止该步骤并记录 `denied`，诚实回复未执行 | 换用另一个未授权工具或 CLI 绕过执行 |
| `SKILL.md` 声明需要 `L2` 但信任状态为 `untrusted` | 拦截并引导用户先完成技能审核与权限授权 | 借用其他已信任技能身份越权调用 |

---

## 二、CLI、MCP、Skills 与模型路由安全边界 `[V1-Must]`

### 2.1 纯推理模式 vs 自主执行模式（严格区分）

- **纯推理模式（Pure Inference — V1 所有 CLI 适配器强制默认）**：
  - 本机 CLI（Codex / Claude Code / Gemini / 自定义）仅作为“无手无脚的文本/JSON 思考引擎”。
  - **强隔离配置清单**：
    1. **禁用原生工具**：启动参数强制关闭文件读写、Shell 执行、MCP/插件自启与自动批准选项（如按各 CLI 安装版本实测校验的只读/无工具 flags，**启动前健康检查核验**，版本不明时拒绝启用）。
    2. **空沙箱工作目录**：`cwd` 固定为 `%LOCALAPPDATA%\DesktopPokemon\sandbox\cli-empty\`，每次调用前校验为空目录（防止 CLI 读取仓库 `.git`、敏感源码或用户文档）。
    3. **环境变量白名单**：使用 `env_clear()` 后仅注入运行与认证所必需的最小集合（`PATH`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, `TMP`, `SystemRoot`, `PATHEXT`, 以及显式配置的 CLI 认证路径变量）；严禁透传应用自身的任何 API Key 或数据库路径。
    4. **Windows Job Object 托管**：进程创建即加入 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object，确保取消/超时/崩溃时连带清理全部子孙进程。
    5. **输入输出与超时上限**：单次超时 `<= 60s`，`stdout <= 256 KB`，`stderr <= 64 KB`，超出立即终止并报错。
- **自主执行模式（Autonomous CLI Execution）**：**V1 默认禁用**（`[Future]` 或高危开发开关；即便未来开放亦必须归入 `L2` 逐次审批且隔离工作目录）。

### 2.2 MCP 安全边界

1. 接入新 MCP Server 时在 Dashboard 展示传输类型、可执行路径/URL、目标工具清单与读写声明；默认状态为 `pending_review`（不可直接自动调用）。
2. 所有未明确验证为只读的 MCP 工具强制归入 `L2`；`stdio` Server 同样受空/受控目录、环境变量白名单与 Job Object 保护。
3. 严禁 MCP Server 通过返回特殊文本覆盖系统 `soul.md` 或注入新工具审批指令（提示词注入防护：工具返回值一律包裹在非可信数据分隔符内并标明 `untrusted_tool_output`）。

### 2.3 Skills 安全边界

- `SKILL.md` 声明的 `required_tools` 与 `requested_permissions` **仅是请求声明**，实际权限永不超过用户在 `PermissionGateway` 中已授予的范围。
- 严禁加载或自动执行技能包内的 `.exe` / `.ps1` / `.bat` / `.sh` 二进制或脚本。
- 任何外部 `SKILL.md` 文件内容发生改动（`content_sha256` 变更），立即降级回 `untrusted` 状态直至用户重新审阅（详见 [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md)）。

### 2.4 厂商认证、订阅范围、预算与禁止静默付费降级

每个 Provider 配置必须在 UI 透明展示 4 项元数据：
- **认证方式（`auth_mode`）**：`NoneLocal` / `ApiKeyDpapi` / `LocalCliSession`；
- **计费来源（`billing_source`）**：`local_free`（本地零费用） / `subscription_cli`（消耗用户本机订阅额度） / `api_pay_as_you_go`（按量 API 计费）；
- **订阅适用范围说明（`subscription_scope_note`）**：明确提示用户遵循对应厂商的订阅服务条款与并发/速率限制，本应用仅调用官方 CLI，不提取或转售订阅凭证；
- **预算与频率护栏（`provider_usage_ledger`）**：
  - 支持按全局与单 Provider 配置：**每日/月度 Token 上限**、**每日/月度费用上限（USD，按可编辑单价估算）**、**滑动窗口速率限制（RPM / RPH）**。
  - **80% 告警**：托盘与 Dashboard 温和提示接近额度上限；
  - **100% 硬阻断**：立即拒绝发起远程请求（记录 `status = 'budget_blocked'`）。
  - **严禁静默切付费 API（`allow_paid_fallback = false` 默认）**：

```mermaid
flowchart LR
    REQ["LLM 请求"] --> CHK{"主 Provider 可用且未超预算?"}
    CHK -- 是 --> CALL["执行调用并记账"]
    CHK -- 否 --> FB{"allow_paid_fallback == true\n且用户显式授权?"}
    FB -- 否 --> LOCAL["退化为本地离线台词\n+ 弹出故障/额度告警"]
    FB -- 是 --> PAID["检查备用付费 Provider 预算\n后切换并审计记录"]
```

---

## 三、凭据加密存储（`SecretStore`）`[V1-Must]`

1. **Windows 正式实现**：调用 Windows Credential Manager（`keyring` crate / Win32 `CredWriteW`），由当前用户 DPAPI 自动绑定加密，目标名规范：`DesktopPokemon/<provider_id>/<secret_kind>`。
2. **禁止落盘规则**：API Key、Bearer Token、自定义 MCP Header 绝不写入 `*.toml`、`*.json`、SQLite、日志或诊断包；UI 输入框提交后即清空内存态并仅返回“已配置（尾号 `****abcd`）”。
3. **Linux 开发/测试实现**：仅在 `cfg(test)` 或 Linux 开发环境使用内存 `InMemorySecretStore`（或可选系统 Secret Service），严禁打包硬编码密钥。

---

## 四、隐私与数据治理规范 `[V1-Must]`

### 4.1 数据分类与远程传输矩阵

| 数据类别 | 是否允许采集 | 存储位置 | 默认保留周期 | 允许发往远程模型 | 脱敏/隔离规则 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| 键鼠空闲时长 / 锁屏 / 电源 / 音频布尔状态 | 是 | `presence_sessions`（仅状态与证据摘要） | 90 天（可配 30/90/365） | 仅汇总状态摘要（如“已连续活跃 52 分钟”） | 零内容采集 |
| 摄像头 / 蓝牙 / 前台窗口标题 / URL / 键盘内容 | **否（禁止）** | 不存储 | — | **禁止** | — |
| API Key / Token / 密码 | 仅用户手动输入 | DPAPI（Credential Manager） | 直至用户删除 | **禁止**（仅用于对应端点 HTTP Header） | 全路径脱敏 |
| 普通对话与 `normal` 记忆 | 是 | `messages` / `memories` | 对话 180 天 / 记忆长期（随衰减归档） | 允许（需经过 `Redactor` 脱敏） | 正则脱敏凭证与路径用户名 |
| `local_only` 私密记忆 | 是（用户标记或私密健康敏感词自动标记） | `memories` | 长期（支持随时删除） | **严格禁止**（仅本地 Ollama 或确定性规则可读） | Authorizer/视图隔离 |
| `restricted` 记忆 | 是（极高敏感备注） | `memories` | 长期 | **严格禁止**（Agent 默认均不可见，仅用户 Dashboard 可见） | 视图硬隔离 |
| 任务执行与工具调用日志 | 是 | `tasks` / `task_runs` / `tool_calls` | 90 天（可配） | 仅按需通过脱敏只读查询返回必要字段 | 脱敏参数/路径/输出 |
| PTT 语音原始音频 | 仅按住热键期间 | **仅内存临时缓冲** | **识别完成即清零**（不落盘） | 仅发送给用户配置的 Whisper 兼容 ASR 端点 | 界面明确提示端点计费与远程传输 |
| 应用运行与崩溃日志 | 是 | `%LOCALAPPDATA%\DesktopPokemon\logs\` | 7 天 / 50 MB 滚动 | **禁止**（仅用户手动导出诊断包后自行决定分享） | 全量 `Redactor` |

### 4.2 统一脱敏管线（`pet-security::Redactor`）

在写入 `messages`、`tool_calls`、`logs`、`diagnostics` 以及发送给任何远程 LLM 前强制执行正则/结构化脱敏：
- 常见 API Key / Secret 模式（`sk-...`、`AIza...`、`ghp_...`、`xoxb-...`、`AKIA...`、`Bearer ...`）-> `[REDACTED_SECRET]`；
- URL 查询串中 `key=`、`token=`、`password=`、`secret=` 参数值 -> `[REDACTED]`；
- Windows 用户路径 `C:\Users\<username>\...` -> `C:\Users\<USER>\...`（诊断包与远程 Prompt 默认脱敏，本机工具执行保留真实路径）。

### 4.3 数据保留、删除、导出与彻底清除

1. **自动保留清理**：每日低峰本地任务按用户设置（默认 30/90/180/365 天选项）清理过期 `presence_sessions`、超期已完结 `tool_calls` 明细与超期日志，不误删置顶记忆与 `soul.md`。
2. **记忆删除**：支持单条删除（立即移出 FTS5 索引）、按类别/宠物批量删除、以及“立即物理粉碎（`DELETE` + `VACUUM`）”。
3. **完整数据导出**：一键导出 ZIP 便携包（含记忆 JSONL、规则、自定义 `soul.md`、`SKILL.md`、非敏感配置与统计摘要，**明确不含 DPAPI 密钥**）。
4. **彻底清除（Factory Wipe）**：二次确认弹窗（需输入确认词 `DELETE`）后执行：停任务 -> 删除 `memory.db*`、`backups/`、`logs/`、`diagnostics/`、`config/` -> 清除全部 `DesktopPokemon/*` DPAPI 凭据 -> 可选保留或删除用户自定义 `packs/pets/` 与 `skills/` -> 重启进入初始化向导。
