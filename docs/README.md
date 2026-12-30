# DesktopPokemonPet 架构与工程规格套件

> **目标读者**：Codex CLI 执行代理、项目架构师、Windows 真机与 3D 视觉验收人员。  
> **状态**：设计基线已锁定（涵盖需求评审全部共识与 14 项加固约束），可直接按 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md) 分阶段执行开发。  
> **仓库根目录**：`/home/wanghao/orca/projects/DesktopPokemonPet`

本目录采用**单一事实来源（Single Source of Truth, SSOT）**原则：每个子系统的表结构、Trait 签名、状态机、权限边界与验收指标仅在一份权威文档中完整定义，其余文档通过显式相对链接引用，禁止出现互相矛盾的重复定义。

---

## 一、文档权威索引（Document Authority Matrix）

| 文档 | 权威范围（SSOT） | 核心内容 |
| :--- | :--- | :--- |
| [README.md](./README.md) | 文档索引与全局纪律 | SSOT 分工、范围标签、全局不变量、Codex CLI 使用规范 |
| [00-overview-and-architecture.md](./00-overview-and-architecture.md) | 总体架构与工程骨架 | 产品定位、V1 范围分层与非目标、Rust Crate DAG、异步生命周期、可选 Sidecar 扩展位、跨平台开发/验收流、Windows 目录规范 |
| [01-agent-providers-mcp-voice.md](./01-agent-providers-mcp-voice.md) | Agent 执行闭环与 AI/MCP/语音接入 | Agent Runtime 11 步状态机与核验门禁、多协议 HTTP Provider、纯推理 CLI 桥接与自定义模板、多模型路由与零 Token 心跳、MCP Client、PTT ASR/TTS |
| [02-sqlite-memory-and-soul.md](./02-sqlite-memory-and-soul.md) | SQLite 记忆、审计与 `soul.md` | 完整初始 DDL（`0001_init.sql`）、FTS5、独立只读连接 + Authorizer 沙箱、长期记忆全生命周期、`soul.md` 热重载与双主角默认人设 |
| [03-presence-reminders-permissions.md](./03-presence-reminders-permissions.md) | 在席检测、提醒闭环与干预策略 | Win32 零隐私传感与 `Unknown`/置信度状态机、`PlatformAdapter` 与 Linux `MockPlatformAdapter`、5 类核验状态、5 档干预模式、快照与紧急恢复 |
| [04-3d-pet-vfx-and-ui.md](./04-3d-pet-vfx-and-ui.md) | Three.js 3D 建模、特效、音效与窗口 UX | 程序化成品级 3D 建模与 Toon Shader 规范、`IPetRig` 与 `.glb` 热替换、皮卡丘/耿鬼技能特效、Web Audio 合成音效、双层透明窗与自适应帧率 |
| [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md) | 分阶段开发路线图与门禁 | `M0`–`M9` 里程碑、依赖顺序、运行命令、自动化测试、Windows 真机测试、人工验收点、完成定义（DoD）与范围总表 |
| [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md) | 统一权限网关、安全边界与隐私治理 | `PermissionGateway`、L0/L1/L1-OptIn/L2 风险分级、CLI/MCP/Skills/路由隔离、DPAPI 凭据、预算与禁止静默付费降级、隐私分类与脱敏导出清除 |
| [07-testing-performance-and-release.md](./07-testing-performance-and-release.md) | 性能预算、基准测试与发布运维 | CPU/GPU/全进程树内存/FPS/72h 稳定性/零 Token 预算与校准、可重复基准脚本、测试金字塔、自动更新、迁移备份、崩溃恢复、安装卸载与兼容矩阵 |
| [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md) | 可扩展 Skills 与自主行为/情绪系统 | `SKILL.md` 发现/按需渐进加载/哈希篡改防护/信任治理、零 Token 本地行为树 + Utility AI 情绪/精力/亲密度/冷却与持久化 |

---

## 二、范围分层标签（Scope Tags）

所有需求、模块、接口与任务单必须标注以下三种标签之一，防止首版范围失控或以占位代码冒充成品：

| 标签 | 优先级 | 定义与交付纪律 |
| :--- | :--- | :--- |
| `[V1-Must]` | P0 | 首版正式发布（GA）必交能力。生产构建中**严禁**包含 Mock 实现、空桩（Stub）、`TODO`/`unimplemented!()` 或伪造成功返回值。 |
| `[V1-Optional]` | P1 | 仅在所有 `[V1-Must]` 门禁通过后按需启用或迭代。未配置或未启用时，UI 与运行时必须明确显示 `Disabled` / `Not Configured`，不得静默假装已执行。 |
| `[Future]` | P2+ | 仅通过精简 Trait 或表字段预留扩展点，不预先编写大量无调用方的空实现或死代码，不打包额外外部运行时。 |

---

## 三、全局不可违背不变量（Global Invariants）

以下不变量贯穿全部 10 份文档，任何 PR、里程碑实现或测试不得破坏：

1. **纯 Rust 后端与模块解耦**：核心业务位于 `crates/*`，禁止领域 Crate 依赖 `tauri`；`src-tauri` 仅作薄宿主壳。Node/Bun Sidecar 仅预留 `[Future]` 接口，默认关闭、零额外运行时打包。
2. **零外部模型依赖的 3D 正式交付**：纯 Three.js/WebGL 程序化曲面建模、骨骼动画、表情系统与自定义 Toon Shader 为 `[V1-Must]` 正式交付路径（禁止粗糙几何体拼装占位感）；统一 `IPetRig` / `PetAssetBundle` 接口支持 `.glb` 热替换。
3. **标准非管理员权限运行**：应用以普通 Windows 用户权限运行（不弹 UAC）。
4. **权限不足禁止自动升级（Permission Non-Escalation Invariant）**：当干预操作因权限不足（例如 UIPI 阻止最小化管理员窗口）或未授权 Opt-In（例如锁屏默认关闭）而失败时，**仅允许向下退化**至已授权的低强度方式（如非阻塞点击穿透动画 + 气泡 + 系统通知），**严禁**自动升级为全屏阻塞遮罩或锁屏。
5. **禁止未经核验直接宣称成功（No Unverified Success Invariant）**：Agent Runtime 每次工具执行必须经过 `VerificationGate`，并写入明确的核验分类（`user_confirmed | system_inferred | countdown_completed | skipped | unverifiable | not_applicable`）；未通过核验严禁向用户报告“已完成”。
6. **在席诚实性（Presence Honesty Invariant）**：键鼠静默时长**绝不能**直接等同于物理离席、站立走动、喝水或完成护眼。在席状态必须附带置信度（`0.0..=1.0`）并显式保留 `Unknown` 状态。
7. **统一权限网关零旁路（Zero Gateway Bypass Invariant）**：内置工具、Win32 系统控制、MCP 外部工具与 `SKILL.md` 声明的工具调用必须 100% 经过 `PermissionGateway`。本机 CLI 适配器默认强制运行于**纯推理模式**（禁用 CLI 原生工具、空沙箱工作目录、环境变量白名单、Windows Job Object 托管）。
8. **禁止未经授权自动切换付费 API（No Unsolicited Paid Fallback Invariant）**：`allow_paid_fallback` 默认为 `false`。免费/本地/订阅 CLI 失败或超预算时，必须退化为本地离线台词并告警，严禁静默切换至按量付费 API Key。
9. **Windows 原生门禁不可替代（Windows Native Gate Invariant）**：Linux 下的 `MockPlatformAdapter` 仅用于单元测试、集成测试与 3D 渲染预览，**不能**替代 Windows 11 真机验收（透明穿透、DPI、多显示器、UIPI、WebView2 占用、休眠唤醒与 Job Object）。

---

## 四、Codex CLI 阅读与执行指引

1. **首次开工前必读**：[00-overview-and-architecture.md](./00-overview-and-architecture.md)、[06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md) 与 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md)。
2. **严格按里程碑推进**：一次只推进一个里程碑（`M0` -> `M1` -> `M2` -> ... -> `M9`），在进入具体子系统前再精读对应 SSOT 文档。
3. **硬门禁不得跳过**：
   - **`M1`（Windows 原生技术风险前置验证）**：必须先在 Windows 真机完成透明窗口、按模型穿透、多显示器/DPI、全屏特效、WebView2 占用、休眠唤醒与子进程回收验证并校准性能预算。
   - **`M2`（皮卡丘 3D 视觉原型与人工验收）**：必须产出多角度截图、360° 预览、表情/动作演示、真实桌面尺寸对比与性能数据，经人工视觉验收通过后才进入规模化角色与特效开发（`M8`）。
4. **交付证据要求**：每个里程碑完成时必须汇报修改范围、实际运行的命令与输出摘要、自动化测试结果、Windows 真机待测/已测项、未核实风险以及对照 DoD 的逐项核对结果。未执行的测试不得标记为通过。
