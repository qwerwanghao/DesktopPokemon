// [V1-Must] Gengar. Model coordinates face +Z, with the soles on Y=0.
import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { loft, skinPart, type BindPose, type Joint, type Point } from "./geometry";

export const gengarJoints: BindPose = {
  root: [0, 0, 0],
  pelvis: [0, 0.43, 0],
  spine: [0, 0.61, 0],
  chest: [0, 0.92, 0],
  head: [0, 1.19, 0],
  ear_L: [0.58, 1.91, 0],
  ear_R: [-0.58, 1.91, 0],
  arm_L: [0.76, 1.44, 0.015],
  arm_R: [-0.76, 1.44, 0.015],
  leg_L: [0.61, 0.34, 0.02],
  leg_R: [-0.61, 0.34, 0.02],
  tail_0: [0, 0.47, -0.63],
  tail_1: [0, 0.42, -0.84],
  tail_2: [0, 0.39, -1],
  tail_3: [0, 0.37, -1.16],
};
const { sin, cos, PI, abs, hypot, max } = Math;
const smooth = T.MathUtils.smoothstep;

// Pull compact, smoothly vanishing cones out of a single pear-shaped surface.
// Distances are measured on the unit sphere before deformation so each row
// follows the back around the pole without a UV seam or intersecting bases.
function torso() {
  const rows = 72;
  const profile = Array.from({ length: rows + 1 }, (_, i) => {
    const a = PI * (1 - i / rows),
      h = cos(a);
    return new T.Vector2(
      0.93 * sin(a) * (1 - 0.108 * h + 0.096 * h * h + 0.123 * smooth(-h, 0.33, 0.92)),
      1.18 + 1.01 * h,
    );
  });
  const g = new T.LatheGeometry(profile, 120);
  const p = g.attributes.position;
  const spikes: { base: T.Vector3; offset: T.Vector3; width: number }[] = [];
  for (const side of [-1, 0, 1]) {
    const row = side ? [4, 11, 18, 25, 32, 39] : [0, 8, 16, 24, 32, 40];
    row.forEach((i, j) => {
      const tilt = (i * PI) / rows;
      // Snap apex to a latitude/longitude sample so small tips remain sharp.
      const azimuth = (side * [24, 16, 11, 9, 8, 8][j] * PI) / 60;
      const base = new T.Vector3(sin(azimuth) * sin(tilt), cos(tilt), -cos(azimuth) * sin(tilt));
      const length = (side ? (j === 0 ? 0.224 : 0.234) : 0.32) * (1 - 0.074 * j);
      const offset = new T.Vector3(side * 0.59, cos(tilt - 0.27), -sin(tilt + 0.32))
        .normalize()
        .multiplyScalar(length);
      spikes.push({ base, offset, width: side ? (j === 0 ? 0.097 : 0.182) : j === 0 ? 0.144 : 0.215 });
    });
  }
  for (const side of [-1, 1]) {
    spikes.push({
      base: new T.Vector3(side * sin(PI / 12), cos(PI / 12), 0),
      offset: new T.Vector3(0.103 * side, 0.151, -0.04),
      width: 0.098,
    });
  }
  const tip = (d: number) => max(0, 1 - d) ** 1.36;
  const unit = new T.Vector3(),
    point = new T.Vector3();
  for (let i = 0; i < p.count; i++) {
    const u = g.attributes.uv.getX(i) * 2 * PI,
      a = PI * (1 - g.attributes.uv.getY(i));
    const x = sin(u) * sin(a),
      y = cos(a),
      z = cos(u) * sin(a);
    unit.set(x, y, z);
    point.fromBufferAttribute(p, i);
    point.z *= 0.96;
    point.z += 0.042 * smooth(z, 0.35, 0.94) * Math.exp(-((point.y - 1.34) ** 2) / 0.19);
    const ear = tip(hypot((abs(x) - 0.608) / 0.4, (y - 0.793) / 0.4, z / 0.287));
    point.x += Math.sign(x) * 0.522 * ear;
    point.y += 0.65 * ear;
    point.z -= 0.066 * ear;
    for (const { base, offset, width } of spikes)
      point.addScaledVector(offset, tip(unit.distanceTo(base) / width));
    const tail = tip(hypot(x / 0.49, (y + 0.706) / 0.39, (z + 0.708) / 0.41));
    point.z -= 0.68 * tail;
    point.y -= 0.102 * tail;
    p.setXYZ(i, point.x, point.y, point.z);
  }
  return skinPart(g, 0, (_, y, x, z) => {
    if (y > 1.9 && abs(x) > 0.42)
      return ["head", x > 0 ? "ear_L" : "ear_R", smooth(y + abs(x) * 0.46, 2.38, 2.86)];
    if (y < 0.72 && z < -0.63) {
      const links: Joint[] = ["pelvis", "tail_0", "tail_1", "tail_2", "tail_3"];
      const s = 4 * smooth(-z, 0.7, 1.32) * (1 - smooth(y, 0.42, 0.72));
      const i = Math.min(3, Math.floor(s));
      return [links[i], links[i + 1], s - i];
    }
    if (y < 0.5) return ["pelvis", "spine", smooth(y, 0.24, 0.5)];
    if (y < 0.78) return ["spine", "chest", smooth(y, 0.5, 0.78)];
    return ["chest"];
  });
}

export function gengarGeometry() {
  const parts = [torso()];
  for (const s of [-1, 1]) {
    const arm = s > 0 ? "arm_L" : "arm_R",
      leg = s > 0 ? "leg_L" : "leg_R";
    const at = (x: number, y: number, z: number): Point => [s * x, y, z];
    parts.push(
      loft(
        [
          at(0.58, 1.59, 0),
          at(0.82, 1.41, 0),
          at(1.032, 1.16, 0.03),
          at(1.223, 0.94, 0.11),
          at(1.29, 0.85, 0.15),
        ],
        [0, 0.199, 0.219, 0.141, 0],
        1.01,
        2,
        (t) => ["chest", arm, smooth(t, 0.06, 0.49)],
        18,
        20,
      ),
    );
    const foot = new T.LatheGeometry(
      [
        [0, 0],
        [0.16, 0],
        [0.201, 0.025],
        [0.22, 0.11],
        [0.25, 0.25],
        [0.251, 0.36],
        [0.221, 0.49],
        [0.151, 0.6],
        [0, 0.676],
      ].map(([r, y]) => new T.Vector2(r, y)),
      28,
    );
    const p = foot.attributes.position;
    for (let i = 0; i < p.count; i++) {
      const y = p.getY(i);
      p.setXYZ(
        i,
        p.getX(i) + s * (0.68 - 0.16 * smooth(y, 0.16, 0.68)),
        y,
        p.getZ(i) * 1.24 + 0.063 * (1 - smooth(y, 0, 0.37)),
      );
    }
    parts.push(skinPart(foot, 3, (_, y) => [leg, "pelvis", smooth(y, 0.31, 0.65)]));
    for (const k of [-1, 0, 1]) {
      parts.push(
        loft(
          [
            at(1.157 + 0.059 * k, 0.991 + 0.058 * k, 0.099 + 0.05 * k),
            at(1.243 + 0.062 * k, 0.892 + 0.064 * k, 0.151 + 0.047 * k),
            at(1.354 + 0.086 * k - 0.027 * abs(k), 0.742 + 0.076 * k + 0.04 * abs(k), 0.198 + 0.064 * k),
          ],
          [0, 0.076, 0],
          0.98,
          2,
          () => [arm],
          7,
          10,
        ),
      );
      parts.push(
        loft(
          [
            at(0.685 + 0.104 * k, 0.117, 0.121),
            at(0.706 + 0.108 * k, 0.075, 0.259),
            at(0.738 + 0.146 * k, 0.011, 0.411 - 0.054 * abs(k)),
          ],
          [0, 0.083, 0],
          0.78,
          3,
          () => [leg],
          7,
          10,
        ),
      );
    }
  }
  const merged = mergeGeometries(parts);
  for (const part of parts) part.dispose();
  return merged;
}

export function groundAura() {
  const disc = new T.Mesh(
    new T.PlaneGeometry(2.76, 2.15),
    new T.ShaderMaterial({
      transparent: true,
      depthWrite: false,
      uniforms: { power: { value: 0 } },
      vertexShader: `varying vec2 st;
      void main(){st=uv*2.-1.;gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);}`,
      fragmentShader: `varying vec2 st; uniform float power;
      void main(){
        float r=length(st);
        float ring=exp(-pow(abs(r-.79)*29.,2.));
        gl_FragColor=vec4(mix(vec3(.084,.032,.16),vec3(.43,.18,.72),ring),
          ((1.-smoothstep(.45,1.,r))*.32+ring*.19)*power);
      }`,
    }),
  );
  disc.name = "ground-aura";
  disc.rotation.x = -PI / 2;
  return disc;
}
