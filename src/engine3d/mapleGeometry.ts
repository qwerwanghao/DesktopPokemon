import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";

import { loft, skinPart, type Joint, type Point } from "./geometry";
const tail: Point[] = [
  [0, 0.38, -0.38],
  [0.5, 0.34, -0.75],
  [1.01, 0.58, -0.74],
  [1.3, 1.06, -0.52],
  [1.27, 1.4, -0.37],
  [1.12, 1.61, -0.26],
];
// Bind positions in model space. X+ is the animal's left.
export const mapleJoints = {
  root: [0, 0, 0],
  pelvis: [0, 0.39, 0],
  spine: [0, 0.6, 0],
  chest: [0, 0.84, 0],
  head: [0, 1.05, 0],
  ear_L: [0.45, 1.86, 0],
  ear_R: [-0.45, 1.86, 0],
  arm_L: [0.414, 0.81, 0.12],
  arm_R: [-0.414, 0.81, 0.12],
  leg_L: [0.27, 0.28, 0],
  leg_R: [-0.27, 0.28, 0],
  tail_0: tail[0],
  tail_1: tail[1],
  tail_2: tail[2],
  tail_3: tail[3],
} satisfies Record<string, Point>;
// One continuous profile from belly through shoulders to muzzle and crown.
function body() {
  const profile = new T.CatmullRomCurve3(
    [
      [0, 0.118],
      [0.28, 0.133],
      [0.47, 0.22],
      [0.553, 0.41],
      [0.54, 0.61],
      [0.47, 0.8],
      [0.366, 0.944],
      [0.42, 0.985],
      [0.63, 1.063],
      [0.792, 1.22],
      [0.802, 1.367],
      [0.74, 1.57],
      [0.67, 1.767],
      [0.524, 1.939],
      [0.29, 2.031],
      [0, 2.06],
    ].map(([r, y]) => new T.Vector3(r, y, 0)),
  );
  const g = new T.LatheGeometry(
    profile.getPoints(62).map((p) => new T.Vector2(p.x, p.y)),
    72,
  );
  const p = g.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i),
      y = p.getY(i),
      z = p.getZ(i);
    const face = T.MathUtils.smoothstep(y, 0.95, 1.2);
    const muzzle = Math.exp(-18 * x * x - 39 * (y - 1.29) ** 2);
    const cheek = Math.exp(-32 * (Math.abs(x) - 0.52) ** 2 - 50 * (y - 1.31) ** 2);
    p.setZ(
      i,
      z * (0.87 - 0.08 * face) + (z > 0 ? z * (0.17 * muzzle + 0.094 * cheek + 0.067 * (1 - face)) : 0),
    );
  }
  return skinPart(g, 0, (_, y) =>
    y < 0.6
      ? ["pelvis", "spine", T.MathUtils.smoothstep(y, 0.35, 0.6)]
      : y < 0.87
        ? ["spine", "chest", T.MathUtils.smoothstep(y, 0.6, 0.87)]
        : ["chest", "head", T.MathUtils.smoothstep(y, 0.89, 1.09)],
  );
}

export function mapleGeometry() {
  const parts: T.BufferGeometry[] = [body()];
  for (const s of [1, -1]) {
    const side = s > 0 ? "L" : "R";
    parts.push(
      loft(
        [
          [0.33 * s, 1.65, 0],
          [0.505 * s, 1.872, 0],
          [0.66 * s, 2.11, -0.045],
          [0.754 * s, 2.278, -0.11],
          [0.775 * s, 2.32, -0.135],
        ],
        [0, 0.286, 0.226, 0.097, 0],
        0.54,
        1,
        (t) => ["head", `ear_${side}`, T.MathUtils.smoothstep(t, 0.1, 0.43)],
        24,
        32,
      ),
      loft(
        [
          [0.3 * s, 0.857, 0.074],
          [0.445 * s, 0.753, 0.161],
          [0.536 * s, 0.555, 0.261],
          [0.49 * s, 0.392, 0.365],
          [0.45 * s, 0.35, 0.39],
        ],
        [0, 0.148, 0.151, 0.108, 0],
        0.94,
        2,
        () => [`arm_${side}`],
      ),
      loft(
        [
          [0.27 * s, 0.385, -0.08],
          [0.276 * s, 0.208, -0.05],
          [0.297 * s, 0.127, 0.105],
          [0.33 * s, 0.112, 0.295],
          [0.34 * s, 0.128, 0.421],
        ],
        [0, 0.166, 0.178, 0.154, 0],
        0.714,
        3,
        () => [`leg_${side}`],
      ),
      loft(
        [
          [0.1 * s, 1.972, 0],
          [0.055 * s, 2.025, 0.004],
          [0.11 * s + 0.094, 2.128 + 0.032 * s, -0.01],
        ],
        [0, 0.078, 0],
        1.1,
        4,
        () => ["head"],
        10,
        12,
      ),
    );
  }
  const chain: Joint[] = ["tail_0", "tail_1", "tail_2", "tail_3"];
  parts.push(
    loft(
      tail,
      [0, 0.15, 0.241, 0.271, 0.2, 0],
      1,
      5,
      (t) => {
        const segment = Math.min(2, Math.floor(t * 5));
        return [chain[segment], chain[segment + 1], T.MathUtils.smoothstep(t * 5 - segment, 0, 1)];
      },
      48,
      32,
    ),
  );
  const merged = mergeGeometries(parts);
  for (const part of parts) part.dispose();
  return merged;
}
