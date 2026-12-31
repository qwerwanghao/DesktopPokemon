import { useRef, useState } from "react";
import { version } from "../../../package.json";
import * as ipc from "../../ipc";
import { required, useAction, useDashboard, useRead } from "./session";
import { Check, Confirm, download, downloadBinary, Field, field, ImportFile, StageControls, Tag } from "./shared";

const checks: [ipc.Probe, string][] = [
  ["spike_test_uipi", "检测 UIPI"],
  ["spike_test_dpapi", "验证 DPAPI"],
  ["spike_spawn_job_probe", "启动 Job 探针"],
  ["spike_kill_job_probe", "终止探针"],
];
const signals: [keyof Omit<ipc.Signals, "sampled_at_ms" | "idle_ms">, string][] = [
  ["session_locked", "会话锁定"],
  ["display_off", "显示器关闭"],
  ["suspended", "系统挂起"],
  ["audio_active", "音频活动"],
  ["fullscreen_or_presentation", "全屏或演示"],
];

function Native() {
  const { info, platform, live, select, target, settings } = useDashboard();
  const { run, disabled } = useAction();
  const [result, setResult] = useState("");
  const [pid, setPid] = useState<number>();
  const s = live?.signals,
    t = live?.status.telemetry;
  const metrics = [
    ["FPS", live?.status.hidden ? 0 : t?.fps],
    ["Draw calls", t?.draw_calls],
    ["射线命中", t && (t.hit_test_state === "mesh" ? "实体" : "背景")],
    ["鼠标穿透", t && (t.ignore_cursor_events ? "开启" : "关闭")],
    ["WebGL 丢失", t?.webgl_context_losses],
  ];
  return (
    <>
      <section id="native">
        <div className="spread">
          <h2>原生诊断 · 透明舞台</h2>
          <Tag>320 × 320</Tag>
        </div>
        <StageControls full />
        <dl className="facts">
          {metrics.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value ?? "—"}</dd>
            </div>
          ))}
        </dl>
        {t?.error && <p role="alert">{t.error}</p>}
        <h3>目标显示器 · 物理像素</h3>
        <div className="table">
          <table>
            <thead>
              <tr>
                <th>设备</th>
                <th>原点</th>
                <th>分辨率</th>
                <th>工作区高</th>
                <th>DPI</th>
              </tr>
            </thead>
            <tbody>
              {live?.monitors.map((m) => (
                <tr key={m.id}>
                  <td>
                    <label className="check">
                      <input
                        type="radio"
                        name="monitor"
                        checked={target?.id === m.id}
                        onChange={() => select(m.id)}
                      />
                      {m.id.replace(/^.*\\/, "")}
                      {m.is_primary ? " · 主" : ""}
                    </label>
                  </td>
                  <td>
                    {m.x}, {m.y}
                  </td>
                  <td>
                    {m.width} × {m.height}
                  </td>
                  <td>{m.work_area_height}</td>
                  <td>{Math.round(m.dpi_scale * 100)}%</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        {!live?.monitors.length && <p>暂无显示器数据</p>}
      </section>
      <div className="pairs">
        <section>
          <div className="spread">
            <h2>在席信号</h2>
            <small>{s ? new Date(s.sampled_at_ms).toLocaleTimeString() : "等待采样"}</small>
          </div>
          <dl className="facts">
            <div>
              <dt>输入空闲</dt>
              <dd>{s?.idle_ms == null ? "Unknown" : s.idle_ms + " ms"}</dd>
            </div>
            {signals.map(([k, label]) => (
              <div key={k}>
                <dt>{label}</dt>
                <dd>{s?.[k] == null ? "Unknown" : s[k] ? "是" : "否"}</dd>
              </div>
            ))}
          </dl>
          <p>输入静默无法证明离席。</p>
        </section>
        <section>
          <div className="spread">
            <h2>Win32 原生探针</h2>
            <Tag>{pid ? "PID " + pid : "Windows 11"}</Tag>
          </div>
          <div className="actions">
            {checks.map(([name, label]) => (
              <button
                key={name}
                disabled={disabled || platform !== "win32"}
                onClick={() =>
                  run(async () => {
                    setResult(name === "spike_test_uipi" ? "请在 4 秒内切到待测前台窗口。" : "执行中…");
                    try {
                      const value = required(await ipc.probe(name));
                      if (name === "spike_spawn_job_probe") setPid(Number(value));
                      if (name === "spike_kill_job_probe") setPid(undefined);
                      setResult(name + " · " + JSON.stringify(value, null, 2));
                    } catch (e) {
                      setResult(name + " 未完成");
                      throw e;
                    }
                  })
                }
              >
                {label}
              </button>
            ))}
          </div>
          <p>UIPI 在 4 秒后检查前台窗口最小化权限。Job 探针只运行本机回环 ping。</p>
          <output>
            <pre>{result}</pre>
          </output>
        </section>
      </div>
      <section>
        <h2>应用信息 · v{version}</h2>
        {info ? (
          <>
            <p>
              {info.name} · Tauri v{info.version} · 配置 v{info.config_version} · 付费回退{" "}
              {(settings?.routes.allow_paid_fallback ?? info.allow_paid_fallback) ? "开启" : "关闭"}
            </p>
            <p>{info.crates.join("　")}</p>
          </>
        ) : (
          <p>尚未连接桌面宿主。</p>
        )}
      </section>
    </>
  );
}
function Retention() {
  const { settings, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [report, set] = useState<Awaited<ReturnType<typeof ipc.prune>>>();
  return (
    <section>
      <h2>数据保留周期</h2>
      <form
        key={settings?.retention.join()}
        className="actions"
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          const days = (k: string) => Number(field(f, k)) as ipc.RetentionDays;
          void run(async () => {
            await ipc.saveRetention([days("0"), days("1"), days("2")]);
            announce({ text: "已提交保留周期，正在回读。" });
          }, true);
        }}
      >
        {["在席记录", "工具调用", "对话消息"].map((label, i) => (
          <label key={label}>
            {label}
            <select name={String(i)} defaultValue={settings?.retention[i] ?? ""}>
              {!settings && <option value="">未知</option>}
              {[30, 90, 180, 365].map((n) => (
                <option key={n} value={n}>
                  {n} 天
                </option>
              ))}
            </select>
          </label>
        ))}
        <button className="primary" disabled={disabled || !settings}>
          保存周期
        </button>
        <Confirm
          label="清理过期数据"
          title="按已保存的保留周期清理？"
          disabled={disabled || !settings}
          confirm={() =>
            run(async () => {
              set(null);
              set(required(await ipc.prune()));
            })
          }
        >
          <p>过期在席、工具调用和消息记录将被移除，无法撤销。</p>
        </Confirm>
      </form>
      {report && (
        <p role="status">
          已清理在席记录 {report.presence_sessions} 条、工具调用 {report.tool_calls} 条、消息{" "}
          {report.messages} 条。
        </p>
      )}
    </section>
  );
}
function Backups({ revision }: { revision: number }) {
  const { data, error, reload } = useRead(ipc.listBackups, revision);
  const { run, disabled } = useAction();
  return (
    <section>
      <div className="spread">
        <h2>恢复备份</h2>
        <button onClick={reload} disabled={disabled}>
          刷新清单
        </button>{" "}
      </div>
      {error && <p role="alert">{error}</p>}
      {!data?.length && <p>{data ? "尚无备份" : "暂无备份清单"}</p>}
      {data?.map((name) => (
        <article className="spread" key={name}>
          <code>{name}</code>
          <Confirm
            label="恢复备份"
            title="覆盖当前数据库并退出？"
            disabled={disabled}
            confirm={() => run(() => ipc.restoreDatabase(name))}
          >
            <p>将停止运行中的任务，用 {name} 覆盖本地数据。恢复后应用退出，需手动重新打开。</p>
          </Confirm>
        </article>
      ))}
    </section>
  );
}
export function Bundles({ refresh }: { refresh: () => void }) {
  const { run, disabled } = useAction();
  const { announce } = useDashboard();
  const [diagnostics, set] = useState("");
  return (
    <section>
      <div className="spread">
        <h2>备份与数据迁移</h2>{" "}
        <button
          disabled={disabled}
          onClick={() =>
            run(async () => {
              const name = required(await ipc.backupDatabase());
              refresh();
              announce({ text: "已创建备份 " + name });
            })
          }
        >
          创建备份
        </button>
      </div>
      <p>导出包含仅本机的私密记忆，不含受限记忆。请妥善保管 JSON 文件。</p>
      <div className="actions">
        <button
          disabled={disabled}
          onClick={() => run(async () => download("memories.json", required(await ipc.exportMemories())))}
        >
          导出记忆 JSON
        </button>
        <ImportFile
          label="导入记忆 JSON"
          load={async (text) => {
            const ids = required(await ipc.importMemories(text));
            announce({ text: "导入返回 " + ids.length + " 条记忆记录。" });
          }}
        />
      </div>
      <h3>脱敏诊断包</h3>
      <p>包含版本、系统摘要、近 7 天脱敏日志与崩溃记录，不含密钥、对话正文或用户路径。</p>
      <div className="actions">
        <button
          disabled={disabled}
          onClick={() =>
            run(async () => {
              const bundle = required(await ipc.exportDiagnosticZip());
              downloadBinary(bundle.filename, bundle.bytes, "application/zip");
              announce({ text: "已导出诊断包 " + bundle.filename });
            })
          }
        >
          导出诊断包 (.zip)
        </button>
        <button
          disabled={disabled}
          onClick={() =>
            run(async () => {
              set("");
              set(required(await ipc.exportDiagnostics()));
            })
          }
        >
          预览摘要
        </button>
        <button disabled={!diagnostics} onClick={() => download("diagnostics.json", diagnostics)}>
          下载 JSON
        </button>
      </div>
      {diagnostics && <pre>{diagnostics}</pre>}
    </section>
  );
}
export function Wipe() {
  const { run, disabled } = useAction();
  const dialog = useRef<HTMLDialogElement>(null);
  const [word, type] = useState("");
  return (
    <section className="spread">
      <h2>彻底清除本机数据</h2>
      <button className="danger" disabled={disabled} onClick={() => dialog.current?.showModal()}>
        彻底清除…
      </button>
      <dialog
        aria-label="彻底清除"
        ref={dialog}
        onClose={() => {
          type("");
          dialog.current?.querySelector("form")?.reset();
        }}
      >
        <h2>永久清除数据并退出？</h2>
        <p>将停止任务并删除数据库、备份、日志、诊断包、配置和全部应用凭据。此操作不可撤销。</p>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            if (word !== "DELETE") return;
            const f = new FormData(e.currentTarget);
            dialog.current?.close();
            void run(() => ipc.factoryWipe(word, f.has("delete_pets"), f.has("delete_skills")));
          }}
        >
          <Check name="delete_pets" label="也删除自定义宠物包" />
          <Check name="delete_skills" label="也删除自定义技能" />
          <Field
            label="输入 DELETE 确认"
            name="confirmation"
            value={word}
            onChange={(e) => type(e.target.value)}
            required
          />
          <div className="actions">
            <button type="button" onClick={() => dialog.current?.close()}>
              取消
            </button>
            <button className="urgent" disabled={disabled || word !== "DELETE"}>
              永久清除并退出
            </button>
          </div>
        </form>
      </dialog>
    </section>
  );
}
export function Privacy({ revision }: { revision: number }) {
  return (
    <div className="stack">
      <div className="actions jumps">
        <a href="#backup">备份与恢复</a>
        <a href="#native">原生诊断</a>
        <a href="#wipe">数据清除</a>
      </div>
      <Retention />

      <div id="backup">
        <Backups revision={revision} />
      </div>
      <Native />
      <div id="wipe">
        <Wipe />
      </div>
    </div>
  );
}
