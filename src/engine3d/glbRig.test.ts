import { it, expect, vi } from "vitest";
import * as T from "three";
import { triangleGlb } from "../../scripts/m2-glb-fixture";
import { GlbPetRig } from "./glbRig";
import { maxGlbBytes, previewManifest, type GlbPack } from "./packManifest";
import { createRig } from "./rig";
import { Player } from "./player";
import { sockets } from "./types";

function fixture(): GlbPack {
  const manifest = previewManifest("demo.glb");
  manifest.animation_map = { walk: "Stride" };
  manifest.expression_map = { happy: "Smile", surprised: "wink" };
  manifest.scale_multiplier = 1.2;
  return { manifest, bytes: triangleGlb() };
}
it("normalizes a real binary GLB, tracks sockets and releases shared GPU resources once", async () => {
  const rig = await GlbPetRig.load(fixture());
  const box = new T.Box3().setFromObject(rig.root, true);
  expect(box.min.y).toBeCloseTo(0);
  expect(box.max.y).toBeCloseTo(3);
  expect(box.getCenter(new T.Vector3()).toArray()).toEqual([0, 1.5, 0]);
  expect(rig.warnings.join()).toContain("回退 idle");
  expect(rig.warnings.join()).toContain("缺少表情");
  expect(rig.hitColliderMeshes).toHaveLength(1);
  const ray = new T.Raycaster(new T.Vector3(0, 1, 4), new T.Vector3(0, 0, -1));
  expect(ray.intersectObjects(rig.hitColliderMeshes, false)).toHaveLength(1);
  const p = new T.Vector3();
  rig.root.position.x += 1;
  for (const socket of sockets) {
    expect(rig.getSocketWorldPosition(socket, p)).toBe(true);
    expect(p.toArray().every(Number.isFinite)).toBe(true);
  }
  rig.getSocketWorldPosition("tail", p);
  expect(p.toArray()).toEqual([2.5, 1.5, -1.5]);
  const mesh = rig.hitColliderMeshes[0],
    material = mesh.material as T.MeshToonMaterial;
  material.map = material.emissiveMap = new T.Texture();
  const resources = [mesh.geometry, material, material.map].map((r) => vi.spyOn(r, "dispose"));
  rig.setChargeIntensity(2);
  expect(material.emissive.r).toBeGreaterThan(0);
  rig.dispose();
  rig.dispose();
  for (const spy of resources) expect(spy).toHaveBeenCalledTimes(1);
  expect(rig.root.children).toHaveLength(0);
  expect(rig.getSocketWorldPosition("tail", p)).toBe(false);
});
it("crossfades mapped clips back to idle and applies morphs, named expressions and bounded gaze", async () => {
  const rig = await GlbPetRig.load(fixture());
  const mesh = rig.hitColliderMeshes[0];
  rig.playAnimation("walk", 0);
  rig.update(0.075, 0.075);
  expect(mesh.position.x).toBeCloseTo(0.0375);
  rig.update(0.075, 0.15);
  expect(mesh.position.x).toBeCloseTo(0.15);
  rig.playAnimation("charge", 1);
  rig.update(0.175, 0.325);
  expect(mesh.position.x).toBeCloseTo(0.1625);
  rig.update(0.175, 0.5);
  expect(mesh.position.x).toBeCloseTo(0);
  rig.setExpression("happy");
  expect(mesh.morphTargetInfluences![0]).toBe(1);
  rig.setExpression("surprised");
  expect(mesh.morphTargetInfluences![0]).toBe(0);
  expect(rig.root.getObjectByName("wink")!.visible).toBe(true);
  rig.setExpression("angry");
  expect(rig.root.getObjectByName("wink")!.visible).toBe(false);
  rig.setLookAtTarget(10, -10);
  for (let i = 0; i < 3; i++) rig.update(1, i);
  const head = rig.root.getObjectByName("head")!;
  expect(head.rotation.y).toBeCloseTo(Math.PI / 15);
  expect(head.rotation.x).toBeCloseTo(-Math.PI / 15);
  rig.dispose();
});
it("rejects malformed and incompatible packs without detaching the current pet", async () => {
  const previous = createRig("pikachu", new T.Texture());
  const player = new Player(previous);
  const { manifest, bytes } = fixture();
  const cases: [GlbPack, RegExp][] = [
    [{ manifest, bytes: new ArrayBuffer(6) }, /魔数/],
    [{ manifest, bytes: bytes.slice(0, 32) }, /损坏/],
    [{ manifest, bytes: new ArrayBuffer(maxGlbBytes + 1) }, /25 MiB/],
    [{ manifest, bytes: triangleGlb({ empty: true }) }, /空网格/],
    [{ manifest, bytes: triangleGlb({ uri: "https://invalid.example/remote.bin" }) }, /外部 URI/],
    [{ manifest: { ...manifest, min_app_version: "0.10.0" }, bytes }, /版本不兼容/],
    [{ manifest: { ...manifest, pack_version: "0.1.0-02" }, bytes }, /SemVer/],
    [{ manifest: { ...manifest, soul_path: "..\\outside.md" }, bytes }, /路径/],
    [{ manifest: { ...manifest, glb_path: "C:/x.glb" }, bytes }, /路径/],
  ];
  for (const [pack, msg] of cases) {
    await expect(player.switchGlb(pack)).rejects.toThrow(msg);
    expect(player.rig).toBe(previous);
    expect(previous.root.parent).toBe(player.scene);
    expect(previous.root.children.length).toBeGreaterThan(0);
  }
  const pending = player.switchGlb(fixture());
  player.switchPet("pikachu");
  expect(await pending).toBeUndefined();
  expect(player.rig).toBe(previous);
  await player.switchGlb(fixture());
  expect(player.rig.renderMode).toBe("glb");
  expect(previous.root.children).toHaveLength(0);
  const valid = player.rig;
  await expect(player.switchGlb(cases[0][0])).rejects.toThrow();
  expect(player.rig).toBe(valid);
  player.dispose();
});
