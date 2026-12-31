import * as T from "three";
import { afterEach, describe, it, expect, vi } from "vitest";
import { names } from "./geometry";
import { createRig } from "./rig";
import { pets, type PetId, actions, expressions, sockets, type IPetRig } from "./types";
import { Thunderbolt, replayHz } from "./thunderbolt";
import { cameraForPet, Player } from "./player";

const rigs: IPetRig[] = [];
function setup(pet: PetId) {
  const atlas = new T.Texture();
  const rig = createRig(pet, atlas);
  rigs.push(rig);
  const mesh = rig.hitColliderMeshes[0] as T.SkinnedMesh<T.BufferGeometry, T.ShaderMaterial>;
  const { skeleton, geometry, material } = mesh;
  return { rig, mesh, skeleton, geometry, material, atlas };
}
afterEach(() => {
  for (const rig of rigs.splice(0)) rig.dispose();
});

describe.each(pets)("procedural IPetRig %s", (pet) => {
  it("binds the contract hierarchy and gives each action a distinct, finite pose", () => {
    const { rig, skeleton } = setup(pet);
    expect(rig.petId).toBe(pet);
    expect(skeleton.bones.map((b) => b.name)).toEqual(names);
    expect(skeleton.getBoneByName("ear_L")?.parent?.name).toBe("head");
    expect(skeleton.getBoneByName("tail_3")?.parent?.name).toBe("tail_2");
    const poses = new Set<string>();
    for (const a of actions) {
      rig.playAnimation(a);
      rig.update(0.4, 0.94);
      const values = skeleton.bones.flatMap((b) => b.matrixWorld.toArray());
      expect(values.every(Number.isFinite)).toBe(true);
      poses.add(values.join(","));
    }
    expect(poses.size).toBe(12);
  });
  it("blends interrupted poses, clamps durations to 150–350 ms", () => {
    const { rig, skeleton } = setup(pet);
    const spine = skeleton.getBoneByName("spine")!;
    const control = setup(pet);
    const target = control.skeleton.getBoneByName("spine")!;
    rig.playAnimation("sleep", 0);
    control.rig.playAnimation("sleep", 0.15);
    rig.update(0.075, 1);
    control.rig.update(0.075, 1);
    const half = spine.rotation.x;
    expect(half).toBeCloseTo(target.rotation.x);
    expect(half).toBeGreaterThan(0.15);
    rig.playAnimation("surprised", 1);
    control.rig.playAnimation("surprised", 0.35);
    rig.update(0, 1);
    expect(spine.rotation.x).toBeCloseTo(half);
    for (let i = 0; i < 7; i++) {
      rig.update(0.05, 1);
      control.rig.update(0.05, 1);
      expect(spine.rotation.x).toBeCloseTo(target.rotation.x, 6);
    }
    expect(spine.rotation.x).toBeLessThan(half * 0.1);
    rig.update(0.2, 1);
    expect(spine.rotation.x).toBeLessThan(0);
  });
  it("selects eight atlas layers and clamps gaze and charge", () => {
    const { rig, material, skeleton } = setup(pet);
    const u = material.uniforms;
    expect(expressions.length).toBe(8);
    expressions.forEach((e, i) => {
      rig.setExpression(e);
      expect(u.expression.value).toBe(i);
    });
    for (const sign of [-1, 1]) {
      rig.setChargeIntensity(sign * 10);
      expect(u.charge.value).toBe(sign > 0 ? 1 : 0);
      rig.setLookAtTarget(sign * 99, -sign * 20);
      rig.update(2, 0);
      const head = skeleton.getBoneByName("head")!;
      if (pet === "gengar") {
        expect(head.rotation.x).toBe(0);
        expect(head.rotation.y).toBe(0);
        expect(head.rotation.z).toBe(0);
        const world = new T.Euler().setFromQuaternion(head.getWorldQuaternion(new T.Quaternion()), "YXZ");
        expect(world.y).toBeCloseTo((sign * Math.PI) / 15, 2);
        expect(world.x).toBeCloseTo((-sign * Math.PI * 0.8) / 15, 2);
      } else {
        expect(head.rotation.y).toBeCloseTo((sign * Math.PI) / 15);
        expect(head.rotation.x).toBeCloseTo((-sign * Math.PI) / 15);
      }
    }
  });
  it("tracks six sockets across transforms and pose changes", () => {
    const { rig } = setup(pet);
    const read = () =>
      sockets.map((key) => {
        const p = new T.Vector3();
        expect(rig.getSocketWorldPosition(key, p)).toBe(true);
        return p;
      });
    const bind = read();
    expect(new Set(bind.map((v) => v.toArray().join(","))).size).toBe(6);
    rig.root.position.set(1, 2, 3);
    read().forEach((p, i) => expect(p.distanceTo(bind[i].add(rig.root.position))).toBeLessThan(1e-5));
    rig.playAnimation("sleep");
    rig.update(0.5, 1);
    read().forEach((p, i) => expect(p.distanceTo(bind[i])).toBeGreaterThan(0.02));
  });
  it("raycasts the skinned surface, excluding the hull and empty corners", () => {
    const { rig } = setup(pet);
    rig.update(0.1, 1);
    const camera = cameraForPet();
    camera.updateMatrixWorld();
    const hit = (x: number, y: number) => {
      const ray = new T.Raycaster();
      ray.setFromCamera(new T.Vector2(x, y), camera);
      return ray.intersectObjects(rig.hitColliderMeshes, false);
    };
    expect(rig.hitColliderMeshes).toHaveLength(1);
    expect(hit(0, 0.15).length).toBeGreaterThan(0);
    expect(hit(0.95, 0.95)).toHaveLength(0);
    rig.playAnimation("sleep");
    rig.update(0.5, 2);
    expect(hit(-0.05, 0.47)).toHaveLength(0);
  });
  it("meets both base and outlined budgets with welded normals", () => {
    const { rig, geometry } = setup(pet);
    const { position, smoothNormal } = geometry.attributes;
    const normals = new Map<string, T.Vector3>();
    for (let i = 0; i < position.count; i++) {
      const key = new T.Vector3()
        .fromBufferAttribute(position, i)
        .multiplyScalar(1e5)
        .round()
        .toArray()
        .join(",");
      const n = new T.Vector3().fromBufferAttribute(smoothNormal, i);
      if (Math.abs(n.length() - 1) > 0.001) throw Error("invalid normal at " + key);
      if (normals.has(key)) expect(n.distanceTo(normals.get(key)!)).toBeLessThan(0.001);
      normals.set(key, n);
    }
    const base = geometry.index!.count / 3;
    expect(base).toBeGreaterThanOrEqual(8000);
    expect(base).toBeLessThanOrEqual(25000);
    let calls = 0,
      tris = 0;
    rig.root.traverse((o) => {
      if (o instanceof T.Mesh) {
        tris += (o.geometry.index?.count ?? o.geometry.attributes.position.count) / 3;
        calls += Math.max(1, o.geometry.groups.length);
      }
    });
    expect(tris).toBe(2 * base + (pet === "gengar" ? 2 : 0));
    expect(tris).toBeLessThanOrEqual(50000);
    expect(calls).toBeLessThanOrEqual(12);
  });
  it("releases every owned geometry, material and texture exactly once", () => {
    const { rig, atlas, geometry, skeleton } = setup(pet);
    const bolt = new Thunderbolt();
    skeleton.computeBoneTexture();
    const materials = rig.root.children.filter((o) => o instanceof T.Mesh).map((o) => o.material);
    expect(materials).toHaveLength(pet === "gengar" ? 3 : 2);
    const counters = [
      geometry,
      atlas,
      skeleton.boneTexture!,
      ...materials,
      ...(pet === "gengar" ? [(rig.root.getObjectByName("ground-aura") as T.Mesh).geometry] : []),
      bolt.mesh.geometry,
      bolt.mesh.material,
    ].map((r) => {
      const count = vi.fn();
      r.addEventListener("dispose", count);
      return count;
    });
    const camera = cameraForPet();
    bolt.update(rig, camera, 0.81, false);
    expect(bolt.mesh.geometry.drawRange.count).toBeLessThanOrEqual(
      bolt.mesh.geometry.attributes.position.count,
    );
    bolt.update(rig, camera, 1.6, false);
    expect(bolt.mesh.visible).toBe(false);
    bolt.dispose();
    rig.dispose();
    rig.dispose();
    for (const count of counters) expect(count).toHaveBeenCalledTimes(1);
    expect(rig.root.children).toHaveLength(0);
  });
});

it("keeps a horizontal crown tangent and a graduated shoulder bind", () => {
  const { geometry } = setup("pikachu");
  const { position, region, smoothNormal, skinIndex, skinWeight, uv } = geometry.attributes;
  const weights = new Set<number>();
  let crown = 0;
  for (let i = 0; i < position.count; i++) {
    if (region.getX(i) === 0 && position.getY(i) > 1.9819) {
      crown++;
      expect(smoothNormal.getY(i)).toBeGreaterThan(0.999);
    }
    if (region.getX(i) === 2 && uv.getY(i) <= 0.28) {
      expect(names[skinIndex.getX(i)]).toBe("chest");
      expect(names[skinIndex.getY(i)]).toMatch(/^arm_/);
      weights.add(skinWeight.getY(i));
    }
  }
  expect(crown).toBeGreaterThan(0);
  expect(weights.size).toBeGreaterThan(6);
});

describe("procedural motion", () => {
  it.each(["pikachu", "gengar"] as const)(
    "animates every %s clip without changing bone proportions",
    (pet) => {
      const { rig, skeleton, mesh, geometry } = setup(pet);
      const point = new T.Vector3();
      for (const action of actions) {
        rig.playAnimation(action);
        const poses = new Set<string>();
        for (let i = 0; i < 80; i++) {
          rig.update(0.025, i * 0.025);
          expect(
            skeleton.bones.every((b) => b.scale.y >= 0.96 && b.matrixWorld.elements.every(Number.isFinite)),
          ).toBe(true);
          if (i % 8 === 0) {
            let min = Infinity;
            for (let v = 0; v < geometry.attributes.position.count; v++)
              min = Math.min(min, mesh.getVertexPosition(v, point).y);
            expect(min, action + " " + i).toBeGreaterThan(-1e-6);
          }
          if (i >= 15)
            poses.add(
              ["head", "pelvis", "chest", "arm_R"]
                .map((n) => skeleton.getBoneByName(n)!.matrixWorld.elements.map((v) => v.toFixed(4)))
                .join(),
            );
        }
        expect(poses.size, action).toBeGreaterThan(45);
      }
    },
  );
  it("keeps Gengar upper torso and face rigid without shear during petted, all actions, and extreme mouse look-at", () => {
    const { rig, skeleton, mesh, geometry } = setup("gengar");
    const { position, region } = geometry.attributes;
    const candidates: number[] = [];
    for (let i = 0; i < position.count; i++) {
      const y = position.getY(i);
      if (region.getX(i) === 0 && y >= 0.82 && y <= 1.86 && Math.abs(position.getX(i)) <= 0.88) {
        candidates.push(i);
      }
    }
    expect(candidates.length).toBeGreaterThan(12);
    const step = Math.floor(candidates.length / 12);
    const sample = Array.from({ length: 12 }, (_, k) => candidates[k * step]);
    const read = () => sample.map((i) => mesh.getVertexPosition(i, new T.Vector3()));
    rig.update(0, 0);
    const rest = read();
    const restDist: number[] = [];
    for (let i = 0; i < rest.length; i++)
      for (let j = i + 1; j < rest.length; j++) restDist.push(rest[i].distanceTo(rest[j]));
    const check = (label: string) => {
      const head = skeleton.getBoneByName("head")!;
      expect(head.rotation.x, label + " head.rx").toBe(0);
      expect(head.rotation.y, label + " head.ry").toBe(0);
      expect(head.rotation.z, label + " head.rz").toBe(0);
      const pts = read();
      let idx = 0;
      for (let i = 0; i < pts.length; i++)
        for (let j = i + 1; j < pts.length; j++)
          expect(Math.abs(pts[i].distanceTo(pts[j]) - restDist[idx++]), label).toBeLessThan(0.002);
      const p = new T.Vector3();
      let min = Infinity;
      for (let v = 0; v < position.count; v++) min = Math.min(min, mesh.getVertexPosition(v, p).y);
      expect(min, label + " minY").toBeGreaterThan(-1e-6);
    };
    rig.playAnimation("petted");
    for (const t of [0.2, 0.45, 0.75, 1.1]) {
      rig.update(0.25, t);
      check("petted@" + t);
    }
    for (const action of actions) {
      rig.playAnimation(action);
      rig.update(0.45, 0.45);
      check("action:" + action);
    }
    rig.playAnimation("idle");
    for (const [x, y] of [
      [-1, -1],
      [1, -1],
      [-1, 1],
      [1, 1],
    ]) {
      rig.setLookAtTarget(x, y);
      rig.update(2, 0);
      check(`look@${x},${y}`);
    }
  });
  it("Gengar crest follows an impulse, then settles with the ear and tail springs", () => {
    const a = setup("gengar"),
      b = setup("gengar");
    a.rig.playAnimation("bounce_happy");
    for (let i = 0; i < 20; i++) for (const r of [a, b]) r.rig.update(0.015, i * 0.015);
    a.rig.playAnimation("idle", 0.15);
    const traces: number[][] = [[], [], []];
    for (let i = 0; i < 160; i++) {
      for (const r of [a, b]) r.rig.update(0.015, 1);
      if (i < 11) continue;
      const read = (r: typeof a) => [
        r.material.uniforms.crest.value,
        r.skeleton.getBoneByName("ear_L")!.rotation.z,
        r.skeleton.getBoneByName("tail_2")!.rotation.x,
      ];
      const control = read(b);
      read(a).forEach((n, j) => traces[j].push(n - control[j]));
    }
    for (const trace of traces) {
      expect(Math.max(...trace)).toBeGreaterThan(0.0001);
      expect(Math.min(...trace)).toBeLessThan(-0.0001);
      expect(Math.abs(trace.at(-1)!)).toBeLessThan(0.0001);
    }
  });
  it.each(["walk", "angry"] as const)(
    "%s alternates flight and planted soles without penetration",
    (action) => {
      const { geometry, mesh, rig } = setup("pikachu");
      const { region, position } = geometry.attributes;
      const sole = Array.from({ length: position.count }, (_, i) => i).filter(
        (i) => region.getX(i) === 3 && position.getY(i) === 0,
      );
      const p = new T.Vector3();
      rig.playAnimation(action);
      let raised = 0,
        landed = 0;
      for (let frame = 0; frame < 90; frame++) {
        rig.update(1 / 60, frame / 60);
        const y = [Infinity, Infinity];
        for (const i of sole) {
          const side = position.getX(i) > 0 ? 0 : 1;
          y[side] = Math.min(y[side], mesh.getVertexPosition(i, p).y);
        }
        expect(Math.min(...y)).toBeCloseTo(0, 6);
        if (Math.max(...y) > 0.06) raised++;
        if (Math.max(...y) < 1e-6) landed++;
        if (frame % 5 === 0) {
          let min = Infinity;
          for (let i = 0; i < position.count; i++) min = Math.min(min, mesh.getVertexPosition(i, p).y);
          expect(min).toBeGreaterThan(-1e-6);
        }
      }
      expect(raised).toBeGreaterThan(6);
      expect(landed).toBeGreaterThan(4);
    },
  );
  it("ears and each tail link lag and settle after an impulse", () => {
    const a = setup("pikachu"),
      b = setup("pikachu");
    a.rig.playAnimation("bounce_happy");
    for (let i = 0; i < 20; i++) for (const r of [a, b]) r.rig.update(0.015, i * 0.015);
    a.rig.playAnimation("idle", 0.15);
    const traces = ["ear_L", "ear_R", "tail_0", "tail_1", "tail_2", "tail_3"].map((n) => ({
      n,
      values: [] as number[],
    }));
    for (let i = 0; i < 140; i++) {
      for (const r of [a, b]) r.rig.update(0.015, 1);
      if (i > 10)
        for (const { n, values } of traces)
          values.push(a.skeleton.getBoneByName(n)!.rotation.z - b.skeleton.getBoneByName(n)!.rotation.z);
    }
    for (const { n, values } of traces) {
      expect(Math.max(...values), n).toBeGreaterThan(0.0001);
      expect(Math.min(...values), n).toBeLessThan(-0.0001);
      expect(Math.abs(values.at(-1)!), n).toBeLessThan(0.0001);
    }
  });
  it("regenerates world-space branches, damps effects and releases buffers", () => {
    const { rig } = setup("pikachu");
    const bolt = new Thunderbolt(),
      camera = cameraForPet();
    const { geometry, material } = bolt.mesh;
    const done = [geometry, material].map((r) => vi.spyOn(r, "dispose"));
    function sample(t: number, reduced = false) {
      bolt.update(rig, camera, t, reduced);
      const p = geometry.attributes.position;
      expect(geometry.drawRange.count).toBeLessThanOrEqual(p.count);
      const verts = Array.from(p.array.slice(0, geometry.drawRange.count * 3));
      const z = verts.filter((_, i) => i % 3 === 2);
      expect(Math.max(...z) - Math.min(...z)).toBeGreaterThan(1);
      return verts;
    }
    expect(replayHz).toBeLessThan(3);
    expect(replayHz).toBeGreaterThanOrEqual(2.2);
    const a = sample(0.91);
    expect(sample(0.91)).toEqual(a);
    // Four billboards and a 72-segment shockwave precede the first fork.
    const branch = (v: number[]) => v.slice((4 + 72) * 18, (4 + 72 + 24) * 18);
    expect(branch(sample(0.99))).toEqual(branch(a));
    const b = sample(1.11);
    expect(branch(b)).not.toEqual(branch(a));
    expect(b.length).not.toBe(a.length);
    const power = material.uniforms.power.value;
    sample(1.11, true);
    expect(material.uniforms.power.value).toBeLessThan(power);
    bolt.dispose();
    bolt.dispose();
    done.forEach((spy) => expect(spy).toHaveBeenCalledTimes(1));
  });
  it.each([true, false])("limits the impulse to 140ms, reduced=%s", (reduced) => {
    const player = new Player(setup("pikachu").rig),
      camera = cameraForPet();
    const x = camera.position.x,
      shifts: number[] = [];
    const renderer = { render: () => shifts.push(camera.position.x - x) } as unknown as T.WebGLRenderer;
    player.reduced = reduced;
    player.cast();
    for (const dt of [0.61, 0.06, 0.12]) player.render(renderer, camera, dt);
    expect(shifts[0]).toBe(0);
    expect(shifts[1] === 0).toBe(reduced);
    expect(shifts[2]).toBe(0);
    expect(camera.position.x).toBe(x);
    player.dispose();
  });
});
