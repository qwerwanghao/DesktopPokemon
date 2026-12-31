# 05. Codex CLI 分阶段执行路线图与验收标准

> **权威范围**：面向 Codex CLI 的完整执行纪律、`M0`–`M9` 里程碑拆解（含前置依赖、修改范围、交付物、运行命令、自动化测试、Windows 真机测试、人工验收点、完成定义 DoD）、以及 `[V1-Must]` / `[V1-Optional]` / `[Future]` 范围总表。  
> **执行铁律**：严禁跳过 `M1`（Windows 原生风险门禁）与 `M2`（皮卡丘 3D 视觉原型人工验收门禁）；严禁用 Mock/Stub/TODO 冒充完成；未实测通过的检查不得记为通过。

---

## 一、Codex CLI 执行纪律

1. **逐阶段闭环交付**：每完成一个里程碑，必须保证该阶段具备**可运行、可演示、可验证**的端到端成果，独立提交，不得跨里程碑堆砌大量未接入的空接口。
2. **代码边界守则**：
   - `crates/*` 禁止引入 `tauri` 依赖；
   - `pet-behavior` 禁止引入 `pet-providers` 依赖；
   - 所有 OS 原生 API 收敛在 `pet-platform`，严禁在其他 Crate 散落 Win32 调用；
   - 所有工具与副作用必须经 `PermissionGateway`。
3. **验证透明纪律**：每个里程碑汇报必须附带实际运行的命令、关键输出摘要、Linux 已测项、Windows 真机已测/待测项与已知风险。

---

## 二、分阶段里程碑（`M0` – `M9`）

### `M0` — Workspace 骨架、工具链与 CI 流水线

- **范围标签与前置依赖**：`[V1-Must]`；前置：无（本地实测已有 Node `v24.24.0` / npm `11.21.3` / `codex-cli 0.180.0`，本阶段补齐 Rust stable 与包管理器）。
- **修改范围**：`Cargo.toml`、`crates/*`（仅最小可编译模块骨架与核心类型 `pet-core`）、`src-tauri/`、`src/`（Vite + React + TS）、`.github/workflows/ci.yml`。
- **交付物**：可编译运行的最小 Tauri v2 窗口、全 Workspace 空依赖 DAG 校验、统一 `lint/fmt/test` 脚本、GitHub Actions（Linux 测试 + Windows 编译与构建产物校验）。
- **运行命令**：
  - Linux：`npm ci && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && npm test && npm run build`。
  - Windows CI：`npm ci && cargo test --workspace && npm run tauri build -- --no-bundle`。
- **自动化测试**：`pet-core` 枚举/Config 序列化单测；依赖 DAG 审计脚本（确认无 Crate 依赖 `tauri`、确认 `pet-behavior` 不依赖 `pet-providers`）。
- **Windows 真机测试**：开发阶段已于 `2026-12-30` 在 Windows 11 内置 Administrator 单屏环境（4K `3840×2160`、`150%` 缩放，Actions Run `52720713651` 制品 `18230105631` / 提交 `a3b3679`）实测通过启动与退出（退出码 `0`、无主动提权提示）；**普通用户账户兼容性**记为 `Deferred`，延期至 `M9` 发布前验收（产品仍严格保持默认不请求 UAC）。
- **人工验收点**：确认仓库结构与 [00-overview-and-architecture.md](./00-overview-and-architecture.md) 一致且 CI 双平台绿灯。
- **完成定义（DoD）**：Linux 与 Windows CI 编译/测试通过；零 `todo!()`/`unimplemented!()`。

---

### `M1`（硬门禁）— Windows 原生技术风险前置验证与性能基线校准

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M0`。
- **修改范围**：`crates/pet-platform/`（Win32 实现与 Linux Mock）、`src-tauri/`（双窗口原型与动态穿透）、`bench/measure-windows.ps1`、`bench/m1-windows-spike-report.md`。
- **交付物**：可演示的双层透明窗口 Spike（含按命中区域动态切换点击穿透的测试球体、按需挂载/销毁的全屏穿透遮罩、多屏/DPI 适配）、`Win32PlatformAdapter` 核心接口烟测（在席/UIPI/DPAPI/Job Object）、全进程树基准采样脚本与校准后的 `bench/baseline-windows.json`。
- **运行命令**：
  - Linux：`cargo test -p pet-platform`
  - Windows：`npm run tauri dev`；`pwsh -File bench/measure-windows.ps1 -Scenario idle-spike -DurationMinutes 10`
- **自动化测试**：`MockPlatformAdapter` 全接口测试；Job Object（Windows）/进程组（Linux）强杀子进程清理测试。
- **Windows 真机测试**：严格逐项执行 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md#四m1-windows-原生技术风险前置验证-checklist硬门禁) 全部 8 项（透明穿透、双屏混合 DPI、按需遮罩零占用、WebView2 内存/CPU/GPU、休眠唤醒、Job Object、UIPI 捕获、DPAPI 读写）。
- **人工验收点**：人工审核 `bench/m1-windows-spike-report.md`，确认透明窗体验无残影/误拦截，并正式签字确认校准后的常驻性能预算。
- **完成定义（DoD）**：8 项 Windows 原生风险实测全通过或明确了验证可行的修复方案；性能预算基准文件已提交。**未过此门禁严禁继续扩张业务功能。**
- **当前验收状态（2026-12-30）**：
  - 在日常 Windows 11 内置 Administrator 账户 + 单块 4K 显示器（`3840×2160`、`150%` 缩放）开发环境下，按校准后的 [bench/baseline-windows.json](../bench/baseline-windows.json) **有条件通过**（实测报告 [bench/m1-windows-spike-report.md](../bench/m1-windows-spike-report.md)，原始证据 `bench/results/2026-12-30-m1-win11/`，操作单 [bench/m1-windows-spike-checklist.md](../bench/m1-windows-spike-checklist.md)，审核人/日期待人工补签）。
  - **预算校准**：仅 `hidden-tray-15m` 与 `fullscreen-dnd-15m` 的 `gpu_3d_pct` 目标由 `0%` 校准为 `0.05%`（`+15%` 容差判定阈值 `0.0575%`，根因为诊断台 `src/App.tsx` 每秒刷新在席信号产生的 `0.038%–0.042%` 合成帧底噪，详见 `gpu-investigation.json`）；其余目标与未校准模板一致且本轮实测均达标，不得再自行放宽。
  - **Deferred → `M9` 发布前验收清单**（严禁伪造通过）：普通用户账户兼容性、UIPI 跨权限验证、多显示器混合 DPI、双屏热插拔、锁屏/休眠恢复、72 小时连续长稳。应用继续保持默认不请求 UAC、不修改系统安全设置、不关闭 WebView2 沙箱、不削弱 `PermissionGateway`。
  - **非阻塞留档观察项**：隐藏态首轮 61.8s 短测内存 `151.93 MiB` 保留记录（15 分钟实测 `115.10 MiB` 已达标，继续观察 WebView2 资源释放）；快速从透明区直达球心时的首击风险待人工快点复核。
  - **解冻决策**：正式**解除 `M2` 开发冻结**，并允许继续推进 `M7`/`M8` 中依赖已验证能力的部分；`M2` 6 维人工视觉验收已于 `2026-12-31` 签核通过并解除 `M8` 开发冻结。

---

### `M2`（硬门禁）— 皮卡丘程序化 3D 视觉原型与人工验收

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M1`（已于 `2026-12-30` 在开发阶段有条件通过并校准 `bench/baseline-windows.json`；`M2` 六维人工视觉签核已于 `2026-12-31` 通过并解除 `M8` 开发冻结）。
- **修改范围**：`src/engine3d/`（`IPetRig`、Toon Shader、平滑法线描边、表情图集、骨骼动作、皮卡丘程序化曲面模型、`thunderbolt` 原型特效、独立 Web 预览与 QA 面板）。
- **交付物**：零外部模型依赖的成品级皮卡丘 3D 渲染原型，可在浏览器独立预览页与 Windows `pet-stage` 窗中展示（含 360° 轨道视角、壁纸切换、8 组表情、必备动作切换、实时面数/Draw Calls/FPS HUD）。
- **运行命令**：
  - Linux：`npm run dev:preview3d`、`npm run test:frontend`
  - Windows：`npm run tauri dev`（验证真实桌面尺寸与透明边缘）
- **自动化测试**：`dispose()` 内存/Geometry/Texture 释放测试；无头 WebGL/Playwright 自动截取 8 角度 + 剪影快照并校验渲染零 Console Error。
- **Windows 真机测试**：在 Windows 11 核显 `100%` / `125%` / `150%` DPI、浅色/深色桌面壁纸下验证 `160/200/240px` 显示清晰度与 30 FPS 待机 GPU/RAM 增量。
- **人工验收点**：按 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md#五m2-3d-视觉原型人工验收-rubric硬门禁) 对 6 个维度逐项签字（剪影、曲面法线、着色融合、表情动作、真实尺寸可读性、性能读数）。
- **完成定义（DoD）**：6 项视觉验收全数 `PASS`；**未达标前严禁启动耿鬼建模与全量 VFX 制作。**
- **当前验收状态（2026-12-31）**：
  - 用户已于 `2026-12-31` 签核通过 M2 六维人工视觉验收（`6/6 PASS`，见 [bench/m2-pikachu-visual-report.md](../bench/m2-pikachu-visual-report.md)）；双平台 CI `dev/m2-polish-glb-ci` Run `52872865304` 通过（Windows 制品 `18292621324`）。
  - 正式**解除 `M8` 开发冻结**；`M8` 耿鬼建模仍须通过同 `M2` 标准的六维人工视觉签核门禁。Windows 11 核显 30 FPS 待机 iGPU/RAM 数值记录与原生 `.glb` 实测作为非阻塞补录项保留（未实测项不编造数值）。

---

### `M3` — SQLite 记忆引擎、生命周期、只读 SQL 沙箱与 `soul.md`

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M0`（可与 `M1/M2` 后期并行，但合并前需基线稳定）。
- **修改范围**：`crates/pet-memory/`、`assets-builtin/souls/{pikachu,gengar}/soul.md`、`migrations/0001_init.sql`。
- **交付物**：完整 DDL 迁移与 FTS5、强类型 Repository、独立只读连接 + Authorizer 沙箱（`memory_sql_query`）、长期记忆全生命周期（衰减/去重/合并/冲突/纠偏/置顶/备份/导入导出）、`soul.md` 解析与热重载 CLI/演示工具。
- **运行命令**：
  - Linux/Windows：`cargo test -p pet-memory`
- **自动化测试**：
  - 全量 `0001_init.sql` 迁移幂等与校验和；
  - 2 字中文短词与长句 FTS5 召回测试（验证短词回退与 Authorizer 下 FTS5 `MATCH` 影子表精确回调）；
  - **Authorizer 红队对抗集**：写操作/`DROP`/`ATTACH`/`PRAGMA`/`load_extension`/读取禁止表/基表 `memories`/多语句注入/无限递归 CTE `500ms` 超时/`group_concat` 截断；
  - `VACUUM INTO` 备份 SHA-256 校验与损坏拒恢复测试；
  - `soul.md` 热重载与损坏 YAML 保留旧快照测试。
- **Windows 真机测试**：验证 `%LOCALAPPDATA%\DesktopPokemon\data\memory.db` 中文路径创建、WAL 并发读写与 `notify` 热重载。
- **人工验收点**：审阅双主角默认 `soul.md` 人格差异与红队测试通过报告。
- **完成定义（DoD）**：全部对抗测试 100% 拦截且合法查询 100% 正常；无原始 SQL 写接口暴露。

---

### `M4` — 统一权限网关、DPAPI 凭据、隐私脱敏与预算账本

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M3`。
- **修改范围**：`crates/pet-security/`。
- **交付物**：`PermissionGateway`（L0/L1/L1-OptIn/L2 + 白名单规则匹配 + 非升级决策）、`SecretStore`（Windows DPAPI + Linux 测试内存实现）、`Redactor` 脱敏器、`BudgetLedger`（日/月限额、RPM/RPH、80%/100% 告警与阻断、`allow_paid_fallback = false`）。
- **运行命令**：
  - Linux/Windows：`cargo test -p pet-security`
- **自动化测试**：权限矩阵穷举测试；UIPI 失败与 `L1-OptIn` 默认关闭不升级断言；`allow_paid_fallback = false` 超额严禁切付费测试；密钥/邮箱/路径脱敏覆盖测试；数据保留清理与导出不含密钥验证。
- **Windows 真机测试**：在 Windows 11 实测 DPAPI `CredWriteW` / `CredReadW` / `CredDeleteW` 与彻底清除凭据行为。
- **人工验收点**：审阅权限矩阵与脱敏样本输出，确认无明文凭据落盘路径。
- **完成定义（DoD）**：全部安全不变量具自动化测试护航且全绿。

---

### `M5` — 多协议 Providers、纯推理 CLI 桥接、路由器与 MCP Client

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M4`。
- **修改范围**：`crates/pet-providers/`、`crates/pet-mcp/`。
- **交付物**：OpenAI 兼容 / Anthropic / Gemini / Ollama HTTP+SSE 适配器；Codex / Claude Code / Gemini 纯推理 CLI 桥接器（含 `--version` 与无工具 flags 探测校验）+ `cli_custom` 自定义模板；多模型路由器与离线台词降级器；MCP `stdio` & `streamable_http` 客户端。
- **运行命令**：
  - Linux/Windows：`cargo test -p pet-providers -p pet-mcp`
- **自动化测试**：Local HTTP Mock Server 测试流式/错误/超预算/脱敏外发；伪 CLI 脚本测试纯推理空目录、环境变量清洗、stdout 上限、取消与超时杀树；Mock MCP Server 测试重连、Schema 校验、L2 默认定级与命名空间冲突拒绝。
- **Windows 真机测试**：在装有 Codex/Claude/Gemini CLI 之一的 Windows 机验证纯推理调用、取消杀进程（Job Object 无残留）及 Ollama 本地连通性。
- **人工验收点**：确认每个 Provider 在配置/探测时清晰展示 `auth_mode`、`billing_source`、`subscription_scope_note`。
- **完成定义（DoD）**：离线/超额时 100% 退化至本地台词而不触发未授权付费 Provider；CLI 版本不兼容时清晰报错而非盲调。

---

### `M6` — Agent Runtime 11 步闭环与可扩展 `SKILL.md` 系统

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M3`, `M4`, `M5`。
- **修改范围**：`crates/pet-skills/`、`crates/pet-agent/`、`assets-builtin/skills/`。
- **交付物**：`SKILL.md` 发现/3 阶段渐进加载/哈希篡改降级/4 个内置示例技能；完整 11 步 `AgentRuntime`（含 `VerificationGate`、幂等键、并发资源锁、检查点与重启恢复、取消与超时、结构化审批流）。
- **运行命令**：
  - Linux/Windows：`cargo test -p pet-skills -p pet-agent`
- **自动化测试**：
  - 未通过 `VerificationGate` 时严禁产出成功报告测试；
  - 模拟工具返回 `ok` 但回读值不符 -> 强制判定失败或 `unverifiable`；
  - `SKILL.md` 字节篡改 -> 自动回落 `untrusted`；
  - 进程中途崩溃重启 -> `running` 任务转为 `interrupted`，幂等步骤可恢复、非幂等步骤不重复执行；
  - 并发争用与重复 `idempotency_key` 去重测试。
- **Windows 真机测试**：通过 `spotlight` 端到端演示自然语言创建喝水规则、查询今日任务 SQL 审计明细、触发一次 `L2` 审批弹窗并验证拒绝/批准两条路径。
- **人工验收点**：检查 `tool_calls` 与 `task_runs` 中完整核验分类与脱敏审计链路。
- **完成定义（DoD）**：端到端闭环可演示、可审计、可取消、重启不丢失/不重做非幂等动作。

---

### `M7` — 在席状态机、智能提醒验收、干预模式与自主行为树

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M1`, `M3`, `M4`, `M6`。
- **修改范围**：`crates/pet-presence/`、`crates/pet-behavior/`、`crates/pet-agent/`（调度器与干预导演）、`src-tauri/`（托盘与紧急热键）。
- **交付物**：零隐私在席状态机（7 态含 `Unknown` + 置信度 + 音频防误判）；喝水/久坐（含反摸鱼抓包）/护眼/自定义提醒引擎与 5 类核验状态；5 档干预模式 + 自定义策略；`intervention_snapshots` + `Ctrl+Alt+Shift+Esc` 紧急恢复；零 Token 自主行为树与 9 态动态情绪持久化。
- **运行命令**：
  - Linux/Windows：`cargo test -p pet-presence -p pet-behavior`
- **自动化测试**：虚拟时钟全场景回放（看视频不误判离席、休眠唤醒进 `Unknown`、久坐偷动鼠标抓包、UIPI 遇阻仅向下退化、锁屏未 Opt-In 绝对不可触发、24h 模拟时钟下自主行为消耗 `0` LLM Token）。
- **Windows 真机测试**：实测真实键鼠静止/播放视频/锁屏解锁/全屏游戏自动降级/音量调低后按 `Ctrl+Alt+Shift+Esc` 瞬时恢复/强杀重启自动还原快照。接入系统托盘与自动隐藏/全屏降级后，须按 [bench/baseline-windows.json](../bench/baseline-windows.json) 复测 `hidden-tray-15m` 与 `fullscreen-dnd-15m` 的 GPU 3D 占用；若届时诊断台不再每秒刷新，须将该目标从 `0.05%` 收紧回 `0%`。
- **人工验收点**：实际体验 1 小时日常办公场景，确认提醒语气/抓包/自主动作自然不恼人。
- **完成定义（DoD）**：`Unknown` 与 `system_inferred` 诚实表述无误导；紧急解除 200ms 内完成全量状态回滚。

---

### `M8` — 耿鬼 3D、全量技能特效/音效、`.glb` 热替换、PTT 语音与完整 UI

- **范围标签与前置依赖**：`[V1-Must]`（可选项单列 `[V1-Optional]`）；前置：`M2`（已人工通过）、`M7`。
- **修改范围**：`src/engine3d/`（耿鬼程序化建模、全部 6 个招牌技能 VFX、`.glb` 校验加载器）、`src/audio/`（Web Audio 合成器）、`crates/pet-voice/`、`src/windows/{pet-stage,vfx-overlay,spotlight,dashboard}/`。
- **交付物**：
  - **`[V1-Must]`**：成品级耿鬼 3D 模型（同 `M2` 标准验收）；皮卡丘/耿鬼全部 6 大技能特效与 Web Audio 合成音效（含光敏安全与减弱闪烁开关）；`IPetRig` `.glb` 热替换与报错保护；Push-to-Talk 语音输入 + Windows 原生 TTS + Whisper 兼容 HTTP ASR；完整 8 页 Dashboard（含 3D/VFX QA Lab、`soul.md` 热编辑、SQL 审计浏览器、Skills/MCP 信任管理、隐私导出与清除）。
  - **`[V1-Optional]`**（仅在 `[V1-Must]` 完成后按需合入）：外接云端 TTS API（OpenAI/Edge/自定义）、远程技能仓库导入 UI、可视化干预剧本编排器。
- **运行命令**：
  - Linux：`npm run build && npm run test:frontend && cargo test -p pet-voice`
  - Windows：`npm run tauri dev` & `pwsh -File bench/measure-windows.ps1 -Scenario vfx-burst-10x`
- **自动化测试**：`.glb` 损坏/越界/版本不符拒绝测试；Web Audio 无报错；PTT 按键松开即释放麦克风状态机测试；Dashboard 关键交互 E2E 测试。
- **Windows 真机测试**：实测双宠无缝热切（含耿鬼吐槽皮卡丘历史记录）、全量技能穿透特效、按住热键说话转文字并执行提醒、全屏特效结束后 60s 内存回落至预算内。
- **人工验收点**：耿鬼通过同 `M2` 标准的 6 维视觉验收；完整体验 Dashboard 全部 8 个页面无占位 UI。
- **完成定义（DoD）**：所有 `[V1-Must]` 页面与功能真实接通后端，未启用的 `[V1-Optional]` 明确显示 `Disabled` / `Not Configured`。
- **当前验收状态（2027-01-01）**：
  - `M8-A`（耿鬼程序化 3D、双宠全量 6 大技能特效、Web Audio 合成音效、Rust 三宠种子与无损升级）已于 `2026-12-31` 通过六维人工视觉签核（`6/6 PASS`，见 [bench/m8-gengar-visual-report.md](../bench/m8-gengar-visual-report.md)）；双平台 CI `dev/m8a-gengar-vfx-audio-ci` Run `52901513760` 全绿（Windows 制品 `18304742270`）。
  - `M8-B`（纯 Rust 工作区控制门面、薄 Tauri IPC、Spotlight、PTT/ASR/TTS、8 页 Dashboard 及方案 2 UI 重构与耿鬼 v2 头像）已于 `2027-01-01` 完成 Windows 11 人工功能验收（产物 `48e86dc`），定量性能基准（特效 60s 内存回落与托盘隐藏 GPU 3D 复测）统一并入 `M9-B` 收口。

---

### `M9`（发布门禁）— 安装卸载、自动更新、迁移诊断与 72 小时 Windows 长稳验收

- **范围标签与前置依赖**：`[V1-Must]`；前置：`M8`（已于 `2027-01-01` 通过开发阶段 Windows 11 验收）。
- **当前验收状态（2027-01-01）**：
  - **`M9-A` 发布工程交付完成**：完成 `config_version` v1→v2 迁移与高版本防写保护、SQLite v1→v2 失败回滚单测、Ed25519 签名验证与更新前备份/2 次启动失败回滚、Panic 日志与音量同步恢复、脱敏诊断 ZIP 导出、Dashboard「启动与更新」及回滚横幅、Per-User NSIS/MSI 安装包配置与卸载双路径（保留/彻底清除凭据与数据）、`.github/workflows/release.yml` 与 `bench/m9-release-acceptance-checklist.md`。
  - **`v0.1.0` 发布与 `M9-B` 状态**：用户已于 `2027-01-01` 在 Windows 11 实测通过 NSIS 安装与卸载测试，并明确确认豁免其余未实测项发布 **`v0.1.0`**；MSI 安装、自启开关人工核验、更新/回滚演练、诊断包人工审阅、`bench/measure-windows.ps1` 5 大基准场景（含 `soak-72h` 与托盘隐藏 GPU 3D 复测）及 6 项 `Deferred → M9` 门禁均如实记为 **未实测 / 用户放行（`v0.1.0` 初始发布豁免，后续按需补测）**，详情见 [bench/m9-release-acceptance-checklist.md](../bench/m9-release-acceptance-checklist.md)。
- **修改范围**：`src-tauri/tauri.conf.json`（NSIS/MSI/Updater 公钥）、`crates/pet-memory/`（迁移回滚校验）、诊断包导出、`.github/workflows/release.yml`、`bench/results/soak-72h-*`。
- **交付物**：签名可更新的 Per-User NSIS 与 MSI 安装包、自动配置/DB 迁移与失败回滚、Ed25519 验签自动更新器、一键脱敏诊断包、干净卸载器（保留/彻底清除双选项）、72 小时 Windows 连续稳定性压测报告与正式 V1 发布清单。
- **运行命令**：
  - Linux：`npm ci && cargo test --workspace && npm run build`（签名测试需要项目内的 Tauri CLI）
  - Windows：`npm run tauri build`；`pwsh -File bench/measure-windows.ps1 -Scenario soak-72h`
- **自动化测试**：模拟 `v1 -> v2` 配置与 DB 迁移/损坏自动回滚测试；未签名更新包拒装测试；诊断包敏感词扫描（断言零密钥/对话正文/用户名路径）。
- **Windows 真机测试**：干净 Windows 11 **普通用户账户**安装（无 UAC）-> 开机自启 -> 更新演练（含预备份）-> 补齐自 `M0`/`M1` 延期的全部 `Deferred` 项（普通用户账户兼容性、UIPI 跨权限拒绝验证、多显示器混合 DPI、双屏热插拔、锁屏/休眠恢复）-> **72 小时连续长稳测试**（含 `>= 5` 次休眠唤醒、锁屏解锁、零 Token 24h 待机验证、零孤儿进程核验）-> 卸载保留/清除双路径验证。
- **人工验收点**：终审 `soak-72h` 报告与 V1 发布说明，确认无阻断项。
- **完成定义（DoD）**：性能与稳定性全指标符合 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md#一常驻性能预算与校准标准-v1-must) 校准后预算（`bench/baseline-windows.json`）；全部 6 项 `M0`/`M1` `Deferred` 发布门禁项实测通过；安装包、卸载器、更新器与诊断包全部实测通过。

---

## 附录：范围分层总表

| 能力领域 | `[V1-Must]`（P0 必交） | `[V1-Optional]`（P1 可选） | `[Future]`（P2+ 预留） |
| :--- | :--- | :--- | :--- |
| 后端运行时 | 纯 Rust 模块化 Crates + Tauri v2 + Job Object | — | Node/Bun Sidecar 插件桥接（`SidecarPluginBridge`） |
| 3D 与特效 | 程序化皮卡丘/耿鬼、Toon Shader、8 表情、12 动作、6 技能、`.glb` 校验加载、Web Audio 合成音效 | 更多自定义特效配色包 | 多宠同屏并发渲染与互怼仲裁 |
| AI 与协议 | OpenAI 兼容/Anthropic/Gemini/Ollama、Codex/Claude/Gemini/自定义 CLI 纯推理、路由与离线降级、MCP Client | — | 官方 OAuth Device Flow 直连 |
| 语音 | Push-to-Talk + Windows 原生 TTS + Whisper 兼容 HTTP ASR | 外接 OpenAI/Edge/自定义 TTS API | 本地离线 `whisper.cpp` 与神经 TTS |
| 记忆与人格 | SQLite WAL+FTS5、只读 Authorizer 沙箱、生命周期治理、备份导入导出、热重载 `soul.md` | — | `memory_embeddings` 向量语义检索（`SemanticRetriever`） |
| 技能系统 | 本地 `SKILL.md` 发现、3 阶段按需加载、SHA-256 信任防篡改、4 内置技能 | 远程技能仓库导入辅助 UI | — |
| 感知与干预 | 零隐私 7 态在席含 `Unknown`、5 类核验、5 档预设 + 表单自定义、锁屏 Opt-In、快照与紧急恢复 | 可视化干预剧本拖拽编排器 | — |
| 自主行为 | 零 Token 行为树、9 态情绪/精力/亲密度/好奇心/无聊/冷却持久化 | — | — |
| 安全与隐私 | `PermissionGateway`、DPAPI、预算/限速、`allow_paid_fallback=false`、脱敏/保留/导出/彻底清除 | — | — |
| 发布运维 | Per-User NSIS/MSI、Ed25519 自动更新、迁移/崩溃恢复、诊断包、72h Soak | — | — |
