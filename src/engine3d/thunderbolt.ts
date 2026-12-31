import * as T from "three";
import type { IPetRig } from "./types";

const { cos, sin, PI } = Math;
const smooth = T.MathUtils.smoothstep;
export const replayHz = 2.4;
export const release = 0.64;
export const duration = 1.55;
const V = T.Vector3;
const capacity = 6 * 768;
function dynamic() {
  return new T.BufferAttribute(new Float32Array(3 * capacity), 3).setUsage(T.DynamicDrawUsage);
}

// One batch of world-space ribbons and radial halos. Only the cross-section
// faces the camera. Depth testing keeps the far side of a ring behind the pet.
export class Thunderbolt {
  private positions = dynamic();
  private field = dynamic();
  private geometry = new T.BufferGeometry();
  private material = new T.ShaderMaterial({
    vertexShader: `
      attribute vec3 field;
      varying vec3 v;
      void main(){
        v=field;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }`,
    fragmentShader: `
      varying vec3 v;
      uniform float power;
      void main(){
        float d=min(1.,length(v.xy));
        float core=1.-smoothstep(.09,.24,d);
        vec3 glow=mix(vec3(1.,.58,.025),vec3(.69,1.,1.),core);
        gl_FragColor=vec4(glow,power*v.z*(core*.92+.64*pow(1.-d,2.)));
      }`,
    uniforms: { power: { value: 0 } },
    side: T.DoubleSide,
    transparent: true,
    forceSinglePass: true,
    depthWrite: false,
    blending: T.AdditiveBlending,
  });
  readonly mesh = new T.Mesh(this.geometry, this.material);
  private disposed = false;
  private launch?: T.Vector3[];
  constructor() {
    this.geometry.setAttribute("position", this.positions);
    this.geometry.setAttribute("field", this.field);
    this.mesh.frustumCulled = false;
    this.mesh.visible = false;
  }
  update(rig: IPetRig, camera: T.PerspectiveCamera, time: number, reduced: boolean) {
    this.mesh.visible = !this.disposed && time >= 0 && time < duration;
    if (time < release) this.launch = undefined;
    if (!this.mesh.visible) return;
    camera.updateMatrixWorld();
    const eye = camera.getWorldPosition(new V()),
      right = new V().setFromMatrixColumn(camera.matrixWorld, 0);
    const up = new V().setFromMatrixColumn(camera.matrixWorld, 1);
    const dt = Math.max(0, time - release),
      strike = smooth(dt, 0, 0.105);
    const charge = smooth(time, 0, 0.59),
      fade = 1 - smooth(time, 0.95, duration);
    this.material.uniforms.power.value = charge * fade * (reduced ? 0.46 : 1);
    let i = 0;
    const point = (p: T.Vector3, x: number, y: number, strength: number) => {
      this.positions.setXYZ(i, p.x, p.y, p.z);
      this.field.setXYZ(i++, x, y, strength);
    };
    function quad(a: T.Vector3, b: T.Vector3, c: T.Vector3, d: T.Vector3, strength: number, halo = 0) {
      point(a, -1, -halo, strength);
      point(b, 1, -halo, strength);
      point(c, 1, halo, strength);
      point(a, -1, -halo, strength);
      point(c, 1, halo, strength);
      point(d, -1, halo, strength);
    }
    const normal = new V(),
      direction = new V(),
      a0 = new V(),
      a1 = new V(),
      b0 = new V(),
      b1 = new V();
    function line(a: T.Vector3, b: T.Vector3, width: number, strength = 1) {
      normal.subVectors(eye, a).cross(direction.subVectors(b, a)).setLength(width);
      quad(
        a0.copy(a).sub(normal),
        a1.copy(a).add(normal),
        b1.copy(b).add(normal),
        b0.copy(b).sub(normal),
        strength,
      );
    }
    function halo(p: T.Vector3, r: number, intensity: number) {
      const edge = (x: number, y: number) =>
        p
          .clone()
          .addScaledVector(right, x * r)
          .addScaledVector(up, y * r);
      quad(edge(-1, -1), edge(1, -1), edge(1, 1), edge(-1, 1), intensity, 1);
    }
    const core = new V(),
      tail = new V(),
      cheeks = [new V(), new V()];
    rig.getSocketWorldPosition("core", core);
    rig.getSocketWorldPosition("tail", tail);
    rig.getSocketWorldPosition("cheek_l", cheeks[0]);
    rig.getSocketWorldPosition("cheek_r", cheeks[1]);
    const toward = (p: T.Vector3, d: number) =>
      p.clone().addScaledVector(direction.subVectors(eye, p).normalize(), d);
    for (const p of cheeks) halo(toward(p, 0.09), 0.2 + 0.19 * charge, 1.42);
    halo(toward(core, 0.57), 0.46, 0.8 - 0.36 * strike);
    halo(toward(tail, 0.05), 0.28, 0.9);
    function ring(
      center: T.Vector3,
      r: number,
      tilt: number,
      rotation: number,
      width: number,
      intensity: number,
    ) {
      if (intensity <= 0) return;
      let prev;
      for (let j = 0; j <= 72; j++) {
        const theta = (j * PI) / 36;
        const p = center.clone().add(new V(r * cos(theta), tilt * sin(theta + rotation), r * sin(theta)));
        if (prev) line(prev, p, width * 1.2, intensity);
        prev = p;
      }
    }
    const spin = time * (reduced ? 2 : 5);
    ring(core, 0.98 - 0.2 * charge, 0.36, spin, 0.037, 1 - strike);
    ring(core, 0.8, 0.29, spin + PI, 0.022, 0.68 * (1 - strike));
    const ground = core.clone().setY(0.02);
    ring(ground, 0.42 + 1.02 * (1 - (1 - dt) ** 4), 0, 0, 0.062, strike * (1 - smooth(dt, 0.18, 0.76)));

    // Regenerate only at deterministic, sub-3 Hz epochs. A steady envelope
    // avoids a full-frame brightness pulse when the branching pattern changes.
    let seed = 1763 + (reduced ? 0 : Math.floor(dt * replayHz));
    const rand = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;
    const noise = (s: number) =>
      new V(rand() - 0.5, rand() - 0.5, rand() - 0.5).multiplyScalar(s * (reduced ? 0.46 : 1));
    function arc(a: T.Vector3, b: T.Vector3, depth: number, width: number) {
      if (!depth) {
        line(a, b, width);
        return;
      }
      const mid = a
        .clone()
        .lerp(b, 0.38 + 0.24 * rand())
        .add(noise(0.49 * a.distanceTo(b)));
      mid.y = Math.max(0.02, mid.y);
      arc(a, mid, depth - 1, width);
      arc(mid, b, depth - 1, width * 0.98);
      if (depth >= 3 && rand() > 0.19) {
        const tip = mid
          .clone()
          .lerp(b, 0.42)
          .add(noise(0.69 * a.distanceTo(b)));
        tip.y = Math.max(0.02, tip.y);
        arc(mid, tip, depth - 2, width * 0.66);
      }
    }
    cheeks.forEach((p, j) => {
      const sign = j ? -1 : 1;
      const from = toward(p, 0.045);
      const span = 0.21 * charge + 0.79 * strike;
      const tip = core.clone().add(new V(sign * 1.34, 1.91, j ? -0.48 : 0.41));
      arc(from, from.clone().lerp(tip, span), 5, 0.043 + 0.052 * strike);
      const floor = ground.clone().add(new V(1.13 * sign, 0, j ? 0.42 : -0.74));
      arc(from, from.clone().lerp(floor, span), 4, 0.04 + 0.034 * strike);
    });
    arc(tail, core.clone().add(new V(0.7, 1.08, -0.53)), 4, 0.037);
    if (dt > 0) {
      this.launch ??= cheeks;
      for (let j = 0; j < 52; j++) {
        const angle = j * 2.4,
          speed = 1.46 + 0.97 * sin(j * 13);
        const v = new V(speed * cos(angle), 1.25 + 1.53 * cos(7 * j), speed * sin(angle));
        const at = (s: number) =>
          this.launch![j % 2].clone()
            .addScaledVector(v, s)
            .addScaledVector(gravity, s * s);
        const end = at(dt);
        if (end.y > 0.02)
          line(at(Math.max(0, dt - 0.064)), end, 0.033, strike * (1 - smooth(dt, 0.17, 0.86)));
      }
    }
    this.positions.needsUpdate = this.field.needsUpdate = true;
    this.geometry.setDrawRange(0, i);
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.mesh.removeFromParent();
    this.geometry.dispose();
    this.material.dispose();
  }
}
const gravity = new V(0, -4.9, 0);
