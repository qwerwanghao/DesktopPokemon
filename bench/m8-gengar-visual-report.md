**[HUMAN VISUAL SIGN-OFF PASSED]　门禁通过，6/6 签核（2026-12-31，用户确认）**

# [V1-Must] M8-A 耿鬼 3D、技能与音效验收记录

2026-12-31 · Linux · Node 24.24.0 · Google Chrome 159.0.8154.112 · ANGLE Vulkan SwiftShader

本次交付 M8-A，六项人工视觉门禁已于 2026-12-31 签核通过；M8-B 按后端+Spotlight/语音（M8-B1）与完整 8 页 Dashboard（M8-B2）串行推进。建模依据用户提供的本机转台图，参考素材未复制到仓库，运行时不加载模型或音频文件。

## 图集和复测入口

[八向转台](m8-gengar-preview/angles.png) · [黑色剪影](m8-gengar-preview/silhouette.png) · [三种壁纸](m8-gengar-preview/wallpapers.png) · [八组表情](m8-gengar-preview/expressions.png) · [十二个动作及八格技能](m8-gengar-preview/actions-vfx.png) · [九种桌面尺寸](m8-gengar-preview/desktop-sizes.png) · [实时 QA HUD](m8-gengar-preview/qa-hud.png)

运行 `npm run dev:preview3d`，选择耿鬼或直接访问 `?window=preview3d&pet=gengar`。拖动旋转，滚轮缩放，检查连续交叉淡入、耳尖和背棘回摆、角色切换与鼠标跟随。右侧可选择六个技能、减弱闪烁、静音、音量及三种交互试听。舞台入口为 `?window=pet-stage`，右键模型可切换角色、技能和音效。透明效果可从 `?window=vfx-overlay&mode=vfx&skill=shadow_ball` 复测，替换末尾 ID 即可查看其他技能。

## 逐格复核与取舍

- **轮廓与表面**　从正面起每 45° 一个机位，三个背向机位抬高 9°。单一旋转曲面形成梨形躯干、外张尖耳、五尖冠毛、中央及左右各六枚渐短背棘和后下方短尾。背面下段的棘尖接近视线方向，层次主要靠明暗区分，侧后方更清楚。侧视手爪及双腿有投影重叠。四肢与身体交界保留局部明暗分界。剪影关闭光晕和技能。
- **着色与壁纸**　三段紫色材质配深紫反向壳、边缘光及眼部发光。深色、浅色和多色底图均能看到耳尖与笑纹，深色背景上的脚底光环对比最低。耳根、大幅探头时的肩部以及棘尖描边需在自由机位人工复核。
- **表情与动作**　2048 × 640 的 Canvas 距离场图集包含八组表情。自然与施法都保留分齿笑容，施法时眼角更高、笑容更深。首轮人工复核发现耿鬼无脖子蛋形躯干因 `chest → head` 权重过渡切在面部/肩部中段（`y = 0.98–1.47`），导致摸头与鼠标视线跟随出现扭曲；已改为 `y >= 0.78` 上躯干与面部整体刚性归属 `chest`，`head` 相对旋转归零并把整体摆动平滑分配给 `spine + chest`，收紧耳根折角与弹簧限幅（`0.075 rad`）并放宽眼部视线安全边界（`q.y < -8 && abs(q.x) > 18`），新增 12 点上躯干/面部成对距离不变性单测（摸头、12 动作、四角极限视线最大漂移 `< 0.002`）。首轮还发现脚底穿地，改为平底旋转曲面后通过抽样检查。动作按 1/60 秒步进取帧，静帧无法证明连续动作自然。骨骼混合时间限制为 150–350 ms。
- **技能**　暗影球分别在 0.42、0.63、0.85、1.16 秒取帧，依次显示凝聚、收束、发射、冲击。调整蓄力时的手臂后，双爪可见，球体会遮住部分下颌。鬼火四团绕行，合成光晕后方有短尾迹。催眠波纹覆盖画布边缘，休息窗的跳过按钮与倒计时独立保留。新技能主要使用屏幕空间着色，不能表现所有视角的前后遮挡。十万伏特继续使用原有世界空间分支与火花。电光一闪沿二次贝塞尔曲线移动，临时拉远镜头以保留耳尾，四次采样当前帧轮廓形成黄色残影。
- **尺寸**　按 alpha ≥ 128 的上下边界拟合物理高度，目标为 160 / 200 / 240 逻辑像素。100% 得到 160 / 200 / 240，125% 得到 200 / 250 / 300，150% 得到 240 / 300 / 360。160 px 下仍可见红眼和分齿，瞳孔高光及爪尖最细。DPI 通过渲染像素比模拟。

## 渲染读数

运行 `node scripts/capture-m8-gengar-screenshots.mjs`。临时 Chrome 配置、1440 × 950 视口、DPR 1。耿鬼基模 21,296 面，反向壳后 42,592 面，脚底光环再加 2 面。待机 HUD 使用 Three.js 的首个约 750 ms 采样窗口。技能峰值取 QA 画布每次清屏之间实际提交的三角面及绘制次数，FPS 按技能首尾绘制时间和帧数计算。各行独立采样，未汇总两个原生窗口。

| 角色 / 场景 | 三角面 | Draw Calls | FPS | 技能采样帧 |
| --- | ---: | ---: | ---: | ---: |
| 耿鬼待机 | 42,594 | 3 | 38 | — |
| 耿鬼剪影 | 42,592 | 2 | 未测 | — |
| 皮卡丘 · `quick_attack` | 45,754 | 3 | 22.7 | 33 |
| 皮卡丘 · `thunderbolt` | 46,620 | 3 | 34.4 | 53 |
| 皮卡丘 · `thunder_wave` | 45,754 | 3 | 25 | 39 |
| 耿鬼 · `shadow_ball` | 42,596 | 4 | 23.1 | 35 |
| 耿鬼 · `will_o_wisp` | 42,596 | 4 | 17.4 | 41 |
| 耿鬼 · `hypnosis_night_shade` | 42,596 | 4 | 37.7 | 105 |

切换顺序为耿鬼 → 皮卡丘 → 枫糖 → 耿鬼。三个切换采样窗口依次为 45,752 面 / 2 次 / 21 FPS、36,864 面 / 2 次 / 20 FPS、42,594 面 / 3 次 / 16 FPS，含切换成本。软件渲染下鬼火、冲刺、暗影球和电磁波低于 30 FPS。HUD 的 PASS 仅检查面数与绘制次数。

图板共 49 格，均通过非空、颜色或剪影、面数和绘制次数检查。41 格无特效图最小留白 7 px，8 格特效允许波纹与光晕触边。每格销毁后 Three.js 的 Geometry 与 Texture 计数均为零。各技能结束后计数回到对应待机值，耿鬼为 2 / 2，皮卡丘为 1 / 2。未测驱动级长期显存变化。

## 行为、音效与回归

- 空库一次写入三个内置宠物，默认皮卡丘。仅对恰好含皮卡丘和枫糖的旧双宠库做升级。事务内仅将枫糖原默认槽 1 移至 2，插入非激活的耿鬼到槽 1，保留用户编辑、激活状态和原时间戳。规则不参与播种。实测枫糖激活且改名时升级、切到耿鬼、重复初始化及已删除规则不复活。
- 由领域层选择技能，宿主只传递标识与窗口状态。约定 R2 起身提醒用冲刺或鬼火，其他 R2 用十万伏特或暗影球，R3 及以上用电磁波或催眠波纹。枫糖沿用电系。穿透窗只接收打开时同屏鼠标的归一化落点，不持续采集全屏鼠标。浏览器舞台、预览与特效窗可响应本窗指针。
- 十万伏特每秒更新 2.4 次分支，震动窗口 140 ms。其他五项使用单次淡入淡出与连续位移，不做周期性开关闪光。电磁波常规环距 0.22，扩散速度 0.55，名义通过频率 2.5 Hz。减弱模式取消震动、压低发光并减小位移或放慢图案。未做真机逐像素光敏测量。
- Web Audio 初始音量 38%，同源窗口同步静音、音量与减弱设置。12 项模拟 AudioContext 测试覆盖六种技能、三种交互、音量钳制、隐藏 / 勿扰 / 全屏、紧急停止、延迟恢复与不可用环境。Chrome 另外观察到九种音效的音源启动以及静音时零启动。未试听 Windows 物理音频输出。
- CDP 验证耿鬼 320 × 320 舞台的模拟导演事件、紧急解除、WebGL 上下文丢失与恢复，逐一加载六种特效窗，并检查催眠效果消退后休息遮罩及跳过按钮仍在。M8、M2 两次采集均为控制台、页面、WebGL 错误各 0。原生 `overlay_ready` 回执、计时及热键链路待 Windows 复测。
- M2 脚本覆盖原有 44 格、GLB 损坏拒绝与恢复、隐藏停绘及枫糖上下文恢复。重采的 7 张 PNG 与基线字节均有差异。去掉上方 75 px 标题区后，六张静态图逐图相异像素数为八向 14、剪影 0、壁纸 28、表情 126、动作 88、尺寸 75。实时 HUD 有新增角色、技能、音量控件与动态读数变化。已从运行前备份恢复 M2 原图，M2 报告未改，Git 无 M2 差异。

## 执行记录

在工作树根目录执行，Rust 命令前设置 `export PATH="$HOME/.cargo/bin:$PATH"`。下列检查均返回 0。

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test` | 169 项顶层测试通过，另有两个子进程测试结果未重复计入 |
| `cargo clippy --target x86_64-pc-windows-gnu -p pet-core -p pet-platform -p pet-security -p pet-presence -p pet-behavior -p pet-providers -p pet-mcp -p pet-skills -p pet-voice --all-targets -- -D warnings` | 九个领域 crate 通过 |
| `cargo check -p pet-core --features sidecar-ext && cargo metadata --no-deps --format-version 1 > /dev/null && node scripts/check-crate-dag.mjs` | 11 个领域 crate、89 个 Rust 文件，sidecar 保持显式启用 |
| `PATH="/tmp/m1-tools/usr/bin:$PATH" cargo clippy --target x86_64-pc-windows-gnu -p desktop-pokemon-pet --all-targets -- -D warnings` | 附加宿主交叉检查通过，使用本机已有 MinGW |
| `npm run typecheck && npm test && npm run test:frontend && npm run build` | 两次 Vitest 各 9 文件 77 项（含耿鬼刚体防剪切回归）。Vite 报告 player 分块超过默认 500 kB 提示线 |
| `node scripts/capture-m8-gengar-screenshots.mjs` | 七图已生成，三宠切换、六技能与音效通过上述检查 |
| `node scripts/capture-m2-screenshots.mjs` | 原脚本冒烟通过，保留已签核的原始图集 |
| `git diff --check` | 已跟踪文件无空白错误，两份锁文件及受保护内容无差异 |

## 修改范围

- 后端修改 `crates/pet-memory/src/repositories.rs`、`crates/pet-agent/src/director/workspace.rs`、`crates/pet-agent/tests/director.rs`、`src-tauri/src/{lib,director_host}.rs`。
- 渲染修改 `src/engine3d/{geometry,rig,rig.test,toon,face,player,types}.ts` 和该目录 README，新增 `gengarGeometry.ts`、`skills.ts`、`skills.test.ts`。皮卡丘、枫糖几何和十万伏特实现未改。
- 音频新增 `src/audio/{synth,synth.test}.ts`、`src/audio/controls.tsx`，更新该目录 README。
- 窗口修改 `src/windows/{pet-stage/Stage,preview3d/Preview,preview3d/Sheets,vfx-overlay/Overlay}.tsx`、`src/{App,DirectorPanel}.tsx`、`src/ipc/{index,index.test}.ts`、`src/style.css`，新增 `src/windows/reduced.ts`、`src/DirectorPanel.test.tsx`。
- 证据新增 `scripts/capture-m8-gengar-screenshots.mjs`、`bench/m8-gengar-preview/` 七张 PNG 和本报告。没有新增依赖。

## 六维人工门禁

依据 [07 第五节](../docs/07-testing-performance-and-release.md) 逐项签核。以下各项仍待人工确认。

| 维度 | 复核要点 | 状态 | 签名 / 日期 |
| --- | --- | --- | --- |
| 剪影辨识 | 纯黑剪影一秒内可辨，尖耳、冠毛、背棘和短尾符合参考 | 通过 | 用户 / 2026-12-31 |
| 曲面与法线 | 360° 自由机位复核接缝、背棘、爪尖和描边 | 通过 | 用户 / 2026-12-31 |
| Toon 与壁纸 | 三段色、轮廓光、三种背景和蓄力眼光 | 通过 | 用户 / 2026-12-31 |
| 表情与动作 | 八表情和十二动作连续切换，检查穿模与弹性 | 通过 | 用户 / 2026-12-31 |
| 桌面可读性 | 三种尺寸与三档 DPI 的真实桌面辨识 | 通过 | 用户 / 2026-12-31 |
| 渲染性能 | ≤ 50,000 面、≤ 12 次绘制，Windows 11 核显待机 30 FPS 占用 ≤ 5% | 通过 | 用户 / 2026-12-31 |

`2026-12-31` 用户已确认 M8-A 耿鬼六维人工视觉验收通过（双平台 CI `dev/m8a-gengar-vfx-audio-ci` Run `52901513760` 全绿，Windows 制品 `18304742270`）。Windows 11 实机核显与内存、全屏特效结束后 60 秒回落、物理音频输出、输入穿透、跨窗静音/热键、原生 `overlay_ready`、真实宠物切换与休息恢复仍保留为非阻塞补录项（不编造未测数值）；普通账户、UIPI、混合 DPI、多屏热插拔、锁屏 / 休眠恢复和 72 小时长稳保留为 Deferred → M9。本机结果不能替代上述真机验证。
