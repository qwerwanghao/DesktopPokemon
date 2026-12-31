import * as T from "three";
import { createRig } from "./rig";
import type { GlbPack } from "./packManifest";
import { Thunderbolt, release, duration } from "./thunderbolt";
import type { PetId, PetAnimationState, PetExpression, IPetRig } from "./types";

export const actionLabels: Record<PetAnimationState, string> = {
  idle: "待机",
  walk: "行走",
  bounce_happy: "欢跳",
  petted: "摸头",
  sleepy: "哈欠",
  sleep: "入睡",
  angry: "跺脚",
  surprised: "吃惊",
  charge: "蓄力",
  cast_primary: "释放",
  cast_secondary: "挥爪",
  peek_cursor: "探头",
};
export const faceLabels: Record<PetExpression, string> = {
  neutral: "自然",
  happy: "开心",
  proud_smug: "得意",
  angry: "生气",
  sleepy: "困倦",
  surprised: "惊讶",
  casting: "施法",
  sulking: "委屈",
};
export const defaultFace: Partial<Record<PetAnimationState, PetExpression>> = {
  bounce_happy: "happy",
  petted: "happy",
  sleepy: "sleepy",
  sleep: "sleepy",
  angry: "angry",
  surprised: "surprised",
  charge: "angry",
  cast_primary: "casting",
  cast_secondary: "proud_smug",
};

export const framingCenter = new T.Vector3(0.235, 1.29, 0);
export const stageDistance = 6.15;
export function cameraForPet() {
  const camera = new T.PerspectiveCamera(32, 1, 0.1, 50);
  camera.position.copy(framingCenter);
  camera.position.z = stageDistance;
  camera.lookAt(framingCenter);
  return camera;
}

export class Player {
  readonly scene = new T.Scene();
  private bolt = new Thunderbolt();
  private silhouette = new T.MeshBasicMaterial({ color: 0 });
  private generation = 0;
  private disposed = false;
  private elapsed = 0;
  private burst = -1;
  private petUntil = 0;
  action: PetAnimationState = "idle";
  face: PetExpression = "neutral";
  reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  charge = 0;
  constructor(public rig = createRig()) {
    const sun = new T.DirectionalLight(0xfff4d8, 2.2);
    sun.position.set(3, 5, 4);
    this.scene.add(this.rig.root, this.bolt.mesh, sun, new T.HemisphereLight(0xffffff, 0xffdbc2, 1.5));
  }
  switchPet(id: PetId) {
    this.generation++;
    if (this.disposed || (this.rig.renderMode === "procedural" && id === this.rig.petId)) return;
    this.swap(createRig(id));
  }
  async switchGlb(source: GlbPack | Promise<GlbPack>) {
    const token = ++this.generation;
    try {
      const [pack, { GlbPetRig }] = await Promise.all([source, import("./glbRig")]);
      if (this.disposed || token !== this.generation) return;
      const next = await GlbPetRig.load(pack);
      if (this.disposed || token !== this.generation) {
        next.dispose();
        return;
      }
      this.swap(next);
      return { manifest: pack.manifest, warnings: next.warnings };
    } catch (error) {
      if (!this.disposed && token === this.generation) throw error;
    }
  }
  private swap(next: IPetRig) {
    try {
      next.playAnimation(this.action);
      next.setExpression(this.face);
      next.setChargeIntensity(this.charge);
      next.update(0.35, this.elapsed);
      this.scene.add(next.root);
    } catch (error) {
      next.dispose();
      throw error;
    }
    this.rig.dispose();
    this.rig = next;
    this.bolt.dispose();
    this.bolt = new Thunderbolt();
    this.scene.add(this.bolt.mesh);
    this.burst = -1;
  }
  get active() {
    return this.burst >= 0 || this.petUntil > this.elapsed;
  }
  pet() {
    this.petUntil = this.elapsed + 1.25;
  }
  clearEffects() {
    this.burst = -1;
    this.petUntil = 0;
    this.charge = 0;
    this.face = "neutral";
    this.action = "idle";
  }
  cast() {
    if (this.burst < 0) this.burst = 0;
  }
  advance(dt: number) {
    this.elapsed += dt;
    if (this.burst >= 0) {
      this.burst += dt;
      if (this.burst >= duration) this.burst = -1;
    }
    const t = this.burst,
      casting = t >= 0,
      petting = this.elapsed < this.petUntil;
    const action = casting ? (t < release ? "charge" : "cast_primary") : petting ? "petted" : this.action;
    this.rig.playAnimation(action);
    this.rig.setExpression(casting ? "casting" : petting ? "happy" : this.face);
    this.rig.setChargeIntensity(
      casting
        ? Math.min(t / 0.6, 1) * (1 - T.MathUtils.smoothstep(t, 0.81, duration)) * (this.reduced ? 0.48 : 1)
        : this.charge,
    );
    this.rig.update(dt, this.elapsed);
  }
  render(renderer: T.WebGLRenderer, camera: T.PerspectiveCamera, dt: number, black = false) {
    this.advance(dt);
    const t = this.burst;
    const impulse = (t - release) / 0.14;
    const shift =
      !this.reduced && impulse > 0 && impulse < 1
        ? 0.038 * Math.sin(impulse * 2 * Math.PI) * (1 - impulse) ** 2
        : 0;
    camera.position.x += shift;
    this.bolt.update(this.rig, camera, black ? -1 : t, this.reduced);
    this.scene.overrideMaterial = black ? this.silhouette : null;
    try {
      renderer.render(this.scene, camera);
    } finally {
      camera.position.x -= shift;
      if (shift) camera.updateMatrixWorld();
    }
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.generation++;
    this.rig.dispose();
    this.bolt.dispose();
    this.silhouette.dispose();
  }
}
