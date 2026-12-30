import * as T from "three";
import type { IPetRig } from "./types";

type Segment = [T.Vector2, T.Vector2, number];
function fork(a: T.Vector2, b: T.Vector2, depth: number, strength: number, out: Segment[]) {
  if (depth === 0) {
    out.push([a, b, strength]);
    return;
  }
  const perpendicular = b
    .clone()
    .sub(a)
    .rotateAround(new T.Vector2(), Math.PI / 2);
  const mid = a
    .clone()
    .lerp(b, 0.5)
    .addScaledVector(perpendicular, depth % 2 ? 0.21 : -0.19);
  fork(a, mid, depth - 1, strength, out);
  fork(mid, b, depth - 1, strength, out);
  if (depth >= 3) {
    const tip = mid
      .clone()
      .lerp(b, 0.66)
      .addScaledVector(perpendicular, depth % 2 ? -0.41 : 0.43);
    fork(mid, tip, depth - 2, strength * 0.65, out);
  }
}

// One fixed topology per burst. No strobe, random frame noise or full-screen pass.
export class Thunderbolt {
  private paths: Segment[][] = [];
  private positions = new T.BufferAttribute(new Float32Array(6 * 3 * 256), 3).setUsage(T.DynamicDrawUsage);
  private geometry = new T.BufferGeometry();
  private material = new T.ShaderMaterial({
    vertexShader: `
      varying float edge;
      void main(){
        edge=position.z;
        gl_Position=vec4(position.xy,0.,1.);
      }`,
    fragmentShader: `
      uniform float power;
      varying float edge;
      void main(){
        float d=abs(edge);
        float core=1.-smoothstep(.07,.155,d);
        vec3 gold=mix(vec3(1.,.54,.018),vec3(1.,1.,.86),core);
        gl_FragColor=vec4(gold,power*(core+.77*pow(1.-d,2.)));
      }`,
    uniforms: { power: { value: 0 } },
    side: T.DoubleSide,
    depthWrite: false,
    depthTest: false,
    transparent: true,
    blending: T.AdditiveBlending,
    forceSinglePass: true,
  });
  readonly mesh = new T.Mesh(this.geometry, this.material);
  constructor() {
    this.geometry.setAttribute("position", this.positions);
    this.mesh.frustumCulled = false;
    this.mesh.visible = false;
    for (const side of [1, -1]) {
      const path: Segment[] = [];
      fork(new T.Vector2(), new T.Vector2(side * 0.64, 0.67), 5, 1, path);
      fork(new T.Vector2(), new T.Vector2(side * 0.53, -0.56), 4, 0.87, path);
      this.paths.push(path);
    }
  }
  update(rig: IPetRig, camera: T.PerspectiveCamera, time: number, reduced: boolean) {
    this.mesh.visible = time >= 0 && time < 1.55;
    if (!this.mesh.visible) return;
    camera.updateMatrixWorld();
    const rise = T.MathUtils.smoothstep(time, 0.04, 0.65);
    const strike = T.MathUtils.smoothstep(time, 0.62, 0.76);
    const fade = 1 - T.MathUtils.smoothstep(time, 0.85, 1.55);
    this.material.uniforms.power.value = rise * fade * (reduced ? 0.4 : 1);
    let i = 0;
    const origin = new T.Vector3();
    const line = (x: number, y: number, dx: number, dy: number, r: number) => {
      const k = r / Math.max(0.00001, Math.hypot(dx, dy));
      for (const [t, w] of [
        [0, -1],
        [0, 1],
        [1, 1],
        [0, -1],
        [1, 1],
        [1, -1],
      ]) {
        this.positions.setXYZ(
          i++,
          origin.x + (x + dx * t - dy * w * k) / camera.aspect,
          origin.y + y + dy * t + dx * w * k,
          w,
        );
      }
    };
    this.paths.forEach((path, index) => {
      rig.getSocketWorldPosition(index ? "cheek_r" : "cheek_l", origin);
      origin.project(camera);
      const room = Math.max(
        0,
        Math.min(1, ((0.91 - Math.abs(origin.x)) * camera.aspect) / 0.88, (0.91 - Math.abs(origin.y)) / 0.91),
      );
      const scale = (0.126 * rise + 0.874 * strike) * room;
      for (const [a, b, s] of path) {
        line(
          a.x * scale,
          a.y * scale,
          (b.x - a.x) * scale,
          (b.y - a.y) * scale,
          (0.019 + 0.026 * strike) * s,
        );
      }
      const dt = Math.min(0.58, Math.max(0, time - 0.64));
      for (let j = 0; j < 26; j++) {
        const angle = j * 2.4 + index;
        const x = Math.cos(angle),
          y = Math.sin(angle);
        const d = (0.04 + rise * 0.1 + dt * 0.81) * (0.51 + 0.48 * Math.sin(j * 61));
        line(room * x * d, room * (y * d - 0.55 * dt * dt), x * 0.044, y * 0.044 - 0.028 * dt, 0.016);
      }
    });
    this.positions.needsUpdate = true;
    this.geometry.setDrawRange(0, i);
  }
  dispose() {
    this.mesh.removeFromParent();
    this.geometry.dispose();
    this.material.dispose();
  }
}
