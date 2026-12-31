import * as T from "three";
import { createRig } from "./rig";
import type { GlbPack } from "./packManifest";
import { Thunderbolt, release } from "./thunderbolt";
import { SkillField, lifetime, primarySkill, type Skill } from "./skills";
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
  private field?: SkillField;
  private skill: Skill = "thunderbolt";
  readonly cursor = new T.Vector2();
  setPointer(x: number, y: number, track = true) {
    this.cursor.set(x, -y).clampScalar(-1, 1);
    if (track) this.rig.setLookAtTarget(x, y);
  }
  private bolt?: Thunderbolt;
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
    this.scene.add(this.rig.root, sun, new T.HemisphereLight(0xffffff, 0xffdbc2, 1.5));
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
    this.endCast();
  }
  get active() {
    return this.burst >= 0 || this.petUntil > this.elapsed;
  }
  pet() {
    this.petUntil = this.elapsed + 1.25;
  }
  private endCast() {
    this.burst = -1;
    this.field?.dispose();
    this.field = undefined;
    this.bolt?.dispose();
    this.bolt = undefined;
  }
  clearEffects() {
    this.endCast();
    this.petUntil = 0;
    this.charge = 0;
    this.face = "neutral";
    this.action = "idle";
  }
  cast(id: Skill = primarySkill(this.rig.petId)) {
    if (this.burst >= 0 || this.disposed) return false;
    this.burst = 0;
    this.skill = id;
    if (id === "thunderbolt") {
      this.bolt = new Thunderbolt();
      this.scene.add(this.bolt.mesh);
    } else {
      this.field = new SkillField(id);
      this.scene.add(this.field.mesh);
    }
    return true;
  }
  advance(dt: number) {
    const duration = lifetime(this.skill);
    this.elapsed += dt;
    if (this.burst >= 0) {
      this.burst += dt;
      if (this.burst >= duration) this.endCast();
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
      this.skill === "thunderbolt" && !this.reduced && impulse > 0 && impulse < 1
        ? 0.038 * Math.sin(impulse * 2 * Math.PI) * (1 - impulse) ** 2
        : 0;
    camera.position.x += shift;
    const zoom = camera.zoom;
    // Reserve room for the projected ears and tail throughout the dash.
    if (this.field?.id === "quick_attack" && !black) {
      const ease =
        T.MathUtils.smoothstep(t, 0, 0.32) * (1 - T.MathUtils.smoothstep(t, 1.18, lifetime(this.skill)));
      camera.zoom *= 1 - ease * (this.reduced ? 0.115 : 0.34);
      camera.updateProjectionMatrix();
    }
    this.bolt?.update(this.rig, camera, black ? -1 : t, this.reduced);
    this.field?.update(this.rig, camera, black ? -1 : t, this.reduced, this.cursor);
    const aura = this.rig.root.getObjectByName("ground-aura");
    if (aura) aura.visible = !black;
    this.scene.overrideMaterial = black ? this.silhouette : null;
    try {
      renderer.render(this.scene, camera);
    } finally {
      this.field?.restore(this.rig);
      if (camera.zoom !== zoom) {
        camera.zoom = zoom;
        camera.updateProjectionMatrix();
      }
      camera.position.x -= shift;
      if (shift) camera.updateMatrixWorld();
    }
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.generation++;
    this.rig.dispose();
    this.endCast();
    this.silhouette.dispose();
  }
}
