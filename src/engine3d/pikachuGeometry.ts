import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { loft, skinPart, type BindPose } from "./geometry";

const smooth = T.MathUtils.smoothstep;
const tailAngle = T.MathUtils.degToRad(37);
const tailX = Math.cos(tailAngle),
  tailZ = -Math.sin(tailAngle);
function tailPoint(u: number, y: number): [number, number, number] {
  return [u * tailX, y, -0.387 + u * tailZ];
}
export const tailTip = tailPoint(2.018, 1.563);
export const pikachuJoints: BindPose = {
  root: [0, 0, 0],
  pelvis: [0, 0.342, 0],
  spine: [0, 0.586, 0],
  chest: [0, 0.87, 0.02],
  head: [0, 1.049, 0.109],
  ear_L: [0.343, 1.833, 0.109],
  ear_R: [-0.343, 1.833, 0.109],
  arm_L: [0.381, 1.002, 0.242],
  arm_R: [-0.381, 1.002, 0.242],
  leg_L: [0.352, 0.177, -0.032],
  leg_R: [-0.352, 0.177, -0.032],
  tail_0: tailPoint(0, 0.255),
  tail_1: tailPoint(0.335, 0.295),
  tail_2: tailPoint(0.689, 0.42),
  tail_3: tailPoint(0.673, 1.052),
};

function bell(x: number, r: number) {
  return Math.exp(-((x / r) ** 2));
}

// Radial stations from sole to crown. Independent front and back depths
// let the muzzle project and the chin turn without a matching nape crease.
function body() {
  // [height, half width, anterior Z, posterior Z]
  const stations = [
    [0.154, 0, 0.012, 0.012],
    [0.16, 0.226, 0.216, -0.223],
    [0.175, 0.42, 0.333, -0.363],
    [0.216, 0.538, 0.405, -0.474],
    [0.359, 0.582, 0.446, -0.55],
    [0.492, 0.571, 0.466, -0.541],
    [0.67, 0.529, 0.452, -0.508],
    [0.85, 0.507, 0.455, -0.466],
    [0.982, 0.498, 0.449, -0.432],
    [1.04, 0.5, 0.509, -0.421],
    [1.12, 0.518, 0.619, -0.406],
    [1.226, 0.536, 0.688, -0.388],
    [1.341, 0.536, 0.713, -0.37],
    [1.412, 0.526, 0.679, -0.358],
    [1.5, 0.515, 0.659, -0.346],
    [1.59, 0.506, 0.638, -0.335],
  ];
  const lower = new T.CatmullRomCurve3(stations.map(([y, r]) => new T.Vector3(r, y, 0)));
  const depths = new T.CatmullRomCurve3(stations.map(([, , f, b]) => new T.Vector3(f, b, 0)));
  const profile: T.Vector2[] = [];
  const rings: T.Vector2[] = [];
  for (let i = 0; i < 56; i++) {
    const t = i / 60,
      p = lower.getPoint(t),
      d = depths.getPoint(t);
    profile.push(new T.Vector2(p.x, p.y));
    rings.push(new T.Vector2(d.x, d.y));
  }
  // Ellipsoid sampled in polar angle, including a single welded pole.
  // Quintic blend from the eye line has zero first and second derivatives at both ends.
  for (let i = 0; i <= 30; i++) {
    const a = (i * Math.PI) / 60,
      c = i === 30 ? 0 : Math.cos(a);
    const y = 1.5 + 0.482 * Math.sin(a);
    const u = Math.min(1, (y - 1.5) / 0.13),
      w = u ** 3 * (10 - 15 * u + 6 * u * u);
    const center = 0.133 + 0.023 * c * c;
    profile.push(new T.Vector2(T.MathUtils.lerp(0.515 - 0.1 * (y - 1.5), 0.515 * c, w), y));
    rings.push(
      new T.Vector2(
        T.MathUtils.lerp(0.659 - 0.23 * (y - 1.5), center + 0.503 * c, w),
        T.MathUtils.lerp(-0.346 + 0.14 * (y - 1.5), center - 0.503 * c, w),
      ),
    );
  }
  const steps = profile.length - 1;
  const g = new T.LatheGeometry(profile, 88);
  const p = g.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i),
      ax = Math.abs(x),
      y = p.getY(i);
    const ring = i % (steps + 1),
      radius = Math.hypot(x, p.getZ(i));
    const cos = radius < 1e-6 ? 0 : p.getZ(i) / radius;
    const { x: front, y: back } = rings[ring];
    const z = (front + back + (front - back) * cos) * 0.5;
    const haunch = bell(ax - 0.36, 0.177) * bell(y - 0.363, 0.24);
    const thigh = bell(y - 0.366, 0.243);
    const muzzle = bell(x, 0.136) * bell(y - 1.37, 0.071);
    const bridge = bell(x, 0.139) * bell(y - 1.478, 0.049);
    const cheek = bell(ax - 0.414, 0.125) * bell(y - 1.27, 0.138);
    // Give the eye a shallow seat above the cheek. Keep the vertical
    // tangent flatter here so a circular pupil stays round in three-quarter view.
    const orbit = (0.012 + 0.08 * (y - 1.479)) * bell(ax - 0.276, 0.151) * bell(y - 1.479, 0.142);
    const facing = smooth(cos, 0, 0.69) * (1 - smooth(y, 1.58, 1.76));
    p.setXYZ(
      i,
      x * (1 + 0.08 * thigh + 0.038 * cheek * facing),
      y - 0.08 * bell(ax - 0.376, 0.167) * bell(y - 0.181, 0.123),
      z +
        haunch * cos * (0.057 + 0.173 * facing) +
        facing * (0.041 * muzzle - 0.01 * bridge + 0.026 * cheek + orbit),
    );
  }
  return skinPart(g, 0, (_, y, x) =>
    y < 0.29
      ? [
          "pelvis",
          x > 0 ? "leg_L" : "leg_R",
          0.46 * smooth(Math.abs(x), 0.13, 0.36) * (1 - smooth(y, 0.11, 0.29)),
        ]
      : y < 0.59
        ? ["pelvis", "spine", smooth(y, 0.29, 0.59)]
        : y < 0.86
          ? ["spine", "chest", smooth(y, 0.59, 0.86)]
          : ["chest", "head", smooth(y, 0.87, 1.185)],
  );
}

function lightningTail() {
  // Develop the plate in its own plane. The UV on both caps and the bevel
  // carries distance along that plane, so the root pattern wraps the edge.
  const shape = new T.Shape(
    [
      [0, 0.223],
      [0.388, 0.165],
      [0.361, 0.303],
      [0.78, 0.249],
      [0.728, 0.451],
      [1.105, 0.537],
      [0.876, 0.975],
      [1.854, 0.981],
      [2.018, 1.563],
      [0.372, 1.203],
      [0.782, 0.702],
      [0.53, 0.629],
      [0.578, 0.39],
      [0.217, 0.449],
      [0.245, 0.302],
      [0, 0.326],
    ].map(([u, y]) => new T.Vector2(u, y)),
  );
  const g = new T.ExtrudeGeometry(shape, {
    steps: 1,
    depth: 0.042,
    bevelThickness: 0.011,
    bevelSize: 0.01,
    bevelSegments: 3,
  });
  const p = g.getAttribute("position");
  for (let i = 0; i < p.count; i++) {
    const u = p.getX(i),
      y = p.getY(i),
      d = p.getZ(i) - 0.021;
    const [x, , z] = tailPoint(u, y);
    p.setXYZ(i, x - d * tailZ, y, z + d * tailX);
    g.getAttribute("uv").setXY(i, u, y);
  }
  g.setIndex(Array.from({ length: p.count }, (_, i) => i));
  return skinPart(g, 5, (_, y) =>
    y < 0.32
      ? ["tail_0", "tail_1", smooth(y, 0.208, 0.32)]
      : y < 0.56
        ? ["tail_1", "tail_2", smooth(y, 0.32, 0.56)]
        : ["tail_2", "tail_3", smooth(y, 0.56, 0.94)],
  );
}

function foot(s: number) {
  // Shape the sole in local space first. Its long axis points 29° outwards.
  const profile = new T.CatmullRomCurve3(
    [
      [0, -0.083],
      [0.061, -0.047],
      [0.087, 0.048],
      [0.081, 0.165],
      [0.061, 0.273],
      [0.031, 0.335],
      [0, 0.359],
    ].map(([r, d]) => new T.Vector3(r, d, 0)),
  );
  const g = new T.LatheGeometry(
    profile.getPoints(22).map((p) => new T.Vector2(p.x, p.y)),
    24,
  );
  const p = g.getAttribute("position");
  const angle = s * T.MathUtils.degToRad(29);
  for (let i = 0; i < p.count; i++) {
    const x = p.getX(i),
      z = p.getY(i);
    const ankle = bell(z, 0.092);
    const d = z + 0.004 * smooth(z, 0.279, 0.34) * Math.cos(x * 131);
    const height = 0.048 + 0.093 * ankle - p.getZ(i) * (0.678 + 0.779 * ankle);
    p.setXYZ(
      i,
      0.339 * s + x * Math.cos(angle) + d * Math.sin(angle),
      Math.max(0, height),
      -0.027 + d * Math.cos(angle) - x * Math.sin(angle),
    );
    g.getAttribute("uv").setXY(i, x, z);
  }
  return skinPart(g, 3, () => [s > 0 ? "leg_L" : "leg_R"]);
}

export function pikachuGeometry() {
  const parts: T.BufferGeometry[] = [body(), lightningTail()];
  for (const s of [1, -1]) {
    const side = s > 0 ? "L" : "R";
    parts.push(
      loft(
        [
          [0.25 * s, 1.668, 0.118],
          [0.343 * s, 1.84, 0.094],
          [0.477 * s, 2.063, 0.041],
          [0.589 * s, 2.236, -0.035],
          [0.706 * s, 2.394, -0.115],
          [0.797 * s, 2.508, -0.171],
        ],
        [0, 0.123, 0.126, 0.129, 0.082, 0],
        0.91,
        1,
        (t) => ["head", `ear_${side}`, smooth(t, 0.14, 0.397)],
        26,
        24,
      ),
      loft(
        [
          [0.351 * s, 1.123, 0.17],
          [0.387 * s, 1.008, 0.262],
          [0.374 * s, 0.86, 0.394],
          [0.315 * s, 0.718, 0.458],
          [0.241 * s, 0.591, 0.516],
          [0.207 * s, 0.512, 0.543],
          [0.189 * s, 0.446, 0.556],
        ],
        [0, 0.106, 0.142, 0.148, 0.119, 0.086, 0],
        0.91,
        2,
        (t) => ["chest", `arm_${side}`, smooth(t, 0, 0.28)],
        30,
        24,
        (x, t) => 0.009 * smooth(t, 0.78, 0.942) * Math.cos(x * 131),
      ),
      foot(s),
    );
  }
  const merged = mergeGeometries(parts);
  for (const part of parts) part.dispose();
  return merged;
}
