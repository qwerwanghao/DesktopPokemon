import { useEffect, useRef, useState } from "react";
import { WebGLRenderer } from "three";
import { Player, cameraForPet } from "../../engine3d/player";
import { createRig } from "../../engine3d/rig";
import { skills, lifetime, skillLabels, type Skill } from "../../engine3d/skills";
import { readReduced } from "../reduced";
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

function Effect({ skill, mask }: { skill: Skill; mask: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const el = canvas.current!;
    const context = el.getContext("webgl2", { alpha: true, antialias: true });
    if (!context) {
      if (!mask) dismiss();
      return;
    }
    const renderer = new WebGLRenderer({ canvas: el, context, alpha: true, antialias: true });
    const camera = cameraForPet();
    const player = new Player(createRig(skill === "shadow_ball" ? "gengar" : "pikachu"));
    player.reduced = readReduced();
    // The stage owns the pet. Only Quick Attack needs its mesh in this
    // scene to project the dash and the four transparent echoes.
    player.rig.root.visible = skill === "quick_attack";
    function resize() {
      renderer.setSize(innerWidth, innerHeight, false);
      camera.aspect = innerWidth / innerHeight;
      camera.position.z = skill === "quick_attack" ? 10 : 6.15;
      camera.updateProjectionMatrix();
    }
    const move = (e: PointerEvent) =>
      player.setPointer((2 * e.clientX) / innerWidth - 1, (2 * e.clientY) / innerHeight - 1, false);
    resize();
    const aim = (window as Window & { petAim?: [number, number] }).petAim;
    if (aim) player.setPointer(2 * aim[0] - 1, 2 * aim[1] - 1, false);
    player.cast(skill);
    let frame = 0,
      previous = performance.now(),
      done = false;
    function close() {
      if (done) return;
      done = true;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", resize);
      window.removeEventListener("pointermove", move);
      player.dispose();
      renderer.dispose();
      el.hidden = true;
      el.style.display = "none";
    }
    function end() {
      close();
      if (!mask) dismiss();
    }
    const timer = setTimeout(end, lifetime(skill) * 1000 + 250);
    function draw(now: number) {
      player.render(renderer, camera, Math.max(0, (now - previous) / 1000));
      previous = now;
      if (player.active) frame = requestAnimationFrame(draw);
      else end();
    }
    window.addEventListener("resize", resize);
    window.addEventListener("pointermove", move);
    frame = requestAnimationFrame(draw);
    return close;
  }, [mask, skill]);
  return (
    <canvas
      ref={canvas}
      style={{ position: "fixed", inset: 0, pointerEvents: "none" }}
      aria-label={skillLabels[skill]}
      data-skill={skill}
    />
  );
}

export function Overlay({ mask }: { mask: boolean }) {
  const skill =
    skills.find((id) => id === new URLSearchParams(location.search).get("skill")) ?? "thunderbolt";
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
  }, [mask, params]);
  return mask ? (
    <div className="mask">
      {skill === "hypnosis_night_shade" && <Effect skill={skill} mask />}
      <p>放松双眼，望向远处</p>
      <strong>{remaining}s</strong>
      <button autoFocus onClick={() => skip.current()}>
        紧急跳过 (Esc)
      </button>
    </div>
  ) : (
    <Effect skill={skill} mask={false} />
  );
}
