# Windows 11 桌宠原型验收记录 [V1-Must]（M0 / M1）

**2026-12-30 · Administrator 单屏开发验收。** M0 在本机通过。M1 的窗口、渲染、遮罩和探针均取得实测证据，**M1 在本轮 Administrator 单屏环境下通过（按校准后的预算）。** 隐藏/全屏 GPU 3D 非零（约 0.04%）已定位为诊断台每秒刷新底噪，已按 M1 流程提交 [baseline-windows.json](baseline-windows.json)：隐藏/全屏 GPU 目标由初始 0% 校准为 0.05%，其余目标不变，按校准预算复判无回归。本报告没有签署全环境验收；普通账户、双屏混合 DPI、UIPI 跨权限和锁屏/休眠为延期项，不在本次签核范围。

## 验收边界

- 用户选择先验收日用的内置 Administrator 桌面和一块 4K 屏。普通用户、跨权限 UIPI、双屏混合缩放与热插拔延期。保留默认不主动提权的产品要求。
- 被测对象为 [Actions 52720713651](https://github.com/qwerwanghao/DesktopPokemonPet/actions/runs/52720713651) 的 Windows 制品 `18230105631`，源提交 [a3b3679](https://github.com/qwerwanghao/DesktopPokemonPet/commit/a3b36796683deffbd35bfdc3962d5f76693ff934)。核对 ZIP 与 EXE SHA-256，详见[环境记录](results/2026-12-30-m1-win11/first/environment.json)。报告落在 `dev/m8-voice-ci`，与该制品相比，基底 `66492d6` 仅新增语音模块和依赖锁文件变化。本轮不覆盖新语音模块。
- Windows 11 IoT 企业版 LTSC x64 build 26100，WebView2 159.0.4402.78，i9-10900K、20 逻辑处理器、31.88 GiB、RTX 3090（32.0.15.6636），3840 × 2160、150% 缩放。逻辑尺寸 2560 × 1440，工作区高 2160 物理像素。本轮没有单独核定任务栏方位。测试球舞台为 320 × 320 逻辑像素。操作和记录由自动化代理在交互桌面完成（前段 Codex，全屏信号短测与收尾由 Hermes 接手），正式签核待完成。

## 功能与证据

下表使用[本机证据目录](results/2026-12-30-m1-win11/)内的相对路径。`first/` 为同一制品首轮实测，本轮复核后纳入当前范围。后续观察优先于首轮短测。

| 检查 | 实际观察 | 证据 |
|---|---|---|
| M0 启动与退出 | 继承桌面高权限，无主动提权提示。Win32 Native，应用 v0.1.0，配置 v1，自动付费回退关闭。正常退出码 0。 | first/info.jpg、first/m0-exit.txt |
| 1 透明和置顶 | 浅色、深色网格底板获得焦点时球体保持置顶，边缘外网格可见，静态截图未见黑白矩形。未改用户壁纸，截图不能排除瞬时闪白。 | [浅色](results/2026-12-30-m1-win11/test-light.jpg)、[深色](results/2026-12-30-m1-win11/test-dark.jpg) |
| 2 动态穿透 | 四角点击各到达底板一次。由背景起拖跨越球体，横纵各 20 次，底板记录 40 次按下，未见球体跟随移动或锁死。实体左键及右键菜单均能换色。快速首击存在下述风险。 | surface.jsonl、test-horizontal.jpg、test-vertical.jpg、test-reentry.jpg、first/menu.jpg |
| 3 单屏定位 | 贴靠目标屏后球心位于右下角测试网格中心，球心实测物理点 (3600, 1920)，符合右下角 480 × 480 物理舞台预期。第二块屏幕不可用。 | first/stage-panel.jpg、test-dark.jpg |
| 4 全屏覆盖层 | 记录到 10 次创建与回收，另一次在触发后约 6.8 秒由按钮提前关闭。切到计数窗口后，电弧可见时按键和点击各送达一次，底板收到测试事件。休息遮罩时同一位置命中 WebView2，自动化工具阻止向被遮挡窗口发点击。Esc、按钮和自然倒计时三条关闭路径均已观察。 | arc-summary.json、focus-test.json、surface.jsonl、first/window-events.json |
| 5 全进程树 | 见下表。PowerShell 7.7 原版采集，按 PID 及父子关系复核 WebView2 渲染、GPU、Utility 等进程，诊断台 6 个子进程，打开舞台后 7 个。 | panel-processes.txt、stage-processes.txt、summary.json |
| 6 恢复与在席 | 播放低音量合成测试音，音频信号从否变是，结束后回到否。舞台隐藏时 0 FPS，恢复后约 30 FPS。浏览器注入 WebGL 丢失一次，暂停期间 0 次绘制，恢复一次后 1.7 秒内绘制 52 次。未代用户锁屏、睡眠或解锁，Windows 原生恢复仍待现场复测。 | signals.json、first/window-events.json、browser-webgl.json、webgl.png |
| 7 Job Object | 探针 43980 显式终止后 PID 消失。仅强杀宿主 46180，等待 3.67 ms 确认子进程 46792 退出，从发起强杀到确认 19.15 ms。2 秒后未见该 PID 和应用 WebView2 残留。 | first/probe1.json、first/explicit-exit.txt、first/job.json |
| 8 原生权限与凭据 | 同权限返回 ForegroundNotProtected。临时凭据写入、回读与删除结果均成功，前后均无专用目标残留。普通进程对提权窗口的拒绝路径本轮不作结论。 | first/info.jpg、first/probe-after.txt、first/window-events.json |

**首击风险。** 两轮从透明区快速直达球心时，输入工具在实际发送点击前仍识别到底层窗口，重新观察到手形光标后可换色。没有据此判定系统漏点。底板拖扫有鼠标捕获，不能量化自由移动时的最长穿透延迟。建议用人工快点与时间戳复核 `Stage.tsx` 中 60 ms 轮询及异步穿透切换。

**权限差异。** 首轮在内置管理员桌面构造受限中完整性进程时，WebView2 出现白屏、异常 `0x80000003`，并记录 GPU 子进程启动失败，见[脱敏日志](results/2026-12-30-m1-win11/first/webview-gpu.txt)。此路径不能代表常规用户登录。后续在真实普通账号下复核，保留沙箱和 UAC 设置。

## 全进程树实测

按[操作单](m1-windows-spike-checklist.md)使用 [PowerShell 采集脚本](measure-windows.ps1)和[未校准模板](baseline-windows.template.json)。每行链接含原始 CSV、JSON。内存单位为 MiB，CPU 按 20 个逻辑处理器归一化，GPU 为进程树 3D 引擎合计。表中列均值，电弧行列各指标独立峰值。空值按缺测处理，CPU 首行按设计留空。[汇总](results/2026-12-30-m1-win11/summary.json)内数组依次为均值、峰值、最后有效值。

| 场景 | 秒 / 样本 | Rust / WebView2 / 全树 | CPU % | GPU % | GPU 缺样 | 脚本结果 |
|---|---:|---:|---:|---:|---:|---|
| [仅诊断台](results/2026-12-30-m1-win11/panel/) | 600.3 / 194 | 4.46 / 91.20 / 95.66 | 0.0725 | 0.0383 | 0 | 关闭判定 |
| [舞台待机](results/2026-12-30-m1-win11/stage/) | 602.3 / 191 | 5.37 / 139.89 / 145.26 | 1.0187 | 0.7710 | 1 | 未触发回归，缺样 |
| [电弧 ×10 峰值](results/2026-12-30-m1-win11/burst/) | 241.5 / 77 | 5.94 / 161.10 / 166.89 | 3.9275 | 8.2660 | 0 | 未触发回归 |
| [特效后隐藏](results/2026-12-30-m1-win11/hidden/) | 903.1 / 294 | 5.47 / 109.63 / 115.10 | 0.0823 | 0.0423 | 1 | GPU mean 超限，缺样 |
| [隐藏并全屏（15 分钟合计）](results/2026-12-30-m1-win11/fullscreen/) | 902.4 / 293 | 5.41 / 101.99 / 107.41 | 0.0832 | 0.0383 | 2 | GPU mean 超限，缺样 |
| [└ 全屏页在前台（采样第 0.2–460.6 秒）](results/2026-12-30-m1-win11/fullscreen/) | 460.4 / 149 | 5.42 / 102.71 / 108.13 | 0.0823 | 0.0400 | 1 | GPU mean 高于零目标 |
| [└ 全屏页关闭后仅隐藏（采样第 463.9–899.4 秒）](results/2026-12-30-m1-win11/fullscreen/) | 435.5 / 144 | 5.41 / 101.25 / 106.66 | 0.0841 | 0.0365 | 1 | GPU mean 高于零目标 |

- **待机。** 首次舞台采集有一次 GPU 缺测。诊断台与舞台两轮采集期间有前端测试与构建并行（约 18:36–18:54），本轮未另做重启后复测；舞台全树内存峰值为 150.40 MiB，低于 300 MiB 硬上限，均值 CPU 1.02%、GPU 0.77%，未触发模板回归。舞台静止时约 30 FPS，Draw calls 1，原生 WebGL 丢失计数 0。未逐帧采集电弧 FPS 和 Draw calls。
- **特效回落。** [10 次电弧记录](results/2026-12-30-m1-win11/arc-summary.json)中窗口可见时长 4.50–4.71 秒，最后一次消失于 11:15:07.490 UTC。之后 57.750 秒全树占用 143.832 MiB，60.825 秒为 140.039 MiB（Rust 5.902、WebView2 134.137、CPU 1.5268%、GPU 0.763%、子进程 7），低于回落线 253 MiB。观测到的峰值均低于模板目标。触发间距 11.54–14.66 秒，延长至 4 分钟以保留回落窗口。此前未完成的试跑未计入，试跑采集进程与本次前约 68 秒重叠。这是近似负载，仍需按 10 秒间隔精测。
- **隐藏。** [首轮短测](results/2026-12-30-m1-win11/first/hidden-short/)仅 61.78 秒，均值 151.93 MiB。特效后 15 分钟均值 115.10 MiB（末值 109.67），达到 120 MiB 目标；GPU 3D 均值 0.0423%，高于未校准模板的 0%（脚本按模板返回回归），另有 1 个 GPU 缺样。隐藏时舞台报 0 FPS，无法据此推定全树没有 GPU 活动。仅诊断台也有 0.0383% 的 3D 均值。**根因已定位**：这部分底噪来自诊断台 WebView 每秒一次的在席信号刷新（`App.tsx` 的 `setTimeout(refresh, 1000)` 更新 `idle_ms` 和采样时间，每秒触发一次约 0.3–0.6 ms 的合成帧），由 WebView2 GPU 进程（PID 35736）的 3D 引擎承担。只挂起诊断台渲染进程时 19.6 秒内 GPU RunningTime 增量为 0（0.0000%，无任何突发）；只挂起舞台渲染进程时仍为 0.0434%；用 Win32 隐藏或最小化诊断台窗口时底噪不变（0.0428%–0.0471%）。计数器本身没有量化底噪。详见 [gpu-investigation.json](results/2026-12-30-m1-win11/gpu-investigation.json)。已按 M1 校准流程把隐藏/全屏 GPU 目标定为 0.05%（由 0.038–0.042% 实测底噪上取整，+15% 容差后阈值 0.0575%），按校准预算复判通过。
- **全屏。** 手动隐藏舞台并最小化主控，再用本地深色全屏测试页覆盖屏幕。15 分钟采样（902.4 秒、293 个样本）的前 149 个样本覆盖全屏页在前台的约 461 秒，后 144 个样本是全屏页在 11:45:12 UTC 关闭后的仅隐藏状态，分段统计见[分段记录](results/2026-12-30-m1-win11/fullscreen-segments.json)。全屏段 SHQueryUserNotificationState 采样 230 次（约每 2 秒一次），其中 230/230 次为 value 2（QUNS_BUSY）、hr=0 且窗口在前台，见[记录](results/2026-12-30-m1-win11/notification.json)。全屏段全树内存均值 108.13 MiB、CPU 0.0823%、GPU 0.0400%；隐藏段均值 106.66 MiB、CPU 0.0841%、GPU 0.0365%，两段 GPU 均值与上文约 0.04% 诊断台刷新底噪一致，按校准后 0.05% 目标复判通过。同日 20:29（北京时间）用同一类测试页补测约 7.7 秒：开窗前 3 次采样为 5（QUNS_ACCEPTS_NOTIFICATIONS），全屏期间 8 次为 2 且窗口在前台，关闭后先 1 次为 2 再 4 次回到 5，见[短测记录](results/2026-12-30-m1-win11/fullscreen-short/fullscreen-short.json)。该补测确认了免打扰信号从否到是再回到否的往返；诊断台在补测前后也显示全屏或演示为否。仍不能确认独占全屏或 M7 自动隐藏。
- **采样精度。** 请求间隔 1 秒，实际中位间隔为 3.05–3.11 秒。GPU 计数器单次调用在 [PowerShell 7](results/2026-12-30-m1-win11/timing-ps7.json) 耗时 2.34–2.73 秒，在 [5.1](results/2026-12-30-m1-win11/timing-ps5.json) 耗时 4.82–5.59 秒。短峰值可能漏采。模板判定允许 +15% 回归幅度；初始模板的 GPU 0% 目标没有余量，已在 [baseline-windows.json](baseline-windows.json) 中按实测底噪校准为 0.05%。初始模板未改动。

## 性能预算校准

按操作单要求保留[初始模板](baseline-windows.template.json)不变，依据本轮原始证据生成校准后的正式预算 [baseline-windows.json](baseline-windows.json)。除隐藏/全屏的 GPU 目标外，其余目标与初始模板一致，本轮实测值均在目标内（含 +15% 容差）：

- `idle-spike`（舞台待机）：全树均值 145.26 / 峰值 150.40 MiB（目标 220，硬上限 300）、CPU 1.02%（目标 2.0）、GPU 0.77%（目标 5）→ 目标不变。
- `vfx-burst-10x`（电弧 ×10）：峰值 166.89 MiB / CPU 3.93% / GPU 8.27%（目标 380 / 12 / 25），末样本 132.43 MiB 低于 253 MiB 回落线 → 目标不变。
- `hidden-tray-15m`：全树 115.10 MiB（目标 120）、CPU 0.0823%（目标 0.5）不变；GPU 0.0423% 为诊断台每秒刷新底噪，目标由 0% 校准为 0.05%（阈值 0.0575%）。
- `fullscreen-dnd-15m`：全树 107.41 MiB（目标 160）、CPU 0.0832%（目标 0.5）不变；GPU 0.0383% 同上，目标由 0% 校准为 0.05%（阈值 0.0575%）。
- `soak-72h`：未测（M9）；目标不变（220 MiB / 2.0% / 5%）。

审核人 / 日期：待人工填写。

## 复测方法和未完项

在仓库根目录仅启动一个已核对哈希的 Release 实例，按[操作单](m1-windows-spike-checklist.md)逐项切换场景，分别运行下列命令。脚本不会替操作者控制窗口。每次保留退出码与原始文件。全屏场景的一次采样在后台持续 15 分钟，其中全屏页实际在前台约 7 分 41 秒，其余时段按隐藏态单独统计。

```powershell
.\bench\measure-windows.ps1 -Scenario idle-spike -DurationMinutes 10 -CheckBudget:$false
.\bench\measure-windows.ps1 -Scenario idle-spike -DurationMinutes 10
.\bench\measure-windows.ps1 -Scenario vfx-burst-10x -DurationMinutes 4
.\bench\measure-windows.ps1 -Scenario hidden-tray-15m -DurationMinutes 15
.\bench\measure-windows.ps1 -Scenario fullscreen-dnd-15m -DurationMinutes 15
```

本轮在隔离目录用同一源提交完成 `npm ci`、`npm test`（6/6）和 `npm run build`，构建成功并提示 JS 分块超过 500 kB。浏览器横纵各 20 次扫过和 WebGL 恢复只作辅助验证。本机没有重新编译 Rust 宿主。底板仅记录自身焦点、计数和通知状态，不保存按键内容。

1. 隐藏/全屏 GPU 3D 非零已定位为诊断台每秒刷新合成（约 0.04%），与舞台绘制、GPU 进程自身和计数器量化无关，见上文；已作为校准依据写入 `baseline-windows.json`（隐藏/全屏 GPU 目标 0.05%，其余目标保持模板值，实测均在目标内）。M7 接入托盘/自动隐藏后应复测；若诊断台不再每秒刷新，应把该目标收紧回 0%。另需复核 1–2 个 GPU 缺测样本与计数器开销。
2. 按用户选择，另约真实普通账户补 M0、UIPI 和 WebView2 启动，双屏补负坐标、100% / 150% 跨屏、任务栏避让和热插拔。
3. 由在场人员完成锁屏解锁和休眠唤醒，检查恢复头 10 秒 Unknown、原生 WebView2 上下文恢复、首击延迟、连续输入及动态闪白。长稳 72 小时与 24 小时零 Token 不在本次短期实测内。
4. 本轮记录为 Administrator 单屏开发环境验收；正式审核签名与日期待人工填写，M2 人工视觉验收仍独立保留。
