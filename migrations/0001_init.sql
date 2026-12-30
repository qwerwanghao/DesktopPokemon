-- 0001_init.sql — DesktopPokemonPet V1 Initial Schema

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

CREATE TRIGGER IF NOT EXISTS memories_ai AFTER INSERT ON memories
WHEN new.status <> 'deleted_tombstone' BEGIN
    INSERT INTO memories_fts(rowid, content, subject_key) VALUES (new.rowid, new.content, COALESCE(new.subject_key, ''));
END;
CREATE TRIGGER IF NOT EXISTS memories_ad AFTER DELETE ON memories
WHEN old.status <> 'deleted_tombstone' BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, subject_key) VALUES('delete', old.rowid, old.content, COALESCE(old.subject_key, ''));
END;
-- Tombstones must leave the index immediately, without a second delete on purge.
CREATE TRIGGER IF NOT EXISTS memories_au AFTER UPDATE OF content, subject_key, status ON memories
WHEN old.content IS NOT new.content OR old.subject_key IS NOT new.subject_key
    OR (old.status = 'deleted_tombstone') <> (new.status = 'deleted_tombstone') BEGIN
    INSERT INTO memories_fts(memories_fts, rowid, content, subject_key)
        SELECT 'delete', old.rowid, old.content, COALESCE(old.subject_key, '')
        WHERE old.status <> 'deleted_tombstone';
    INSERT INTO memories_fts(rowid, content, subject_key)
        SELECT new.rowid, new.content, COALESCE(new.subject_key, '')
        WHERE new.status <> 'deleted_tombstone';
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

CREATE VIEW IF NOT EXISTS v_agent_memories_normal AS
SELECT id, scope, pet_id, category, subject_key, content, source_type, source_ref,
       confidence, importance, pinned, user_corrected, conflict_status, status,
       created_at_ms, updated_at_ms
FROM main.memories
WHERE status <> 'deleted_tombstone' AND sensitivity_level = 'normal';

CREATE VIEW IF NOT EXISTS v_agent_memories_local AS
SELECT id, scope, pet_id, category, subject_key, content, source_type, source_ref,
       confidence, importance, pinned, user_corrected, conflict_status, status,
       created_at_ms, updated_at_ms
FROM main.memories
WHERE status <> 'deleted_tombstone' AND sensitivity_level IN ('normal', 'local_only');
