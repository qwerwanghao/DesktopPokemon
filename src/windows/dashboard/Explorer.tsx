import { useState } from "react";
import * as ipc from "../../ipc";
import { failure, required, useAction, useDashboard, useRead } from "./session";
import { Confirm, Field, field, Tag } from "./shared";

const date = (ms: number) => new Date(ms).toLocaleString("zh-CN");
function RecordRow({ entry: m, reload }: { entry: ipc.MemoryEntry; reload: () => void }) {
  const { run, disabled } = useAction();
  const [editing, edit] = useState(false);
  function change(action: () => Promise<unknown>) {
    void run(async () => {
      await action();
      edit(false);
      reload();
    });
  }
  return (
    <article>
      <div className="actions">
        <strong>
          {m.data.category} · {m.data.pet_id ?? "共享"}
        </strong>
        <Tag>{m.data.sensitivity}</Tag>
        <Tag>置信度 {Math.round(m.confidence * 100)}%</Tag>
        <Tag>{m.source_type}</Tag>
        <Tag tone={m.conflict_status === "unresolved" ? "warn" : ""}>{m.conflict_status}</Tag>
        <small>{date(m.updated_at_ms)}</small>
      </div>
      {editing ? (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            const content = field(new FormData(e.currentTarget), "content");
            if (content) change(async () => required(await ipc.memoryCorrect(m.id, content)));
          }}
        >
          <label>
            纠正内容
            <textarea name="content" rows={3} defaultValue={m.data.content} required />
          </label>
          <button className="primary" disabled={disabled}>
            保存纠正
          </button>{" "}
          <button type="button" onClick={() => edit(false)}>
            取消
          </button>
        </form>
      ) : (
        <div className="copy">{m.data.content}</div>
      )}
      <div className="actions">
        {!editing && <button onClick={() => edit(true)}>纠正</button>}
        <button disabled={disabled} onClick={() => change(() => ipc.memoryPin(m.id, !m.data.pinned))}>
          {m.data.pinned ? "取消置顶" : "置顶"}
        </button>
        {m.conflict_status === "unresolved" && (
          <button disabled={disabled} onClick={() => change(() => ipc.resolveConflict(m.id))}>
            采纳此条并解决冲突
          </button>
        )}
        <Confirm
          label="删除记忆"
          title="删除这条记忆？"
          disabled={disabled}
          confirm={() => change(() => ipc.memoryDelete(m.id))}
        >
          <p>将从检索结果中移除这条记忆。</p>
        </Confirm>
      </div>
    </article>
  );
}

function Memories() {
  const { connected } = useDashboard();
  const [conflicts, filter] = useState(false);
  const [query, search] = useState("");
  const { data, error, reload } = useRead(
    () => (query ? ipc.memorySearch(query) : ipc.listMemories(conflicts)),
    JSON.stringify([conflicts, query]),
  );
  const rows = conflicts ? data?.filter((m) => m.conflict_status === "unresolved") : data;
  return (
    <section>
      <h2>记忆检索 · FTS5</h2>
      <form
        className="actions"
        onSubmit={(e) => {
          e.preventDefault();
          search(field(new FormData(e.currentTarget), "query"));
          reload();
        }}
        onReset={() => {
          search("");
          filter(false);
        }}
      >
        <Field label="搜索词" name="query" type="search" />
        <button className="primary" disabled={!connected}>
          检索
        </button>
        <button type="reset">全部</button>
        <label className="check">
          <input
            type="checkbox"
            disabled={!connected}
            checked={conflicts}
            onChange={(e) => filter(e.target.checked)}
          />
          仅未解决冲突
        </label>
      </form>
      <p>全文检索排除 restricted 记忆。清空搜索词可浏览本地记录。</p>
      {error && <p role="alert">{error}</p>}
      {rows?.length === 0 && <p>没有符合条件的记忆。</p>}
      {rows?.map((m) => (
        <RecordRow key={m.id} entry={m} reload={reload} />
      ))}
    </section>
  );
}

const queries = {
  近期记忆:
    "SELECT category, content, confidence FROM v_agent_memories_local ORDER BY updated_at_ms DESC LIMIT 20",
  任务核验:
    "SELECT status, verification_class, started_at_ms FROM task_runs ORDER BY started_at_ms DESC LIMIT 30",
  工具权限:
    "SELECT tool_id, risk_level, permission_decision, verified FROM tool_calls ORDER BY started_at_ms DESC LIMIT 30",
};
function Sql() {
  const [sql, edit] = useState(queries.近期记忆);
  const [result, set] = useState<Awaited<ReturnType<typeof ipc.memorySqlQuery>>>();
  const [error, fail] = useState("");
  const { run, disabled, busy } = useAction();
  function changeSql(text: string) {
    edit(text);
    set(null);
    fail("");
  }
  return (
    <section>
      <h2>只读 SQL 沙箱</h2>
      <p>仅支持白名单 SELECT / WITH，最多 200 行、32 KiB。查询会记入审计。</p>
      <div className="actions">
        {Object.entries(queries).map(([label, q]) => (
          <button key={label} disabled={busy} onClick={() => changeSql(q)}>
            {label}
          </button>
        ))}
      </div>
      <textarea
        aria-label="只读 SQL"
        value={sql}
        spellCheck={false}
        rows={4}
        disabled={busy}
        onChange={(e) => changeSql(e.target.value)}
      />
      <button
        disabled={disabled || !sql.trim()}
        className="primary"
        onClick={() =>
          run(async () => {
            fail("");
            set(null);
            try {
              set(required(await ipc.memorySqlQuery(sql)));
            } catch (e) {
              fail(failure(e));
            }
          })
        }
      >
        执行查询
      </button>
      {error && <p role="alert">SQL 未执行或查询失败 · {error}</p>}
      {result && (
        <>
          <div className="table">
            <table>
              <thead>
                <tr>
                  {result.columns.map((c, i) => (
                    <th key={i}>{c}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {result.rows.map((row, i) => (
                  <tr key={i}>
                    {row.map((cell, j) => (
                      <td key={j}>{typeof cell === "string" ? cell : JSON.stringify(cell)}</td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p>
            {result.rows.length} 行 {result.truncated && <Tag tone="warn">结果已截断，请缩小查询范围</Tag>}
          </p>
        </>
      )}
    </section>
  );
}

export const classes: ipc.VerificationClass[] = [
  "user_confirmed",
  "system_inferred",
  "countdown_completed",
  "skipped",
  "unverifiable",
  "not_applicable",
];
function History() {
  const { connected } = useDashboard();
  const [filter, select] = useState<ipc.VerificationClass | "">("");
  const { data, error, reload } = useRead(() => ipc.timeline(filter || undefined), filter);
  return (
    <section>
      <div className="spread">
        <h2>核验时间线</h2>
        <div className="actions">
          <select
            aria-label="核验分类"
            value={filter}
            onChange={(e) => select(e.target.value as typeof filter)}
          >
            <option value="">全部核验分类</option>
            {classes.map((c) => (
              <option key={c}>{c}</option>
            ))}
          </select>
          <button disabled={!connected} onClick={reload}>
            刷新
          </button>
        </div>
      </div>
      {error && <p role="alert">{error}</p>}
      <h3>任务运行 · task_runs</h3>
      {data?.task_runs.length === 0 && <p>无匹配任务</p>}
      {data?.task_runs.map((r) => (
        <article key={r.id}>
          <div className="actions">
            <strong>{date(r.started_at_ms)}</strong>
            <Tag>{r.status}</Tag>
            <Tag>{r.verification_class ?? "未核验"}</Tag>
            {r.error_code}
          </div>
          <small>
            运行 {r.id} · 任务 {r.task_id}
          </small>
          <p>证据 · {r.verification_detail ?? "无"}</p>
        </article>
      ))}
      <h3>工具调用 · tool_calls</h3>
      {data?.tool_calls.length === 0 && <p>无匹配调用</p>}
      {data?.tool_calls.map((t) => (
        <article key={t.id}>
          <div className="actions">
            <strong>{t.tool_id}</strong>
            <Tag>{t.risk_level}</Tag>
            <Tag>{t.permission_decision}</Tag>
            <Tag>{t.status}</Tag>
            <Tag tone={t.verified ? "good" : "warn"}>{t.verified ? "已核验" : "未核验"}</Tag>
            {t.verification_class} {t.error_code}
          </div>
          <small>
            {date(t.started_at_ms)} · 运行 {t.task_run_id}
          </small>
          <p>证据 · {t.verification_note ?? "无"}</p>
          <details>
            <summary>脱敏参数与输出摘要</summary>
            <pre>
              {JSON.stringify({ args: t.args_redacted_json, output: t.output_summary_json }, null, 2)}
            </pre>
          </details>
        </article>
      ))}
    </section>
  );
}

function Audit() {
  const { connected } = useDashboard();
  const [category, select] = useState("");
  const { data, error, reload } = useRead(() => ipc.auditEvents(category || undefined), category);
  return (
    <section>
      <h2>审计事件</h2>
      <form
        className="actions"
        onSubmit={(e) => {
          e.preventDefault();
          select(field(new FormData(e.currentTarget), "category"));
          reload();
        }}
      >
        <Field label="类别（留空查全部）" name="category" />
        <button disabled={!connected}>筛选事件</button>
      </form>
      {error && <p role="alert">{error}</p>}
      {data?.length === 0 && <p>无匹配事件</p>}
      {data?.map((a) => (
        <article key={a.id}>
          <div className="actions">
            <strong>{date(a.created_at_ms)}</strong>
            <Tag>{a.category}</Tag>
            <Tag>{a.severity}</Tag>
            {a.actor}
          </div>
          <details>
            <summary>{a.summary_redacted}</summary>
            <pre>{JSON.stringify(a.metadata_json, null, 2)}</pre>
          </details>
        </article>
      ))}
    </section>
  );
}
const tabs = { 记忆检索: Memories, "只读 SQL": Sql, 任务与工具: History, 审计事件: Audit };
export function Explorer() {
  const [tab, select] = useState<keyof typeof tabs>("记忆检索");
  const Panel = tabs[tab];
  return (
    <div className="stack">
      <div className="actions">
        {(Object.keys(tabs) as (keyof typeof tabs)[]).map((k) => (
          <button key={k} aria-pressed={tab === k} onClick={() => select(k)}>
            {k}
          </button>
        ))}
      </div>
      <Panel />
    </div>
  );
}
