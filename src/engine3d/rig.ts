import * as T from "three";
import { faceAtlas } from "./face";
import { gengarJoints, gengarGeometry, groundAura } from "./gengarGeometry";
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

// Cubic ease between landmarks. Each cycle includes a recovery interval.
function curve(phase: number, ...keys: [number, number][]) {
  for (let i = 1; i < keys.length; i++) {
    const [end, v] = keys[i],
      [start, u] = keys[i - 1];
    if (phase <= end) return T.MathUtils.lerp(u, v, T.MathUtils.smoothstep(phase, start, end));
  }
  return keys[keys.length - 1][1];
}
function pose(b: Record<Joint, T.Bone>, rest: T.Vector3[], action: PetAnimationState, t: number) {
  names.forEach((name, i) => {
    b[name].rotation.set(0, 0, 0, "XYZ");
    b[name].position.copy(rest[i]);
  });
  const phase = (period: number) => (t % period) / period;
  const breath = curve(phase(3.6), [0, 0], [0.36, 1], [0.48, 0.97], [0.91, -0.3], [1, 0]);
  const flick = curve(phase(4.2), [0, 0], [0.64, 0], [0.69, 1], [0.76, -0.35], [0.85, 0], [1, 0]);
  const accent = (period: number) =>
    curve(phase(period), [0, 0], [0.15, -0.23], [0.34, 1], [0.46, 0.84], [0.57, 0.94], [0.87, 0], [1, 0]);
  let lower = 0,
    arms = 0.025 * breath,
    fold = 0.015 * breath,
    lean = 0.024 * breath;
  b.chest.position.y += 0.012 * breath;
  b.head.rotation.z = 0.022 * sin(1.7 * t);
  b.ear_L.rotation.z = -0.15 * flick;
  b.ear_R.rotation.z = 0.055 * flick;
  b.tail_0.rotation.y = 0.054 * sin(1.67 * t);
  b.tail_1.rotation.z = 0.025 * sin(2 * t);
  b.tail_2.rotation.z = 0.023 * sin(2 * t - 0.55);
  b.tail_3.rotation.z = 0.021 * sin(2 * t - 1);
  switch (action) {
    case "idle":
      b.chest.rotation.y = 0.032 * sin(1.26 * t);
      break;
    case "walk": {
      const p = phase(0.88);
      for (const side of [1, -1]) {
        const s = side > 0 ? p : (p + 0.5) % 1;
        const foot = side > 0 ? b.leg_L : b.leg_R,
          arm = side > 0 ? b.arm_L : b.arm_R;
        const lift = curve(s, [0, 0], [0.14, 0.087], [0.26, 0.109], [0.44, 0], [1, 0]);
        const reach = curve(s, [0, -0.1], [0.11, -0.095], [0.39, 0.126], [0.5, 0.104], [1, -0.1]);
        foot.position.y += lift;
        foot.position.z += reach + lift * 0.91;
        foot.position.x += side * lift * 0.45;
        foot.rotation.x = -lift * 0.83;
        arm.rotation.x = reach * 3.45;
        arm.rotation.z = side * lift;
      }
      const step = curve(p, [0, -1], [0.43, 1], [0.5, 1], [0.93, -1], [1, -1]);
      lower = curve((p * 2) % 1, [0, 0.035], [0.31, 0.002], [0.62, 0.012], [0.94, 0.039], [1, 0.035]);
      b.pelvis.position.x = 0.038 * sin(2 * PI * p);
      b.chest.rotation.y = 0.115 * step;
      b.head.rotation.z = -0.052 * step;
      lean = 0.08;
      arms = 0.41;
      break;
    }
    case "bounce_happy": {
      const p = phase(0.98);
      const jump = curve(p, [0, 0], [0.14, 0], [0.36, 0.275], [0.59, 0], [0.78, 0.043], [0.9, 0], [1, 0]);
      lower = curve(p, [0, 0], [0.11, 0.065], [0.2, 0], [0.51, 0], [0.61, 0.071], [0.75, 0], [1, 0]);
      b.root.position.y = jump;
      arms = 0.47 + 3.9 * jump;
      fold = 0.22 - jump;
      b.head.rotation.x = -0.45 * jump;
      lean = 0.8 * lower;
      break;
    }
    case "petted": {
      const rub = accent(1.42);
      lower = 0.035 + 0.019 * rub;
      b.head.rotation.set(0.12 - 0.12 * rub, 0.22 * sin(4.42 * t), 0.17 * cos(4.42 * t));
      lean = 0.09 + 0.065 * rub;
      fold = 0.26 + 0.14 * rub;
      arms = 0.26 + 0.12 * rub;
      break;
    }
    case "sleepy": {
      const yawn = accent(3.1);
      b.head.rotation.x = 0.18 - 0.31 * yawn;
      b.arm_L.rotation.set(-0.36 - 0.68 * yawn, -0.11, -0.13 * yawn);
      lower = 0.024 + 0.022 * yawn;
      lean = 0.19 - 0.14 * yawn;
      fold = 0.32 - 0.13 * yawn;
      break;
    }
    case "sleep": {
      const settle = accent(5.4);
      lower = 0.064 - 0.012 * settle;
      lean = 0.88 - 0.07 * settle;
      b.head.rotation.set(-0.46 + 0.035 * settle, 0.095, 0.14);
      b.arm_L.rotation.x = b.arm_R.rotation.x = -0.96;
      fold = 0.48 + 0.035 * settle;
      arms = 0.22;
      b.tail_0.rotation.z = -0.094;
      break;
    }
    case "angry": {
      const p = phase(0.78);
      const stamp = curve(p, [0, 0], [0.15, 0.02], [0.38, 0.151], [0.47, 0.134], [0.57, 0], [1, 0]);
      lower = curve(p, [0, 0.025], [0.35, 0], [0.51, 0.017], [0.61, 0.071], [0.75, 0.01], [1, 0.025]);
      b.leg_L.position.y += stamp;
      b.leg_L.position.z += stamp * 1.42;
      b.leg_L.position.x += stamp * 0.69;
      b.leg_L.rotation.x = -stamp * 0.82;
      b.chest.rotation.z = 0.068 - 0.9 * stamp;
      b.head.rotation.x = 0.085 + lower;
      lean = 0.1 + 0.91 * lower;
      arms = 0.69 + stamp;
      fold = 0.39 - 0.93 * stamp;
      break;
    }
    case "surprised": {
      const recoil = accent(1.63);
      lower = 0.035 * (1 - recoil);
      lean = 0.045 - 0.21 * recoil;
      b.head.rotation.x = -0.112 * recoil;
      arms = 0.52 + 0.59 * recoil;
      b.arm_L.rotation.x = b.arm_R.rotation.x = -0.67 * recoil;
      fold = -0.07 - 0.18 * recoil;
      b.tail_1.rotation.z += 0.083 * recoil;
      break;
    }
    case "charge": {
      const coil = accent(1.55);
      lower = 0.05 + 0.024 * coil;
      lean = 0.18 + 0.116 * coil;
      b.head.rotation.x = -0.09 - 0.11 * coil;
      arms = 0.73 + 0.24 * coil;
      fold = 0.31 + 0.153 * coil;
      b.arm_L.rotation.x = b.arm_R.rotation.x = 0.19 + 0.105 * coil;
      b.tail_2.rotation.z += 0.064 * coil;
      break;
    }
    case "cast_primary": {
      const strike = curve(
        phase(1.38),
        [0, 0],
        [0.08, -0.24],
        [0.21, 1],
        [0.36, 0.75],
        [0.52, 0.84],
        [0.87, 0],
        [1, 0],
      );
      lower = 0.042 * (1 - strike);
      lean = 0.145 - 0.28 * strike;
      arms = 0.64 + 0.69 * strike;
      fold = 0.22 - 0.36 * strike;
      b.arm_L.rotation.x = b.arm_R.rotation.x = -0.29 - 0.46 * strike;
      b.head.rotation.x = 0.11 * strike;
      break;
    }
    case "cast_secondary": {
      const sweep = accent(1.43);
      b.chest.rotation.y = 0.185 - 0.54 * sweep;
      b.head.rotation.y = 0.21 * sweep;
      b.chest.rotation.z = 0.082 * sweep;
      b.arm_R.rotation.set(-0.38 - 0.47 * sweep, -0.24 * sweep, -0.33 - 1.09 * sweep);
      b.arm_L.rotation.x = -0.39 + 0.51 * sweep;
      lower = 0.031 + 0.023 * sweep;
      fold = 0.16 - 0.18 * sweep;
      lean = 0.08 + 0.084 * sweep;
      break;
    }
    case "peek_cursor": {
      const peek = accent(2.42);
      b.head.rotation.z = -0.13 - 0.132 * peek;
      b.chest.rotation.z = -0.074 - 0.11 * peek;
      b.arm_L.rotation.z = 0.51 + 0.81 * peek;
      fold = 0.17 - 0.11 * peek;
      lean = 0.106 + 0.105 * peek;
      break;
    }
  }
  b.spine.rotation.x = 0.57 * lean;
  b.chest.rotation.x = 0.43 * lean;
  b.arm_L.rotation.z += arms;
  b.arm_R.rotation.z -= arms;
  b.ear_L.rotation.z -= fold;
  b.ear_R.rotation.z += fold;
  b.pelvis.position.y -= lower;
  // Keep the supporting sole stationary while the hips settle over it.
  for (const foot of [b.leg_L, b.leg_R]) {
    foot.position.y += lower;
    foot.position.x -= b.pelvis.position.x;
  }
}

const secondary = ["ear_L", "ear_R", "tail_0", "tail_1", "tail_2", "tail_3"] as const;
function springs(b: Record<Joint, T.Bone>, ghost: boolean) {
  const initialHip = b.pelvis.position.y;
  const states = secondary.map(() => ({ offset: 0, speed: 0, last: 0, velocity: 0 }));
  const base = secondary.map((n) => b[n].quaternion.clone());
  return {
    base,
    update(dt: number) {
      const hip = b.root.position.y + b.pelvis.position.y - initialHip;
      const head = hip + 0.23 * (b.spine.rotation.x + b.chest.rotation.x + b.head.rotation.x);
      secondary.forEach((name, i) => {
        const s = states[i],
          ear = i < 2;
        // Opposite signs fan the ears out on landing. Tail links trail at lower frequencies.
        const drive = ear
          ? (i === 0 ? head : -head) + 0.31 * (b.head.rotation.z + (ghost ? b.chest.rotation.z : 0))
          : hip + 0.37 * b.pelvis.position.x;
        if (dt > 0) {
          const velocity = clamp((drive - s.last) / dt, -2, 2);
          const accel = clamp((velocity - s.velocity) / dt, -25, 25);
          s.last = drive;
          s.velocity = velocity;
          const freq = ear ? 19 - i * 2 : 16 - (i - 2) * 1.65;
          const force = -(ear ? 1 : 0.26) * (accel + 3 * velocity);
          const span = Math.min(dt, 0.5),
            steps = Math.ceil(span * 90),
            h = span / steps;
          for (let j = 0; j < steps; j++) {
            s.speed += h * (force - freq * freq * s.offset - 1.02 * freq * s.speed);
            const limit = ear ? (ghost ? 0.075 : 0.15) : 0.045;
            s.offset = clamp(s.offset + h * s.speed, -limit, limit);
          }
        }
        base[i].copy(b[name].quaternion);
        if (ghost && !ear) b[name].rotation.x += s.offset;
        else b[name].rotation.z += s.offset;
      });
      // Common-mode landing impulse filtered by the two ear resonances.
      return (states[0].offset - states[1].offset) * 0.32;
    },
  };
}

function ghostPose(b: Record<Joint, T.Bone>, action: PetAnimationState, t: number) {
  if (action === "idle") b.root.position.y = 0.014 * (1 + sin(t * 2.35));
  const hx = b.head.rotation.x,
    hy = b.head.rotation.y,
    hz = b.head.rotation.z;
  // Gengar is a neckless egg torso: route head motion into spine + chest so
  // the face and shoulders always move as one solid volume.
  b.head.rotation.set(0, 0, 0);
  if (action === "petted") {
    b.spine.rotation.x += hx * 0.25;
    b.chest.rotation.x += hx * 0.35;
    b.spine.rotation.y += hy * 0.22;
    b.chest.rotation.y += hy * 0.28;
    b.spine.rotation.z += hz * 0.22;
    b.chest.rotation.z += hz * 0.28;
    b.arm_L.rotation.z += 0.12 * sin(4.42 * t);
    b.arm_R.rotation.z += 0.12 * sin(4.42 * t);
  } else if (action === "cast_secondary") {
    const yaw = b.chest.rotation.y;
    b.spine.rotation.y += yaw * 0.35;
    b.chest.rotation.y = yaw * 0.48;
  } else if (action === "sleep") {
    b.spine.rotation.x *= 0.82;
    b.chest.rotation.x *= 0.68;
    b.spine.position.y -= 0.09;
    b.chest.rotation.z += 0.03;
  } else {
    b.spine.rotation.x += hx * 0.25;
    b.chest.rotation.x += hx * 0.35;
    b.spine.rotation.y += hy * 0.28;
    b.chest.rotation.y += hy * 0.34;
    b.spine.rotation.z += hz * 0.24;
    b.chest.rotation.z += hz * 0.3;
  }
  b.ear_L.rotation.z *= 0.34;
  b.ear_R.rotation.z *= 0.34;
  for (const s of [-1, 1]) {
    const arm = s > 0 ? b.arm_L : b.arm_R;
    arm.rotation.z *= 0.61;
    if (action === "charge") {
      // Sweep short claws forward and inward around the orb.
      arm.rotation.set(-1.01, -s * 1.01, -s * 0.18, "YXZ");
      arm.position.z += 0.218;
      arm.position.y -= 0.081;
    }
    if (action === "cast_primary") arm.rotation.y -= s * 0.63;
  }
  b.tail_0.rotation.y *= 2.3;
}

export function createRig(petId: PetId = "pikachu", atlas: T.Texture = faceAtlas(petId)): IPetRig {
  const root = new T.Group();
  const pika = petId === "pikachu";
  const ghost = petId === "gengar";
  const joints = ghost ? gengarJoints : pika ? pikachuJoints : mapleJoints;
  const { bones, skin } = skeleton(joints);
  const geometry = ghost ? gengarGeometry() : pika ? pikachuGeometry() : mapleGeometry();
  const { fill, outline, uniforms } = toon(atlas, petId);
  const body = new T.SkinnedMesh(geometry, fill);
  const hull = new T.SkinnedMesh(geometry, outline);
  root.add(bones.root, body, hull);
  const aura = ghost ? groundAura() : null;
  if (aura) root.add(aura);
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
    : ghost
      ? {
          head: ["head", new T.Vector3(0, 2.19, 0)],
          mouth: ["head", new T.Vector3(0, 1.14, 0.933)],
          cheek_l: ["head", new T.Vector3(0.49, 1.35, 0.76)],
          cheek_r: ["head", new T.Vector3(-0.49, 1.35, 0.76)],
          tail: ["tail_3", new T.Vector3(0, 0.37, -1.36)],
          core: ["chest", new T.Vector3(0, 0.93, 0.11)],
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
  const rest = skin.bones.map((b) => b.position.clone());
  const follow = springs(bones, ghost);
  let localTime = 0;
  const from = skin.bones.map((b) => ({
    q: b.quaternion.clone(),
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
        const index = secondary.findIndex((name) => name === b.name);
        from[i].q.copy(index < 0 ? b.quaternion : follow.base[index]);
      });
      duration = clamp(crossFadeSec, 0.15, 0.35);
      action = state;
      localTime = 0;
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
      localTime += dt;
      pose(bones, rest, action, action === "idle" ? t : localTime);
      if (aura) {
        ghostPose(bones, action, t);
        const flicker = action === "peek_cursor" ? 0.23 * sin(10 * localTime) : 0.05 * cos(9 * t);
        aura.material.uniforms.power.value = 0.87 + 0.08 * sin(3 * t) + flicker + 0.4 * uniforms.charge.value;
      }
      const gaze = uniforms.gaze.value.lerp(aim, 1 - Math.exp(-dt * 9));
      if (ghost) {
        const yaw = (gaze.x * PI) / 15;
        const pitch = (gaze.y * PI) / 15;
        bones.spine.rotation.y += yaw * 0.42;
        bones.chest.rotation.y += yaw * 0.58;
        bones.spine.rotation.x += pitch * 0.35;
        bones.chest.rotation.x += pitch * 0.45;
      } else {
        bones.head.rotation.y += (gaze.x * PI) / 15;
        bones.head.rotation.x += (gaze.y * PI) / 15;
      }
      blend = Math.min(1, blend + dt / duration);
      if (blend < 1) {
        const weight = 1 - T.MathUtils.smoothstep(blend, 0, 1);
        skin.bones.forEach((b, i) => {
          b.quaternion.slerp(from[i].q, weight);
          b.position.lerp(from[i].p, weight);
        });
      }
      uniforms.crest.value = follow.update(dt);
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
      aura?.geometry.dispose();
      aura?.material.dispose();
      atlas.dispose();
    },
  };
}
