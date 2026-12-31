import { useEffect, useState } from "react";
import { version } from "../package.json";
import * as ipc from "./ipc";
import { snapTarget } from "./geometry";
import { visiblePolling } from "./polling";
import { DirectorPanel } from "./DirectorPanel";
import mark from "./mark.svg";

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
function message(e: unknown) {
  return e instanceof Error ? e.message : JSON.stringify(e, null, 2);
}

export default function App() {
  const [info, setInfo] = useState<ipc.AppInfo | null>(null);
  const [platform, setPlatform] = useState<ipc.Platform | null>();
  const [monitors, setMonitors] = useState<ipc.Monitor[]>([]);
  const [selected, select] = useState("");
  const [signalsNow, setSignals] = useState<ipc.Signals | null>(null);
  const [status, setStatus] = useState<ipc.Status | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState("");
  const [probePid, setPid] = useState<number | null>(null);
  const target = snapTarget(monitors, selected);
  const telemetry = status?.telemetry;
  const preview = platform === null;
  const disabled = !platform || busy;
  const metrics = [
    ["FPS", status?.hidden ? 0 : telemetry?.fps],
    ["Draw calls", telemetry?.draw_calls],
    ["射线命中", telemetry && (telemetry.hit_test_state === "mesh" ? "实体" : "背景")],
    ["鼠标穿透", telemetry && (telemetry.ignore_cursor_events ? "开启" : "关闭")],
    ["WebGL 丢失", telemetry?.webgl_context_losses],
  ];
  const [director, setDirector] = useState<ipc.DirectorSnapshot | null>(null);
  useEffect(() => {
    let done = false,
      hostHidden = false,
      connected = false;
    const poll = visiblePolling(async (current) => {
      try {
        const [sample, displays, live] = await Promise.all([
          ipc.samplePresence(),
          ipc.listMonitors(),
          ipc.status(),
        ]);
        if (!current()) return;
        setSignals(sample);
        setMonitors(displays ?? []);
        setStatus(live);
        setError("");
      } catch (e) {
        if (!current()) return;
        setError(message(e));
        setSignals(null);
        setStatus(null);
        setMonitors([]);
      }
    });
    function visibility() {
      const show = !done && connected && !hostHidden && !document.hidden;
      if (show && !poll.visible) {
        void ipc
          .directorSnapshot()
          .then((s) => {
            if (!poll.visible) return;
            setDirector(s);
            if (s?.pause_refresh) {
              hostHidden = true;
              visibility();
            }
          })
          .catch((e) => {
            if (poll.visible) setError(message(e));
          });
      }
      poll.setVisible(show);
    }
    const listeners = [
      ipc.onHost("main", "main-hidden", () => {
        hostHidden = true;
        visibility();
      }),
      ipc.onHost("main", "main-shown", () => {
        hostHidden = false;
        visibility();
      }),
      ipc.onHost<ipc.DirectorSnapshot>("main", "director-update", (s) => {
        if (poll.visible) setDirector(s);
      }),
    ];
    document.addEventListener("visibilitychange", visibility);
    Promise.all([ipc.getAppInfo(), ipc.platformKind()])
      .then(([app, kind]) => {
        if (done) return;
        setInfo(app);
        setPlatform(kind);
        connected = !!kind;
        visibility();
      })
      .catch((e) => {
        if (!done) setError(message(e));
      });
    return () => {
      done = true;
      poll.setVisible(false);
      document.removeEventListener("visibilitychange", visibility);
      listeners.forEach((stop) => stop());
    };
  }, []);
  async function run(command: ipc.WindowAction | ipc.Probe) {
    setBusy(true);
    setResult(
      command === "spike_test_uipi"
        ? "请在 4 秒内切到待测前台窗口。"
        : command === "vfx"
          ? "3 秒后播放角色技能，可切到其他应用测试输入焦点。"
          : "执行中…",
    );
    try {
      if (command.startsWith("spike_")) {
        const value = await ipc.probe(command as ipc.Probe);
        setResult(message({ command, result: value }));
        if (command === "spike_spawn_job_probe") setPid(Number(value));
        if (command === "spike_kill_job_probe") setPid(null);
      } else {
        if (command === "vfx") await new Promise((resolve) => setTimeout(resolve, 3000));
        await ipc.changeWindow(command as ipc.WindowAction, target?.id);
        setStatus(await ipc.status());
        setResult("");
      }
    } catch (e) {
      setResult(message({ command, error: e instanceof Error ? e.message : e }));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="console">
      <main>
        <header>
          <img src={mark} width="44" height="44" alt="" />
          <div>
            <small>DesktopPokemonPet　/　M1 + M7</small>
            <h1>桌面诊断台</h1>
          </div>
          <span className="badge">
            {preview
              ? "浏览器预览模式"
              : platform === "win32"
                ? "Win32 Native"
                : platform === "linux_mock"
                  ? "Linux Mock"
                  : error
                    ? "连接失败"
                    : "连接中…"}
          </span>
        </header>
        {preview && (
          <aside>
            预览仅展示渲染效果，原生检测需启动桌面应用。
            <a href="?window=pet-stage">透明舞台</a>
            <a href="?window=spotlight">快捷对话</a>
            <a href="?window=preview3d">3D 与技能预览</a>
            <a href="?window=vfx-overlay&mode=vfx">电弧</a>
            <a href="?window=vfx-overlay&mode=rest_mask">休息遮罩</a>
          </aside>
        )}
        {error && <pre role="alert">{error}</pre>}
        <DirectorPanel state={director} connected={!!platform} />
        <section className="stage-panel">
          <div className="row">
            <h2>
              透明舞台 <small>320 × 320</small>
            </h2>
            <span>{status?.hidden ? "已隐藏" : status?.stage ? "运行中" : status ? "未打开" : "未连接"}</span>
          </div>
          <dl className="metrics">
            {metrics.map(([label, value]) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{value ?? "—"}</dd>
              </div>
            ))}
          </dl>
          {telemetry?.error && <p role="alert">{telemetry.error}</p>}
          <div className="controls">
            <button
              className="primary"
              disabled={disabled || !status || (!target && !status.stage)}
              onClick={() => run(status?.stage ? "close_stage" : "open_stage")}
            >
              {status?.stage ? "关闭舞台" : "打开舞台"}
            </button>
            <button
              disabled={disabled || !status?.stage}
              onClick={() => run(status?.hidden ? "show_stage" : "hide_stage")}
            >
              {status?.hidden ? "显示舞台" : "隐藏舞台"}
            </button>
            <button disabled={disabled || !target || !status?.stage} onClick={() => run("snap_stage")}>
              贴靠目标屏
            </button>
            <button disabled={disabled || !target || !status || status.overlay} onClick={() => run("vfx")}>
              播放角色技能 · 延时 3s
            </button>
            <button
              disabled={disabled || !target || !status || status.overlay}
              onClick={() => run("rest_mask")}
            >
              休息遮罩
            </button>
            <button disabled={disabled || !status?.overlay} onClick={() => run("close_overlay")}>
              关闭覆盖层
            </button>
          </div>
        </section>
        <div className="columns">
          <section>
            <h2>
              在席信号{" "}
              <small>
                {signalsNow ? new Date(signalsNow.sampled_at_ms).toLocaleTimeString() : "等待采样"}
              </small>
            </h2>
            <dl className="sensors">
              <div>
                <dt>输入空闲</dt>
                <dd>{signalsNow?.idle_ms == null ? "Unknown" : signalsNow.idle_ms + " ms"}</dd>
              </div>
              {signals.map(([field, label]) => (
                <div key={field}>
                  <dt>{label}</dt>
                  <dd>{signalsNow?.[field] == null ? "Unknown" : signalsNow[field] ? "是" : "否"}</dd>
                </div>
              ))}
            </dl>
            <p>输入静默无法证明离席。</p>
          </section>
          <section>
            <h2>
              目标显示器 <small>物理像素</small>
            </h2>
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
                  {monitors.map((m) => (
                    <tr key={m.id}>
                      <td>
                        <label>
                          <input
                            type="radio"
                            checked={target?.id === m.id}
                            name="monitor"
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
            {!monitors.length && <p>暂无显示器数据</p>}
            <hr />
            <h2>
              原生探针 <small>{probePid ? "PID " + probePid : "Windows 11"}</small>
            </h2>
            <div className="controls">
              {checks.map(([name, label]) => (
                <button disabled={disabled || platform !== "win32"} key={name} onClick={() => run(name)}>
                  {label}
                </button>
              ))}
            </div>
            <p>UIPI 将在 4 秒后检查前台窗口的最小化权限。Job 探针只运行本机回环 ping。</p>
            <output>
              <pre>{result}</pre>
            </output>
          </section>
        </div>
        <details>
          <summary>应用信息　v{version}</summary>
          {info && (
            <p>
              {info.name} · Tauri v{info.version} · 配置 v{info.config_version} · 自动付费回退
              {info.allow_paid_fallback ? "开启" : "关闭"}
              <br />
              {info.crates.join("　")}
            </p>
          )}
        </details>
      </main>
    </div>
  );
}
