# [V1-Must] M2 皮卡丘 3D 视觉验收记录

**[PENDING HUMAN VISUAL SIGN-OFF]　门禁未通过，0/6 签核**

2026-12-31 · Linux · Node 24.24.0 · Google Chrome 159.0.8154.112 · ANGLE Vulkan SwiftShader

本轮按用户实机反馈修改现有程序化角色，保留内置皮卡丘与原创小熊猫「枫糖」。对照用户提供的转台总览和八张分图，未将参考图或外部模型写入仓库。M8 耿鬼建模和完整 Dashboard 未启动。

## 逐格复核

- **八向图和剪影**　正面、背面与斜前方可见连续圆弧，头顶没有突尖。侧面保留口吻微凸，俯视可见耳根与前额衔接，仰视可见双脚和尾板厚度。首轮后将耳根向内下方延伸并放宽根部截面。保留 37° 斜展尾板、四齿棕色尾根与两道中下背弧纹。侧面仍能看到耳根的明暗边界。尾翼与耳朵在部分俯视角有投影重叠。
- **动作和表情**　逐格核对八组表情及十二个动作。哈欠、趴睡、蓄力和挥爪时脸部保持原比例，跺脚的抬脚侧仍有足尖可见。正面行走单帧中髋部遮挡了一部分脚掌，需结合连续预览判断步态。首轮后加大抬脚前伸量并加入轻微勾脚。截图按 1/60 秒步进到采样时刻，连续动作的自然度待人工验收。
- **放电四格**　充能时两条倾斜电环在身体前后交错，释放时分支从脸颊延伸至空中与地面，后两格从不同斜角观察火花、尾部电弧和地面环。首轮后加宽发光芯和细支，改善小图可读性。深度测试会遮住背向相机的部分电弧。
- **三种壁纸与九格尺寸**　深浅和花哨壁纸上脸颊、眼睛和轮廓可辨，160 px 组嘴线最细。按 alpha ≥ 128 的上下边界测量 160 / 200 / 240 逻辑 px，100% 得到 160 / 200 / 240，125% 得到 200 / 250 / 300，150% 得到 240 / 300 / 360 物理 px。这里通过渲染像素比模拟 DPI。

## 复测方式与读数

运行 `npm run dev:preview3d`，拖动旋转，滚轮缩放。QA Lab 支持切换内置角色、动作、表情、壁纸、桌面尺寸和减弱闪烁。透明舞台使用 `?window=pet-stage`。闪电仅在当前画布内演示，单次 1.55 秒，0.64 秒开始释放。分支拓扑按 2.4 Hz 重算，火花沿抛物线飞散。相机冲击在 140 ms 内衰减至零。减弱模式取消位移、固定分支随机种子、减慢电环并降低发光强度。

`node scripts/capture-m2-screenshots.mjs` 在本机 Vite 与临时 Chrome 中采集以下 Three.js `renderer.info` 数据。

| 场景 | 三角面 | Draw Calls | Geometries | Textures |
| --- | ---: | ---: | ---: | ---: |
| 皮卡丘待机含反向壳 | 45,752 | 2 | 1 | 2 |
| 皮卡丘纯黑剪影 | 45,752 | 2 | 1 | 1 |
| 充能 0.48 s | 46,372 | 3 | 2 | 2 |
| 分支 0.72 s | 46,620 | 3 | 2 | 2 |
| 火花 0.94 s | 46,332 | 3 | 2 | 2 |
| 消散 1.25 s | 46,322 | 3 | 2 | 2 |
| 枫糖待机含反向壳 | 36,864 | 2 | 1 | 2 |
| GLB 三角形测试件含内嵌纹理和 MorphTarget | 1 | 1 | 1 | 2 |

QA HUD 首个窗口采样为 32 FPS。SwiftShader 软件渲染预览未限帧，HUD 的 PASS 仅覆盖面数与绘制次数。44 格均通过非空、颜色或剪影、边界校验，最小留白 14 px，每格释放后几何体及纹理计数均为 0。控制台、页面、WebGL 报错均为 0。尚未测量 Windows 核显占用和长期驱动层显存变化。

## 外部 GLB 热替换

- 桌面应用扫描 `%LOCALAPPDATA%\DesktopPokemonPet\packs\pets\<pet-id>\pet.json`。目录名与 `pack_id` 一致，清单使用 [04 §2.1](../docs/04-3d-pet-vfx-and-ui.md) 定义的字段。包内需有 `soul_path` 与 `glb_path` 指向的文件。仅接受外部 glb 模式，模型上限 25 MiB，清单上限 256 KiB。读取经 L0 权限检查，命令仅向 main 和 pet-stage 开放。扫描检查文件头，加载时重新校验并读取，前端再解析内容。
- QA Lab 支持浏览器或桌面选择单个自包含 GLB 试看。模型使用 glTF 2.0，图片和缓冲区通过二进制块内嵌，拒绝 URI 引用。标准 PBR 材质映射为 Toon，保留基础色、贴图、法线、透明度和发光等，金属度和粗糙度呈现会与原资产不同。未配置外部压缩解码器。角色包仅覆盖舞台显示，仍由原内置角色的行为状态驱动，不改写人格或数据库。
- 内存生成的测试件通过文件选择器加载，损坏替换被拒绝后仍可释放闪电。回到皮卡丘后实测 1 个几何体、2 张纹理。320 × 320 舞台完成双向内置切换、隐藏停绘、恢复与 WebGL 上下文丢失恢复。另用模拟 IPC 验证舞台右键菜单加载 GLB、接收行为更新后仍保留 GLB、再切回枫糖。原生 IPC 与真实宠物包待 Windows 11 实测。

## 皮卡丘图集

[八个机位](m2-pikachu-preview/angles.png) · [剪影](m2-pikachu-preview/silhouette.png) · [三种壁纸](m2-pikachu-preview/wallpapers.png) · [八组表情](m2-pikachu-preview/expressions.png) · [十二个动作及闪电四阶段](m2-pikachu-preview/actions-vfx.png) · [九组桌面尺寸](m2-pikachu-preview/desktop-sizes.png) · [实时 HUD](m2-pikachu-preview/qa-hud.png)

## 验证记录

| 检查 | Linux 结果 |
| --- | --- |
| 依赖 | 复用仓库依赖，两份锁文件未改 |
| `npm run typecheck && npm test && npm run test:frontend && npm run build` | 全部通过。两次 Vitest 各 6 文件、39 项。GLB 加载器按需加载，Vite 提示 player 分块 665.64 kB（gzip 171.34 kB）超过默认 500 kB |
| 动态回归 | 12 动作各采样 80 次，骨骼 scale.y ≥ 0.96，混合后持续变化。行走与跺脚各 90 帧检查抬脚与接地，抽样蒙皮顶点无穿地。双耳和四节尾骨冲量后回摆收敛。验证闪电纵深、同周期拓扑稳定、跨周期变化、减弱模式与资源释放 |
| GLB 回归 | 归一化高度与接地、六挂点、射线命中、剪辑混合、表情、视线、资源释放、错误与过期请求保护。空网格、损坏、超限、版本不兼容、路径越界与外部资源引用均拒载 |
| `node scripts/capture-m2-screenshots.mjs` | 通过，重出 7 张 PNG |
| `cargo fmt --all -- --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` | 通过。168 项顶层测试，含 7 项宠物包测试，不重复统计两个子进程用例 |
| 指定九个领域 crate 的 Windows GNU 目标 Clippy、`cargo check -p pet-core --features sidecar-ext`、`cargo metadata --no-deps --format-version 1`、`node scripts/check-crate-dag.mjs` | 通过，DAG 覆盖 11 个领域 crate、89 个 Rust 文件 |
| 附加宿主检查 | 初次 Linux 检查缺少 pkg-config。临时目录解包发行版开发依赖、MinGW 后，Linux 和 x86_64-pc-windows-gnu 目标的宿主 cargo check 与全工作区 Clippy 均通过。双平台 CI、原生运行与打包仍待验证 |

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
