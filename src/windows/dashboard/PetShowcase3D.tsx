import { useLayoutEffect, useRef, useState } from "react";
import * as T from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { Player, cameraForPet } from "../../engine3d/player";
import { createRig } from "../../engine3d/rig";
import { petLabels, type PetId } from "../../engine3d/types";
import { petPackLoadGlb } from "../../ipc";
import { PetAvatar } from "../shared/icons";

// The plinth and its contact shadow share the orbit camera with the rig.
function plinth(el: HTMLElement) {
  const style = getComputedStyle(el);
  const face = document.createElement("canvas");
  face.width = face.height = 512;
  const ctx = face.getContext("2d")!;
  const glow = ctx.createRadialGradient(256, 256, 0, 256, 256, 256);
  glow.addColorStop(0, style.getPropertyValue("--halo"));
  glow.addColorStop(0.21, style.getPropertyValue("--halo"));
  glow.addColorStop(0.75, style.getPropertyValue("--habitat"));
  glow.addColorStop(0.99, "white");
  ctx.fillStyle = glow;
  ctx.fillRect(0, 0, 512, 512);
  // A diffuse footprint anchors both feet without adding shadow-map passes.
  const shade = ctx.createRadialGradient(256, 256, 0, 256, 256, 124);
  shade.addColorStop(0, "rgba(53,35,27,.35)");
  shade.addColorStop(1, "rgba(53,35,27,0)");
  ctx.fillStyle = shade;
  ctx.fillRect(0, 0, 512, 512);
  const texture = new T.CanvasTexture(face);
  texture.colorSpace = T.SRGBColorSpace;
  const rim = new T.MeshStandardMaterial({ color: style.getPropertyValue("--habitat").trim() });
  const top = new T.MeshBasicMaterial({ map: texture });
  const disk = new T.Mesh(new T.CylinderGeometry(1.42, 1.39, 0.095, 96), [rim, top, rim]);
  disk.position.y = -0.065;
  return {
    disk,
    dispose() {
      disk.geometry.dispose();
      texture.dispose();
      top.dispose();
      rim.dispose();
    },
  };
}
export default function PetShowcase3D({ pet, pack }: { pet: PetId; pack?: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [error, fail] = useState("");
  const [notice, notify] = useState("");
  useLayoutEffect(() => {
    const el = ref.current!;
    const context = el.getContext("webgl2", { alpha: true, antialias: true });
    if (!context) {
      fail("当前设备无法使用 WebGL 2");
      return;
    }
    const renderer = new T.WebGLRenderer({ canvas: el, context, alpha: true, antialias: true });
    const camera = cameraForPet(),
      orbit = new OrbitControls(camera, el);
    orbit.enablePan = orbit.enableZoom = false;
    orbit.minPolarAngle = orbit.maxPolarAngle = Math.PI / 2 - 0.09;
    orbit.target.set(0, 1.23, 0);
    camera.position.set(0.62, 1.8, 6);
    const player = new Player(createRig(pet)),
      floor = plinth(el);
    player.scene.add(floor.disk);
    const reduce = matchMedia("(prefers-reduced-motion: reduce)");
    let frame = 0,
      last = 0,
      dirty = true;
    function invalidate() {
      dirty = true;
    }
    function draw(now: number) {
      if (dirty || (!reduce.matches && now - last >= 1000 / 30 - 1)) {
        player.render(renderer, camera, reduce.matches ? 0 : Math.min(0.1, (now - last) / 1000));
        dirty = false;
        last = now;
      }
      frame = requestAnimationFrame(draw);
    }
    function key(e: KeyboardEvent) {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      camera.position
        .sub(orbit.target)
        .applyAxisAngle(camera.up, e.key === "ArrowLeft" ? -0.3 : 0.3)
        .add(orbit.target);
      orbit.update();
    }
    const observer = new ResizeObserver(() => {
      const w = el.clientWidth,
        h = el.clientHeight;
      if (!w || !h) return;
      renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.zoom = Math.min(0.94, 0.92 * camera.aspect);
      camera.updateProjectionMatrix();
      orbit.update();
      invalidate();
    });
    observer.observe(el);
    orbit.addEventListener("change", invalidate);
    el.addEventListener("keydown", key);
    if (pack)
      void player
        .switchGlb(petPackLoadGlb(pack))
        .then((result) => {
          if (result) {
            notify(result.warnings.join("。"));
            invalidate();
          }
        })
        .catch(() => notify("无法载入外观，已保留内置模型"));
    frame = requestAnimationFrame(draw);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      el.removeEventListener("keydown", key);
      orbit.removeEventListener("change", invalidate);
      orbit.dispose();
      floor.dispose();
      player.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
    };
  }, [pet, pack]);
  return error ? (
    <div className="fallback">
      <PetAvatar pet={pet} size={116} />
      {error}
    </div>
  ) : (
    <>
      <canvas
        tabIndex={0}
        aria-label={petLabels[pet] + "，拖动或使用左右方向键旋转"}
        data-pet={pet}
        ref={ref}
      />
      {notice && <small role="status">{notice}</small>}
    </>
  );
}
