import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { changeWindow } from "../../ipc";

function dismiss() {
  if (!isTauri()) {
    location.replace("./");
    return;
  }
  void changeWindow("close_overlay").catch(console.error);
}

export function Overlay({ mask }: { mask: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [remaining, setRemaining] = useState(20);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") dismiss();
    };
    if (mask) {
      const end = Date.now() + 20_000;
      const timer = setInterval(() => {
        const seconds = Math.max(0, Math.ceil((end - Date.now()) / 1000));
        setRemaining(seconds);
        if (seconds === 0) {
          clearInterval(timer);
          dismiss();
        }
      }, 200);
      window.addEventListener("keydown", key);
      return () => {
        clearInterval(timer);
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
  }, [mask]);
  return mask ? (
    <div className="mask">
      <p>放松双眼，望向远处</p>
      <strong>{remaining}s</strong>
      <button autoFocus onClick={dismiss}>
        紧急跳过 (Esc)
      </button>
    </div>
  ) : (
    <canvas ref={canvas} aria-label="电弧特效" />
  );
}
