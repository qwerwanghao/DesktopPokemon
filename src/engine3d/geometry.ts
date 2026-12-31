import * as T from "three";

export type Point = [number, number, number];
const v = (p: Point) => new T.Vector3(...p);
export type Joint = keyof typeof parents | "root";

const parents = {
  pelvis: "root",
  spine: "pelvis",
  chest: "spine",
  head: "chest",
  ear_L: "head",
  ear_R: "head",
  arm_L: "chest",
  arm_R: "chest",
  leg_L: "pelvis",
  leg_R: "pelvis",
  tail_0: "pelvis",
  tail_1: "tail_0",
  tail_2: "tail_1",
  tail_3: "tail_2",
} as const;
export const names: Joint[] = ["root", ...(Object.keys(parents) as Joint[])];
export type BindPose = Record<Joint, Point>;
export function skeleton(joints: BindPose) {
  const bones = Object.fromEntries(
    names.map((name) => {
      const bone = new T.Bone();
      bone.name = name;
      bone.position.copy(v(joints[name]));
      return [name, bone];
    }),
  ) as Record<Joint, T.Bone>;
  for (const name of names) {
    if (name === "root") continue;
    const parent = parents[name];
    bones[name].position.sub(v(joints[parent]));
    bones[parent].add(bones[name]);
  }
  bones.root.updateMatrixWorld();
  return { bones, skin: new T.Skeleton(names.map((n) => bones[n])) };
}

// Average coincident seam and pole normals before extrusion.
function weld(g: T.BufferGeometry) {
  g.computeVertexNormals();
  const p = g.getAttribute("position"),
    n = g.getAttribute("normal");
  const sums = new Map<string, T.Vector3>();
  const vectors = Array.from({ length: p.count }, (_, i) => {
    const key = new T.Vector3().fromBufferAttribute(p, i).multiplyScalar(1e5).round().toArray().join(",");
    const sum = sums.get(key) ?? new T.Vector3();
    sums.set(key, sum);
    return sum.add(new T.Vector3().fromBufferAttribute(n, i));
  });
  const smooth = n.clone();
  vectors.forEach((a, i) => smooth.setXYZ(i, ...a.normalize().toArray()));
  g.setAttribute("smoothNormal", smooth);
}

type Weights = [Joint, Joint?, number?];
export function skinPart(
  g: T.BufferGeometry,
  part: number,
  weights: (t: number, y: number, x: number, z: number) => Weights,
) {
  const p = g.getAttribute("position"),
    uv = g.getAttribute("uv");
  const ids = [],
    w = [],
    regions = [];
  for (let i = 0; i < p.count; i++) {
    const [a, b = a, mix = 0] = weights(uv.getY(i), p.getY(i), p.getX(i), p.getZ(i));
    ids.push(names.indexOf(a), names.indexOf(b), 0, 0);
    w.push(1 - mix, mix, 0, 0);
    regions.push(part);
  }
  g.setAttribute("skinIndex", new T.Uint16BufferAttribute(ids, 4));
  g.setAttribute("skinWeight", new T.Float32BufferAttribute(w, 4));
  g.setAttribute("region", new T.Float32BufferAttribute(regions, 1));
  weld(g);
  return g;
}

// Transport a rounded, varying cross section along a spline. Local uv.y
// remains the rest parameter for stripes and joint blending.
export function loft(
  points: Point[],
  radii: number[],
  depth: number,
  part: number,
  weights: (t: number) => Weights,
  steps = 18,
  sides = 20,
  tipOffset?: (x: number, t: number) => number,
) {
  const path = new T.CatmullRomCurve3(points.map(v));
  const widths = new T.CatmullRomCurve3(radii.map((r, i) => new T.Vector3(i, r, 0)));
  const pos = [],
    uv = [],
    indices = [];
  const axis = new T.Vector3(0, 0, 1);
  for (let i = 0; i <= steps; i++) {
    const t = i / steps,
      center = path.getPoint(t),
      forward = path.getTangent(t);
    const right = new T.Vector3().crossVectors(forward, axis).normalize();
    axis.crossVectors(right, forward).normalize();
    const r = widths.getPoint(t).y;
    for (let j = 0; j <= sides; j++) {
      const a = (2 * Math.PI * j) / sides;
      const x = r * Math.sin(a),
        z = r * depth * Math.cos(a);
      const point = center.clone().addScaledVector(right, x).addScaledVector(axis, z);
      if (tipOffset) point.addScaledVector(forward, tipOffset(x, t));
      pos.push(...point.toArray());
      uv.push(j / sides, t);
      if (i && j) {
        const d = i * (sides + 1) + j,
          b = d - sides - 1;
        indices.push(b - 1, b, d, d, d - 1, b - 1);
      }
    }
  }
  const g = new T.BufferGeometry();
  g.setIndex(indices);
  g.setAttribute("position", new T.Float32BufferAttribute(pos, 3));
  g.setAttribute("uv", new T.Float32BufferAttribute(uv, 2));
  return skinPart(g, part, weights);
}
