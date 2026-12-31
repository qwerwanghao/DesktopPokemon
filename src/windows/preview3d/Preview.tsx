import { SkillSelect, SoundControls, useSound } from "../../audio/controls";
import { primarySkill, skillLabels, type Skill } from "../../engine3d/skills";
import { useReduced } from "../reduced";
import { isTauri } from "@tauri-apps/api/core";
import {
  directorSnapshot,
  onHost,
  type DirectorSnapshot,
  petPacksList,
  petPackLoadGlb,
  type PackInventory,
} from "../../ipc";
import { maxGlbBytes, previewManifest, type GlbPack } from "../../engine3d/packManifest";
import { angles, offset } from "./angles";
import { useEffect, useRef, useState } from "react";
import { WebGLRenderer } from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { createRig } from "../../engine3d/rig";
import { Sheets } from "./Sheets";
import mark from "../../mark.svg";
import {
  Player,
  framingCenter as target,
  actionLabels,
  cameraForPet,
  defaultFace,
  faceLabels,
} from "../../engine3d/player";
import {
  pets,
  petLabels,
  type PetId,
  actions,
  expressions,
  type PetAnimationState,
  type PetExpression,
} from "../../engine3d/types";

const wallpapers = { light: "浅色", dark: "深色", pattern: "花哨", black: "剪影" };
type Paper = keyof typeof wallpapers;
const sizes = [160, 200, 240];
const scales = [100, 125, 150];

export function Preview() {
  const sheet = new URLSearchParams(location.search).get("sheet");
  const pet = pets.find((id) => id === new URLSearchParams(location.search).get("pet")) ?? "pikachu";
  return sheet ? <Sheets sheet={sheet} pet={pet} /> : <Lab initial={pet} />;
}
export function Lab({ initial, embedded = false }: { initial: PetId; embedded?: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [pet, setPet] = useState<PetId>(initial);
  const [external, setExternal] = useState("");
  const [inventory, setInventory] = useState<PackInventory | null>(null);
  const [notice, setNotice] = useState("");
  const [packError, setPackError] = useState("");
  const pick = useRef<HTMLInputElement>(null);
  async function scan() {
    try {
      setInventory(await petPacksList());
      setPackError("");
    } catch (e) {
      setPackError(String(e));
    }
  }
  useEffect(() => {
    if (isTauri()) void scan();
  }, []);
  async function load(source: Promise<GlbPack>) {
    try {
      const player = view.current?.player;
      if (!player) {
        await source;
        throw Error("WebGL 2 不可用");
      }
      const result = await player.switchGlb(source);
      if (result) {
        setExternal(result.manifest.display_name);
        setNotice(result.warnings.join("。"));
        setPackError("");
        view.current?.reset("正面");
        setAngle("正面");
      }
    } catch (e) {
      setPackError("保留当前角色 · " + String(e));
    }
  }
  async function local(file: File) {
    if (file.size > maxGlbBytes) throw Error("GLB 超过 25 MiB");
    return { manifest: previewManifest(file.name), bytes: await file.arrayBuffer() };
  }
  const [angle, setAngle] = useState("正面");
  const [wall, setWall] = useState<Paper>("light");
  const [action, setAction] = useState<PetAnimationState>("idle");
  const [face, setFace] = useState<PetExpression>("neutral");
  const [tracking, setTracking] = useState(false);
  const [reduced, setReduced] = useReduced();
  const [skill, selectSkill] = useState<Skill>(() => primarySkill(initial));
  const audio = useSound();
  const { synth } = audio;
  useEffect(() => {
    let quiet = isTauri(),
      hidden = false,
      received = false;
    const sync = () => synth.setEnvironment(document.hidden || hidden, quiet, !!document.fullscreenElement);
    const update = (s: DirectorSnapshot) => {
      received = true;
      quiet = s.mode === "dnd" || s.auto_hidden_for_dnd;
      sync();
    };
    const stop = onHost<DirectorSnapshot>("main", "director-update", update);
    const hide = onHost("main", "main-hidden", () => {
      hidden = true;
      sync();
    });
    const show = onHost("main", "main-shown", () => {
      hidden = false;
      sync();
    });
    if (isTauri())
      void directorSnapshot()
        .then((s) => {
          if (s && !received) update(s);
        })
        .catch(() => setNotice("无法确认勿扰状态，音效已暂停"));
    const clear = onHost("main", "emergency-clear", () => {
      synth.stopAll();
      view.current?.player.clearEffects();
    });
    document.addEventListener("visibilitychange", sync);
    document.addEventListener("fullscreenchange", sync);
    sync();
    return () => {
      received = true;
      stop();
      hide();
      show();
      clear();
      document.removeEventListener("visibilitychange", sync);
      document.removeEventListener("fullscreenchange", sync);
    };
  }, [synth]);
  const [charge, setCharge] = useState(0);
  const [size, setSize] = useState(0);
  const [dpi, setDpi] = useState(100);
  const [error, setError] = useState("");
  const [stats, setStats] = useState({ fps: 0, triangles: 0, calls: 0, geometries: 0, textures: 0 });
  const options = useRef({ action, face, tracking, reduced, wall, charge });
  options.current = { action, face, tracking, reduced, wall, charge };
  const view = useRef<{ player: Player; reset: (a: string) => void } | null>(null);

  useEffect(() => {
    const el = canvas.current!;
    const context = el.getContext("webgl2", { alpha: true, antialias: true });
    if (!context) {
      setError("WebGL 2 不可用");
      return;
    }
    const renderer = new WebGLRenderer({ canvas: el, context, antialias: true, alpha: true });
    const camera = cameraForPet(),
      orbit = new OrbitControls(camera, el);
    orbit.enablePan = false;
    orbit.minDistance = 2.4;
    orbit.maxDistance = 11;
    orbit.target.copy(target);
    orbit.addEventListener("start", () => setAngle(""));
    const reset = (key: string) => {
      // The swept-back plate projects widest from the front-left.
      // Allow for it when a desktop-size canvas is square or narrow.
      const span =
        player.rig.renderMode === "procedural" && player.rig.petId === "pikachu" && key !== "正面"
          ? 8.3
          : 6.4;
      orbit.target.copy(target);
      if (player.rig.petId === "gengar") orbit.target.x = 0;
      camera.position.copy(orbit.target).add(offset(angles[key], Math.max(6.4, span / camera.aspect)));
      orbit.update();
    };
    const player = new Player(createRig(initial));
    view.current = { player, reset };
    const resize = new ResizeObserver(() => {
      const w = el.clientWidth,
        h = el.clientHeight;
      if (!w || !h) return;
      renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      reset("正面");
      setAngle("正面");
    });
    resize.observe(el);
    function move(e: PointerEvent) {
      const rect = el.getBoundingClientRect();
      player.setPointer(
        (2 * (e.clientX - rect.x)) / rect.width - 1,
        (2 * (e.clientY - rect.y)) / rect.height - 1,
        options.current.tracking,
      );
    }
    let id = 0,
      frames = 0,
      last = performance.now(),
      start = last;
    function frame(now: number) {
      const o = options.current;
      if (!o.tracking) player.rig.setLookAtTarget(0, 0);
      player.action = o.action;
      player.face = o.face;
      player.reduced = o.reduced;
      player.charge = o.charge;
      player.render(renderer, camera, Math.max(0, Math.min(0.1, (now - last) / 1000)), o.wall === "black");
      last = now;
      frames++;
      if (now - start >= 750) {
        const {
          render: { calls, triangles },
          memory: { geometries, textures },
        } = renderer.info;
        setStats({
          fps: Math.round((frames * 1000) / (now - start)),
          calls,
          triangles,
          geometries,
          textures,
        });
        start = now;
        frames = 0;
      }
      id = requestAnimationFrame(frame);
    }
    id = requestAnimationFrame(frame);
    el.addEventListener("pointermove", move);
    return () => {
      cancelAnimationFrame(id);
      el.removeEventListener("pointermove", move);
      resize.disconnect();
      orbit.dispose();
      player.dispose();
      renderer.dispose();
      if (embedded) renderer.forceContextLoss();
      view.current = null;
    };
  }, [initial, embedded]);
  const pass = stats.triangles >= (external ? 1 : 8000) && stats.triangles <= 50000 && stats.calls <= 12;
  const box = size
    ? Math.round(((size * dpi) / 100) * (pet === "pikachu" ? 1.38 : 1.47)) / devicePixelRatio
    : undefined;
  return (
    <div className="lab">
      {!embedded && (
        <header>
          <img src={mark} alt="" width="38" height="38" />
          <h1>3D 预览室</h1>
          <span>QA LAB　/　M8-A</span>
          <a href="?">返回诊断台 ↗</a>
        </header>
      )}
      <div className="lab-work">
        <div className="lab-left">
          <div className={"studio " + wall}>
            <div className="paper-picker">
              {(Object.keys(wallpapers) as Paper[]).map((id) => (
                <button key={id} aria-pressed={wall === id} onClick={() => setWall(id)}>
                  <i className={id} />
                  {wallpapers[id]}
                </button>
              ))}
            </div>
            <div className="orbit-frame">
              <canvas
                ref={canvas}
                style={{ width: box, height: box }}
                aria-label={(external || petLabels[pet]) + "的三维预览"}
                data-pet={external ? "glb" : pet}
              />
              {error && <span role="alert">{error}</span>}
            </div>
            <div className="views">
              {Object.keys(angles).map((key) => (
                <button
                  key={key}
                  aria-pressed={angle === key}
                  onClick={() => {
                    setAngle(key);
                    view.current?.reset(key);
                  }}
                >
                  {key}
                </button>
              ))}
            </div>
          </div>
          <div className="readings" data-stats={JSON.stringify(stats)}>
            <strong className={pass ? "pass" : ""}>
              面数与绘制
              <br />
              {!stats.calls ? "采样中" : pass ? "PASS" : "FAIL"}
            </strong>
            {Object.entries({
              Triangles: stats.triangles,
              "Draw Calls": stats.calls,
              Geometries: stats.geometries,
              Textures: stats.textures,
              FPS: stats.fps,
            }).map(([k, n]) => (
              <div key={k}>
                {k}
                <b>{n.toLocaleString("en-US")}</b>
              </div>
            ))}
          </div>
        </div>
        <div className="inspector">
          <div className="picks pet-choice" aria-label="内置角色">
            {pets.map((id) => (
              <button
                key={id}
                data-choice={id}
                aria-pressed={!external && pet === id}
                onClick={() => {
                  view.current?.player.switchPet(id);
                  synth.stopAll();
                  view.current?.reset("正面");
                  setAngle("正面");
                  setPet(id);
                  selectSkill(primarySkill(id));
                  setExternal("");
                  setNotice("");
                  setPackError("");
                }}
              >
                {petLabels[id]}
              </button>
            ))}
          </div>
          <p>拖动旋转，滚轮缩放。选择机位可重置视角。</p>
          <h3>表情</h3>
          <div className="picks">
            {expressions.map((e) => (
              <button key={e} aria-pressed={e === face} onClick={() => setFace(e)}>
                {faceLabels[e]}
              </button>
            ))}
          </div>
          <h3>动作</h3>
          <div className="picks">
            {actions.map((a) => (
              <button
                key={a}
                aria-pressed={action === a}
                onClick={() => {
                  setAction(a);
                  setFace(defaultFace[a] ?? "neutral");
                  setCharge(a === "charge" ? 1 : 0);
                }}
              >
                {actionLabels[a]}
              </button>
            ))}
          </div>
          <label className="lab-line">
            <input type="checkbox" checked={tracking} onChange={(e) => setTracking(e.target.checked)} />
            视线跟随鼠标
          </label>
          <h3>
            桌面尺寸{" "}
            <small>
              {!external && <a href={"?window=preview3d&sheet=desktop-sizes&pet=" + pet}>查看 1:1 对照 ↗</a>}
            </small>
          </h3>
          <div className="picks">
            {[0, ...sizes].map((n) => (
              <button key={n} aria-pressed={size === n} onClick={() => setSize(n)}>
                {n ? n + " px" : "适应"}
              </button>
            ))}
          </div>
          <div className="picks dpi">
            {scales.map((n) => (
              <button
                key={n}
                aria-pressed={dpi === n}
                onClick={() => {
                  setSize(size || 200);
                  setDpi(n);
                }}
              >
                {n}%
              </button>
            ))}
          </div>
          <h3>技能与音效</h3>
          <SkillSelect skill={skill} change={selectSkill} />
          <label className="lab-line">
            蓄力
            <input
              type="range"
              value={charge}
              min="0"
              max="1"
              step=".01"
              onChange={(e) => setCharge(Number(e.target.value))}
            />
            {Math.round(charge * 100)}%
          </label>
          <label className="lab-line">
            <input type="checkbox" checked={reduced} onChange={(e) => setReduced(e.target.checked)} />
            减弱闪烁并关闭震动
          </label>
          <button
            className="fire"
            disabled={wall === "black"}
            onClick={() => {
              if (view.current?.player.cast(skill)) void synth.play(skill);
            }}
          >
            释放{skillLabels[skill]}
          </button>
          <SoundControls audio={audio} preview />
          <section className="pack-panel">
            <h3>外部 .glb 热替换</h3>
            <input
              hidden
              type="file"
              ref={pick}
              accept=".glb"
              aria-label="选择 GLB 文件"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void load(local(file));
                e.target.value = "";
              }}
            />
            <button onClick={() => pick.current?.click()}>选择文件试看</button>
            {isTauri() && <button onClick={() => void scan()}>重新扫描</button>}
            <p>{external ? "当前模型 · " + external : "仅限内嵌资源，最大 25 MiB"}</p>
            {inventory?.available.map((m) => (
              <button key={m.pack_id} onClick={() => void load(petPackLoadGlb(m.pack_id))}>
                {m.display_name}
              </button>
            ))}
            {inventory && !inventory.available.length && <p>未发现可用宠物包</p>}
            {inventory?.rejected.map((r) => (
              <p role="alert" key={r.pack_id}>
                {r.pack_id} · {r.reason}
              </p>
            ))}
            {notice && <p role="status">{notice}</p>}
            {packError && <p role="alert">{packError}</p>}
          </section>
        </div>
      </div>
    </div>
  );
}
