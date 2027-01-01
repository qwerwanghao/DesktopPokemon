import { createContext, useContext, useEffect, useState, useRef } from "react";
import * as ipc from "../../ipc";
import { visiblePolling } from "../../polling";
import { snapTarget } from "../../geometry";
import { userMessage } from "../shared/errors";

export function failure(error: unknown) {
  return userMessage(error, "请求失败，请检查桌面连接或设置后重试。");
}
export function required<T>(value: T | null): T {
  if (value === null) throw Error("桌面接口未连接");
  return value;
}

type Live = { status: ipc.Status; monitors: ipc.Monitor[]; signals: ipc.Signals };
type Events = {
  visibility: (visible: boolean) => void;
  snapshot: (s: ipc.DirectorSnapshot) => void;
  live: (data: Live | null) => void;
  error: (msg: string) => void;
  refresh: () => void;
};

// The host knows about fullscreen occlusion even when WebView2 reports visible.
export function subscribe(connected: boolean, events: Events) {
  let hostHidden = false,
    ticks = 0,
    ready = !connected;
  const poll = visiblePolling(async (current) => {
    try {
      // Check host occlusion before starting sensor reads or mounting WebGL.
      if (!ready) {
        const snapshot = required(await ipc.directorSnapshot());
        if (!current()) return;
        update(snapshot);
        if (!current()) return;
        ready = true;
        events.visibility(true);
      }
      const [signals, monitors, status] = await Promise.all([
        ipc.samplePresence(),
        ipc.listMonitors(),
        ipc.status(),
      ]);
      if (!current()) return;
      events.live({ signals: required(signals), monitors: required(monitors), status: required(status) });
      events.error("");
      if (++ticks % 30 === 0) events.refresh();
    } catch (e) {
      if (current()) {
        events.live(null);
        events.error(failure(e));
      }
    }
  });
  function visibility() {
    const visible = !hostHidden && !document.hidden;
    if (!visible) {
      ticks = 0;
      ready = !connected;
    }
    events.visibility(visible && ready);
    poll.setVisible(visible && connected);
  }
  function update(s: ipc.DirectorSnapshot) {
    if (!poll.visible) return;
    events.snapshot(s);
    if (s.pause_refresh) {
      hostHidden = true;
      visibility();
    }
  }
  const stops = [
    ipc.onHost("main", "main-hidden", () => {
      hostHidden = true;
      visibility();
    }),
    ipc.onHost("main", "main-shown", () => {
      hostHidden = false;
      visibility();
    }),
    ipc.onHost("main", "director-update", update),
  ];
  document.addEventListener("visibilitychange", visibility);
  visibility();
  return () => {
    poll.setVisible(false);
    document.removeEventListener("visibilitychange", visibility);
    stops.forEach((stop) => stop());
  };
}

function useResource<T>(enabled: boolean, load: () => Promise<T | null>, key: string | number) {
  const [data, set] = useState<T | null>(null);
  const [error, fail] = useState("");
  const [revision, reload] = useState(0);
  const latest = useRef(load);
  latest.current = load;
  useEffect(() => {
    if (!enabled) return;
    let current = true;
    fail("");
    void latest
      .current()
      .then((value) => {
        if (current) set(required(value));
      })
      .catch((e) => {
        if (current) {
          set(null);
          fail(failure(e));
        }
      });
    return () => {
      current = false;
    };
  }, [enabled, key, revision]);
  return { data, set, error, reload: () => reload((n) => n + 1) };
}

export function useSession() {
  const [platform, setPlatform] = useState<ipc.Platform | null>();
  const [info, setInfo] = useState<ipc.AppInfo | null>(null);
  const [director, snapshot] = useState<ipc.DirectorSnapshot | null>(null);
  const [live, setLive] = useState<Live | null>(null);
  const [selected, select] = useState("");
  const [visible, setVisible] = useState(false);
  const [connectionError, setConnectionError] = useState("");
  const [pollError, setPollError] = useState("");
  const [attempt, retry] = useState(0);
  const [tick, refresh] = useState(0);
  const [message, announce] = useState<{ text: string; error?: boolean }>();
  const connected = !!platform;
  useEffect(() => {
    let current = true;
    Promise.all([ipc.platformKind(), ipc.getAppInfo()])
      .then(([kind, app]) => {
        if (!current) return;
        if (kind) required(app);
        setPlatform(kind);
        setInfo(app);
        setConnectionError("");
      })
      .catch((e) => {
        if (current) setConnectionError(failure(e));
      });
    return () => {
      current = false;
    };
  }, [attempt]);
  useEffect(() => {
    if (platform === undefined) return;
    return subscribe(connected, {
      visibility: setVisible,
      snapshot,
      live: setLive,
      error: setPollError,
      refresh: () => refresh((n) => n + 1),
    });
  }, [connected, platform, attempt]);
  const [checking, setChecking] = useState(false);
  const [progress, setProgress] = useState<ipc.UpdateProgress | null>(null);
  const installing = useRef<string | null>(null);
  const [settingsRevision, settingsChanged] = useState(0);
  const settings = useResource(connected && visible, ipc.workspaceSettings, tick + settingsRevision);
  useEffect(() => {
    if (!connected) return;
    const reload = () => settingsChanged((n) => n + 1);
    const stops = [
      ipc.onHost<ipc.StageSettings>("main", "stage-settings", (stage) => {
        settings.set((before) => before && { ...before, stage });
      }),
      ipc.onHost<boolean>("main", "update-checking", (active) => {
        setChecking(active);
        if (!active) reload();
      }),
      ipc.onHost<ipc.UpdateProgress>("main", "update-progress", (next) => {
        if (next.version === installing.current) setProgress(next);
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [connected]);
  const healthConfirmed = useRef(false);
  useEffect(() => {
    if (!connected || !director || !settings.data || healthConfirmed.current) return;
    const marker = settings.data.pending_update;
    healthConfirmed.current = true;
    if (!marker || marker.failed_starts !== 1 || marker.to_version !== info?.version) return;
    const notes = settings.data.update_status?.installed_notes?.trim().split("\n")[0]?.slice(0, 100);
    void ipc
      .confirmStartupHealthy()
      .then((cleared) => {
        if (!cleared) return;
        announce({
          text: "已从 v" + marker.from_version + " 更新至 v" + marker.to_version + "。" + (notes ?? ""),
        });
        settingsChanged((n) => n + 1);
      })
      .catch((e) => announce({ text: failure(e), error: true }));
  }, [connected, director, settings.data, info]);
  async function install(version: string) {
    if (installing.current) throw Error("正在安装更新，请稍候。");
    installing.current = version;
    setProgress({ step: "check", version, received: 0, total: null });
    try {
      const target = required(await ipc.installUpdate(version));
      announce({ text: "已启动 v" + target + " 安装程序。" });
    } finally {
      installing.current = null;
      setProgress(null);
      settingsChanged((n) => n + 1);
    }
  }
  const error = connectionError || pollError || settings.error;
  return {
    platform,
    info,
    director,
    live,
    select,
    target: live ? snapTarget(live.monitors, selected) : undefined,
    visible: visible && !document.hidden,
    connected,
    settings: settings.data,
    updates: { checking, progress, install },
    reload: settings.reload,
    error,
    retry: () => {
      retry((n) => n + 1);
      settings.reload();
    },
    message,
    announce,
    tick,
  };
}
export const Session = createContext<ReturnType<typeof useSession> | null>(null);
export function useDashboard() {
  const session = useContext(Session);
  if (!session) throw Error("Dashboard session missing");
  return session;
}
export function useRead<T>(load: () => Promise<T | null>, key: string | number = "", enabled = true) {
  const { visible, connected } = useDashboard();
  return useResource(visible && connected && enabled, load, key);
}

// Native void commands also return JSON null. Gate before invoking them and rely on
// readback for persisted state. Never treat a null data response as confirmation.
export function useAction() {
  const { connected, announce, reload } = useDashboard();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  async function run(action: () => Promise<unknown>, refresh = false) {
    if (!connected || pending.current) return;
    pending.current = true;
    setBusy(true);
    announce(undefined);
    try {
      await action();
      if (refresh) reload();
    } catch (e) {
      announce({ text: failure(e), error: true });
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }
  return { run, busy, disabled: !connected || busy };
}
