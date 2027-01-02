import { SkillSelect, SoundControls, useSound } from "../../audio/controls";
import { primarySkill, skillLabels, type Skill } from "../../engine3d/skills";
import { useReduced } from "../reduced";
import { useEffect, useRef, useState } from "react";
import { isTauri } from "@tauri-apps/api/core";
import { createRig } from "../../engine3d/rig";
import { Raycaster, Vector2, WebGLRenderer } from "three";
import {
  Player,
  stageDistance,
  framingCenter,
  cameraForPet,
  actionLabels,
  faceLabels,
  defaultFace,
} from "../../engine3d/player";
import {
  visiblePets,
  petLabels,
  type PetId,
  actions,
  expressions,
  type PetAnimationState,
  type PetExpression,
} from "../../engine3d/types";
import {
  dragPet,
  openSpotlight,
  hermesMarkRead,
  ignoreCursor,
  petPointer,
  report,
  type Telemetry,
  petPacksList,
  petPackLoadGlb,
  type PackInventory,
  onHost,
  behaviorEvent,
  confirmReminder,
  skipReminder,
  skipBatch,
  snoozeReminder,
  startRest,
  type ActiveReminder,
  type StageHermesBubble,
  type StageUpdate,
  type Emotion,
} from "../../ipc";
import { hitState } from "../../geometry";
import {
  batchItemCopy,
  hasRestAction,
  singleBubbleCopy,
  singleConfirmLabel,
  SNOOZE_OPTIONS,
} from "../shared/reminders";
import { useStageFeedback } from "./feedback";
import { bindStageSettings } from "./preferences";

const fps = { paused_zero: 0, low_sleep: 12, idle: 30, interactive: 60 };
const animations: Record<string, PetAnimationState> = {
  rest: "sleep",
  sleep: "sleep",
  stretch_yawn: "sleepy",
  welcome_back: "bounce_happy",
  taskbar_wander: "walk",
  peek_cursor: "peek_cursor",
  late_night_concern: "sleepy",
  species_shadow_flicker: "peek_cursor",
  species_spark_sneeze: "surprised",
  pet_head: "petted",
  drag_start: "surprised",
};
const faces: Record<Emotion, PetExpression> = {
  happy: "happy",
  content: "neutral",
  playful: "happy",
  mischievous: "proud_smug",
  sleepy: "sleepy",
  bored: "sulking",
  concerned: "surprised",
  annoyed: "angry",
  proud: "proud_smug",
};

export function Stage() {
  const [bubble, setBubble] = useState<{ text: string; active: ActiveReminder | null } | null>(null);
  const [hermesBubble, setHermesBubble] = useState<Exclude<StageHermesBubble, { kind: "clear" }> | null>(
    null,
  );
  const [snoozeOpen, setSnoozeOpen] = useState(false);
  const bubbleRef = useRef<HTMLDivElement>(null);
  const localUntil = useRef(0);
  const ref = useRef<HTMLCanvasElement>(null);
  const [menu, setMenu] = useState(false);
  const { problem, current: issue, warn, clearIssue } = useStageFeedback();
  const [through, setThrough] = useState(false);
  const [attempt, retry] = useState(0);
  const popup = useRef<HTMLDivElement>(null);
  const active = useRef<Player | null>(null);
  const [pet, setPet] = useState<PetId>("pikachu");
  const [inventory, setInventory] = useState<PackInventory | null>(null);
  const [pack, setPack] = useState<{ id: string; name: string } | null>(null);
  const [packStatus, setPackStatus] = useState("");
  const [packError, setPackError] = useState("");
  const builtin = useRef<PetId>("pikachu");
  useEffect(() => {
    if (!menu || !isTauri()) return;
    let open = true;
    void petPacksList()
      .then((data) => {
        if (open) setInventory(data);
      })
      .catch(() => {
        if (open) setPackError("无法读取本地外观，请重新打开菜单。");
      });
    return () => {
      open = false;
    };
  }, [menu]);
  async function loadPack(id: string) {
    try {
      const result = await active.current?.switchGlb(petPackLoadGlb(id));
      if (result) {
        setPack({ id, name: result.manifest.display_name });
        setPackStatus(result.warnings.join("。"));
        setPackError("");
      }
    } catch {
      setPackError("无法载入外观，已保留当前角色。");
    }
  }
  const [action, setAction] = useState<PetAnimationState>("idle");
  const [face, setFace] = useState<PetExpression>("neutral");
  const [reduced, setReduced] = useReduced();
  const [skill, selectSkill] = useState<Skill>(() => primarySkill(pet));
  const audio = useSound();
  const { synth } = audio;
  useEffect(() => {
    const canvas = ref.current!;
    let dnd = false;
    const syncAudio = () => synth.setEnvironment(hidden() || lost, dnd, !!document.fullscreenElement);
    const native = isTauri();
    let hostHidden = false;
    let targetFps = 30;
    const hidden = () => hostHidden || document.hidden || targetFps === 0;
    const sample: Telemetry = {
      fps: 0,
      draw_calls: 0,
      hit_test_state: "background",
      ignore_cursor_events: native,
      webgl_context_losses: 0,
      error: null,
    };
    let through = false;
    let locked = false;
    let renderer: WebGLRenderer;
    try {
      const context = canvas.getContext("webgl2", { alpha: true, antialias: true, premultipliedAlpha: true });
      if (!context) throw Error("WebGL2");
      renderer = new WebGLRenderer({ canvas, context, alpha: true, antialias: true });
      renderer.setClearColor(0, 0);
      clearIssue("graphics");
      clearIssue("context");
    } catch {
      warn("graphics");
      if (native) {
        void ignoreCursor(true).catch(() => warn("cursor"));
        void report({ ...sample, error: "graphics" }).catch(() => {});
      }
      // Retry driver initialization a bounded number of times. Never spin on a broken GPU.
      const timer =
        attempt < 3 ? window.setTimeout(() => retry((n) => n + 1), 3000 * (attempt + 1)) : undefined;
      return () => window.clearTimeout(timer);
    }
    const ray = new Raycaster();
    const camera = cameraForPet();
    let player = (active.current = new Player(createRig(builtin.current)));
    if (attempt && pack) {
      setPack(null);
      setPackStatus("");
      void loadPack(pack.id);
    }
    let previous = 0;
    function resize() {
      if (hidden() || lost) return;
      renderer.setPixelRatio(Math.min(2, devicePixelRatio));
      renderer.setSize(innerWidth, innerHeight, false);
      camera.aspect = innerWidth / innerHeight;
      camera.position.z = stageDistance / Math.min(1, camera.aspect);
      camera.updateProjectionMatrix();
      camera.updateMatrixWorld();
    }
    function onHide() {
      hostHidden = true;
      visibility();
    }
    function onShow() {
      hostHidden = false;
      preferences?.refresh();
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
      dragging = false,
      polling = false;
    let start: [number, number] | null = null;
    let point: [number, number] | null = null;
    let state = 0;
    function hit(p: [number, number]) {
      if (hidden() || lost || disposed || through) return false;
      ray.setFromCamera(new Vector2(p[0] * 2 - 1, 1 - p[1] * 2), camera);
      return ray.intersectObjects(player.rig.hitColliderMeshes, false).length > 0;
    }
    // One in-flight IPC at a time. Reconcile again if the ray changed in flight.
    async function syncCursor() {
      if (!native || busy || disposed || sample.ignore_cursor_events === !state) return;
      busy = true;
      try {
        while (!disposed && sample.ignore_cursor_events !== !state) {
          const ignore = !state;
          const actual = await ignoreCursor(ignore);
          if (actual === null) break;
          sample.ignore_cursor_events = actual;
          if (actual !== ignore) break;
          clearIssue("cursor");
        }
      } catch {
        if (!disposed) warn("cursor");
      } finally {
        busy = false;
      }
    }
    function test(p: [number, number] | null) {
      if (disposed) return;
      if (through || lost || hidden()) p = null;
      const overMenu =
        p &&
        [popup.current, bubbleRef.current].some((element) => {
          const rect = element?.getBoundingClientRect();
          return (
            rect &&
            rect.left <= p[0] * innerWidth &&
            rect.right >= p[0] * innerWidth &&
            rect.top <= p[1] * innerHeight &&
            rect.bottom >= p[1] * innerHeight
          );
        });
      state = hitState(state, p ? overMenu || !!start || hit(p) : null);
      player.setPointer(p ? 2 * p[0] - 1 : 0, p ? 2 * p[1] - 1 : 0);
      sample.hit_test_state = state ? "mesh" : "background";
      if (!state) setMenu(false);
      void syncCursor();
    }
    let misses = 0,
      nextPoll = 0,
      generation = 0;
    async function poll() {
      if (polling || dragging || lost || hidden() || disposed || through || performance.now() < nextPoll)
        return;
      const epoch = generation;
      polling = true;
      const stamp = lastHit;
      try {
        const p = native ? await petPointer() : point;
        if (disposed || epoch !== generation) return;
        if (misses) clearIssue("pointer");
        misses = nextPoll = 0;
        if (stamp === lastHit) test(p);
      } catch {
        if (disposed || epoch !== generation || stamp !== lastHit) return;
        test(null);
        nextPoll = performance.now() + Math.min(4000, 125 * 2 ** Math.min(++misses, 5));
        if (misses >= 3) warn("pointer");
      } finally {
        polling = false;
      }
    }
    const xy = (e: MouseEvent): [number, number] => [e.clientX / innerWidth, e.clientY / innerHeight];
    function move(e: PointerEvent) {
      if (hidden() || lost || through || dragging) return;
      point = xy(e);
      const now = performance.now();
      if (now - lastHit >= 55) {
        lastHit = now;
        test(point);
      }
      if (state) lastAction = now;
      if (start && e.buttons & 1 && Math.hypot(e.clientX - start[0], e.clientY - start[1]) > 4) {
        start = null;
        if (locked || dragging) return;
        dragging = true;
        generation++;
        void behaviorEvent("drag_start").catch(() => warn("interaction"));
        void dragPet()
          .catch(() => {
            if (!disposed) warn("position");
          })
          .finally(() => {
            dragging = false;
            if (!disposed) void poll();
          });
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
      if (start && hit(xy(e))) {
        player.pet();
        void synth.play("pet_head");
        void behaviorEvent("pet_head").catch(() => warn("interaction"));
      }
      start = null;
    }
    function doubleClick(e: MouseEvent) {
      if (hit(xy(e))) void openSpotlight().catch(() => warn("chat"));
    }
    function contextMenu(e: MouseEvent) {
      e.preventDefault();
      if (hit(xy(e))) {
        point = xy(e);
        test(point);
        setMenu(true);
        lastAction = performance.now();
      }
    }
    function draw(t: number) {
      if (lost || disposed || hidden()) return;
      frame = requestAnimationFrame(draw);
      const interval =
        1000 /
        (player.active || t - lastAction < 1200
          ? 60
          : native
            ? targetFps
            : player.action === "sleep"
              ? 12
              : 30);
      if (t - last < interval - 0.7) return;
      last = Math.max(last + interval, t - interval * 0.5);
      camera.position.x = player.rig.petId === "gengar" ? 0 : framingCenter.x;
      player.render(renderer, camera, previous ? Math.min(0.1, (t - previous) / 1000) : 0);
      previous = t;
      sample.draw_calls = renderer.info.render.calls;
      frames++;
    }
    function publish() {
      const now = performance.now();
      sample.fps = lost || hidden() ? 0 : Math.round((1000 * frames) / Math.max(1, now - since));
      since = now;
      frames = 0;
      sample.error = lost ? "context" : issue.current;
      if (!hidden()) void report(sample).catch(() => {});
    }
    function syncPolling() {
      generation++;
      nextPoll = misses = 0;
      if (through || hidden() || lost) {
        window.clearInterval(timer);
        timer = undefined;
        start = point = null;
        test(null);
      } else {
        timer ??= window.setInterval(poll, 60);
      }
    }
    function visibility() {
      syncAudio();
      syncPolling();
      cancelAnimationFrame(frame);
      // Native and DOM visibility events can describe the same transition.
      if (hidden() || lost) {
        window.clearInterval(stats);
        stats = undefined;
      } else {
        stats ??= window.setInterval(publish, 1000);
      }
      if (lost || hidden()) {
        publish();
        return;
      }
      previous = last = 0;
      since = performance.now();
      frames = 0;
      resize();
      frame = requestAnimationFrame(draw);
    }
    let recoveryTimer: number | undefined;
    function onLoss(e: Event) {
      e.preventDefault();
      lost = true;
      sample.webgl_context_losses++;
      warn("context");
      visibility();
      // Dispose before Three installs a new GL context. Old handles are invalid there.
      player.dispose();
      // Some drivers never send webglcontextrestored. Replacing the canvas
      // gives a fresh context without a recurring webview reload loop.
      if (attempt < 3)
        recoveryTimer = window.setTimeout(() => {
          if (!disposed && lost) retry((n) => n + 1);
        }, 10000);
    }
    function restore() {
      window.clearTimeout(recoveryTimer);
      // Three restores internal GL state first. Recreate the GPU resources.
      const { action, face, charge, reduced } = player;
      const restorePack = player.rig.renderMode === "glb" ? player.rig.petId : null;
      const id = builtin.current;
      player = active.current = new Player(createRig(id));
      Object.assign(player, { action, face, charge, reduced });
      if (restorePack) {
        setPack(null);
        setPackStatus("");
        void loadPack(restorePack);
      }
      lost = false;
      sample.error = null;
      clearIssue("context");
      visibility();
    }
    window.addEventListener("pointermove", move);
    document.documentElement.addEventListener("pointerleave", leave);
    canvas.addEventListener("pointerdown", press);
    canvas.addEventListener("dblclick", doubleClick);
    canvas.addEventListener("pointerup", release);
    canvas.addEventListener("contextmenu", contextMenu);
    canvas.addEventListener("webglcontextlost", onLoss);
    canvas.addEventListener("webglcontextrestored", restore);
    let bubbleTimer: number | undefined;
    function clear() {
      synth.stopAll();
      window.clearTimeout(bubbleTimer);
      setSnoozeOpen(false);
      setBubble(null);
      setHermesBubble(null);
      localUntil.current = 0;
      player.clearEffects();
      setAction("idle");
      setFace("neutral");
    }
    function update({ pet_id, directive, active, actions, mode, skill }: StageUpdate) {
      if (disposed || lost) return;
      // GLB is a local visual override. Director ticks still drive behavior.
      if (builtin.current !== pet_id) {
        selectSkill(primarySkill(pet_id));
        synth.stopAll();
      }
      dnd = mode === "dnd";
      builtin.current = pet_id;
      setPet(pet_id);
      if (player.rig.renderMode === "procedural" && player.rig.petId !== pet_id) player.switchPet(pet_id);
      const paused = targetFps === 0;
      targetFps = fps[directive.target_fps_tier];
      syncAudio();
      if (paused !== (targetFps === 0)) {
        if (!targetFps) clear();
        visibility();
      }
      if (hidden()) return;
      if (!popup.current && !player.active && performance.now() >= localUntil.current) {
        const action = animations[directive.animation_state] ?? "idle";
        const face = faces[directive.expression];
        Object.assign(player, { action, face, charge: 0 });
        setAction(action);
        setFace(face);
      }
      let text = directive.bubble_text;
      for (const item of actions) {
        if (item.kind === "bubble") text = item.data;
        if (item.kind === "cheat_caught") void synth.play("cheat_caught");
        if (
          item.kind === "click_through_vfx" ||
          item.kind === "rest_overlay" ||
          item.kind === "volume_adjusted"
        ) {
          const id = skill ?? primarySkill(pet_id);
          if (player.cast(id)) void synth.play(id);
        }
      }
      if (active) {
        window.clearTimeout(bubbleTimer);
        setBubble((prev) => ({
          text: text ?? prev?.text ?? active.title,
          active,
        }));
      } else if (text) {
        window.clearTimeout(bubbleTimer);
        setSnoozeOpen(false);
        setBubble({ text, active: null });
        bubbleTimer = window.setTimeout(() => setBubble(null), 5000);
      } else {
        setSnoozeOpen(false);
        setBubble((prev) => (prev?.active ? null : prev));
      }
    }
    const listeners = [
      onHost("pet-stage", "stage-hidden", onHide),
      onHost("pet-stage", "stage-shown", onShow),
      onHost("pet-stage", "emergency-clear", clear),
      onHost<StageUpdate>("pet-stage", "director-update", update),
      onHost<StageHermesBubble>("pet-stage", "hermes-bubble", (payload) => {
        if (!payload || payload.kind === "clear") {
          setHermesBubble(null);
          return;
        }
        setHermesBubble((prev) => {
          // Strict priority: approval_needed always supersedes reply_ready.
          if (prev?.kind === "approval_needed" && payload.kind === "reply_ready") {
            return prev;
          }
          return payload;
        });
      }),
    ];
    window.addEventListener("resize", resize);
    document.addEventListener("visibilitychange", visibility);
    document.addEventListener("fullscreenchange", syncAudio);
    let timer: number | undefined, stats: number | undefined;
    const preferences = native
      ? bindStageSettings(
          canvas,
          (next) => {
            canvas.style.opacity = String(next.opacity_percent / 100);
            locked = next.lock_position;
            canvas.dataset.locked = String(locked);
            setThrough(next.click_through);
            if (through === next.click_through) return;
            through = next.click_through;
            syncPolling();
          },
          () => warn("preferences"),
        )
      : null;
    visibility();
    return () => {
      disposed = true;
      preferences?.dispose();
      window.clearTimeout(recoveryTimer);
      cancelAnimationFrame(frame);
      window.clearInterval(timer);
      window.clearInterval(stats);
      window.removeEventListener("pointermove", move);
      document.documentElement.removeEventListener("pointerleave", leave);
      canvas.removeEventListener("pointerdown", press);
      canvas.removeEventListener("dblclick", doubleClick);
      canvas.removeEventListener("pointerup", release);
      canvas.removeEventListener("contextmenu", contextMenu);
      canvas.removeEventListener("webglcontextlost", onLoss);
      canvas.removeEventListener("webglcontextrestored", restore);
      window.clearTimeout(bubbleTimer);
      listeners.forEach((stop) => stop());
      window.removeEventListener("resize", resize);
      document.removeEventListener("visibilitychange", visibility);
      document.removeEventListener("fullscreenchange", syncAudio);
      if (!lost) player.dispose();
      active.current = null;
      renderer.dispose();
    };
  }, [synth, attempt, issue, warn, clearIssue]);
  useEffect(() => {
    if (active.current) active.current.reduced = reduced;
  }, [reduced, attempt]);
  return (
    <div className="stage">
      <canvas
        key={attempt}
        ref={ref}
        aria-label={(pack?.name ?? petLabels[pet]) + " · 左键摸头，右键菜单"}
        data-pet={pack ? "glb" : pet}
      />
      {/* Priority: ActiveReminder > approval_needed > reply_ready > idle banter */}
      {bubble?.active ? (() => {
        const act = bubble.active;
        const items = act.items ?? [];
        const isBatch = items.length >= 2;
        const needsSnooze = act.verification_class !== "system_inferred";
        return (
          <div ref={bubbleRef} className={"stage-bubble" + (isBatch ? " stage-batch" : "")} role="status">
            {isBatch ? (
              <>
                <strong className="stage-batch-title">☀️ 休息一下吧！</strong>
                <ul className="stage-batch-list">
                  {items.map((item) => (
                    <li key={item.run_id} className={item.settled ? "settled" : ""}>
                      <span>{batchItemCopy(item)}</span>
                      {item.settled ? (
                        <small>{item.verification_class === "skipped" ? "已跳过" : "已处理"}</small>
                      ) : (
                        <button
                          onClick={() =>
                            void confirmReminder(item.run_id)
                              .then(() => {
                                if (isTauri() && item.rule_type === "drink_water")
                                  void synth.play("drink_water");
                              })
                              .catch(() => warn("reminder"))
                          }
                        >
                          {item.verification_class === "system_inferred" ? "确认" : "完成"}
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
                {!through && (
                  <div className="stage-bubble-actions">
                    {!act.rest_started && hasRestAction(items) && (
                      <button
                        className="stage-primary"
                        onClick={() =>
                          void startRest(act.run_id).catch(() => warn("reminder"))
                        }
                      >
                        开始休息
                      </button>
                    )}
                    {needsSnooze && (
                      <button
                        aria-expanded={snoozeOpen}
                        onClick={() => setSnoozeOpen((open) => !open)}
                      >
                        稍后提醒 ▾
                      </button>
                    )}
                    <button
                      onClick={() =>
                        void skipBatch(act.run_id).catch(() => warn("reminder"))
                      }
                    >
                      跳过
                    </button>
                  </div>
                )}
                {!through && needsSnooze && snoozeOpen && (
                  <div className="stage-snooze-menu" role="menu" aria-label="延期时长">
                    {SNOOZE_OPTIONS.map(([mins, label]) => (
                      <button
                        key={mins}
                        role="menuitem"
                        onClick={() => {
                          setSnoozeOpen(false);
                          void snoozeReminder(act.run_id, mins, true).catch(() => warn("reminder"));
                        }}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                )}
              </>
            ) : (
              <>
                <div className="stage-bubble-text">{singleBubbleCopy(act, bubble.text)}</div>
                {!through && (
                  <div className="stage-bubble-actions">
                    <button
                      className="stage-primary"
                      onClick={() =>
                        void confirmReminder(act.run_id)
                          .then(() => {
                            if (isTauri() && act.rule_type === "drink_water")
                              void synth.play("drink_water");
                          })
                          .catch(() => warn("reminder"))
                      }
                    >
                      {act.verification_class === "system_inferred"
                        ? "确认已休息"
                        : singleConfirmLabel(act.rule_type)}
                    </button>
                    {needsSnooze && (
                      <button
                        aria-expanded={snoozeOpen}
                        onClick={() => setSnoozeOpen((open) => !open)}
                      >
                        稍后提醒 ▾
                      </button>
                    )}
                    <button onClick={() => void skipReminder(act.run_id).catch(() => warn("reminder"))}>
                      跳过
                    </button>
                  </div>
                )}
                {!through && needsSnooze && snoozeOpen && (
                  <div className="stage-snooze-menu" role="menu" aria-label="延期时长">
                    {SNOOZE_OPTIONS.map(([mins, label]) => (
                      <button
                        key={mins}
                        role="menuitem"
                        onClick={() => {
                          setSnoozeOpen(false);
                          void snoozeReminder(act.run_id, mins, false).catch(() => warn("reminder"));
                        }}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                )}
              </>
            )}
          </div>
        );
      })() : hermesBubble ? (
        <div
          ref={bubbleRef}
          className={
            "stage-bubble stage-hermes-bubble" +
            (hermesBubble.kind === "approval_needed" ? " stage-hermes-approval" : "")
          }
          role="status"
        >
          <div className="stage-bubble-text">
            {hermesBubble.kind === "approval_needed"
              ? `需要你的确认：${hermesBubble.summary}`
              : hermesBubble.preview || "Hermes 已回复，点击查看"}
          </div>
          {!through && (
            <div className="stage-bubble-actions">
              <button
                className="stage-primary"
                onClick={() => {
                  const target = hermesBubble;
                  setHermesBubble(null);
                  void hermesMarkRead(target.session_id).catch(() => {});
                  void openSpotlight(
                    target.session_id,
                    target.kind === "approval_needed" ? target.request_id : undefined,
                  ).catch(() => warn("chat"));
                }}
              >
                {hermesBubble.kind === "approval_needed" ? "查看审批" : "查看回复"}
              </button>
              <button
                onClick={() => {
                  const sid = hermesBubble.session_id;
                  setHermesBubble(null);
                  void hermesMarkRead(sid).catch(() => {});
                }}
              >
                忽略
              </button>
            </div>
          )}
        </div>
      ) : bubble ? (
        <div ref={bubbleRef} className="stage-bubble" role="status">
          <div className="stage-bubble-text">{bubble.text}</div>
        </div>
      ) : null}
      {menu && (
        <div
          ref={popup}
          className="mesh-menu"
          onKeyDown={(e) => {
            if (e.key === "Escape") setMenu(false);
          }}
        >
          <label>
            角色{" "}
            <select
              aria-label="角色"
              value={pack ? "glb:" + pack.id : pet}
              onChange={(e) => {
                const value = e.target.value;
                if (value.startsWith("glb:")) {
                  void loadPack(value.slice(4));
                  return;
                }
                const id = value as PetId;
                synth.stopAll();
                active.current?.switchPet(id);
                setPack(null);
                setPackError("");
                setPackStatus("");
                setPet(id);
                selectSkill(primarySkill(id));
                builtin.current = id;
                if (isTauri()) void behaviorEvent({ switch_pet: id }).catch(() => warn("interaction"));
              }}
            >
              {(visiblePets.includes(pet) ? visiblePets : [...visiblePets, pet]).map((id) => (
                <option key={id} value={id}>
                  {petLabels[id]}
                </option>
              ))}
              {inventory?.available.map((m) => (
                <option key={m.pack_id} value={"glb:" + m.pack_id}>
                  {m.display_name} · GLB
                </option>
              ))}
              {pack && !inventory?.available.some((m) => m.pack_id === pack.id) && (
                <option value={"glb:" + pack.id}>{pack.name} · GLB</option>
              )}
            </select>
          </label>
          {(packStatus || packError || !!inventory?.rejected.length) && (
            <div className="pack-notice" role="status">
              {packError || packStatus}
              {inventory?.rejected.map((r) => (
                <div key={r.pack_id}>{r.pack_id} · 外观校验未通过</div>
              ))}
            </div>
          )}
          <label>
            动作{" "}
            <select
              value={action}
              onChange={(e) => {
                const a = e.target.value as PetAnimationState;
                const f = defaultFace[a] ?? "neutral";
                localUntil.current = performance.now() + 5000;
                setAction(a);
                setFace(f);
                Object.assign(active.current!, { action: a, face: f, charge: a === "charge" ? 1 : 0 });
              }}
            >
              {actions.map((a) => (
                <option key={a} value={a}>
                  {actionLabels[a]}
                </option>
              ))}
            </select>
          </label>
          <label>
            表情{" "}
            <select
              value={face}
              onChange={(e) => {
                const f = e.target.value as PetExpression;
                setFace(f);
                localUntil.current = performance.now() + 5000;
                active.current!.face = f;
              }}
            >
              {expressions.map((f) => (
                <option key={f} value={f}>
                  {faceLabels[f]}
                </option>
              ))}
            </select>
          </label>
          <label>
            <input
              type="checkbox"
              checked={reduced}
              onChange={(e) => {
                setReduced(e.target.checked);
                active.current!.reduced = e.target.checked;
              }}
            />
            减弱闪烁并关闭震动
          </label>
          <SkillSelect skill={skill} change={selectSkill} />
          <SoundControls audio={audio} />
          <div>
            <button
              onClick={() => {
                if (active.current?.cast(skill)) void synth.play(skill);
                setMenu(false);
              }}
            >
              释放{skillLabels[skill]}
            </button>
            <button onClick={() => setMenu(false)}>关闭</button>
          </div>
        </div>
      )}
      {problem && (
        <span className="stage-notice" role="status">
          {problem}
        </span>
      )}
    </div>
  );
}
