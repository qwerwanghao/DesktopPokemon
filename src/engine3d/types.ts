import type * as THREE from "three";

export const pets = ["pikachu", "gengar", "maple"] as const;
export type PetId = (typeof pets)[number];
export const visiblePets: readonly PetId[] = pets.filter((id) => id !== "maple");
export const petLabels: Record<PetId, string> = { pikachu: "皮卡丘", gengar: "耿鬼", maple: "枫糖" };

export const actions = [
  "idle",
  "walk",
  "bounce_happy",
  "petted",
  "sleepy",
  "sleep",
  "angry",
  "surprised",
  "charge",
  "cast_primary",
  "cast_secondary",
  "peek_cursor",
] as const;
export type PetAnimationState = (typeof actions)[number];

export const expressions = [
  "neutral",
  "happy",
  "proud_smug",
  "angry",
  "sleepy",
  "surprised",
  "casting",
  "sulking",
] as const;
export type PetExpression = (typeof expressions)[number];
export const sockets = ["head", "mouth", "cheek_l", "cheek_r", "tail", "core"] as const;
export type Socket = (typeof sockets)[number];

export interface PetPackManifest {
  pack_id: string;
  pack_version: string; // SemVer
  min_app_version: string; // 兼容性检查
  display_name: string;
  render_mode: "procedural" | "glb";
  glb_path?: string; // render_mode='glb' 时必填
  soul_path: string;
  scale_multiplier: number;
  camera_framing_height: number; // 自动居中构图归一化高度
  animation_map: Partial<Record<PetAnimationState, string>>;
  expression_map: Partial<Record<PetExpression, string>>;
  skill_bindings: {
    primary: string;
    secondary: string;
    utility: string;
  };
  signature_colors: {
    primary: string;
    accent: string;
    outline: string;
  };
}

export interface IPetRig {
  readonly petId: string;
  readonly renderMode: "procedural" | "glb";
  readonly root: THREE.Group;
  readonly hitColliderMeshes: THREE.Object3D[]; // 供精准 raycast 点击穿透使用
  playAnimation(state: PetAnimationState, crossFadeSec?: number): void;
  setExpression(expr: PetExpression): void;
  setLookAtTarget(normalizedScreenX: number, normalizedScreenY: number): void;
  setChargeIntensity(level: number): void; // 0.0..=1.0
  getSocketWorldPosition(socket: Socket, out: THREE.Vector3): boolean;
  update(deltaSec: number, elapsedSec: number): void;
  dispose(): void; // 严格释放 Geometry / Material / Texture，防 WebGL 显存泄漏
}
