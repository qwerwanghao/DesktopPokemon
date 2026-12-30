import * as T from "three";
import { faceAtlas } from "./face";
import { mapleJoints, mapleGeometry } from "./mapleGeometry";
import { pikachuJoints, pikachuGeometry, tailTip } from "./pikachuGeometry";
import { names, skeleton, type Joint } from "./geometry";
import { toon } from "./toon";
import {
  expressions,
  type IPetRig,
  type PetId,
  type PetAnimationState,
  type PetExpression,
  type Socket,
} from "./types";

const { sin, cos, max, PI } = Math;
const clamp = T.MathUtils.clamp;
const nextBlink = () => 2.5 + 4 * Math.random();

function pose(b: Record<Joint, T.Bone>, action: PetAnimationState, t: number) {
  for (const name of names) b[name].rotation.set(0, 0, 0);
  const breath = sin(2.3 * t),
    stride = sin(t * 8),
    flick = Math.pow(max(0, cos(2 * t)), 16);
  b.root.position.set(0, 0, 0);
  b.root.scale.set(1, 1, 1);
  b.spine.scale.y = 1 + breath * 0.045;
  b.head.rotation.z = 0.037 * sin(t * 1.5);
  b.ear_L.rotation.z = 0.05 * breath - 0.19 * flick;
  b.ear_R.rotation.z = 0.03 * breath + 0.15 * flick;
  b.tail_0.rotation.y = 0.08 * sin(1.6 * t);
  b.tail_1.rotation.z = 0.09 * sin(t * 2);
  b.tail_2.rotation.z = 0.08 * sin(t * 2 - 0.5);
  b.tail_3.rotation.z = 0.11 * sin(t * 2 - 1);
  function arms(a: number) {
    b.arm_L.rotation.z = a;
    b.arm_R.rotation.z = -a;
  }
  function ears(a: number) {
    b.ear_L.rotation.z = -a;
    b.ear_R.rotation.z = a;
  }
  switch (action) {
    case "idle":
      break;
    case "walk":
      b.leg_L.rotation.x = 0.202 * stride;
      b.leg_R.rotation.x = -0.202 * stride;
      b.arm_L.rotation.x = -stride * 0.61;
      b.arm_R.rotation.x = stride * 0.61;
      b.chest.rotation.y = 0.12 * stride;
      b.root.position.y = 0.088 * Math.abs(stride);
      b.head.rotation.z = 0.08 * stride;
      break;
    case "bounce_happy":
      b.root.position.y = 0.28 * Math.pow(max(0, sin(6 * t)), 1.4);
      b.root.scale.y = 1 + 0.089 * Math.min(0, sin(6 * t));
      arms(1.67 + 0.33 * sin(6 * t));
      ears(0.17 * cos(6 * t));
      break;
    case "petted":
      b.head.rotation.set(0.105, 0.235 * sin(5 * t), 0.17 * cos(5 * t));
      b.root.scale.y = 0.93 + 0.03 * sin(5 * t);
      ears(0.38);
      arms(0.52);
      break;
    case "sleepy":
      b.head.rotation.x = 0.16 + 0.15 * sin(2 * t);
      b.arm_L.rotation.x = -1.18 - 0.16 * sin(2 * t);
      b.arm_L.rotation.z = -0.63;
      ears(0.28);
      break;
    case "sleep":
      b.root.scale.set(1.02, 0.84 + 0.015 * sin(t * 1.4), 1.04);
      b.spine.rotation.x = 0.81;
      b.head.rotation.x = -0.48;
      b.arm_L.rotation.x = b.arm_R.rotation.x = -0.62;
      b.head.rotation.z = 0.13;
      ears(0.51);
      b.tail_0.rotation.z = -0.16;
      break;
    case "angry":
      b.leg_L.rotation.x = -0.21 * max(0, stride);
      b.root.position.y = 0.06 * max(0, stride);
      b.head.rotation.x = 0.14;
      b.head.rotation.z = 0.057 * stride;
      arms(0.7);
      ears(0.43);
      break;
    case "surprised":
      b.root.scale.y = 1.04;
      b.head.rotation.x = -0.13;
      arms(1.23);
      ears(-0.25);
      b.tail_1.rotation.z = 0.21;
      break;
    case "charge":
      b.root.scale.y = 0.84 + 0.02 * breath;
      b.spine.rotation.x = 0.155;
      arms(0.71);
      ears(0.52);
      b.arm_L.rotation.x = b.arm_R.rotation.x = 0.54;
      b.tail_2.rotation.z = 0.28;
      break;
    case "cast_primary":
      b.chest.rotation.x = -0.12;
      arms(1.25);
      b.arm_L.rotation.x = b.arm_R.rotation.x = -0.86;
      ears(-0.105);
      break;
    case "cast_secondary":
      b.chest.rotation.y = -0.37;
      b.head.rotation.y = 0.24;
      b.arm_R.rotation.z = -2.25;
      b.arm_L.rotation.x = -0.64;
      b.root.rotation.z = 0.117;
      break;
    case "peek_cursor":
      b.root.position.x = 0.13;
      b.head.rotation.z = -0.25;
      b.chest.rotation.z = -0.12;
      b.arm_L.rotation.z = 1.77 + 0.22 * stride;
      ears(0.14);
      break;
  }
}

export function createRig(petId: PetId = "pikachu", atlas: T.Texture = faceAtlas(petId)): IPetRig {
  const root = new T.Group();
  const pika = petId === "pikachu";
  const joints = pika ? pikachuJoints : mapleJoints;
  const { bones, skin } = skeleton(joints);
  const geometry = pika ? pikachuGeometry() : mapleGeometry();
  const { fill, outline, uniforms } = toon(atlas, petId);
  const body = new T.SkinnedMesh(geometry, fill);
  const hull = new T.SkinnedMesh(geometry, outline);
  root.add(bones.root, body, hull);
  for (const mesh of [body, hull]) {
    mesh.bind(skin, new T.Matrix4());
    // Conservative bounds enclose the complete animated pose envelope.
    mesh.boundingSphere = new T.Sphere(new T.Vector3(0, 1.2, 0), 2.35);
  }
  const anchors: Record<Socket, [Joint, T.Vector3]> = pika
    ? {
        head: ["head", new T.Vector3(0, 1.982, 0.133)],
        mouth: ["head", new T.Vector3(0, 1.286, 0.712)],
        cheek_l: ["head", new T.Vector3(0.44, 1.277, 0.507)],
        cheek_r: ["head", new T.Vector3(-0.44, 1.277, 0.507)],
        tail: ["tail_3", new T.Vector3(...tailTip)],
        core: ["chest", new T.Vector3(0, 0.8, 0)],
      }
    : {
        head: ["head", new T.Vector3(0, 2.06, 0)],
        mouth: ["head", new T.Vector3(0, 1.284, 0.729)],
        cheek_l: ["head", new T.Vector3(0.53, 1.303, 0.516)],
        cheek_r: ["head", new T.Vector3(-0.53, 1.303, 0.516)],
        tail: ["tail_3", new T.Vector3(1.12, 1.61, -0.26)],
        core: ["chest", new T.Vector3(0, 0.8, 0)],
      };
  for (const [name, point] of Object.values(anchors)) point.sub(new T.Vector3(...joints[name]));
  const from = skin.bones.map((b) => ({
    q: b.quaternion.clone(),
    s: b.scale.clone(),
    p: b.position.clone(),
  }));
  let action: PetAnimationState = "idle",
    duration = 0.23,
    blend = 1,
    blinkAt = nextBlink(),
    disposed = false;
  const aim = new T.Vector2();
  return {
    petId,
    renderMode: "procedural",
    root,
    hitColliderMeshes: [body],
    playAnimation(state, crossFadeSec = 0.23) {
      if (state === action) return;
      skin.bones.forEach((b, i) => {
        from[i].p.copy(b.position);
        from[i].q.copy(b.quaternion);
        from[i].s.copy(b.scale);
      });
      duration = clamp(crossFadeSec, 0.15, 0.35);
      action = state;
      blend = 0;
    },
    setExpression(expr: PetExpression) {
      uniforms.expression.value = expressions.indexOf(expr);
    },
    setLookAtTarget(x, y) {
      aim.set(clamp(x, -1, 1), clamp(y, -1, 1));
    },
    setChargeIntensity(level) {
      uniforms.charge.value = clamp(level, 0, 1);
    },
    getSocketWorldPosition(key, out) {
      if (disposed || !Object.hasOwn(anchors, key)) return false;
      const [name, p] = anchors[key];
      bones[name].localToWorld(out.copy(p));
      return true;
    },
    update(dt, t) {
      if (disposed) return;
      pose(bones, action, t);
      if (pika) {
        for (const tail of [bones.tail_1, bones.tail_2, bones.tail_3]) tail.rotation.z *= 0.16;
        bones.tail_0.rotation.y *= 0.5;
        if (action === "idle") {
          bones.head.rotation.z *= 0.32;
          bones.ear_L.rotation.z *= 0.45;
          bones.ear_R.rotation.z *= 0.45;
        }
        if (action === "angry") bones.leg_L.rotation.z = 0.61;
        if (action === "sleepy") {
          bones.head.rotation.x *= 0.63;
          bones.arm_L.rotation.set(-1.079 - 0.087 * sin(2 * t), -0.134, -0.134);
        }
        if (action === "bounce_happy") {
          bones.arm_L.rotation.z += 0.34;
          bones.arm_R.rotation.z -= 0.34;
        }
        if (action === "cast_secondary") bones.arm_R.rotation.z = -2.61;
        if (action === "charge") {
          bones.arm_L.rotation.z = 1.06;
          bones.arm_R.rotation.z = -1.06;
          bones.arm_L.rotation.x = bones.arm_R.rotation.x = 0.27;
        }
        if (action === "walk") {
          bones.arm_L.rotation.z = 0.54;
          bones.arm_R.rotation.z = -0.54;
          bones.arm_L.rotation.x *= 0.53;
          bones.arm_R.rotation.x *= 0.53;
          bones.leg_L.rotation.z = 0.22;
          bones.leg_R.rotation.z = -0.22;
        }
      }
      const gaze = uniforms.gaze.value.lerp(aim, 1 - Math.exp(-dt * 9));
      bones.head.rotation.y += (gaze.x * PI) / 15;
      bones.head.rotation.x += (gaze.y * PI) / 15;
      blend = Math.min(1, blend + dt / duration);
      if (blend < 1) {
        const weight = 1 - T.MathUtils.smoothstep(blend, 0, 1);
        skin.bones.forEach((b, i) => {
          b.quaternion.slerp(from[i].q, weight);
          b.position.lerp(from[i].p, weight);
          b.scale.lerp(from[i].s, weight);
        });
      }
      blinkAt -= dt;
      if (blinkAt <= 0) blinkAt = nextBlink();
      uniforms.blink.value = max(0, 1 - Math.abs(blinkAt - 0.085) / 0.085);
      root.updateMatrixWorld();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      root.removeFromParent();
      root.clear();
      skin.dispose();
      geometry.dispose();
      fill.dispose();
      outline.dispose();
      atlas.dispose();
    },
  };
}
