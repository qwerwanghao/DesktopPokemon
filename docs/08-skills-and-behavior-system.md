# 08. 可扩展 Skills 系统与自主行为/情绪系统规格

> **权威范围**：`crates/pet-skills`（基于 `SKILL.md` 的发现、渐进按需加载、权限声明、启停与哈希信任管理）以及 `crates/pet-behavior`（零 Token 本地自主行为树、Utility AI、动态情绪/精力/亲密度/好奇心/无聊/注意力与冷却持久化）。  
> **关联文档**：安全与权限边界见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)；3D 动画与表情接口见 [04-3d-pet-vfx-and-ui.md](./04-3d-pet-vfx-and-ui.md)；数据库表结构见 [02-sqlite-memory-and-soul.md](./02-sqlite-memory-and-soul.md)。

---

## 一、可扩展 `SKILL.md` 技能系统（`crates/pet-skills`）`[V1-Must]`

### 1.1 技能发现路径

1. **内置技能目录**：随安装包只读分发的 `assets-builtin/skills/<skill-id>/SKILL.md`（首次启动登记为 `source = 'builtin'`, `trust_level = 'trusted'`，仍受 `PermissionGateway` 制约）。
2. **用户自定义技能目录**：`%LOCALAPPDATA%\DesktopPokemonPet\skills/<skill-id>/SKILL.md`（登记为 `source = 'user_local'`，首次发现默认 `trust_level = 'untrusted'`, `enabled = 0`，需用户审阅后启用）。
3. **路径安全**：拒绝符号链接越界、拒绝 `..` 路径穿越、拒绝非 UTF-8 或体积超过 `128 KB` 的 `SKILL.md`。**严禁**发现或自动执行技能目录下的任何 `.exe` / `.ps1` / `.bat` / `.sh` 脚本或二进制。

### 1.2 `SKILL.md` 标准格式规范

```markdown
---
id: health-hydration-coach
name: 科学饮水督导
version: 1.0.0
min_app_version: 0.1.0
description: 根据用户作息与当日已核验饮水记录，动态规划饮水提醒并做温和/毒舌复盘。
triggers:
  - 喝水
  - 饮水计划
  - 今天喝了多少水
required_tools:
  - memory_get_health_stats
  - rule_create_or_update
requested_permissions:
  - L0
  - L1:bubble_and_toast
max_risk_level: L1
preferred_route_tier: fast_banter
pet_compatibility:
  - "*"
---

## 执行流程
1. 调用 `memory_get_health_stats` 获取今日已 `user_confirmed` 的饮水次数与时间分布。
2. 若用户要求创建新规则，构建 `drink_water` 类型规则 JSON，并通过 `rule_create_or_update` 写入后核验回查。
3. 未经用户明确确认喝水，严禁写入已饮水事件（只能记录提醒已发出）。

## 回复风格要求
- 遵循当前出战宝可梦 `soul.md` 人格；
- 数据不足时坦白说明“暂无今日记录”。
```

### 1.3 渐进式按需加载（Progressive Disclosure）

为大幅压缩常驻 Prompt Token 消耗，技能系统分三阶段按需加载：

| 阶段 | 时机 | 加载内容 | Token 策略 |
| :--- | :--- | :--- | :--- |
| **Stage 1（索引层）** | 应用启动 / 技能热重载 | 仅解析 Frontmatter 的 `id`、`name`、`description`、`triggers`（每条约 40–60 Tokens） | 仅启用且可信的技能进入路由索引 |
| **Stage 2（激活层）** | 命中触发词或 Agent 明确选择技能 | 读取完整 `SKILL.md` 正文，校验 `required_tools` 是否存在、校验 `requested_permissions` 与 `trust_level` | 未授权/篡改技能立即拦截，绝不注入提示词 |
| **Stage 3（按需参考层）** | 正文执行中显式请求附带资料 | 按受限白名单路径读取同目录 `references/*.md` 或 `templates/*.json`（单文件 `<= 32 KB`） | 用完即弃，不长期滞留上下文 |

### 1.4 信任管理、哈希防篡改与网关零旁路

1. **信任状态机**：
   - `untrusted`（新发现用户技能 / 内容哈希变更）：不可被 Agent 激活，仅在 Dashboard 列出待审阅项。
   - `reviewed`（用户阅读了声明工具、权限与正文后允许试用）：每次执行仍按真实风险级别走 `PermissionGateway`（L2 逐次弹窗）。
   - `trusted`（用户确认长期信任）：允许自动匹配 Stage 2 加载，但**同样不得绕过 `PermissionGateway`**（若某技能声明了 `L2` 工具，仍须具备对应的用户 `permission_grants` 或实时弹窗审批）。
2. **SHA-256 篡改自动降级**：每次扫描或加载前计算 `SKILL.md`（及被引用 `references/`）的 SHA-256；一旦与 `skills_registry.content_sha256` 不符，**自动**将 `trust_level` 重置为 `untrusted`、暂停自动激活并写入 `audit_events(category='skill', severity='warn')`。
3. **启停控制**：Dashboard 支持单技能一键启用/禁用、查看声明工具与权限差异、重置信任、以及导入/导出（导出仅含纯文本 Markdown/JSON）。

### 1.5 V1 内置示例技能（`[V1-Must]`）

- `health-hydration-coach`（饮水统计与目标调整）
- `posture-break-enforcer`（久坐节律规划与反摸鱼记录复盘）
- `eye-care-20-20-20`（护眼间隔自定义与跳过率复盘）
- `daily-focus-recap`（调用只读 SQL 汇总今日提醒达成率与拖延详情）

---

## 二、零 Token 自主行为与动态情绪系统（`crates/pet-behavior`）`[V1-Must]`

### 2.1 编译期零 Token 约束

- `pet-behavior` **禁止**依赖 `pet-providers` 或任何网络库；所有情绪漂移、精力消耗/恢复、环境响应、随机自主小动作与冷却逻辑均在本地 Rust 确定性节拍（`2s–5s` 或事件驱动）内执行，日常常驻消耗 **`0` LLM Token**。
- 当用户主动发起对话时，`pet-agent` 才将当前 `PetBehaviorSnapshot`（不超过 120 字符摘要）注入上下文，让宠物“带着当下的心情说话”。

### 2.2 动态状态向量（持久化至 `pet_state`）

| 维度 | 范围 | 演化机制 |
| :--- | :--- | :--- |
| **`valence`（效价）** | `-1.0..=1.0` | 正向事件（摸头、及时确认喝水/休息、聊天）上升；负向事件（反复跳过/摸鱼抓包、冷落过久）温和下降（带软底 `-0.6`，避免永久丧气） |
| **`arousal`（唤醒度）** | `0.0..=1.0` | 互动、提醒升级、释放技能时升高；深夜/安静待机/`Away` 时缓慢回落 |
| **`primary_emotion`** | 枚举 | 由 `(valence, arousal, energy, boredom)` 映射为 9 态：`happy` / `content` / `playful` / `mischievous` / `sleepy` / `bored` / `concerned` / `annoyed` / `proud` |
| **`energy`（精力）** | `0.0..=100.0` | 活跃漫步、追鼠标、放技能消耗精力；睡觉、`Away`、`Locked` 时每分钟稳步恢复 |
| **`bond_score`（亲密度）** | `0.0..=1000.0` | 互动、完成提醒与连续达成（`compliance_streak`）增长；反复欺骗/跳过轻微扣减（单日下限保护） |
| **`curiosity`（好奇心）** | `0.0..=100.0` | 用户刚回到电脑前、宠物长时间未看鼠标或切换新环境时升高，驱动“歪头探看/贴边观察” |
| **`boredom`（无聊度）** | `0.0..=100.0` | 用户 `Present` 且长时间未互动/未摸头时缓慢累计，超过阈值触发无害自主小动作 |
| **`attention`（注意力）** | `0.0..=100.0` | 衡量宠物当下是否处于关注用户的状态；全屏专注/勿扰时自动收敛为低打扰守候 |

**持久化节流**：内存状态实时更新，每 `60s` 或发生显著状态跃迁（摸头、提醒结算、切换宠物、退出前）批量刷盘至 SQLite `pet_state`，降低 SSD 写入与锁竞争。

### 2.3 环境反馈输入（仅消费零隐私事件）

- `PresenceState` + `confidence`（来自 `pet-presence`）；
- 本地时间段（清晨问候 / 午后犯困 / 深夜 23:30+ 催睡关切）；
- 专注/全屏游戏/勿扰状态（抑制主动蹦跳、关闭无谓动作音效、切换为安静低帧守候）；
- 近期提醒顺从连击 / 抓包逃避计数；
- 直接用户交互（摸头、拖拽、放开、双击、聊天、语音 PTT）。

### 2.4 行为树优先级与 Utility AI 冷却评分

```mermaid
flowchart TD
    T["Behavior Tick (2s-5s, 0 Token)"] --> P1{"勿扰 / 全屏游戏 / 隐藏?"}
    P1 -- 是 --> ACT_QUIET["安静守候 / 0 FPS 暂停\n(不发声不打扰)"]
    P1 -- 否 --> P2{"正在执行提醒或技能干预?"}
    P2 -- 是 --> ACT_INT["服从提醒导演指令\n(让位 R0-R4 表演)"]
    P2 -- 否 --> P3{"收到直接用户交互?"}
    P3 -- 是 --> ACT_REACT["立即响应摸头/拖拽/悬停/聊天"]
    P3 -- 否 --> P4{"精力 < 20 或深夜长时间无互动?"}
    P4 -- 是 --> ACT_SLEEP["进入打哈欠 -> 睡觉低帧状态"]
    P4 -- 否 --> P5{"Utility Scorer\n(过滤冷却中与超日上限动作)"}
    P5 -- 得分 >= 阈值 --> ACT_AUTO["触发随机自主行为\n(漫步/伸懒腰/探鼠标/物种彩蛋)"]
    P5 -- 低于阈值 --> ACT_IDLE["保持自然呼吸 Idle"]
```

### 2.5 自主行为目录与冷却约束

| 行为 ID | 触发倾向 | 冷却时间（`cooldowns_json`） | 每日上限 | 表现与物种差异 |
| :--- | :--- | :--- | :--- | :--- |
| `taskbar_wander` | `boredom > 40` & `energy > 35` | `8 min` | 20 | 沿任务栏工作区边缘小步漫步并停下张望 |
| `peek_cursor` | `curiosity > 55` & `Present` | `4 min` | 30 | 转头盯鼠标方向歪头（不遮挡、不抢焦点） |
| `stretch_yawn` | `energy < 55` 或久坐未动 | `12 min` | 15 | 伸懒腰/打哈欠动画 + `sleepy` 表情 |
| `species_spark_sneeze` | 皮卡丘专属 & `playful` | `15 min` | 10 | 脸颊轻闪小火花打个可爱喷嚏（无全屏闪） |
| `species_shadow_flicker` | 耿鬼专属 & `mischievous` | `15 min` | 10 | 坏笑后身体轻微半透明相位闪烁 0.8s |
| `welcome_back` | `Away`/`Locked` -> `Present` | `10 min` | — | 欢快跳起或坏笑冒泡（取自本地离线欢迎台词，0 Token） |
| `late_night_concern` | 本地时间 `>= 23:30` & `Present` | `45 min` | 3 | 睡眼惺忪轻气泡提醒早点休息（温和不强干预） |

### 2.6 状态 -> 前端渲染指令契约

后端向 `pet-stage` 推送轻量 `BehaviorDirective`（`animation_state`、`expression`、`sfx_id?`、`bubble_text?`、`target_offset_x?`、`target_fps_tier`），前端仅做插值表现与音效播放，**不反向持有业务状态真值**。
