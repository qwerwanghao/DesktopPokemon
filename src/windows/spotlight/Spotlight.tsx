import { useEffect, useRef, useState } from "react";
import * as ipc from "../../ipc";
import { PetCrestIcon } from "../shared/icons";
import { userMessage } from "../shared/errors";
import "./spotlight.css";

export function Spotlight() {
  const [hermes, setHermes] = useState<ipc.HermesSettings | null>(null);
  const [error, setError] = useState("");
  const bar = useRef<HTMLDivElement>(null);
  const fail = (e: unknown) => setError(userMessage(e, "操作未完成，请重试。"));

  useEffect(() => {
    let lastHeight = 0;
    let lastDpr = 0;
    const syncHeight = () => {
      if (!bar.current) return;
      document.documentElement.scrollTop = 0;
      document.body.scrollTop = 0;
      const goal = Math.max(72, Math.min(540, Math.ceil(bar.current.getBoundingClientRect().height)));
      const dpr = window.devicePixelRatio || 1;
      if (goal === lastHeight && dpr === lastDpr) return;
      lastHeight = goal;
      lastDpr = dpr;
      void ipc.spotlightHeight(goal, dpr).catch(fail);
    };
    const refresh = () => {
      void ipc
        .hermesSettingsGet()
        .then((next) => {
          setHermes(next);
          setError("");
        })
        .catch(fail);
    };
    const close = () => {
      void ipc.hideSpotlight().catch(fail);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) close();
    };
    const observe = new ResizeObserver(syncHeight);
    observe.observe(bar.current!);
    const shown = ipc.onHost("spotlight", "spotlight-shown", () => {
      syncHeight();
      refresh();
    });
    window.addEventListener("keydown", key);
    window.addEventListener("blur", close);
    window.addEventListener("resize", syncHeight);
    syncHeight();
    refresh();
    return () => {
      shown();
      observe.disconnect();
      window.removeEventListener("keydown", key);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", syncHeight);
    };
  }, []);

  const enabled = hermes?.enabled ?? false;

  return (
    <div className="spotlight" ref={bar}>
      <section className="spot-bar" style={{ flexWrap: "wrap", gap: "10px" }}>
        <PetCrestIcon pet="pikachu" />
        <div style={{ flex: "1 1 240px", minWidth: 0 }}>
          <strong>{enabled ? "Hermes 对话窗口即将接入" : "尚未接入 Hermes"}</strong>
          <p className="notice" style={{ margin: "2px 0 0" }}>
            {enabled
              ? "已开启 Hermes 设置，完整聊天工作区将在下一阶段集成。"
              : "开启并连接本机 Hermes Agent 后即可对话；未接入时桌宠与智能提醒仍可独立运行。"}
          </p>
        </div>
        <div className="spot-actions">
          <button
            type="button"
            className="primary"
            onClick={() => {
              void ipc
                .openDashboardTab("hermes")
                .then(() => ipc.hideSpotlight())
                .catch(fail);
            }}
          >
            打开 Hermes 设置
          </button>
          <button type="button" onClick={() => void ipc.hideSpotlight().catch(fail)}>
            关闭
          </button>
        </div>
      </section>
      {error && (
        <p role="alert" className="notice">
          {error}
        </p>
      )}
    </div>
  );
}
