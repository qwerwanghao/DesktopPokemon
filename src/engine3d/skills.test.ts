import * as T from "three";
import { describe, it, expect, vi } from "vitest";
import { skills, lifetime } from "./skills";
import { Player, cameraForPet } from "./player";
import { createRig } from "./rig";
import { replayHz } from "./thunderbolt";

describe.each(skills)("%s", (id) => {
  it("stays within peak submission bounds and attenuates without replaying", () => {
    const player = new Player(
      createRig(
        ["quick_attack", "thunder_wave", "thunderbolt"].includes(id) ? "pikachu" : "gengar",
        new T.Texture(),
      ),
    );
    const camera = cameraForPet();
    const renderer = { render: vi.fn() } as unknown as T.WebGLRenderer;
    const power: number[] = [];
    player.setPointer(3, -4);
    expect(player.cursor.toArray()).toEqual([1, 1]);
    for (const reduced of [false, true]) {
      player.reduced = reduced;
      expect(player.cast(id)).toBe(true);
      expect(player.cast(id)).toBe(false);
      const effect = player.scene.children.find((o) => o instanceof T.Mesh) as T.Mesh<
        T.BufferGeometry,
        T.ShaderMaterial
      >;
      const released = [effect.geometry, effect.material].map((o) => vi.spyOn(o, "dispose"));
      for (let i = 0; i < lifetime(id) * 30 - 1; i++) {
        player.render(renderer, camera, 1 / 30);
        expect(effect.visible).toBe(true);
        let calls = 0,
          tris = 0;
        player.scene.traverseVisible((o) => {
          if (!(o instanceof T.Mesh)) return;
          calls++;
          const g = o.geometry;
          const n = g.index?.count ?? g.attributes.position.count;
          if (Number.isFinite(g.drawRange.count)) expect(g.drawRange.count).toBeLessThanOrEqual(n);
          tris += Math.min(g.drawRange.count, n) / 3;
        });
        expect(calls).toBeLessThanOrEqual(12);
        expect(tris).toBeLessThanOrEqual(50000);
        expect(effect.geometry.attributes.position.array.every(Number.isFinite)).toBe(true);
        if (i === 23) power.push(effect.material.uniforms.power.value);
        expect(player.rig.root.position.length()).toBeLessThan(1e-6);
      }
      player.render(renderer, camera, 0.1);
      expect(player.active).toBe(false);
      expect(effect.parent).toBeNull();
      player.clearEffects();
      for (const spy of released) expect(spy).toHaveBeenCalledTimes(1);
    }
    expect(power[0]).toBeGreaterThan(power[1]);
    expect(power[1]).toBeGreaterThan(0);
    player.dispose();
  });
  it("cancels immediately and disposes the active pass exactly once", () => {
    const player = new Player(createRig("gengar", new T.Texture()));
    player.cast(id);
    const effect = player.scene.children.find((o) => o instanceof T.Mesh) as T.Mesh<
      T.BufferGeometry,
      T.ShaderMaterial
    >;
    const resources: (T.Texture | T.BufferGeometry | T.Material)[] = [effect.geometry, effect.material];
    if (id === "quick_attack") {
      const renderer = { domElement: { width: 320, height: 320 }, copyFramebufferToTexture: vi.fn() };
      effect.onBeforeRender(
        renderer as unknown as T.WebGLRenderer,
        player.scene,
        cameraForPet(),
        effect.geometry,
        effect.material,
        new T.Group(),
      );
      resources.push(effect.material.uniforms.silhouette.value);
      expect(renderer.copyFramebufferToTexture).toHaveBeenCalledOnce();
    }
    const release = resources.map((o) => vi.spyOn(o, "dispose"));
    player.clearEffects();
    expect(player.active).toBe(false);
    player.dispose();
    player.dispose();
    for (const spy of release) expect(spy).toHaveBeenCalledTimes(1);
  });
});
it("limits bolt topology refresh and bounds the densest branch batch", () => {
  expect(replayHz).toBeLessThan(3);
  const player = new Player(createRig("pikachu", new T.Texture()));
  player.cast("thunderbolt");
  const mesh = player.scene.children.find((o) => o instanceof T.Mesh) as T.Mesh;
  const body = (player.rig.hitColliderMeshes[0] as T.SkinnedMesh).geometry;
  expect(mesh.geometry.attributes.position.count / 3 + (2 * body.index!.count) / 3).toBeLessThanOrEqual(
    50000,
  );
  player.dispose();
});
