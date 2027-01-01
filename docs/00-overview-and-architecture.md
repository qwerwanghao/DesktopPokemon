# 00. 总体架构与工程骨架

> **v0.5.0 架构变更声明**：自 `v0.5.0` 起，DesktopPokemon 移除自建 AI Provider（`pet-providers`）、自建语音管线（`pet-voice`）、自建 Skills 系统（`pet-skills`）、自建外部 MCP Client（`pet-mcp`）、AI 记忆浏览器 / 只读 SQL 沙箱与本地 `soul.md` 热重载编辑器。所有 AI 对话、人格（`SOUL.md`）、长期记忆与语音能力统一委托给用户本机安装的 **Hermes Agent**，并通过默认关闭的 `hermes.enabled = false` 开关控制。本文保留以下 V1 历史背景，现行 `v0.5.0` 核心领域层已精简为 7 个 crate（`pet-core`、`pet-platform`、`pet-security`、`pet-memory`、`pet-presence`、`pet-behavior`、`pet-agent`），合并阶段新增第 8 个领域 crate `pet-hermes` 负责与 Hermes Gateway 及反向本地 MCP 桥接通信。
>
> **权威范围**：产品定位、V1 范围分层与非目标、系统架构图、Rust Workspace Crate DAG、可选 Sidecar 扩展接口、异步与生命周期治理、跨平台开发/验收流、Windows 目录规范。  
> **关联文档**：安全与隐私见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)；路线图见 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md)；性能预算与发布运维见 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md)。

---

## 一、产品定位与核心体验

**DesktopPokemon** 是一款面向 Windows 11 的低占用、常驻型 3D 宝可梦桌面宠物 Agent 应用：

- **Hermes 统一 AI 大脑（v0.5.0，默认关闭）**：通过 `HermesSettings`（`enabled: false`、`pet_profiles`、`voice_auto_send`、`voice_auto_tts`、`voice_remote_disclosed`、`mcp_bridge_enabled`）按需接入本机 Hermes Agent；未接入时零 AI 依赖运行 3D 桌宠与智能提醒。
- **零 Token 陪伴与健康督察**：日常心跳、在席监测、自主行为与情绪变化由本地 Rust 状态机零 Token 驱动；静态内置离线台词库（`pet-memory::dialogue`）保证无 Hermes 时提醒依然生动。
- **轻量持久化与 v0.4.0 兼容**：`migrations/0001_init.sql` 原样保留，打开既有 `v0.4.0` `memory.db` 不丢表、不破坏提醒/在席/干预/状态/审计数据。
- **成品级 3D 与技能反馈**：纯 Three.js/WebGL 程序化曲面建模、骨骼动画、表情系统与定制 Toon Shader（首批皮卡丘、耿鬼，预留 `.glb` 热替换与扩展包），搭配双层透明窗与 Web Audio 合成音效。
- **安全可控的系统执行**：统一 `PermissionGateway` 治理 L0/L1/L1-OptIn/L2 操作，标准非管理员运行，支持温柔/标准/严格/自律/勿扰 5 档模式与紧急解除热键。

---

## 二、V1 范围分层与明确非目标

### 2.1 功能范围分层（摘要）

完整责任矩阵见 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md#附录范围分层总表)。

- **`[V1-Must]`**：
  - Tauri v2 + 纯 Rust 模块化后端 + 双层透明窗口（`pet-stage` + 按需 `vfx-overlay`）+ `spotlight` + `dashboard`。
  - 纯 Three.js 程序化建模、骨骼、表情、Toon Shader（皮卡丘、耿鬼）+ 招牌技能特效 + Web Audio 合成音效 + `IPetRig` 统一接口与 `.glb` 校验加载器。
  - SQLite（WAL + FTS5）完整 Schema、生命周期治理、只读 Authorizer SQL 沙箱、备份/恢复/导入/导出、`soul.md` 热重载与双宠基线。
  - `PermissionGateway`（L0/L1/L1-OptIn/L2）、DPAPI 凭据加密、预算与速率控制、`allow_paid_fallback = false`、隐私脱敏与数据清除。
  - OpenAI 兼容 / Anthropic / Gemini / Ollama HTTP 适配器 + Codex/Claude/Gemini/自定义 CLI 纯推理桥接 + 多模型路由 + MCP Client（stdio & streamable_http）。
  - 完整 11 步 Agent Runtime 闭环、强制 `VerificationGate`、检查点与重启恢复、幂等性与并发锁。
  - `SKILL.md` 技能发现、渐进按需加载、权限声明、启停与哈希篡改信任管理。
  - 零隐私 Win32 在席状态机（含置信度与 `Unknown`）、5 类提醒核验状态、5 档干预模式、快照与紧急恢复、零 Token 本地自主行为树与情绪系统。
  - Push-to-Talk（PTT）语音输入 + Windows 原生 TTS + Whisper 兼容 HTTP ASR。
  - 自动更新（签名验证 + 更新前备份）、配置/DB 迁移、崩溃恢复、诊断包导出、NSIS/MSI 非提权安装卸载与 72h 稳定性验收。
- **`[V1-Optional]`**：
  - 外接云端 TTS（OpenAI / Edge / 自定义 HTTP TTS API）。
  - 远程扩展技能仓库导入辅助 UI（仍走同一信任审核流程）。
  - 高级自定义干预剧本可视化编排器（基础 JSON/表单自定义策略为 `[V1-Must]`）。
- **`[Future]`**：
  - Node/Bun Sidecar 插件运行时桥接（`SidecarPluginBridge` Trait 预留，默认关闭）。
  - 本地离线 `whisper.cpp` ASR 引擎与本地神经网络 TTS。
  - 向量语义检索（`memory_embeddings` 表与 `SemanticRetriever` Trait 预留）。
  - 多宠同屏并发渲染与多宠互怼/协作仲裁（`pets` 表与前端场景槽位预留）。
  - 外部 AI 订阅官方 OAuth Device Flow 直连。

### 2.2 V1 明确非目标（Non-Goals）

1. **不做隐私侵入式传感**：禁止摄像头采集、蓝牙设备扫描、前台窗口标题/URL 抓取或键盘内容记录。
2. **不做网页订阅逆向**：禁止抓取浏览器 Cookie、复用网页版 ChatGPT/Claude 会话或绕过反爬/验证机制。
3. **不默认申请管理员权限（UAC）**：遇 UIPI 高权限窗口时仅向下退化提醒，不提权强杀或强最小化。
4. **不内置大型模型或语音权重**：不打包本地 LLM 或 `whisper.cpp` 模型文件，保证安装包轻巧。
5. **不开放无监管的 CLI 自主执行**：V1 本机 CLI 适配器默认纯推理模式，禁止绕过 `PermissionGateway` 执行文件写删或 Shell 命令。
6. **不默认自动切付费 API**：未获显式授权前，不得因额度耗尽或故障静默路由至按量付费接口。
7. **不以 Linux Mock 替代 Windows 验收**：Linux 测试通过仅代表领域逻辑与渲染预览通过。

---

## 三、系统总体架构图

```mermaid
flowchart TB
    subgraph FE["Frontend (React + TypeScript + Three.js + Web Audio)"]
        PET["pet-stage 窗口\n(常驻紧凑透明 / 动态点击穿透)"]
        VFX["vfx-overlay 窗口\n(按需挂载 / 全屏特效与护眼遮罩)"]
        SPOT["spotlight 窗口\n(全局热键命令框 + PTT 语音)"]
        DASH["dashboard 窗口\n(配置 / soul.md / SQL 浏览器 / 技能 / QA)"]
        ENG["src/engine3d (IPetRig / Toon / VFX)\nsrc/audio (Web Audio SFX)"]
        PET --- ENG
        VFX --- ENG
        DASH --- ENG
    end

    subgraph IPC["Tauri v2 Host Shell (src-tauri — 薄宿主壳)"]
        CMD["Typed IPC Commands & Event Bus\n(窗口控制 / 热键 / 托盘 / 流式事件)"]
    end

    subgraph CORE["Pure Rust Domain Crates (crates/* — 严禁依赖 tauri)"]
        AGENT["pet-agent\n(11步执行闭环 / 核验 / 并发 / 恢复)"]
        PROV["pet-providers\n(HTTP/SSE + 纯推理 CLI + 路由)"]
        MCP["pet-mcp\n(stdio / streamable_http Client)"]
        SKILLS["pet-skills\n(SKILL.md 发现/按需加载/信任)"]
        BEHAV["pet-behavior\n(零 Token 行为树 / 情绪状态机)"]
        PRES["pet-presence\n(在席置信度 / Unknown / 防摸鱼核验)"]
        VOICE["pet-voice\n(PTT 录音 / TTS / ASR Trait)"]
        SEC["pet-security\n(PermissionGateway / DPAPI / 预算 / 脱敏)"]
        MEM["pet-memory\n(SQLite WAL+FTS5 / 只读 Authorizer / 生命周期)"]
        PLAT["pet-platform\n(PlatformAdapter Trait: Win32 / Linux Mock)"]
        CORE_T["pet-core\n(共享类型 / 错误 / Config / 事件契约)"]
    end

    subgraph EXT["OS & External Boundaries"]
        DB[("SQLite memory.db\n(WAL + FTS5)")]
        DPAPI["Windows Credential Manager\n(DPAPI)"]
        WIN32["Win32 APIs / Job Object\n(非管理员)"]
        LLM["外部 HTTP API / Ollama\n纯推理 CLI 子进程"]
        MCPS["外部 MCP Server"]
        FS["soul.md / skills / packs/pets"]
    end

    PET <--> CMD
    VFX <--> CMD
    SPOT <--> CMD
    DASH <--> CMD

    CMD <--> AGENT
    CMD <--> BEHAV
    CMD <--> PRES
    CMD <--> VOICE
    CMD <--> MEM
    CMD <--> SEC
    CMD <--> PLAT

    AGENT --> PROV
    AGENT --> MCP
    AGENT --> SKILLS
    AGENT --> MEM
    AGENT --> SEC
    AGENT --> PRES
    AGENT --> BEHAV

    PROV --> SEC
    PROV --> LLM
    MCP --> SEC
    MCP --> PLAT
    MCP --> MCPS
    SKILLS --> SEC
    SKILLS --> FS
    MEM --> DB
    MEM --> SEC
    SEC --> DPAPI
    PLAT --> WIN32
    CORE_T -.-> AGENT & PROV & MCP & SKILLS & BEHAV & PRES & VOICE & SEC & MEM & PLAT
```

---

## 四、Rust Workspace Crate 划分与依赖 DAG

采用严格无环有向图（DAG），**所有 `crates/*` 严禁依赖 `tauri` 或前端包**，从而确保在 Linux CI / 无头测试环境中快速编译和执行全量单元测试。

```text
DesktopPokemon/
├── Cargo.toml                      # Workspace 根配置（resolver = "2"，统一依赖版本）
├── crates/
│   ├── pet-core/                   # Layer 0：共享 ID、领域模型、错误枚举、Config、事件、VerificationClass
│   ├── pet-platform/               # Layer 1：PlatformAdapter Trait、Win32 实现、Linux MockPlatformAdapter、Job Object
│   ├── pet-security/               # Layer 1：PermissionGateway、SecretStore(DPAPI)、BudgetLedger、Redactor
│   ├── pet-memory/                 # Layer 2：SQLite 迁移、强类型 Repo、只读 Authorizer 沙箱、生命周期、soul.md 加载器
│   ├── pet-presence/               # Layer 2：在席置信度状态机、防摸鱼计数器、提醒规则与 5 类核验引擎
│   ├── pet-behavior/               # Layer 2：零 Token 行为树、Utility AI、情绪/精力/亲密度/冷却状态机
│   ├── pet-providers/              # Layer 2：ModelProvider Trait、HTTP/SSE、纯推理 CLI、自定义模板、路由器、离线台词
│   ├── pet-mcp/                    # Layer 2：MCP stdio / streamable_http Client、Schema 校验、重连与命名空间
│   ├── pet-skills/                 # Layer 2：SKILL.md 解析、渐进披露加载、哈希校验、信任与权限声明校验
│   ├── pet-voice/                  # Layer 2：PTT 生命周期、cpal 采集、Windows 原生 TTS、Whisper 兼容 HTTP ASR
│   └── pet-agent/                  # Layer 3：AgentRuntime、11 步闭环、ToolRegistry、VerificationGate、Scheduler、恢复
├── src-tauri/                      # Layer 4：Tauri v2 薄宿主壳（窗口管理、全局热键、托盘、Updater、IPC 绑定）
├── src/                            # Frontend (React + TypeScript + Vite + Three.js + Web Audio)
│   ├── engine3d/                   # IPetRig、Toon Shader、Procedural Pikachu/Gengar、GLB Loader、VFX 粒子系统
│   ├── audio/                      # Web Audio 程序化拟声与技能音效合成器
│   ├── ipc/                        # 与 src-tauri 对齐的强类型 IPC 封装
│   └── windows/
│       ├── pet-stage/              # 常驻透明宠物窗
│       ├── vfx-overlay/            # 按需全屏特效与休息遮罩窗
│       ├── spotlight/              # 全局热键极简命令与 PTT 窗
│       └── dashboard/              # 主控面板
├── assets-builtin/                 # 随应用分发的默认 soul.md、内置 SKILL.md、pet.json（零外部 3D 模型依赖）
├── bench/                          # Windows 性能采样脚本、基准配置与结果模板
└── docs/                           # 本规格套件
```

### 4.1 严格依赖约束表

| Crate | 允许依赖的内部 Crate | 禁止依赖 |
| :--- | :--- | :--- |
| `pet-core` | 无 | 其他任何内部 Crate、`tauri`、`rusqlite` |
| `pet-platform` | `pet-core` | `pet-agent`、`pet-memory`、`tauri` |
| `pet-security` | `pet-core`, `pet-platform`（仅 DPAPI/系统密钥封装） | `pet-agent`、`tauri` |
| `pet-memory` | `pet-core`, `pet-security`（敏感过滤/脱敏） | `pet-agent`、`pet-providers`、`tauri` |
| `pet-presence` | `pet-core`, `pet-platform` | `pet-providers`、`tauri` |
| `pet-behavior` | `pet-core` | `pet-providers`（严禁调 LLM）、`tauri` |
| `pet-providers` | `pet-core`, `pet-security`, `pet-platform`（Job Object） | `pet-agent`、`tauri` |
| `pet-mcp` | `pet-core`, `pet-security`, `pet-platform`（Job Object） | `pet-agent`、`tauri` |
| `pet-skills` | `pet-core`, `pet-security` | `pet-providers`、`tauri` |
| `pet-voice` | `pet-core`, `pet-security`, `pet-platform` | `pet-agent`、`tauri` |
| `pet-agent` | 除 `src-tauri` 外的全部 Layer 0–2 Crates | `tauri` |
| `src-tauri` | 全部 Crates | 禁止把业务规则/SQL 写在 `src-tauri` |

> **关键设计**：`pet-behavior` 物理上不依赖 `pet-providers`，从编译期保证自主行为与情绪演化绝不可能意外调用 LLM 消耗 Token。

---

## 五、可选 Node/Bun Sidecar 扩展接口 `[Future]`

为满足未来可能引入生态复杂的 TS/JS 工具插件而不破坏 V1 纯 Rust 低占用优势，仅在 `pet-core` 中保留精简 Trait 契约，V1 默认**不编译启用、不打包 Node/Bun 二进制、不运行 sidecar 进程**（对应 Cargo feature `sidecar-ext`，默认关闭）：

```rust
// crates/pet-core/src/sidecar.rs  [Future — feature = "sidecar-ext"]
use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct SidecarToolDescriptor {
    pub namespaced_id: String, // e.g. "sidecar.<plugin>.<tool>"
    pub schema: Value,
    pub declared_risk: crate::RiskLevel,
}

#[async_trait]
pub trait SidecarPluginBridge: Send + Sync {
    fn plugin_id(&self) -> &str;
    async fn health_check(&self) -> Result<(), crate::AppError>;
    async fn list_tools(&self) -> Result<Vec<SidecarToolDescriptor>, crate::AppError>;
    /// 所有调用仍必须由 pet-agent 先通过 PermissionGateway 鉴权后才可转发至此方法
    async fn invoke_tool(
        &self,
        namespaced_id: &str,
        args: Value,
        cancel: CancellationToken,
    ) -> Result<Value, crate::AppError>;
    async fn shutdown(&self) -> Result<(), crate::AppError>;
}
```

---

## 六、异步运行时、取消、超时与生命周期治理

1. **单运行时多任务域**：`src-tauri` 启动唯一多线程 `tokio::runtime::Runtime`（默认 worker 线程数封顶 `<= 4`，降低常驻栈内存与上下文切换），区分三个隔离通道：
   - **传感与行为域**（低延迟、永不等待 LLM）：`pet-presence`（默认 1 Hz 采样 + OS 会话事件推送）、`pet-behavior`（2–5s 轻节拍或事件驱动）、`Scheduler`（1s 精度检查到期规则）。
   - **交互与执行域**（受取消令牌与超时保护）：`pet-agent` 交互回合队列、规则触发任务执行器。
   - **重 I/O 与子进程域**：`spawn_blocking` 处理 SQLite 同步查询/备份，独立异步任务监管 CLI/MCP 子进程。
2. **结构化取消（`CancellationToken`）**：每个 `TaskRun` 与前端对话回合均绑定独立子 `CancellationToken`，派生自应用根 `shutdown_token`。用户点击停止、按下紧急解除热键或退出应用时，令牌级联取消 HTTP SSE 流、MCP 调用、计时器与子进程。
3. **超时分层**：每步工具、单次 LLM 调用、CLI 子进程、SQLite 只读查询、整条 `TaskRun` 均有硬超时（具体默认值见 [01-agent-providers-mcp-voice.md](./01-agent-providers-mcp-voice.md) 与 [02-sqlite-memory-and-soul.md](./02-sqlite-memory-and-soul.md)）。
4. **子进程生命周期**：Windows 下所有子进程（CLI 桥接、MCP `stdio` 服务器）必须挂载至配置了 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 的 Windows Job Object（见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)），即使主进程异常终止也不会留下孤儿进程；Linux 下使用独立进程组（`process_group(0)`）+ `kill_on_drop(true)` 模拟管理。
5. **优雅关闭与崩溃恢复**：收到退出信号后顺序执行：取消活跃任务 -> 恢复 `intervention_snapshots`（若存在正在执行的音量/窗口干预）-> 刷盘 `pet_state` -> 关停子进程 Job Object -> SQLite `WAL` passive checkpoint -> 退出。崩溃后下次启动执行启动自愈检查（见 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md)）。

---

## 七、跨平台开发与验收工作流

### 7.1 当前本地开发机基线（实测）

于 2026-12-30 在 `<repo-root>` 实测环境状态：

| 工具 | 当前状态 | 备注 |
| :--- | :--- | :--- |
| OS | Linux | 主开发与自动化测试环境 |
| `node` | `v24.24.0` | 可直接用于前端与 Three.js 预览 |
| `npm` | `11.21.3` | 已安装；`pnpm` 当前未安装 |
| `codex-cli` | `0.180.0` | 已安装 |
| `rustc` / `cargo` | 未安装 | 需在 `M0` 安装 Rust stable 工具链 |
| `pnpm` | 未安装 | `M0` 统一选型 `pnpm`（或显式约定 `npm`），见 `05` |

### 7.2 双轨工程流

- **Linux 主开发轨道**：
  - 编写并跑通所有 `crates/*` 单元测试、SQLite/Authorizer 对抗测试、PermissionGateway/预算不变量测试、CLI/MCP 集成测试（依赖 `MockPlatformAdapter`）。
  - 编写并在无头或桌面浏览器中调试 `src/engine3d/`（独立 Web 预览模式，输出 360° 旋转、多角度与真实桌面尺寸截图）。
- **Windows 真机与 CI 轨道**：
  - GitHub Actions 在向 `master` 提 PR 或手动运行 CI 时验证 Linux 和 Windows（手动可选平台）。Windows 执行 Clippy、工作区测试、前端校验与 Tauri 可执行文件构建。手动运行 Release preflight 可验证 NSIS/MSI 打包，正式签名和发布留在本地构建机。
  - 涉及 Win32 透明穿透、DPI、多显示器、UIPI、全屏 DND、WebView2 内存/GPU、休眠唤醒、Job Object、DPAPI、PTT 全局热键与 72h 长稳压测的门禁，**必须**在 Windows 11 物理机完成验收（严格执行 Windows Native Gate Invariant）。

---

## 八、Windows 标准数据目录布局

所有运行时数据均位于当前用户目录下（无需管理员权限），与程序安装目录分离，便于自动更新、备份与卸载选择性保留：

```text
%LOCALAPPDATA%\DesktopPokemon\
├── config\
│   ├── app.toml                    # 非敏感应用设置（含 config_version）
│   ├── providers.toml              # 模型/CLI/路由配置（不含明文 Key）
│   ├── mcp.json                    # MCP Server 清单与信任配置
│   └── intervention.toml           # 干预模式与自定义策略
├── data\
│   ├── memory.db                   # SQLite 主库（WAL + FTS5）
│   ├── memory.db-wal
│   └── memory.db-shm
├── backups\                        # VACUUM INTO 自动/手动备份 + sha256 清单
├── logs\                           # 滚动脱敏日志（JSONL，保留最近 7 天/上限 50MB）
├── packs\
│   └── pets\                       # 用户热插拔宝可梦资产包（<pet-id>/pet.json, soul.md, *.glb）
├── skills\                         # 用户自定义技能（<skill-id>/SKILL.md, references/）
├── sandbox\
│   └── cli-empty\                  # 本机 CLI 纯推理专用空沙箱目录（每次调用前确认无敏感文件）
└── diagnostics\                    # 一键导出脱敏诊断包与崩溃转储
```

> **安全提示**：API Key 等所有敏感凭据一律存入 Windows Credential Manager（DPAPI 加密），**绝不**写入上述任何文件或 SQLite 表。详情见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)。
