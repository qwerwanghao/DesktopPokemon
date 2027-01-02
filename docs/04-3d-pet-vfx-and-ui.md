# 04. 3D 宝可梦建模、技能特效、音效与桌面 UX 规格

> **权威范围**：成品级纯 Three.js 程序化 3D 建模与 Toon Shader 规范、`IPetRig` 统一契约与 `.glb` 热替换包规范、皮卡丘/耿鬼招牌技能特效与 Web Audio 合成音效、双层透明窗与主控面板架构、自适应帧率、独立 3D 视觉原型验收要求。  
> **关联文档**：自主行为如何驱动动画/表情见 [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md)；性能预算与 `M2` 验收表格见 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md)；里程碑门禁见 [05-codex-execution-roadmap.md](./05-codex-execution-roadmap.md)。

---

## 一、成品级纯 Three.js 程序化 3D 建模规范 `[V1-Must]`

### 1.1 美术品质红线

以**纯 Three.js / WebGL 程序化建模**作为零外部模型依赖的正式交付方案。**严禁**使用未经雕琢的球体、圆柱体、圆锥体直接拼接产生“粗糙积木/占位模型”观感。

必须满足以下工程建模标准：
1. **有机曲面构建**：采用 `LatheGeometry`（非均匀截面曲线）+ `CatmullRomCurve3` 放样/挤出（耳朵、尾巴、背棘、四肢）+ 自定义对称变形 `BufferGeometry`（脸颊、胸腹起伏、头身一体柔和过渡）+ 细分平滑法线计算。
2. **Silhouette（剪影）优先**：在 160px / 200px 真实桌面尺寸与纯黑剪影测试下，必须一眼精准识别出皮卡丘与耿鬼的标志性轮廓（皮卡丘长耳微翘带黑尖、圆润颊部与折线闪电尾；耿鬼敦实圆胖体态、三角猫耳、层叠背棘、宽大标志性咧嘴笑与短小手脚）。
3. **面数与绘制预算（单宠）**：目标 `8,000 – 25,000` 三角面（含描边壳总计 `<= 50,000`），Draw Calls `<= 12`，保证集显（iGPU）下极低 GPU 占用。

### 1.2 骨骼动画系统（`THREE.Skeleton`）

- 统一标准骨骼命名契约（Procedural 模型与外部 `.glb` 共享同一套骨名与映射表）：
  `root` -> `pelvis` -> `spine` -> `chest` -> `head` -> `{ear_L, ear_R}`, `arm_L/R`, `leg_L/R`, `tail_0..tail_3`（耿鬼无长尾但保留虚拟挂点 `aura_core`）。
- 必备程序化动作剪辑（均需支持权重平滑 Cross-Fade 过渡，时长 `0.15s–0.35s`）：
  `idle`（含呼吸起伏与轻微耳动/尾摇）、`walk`、`bounce_happy`、`petted`（眯眼晃脑蹭蹭）、`sleepy`（打哈欠点头）、`sleep`（趴卧缓慢起伏）、`angry`（跺脚微鼓腮）、`surprised`、`charge`（蓄力压低重心）、`cast_primary`、`cast_secondary`、`peek_cursor`。

### 1.3 面部表情系统

- 采用**程序化高分辨率 Canvas SDF 纹理图集 + UV/Layer 切换**（辅以脸颊红晕发光贴图或局部 MorphTarget），确保卡通五官锐利无锯齿，且在远近距离均清晰。
- 必备 8 组基础表情：
  `neutral` | `happy` | `proud_smug` | `angry` | `sleepy` | `surprised` | `casting` | `sulking`
- 叠加微动效：自动随机眨眼（间隔 `2.5s–6.5s`）、眼球轻微追踪桌面鼠标方向（角度钳制 `±12°`）。

### 1.4 定制 Toon Shader 与轮廓描边栈

1. **三阶 Cel/Toon Shader**（基于定制 `ShaderMaterial` 或扩展 `onBeforeCompile`）：
   - 3-band 光照阶梯（高亮暖白 / 主体固有色 / 阴影冷暖偏移——**禁止**单纯乘暗灰导致脏污阴影）。
   - **Fresnel Rim Light**（柔和轮廓边缘光，增强在深/浅桌面壁纸上的分离度）。
   - 局部自发光通道（皮卡丘脸颊放电点、耿鬼猩红双目、技能蓄力高光）。
2. **平滑法线反向壳描边（Inverted-Hull Outline）**：
   - 使用预先计算的平滑平均法线挤出背面壳（防止尖锐转角破面），描边宽度按摄像机距离自适应保持 `1.5–2.5px` 视觉厚度。
   - **色彩规范**：描边采用带色相深棕/深紫（皮卡丘 `#4A2B11`，耿鬼 `#1B0F2E`），避免死板纯黑 `#000000`。
3. **局部轻度 Bloom / 后处理**：仅在技能蓄力与释放期间启用轻量 additive 辉光精灵或选择性 Bloom（**平时待机禁用全屏 PostProcessing Composer**，显著降低 WebView2 iGPU 与内存开销）。

### 1.5 双主角美术参数基线

| 维度 | 皮卡丘（`pikachu`） | 耿鬼（`gengar`） |
| :--- | :--- | :--- |
| 主色板 | 暖明黄 `#FFD633`、阴影橙黄 `#D99318`、耳尖黑棕 `#2C221E`、脸颊绯红 `#F04A3E`、背部棕色条纹 `#8C5324` | 幽紫 `#5C4794`、阴影靛紫 `#32245C`、高光淡紫 `#8A72C9`、双目猩红 `#E82C4C`、咧嘴象牙白 `#F4EEF8` |
| 轮廓特征 | Q 版头身比 ~1:1.15、圆鼓腹、可弯曲耳尖、多段锯齿状平面厚板闪电尾（带棕色尾根） | 敦实圆球体躯干+尖角猫耳、背中线 4–6 枚不规则弧面尖棘、短粗手脚、宽大弯月坏笑 |
| 待机特色 | 轻呼吸 + 耳朵偶尔弹动 + 闪电尾轻摆 + 偶尔脸颊微火花 | 轻微悬浮/踏地摇摆 + 阴影贴地暗紫晕圈 + 偶尔坏笑眯眼或身体轻微半透明闪烁 |

---

## 二、统一 `IPetRig` 契约与 `.glb` 热替换包规范 `[V1-Must]`

所有前端渲染、行为系统、特效与 QA 工具一律面向 `IPetRig` 编程，使程序化模型与外部 `.glb` 模型无缝热替换：

```ts
// src/engine3d/types.ts
import type * as THREE from 'three';

export type PetAnimationState =
  | 'idle' | 'walk' | 'bounce_happy' | 'petted'
  | 'sleepy' | 'sleep' | 'angry' | 'surprised'
  | 'charge' | 'cast_primary' | 'cast_secondary' | 'peek_cursor';

export type PetExpression =
  | 'neutral' | 'happy' | 'proud_smug' | 'angry'
  | 'sleepy' | 'surprised' | 'casting' | 'sulking';

export interface PetPackManifest {
  pack_id: string;
  pack_version: string;          // SemVer
  min_app_version: string;       // 兼容性检查
  display_name: string;
  render_mode: 'procedural' | 'glb';
  glb_path?: string;             // render_mode='glb' 时必填
  soul_path: string;
  scale_multiplier: number;
  camera_framing_height: number; // 自动居中构图归一化高度
  animation_map: Partial<Record<PetAnimationState, string>>;
  expression_map: Partial<Record<PetExpression, string>>;
  skill_bindings: {
    primary: string;
    secondary: string;
    utility: string;
  };
  signature_colors: {
    primary: string;
    accent: string;
    outline: string;
  };
}

export interface IPetRig {
  readonly petId: string;
  readonly renderMode: 'procedural' | 'glb';
  readonly root: THREE.Group;
  readonly hitColliderMeshes: THREE.Object3D[]; // 供精准 raycast 点击穿透使用
  playAnimation(state: PetAnimationState, crossFadeSec?: number): void;
  setExpression(expr: PetExpression): void;
  setLookAtTarget(normalizedScreenX: number, normalizedScreenY: number): void;
  setChargeIntensity(level: number): void; // 0.0..=1.0
  getSocketWorldPosition(socket: 'head' | 'mouth' | 'cheek_l' | 'cheek_r' | 'tail' | 'core', out: THREE.Vector3): boolean;
  update(deltaSec: number, elapsedSec: number): void;
  dispose(): void; // 严格释放 Geometry / Material / Texture，防 WebGL 显存泄漏
}
```

### 2.1 `.glb` 热替换加载与校验流程

1. 扫描 `%LOCALAPPDATA%\DesktopPokemon\packs\pets\<pet-id>\pet.json`；
2. 校验 `min_app_version`、路径穿越防护（拒绝 `..` 与绝对路径越界）与文件大小上限（单包 `.glb <= 25 MB`）；
3. 使用 `GLTFLoader` 加载后自动归一化包围盒高度与脚底接地 `y = 0`；
4. 若缺少部分可选动画/表情映射，向用户明确弹出兼容提示并回退到 `idle`；若模型损坏或校验失败，**明确报错并保留当前有效模型**（禁止静默黑屏）。

---

## 三、招牌技能 VFX 与 Web Audio 程序化音效 `[V1-Must]`

### 3.1 技能特效矩阵

| 宝可梦 | 技能 ID | 触发阶段 | 视觉实现要点（Three.js + 全屏按需透明窗） |
| :--- | :--- | :--- | :--- |
| 皮卡丘 | `quick_attack` | 提醒 `R2` 追鼠标 | 宠物沿贝塞尔轨迹向鼠标方向高速冲刺 + 4 枚衰减黄色残影拖尾 + 脚底尘土/星光粒子 |
| 皮卡丘 | `thunderbolt` | 提醒 `R2` 拖延警告 / 手动演示 | 蓄力红颊爆电 -> 全屏多分支递归折线闪电 Mesh（Additive 发光芯 + 外层金黄晕）+ 轻微窗口/相机震动（`<= 150ms`）+ 飞溅火花粒子 |
| 皮卡丘 | `thunder_wave` | `R3` 轻降音量提示 | 扩散型青黄电磁波圆环（Shader 噪点扰动）+ 环绕鼠标的短促静电跳弧 |
| 耿鬼 | `will_o_wisp` | 提醒 `R2` 追鼠标 | 3–5 团蓝紫色火焰鬼火粒子团（FBM 噪点 Shader）环绕鼠标盘旋拖拽拖尾 |
| 耿鬼 | `shadow_ball` | 提醒 `R2` 拖延警告 / 手动演示 | 双手间旋转黑紫能量球蓄力收缩 -> 发射高速暗影弹 -> 撞击扩散暗紫冲击环与碎屑粒子 |
| 耿鬼 | `hypnosis_night_shade` | `R3` 护眼/强制休息切入 | 屏幕四角渐入半透明暗紫雾气涟漪（Vignette Shader）+ 慢速同心催眠波纹 -> 无缝过渡到护眼倒计时遮罩（带清晰跳过按钮） |

> **健康与无障碍约束**：闪电闪烁频率严格低于 `3 Hz`（符合光敏安全基线），并在设置中提供“减弱闪烁/关闭震动”开关。

### 3.2 Web Audio 程序化合成音效引擎（`src/audio/`）

- 零版权外部音频文件依赖，全部通过 Web Audio API 实时合成：
  - **放电/十万伏特**：带通滤波白噪声突发 + FM 锯齿波调频电弧噼啪 + 低通次低频雷鸣衰减。
  - **暗影/鬼火**：失谐双正弦/三角波颤音 + 混响脉冲包络 + 空灵风噪扫频。
  - **互动反馈**：摸头轻快双音滑音、喝水记账清脆水滴声、抓包警告短促下滑提示音。
- 支持总静音、SFX 独立音量滑块、勿扰/全屏游戏自动静音，以及紧急热键一键瞬停。

---

## 四、双层透明窗口与桌面 UX 架构 `[V1-Must]`

| 窗口 ID | 常驻策略 | 尺寸与属性 | 输入穿透策略 |
| :--- | :--- | :--- | :--- |
| **`pet-stage`** | 常驻 | 紧凑透明无边框置顶窗（默认 `320×320` 逻辑 px，缩放随 DPI 与用户设置 `0.75x–1.5x` 调整）；贴合目标显示器 `work_area`（任务栏上方） | **动态按模型区域精准穿透**：前端每 `60ms`（或鼠标移动节流）对 `hitColliderMeshes` 执行轻量 `Raycaster` / Alpha 命中测试；命中宠物区调用 `set_ignore_cursor_events(false)`（支持拖拽/摸头/双击对话/右键菜单），透明空白区调用 `true` 透传给桌面（`M1` 实测校准 Win32 方案） |
| **`vfx-overlay`** | **按需挂载/销毁**（平时不创建或彻底隐藏暂停，0 GPU/RAM 开销） | 覆盖当前活跃显示器全屏透明无边框置顶窗 | 纯技能特效期间**完全点击穿透**；仅在护眼/强制休息遮罩期间接管输入，且中心底部常驻醒目的“紧急跳过”按钮与热键提示 |
| **`spotlight`** | 按需显示（`v0.5.1` 唯一对话窗口，已移除独立 `chat` 窗） | `Alt+Space` 全局热键或双击桌宠唤起；默认 `640px`（支持 `加宽`/`紧凑` `640↔860px` 水平居中切换），高度随内容自适应至 `min(65% availHeight, 700px)`（宿主硬上限 `72%` 工作区 / `760px`）；常驻 `"Bot Chat"` 会话，支持 `/` 斜杠命令、图片/PDF/音视频/文本附件、PTT 与连续语音聊天 | 正常焦点输入；默认失焦或 `Esc` 仅隐藏窗口而不中断 Hermes 后台生成；点击「固定」后同步宿主状态，切换其他应用时保持常驻不收起 |
| **`dashboard`** | 按需打开 | 标准原生窗口（默认 `1160×780`），关闭时销毁 WebView 或释放重资源以回到低占用待机 | 常规窗口交互 |

### 4.1 Dashboard 核心功能页（`[V1-Must]`）

> **v0.5.0 / v0.5.1 现行面板结构**：主控中心精简为 4 个日常导航页（`伙伴` / `提醒` / `Hermes` / `设置`），其余只读诊断/QA 入口收纳在默认关闭的「开发者模式」中：
> - **伙伴总览**：3D 实时展台 + 伙伴图鉴（仅展示内置可见伙伴皮卡丘、耿鬼与外部 `.glb` 包）+ 「今日照顾」提醒进度卡；最大化（1080p/2K/4K）时自动填满视口底部，窄窗 `340×400` 零横向溢出。
> - **提醒规则与干预**：5 档模式附自然中文说明卡片；「高级干预选项」默认折叠并采用通俗开关（移除内部代号 `L1-OptIn` / `R0`–`R4` / `[V1-Optional]`），高危自动锁屏仍保留独立二次确认授权。
> - **Hermes 接入页**：默认关闭；开启并连接后展示「宝可梦智能体」（仅友好中文名，不暴露 raw slug）、默认折叠的 `SOUL.md` / `MEMORY.md` / `USER.md` 面板、顶部非遮挡式反馈提示、单行等宽语音分段按钮与本地 MCP 开关，主操作直接唤起 Spotlight 快捷对话。
> - **设置页**：桌面伙伴外观与交互、全局快捷键（含快捷对话与紧急解除）、开机自启与签名更新、备份恢复与默认关闭的开发者模式（历史记录、3D QA Lab、诊断包与清除）。
>
> 下文为 V1 初始 8 页规格历史参考：

1. **总览与状态**：当前宠物、实时情绪/精力/亲密度仪表盘、在席状态与置信度、今日喝水/久坐/护眼核验统计、预算与 Token 仪表。
2. **模型与订阅配置**：HTTP API Key（走 DPAPI，只写不回显）、Ollama、Codex/Claude/Gemini CLI 状态探测、自定义 CLI 模板、多模型路由、预算上限与 `allow_paid_fallback` 显式开关。
3. **`soul.md` 编辑器**：实时预览/编辑双宠 `soul.md`、YAML 校验状态、哈希显示、热重载与恢复默认基线。
4. **SQL 记忆与任务审计浏览器**：全文搜索记忆、冲突裁决、编辑纠偏、置顶/删除、查看只读沙箱审计历史、`task_runs`/`tool_calls` 时间线与核验分类筛选。
5. **提醒规则与干预模式**：规则 CRUD、5 档干预模式与自定义策略、锁屏 `L1-OptIn` 独立授权开关、紧急解除热键自定义。
6. **Skills 与 MCP 信任中心**：`SKILL.md` 启停/权限与哈希审阅、MCP Server 接入/健康状态/工具风险列表。
7. **3D 宠物与特效预览/QA Lab**：360° 轨道视角查看、切换皮卡丘/耿鬼与 `.glb` 热插拔校验、逐一预览全部动画/表情/技能特效与 Web Audio 音效、实时 FPS/三角形/Draw Calls 读数。
8. **隐私、备份与诊断**：数据保留周期、记忆导入导出、备份/恢复、一键导出脱敏诊断包、彻底清除所有数据。

### 4.2 自适应帧率与 WebGL 异常恢复

| 运行场景 | 目标帧率上限 | 渲染调度机制 |
| :--- | :--- | :--- |
| 用户拖拽/摸头/技能特效播放 | `60 FPS` | 完整 `requestAnimationFrame` |
| 桌面待机（`Present` / `LikelyPresent`） | `24–30 FPS` | 节流渲染循环（显著降低 iGPU 功耗） |
| 宠物睡觉 / `Away` / `Locked` | `10–15 FPS` | 低频呼吸帧 |
| 隐藏到托盘 / 勿扰隐藏 / 全屏游戏降级 | **`0 FPS`** | 完全停止 `rAF` 渲染循环并销毁按需 `vfx-overlay` |

- **WebGL Context Loss 自愈**：监听 `webglcontextlost`（`event.preventDefault()` + 停渲染循环 + 记诊断日志）与 `webglcontextrestored`（重建程序化场景/材质/纹理并恢复动作状态），确保显卡驱动重置或休眠唤醒后宠物不会变成永久黑块或白框。

---

### 4.3 桌宠位置、穿透和恢复 `[V1-Must]`

- 大小按 320 逻辑像素的 75% 到 150% 调整，受可用区域限制。Ctrl + 滚轮每步调整 5%，连续滚动结束后合并保存。不透明度范围为 25% 到 100%，只影响画布，菜单和提醒文字保持清晰。
- 记录拖动结束时的显示器标识和窗口在可移动范围内的相对位置。显示器暂时断开时回到主屏右下角，保留原位置供重新接入。禁止保存鼠标轨迹。默认吸附可用区域 12 逻辑像素以内的边缘，锁定位置只禁止拖动。
- 完全点击穿透默认关闭。启用后，桌宠不采集鼠标位置，不拦截点击。主控面板仍可处理提醒，托盘可直接恢复互动。「找回桌宠」将位置重置为主屏右下角并关闭完全穿透，尊重锁屏、休眠和全屏自动隐藏。
- 短暂无法获取坐标时立即释放命中。持续的通信异常会延长重试间隔，恢复后清除提示。WebGL 丢失时先等待浏览器恢复，10 秒内无恢复事件才尝试替换画布，重试次数有限。日常提示位于窗口底部，诊断日志只记录故障分类。
- Windows 实际拖放、混合 DPI 与恢复验收见[桌面体验清单](../bench/v0.3.0-desktop-checklist.md)。

## 五、独立 3D 视觉原型与人工验收要求（`M2` 硬门禁）

在启动耿鬼规模化建模与全量特效前，必须先以 **皮卡丘 3D 视觉原型** 通过以下独立人工验收（详细量化标准见 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md#四m2-3d-视觉原型人工验收rubric)）：

- 产出 **8 角度静态截图**（正/背/左/右/45°前左/45°前右/俯视/仰视）与 **纯黑剪影辨识图**；
- 产出可交互 **360° 轨道预览页**（支持深色/浅色/复杂壁纸背景切换检查边缘描边融合度）；
- 演示全部必备动作（待机、行走、摸头、生气、蓄力、技能释放）与 8 组面部表情；
- 产出 **1:1 真实桌面尺寸对比图**（`160px` / `200px` / `240px` @ `100%` / `125%` / `150%` DPI）；
- 附带实测 **三角面数、Draw Calls、FPS 与 WebView2 GPU/RAM 增量数据**。
