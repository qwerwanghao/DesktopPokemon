import * as T from "three";
import { afterEach, describe, it, expect, vi } from "vitest";
import { names } from "./geometry";
import { createRig } from "./rig";
import { pets, type PetId, actions, expressions, sockets, type IPetRig } from "./types";
import { Thunderbolt } from "./thunderbolt";
import { cameraForPet } from "./player";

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
    const ear = skeleton.getBoneByName("ear_L")!;
    rig.playAnimation("sleep", 0);
    rig.update(0.075, 1);
    expect(ear.rotation.z).toBeCloseTo(-0.255);
    rig.playAnimation("surprised", 1);
    rig.update(0, 1);
    expect(ear.rotation.z).toBeCloseTo(-0.255);
    rig.update(0.35, 1);
    expect(ear.rotation.z).toBeCloseTo(0.25);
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
      expect(head.rotation.y).toBeCloseTo((sign * Math.PI) / 15);
      expect(head.rotation.x).toBeCloseTo((-sign * Math.PI) / 15);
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
    expect(tris).toBe(2 * base);
    expect(tris).toBeLessThanOrEqual(50000);
    expect(calls).toBeLessThanOrEqual(12);
  });
  it("releases every owned geometry, material and texture exactly once", () => {
    const { rig, atlas, geometry, skeleton } = setup(pet);
    const bolt = new Thunderbolt();
    skeleton.computeBoneTexture();
    const materials = rig.root.children.filter((o) => o instanceof T.Mesh).map((o) => o.material);
    expect(materials).toHaveLength(2);
    const counters = [
      geometry,
      atlas,
      skeleton.boneTexture!,
      ...materials,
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
