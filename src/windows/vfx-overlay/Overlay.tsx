import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { countdown, maskParams } from "./countdown";
import { changeWindow, overlayReady, skipReminder } from "../../ipc";

function dismiss() {
  if (!isTauri()) {
    location.replace("./");
    return;
  }
  void changeWindow("close_overlay").catch(console.error);
}

export function Overlay({ mask }: { mask: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [params] = useState(() => maskParams(location.search));
  const [remaining, setRemaining] = useState(Math.ceil(params.duration / 1000));
  const skip = useRef<() => void>(() => {});
  useEffect(() => {
    if (mask) {
      const timer = countdown(params, setRemaining, skipReminder, dismiss, !!params.runId);
      skip.current = () => {
        cancelAnimationFrame(frame);
        void timer.skip().catch(console.error);
      };
      const key = (e: KeyboardEvent) => {
        if (e.key === "Escape") skip.current();
      };
      window.addEventListener("keydown", key);
      // Only acknowledge a mounted mask. A failed page load is not evidence.
      const frame = requestAnimationFrame(() => {
        if (params.runId)
          void overlayReady(params.runId)
            .then(timer.start)
            .catch((e) => {
              console.error(e);
              timer.dispose();
              dismiss();
            });
      });
      return () => {
        cancelAnimationFrame(frame);
        timer.dispose();
        window.removeEventListener("keydown", key);
      };
    }
    const node = canvas.current!;
    const ctx = node.getContext("2d");
    if (!ctx) {
      dismiss();
      return;
    }
    let frame = 0;
    function resize() {
      node.width = innerWidth * devicePixelRatio;
      node.height = innerHeight * devicePixelRatio;
      ctx!.scale(devicePixelRatio, devicePixelRatio);
    }
    resize();
    window.addEventListener("resize", resize);
    const start = performance.now();
    const timer = setTimeout(dismiss, 4500);
    const draw = (now: number) => {
      const t = (now - start) / 1000;
      ctx.clearRect(0, 0, innerWidth, innerHeight);
      ctx.lineJoin = "round";
      ctx.globalAlpha = Math.max(0, Math.min(t * 3, 1, (4.5 - t) * 2));
      for (let j = 0; j < 4; j++) {
        ctx.beginPath();
        for (let i = 0; i <= 96; i++) {
          const x = i / 96;
          const wave = Math.sin(x * 7 + t * 2 + j) * 0.15 + Math.sin(x * 38 + t * 3 + j * 8) * 0.025;
          const y = 0.5 + wave + Math.sin(i * 87 + j + t * 4) * 0.018;
          ctx.lineTo(x * innerWidth, y * innerHeight);
        }
        ctx.strokeStyle = "#51c9ff40";
        ctx.lineWidth = 10;
        ctx.stroke();
        ctx.strokeStyle = j % 2 ? "#bbfbff" : "#90a4ff";
        ctx.lineWidth = 2;
        ctx.stroke();
      }
      frame = requestAnimationFrame(draw);
    };
    frame = requestAnimationFrame(draw);
    return () => {
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", resize);
    };
  }, [mask, params]);
  return mask ? (
    <div className="mask">
      <p>放松双眼，望向远处</p>
      <strong>{remaining}s</strong>
      <button autoFocus onClick={() => skip.current()}>
        紧急跳过 (Esc)
      </button>
    </div>
  ) : (
    <canvas ref={canvas} aria-label="电弧特效" />
  );
}
