# DesktopPokemon 工程指南

## 先读规格

以 [docs/README.md](docs/README.md) 为权威索引，首次开工先读 00、06、05。按 05 逐个里程碑交付，标明 `[V1-Must]`、`[V1-Optional]` 或 `[Future]`。生产代码禁止空桩、伪成功和未实现宏，可选能力未启用时明确告知。`M1` 已于 `2026-12-30` 在 Windows 11 内置 Administrator 单屏开发环境按校准后的 [bench/baseline-windows.json](bench/baseline-windows.json) 有条件通过（解除 `M2` 开发冻结；普通账户兼容性、UIPI 跨权限、多屏混合 DPI、双屏热插拔、锁屏/休眠恢复、72h 长稳记为 `Deferred → M9`），`M2` 已于 `2026-12-31` 通过 6 维人工视觉签核（[bench/m2-pikachu-visual-report.md](bench/m2-pikachu-visual-report.md)），正式解除 `M8` 开发冻结；`M8-A` 耿鬼 3D、6 技能特效与 Web Audio 合成音效已于 `2026-12-31` 通过 6 维人工视觉签核（[bench/m8-gengar-visual-report.md](bench/m8-gengar-visual-report.md)）；`M8-B`（Spotlight、PTT/TTS、完整 Dashboard 与 UI 重构）已于 `2027-01-01` 通过 Windows 11 开发阶段人工验收；`M9-A` 发布工程已完成并由用户确认于 `2027-01-01` 发布 **`v0.1.0`**（Windows 11 NSIS 安装/卸载已实测通过；MSI、自启开关人工核验、更新/回滚演练、诊断包人工审阅、5 大性能基准含 `soak-72h` 与 6 项 `Deferred → M9` 门禁为未实测 / 用户放行，见 [bench/m9-release-acceptance-checklist.md](bench/m9-release-acceptance-checklist.md)）。**`v0.5.0` 架构瘦身**：移除自建 AI Provider、语音、Skills、MCP Client、长期记忆浏览器/只读 SQL 沙箱与本地 `soul.md` 热重载编辑器；AI 对话、人格（`SOUL.md`）、记忆与语音统一交由本机 **Hermes Agent** 提供（默认关闭 `hermes.enabled = false`），DesktopPokemon 聚焦 3D 桌宠、在席监测、智能提醒、干预与安全网关，并完整兼容既有 `v0.4.0` SQLite 数据库（`0001_init.sql` 原样保留）。

| docs 编号 | 权威范围 |
| --- | --- |
| 00 | 架构、依赖、生命周期与跨平台边界 |
| 01 | Hermes Agent 接入、反向本地 MCP 桥接与语音（v0.5.0） |
| 02 | SQLite 核心存储、v0.4.0 兼容、审计与静态离线台词 |
| 03 | 在席、提醒核验、干预与恢复 |
| 04 | 3D、特效、音频、窗口体验 |
| 05 | 里程碑、依赖顺序、验收标准 |
| 06 | 权限、安全、Hermes 边界、脱敏与隐私 |
| 07 | 性能、测试、发布和恢复 |
| 08 | Skills 信任与自主行为 |

## 九项不变量

1. 业务在纯 Rust 领域层，Tauri 仅做宿主。Sidecar 只留契约，默认关闭且不打包运行时。
2. V1 正式 3D 用 Three.js 程序化曲面、骨骼、表情与 Toon Shader，零外部模型依赖，统一接口支持 GLB 热替换。
3. Windows 普通用户运行，不请求 UAC（开发阶段 `M0`/`M1` 允许在日常内置 Administrator 单屏环境先行验收，但应用不得主动请求提权、不得修改系统安全设置、不得关闭 WebView2 沙箱或削弱 `PermissionGateway`，普通账户兼容性延至 `M9` 发布前补验）。
4. 权限不足只能停止或降级到已授权操作，禁止自动升级。锁屏默认关闭且需独立授权。
5. 工具执行必须经过 VerificationGate，记录核验分类，未核验不得宣称成功。
6. 键鼠静默不能证明离席或完成健康任务。在席保留 Unknown 和 0 到 1 的置信度。
7. 所有工具和副作用经过 PermissionGateway。CLI 默认纯推理，禁用原生工具，使用空目录、环境白名单和 Job Object。
8. `allow_paid_fallback` 默认 false。失败或超预算退回本地台词并告警，未经授权不得转付费。
9. Linux Mock 和 CI 不能替代 Windows 11 真机验收。

## 内部直接依赖白名单（省略 pet- 前缀）

| 来源 | 可依赖 |
| --- | --- |
| core | 无，另禁 rusqlite |
| platform | core |
| security | core、platform（系统密钥） |
| memory | core、security（脱敏） |
| presence | core、platform |
| behavior | 仅 core，禁 HTTP/WS 客户端 |
| hermes | core、platform |
| agent | 上述全部 Layer 0–2（8 个领域 crate 已集成） |
| src-tauri | 全部领域 crate，禁止业务规则和 SQL |

Win32 调用集中在 pet-platform。领域层禁止直接或间接引入 Tauri。DAG 脚本检查清单和全特性解析图、默认 sidecar 隔离、HTTP 客户端分类和常用库名单。扫描 Rust 源码中的未实现宏，跳过注释和字符串，不展开宏。引入新网络库时审查传递依赖并维护名单。

## 本地验证

Rust stable（至少 1.97，含 rustfmt、clippy）、Node 24、npm，保留两份锁文件。仓库根目录无头 Linux 执行以下命令，默认构建 8 个领域 crate（`pet-core`、`pet-platform`、`pet-security`、`pet-memory`、`pet-presence`、`pet-behavior`、`pet-hermes`、`pet-agent`）。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
# Linux 的 pet-agent 签名测试会调用 node_modules/.bin/tauri。
npm ci
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo check -p pet-core --features sidecar-ext
cargo metadata --no-deps --format-version 1 > /dev/null
node scripts/check-crate-dag.mjs
npm run typecheck && npm test && npm run build
```

浏览器预览用 `npm run dev`。具备 GTK 3、WebKitGTK 4.1 等依赖的 Linux 或 Windows 开发机另跑以下命令，依赖清单见 [.github/workflows/ci.yml](.github/workflows/ci.yml)。

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npx tauri build --no-bundle
```

用 `npm run tauri dev` 调试桌面窗口。双端本地构建机已标准化，日常验证与出包优先使用以下脚本（[rust-toolchain.toml](rust-toolchain.toml) 锁定 `stable` 与 `rustfmt`/`clippy`）：

- Linux 本机完整校验（含 `src-tauri` 与真实 Chrome 回归）：`./scripts/build-linux.sh`（可选 `--skip-npm-ci`、`--domain-only`）。
- Windows 11 本机全量校验与 `.exe` 打包（产物带 `SHA256SUMS.txt` 与 `build-manifest.json`）：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts\build-windows.ps1`（可选 `-SkipNpmCi`、`-SkipTests`、`-SkipBundle`）。
- 从 Linux 经 LAN/Tailscale 驱动 Windows 11 构建机出包：`./scripts/build-remote-windows.sh`（默认走 `win`，回退 `win-ts`，不消耗 GitHub Actions 分钟数）。

[.github/workflows/ci.yml](.github/workflows/ci.yml) 已配置 `Swatinem/rust-cache@v2` 与并发取消，在手动触发或向 `master` 提 PR 时运行。推送标签不会启动构建。[Release preflight](.github/workflows/release.yml) 仅手动调用两端 CI，在 Windows 上额外检查 NSIS/MSI 打包，不上传测试包、不创建 Release。正式签名与发布在本地完成，详见 [07 §6](docs/07-testing-performance-and-release.md)。

交付时列出改动、实际命令与结果、未测风险和真机待验项。`M0` 与 `M1` 核心能力已在 Windows 11 Administrator 单屏环境完成实测（报告见 [bench/m1-windows-spike-report.md](bench/m1-windows-spike-report.md)，正式性能预算以 [bench/baseline-windows.json](bench/baseline-windows.json) 为准，隐藏/全屏 GPU 3D 目标校准为 `0.05%`，`M7` 托盘接入后复测并按需收紧回 `0%`）；普通账户兼容性、UIPI 跨权限、多屏混合 DPI/热插拔、锁屏/休眠恢复与 72h 长稳为 `Deferred → M9`，交付时不得记为通过。
