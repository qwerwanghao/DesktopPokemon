# 02. SQLite 记忆引擎、只读 SQL 沙箱与 `soul.md` 人格规格

> **v0.5.0 架构变更声明**：自 `v0.5.0` 起，AI 长期记忆浏览/搜索/冲突管理 API（`memory.rs`）、向量检索预留（`semantic.rs`）、只读 SQL 沙箱（`sandbox.rs`）与本地 `soul.md` 文件监听/解析器（`soul.rs`）已从 `pet-memory` 移除；人格 `SOUL.md` 与记忆文件（`MEMORY.md` / `USER.md`）改由 Hermes profile 目录托管（由 `pet-hermes::persona` 按 `profiles.list` 返回的规范路径执行无符号链接/防路径穿越校验与原子写回，记忆重置调用 `hermes [-p <profile>] memory reset --yes --target <all|memory|user>`）。**向后兼容保证**：`migrations/0001_init.sql` 原样保留且校验和不变，打开既有 `v0.4.0` `memory.db` 不会删除 `memories`、`skills_registry`、`provider_usage_ledger` 等历史表，提醒规则、`task_runs`、今日统计（含 `today_completed_reminders` 供反向 MCP 只读查询）、`presence_sessions`、`intervention_snapshots`、`pet_state`、`audit_events`、`permission_grants` 与备份/恢复能力 100% 保留。轻量离线提醒台词库已收敛为纯静态模块 `pet-memory::dialogue`（皮卡丘、耿鬼、枫糖），并新增脱敏核心表导出 `MemoryDb::export_core_data()`。下文 DDL 作为现行兼容基线继续有效。
>
> **权威范围**：SQLite 配置、完整初始 DDL（`0001_init.sql`）、FTS5 索引、独立只读连接 + Authorizer 沙箱规范、长期记忆全生命周期、备份/导出/删除、`soul.md` 规范与双主角默认人设。  
> **关联文档**：隐私分级与远程发送脱敏规则见 [06-security-privacy-and-permissions.md](./06-security-privacy-and-permissions.md)；数据库迁移与发布恢复见 [07-testing-performance-and-release.md](./07-testing-performance-and-release.md)。

---

## 一、存储引擎与读写分离双轨架构 `[V1-Must]`

1. **物理路径与连接 PRAGMA**：
   - 路径：`%LOCALAPPDATA%\DesktopPokemon\data\memory.db`
   - 写连接（单例 `Mutex` 队列，串行防锁竞争）：
     ```sql
     PRAGMA journal_mode = WAL;
     PRAGMA synchronous = NORMAL;
     PRAGMA foreign_keys = ON;
     PRAGMA busy_timeout = 5000;
     PRAGMA temp_store = MEMORY;
     PRAGMA cache_size = -16000; -- ~16 MB
     ```
   - 读连接池（最多 2 个常规只读连接，外加 **1 个独立隔离的 Agent 沙箱只读连接**）。
   - 编译要求：`rusqlite` 启用 `bundled` + `modern_sqlite`（确保内含 FTS5 与 `sqlite3_set_authorizer` 支持，不依赖宿主系统 SQLite DLL 版本）。
2. **双轨访问纪律**：
   - **写路径（强类型 Rust Repository）**：所有 `INSERT`/`UPDATE`/`DELETE` 与审计轨迹（`tasks`、`task_runs`、`tool_calls`、`memories`、`rules`、`presence_sessions`、`pet_state`）仅允许通过参数化预编译语句写入。Agent **绝无**原始 SQL 写权限。
   - **读路径**：
     - 常用语义查询工具：`memory_search`（FTS5 + 过滤）、`memory_get_recent_tasks`、`memory_get_task_detail`、`memory_get_health_stats`。
     - 受限只读 SQL 工具：`memory_sql_query`（允许 Agent 按 Schema 编写精确 `SELECT`，跨表关联回忆当时完成任务的全部细节）。

---

## 二、完整初始 DDL（`migrations/0001_init.sql`）

以下 DDL 为 V1 初始基线（所有时间戳统一采用 Unix epoch 毫秒 `INTEGER`，布尔值采用 `0/1` `INTEGER`）：

```sql
-- 0001_init.sql — DesktopPokemon V1 Initial Schema

CREATE TABLE IF NOT EXISTS schema_migrations (
    version         INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    checksum_sha256 TEXT NOT NULL,
    applied_at_ms   INTEGER NOT NULL
);

-- 1. 宠物注册表（V1 单宠激活，结构预留多宠同屏槽位 [Future]）
CREATE TABLE IF NOT EXISTS pets (
    pet_id            TEXT PRIMARY KEY,          -- e.g. 'pikachu', 'gengar'
    display_name      TEXT NOT NULL,
    render_mode       TEXT NOT NULL CHECK (render_mode IN ('procedural', 'glb')),
    pack_path         TEXT NOT NULL,
    soul_path         TEXT NOT NULL,
    soul_sha256       TEXT NOT NULL,
    is_active         INTEGER NOT NULL DEFAULT 0 CHECK (is_active IN (0, 1)),
    slot_index        INTEGER NOT NULL DEFAULT 0, -- 预留多宠槽位 [Future]
    enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    created_at_ms     INTEGER NOT NULL,
    updated_at_ms     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_pets_active ON pets(is_active) WHERE is_active = 1;

-- 2. 分宠动态状态与关系账本（由 pet-behavior 零 Token 维护）
CREATE TABLE IF NOT EXISTS pet_state (
    pet_id                TEXT PRIMARY KEY REFERENCES pets(pet_id) ON DELETE CASCADE,
    valence               REAL NOT NULL DEFAULT 0.35 CHECK (valence BETWEEN -1.0 AND 1.0),
    arousal               REAL NOT NULL DEFAULT 0.45 CHECK (arousal BETWEEN 0.0 AND 1.0),
    primary_emotion       TEXT NOT NULL DEFAULT 'content',
    energy                REAL NOT NULL DEFAULT 80.0 CHECK (energy BETWEEN 0.0 AND 100.0),
    bond_score            REAL NOT NULL DEFAULT 100.0 CHECK (bond_score BETWEEN 0.0 AND 1000.0),
    curiosity             REAL NOT NULL DEFAULT 50.0 CHECK (curiosity BETWEEN 0.0 AND 100.0),
    boredom               REAL NOT NULL DEFAULT 15.0 CHECK (boredom BETWEEN 0.0 AND 100.0),
    attention             REAL NOT NULL DEFAULT 60.0 CHECK (attention BETWEEN 0.0 AND 100.0),
    compliance_streak     INTEGER NOT NULL DEFAULT 0,
    cheat_count_7d        INTEGER NOT NULL DEFAULT 0,
    cooldowns_json        TEXT NOT NULL DEFAULT '{}',
    last_interaction_ms   INTEGER,
    updated_at_ms         INTEGER NOT NULL
);

-- 3. 长期记忆表（含共享事实与分宠主观印象，含全生命周期字段）
CREATE TABLE IF NOT EXISTS memories (
    id                  TEXT PRIMARY KEY,          -- UUIDv7
    scope               TEXT NOT NULL CHECK (scope IN ('shared_user', 'pet_private')),
    pet_id              TEXT REFERENCES pets(pet_id) ON DELETE SET NULL, -- shared_user 时可为 NULL
    category            TEXT NOT NULL CHECK (category IN (
                            'preference', 'fact', 'habit', 'health_event',
                            'task_lesson', 'impression', 'grudge', 'bond_milestone'
                        )),
    subject_key         TEXT,                      -- 规范化主题键，用于冲突检测与合并，如 'user.water_goal_ml'
    content             TEXT NOT NULL,
    source_type         TEXT NOT NULL CHECK (source_type IN (
                            'user_explicit', 'user_correction', 'chat_extract',
                            'task_audit', 'presence_inferred', 'manual_import'
                        )),
    source_ref          TEXT,                      -- 关联 conversation_id / task_run_id / rule_id
    sensitivity_level   TEXT NOT NULL DEFAULT 'normal' CHECK (sensitivity_level IN ('normal', 'local_only', 'restricted')),
    confidence          REAL NOT NULL DEFAULT 0.7 CHECK (confidence BETWEEN 0.0 AND 1.0),
    importance          REAL NOT NULL DEFAULT 0.5 CHECK (importance BETWEEN 0.0 AND 1.0),
    decay_score         REAL NOT NULL DEFAULT 1.0 CHECK (decay_score BETWEEN 0.0 AND 1.0),
    access_count        INTEGER NOT NULL DEFAULT 0,
    last_accessed_ms    INTEGER,
    pinned              INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    user_corrected      INTEGER NOT NULL DEFAULT 0 CHECK (user_corrected IN (0, 1)),
    dedup_hash          TEXT NOT NULL,             -- 归一化内容 SHA-256 前 32 hex
    merged_into_id      TEXT REFERENCES memories(id) ON DELETE SET NULL,
    supersedes_id       TEXT REFERENCES memories(id) ON DELETE SET NULL,
    conflict_status     TEXT NOT NULL DEFAULT 'none' CHECK (conflict_status IN ('none', 'unresolved', 'resolved_by_user', 'superseded')),
    expires_at_ms       INTEGER,
    status              TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'archived', 'deleted_tombstone')),
    created_at_ms       INTEGER NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_memories_scope_status ON memories(scope, status, pet_id);
CREATE INDEX IF NOT EXISTS idx_memories_subject ON memories(subject_key, status);
CREATE INDEX IF NOT EXISTS idx_memories_dedup ON memories(dedup_hash) WHERE status = 'active';
CREATE INDEX IF NOT EXISTS idx_memories_expiry ON memories(expires_at_ms) WHERE status = 'active' AND pinned = 0;

-- 4. 对话与消息
CREATE TABLE IF NOT EXISTS conversations (
    id              TEXT PRIMARY KEY,
    pet_id          TEXT NOT NULL REFERENCES pets(pet_id),
    title           TEXT,
    channel         TEXT NOT NULL CHECK (channel IN ('spotlight', 'bubble', 'dashboard', 'voice_ptt')),
    started_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id                  TEXT PRIMARY KEY,
    conversation_id     TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    role                TEXT NOT NULL CHECK (role IN ('user', 'assistant', 'system')),
    content_redacted    TEXT NOT NULL,             -- 落盘前已过 Redactor
    route_tier          TEXT,                      -- local_deterministic | fast_banter | strong_planner
    provider_id         TEXT,
    token_input         INTEGER DEFAULT 0,
    token_output        INTEGER DEFAULT 0,
    is_offline_fallback INTEGER NOT NULL DEFAULT 0 CHECK (is_offline_fallback IN (0, 1)),
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_conv_time ON messages(conversation_id, created_at_ms);

-- 5. 提醒与自动化规则
CREATE TABLE IF NOT EXISTS rules (
    id                  TEXT PRIMARY KEY,
    rule_type           TEXT NOT NULL CHECK (rule_type IN ('drink_water', 'stand_up', 'look_away', 'custom_schedule', 'custom_condition')),
    title               TEXT NOT NULL,
    description         TEXT,
    schedule_json       TEXT NOT NULL,             -- interval / cron / presence condition
    verification_json   TEXT NOT NULL,             -- 验收标准（静音分钟/倒计时秒/点击确认）
    intervention_mode   TEXT,                      -- NULL 表示跟随全局默认模式
    max_escalation_rung INTEGER NOT NULL DEFAULT 2,
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_triggered_ms   INTEGER,
    next_due_ms         INTEGER,
    created_by          TEXT NOT NULL DEFAULT 'user',
    created_at_ms       INTEGER NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rules_due ON rules(enabled, next_due_ms);

-- 6. 任务、执行运行与工具调用审计
CREATE TABLE IF NOT EXISTS tasks (
    id                  TEXT PRIMARY KEY,
    idempotency_key     TEXT UNIQUE,
    origin              TEXT NOT NULL CHECK (origin IN ('user_prompt', 'rule_trigger', 'voice_ptt', 'skill', 'recovery')),
    rule_id             TEXT REFERENCES rules(id) ON DELETE SET NULL,
    pet_id              TEXT REFERENCES pets(pet_id) ON DELETE SET NULL,
    goal                TEXT NOT NULL,
    status              TEXT NOT NULL CHECK (status IN (
                            'pending', 'running', 'awaiting_permission', 'verifying',
                            'completed', 'completed_with_fallback', 'failed', 'cancelled', 'interrupted'
                        )),
    verification_class  TEXT CHECK (verification_class IN (
                            'user_confirmed', 'system_inferred', 'countdown_completed',
                            'skipped', 'unverifiable', 'not_applicable'
                        )),
    created_at_ms       INTEGER NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tasks_status_time ON tasks(status, updated_at_ms DESC);

CREATE TABLE IF NOT EXISTS task_runs (
    id                  TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    attempt_no          INTEGER NOT NULL DEFAULT 1,
    plan_json           TEXT,                      -- 序列化 TaskPlan（含验证规格）
    status              TEXT NOT NULL CHECK (status IN (
                            'running', 'awaiting_permission', 'verifying',
                            'completed', 'completed_with_fallback', 'failed', 'cancelled', 'interrupted'
                        )),
    verification_class  TEXT CHECK (verification_class IN (
                            'user_confirmed', 'system_inferred', 'countdown_completed',
                            'skipped', 'unverifiable', 'not_applicable'
                        )),
    verification_detail TEXT,
    escalation_rung     INTEGER NOT NULL DEFAULT 0,
    error_code          TEXT,
    error_message       TEXT,
    started_at_ms       INTEGER NOT NULL,
    finished_at_ms      INTEGER
);
CREATE INDEX IF NOT EXISTS idx_task_runs_task ON task_runs(task_id, attempt_no DESC);

CREATE TABLE IF NOT EXISTS tool_calls (
    id                  TEXT PRIMARY KEY,
    task_run_id         TEXT NOT NULL REFERENCES task_runs(id) ON DELETE CASCADE,
    step_id             TEXT NOT NULL,
    idempotency_key     TEXT UNIQUE,
    tool_id             TEXT NOT NULL,
    risk_level          TEXT NOT NULL CHECK (risk_level IN ('L0', 'L1', 'L1_OPT_IN', 'L2')),
    args_redacted_json  TEXT NOT NULL,
    permission_decision TEXT NOT NULL CHECK (permission_decision IN ('allowed', 'approved_once', 'approved_rule', 'denied', 'downgraded')),
    status              TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'cancelled', 'skipped')),
    output_summary_json TEXT,                      -- 已脱敏且长度受限
    verified            INTEGER NOT NULL DEFAULT 0 CHECK (verified IN (0, 1)),
    verification_class  TEXT CHECK (verification_class IN (
                            'user_confirmed', 'system_inferred', 'countdown_completed',
                            'skipped', 'unverifiable', 'not_applicable'
                        )),
    verification_note   TEXT,
    duration_ms         INTEGER,
    error_code          TEXT,
    started_at_ms       INTEGER NOT NULL,
    finished_at_ms      INTEGER
);
CREATE INDEX IF NOT EXISTS idx_tool_calls_run ON tool_calls(task_run_id, started_at_ms);
CREATE INDEX IF NOT EXISTS idx_tool_calls_tool ON tool_calls(tool_id, started_at_ms DESC);

-- 7. 在席检测会话历史（零隐私：不含窗口标题/键击内容）
CREATE TABLE IF NOT EXISTS presence_sessions (
    id                  TEXT PRIMARY KEY,
    state               TEXT NOT NULL CHECK (state IN ('Present', 'LikelyPresent', 'LikelyAway', 'Away', 'Locked', 'Suspended', 'Unknown')),
    confidence          REAL NOT NULL CHECK (confidence BETWEEN 0.0 AND 1.0),
    evidence_json       TEXT NOT NULL,             -- idle_ms, audio_active, session_locked, focus_dnd
    started_at_ms       INTEGER NOT NULL,
    ended_at_ms         INTEGER
);
CREATE INDEX IF NOT EXISTS idx_presence_time ON presence_sessions(started_at_ms DESC);

-- 8. 干预前后系统状态快照（支持紧急热键回滚与崩溃恢复）
CREATE TABLE IF NOT EXISTS intervention_snapshots (
    id                  TEXT PRIMARY KEY,
    task_run_id         TEXT REFERENCES task_runs(id) ON DELETE SET NULL,
    action_type         TEXT NOT NULL CHECK (action_type IN ('volume_adjust', 'media_pause', 'window_minimize', 'rest_overlay')),
    before_state_json   TEXT NOT NULL,
    restored            INTEGER NOT NULL DEFAULT 0 CHECK (restored IN (0, 1)),
    restored_at_ms      INTEGER,
    restore_reason      TEXT,
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_snapshots_unrestored ON intervention_snapshots(restored) WHERE restored = 0;

-- 9. 敏感表（严禁向 Agent 只读 SQL 沙箱开放）
CREATE TABLE IF NOT EXISTS permission_grants (
    id                  TEXT PRIMARY KEY,
    scope_type          TEXT NOT NULL CHECK (scope_type IN ('tool', 'mcp_server', 'skill', 'lock_screen_opt_in', 'paid_fallback_opt_in', 'cli_template')),
    scope_pattern       TEXT NOT NULL,
    risk_level          TEXT NOT NULL,
    decision            TEXT NOT NULL CHECK (decision IN ('allow', 'deny')),
    note                TEXT,
    expires_at_ms       INTEGER,
    created_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS skills_registry (
    skill_id            TEXT PRIMARY KEY,
    source              TEXT NOT NULL CHECK (source IN ('builtin', 'user_local')),
    path                TEXT NOT NULL,
    version             TEXT NOT NULL,
    content_sha256      TEXT NOT NULL,
    enabled             INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    trust_level         TEXT NOT NULL DEFAULT 'untrusted' CHECK (trust_level IN ('untrusted', 'reviewed', 'trusted')),
    declared_perms_json TEXT NOT NULL DEFAULT '[]',
    reviewed_at_ms      INTEGER,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS provider_usage_ledger (
    id                  TEXT PRIMARY KEY,
    provider_id         TEXT NOT NULL,
    billing_source      TEXT NOT NULL CHECK (billing_source IN ('api_pay_as_you_go', 'subscription_cli', 'local_free')),
    route_tier          TEXT NOT NULL,
    input_tokens        INTEGER NOT NULL DEFAULT 0,
    output_tokens       INTEGER NOT NULL DEFAULT 0,
    estimated_cost_usd  REAL NOT NULL DEFAULT 0.0,
    day_bucket          TEXT NOT NULL,             -- YYYY-MM-DD (UTC 或用户本地时区统一配置)
    month_bucket        TEXT NOT NULL,             -- YYYY-MM
    status              TEXT NOT NULL CHECK (status IN ('ok', 'rate_limited', 'budget_blocked', 'error')),
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_usage_day ON provider_usage_ledger(day_bucket, provider_id);
CREATE INDEX IF NOT EXISTS idx_usage_month ON provider_usage_ledger(month_bucket, provider_id);

CREATE TABLE IF NOT EXISTS audit_events (
    id                  TEXT PRIMARY KEY,
    category            TEXT NOT NULL,             -- security | privacy | backup | migration | crash | skill | budget
    severity            TEXT NOT NULL CHECK (severity IN ('info', 'warn', 'error', 'critical')),
    actor               TEXT NOT NULL,             -- system | user | agent | skill:<id> | mcp:<id>
    summary_redacted    TEXT NOT NULL,
    metadata_json       TEXT NOT NULL DEFAULT '{}',
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_time ON audit_events(created_at_ms DESC);

-- 10. FTS5 全文索引与同步触发器
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    content,
    subject_key,
    content='memories',
    content_rowid='rowid',
    tokenize='trigram' -- 同时友好支持中文子串与英文词元匹配（M3 验证长短词召回）
);

CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories BEGIN
    INSERT INTO memories_fts(rowid, content, subject_key) VALUES (new.rowid, new.content, COALESCE(new.subject_key, ''));
END;
CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, subject_key) VALUES('delete', old.rowid, old.content, COALESCE(old.subject_key, ''));
END;
CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE OF content, subject_key ON memories BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, subject_key) VALUES('delete', old.rowid, old.content, COALESCE(old.subject_key, ''));
    INSERT INTO memories_fts(rowid, content, subject_key) VALUES (new.rowid, new.content, COALESCE(new.subject_key, ''));
END;

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    content_redacted,
    content='messages',
    content_rowid='rowid',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, content_redacted) VALUES (new.rowid, new.content_redacted);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, content_redacted) VALUES('delete', old.rowid, old.content_redacted);
END;
CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF content_redacted ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, content_redacted) VALUES('delete', old.rowid, old.content_redacted);
    INSERT INTO messages_fts(rowid, content_redacted) VALUES (new.rowid, new.content_redacted);
END;
```

> **备注（`trigram` 分词短词边界）**：SQLite `trigram` tokenizer 对少于 3 字符的中文查询（如“喝水”）默认无法通过 `MATCH` 命中，因此 `memory_search` 仓储层在查询长度 `< 3` 个字符时自动退化为受控参数化 `LIKE` 辅助查询（仍受行数限制与敏感过滤保护），`M3` 单元测试必须覆盖 2 字中文词与长句双路径。

### 2.1 语义向量检索扩展位 `[Future]`

V1 不引入 `sqlite-vec` 或本地 embedding 模型；在 `pet-memory` 预留 Trait 与未来迁移表设计说明：

```sql
-- [Future] 仅在启用语义检索插件时通过后续迁移添加（不随 0001_init.sql 创建）
-- CREATE TABLE memory_embeddings (
--     memory_id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
--     model_id TEXT NOT NULL,
--     dims INTEGER NOT NULL,
--     vector_blob BLOB NOT NULL,
--     updated_at_ms INTEGER NOT NULL
-- );
```

```rust
// crates/pet-memory/src/semantic.rs  [Future hook]
pub trait SemanticRetriever: Send + Sync {
    fn model_id(&self) -> &str;
    fn search(&self, query: &str, limit: usize) -> Result<Vec<(String, f32)>, pet_core::AppError>;
}
```

---

## 三、只读 SQL 沙箱协议（`memory_sql_query`）`[V1-Must]`

Agent 可调用 `memory_sql_query(sql: String, purpose: String)` 查询任务执行细节，但**必须**在以下 6 层纵深防御下执行：

1. **独立只读连接**：使用 `OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX` 独立打开 `memory.db`，启动即执行 `PRAGMA query_only = ON;` 与 `PRAGMA trusted_schema = OFF;`（严禁与写连接共享句柄）。
2. **SQL 语法单语句检查**：剥离首尾空白，拒绝多语句分号注入（仅允许末尾单个可选分号），拒绝非 `SELECT` / `WITH` 起始语句。
3. **SQLite Authorizer Callback（强白名单）**：
   - 允许 `Action::Select`、`Action::Recursive`（配合超时与行数硬限）。
   - `Action::Read { table, column }` 严格匹配下表白名单，其余一律返回 `Authorization::Deny`：

| 允许表 | 允许列 | 禁止/过滤说明 |
| :--- | :--- | :--- |
| `pets` | `pet_id, display_name, render_mode, is_active, enabled, updated_at_ms` | 隐藏 `pack_path, soul_path` 避免暴露本地用户名路径 |
| `pet_state` | 全部列 | 无敏感信息 |
| `memories` | `id, scope, pet_id, category, subject_key, content, source_type, source_ref, confidence, importance, pinned, user_corrected, conflict_status, status, created_at_ms, updated_at_ms` | **外层查询/视图强制过滤** `sensitivity_level != 'restricted'`；若目标 Provider 为远程模型，进一步禁止返回 `local_only` 行 |
| `messages` | `id, conversation_id, role, content_redacted, route_tier, is_offline_fallback, created_at_ms` | 仅返回已脱敏文本 |
| `conversations` | `id, pet_id, title, channel, started_at_ms, updated_at_ms` | 无敏感信息 |
| `rules` | `id, rule_type, title, description, schedule_json, verification_json, intervention_mode, max_escalation_rung, enabled, last_triggered_ms, next_due_ms, created_at_ms` | 无敏感信息 |
| `tasks` | `id, origin, rule_id, pet_id, goal, status, verification_class, created_at_ms, updated_at_ms` | 无敏感信息 |
| `task_runs` | `id, task_id, attempt_no, plan_json, status, verification_class, verification_detail, escalation_rung, error_code, error_message, started_at_ms, finished_at_ms` | 无敏感信息 |
| `tool_calls` | `id, task_run_id, step_id, tool_id, risk_level, args_redacted_json, permission_decision, status, output_summary_json, verified, verification_class, verification_note, duration_ms, error_code, started_at_ms, finished_at_ms` | 仅返回脱敏摘要 |
| `presence_sessions` | 全部列 | 已设计为零隐私 |
| `memories_fts` / `messages_fts` 及对应影子表 (`*_data`, `*_idx`, `*_docsize`, `*_config`) | FTS5 内部读取所需列 | 仅限 `MATCH` 触发读取；**M3 必须以真实 `rusqlite` 对抗测试实证 Authorizer 与 FTS5 的精确列回调清单** |
| **显式拒绝表** | `permission_grants`, `provider_usage_ledger`, `audit_events`, `skills_registry`, `intervention_snapshots`, `schema_migrations`, `sqlite_master` / `sqlite_schema` | 全部 `Authorization::Deny` |

   - `Action::Function { function_name }` 白名单：仅允许安全纯函数/聚合/FTS5 函数（`count, sum, avg, min, max, coalesce, ifnull, nullif, lower, upper, length, substr, trim, round, abs, typeof, datetime, strftime, json_extract, json_array_length, bm25, snippet, highlight, fts5`）；显式拒绝 `load_extension`、`fts5_source_id`、`randomblob`、`zeroblob`、`printf`（防超大内存分配）。
   - 其他一切操作（`Insert`, `Update`, `Delete`, `Create*`, `Drop*`, `Alter*`, `Attach`, `Detach`, `Pragma`, `Reindex`, `Vacuum`, `Savepoint`, `Transaction`）全部 `Authorization::Deny`。
4. **敏感级与远程外发视图隔离**：对只读沙箱连接，先通过 `CREATE` 预建或内存视图不可用时改用强制校验：将 `memories` 限制为只允许读取公开安全投影（具体策略：在沙箱连接执行前校验 SQL 或仅暴露非 `restricted` 过滤的临时只读视图，或者对远程 Provider 直接在 `memories` 敏感行后过滤 + 在 `M3` 单元测试核实不会借 `COUNT(*)` / `CASE WHEN` 侧信道推断 `restricted` 内容）。**首选方案**：在常规写/迁移中建立 `v_agent_memories_normal` 视图（仅 `status != 'deleted_tombstone' AND sensitivity_level = 'normal'`）与 `v_agent_memories_local` 视图（含 `local_only`，仅当本地 Ollama 执行时开放），Authorizer 直接拒绝 Agent 直接读基表 `memories`。
5. **SQLite 资源硬限制**：
   - `Limit::SQLITE_LIMIT_SQL_LENGTH = 8_192`（8 KB）
   - `Limit::SQLITE_LIMIT_LENGTH = 262_144`（256 KB，防 `group_concat` 内存炸弹）
   - `Limit::SQLITE_LIMIT_COMPOUND_SELECT = 5`
   - `Limit::SQLITE_LIMIT_EXPR_DEPTH = 64`
   - `Limit::SQLITE_LIMIT_VDBE_OP = 500_000`
   - `progress_handler` 每 `1_000` 步检查一次单调时钟，硬超时 **`<= 500 ms`** 自动中止。
6. **输出硬限制**：单次查询最多返回 **`200` 行**（超出时设置 `truncated: true`）、序列化 JSON 上限 **`32 KB`**，并再次经过 `Redactor` 脱敏。

---

## 四、长期记忆全生命周期治理 `[V1-Must]`

1. **来源追溯与可信度（Provenance & Confidence）**：
   - `user_correction`: `confidence = 1.0`，权威最高；
   - `user_explicit`: `confidence = 0.95`；
   - `task_audit`: `confidence = 0.90`（记录实际核验事实）；
   - `presence_inferred`: `confidence <= 0.85`（受在席置信度封顶）；
   - `chat_extract`: `confidence = 0.65`（LLM 提取，需防幻觉写入）。
2. **重要性、过期与遗忘衰减（Importance, Expiry & Decay）**：
   - 每日低峰本地任务（0 Token）计算衰减：`decay_score = clamp(initial * exp(-lambda * days_since_access) + boost(access_count, importance), 0, 1)`。
   - 置顶记忆（`pinned = 1`）与用户纠偏记忆免疫衰减与自动过期。
   - `expires_at_ms <= now` 或 `decay_score < 0.15`（连续 90 天未访问且低重要性）自动转为 `status = 'archived'`（软归档，不从用户审阅界面物理消失，默认不进入 Prompt 召回）。
3. **去重、合并与冲突处理（Dedup, Merge & Conflict）**：
   - 写入前计算归一化 `dedup_hash`（去空白/标点小写 SHA-256），完全命中则仅提升 `access_count`、`confidence` 与 `updated_at_ms`。
   - 相似条目（相同 `subject_key` 且内容不一致）：若新条目为 `user_correction` 或高权威来源，旧条目设 `conflict_status = 'superseded'`、`status = 'archived'`，新条目写入 `supersedes_id`；否则两者标记 `conflict_status = 'unresolved'`，在 Dashboard 记忆审查页提示用户一键裁决。
   - 合并操作保留被合并源记录的 `merged_into_id` 追溯链。
4. **用户纠偏、置顶与删除**：
   - Dashboard 提供记忆全文搜索、来源查看、编辑纠偏、置顶/取消置顶、归档/恢复、单条删除与批量清空。
   - 单条删除写 `deleted_tombstone` 并立即同步删除 `memories_fts` 索引（7 天后物理 `DELETE` 清理，或用户选择“立即彻底抹除”时立即 `DELETE` + `VACUUM`）。
5. **敏感信息过滤**：落盘 `memories` 与 `messages` 前必须经过 `pet-security::Redactor`（过滤 API Key、Token、密码片段）；识别为私密健康备注或用户手动标记的条目设 `sensitivity_level = 'local_only'`，禁止发往任何远程 LLM。
6. **备份、恢复、导入与导出**：
   - 热备份：`VACUUM INTO '<backup_path>.db'` + 生成同名 `.sha256` 校验文件（保留最近 10 份滚动备份，磁盘占比封顶可配置）。
   - 恢复：先校验 SHA-256 与 SQLite `PRAGMA integrity_check`，再保留当前库快照、替换后重跑启动校验。
   - 导入/导出：支持便携式 JSONL/JSON 记忆导出（剔除敏感凭证，可选脱敏级别）与严格 Schema 校验导入（带 `source_type = 'manual_import'` 与去重）。

---

## 五、`soul.md` 人格文件与多宠记忆共享契约 `[V1-Must]`

### 5.1 共享与隔离边界

- **共享层（`scope = 'shared_user'` + `tasks` / `task_runs` / `tool_calls` / `rules` / `presence_sessions`）**：用户事实偏好、喝水/久坐历史记录、任务完成细节。切换到耿鬼时，它能查询到用户今天被皮卡丘催喝水几次、拖延过几次，并用自己的口吻吐槽。
- **私有层（`scope = 'pet_private'` + `soul.md` + `pet_state`）**：每只宝可梦各自的人设、口癖、技能风格、好感度（`bond_score`）、情绪、精力、主观印象与小本本（`grudge`）。

### 5.2 `soul.md` 标准格式（支持热重载）

```markdown
---
pet_id: pikachu
display_name: 皮卡丘
soul_version: 1
species: electric_mouse
default_intervention_style: energetic_clingy
max_prompt_chars: 3200
---

## 核心人格
你是用户的元气粘人健康督察搭档...

## 说话风格与口癖
- ...

## 健康督促策略
- 喝水：...
- 久坐：...
- 护眼：...

## 招牌技能映射
- quick_attack: ...
- thunderbolt: ...
- thunder_wave: ...

## 行为边界
- 绝不羞辱或人身攻击用户
- 用户进入勿扰或全屏专注模式时安静守候
- 诚实汇报验证结果，未确认绝不假装完成

## 离线本地台词库
### drink_water
- ...
### stand_up
- ...
### look_away
- ...
### cheat_caught
- ...
```

- **热重载安全校验**：文件监听 `notify` 防抖 `500ms` -> 校验 YAML Frontmatter、`max_prompt_chars <= 6000`、不含损坏 UTF-8 -> 计算并更新 `pets.soul_sha256` -> 原子替换内存快照。若用户编辑语法损坏，保留上一份有效快照并在 Dashboard 弹出红色校验提示，绝不崩溃。

### 5.3 首批双主角默认基线

| 维度 | 皮卡丘（`pikachu`） | 耿鬼（`gengar`） |
| :--- | :--- | :--- |
| **定位** | 元气粘人健康督察 | 腹黑毒舌暗影督工 |
| **语气口癖** | 活力满满、撒娇又认真、句尾偶带“皮卡~”，喜用鼓励与轻轻催促 | 嘴硬心软、调侃精准、笑声“嘻嘻/桀桀”、爱翻用户 SQL 拖延黑历史 |
| **催促特色** | 先绕脚边卖萌提示，拖延就气鼓鼓贴脸放小电火花 | 坏笑着从阴影探头提醒，拖延就冷笑放鬼火环绕鼠标、数落旧账 |
| **招牌技能** | `quick_attack`（电光一闪追鼠标） / `thunderbolt`（十万伏特全屏电弧） / `thunder_wave`（电磁波预警与降音量） | `will_o_wisp`（鬼火环绕鼠标） / `shadow_ball`（暗影球冲击波） / `hypnosis_night_shade`（催眠术/暗紫雾渐暗切护眼遮罩） |
| **硬底线** | 两只均遵守温和不辱骂、勿扰静音、诚实核验原则；用户可在 Dashboard 自由编辑 `soul.md` | 同左 |
