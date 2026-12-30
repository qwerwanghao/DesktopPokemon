import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import {
  Color,
  DirectionalLight,
  HemisphereLight,
  Mesh,
  MeshStandardMaterial,
  PerspectiveCamera,
  Raycaster,
  Scene,
  SphereGeometry,
  Vector2,
  WebGLRenderer,
} from "three";
import { dragPet, ignoreCursor, petPointer, report, type Telemetry } from "../../ipc";
import { hitState } from "../../geometry";

export function Stage() {
  const ref = useRef<HTMLCanvasElement>(null);
  const [menu, setMenu] = useState(false);
  const [problem, setProblem] = useState("");
  const hue = useRef(0);
  useEffect(() => {
    const canvas = ref.current!;
    const native = isTauri();
    let hostHidden = false;
    const hidden = () => hostHidden || document.hidden;
    const sample: Telemetry = {
      fps: 0,
      draw_calls: 0,
      hit_test_state: "background",
      ignore_cursor_events: native,
      webgl_context_losses: 0,
      error: null,
    };
    function fail(e: unknown) {
      sample.error = e instanceof Error ? e.message : JSON.stringify(e);
      setProblem(sample.error ?? "WebGL2 不可用");
      if (!hidden()) void report(sample).catch(console.error);
    }
    const context = canvas.getContext("webgl2", { alpha: true, antialias: true, premultipliedAlpha: true });
    if (!context) {
      fail(new Error("WebGL2 不可用"));
      return;
    }
    const renderer = new WebGLRenderer({ canvas, context, alpha: true, antialias: true });
    renderer.setClearColor(0, 0);
    const ray = new Raycaster();
    const camera = new PerspectiveCamera(42, 1, 0.1, 20);
    camera.position.z = 3.8;
    const scene = new Scene();
    const key = new DirectionalLight(0xe1fff9, 3);
    const rim = new DirectionalLight(0xb29aff, 4);
    rim.position.set(2, 1, -1);
    scene.add(key, rim, new HemisphereLight(0xdbfaff, 0x412958, 1.7));
    const sphere = new Mesh(
      new SphereGeometry(1, 64, 40),
      new MeshStandardMaterial({
        roughness: 0.22,
        metalness: 0.16,
      }),
    );
    const colors = [new Color(0x22c4ae), new Color(0x9361fa), new Color(0xff9960)];
    scene.add(sphere);
    function resize() {
      renderer.setPixelRatio(Math.min(2, devicePixelRatio));
      renderer.setSize(innerWidth, innerHeight, false);
      camera.aspect = innerWidth / innerHeight;
      camera.updateProjectionMatrix();
    }
    resize();
    function onHide() {
      hostHidden = true;
      visibility();
    }
    function onShow() {
      hostHidden = false;
      visibility();
    }
    let disposed = false,
      lost = false,
      frame = 0,
      last = 0,
      frames = 0,
      since = performance.now();
    let lastAction = 0,
      lastHit = 0,
      busy = false,
      polling = false;
    let start: [number, number] | null = null;
    let point: [number, number] | null = null;
    let state = 0;
    function hit(p: [number, number]) {
      ray.setFromCamera(new Vector2(p[0] * 2 - 1, 1 - p[1] * 2), camera);
      return ray.intersectObject(sphere, false).length > 0;
    }
    // One in-flight IPC at a time. Reconcile again if the ray changed in flight.
    async function syncCursor() {
      if (!native || busy || disposed || sample.ignore_cursor_events === !state) return;
      busy = true;
      try {
        while (!disposed && !hidden() && sample.ignore_cursor_events !== !state) {
          const ignore = !state;
          await ignoreCursor(ignore);
          sample.ignore_cursor_events = ignore;
        }
      } catch (e) {
        fail(e);
      } finally {
        busy = false;
      }
    }
    function test(p: [number, number] | null) {
      state = hitState(state, p && !lost && !hidden() ? hit(p) : null);
      sample.hit_test_state = state ? "mesh" : "background";
      if (!state) setMenu(false);
      void syncCursor();
    }
    async function poll() {
      if (polling || lost || hidden() || disposed) return;
      polling = true;
      const stamp = lastHit;
      try {
        const p = native ? await petPointer() : point;
        if (!disposed && stamp === lastHit) test(p);
      } catch (e) {
        test(null);
        fail(e);
      } finally {
        polling = false;
      }
    }
    const xy = (e: MouseEvent): [number, number] => [e.clientX / innerWidth, e.clientY / innerHeight];
    function move(e: PointerEvent) {
      point = xy(e);
      const now = performance.now();
      if (now - lastHit >= 55) {
        lastHit = now;
        test(point);
      }
      if (state) lastAction = now;
      if (start && e.buttons & 1 && Math.hypot(e.clientX - start[0], e.clientY - start[1]) > 4) {
        start = null;
        void dragPet().catch(fail);
      }
    }
    function leave() {
      point = null;
      start = null;
      if (!native) test(null);
    }
    function press(e: PointerEvent) {
      if (e.button !== 0 || !hit(xy(e))) return;
      start = [e.clientX, e.clientY];
      setMenu(false);
      lastAction = performance.now();
    }
    function release(e: PointerEvent) {
      if (start && hit(xy(e))) hue.current++;
      start = null;
    }
    function contextMenu(e: MouseEvent) {
      e.preventDefault();
      if (hit(xy(e))) {
        setMenu(true);
        lastAction = performance.now();
      }
    }
    function draw(t: number) {
      if (lost || disposed || hidden()) return;
      frame = requestAnimationFrame(draw);
      const interval = 1000 / (t - lastAction < 1200 ? 60 : 30);
      if (t - last < interval - 0.7) return;
      last = Math.max(last + interval, t - interval * 0.5);
      key.position.set(Math.sin(t / 1250) * 3, 2, 2 + Math.cos(t / 1250));
      sphere.scale.setScalar(1 + 0.025 * Math.sin(t / 670));
      sphere.material.color.copy(colors[hue.current % colors.length]);
      renderer.render(scene, camera);
      sample.draw_calls = renderer.info.render.calls;
      frames++;
    }
    function publish() {
      const now = performance.now();
      sample.fps = lost || hidden() ? 0 : Math.round((1000 * frames) / Math.max(1, now - since));
      since = now;
      frames = 0;
      void report(sample).catch(console.error);
    }
    function visibility() {
      cancelAnimationFrame(frame);
      // Native and DOM visibility events can describe the same transition.
      if (hidden()) {
        if (stats === undefined) return;
        window.clearInterval(stats);
        stats = undefined;
      } else {
        stats ??= window.setInterval(publish, 1000);
      }
      if (lost || hidden()) {
        test(null);
        publish();
        return;
      }
      since = performance.now();
      frames = 0;
      resize();
      frame = requestAnimationFrame(draw);
    }
    function onLoss(e: Event) {
      e.preventDefault();
      lost = true;
      sample.webgl_context_losses++;
      sample.error = "WebGL 上下文丢失";
      visibility();
    }
    function restore() {
      // Three restores internal GL state first. Recreate the GPU resources.
      sphere.geometry.dispose();
      sphere.material.dispose();
      sphere.geometry = new SphereGeometry(1, 64, 40);
      sphere.material = new MeshStandardMaterial({ roughness: 0.22, metalness: 0.16 });
      lost = false;
      sample.error = null;
      setProblem("");
      visibility();
    }
    window.addEventListener("pointermove", move);
    document.documentElement.addEventListener("pointerleave", leave);
    canvas.addEventListener("pointerdown", press);
    canvas.addEventListener("pointerup", release);
    canvas.addEventListener("contextmenu", contextMenu);
    canvas.addEventListener("webglcontextlost", onLoss);
    canvas.addEventListener("webglcontextrestored", restore);
    window.addEventListener("stage-hidden", onHide);
    window.addEventListener("stage-shown", onShow);
    window.addEventListener("resize", resize);
    document.addEventListener("visibilitychange", visibility);
    const timer = setInterval(poll, 60);
    let stats: number | undefined = window.setInterval(publish, 1000);
    visibility();
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      clearInterval(timer);
      window.clearInterval(stats);
      window.removeEventListener("pointermove", move);
      document.documentElement.removeEventListener("pointerleave", leave);
      canvas.removeEventListener("pointerdown", press);
      canvas.removeEventListener("pointerup", release);
      canvas.removeEventListener("contextmenu", contextMenu);
      canvas.removeEventListener("webglcontextlost", onLoss);
      canvas.removeEventListener("webglcontextrestored", restore);
      window.removeEventListener("stage-hidden", onHide);
      window.removeEventListener("stage-shown", onShow);
      window.removeEventListener("resize", resize);
      document.removeEventListener("visibilitychange", visibility);
      sphere.geometry.dispose();
      sphere.material.dispose();
      renderer.dispose();
    };
  }, []);
  return (
    <div className="stage">
      <canvas ref={ref} aria-label="三维测试球" />
      {menu && (
        <button
          className="mesh-menu"
          onClick={() => {
            hue.current++;
            setMenu(false);
          }}
        >
          切换球体颜色
        </button>
      )}
      {problem && <span role="alert">{problem}</span>}
    </div>
  );
}
