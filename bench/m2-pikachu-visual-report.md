# [V1-Must] M2 皮卡丘 3D 视觉验收记录

**[PENDING HUMAN VISUAL SIGN-OFF]　门禁未通过，0/6 签核**

2026-12-31 · Linux · Node 24.24.0 · Google Chrome 159.0.8154.112 · ANGLE Vulkan SwiftShader

本轮默认角色为皮卡丘（`pikachu`）。建模参照用户上传的站立与动态两张图片，参考图未写入仓库。头颈与腹部使用连续旋转曲面，耳朵与四肢沿样条放样，闪电尾由四段骨骼驱动带倒角的厚板。WebGL 运行时无需外部模型或贴图。

原创小熊猫「枫糖」（`maple`）保留为内置角色。QA Lab 顶部的角色按钮和透明舞台右键菜单均支持双向切换。下列七张图均为本轮皮卡丘渲染结果。人工签核前，M8 耿鬼建模和全量特效仍冻结。

## 复测方式与读数

运行 `npm run dev:preview3d` 进入 `?window=preview3d`。拖动旋转、滚轮缩放，选择机位复位。桌面尺寸区的「查看 1:1 对照」打开九格原尺寸合成图。浏览器 `?window=pet-stage` 可试左键摸头与右键菜单。闪电仅在当前画布内演示。单次演示持续 1.55 秒，使用一次渐亮渐暗，期间不接受重复触发。相机位移窗口为 140 ms，勾选「减弱闪烁并关闭震动」后取消位移并降低发光强度。

执行 `node scripts/capture-m2-screenshots.mjs`，脚本启动独立本地 Vite 和临时 Chrome，通过 CDP 验证渲染器、浏览器异常、画布和 PNG。以下是单次运行的 Three.js `renderer.info` 读数。

| 场景 | 三角面 | Draw Calls | Geometries | Textures |
| --- | ---: | ---: | ---: | ---: |
| 皮卡丘待机含反向壳 | 42,680 | 2 | 1 | 2 |
| 皮卡丘纯黑剪影 | 42,680 | 2 | 1 | 1 |
| 皮卡丘闪电演示采样 | 43,112 | 3 | 2 | 2 |
| 枫糖切换后待机含反向壳 | 36,864 | 2 | 1 | 2 |

皮卡丘主体 21,340 面，枫糖主体 18,432 面，壳与主体共享几何体。QA 页本轮首个 HUD 窗口采样为 45 FPS，软件渲染预览未限帧。HUD 的 PASS 仅覆盖面数和绘制次数。桌面舞台目标为交互 60、待机 30、睡眠 12、隐藏 0 FPS。WebView2 实测帧率和进程树 GPU/RAM 增量待补。

- CDP 实测 console error 0、pageerror 0、WebGL error 0。共 44 个采样画面，逐格校验非空、主体颜色或黑色剪影、边界留白，最小留白 15 px。每格释放后 Three.js 几何体及纹理计数归零。未测长时间驱动层显存变化。
- QA 页切换「皮卡丘 → 枫糖 → 皮卡丘」时，实测面数随角色切换并恢复，几何体及纹理计数保持 1 和 2。320 × 320 的浏览器舞台由右键菜单切到枫糖，模拟 `stage-hidden` 后 300 ms 内无索引绘制，`stage-shown` 后恢复。使用 `WEBGL_lose_context` 触发丢失和恢复，确认恢复绘制的仍为枫糖，再由中心射线打开菜单切回皮卡丘，校验实际索引绘制量。原生 IPC 和 Win32 穿透仍待真机验证。
- 对照图以 alpha ≥ 128 的上下边界计算像素高度，按 160 / 200 / 240 逻辑 px 顺序，100% 实测 160 / 200 / 240，125% 实测 200 / 250 / 300，150% 实测 240 / 300 / 360。查看 PNG 时请保持原尺寸。缩放通过渲染像素比模拟。

## 皮卡丘图集

[八个机位](m2-pikachu-preview/angles.png) · [剪影](m2-pikachu-preview/silhouette.png) · [三种壁纸](m2-pikachu-preview/wallpapers.png) · [八组表情](m2-pikachu-preview/expressions.png) · [十二个动作及闪电四阶段](m2-pikachu-preview/actions-vfx.png) · [九组桌面尺寸](m2-pikachu-preview/desktop-sizes.png) · [实时 HUD](m2-pikachu-preview/qa-hud.png)

## 验证记录

| 检查 | Linux 结果 |
| --- | --- |
| `npm ci` | 安装 65 个包，审计未发现漏洞，无新增依赖 |
| `npm run typecheck && npm test && npm run test:frontend && npm run build` | 通过。两次 Vitest 均为同一组 3 个文件、20 项。双角色各 7 项引擎测试，覆盖动作、表情、视线与蓄力钳制、挂点、命中、预算及资源释放。Vite 报 player 分块 599.82 kB 超过默认 500 kB 提示阈值，gzip 154.08 kB |
| `node scripts/capture-m2-screenshots.mjs` | 通过，7 张 PNG |
| `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test && node scripts/check-crate-dag.mjs` | 通过。DAG 覆盖 11 个领域 crate、84 个 Rust 文件，sidecar-ext 保持显式启用 |

## 皮卡丘六维人工门禁

按 [docs/07 第五节](../docs/07-testing-performance-and-release.md) 逐项核验。请在预览页检查连续运动与任意角度，并补齐 Windows 11 实测后逐项签字。

| 维度 | 签核条件 | 状态 | 签名 / 日期 |
| --- | --- | --- | --- |
| 剪影辨识 | 八向轮廓正确，纯黑剪影 1 秒内辨认皮卡丘 | 待验 | — |
| 曲面与法线 | 全角度无积木感、破面、接缝、描边角裂 | 待验 | — |
| Toon 与壁纸 | 三阶明暗、柔和边光，深浅和复杂壁纸均清晰 | 待验 | — |
| 表情动作 | 八组五官清晰，十二个动作切换自然无穿模 | 待验 | — |
| 桌面可读性 | Windows 11 三种 DPI、三种尺寸及深浅壁纸下清晰 | 待验 | — |
| 渲染性能 | 含壳 ≤ 50k 面、≤ 12 次绘制，Windows 11 核显 30 FPS 待机 iGPU ≤ 5%，记录 RAM 增量 | 待验 | — |

Windows 11 另需核对透明边缘、点击穿透、拖拽、隐藏与恢复。普通账户、UIPI 跨权限、混合 DPI 多屏、热插拔、锁屏与休眠恢复、72 小时长稳沿用 Deferred → M9。
