import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { loft, skinPart, type BindPose } from "./geometry";

const smooth = T.MathUtils.smoothstep;
export const pikachuJoints: BindPose = {
  root: [0, 0, 0],
  pelvis: [0, 0.34, 0],
  spine: [0, 0.59, 0],
  chest: [0, 0.86, 0],
  head: [0, 1.055, 0.04],
  ear_L: [0.305, 1.833, 0],
  ear_R: [-0.305, 1.833, 0],
  arm_L: [0.387, 0.915, 0.218],
  arm_R: [-0.387, 0.915, 0.218],
  leg_L: [0.303, 0.204, -0.035],
  leg_R: [-0.303, 0.204, -0.035],
  tail_0: [0.02, 0.348, -0.384],
  tail_1: [0.63, 0.491, -0.628],
  tail_2: [0.96, 0.841, -0.671],
  tail_3: [0.94, 1.184, -0.675],
};

// Continuous pear-shaped trunk, tucked chin and rounded crown. Preserve
// the nape on the back while bringing the muzzle and cheek pads forward.
function body() {
  const profile = new T.CatmullRomCurve3(
    [
      [0, 0.161],
      [0.162, 0.158],
      [0.301, 0.107],
      [0.436, 0.136],
      [0.535, 0.25],
      [0.567, 0.424],
      [0.546, 0.617],
      [0.5, 0.825],
      [0.46, 0.985],
      [0.472, 1.059],
      [0.553, 1.186],
      [0.573, 1.323],
      [0.55, 1.521],
      [0.502, 1.698],
      [0.39, 1.852],
      [0.242, 1.941],
      [0, 1.986],
    ].map(([r, y]) => new T.Vector3(r, y, 0)),
  );
  const g = new T.LatheGeometry(
    profile.getPoints(76).map((p) => new T.Vector2(p.x, p.y)),
    80,
  );
  const p = g.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i),
      y = p.getY(i),
      z = p.getZ(i);
    const head = smooth(y, 0.974, 1.265);
    const front = smooth(z, -0.24, 0.32);
    const haunch = Math.exp(-41 * (Math.abs(x) - 0.365) ** 2 - 30 * (y - 0.313) ** 2);
    const nose = Math.exp(-28 * x * x - 31 * (y - 1.369) ** 2);
    const pad = Math.exp(-60 * (Math.abs(x) - 0.413) ** 2 - 64 * (y - 1.326) ** 2);
    const neck = Math.exp(-90 * (y - 1.044) ** 2);
    p.setXYZ(
      i,
      x * (1 + 0.082 * haunch + 0.04 * pad * front),
      y,
      z * (0.89 + 0.034 * head + 0.132 * haunch + front * (0.116 * nose + 0.085 * pad)) +
        0.063 * head -
        neck * (0.034 + 0.049 * front),
    );
  }
  return skinPart(g, 0, (_, y) =>
    y < 0.59
      ? ["pelvis", "spine", smooth(y, 0.29, 0.59)]
      : y < 0.86
        ? ["spine", "chest", smooth(y, 0.59, 0.86)]
        : ["chest", "head", smooth(y, 0.89, 1.21)],
  );
}

// A single folded outline with a bevel around both faces. Keep the wide
// terminal plate rigid, weighting the three lower folds by their height.
function lightningTail() {
  const shape = new T.Shape(
    [
      [0.0, 0.286],
      [0.751, 0.389],
      [0.669, 0.594],
      [1.155, 0.729],
      [1.024, 1.07],
      [1.557, 1.076],
      [1.736, 1.655],
      [0.81, 1.273],
      [0.933, 0.919],
      [0.459, 0.757],
      [0.528, 0.52],
      [0.0, 0.425],
    ].map(([x, y]) => new T.Vector2(x, y)),
  );
  const g = new T.ExtrudeGeometry(shape, {
    steps: 1,
    depth: 0.064,
    bevelThickness: 0.015,
    bevelSize: 0.013,
    bevelSegments: 3,
  });
  const p = g.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i);
    p.setZ(i, p.getZ(i) - 0.341 - 0.388 * smooth(x, 0, 0.83) + 0.189 * Math.max(0, x - 0.85));
  }
  g.setIndex(Array.from({ length: p.count }, (_, i) => i));
  return skinPart(g, 5, (_, y) =>
    y < 0.58
      ? ["tail_0", "tail_1", smooth(y, 0.32, 0.58)]
      : y < 0.89
        ? ["tail_1", "tail_2", smooth(y, 0.58, 0.89)]
        : ["tail_2", "tail_3", smooth(y, 0.89, 1.045)],
  );
}

export function pikachuGeometry() {
  const parts: T.BufferGeometry[] = [body(), lightningTail()];
  for (const s of [1, -1]) {
    const side = s > 0 ? "L" : "R";
    parts.push(
      loft(
        [
          [0.25 * s, 1.709, 0.016],
          [0.342 * s, 1.917, 0],
          [0.452 * s, 2.149, -0.044],
          [0.575 * s, 2.363, -0.078],
          [0.699 * s, 2.519, -0.071],
          [0.787 * s, 2.607, -0.043],
        ],
        [0, 0.093, 0.131, 0.122, 0.068, 0],
        0.687,
        1,
        (t) => ["head", `ear_${side}`, smooth(t, 0.058, 0.301)],
        28,
        28,
      ),
      loft(
        [
          [0.352 * s, 0.981, 0.147],
          [0.389 * s, 0.894, 0.295],
          [0.373 * s, 0.776, 0.444],
          [0.302 * s, 0.626, 0.562],
          [0.227 * s, 0.514, 0.601],
          [0.181 * s, 0.47, 0.611],
        ],
        [0, 0.119, 0.136, 0.123, 0.086, 0],
        0.928,
        2,
        () => [`arm_${side}`],
        30,
        28,
        (x, t) => 0.013 * smooth(t, 0.79, 0.945) * Math.cos(x * 106),
      ),
      loft(
        [
          [0.303 * s, 0.197, -0.129],
          [0.323 * s, 0.128, -0.037],
          [0.35 * s, 0.09, 0.104],
          [0.386 * s, 0.079, 0.286],
          [0.417 * s, 0.076, 0.414],
          [0.427 * s, 0.075, 0.453],
        ],
        [0, 0.099, 0.119, 0.117, 0.075, 0],
        0.665,
        3,
        () => [`leg_${side}`],
        26,
        24,
        (x, t) => 0.009 * smooth(t, 0.78, 0.95) * Math.cos(x * 84),
      ),
    );
  }
  const merged = mergeGeometries(parts);
  for (const part of parts) part.dispose();
  return merged;
}
