# 03. 在席检测、智能提醒验收与干预策略规格

> **权威范围**：零隐私 Win32 在席状态机与置信度模型、`PlatformAdapter` Trait 与 Linux `MockPlatformAdapter`、提醒规则与 5 类核验状态、5 档干预模式、快照回滚与紧急解除机制。  
> **关联文档**：权限网关、UIPI 不得自动升级与锁屏 Opt-In 规则见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)；3D 技能与休息遮罩视觉表现见 [04-3d-pet-vfx-and-ui.md](./04-3d-pet-vfx-and-ui.md)；自主情绪如何消费在席事件见 [08-skills-and-behavior-system.md](./08-skills-and-behavior-system.md)。

---

## 一、零隐私在席检测状态机（`crates/pet-presence`）`[V1-Must]`

### 1.1 允许采集的信号边界（零隐私侵入）

| 信号源（Windows Win32） | 用途 | 隐私说明 |
| :--- | :--- | :--- |
| `GetLastInputInfo` | 计算键鼠空闲毫秒数 `idle_ms` | 仅取最后输入时间戳，**不**记录按键内容或鼠标轨迹坐标 |
| `WTSRegisterSessionNotification` | 监听 `WTS_SESSION_LOCK` / `WTS_SESSION_UNLOCK` | 纯会话状态枚举 |
| `WM_POWERBROADCAST` / `RegisterPowerSettingNotification` | 监听休眠/唤醒与显示器开关 | 纯电源事件 |
| WASAPI Audio Session Peak / State (`IAudioSessionEnumerator`) | 判断是否有音视频活跃播放，避免看长视频时误判离席 | 仅取布尔/峰值强度，**不**读取进程名、音频内容或标题 |
| `SHQueryUserNotificationState` | 检测 D3D 全屏游戏、演示模式（Focus Assist/DND） | 仅取状态枚举，**不**抓取前台窗口标题/URL/截屏 |

**明确禁止**：摄像头视觉在席检测、蓝牙外设扫描、前台窗口标题或浏览器 URL 采集、键盘钩子内容监听。

### 1.2 7 状态置信度模型与诚实性原则

> **在席诚实性不变量（Presence Honesty Invariant）**：键鼠静默**绝不**等同于物理确认“已离席”、“已站起来走动”、“已喝水”或“已完成护眼”。静默最多产出 `system_inferred` 推断与置信度数值，绝不能伪装为 `user_confirmed`。

| 状态（`PresenceState`） | 默认置信度区间 | 触发条件与滞回时间（Hysteresis） |
| :--- | :--- | :--- |
| `Present` | `0.90–0.98` | `idle_ms < 30_000` 且未锁屏/未休眠 |
| `LikelyPresent` | `0.60–0.80` | `30_000 <= idle_ms < 300_000` 且（无音频时 `< 120_000`；或检测到活跃音视频播放 `audio_active = true` 时最长维持 `1_800_000`） |
| `LikelyAway` | `0.60–0.75` | 未锁屏、`audio_active = false` 且 `120_000 <= idle_ms < 300_000` |
| `Away` | `0.80–0.88` | 未锁屏、`audio_active = false` 且 `idle_ms >= 300_000`（连续 5 分钟无输入无音频；仍低于 `0.95` 因无法证明物理人不在屏幕前） |
| `Locked` | `0.95` | 收到 `WTS_SESSION_LOCK`（高置信度确认电脑被锁，但不等同于人走远了） |
| `Suspended` | `0.98` | 系统进入睡眠/休眠 |
| `Unknown` | `0.00` | Win32 API 采样失败、刚从休眠/锁屏恢复的前 `10s` 宽限期、音视频传感器异常或应用刚启动尚未完成首轮采样 |

**状态防抖**：状态切换除 `Locked`/`Suspended`/从 `Away` 恢复为 `Present`（立即切换）外，其他上升空闲迁移需连续稳定 2 个采样周期（默认采样间隔 `1s`），避免瞬时音频间隙导致抖动。

---

## 二、`PlatformAdapter` Trait 与 Linux `MockPlatformAdapter` `[V1-Must]`

所有 OS 原生操作集中收敛至 `crates/pet-platform`，严禁在其他 Crate 直接调用 `windows` API：

```rust
// crates/pet-platform/src/adapter.rs
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresenceSignals {
    pub idle_ms: Option<u64>,
    pub session_locked: Option<bool>,
    pub display_off: Option<bool>,
    pub suspended: Option<bool>,
    pub audio_active: Option<bool>,
    pub fullscreen_or_presentation: Option<bool>,
    pub sampled_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorRect {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub work_area_height: u32, // 扣除任务栏后的高度
    pub dpi_scale: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeSnapshot {
    pub master_scalar: f32, // 0.0..=1.0
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub handle_token: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("insufficient privilege (UIPI): cannot control elevated window")]
    PrivilegeInsufficientUipi,
    #[error("unsupported on current platform: {0}")]
    Unsupported(&'static str),
    #[error("sensor unavailable: {0}")]
    SensorUnavailable(String),
    #[error("os api failed: {0}")]
    OsFailure(String),
}

#[async_trait]
pub trait PlatformAdapter: Send + Sync {
    async fn sample_presence(&self) -> Result<PresenceSignals, PlatformError>;
    async fn list_monitors(&self) -> Result<Vec<MonitorRect>, PlatformError>;

    // 系统干预（均须先经 PermissionGateway 鉴权并先保存快照）
    async fn get_master_volume(&self) -> Result<VolumeSnapshot, PlatformError>;
    async fn set_master_volume(&self, level: f32, muted: bool) -> Result<(), PlatformError>;
    async fn media_play_pause(&self) -> Result<(), PlatformError>;
    /// 非管理员进程遇管理员前景窗口必须返回 Err(PlatformError::PrivilegeInsufficientUipi)
    async fn minimize_foreground_window(&self) -> Result<WindowSnapshot, PlatformError>;
    async fn restore_window(&self, snap: &WindowSnapshot) -> Result<(), PlatformError>;
    async fn lock_workstation(&self) -> Result<(), PlatformError>;
    async fn send_toast(&self, title: &str, body: &str) -> Result<(), PlatformError>;

    // 开机自启（仅写入 HKCU\...\Run，禁止提权）
    async fn set_autostart(&self, enabled: bool) -> Result<(), PlatformError>;
    async fn get_autostart(&self) -> Result<bool, PlatformError>;

    // 受控子进程（Windows 挂载 Job Object; Linux 使用 process_group）
    async fn run_sandboxed_command(
        &self,
        spec: SandboxedProcessSpec,
        cancel: CancellationToken,
    ) -> Result<SandboxedProcessOutput, PlatformError>;
}
```

### 2.1 Linux `MockPlatformAdapter` 定位与红线

- 用途：在 Linux 开发环境与 CI 中驱动 `pet-presence`、`pet-agent`、`pet-providers`、`pet-mcp` 自动化测试（提供虚拟时钟、脚本化 `idle_ms`、模拟锁屏/休眠/音频/全屏游戏、`inject_uipi_error(true)` 注入高权限窗口失败场景）。
- **硬红线**：生产构建（Windows release）必须编译 `Win32PlatformAdapter`；Linux Mock 通过**不能**替代 `M1` 与 `M9` 的 Windows 真机验收。

---

## 三、智能提醒规则与 5 类核验模型 `[V1-Must]`

### 3.1 统一核验分类（`VerificationClass`）

| 枚举值 | 含义 | 可否算作“已完成” |
| :--- | :--- | :--- |
| `user_confirmed` | 用户显式点击确认按钮、语音或文字回复确认 | 是（最高权威） |
| `system_inferred` | 系统依据键鼠持续静默/锁屏时长等间接信号推测达成，附置信度 | 仅可表述为“系统推测已休息/离开（待确认）”，**禁止**宣称为“已确认站立走动” |
| `countdown_completed` | 护眼/强制休息遮罩倒计时完整走完且未被跳过 | 仅确认“遮罩倒计时完成”，**不**断言用户眼睛物理望远 |
| `skipped` | 用户点击紧急跳过或按下紧急解除热键 | 否（记录逃避/跳过日志，并诚实入库） |
| `unverifiable` | 超时无人理会、传感器处于 `Unknown` 或工具无法回读验证 | 否（严禁谎报成功） |
| `not_applicable` | 纯查询或纯动画反馈类无需物理核验的步骤 | 按工具语义判定 |

### 3.2 核心提醒类型与验收剧本

| 提醒类型 | 默认调度举例 | 验收机制与反摸鱼逻辑 | 最终核验分类 |
| :--- | :--- | :--- | :--- |
| **喝水 (`drink_water`)** | 每 60 分钟（仅在非 `Away`/`Locked`/`Suspended` 累计活跃时长时触发） | 气泡/通知提供“喝过了”、“稍后提醒 ▾（5/10/30/60 分钟）”、“跳过”；延期暂停升级且不计完成或跳过，点击或文字回复记入饮水账本 | 确认 -> `user_confirmed`；延期 -> 取消本次未完成运行并按目标时间重排（`verification_class = NULL`）；忽略超时 -> `unverifiable`；跳过 -> `skipped` |
| **站起来走一走 (`stand_up`)** | 累计坐姿活跃满 45–60 分钟（`Away`/`Locked` 超阈值清零重计） | 启动休息观察窗口（如 3 分钟）：期间若检测到**活跃键鼠输入（反证）**，抓包吐槽并按模式重置计时或升一档特效；若连续静默/锁屏达标，在用户回来时弹轻气泡询问确认 | 键鼠持续静默达标 -> `system_inferred`（用户再点“确实起来了”升级为 `user_confirmed`）；传感器 `Unknown` -> `unverifiable`；跳过 -> `skipped` |
| **看远处护眼 (`look_away`)** | 每 20 分钟活跃（20-20-20 法则，20 秒） | 弹出半透明护眼倒计时遮罩（显示明确紧急跳过按钮与热键提示）；若处于全屏游戏/演示模式则自动降级为温和气泡 | 走完倒计时 -> `countdown_completed`；点跳过/紧急退出 -> `skipped` |
| **通用自然语言任务 (`custom_schedule` / `custom_condition`)** | 用户提示词动态生成 | 由 `AgentRuntime` 解析为结构化 `Rule` JSON，入库后回查核验；到点执行绑定动作并走 `VerificationGate` | 依据工具 `VerificationSpec` 判定 |

### 3.3 智能调度：延期、工作时段、一键暂停、合并与原地编辑 (`v0.4.0`)

- **延期提醒（Snooze）**：未进入 `system_inferred` 的活动提醒均支持延期 `5` / `10` / `30` / `60` 分钟。延期会立即回滚当前激活的干预快照、暂停本次升级阶梯，并以 `status = 'cancelled', verification_class = NULL` 结束原运行（不计入已完成或已跳过），将规则的 `snooze_until_ms` 与 `next_due_ms` 设为目标时间（一次性规则亦保持启用直至延期到期）。
- **工作时段（`work_schedule`）**：每条规则可在 `schedule_json.work_schedule` 配置 ISO 星期（`1=周一`..`7=周日`）与最多 6 段不重叠的本地分钟区间（如工作日 `09:00–12:00`、`14:00–18:30`）。非工作时段内不累计活跃时长、不触发新提醒，且下一次提醒时间会自动跳过午休与周末。
- **一键暂停**：支持暂停 `30 分钟`、`2 小时`、`今天剩余时间`（精确至本地次日 `00:00`），状态持久化于 `config/reminder-pause.json`。暂停期间立即回滚当前干预并停止累计/触发（未确认项保持 `verification_class = NULL`），到期自动恢复，亦可在面板或托盘菜单随时手动恢复。
- **提醒合并**：同时到期或 2 分钟窗口内即将到期的同类可合并健康提醒会收敛为同一张“休息一下吧！”卡片；`[开始休息]` 仅在经 `PermissionGateway` 允许时启动护眼遮罩并重开久坐观察窗口，绝不将饮水或久坐直接标为已完成。每项任务保持独立的 `Task`、`TaskRun` 与 `VerificationClass` 记录。
- **内置规则原地编辑**：支持 `ReminderEdit::Update` 直接更新既有内置规则的间隔、标题与工作时段，保留原规则 `id` 与历史核验统计。

---

## 四、可配置干预模式与升级梯度 `[V1-Must]`

### 4.1 升级阶梯（Escalation Rungs）

| 阶梯 | 名称 | 具体动作 | 风险等级 |
| :--- | :--- | :--- | :--- |
| `R0` | 轻柔提醒 | 宠物小动作 + 头顶气泡 + 轻量状态徽标 | `L0` |
| `R1` | 互动催促 | 宠物贴边/小跑 + Web Audio 轻提示音 + 系统 Toast | `L0` / `L1` |
| `R2` | 视觉纠缠与招牌技能 | 宠物贴脸追鼠标 + 全屏透明**点击穿透**技能特效（十万伏特/鬼火）+ TTS 播报（若启用） | `L1` |
| `R3` | 柔性环境干预 | 半透明可跳过休息/护眼遮罩，**或**临时将主音量调低 50%/暂停媒体（先拍快照），**或**最小化非管理员前景窗口（仅 `strict`/`self_discipline`） | `L1` |
| `R4` | 锁屏强干预 | 触发 Windows `LockWorkStation` | **`L1-OptIn`（默认永久关闭，须用户单独显式授权）** |

### 4.2 5 档预设干预模式 + 自定义策略

| 模式 ID | 名称 | 宽限期（每阶） | 允许最高阶梯 | 反摸鱼抓包 | 最小化窗口 | 锁屏 (`R4`) |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| `gentle` | 温柔 | 10 分钟 | `R1` | 关闭（仅记录） | 否 | 禁止 |
| `standard` | **标准（默认）** | 5 分钟 | `R3`（仅遮罩/轻降音量） | 温和提醒（不重置） | 否 | 禁止 |
| `strict` | 严格 | 3 分钟 | `R3`（含最小化非提权窗口） | 重置倒计时 + 吐槽 | 允许（遇 UIPI 仅向下退化） | 禁止（除非单独授权且切换至自律） |
| `self_discipline` | 自律 | 90 秒 | `R4`（**仅在已显式完成锁屏 Opt-In 授权时**，否则封顶 `R3`） | 重置倒计时 + 升阶特效 | 允许（遇 UIPI 仅向下退化） | 默认关，单独授权后开 |
| `dnd` | 勿扰 | — | 无弹窗（仅静默记录徽标） | 关闭 | 否 | 禁止 |
| `custom` | 自定义 | 用户配置 | 用户配置（受 `L1-OptIn` 强制门控） | 可选 | 可选 | 仍受 `L1-OptIn` 门控 |

### 4.3 专注模式/全屏游戏自动降级 & UIPI 禁止升级铁律

1. **全屏游戏/演示模式检测**（`SHQueryUserNotificationState`）：自动将本次干预压低至 `R0` 温和托盘角标/延迟提醒（不弹全屏特效、不抢焦点、不降音量、渲染器降为 `0 FPS`），待退出全屏后再补记或轻提醒。
2. **权限不足禁止自动升级（铁律）**：
   - 当 `strict` 或 `self_discipline` 尝试 `R3` 最小化窗口收到 `PlatformError::PrivilegeInsufficientUipi` 时，系统**严禁**自动升级为全屏阻塞遮罩或锁屏！
   - 合法降级路径：仅允许向下退化至已授权的非阻塞方式（`R2` 点击穿透特效 + `R1` 气泡/Toast），并在审计与气泡中坦白说明“当前窗口权限较高，已改为温和提醒”。

---

## 五、系统状态快照、紧急解除与异常退出恢复 `[V1-Must]`

1. **干预前快照（`intervention_snapshots`）**：执行 `volume_adjust`、`media_pause`、`window_minimize`、`rest_overlay` 前，必须先将原始状态持久化写入 SQLite `intervention_snapshots`（`restored = 0`）。
2. **全局紧急解除热键**：默认 `Ctrl+Alt+Shift+Esc`（可自定义，防误触；且休息遮罩本身必须始终绘制可见的“紧急跳过”按钮）。按下后 200ms 内完成：
   - 取消当前 `TaskRun` 与 `CancellationToken`；
   - 立即销毁/隐藏 `vfx-overlay` 遮罩；
   - 终止 TTS 与 Web Audio 播放；
   - 按 `intervention_snapshots` 逆序还原音量、静音状态与被最小化窗口；
   - 记录 `verification_class = 'skipped'`，开启 15 分钟冷静期避免立即重新轰炸；
   - 弹出简短 Toast 确认“已紧急恢复系统状态”。
3. **异常退出与重启恢复**：每次应用启动时扫描 `intervention_snapshots WHERE restored = 0`：
   - 若记录类型为 `volume_adjust` 且距今 `< 6h`，自动尝试还原音量（若失败则写入诊断日志并提示用户）；
   - 将遗留的 `window_minimize` / `rest_overlay` 标记为 `restored = 1, restore_reason = 'app_restarted_cleanup'` 并提示用户；
   - 绝不让用户电脑在桌宠崩溃后永久留在静音或半屏遮罩状态。
