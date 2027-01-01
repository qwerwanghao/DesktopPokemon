# 07. 性能预算、基准测试、验收门禁与发布运维规格

> **权威范围**：常驻性能预算与校准流程、可重复基准测试框架、测试金字塔、Windows 原生技术风险（`M1`）与 3D 视觉原型（`M2`）验收 Rubric、自动更新、配置/DB 迁移、备份恢复、崩溃诊断、安装卸载与版本兼容矩阵。  
> **关联文档**：架构见 [00-overview-and-architecture.md](./00-overview-and-architecture.md)；开发阶段门禁见 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md)；安全脱敏见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)。

---

## 一、常驻性能预算与校准标准 `[V1-Must]`

> **校准声明**：下表反映校准后的正式目标预算（以 [bench/baseline-windows.json](../bench/baseline-windows.json) 为单一事实来源；初始参考模板保留于 [bench/baseline-windows.template.json](../bench/baseline-windows.template.json) 未改动）。`M1` 已于 `2026-12-30` 在 Windows 11 内置 Administrator 账户 + 单块 4K 显示器（`3840×2160`、`150%` 缩放，WebView2 `159.0.4402.78`，i9-10900K / 31.88 GiB / RTX 3090）开发环境完成实测校准（原始证据：`bench/results/2026-12-30-m1-win11/`）：仅 `hidden-tray-15m` 与 `fullscreen-dnd-15m` 的 `gpu_3d_pct` 由 `0%` 校准为 `0.05%`（`+15%` 容差判定阈值 `0.0575%`，根因为诊断台 `src/App.tsx` 每秒刷新在席信号产生的 `0.038%–0.042%` 合成帧底噪，挂起诊断台渲染进程后为 `0.0000%`）；其余目标与模板一致，不得再自行放宽。`M7` 接入托盘/自动隐藏后须复测；若届时诊断台不再每秒刷新，须将该目标收紧回 `0%`。隐藏态首轮 `61.8s` 短测内存 `151.93 MiB` 保留观察记录（15 分钟实测 `115.10 MiB` 已达标）。

| 指标 | 待机（`Present`） | 活跃交互 / 技能特效峰值 | 隐藏到托盘 / 勿扰隐藏 | 全屏游戏 DND 降级 |
| :--- | :--- | :--- | :--- | :--- |
| **完整进程树内存**（Rust + 全部 WebView2 子进程 Private Working Set 之和） | **`<= 220 MB`**（硬上限 `300 MB`） | `<= 380 MB`（特效结束后 60s 内回落至待机 `+15%` 内） | **`<= 120 MB`** | **`<= 160 MB`** |
| **CPU 占用**（整机多核归一化） | **`<= 2.0%`** | `<= 12.0%`（短时 Burst `< 5s`） | **`<= 0.5%`** | **`<= 0.5%`** |
| **GPU 占用**（iGPU 3D Engine） | **`<= 5%`** | `<= 25%` | **`<= 0.05%`**（见 `bench/baseline-windows.json`，`+15%` 阈值 `0.0575%`；`M7` 取消诊断台每秒刷新则收紧回 `0%`） | **`<= 0.05%`**（见 `bench/baseline-windows.json`，`+15%` 阈值 `0.0575%`；`M7` 取消诊断台每秒刷新则收紧回 `0%`） |
| **目标帧率** | **`24–30 FPS`**（睡觉 `10–15 FPS`） | **`60 FPS`**（1% low `>= 45 FPS`） | **`0 FPS`**（停 `rAF`） | **`0 FPS`**（停 `rAF`） |
| **句柄数漂移**（GDI / User / Kernel） | — | — | — | 72h 内波动 `< 5%` |
| **零 Token 待机** | **24 小时无主动对话 `0` LLM Token**（含定时提醒、在席监测与自主行为） | — | — | — |
| **72 小时连续稳定性** | 0 崩溃、0 未恢复 WebGL Context Loss、0 孤儿 CLI/MCP 子进程、预热 30 分钟后内存线性增长斜率 `< 0.5 MB/h`、至少熬过 5 次休眠唤醒与锁屏解锁 | — | — | — |

---

## 二、可重复基准测试与采集协议（`bench/`）`[V1-Must]`

1. **进程树全量采集（Windows PowerShell 脚本 `bench/measure-windows.ps1`）**：
   - 必须通过主进程 PID 递归枚举**全部子进程**（`DesktopPokemon.exe` + 所有 `msedgewebview2.exe` 渲染/GPU/Utility 子进程 + 任意活动 MCP/CLI 子进程），禁止只统计 Rust 单进程内存！
   - 采集周期 `1s`（短压测）或 `60s`（72h 长稳），采集指标：
     - `total_private_ws_mb`、`rust_ws_mb`、`webview_ws_mb`、`child_count`；
     - `cpu_pct_normalized`；
     - `gpu_3d_pct`（通过 Performance Counter `\GPU Engine(*pid_<N>*)` 汇总）；
     - `handle_count`、`gdi_objects`、`user_objects`；
     - 来自应用本地调试端点的 `fps_avg`、`fps_p99_low`、`draw_calls`、`triangles`、`llm_tokens_total`、`webgl_context_losses`。
2. **输出产物**：写入 `bench/results/<timestamp>-<scenario>.json` 与 `.csv`，支持与校准后的正式预算 `bench/baseline-windows.json` 自动对比回归（`bench/baseline-windows.template.json` 保留初始未校准模板；内存/CPU/GPU 超目标 `> 15%` 或零 Token 待机出现非零 Token 时脚本返回非零退出码）。
3. **固定 5 大基准场景**：
   - `idle-30m`（默认皮卡丘 30 分钟待机）；
   - `vfx-burst-10x`（连续触发 10 次十万伏特/暗影球并观测 60s 内存回落）；
   - `hidden-tray-15m`（最小化到托盘隐藏 15 分钟）；
   - `fullscreen-dnd-15m`（模拟全屏 D3D 应用触发降级）；
   - `soak-72h`（72 小时持续运行 + 自动化休眠唤醒/锁屏解锁/规则触发检查清单）。

---

## 三、自动化测试金字塔

| 层级 | 运行环境 | 覆盖范围与关键对抗用例 |
| :--- | :--- | :--- |
| **L1 单元与属性测试** | Linux + Windows (`cargo test --workspace`) | Crate 核心逻辑、在席置信度滞回、干预降级状态机、行为树冷却与日上限、Redactor 脱敏正则、SemVer 兼容矩阵 |
| **L2 SQLite 与只读沙箱对抗测试** | Linux + Windows (`pet-memory`) | 迁移幂等、WAL 并发、2 字中文短词与长句 FTS5 检索、记忆衰减/去重/冲突/纠偏/置顶/备份校验；**只读 Authorizer 红队集**：注入 `INSERT`/`UPDATE`/`DELETE`/`DROP`/`ATTACH`/`PRAGMA`/`load_extension`/读取 `permission_grants`/`provider_usage_ledger`/`memories` 基表/多语句 `; DROP TABLE`/无限递归 CTE `500ms` 超时/`group_concat` 超长截断 |
| **L3 安全与预算不变量测试** | Linux + Windows (`pet-security`, `pet-agent`) | 权限零旁路、`L1-OptIn` 默认关闭、UIPI 失败仅向下退化不升级、`allow_paid_fallback=false` 严禁静默切付费、80% 告警与 100% 阻断、无核验不得宣称成功、重启后 `interrupted` 与 `intervention_snapshots` 恢复 |
| **L4 CLI 桥接与 MCP 集成测试** | Linux + Windows (`pet-providers`, `pet-mcp`) | 伪 CLI 脚本模拟流输出/超时/超长 stdout/取消退出码/环境变量未泄漏；本地 mock MCP `stdio` & HTTP 服务器（重连、Schema 校验、L2 拦截、子进程连带销毁） |
| **L5 前端与 3D 渲染回归** | Linux (`vitest` + Playwright/无头 WebGL) | IPC 类型一致、状态机 UI 交互、Web Audio 节点零异常、3D 模型 `dispose()` 后资源归零、多角度固定机位快照 |
| **L6 Windows 原生验收与 72h Soak** | **Windows 11 真机（不可由 Linux `MockPlatformAdapter` 替代）** | 见下节 `M1` 与 `M9` 专项门禁 |

---

## 四、`M1` Windows 原生技术风险前置验证 Checklist（硬门禁）

> **当前验收状态（2026-12-30）**：开发阶段以 Windows 11 内置 Administrator 账户 + 单块 4K（`3840×2160`、`150%` 缩放）为主验收环境，`M1` 按校准后的 [bench/baseline-windows.json](../bench/baseline-windows.json) **有条件通过**，正式解除 `M2` 开发冻结（实测报告 [bench/m1-windows-spike-report.md](../bench/m1-windows-spike-report.md)，操作单 [bench/m1-windows-spike-checklist.md](../bench/m1-windows-spike-checklist.md)，审核人/日期待人工补签）。以下 6 项记为 **`Deferred → M9`**，严禁伪造通过：普通用户账户兼容性、UIPI 跨权限验证、多显示器混合 DPI、双屏热插拔、锁屏/休眠恢复、72 小时连续长稳。应用仍严格保持默认不请求 UAC、不修改系统安全设置、不关闭 WebView2 沙箱、不削弱 `PermissionGateway`。

在进入大规模业务实现前，必须在 Windows 11 真机逐项实测并留存记录（`bench/m1-windows-spike-report.md`）：

1. **透明无边框置顶窗**：无白边/黑边/阴影残影，系统壁纸深/浅色均干净透明。
2. **按模型区域精准点击穿透**：鼠标在透明空白区可无延迟点击底层桌面图标/IDE；在模型实体区可拖拽/摸头/呼出右键菜单；快速划过边界无卡死或误锁死。（已留档快速首击风险，待人工快点复核，不阻塞开发。）
3. **多显示器与混合 DPI**：副屏 `100%` + 主屏 `150%` 缩放拖动不畸变、不飞出屏幕外、任务栏底部贴合准确、拔插副屏自动收回主屏。（开发阶段已实测单屏 `4K 150%` 贴靠；**多显示器混合 DPI 与双屏热插拔为 `Deferred → M9`**。）
4. **按需全屏特效窗（`vfx-overlay`）**：释放前确认零额外 GPU/进程；释放瞬间不闪白、不抢前台打字焦点（纯 VFX 模式）；休息遮罩模式可稳定接管并被紧急热键瞬关。
5. **WebView2 基础资源占用**：记录“空透明窗 + 简单 3D 球体”完整进程树 RAM/CPU/GPU 基线，用以校准第一章预算。（已完成实测并生成 [bench/baseline-windows.json](../bench/baseline-windows.json)；隐藏态首轮短测 `151.93 MiB` 留档，15 分钟实测 `115.10 MiB` 已达标；`M7` 托盘接入后复测隐藏/全屏 GPU 3D；**72 小时连续长稳为 `Deferred → M9`**。）
6. **休眠唤醒与锁屏解锁**：合盖休眠/唤醒与 `Win+L` 解锁后，窗口位置正常、WebGL 无黑屏白块、在席状态能正确经 `Unknown` 恢复。（音频信号、隐藏 `0 FPS` 与浏览器 WebGL 上下文丢失恢复已实测；**原生锁屏/休眠恢复为 `Deferred → M9`**。）
7. **Job Object 子进程生命周期**：启动长驻子进程后任务管理器强杀主进程，确认子进程 2 秒内随 Job Object 同步消失，无孤儿残留。
8. **UIPI 与 DPAPI 烟测**：普通权限下尝试最小化一个提权 PowerShell 窗口，确认精准捕获 `PrivilegeInsufficientUipi` 而非崩溃；写入并回读一条 DPAPI 凭据成功。（同权限预检与 DPAPI 写入/回读/删除已实测；**普通用户账户兼容性与 UIPI 跨权限验证为 `Deferred → M9`**。）

---

## 五、`M2` 3D 视觉原型人工验收 Rubric（硬门禁）

仅在以下 **6 项**均获得人工明确 `PASS` 签字后，才允许推进 `M8` 耿鬼与全量技能特效：

| 验收维度 | 合格标准 | 交付证据 |
| :--- | :--- | :--- |
| **剪影辨识度** | 纯黑剪影下 1 秒内无歧义辨识出皮卡丘（耳/颊/闪电尾/头身比） | 8 角度截图 + 纯黑剪影图 |
| **曲面与法线品质** | 无明显积木拼接感、无硬棱接缝破面、无反向壳描边角裂 | 360° 可交互预览页 |
| **Toons 着色与壁纸融合** | 三阶阴影干净通透、边缘光柔和、深色/浅色/花哨壁纸均轮廓清晰 | 3 种背景对比图 |
| **表情与动作流畅度** | 8 组表情五官锐利无锯齿，动作 Cross-Fade 自然无穿模 | 动作/表情演示录屏或组图 |
| **真实桌面尺寸可读性** | `160px` / `200px` / `240px` @ `100%` / `125%` / `150%` DPI 下五官清晰不糊 | 1:1 桌面合成对比图 |
| **渲染性能达标** | 三角面 `<= 50k`、Draw Calls `<= 12`、30 FPS 待机 iGPU `<= 5%` | QA HUD 读数截图与报告 |

---

## 六、发布工程、运维、迁移与生命周期规范 `[V1-Must]`

- **日常验证**：运行 `./scripts/build-linux.sh` 和 `scripts/build-windows.ps1`。首次构建或锁文件更新后执行 `npm ci`，脚本默认已包含此步骤。Linux 的 Rust 签名测试使用项目安装的 Tauri CLI 和临时测试密钥。
- **云端预检**：标签推送不触发工作流。需要检查安装包构建时，手动运行 [Release preflight](../.github/workflows/release.yml)。它复用 CI，在临时 Windows 环境中关闭更新制品生成，仅检查 NSIS 和 MSI 是否生成，不上传安装包、不接触发布私钥、不创建发布。
- **本地发布**：在 Windows 构建机的签名环境中运行 `scripts/build-windows.ps1`，核对 `build-manifest.json` 中的提交、测试和签名状态，检查两个安装包及对应的 `.sig`、`SHA256SUMS.txt` 和发布用 `latest.json`。未签名的本地测试包禁止用于正式发布。

### 6.1 自动更新与回滚

- Windows x64 在启动约 45 秒后检查本地更新状态。自动检查关闭、配置异常、专注期间或存在待处理的更新时暂停自动联网。每次尝试前记录时间，自动请求间隔至少 24 小时，手动检查可提前执行。检查与安装串行执行。
- `config/update-check.json` 只缓存提醒元数据和限长的版本说明，不包含下载文件、凭据或签名授权。可推迟 24 小时，或仅跳过当前版本。新版本到来时恢复提醒。更新点显示在设置入口，检查不会启动下载或安装。
- 安装需要确认具体版本。重新获取的版本变更、非 HTTPS 地址、验签失败均停止安装。下载、验签、备份、启动安装程序分别反馈进度。仅在新版本号与更新标记相符且首轮启动健康确认成功后提示已更新。未完成安装及连续失败保留独立处理入口。

- 使用 **Tauri Updater**，所有更新包强制 **Ed25519 签名验证**（公钥内置，私钥仅由本地构建机的签名环境提供，禁用未签名更新源）。
- 更新执行顺序：下载并验签 -> 优雅停机前自动创建 `VACUUM INTO` DB 备份 + `config/` 快照 -> 写入待更新回滚标记 -> 安装新版本 -> 启动健康检查（DB 迁移、主窗就绪 `15s`）-> 成功清除标记。若启动连续失败 2 次，自动提示用户一键回滚并从更新前备份恢复配置与数据库。

### 6.2 配置迁移与数据库迁移

- `0.3.0` 桌面设置使用配置版本 3。旧文件在迁移前保留为 `config/app.json.v1.bak` 或 `config/app.json.v2.bak`。依次执行 v1 → v2 → v3，保留已有的快捷键、自动检查与全屏隐藏选项。此次不变更 SQLite 版本。过高版本拒绝写入，损坏的配置不会被后台位置记忆覆盖。

- **配置迁移（`config_version`）**：所有 `*.toml` / `*.json` 携带 `config_version: u32`。启动时按单调递增纯函数（`v1 -> v2 -> ...`）升级；升级前拷贝 `.bak`，字段损坏或未知字段时安全降级默认值并在 Dashboard 告警（绝不静默丢弃用户文件）。
- **数据库迁移（`schema_migrations`）**：每次迁移为嵌入式只增 SQL 脚本 + SHA-256 校验和。执行前强制先执行 `VACUUM INTO backups/pre-migrate-v<N>.db`；单事务执行 DDL 迁移；失败自动回滚并提示用户从备份恢复，**禁止**跳过未知更高版本 DB 强行启动（防低版本写坏高版本库）。

### 6.3 备份恢复、崩溃恢复与诊断包

- **定期与手动备份**：默认每周及每次更新/迁移前执行热备份 `VACUUM INTO`，保存同名 `.sha256`；恢复时强制先核验校验和与 `PRAGMA integrity_check`。
- **崩溃恢复**：注册 Rust `std::panic::set_hook` 与未捕获异常记录器，生成脱敏崩溃日志（`logs/crash-<ts>.log`）后尝试紧急还原音量；下次启动执行 `intervention_snapshots` 回滚与 `interrupted` 任务对账（见 [01](./01-agent-providers-mcp-voice.md) 与 [03](./03-presence-reminders-permissions.md)）。
- **一键诊断包导出**：生成 ZIP（含脱敏近 7 天日志、崩溃记录、OS/WebView2 版本、脱敏配置摘要、`provider_usage_ledger` 汇总统计、最新性能快照），**严格剔除** API Key、对话正文、记忆正文与用户名路径。

### 6.4 安装、卸载与版本兼容矩阵

- **安装包形态**：Tauri Bundler 生成 **NSIS（推荐）与 MSI** 每用户模式（Per-User Install，不弹 UAC）。
- **开机自启**：仅在用户勾选时写入 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`。
- **干净卸载**：卸载器自动移除程序文件与 `HKCU\...\Run` 自启项，并**显式弹窗询问用户**：仅卸载程序（保留记忆/配置/技能），还是彻底清除 `%LOCALAPPDATA%\DesktopPokemon` 与 Windows Credential Manager 凭据。

| 组件 | 版本规范 | 兼容规则 |
| :--- | :--- | :--- |
| App ↔ SQLite Schema | `schema_version`（递增整数） | 新 App 自动向前迁移旧 DB；旧 App 遇更高版本 DB 拒绝写入并提示升级 |
| App ↔ Config Schema | `config_version`（递增整数） | 向前无损迁移 + `.bak` |
| App ↔ `PetPackManifest` (`pet.json`) | SemVer (`min_app_version`) | `app_version >= min_app_version` 方可加载，否则弹窗提示不兼容 |
| App ↔ `SKILL.md` | SemVer (`min_app_version`) | 不兼容技能保持 `disabled` 并提示原因 |
| App ↔ MCP Server | MCP Protocol Version 协商 | 协商失败拒绝连接并记录健康状态 |
