import * as T from "three";
import { GLTFLoader, type GLTF } from "three/addons/loaders/GLTFLoader.js";
import { validateGlb, validateManifest, type GlbPack } from "./packManifest";
import {
  actions,
  expressions,
  type IPetRig,
  type PetAnimationState,
  type PetExpression,
  type Socket,
} from "./types";

const aliases: Partial<Record<PetAnimationState, string[]>> = {
  idle: ["stand", "rest", "breathing"],
  walk: ["walking", "run"],
  bounce_happy: ["jump", "bounce"],
  petted: ["pet"],
  sleepy: ["yawn"],
  sleep: ["sleeping"],
  angry: ["stomp"],
  surprised: ["surprise"],
  cast_primary: ["attack", "cast"],
  cast_secondary: ["attack2"],
  peek_cursor: ["look"],
};
const key = (s: string) => s.toLowerCase().replace(/[ _.-]/g, "");
const clamp = T.MathUtils.clamp;

function release(scenes: T.Group[], textures: Set<T.Texture>, originals: T.Material[] = []) {
  const resources = new Set<T.BufferGeometry | T.Material | T.Skeleton>();
  function collect(mat: T.Material) {
    resources.add(mat);
    for (const value of Object.values(mat)) if (value instanceof T.Texture) textures.add(value);
  }
  originals.forEach(collect);
  for (const scene of scenes)
    scene.traverse((o) => {
      if (o instanceof T.SkinnedMesh) resources.add(o.skeleton);
      if (o instanceof T.Mesh || o instanceof T.Line || o instanceof T.Points) {
        resources.add(o.geometry);
        for (const mat of [o.material].flat()) collect(mat);
      }
    });
  const images = new Set<unknown>();
  for (const t of textures) {
    images.add(t.image);
    t.dispose();
  }
  for (const image of images)
    if (typeof ImageBitmap !== "undefined" && image instanceof ImageBitmap) image.close();
  for (const r of resources) r.dispose();
  textures.clear();
}

export class GlbPetRig implements IPetRig {
  readonly root = new T.Group();
  readonly renderMode = "glb";
  readonly petId: string;
  readonly warnings: string[] = [];
  private meshes: T.Mesh[] = [];
  get hitColliderMeshes() {
    return this.meshes.filter((mesh) => {
      for (let p: T.Object3D | null = mesh; p; p = p.parent) if (!p.visible) return false;
      return true;
    });
  }
  readonly height: number;
  private nodes = new Map<string, T.Object3D>();
  private mixer: T.AnimationMixer;
  private clips = new Map<PetAnimationState, T.AnimationClip>();
  private active?: T.AnimationAction;
  private faces = new Map<PetExpression, ((on: boolean) => void)[]>();
  private expression: PetExpression = "neutral";
  private glow = new Map<T.MeshToonMaterial | T.MeshBasicMaterial, T.Color>();
  private originals = new Map<T.MeshStandardMaterial, T.MeshToonMaterial>();
  private gaze = new T.Euler();
  private aim = new T.Vector2();
  private head?: T.Object3D;
  private original = new T.Quaternion();
  private fallback: Record<Socket, T.Vector3>;
  private disposed = false;

  static async load({ manifest, bytes }: GlbPack) {
    validateManifest(manifest);
    validateGlb(bytes);
    const textures = new Set<T.Texture>();
    const manager = new T.LoadingManager();
    manager.setURLModifier(() => {
      throw Error("GLB 不允许外部资源");
    });
    const loader = new GLTFLoader(manager);
    let badImage = false,
      aborted = false;
    // Decode embedded images directly. No network, object URLs or CSP exceptions.
    loader.register((parser) => {
      parser.loadImageSource = async (index) => {
        try {
          const image = parser.json.images[index];
          const data = await parser.getDependency("bufferView", image.bufferView);
          const bitmap = await createImageBitmap(new Blob([data], { type: image.mimeType }), {
            premultiplyAlpha: "none",
          });
          if (aborted) {
            bitmap.close();
            throw Error("已取消");
          }
          const texture = new T.Texture(bitmap);
          texture.needsUpdate = true;
          textures.add(texture);
          return texture;
        } catch (e) {
          badImage = true;
          throw e;
        }
      };
      return { name: "embedded-images" };
    });
    let gltf: GLTF | undefined;
    try {
      gltf = await loader.parseAsync(bytes, "");
      if (badImage) throw Error("纹理解码失败");
      return new GlbPetRig(gltf, manifest, textures);
    } catch (e) {
      aborted = true;
      release(gltf?.scenes ?? [], textures);
      throw Error("GLB 损坏或不受支持 · " + String(e));
    }
  }

  private constructor(
    private asset: GLTF,
    m: GlbPack["manifest"],
    private textures: Set<T.Texture>,
  ) {
    this.petId = m.pack_id;
    const scene = asset.scene;
    this.mixer = new T.AnimationMixer(scene);
    scene.updateMatrixWorld(true);
    const bounds = new T.Box3();
    let hasSurface = false;
    const a = new T.Vector3(),
      b = new T.Vector3(),
      c = new T.Vector3();
    scene.traverseVisible((o) => {
      if (o.name) this.nodes.set(key(o.name), o);
      if (!(o instanceof T.Mesh)) return;
      const g = o.geometry,
        p = g.getAttribute("position");
      if (!p || p.itemSize !== 3 || (g.index?.count ?? p.count) < 3) throw Error("空网格");
      if (g.index)
        for (let i = 0; i < g.index.count; i++) if (g.index.getX(i) >= p.count) throw Error("网格索引越界");
      const count = g.index?.count ?? p.count;
      if (count % 3) throw Error("三角面数据截断");
      const vertex = (i: number, out: T.Vector3) => out.fromBufferAttribute(p, g.index ? g.index.getX(i) : i);
      for (let i = 0; !hasSurface && i < count; i += 3) {
        vertex(i, a);
        hasSurface =
          vertex(i + 1, b)
            .sub(a)
            .cross(vertex(i + 2, c).sub(a))
            .lengthSq() > 0;
      }
      this.meshes.push(o);
      bounds.expandByObject(o, true);
      if (!g.hasAttribute("normal")) g.computeVertexNormals();
    });
    const size = bounds.getSize(new T.Vector3()),
      center = bounds.getCenter(new T.Vector3());
    if (!hasSurface || !size.toArray().every(Number.isFinite) || size.y <= 0) throw Error("空网格或无效高度");
    this.height = m.camera_framing_height * m.scale_multiplier;
    const scale = this.height / size.y;
    if (!Number.isFinite(scale)) throw Error("无法归一化");
    const frame = new T.Group();
    frame.scale.setScalar(scale);
    frame.position.set(-center.x, -bounds.min.y, -center.z).multiplyScalar(scale);
    frame.add(scene);
    this.root.add(frame);
    this.root.updateMatrixWorld(true);
    const { x, y, z } = size.multiplyScalar(scale);
    this.fallback = {
      head: new T.Vector3(0, 0.86 * y, 0),
      mouth: new T.Vector3(0, 0.59 * y, 0.5 * z),
      cheek_l: new T.Vector3(0.29 * x, 0.62 * y, 0.39 * z),
      cheek_r: new T.Vector3(-0.29 * x, 0.62 * y, 0.39 * z),
      core: new T.Vector3(0, 0.42 * y, 0),
      tail: new T.Vector3(0.36 * x, 0.26 * y, -0.5 * z),
    };
    this.head = this.nodes.get("head");
    if (this.head) this.original.copy(this.head.quaternion);
    const missing = [];
    const byName = new Map(asset.animations.map((clip) => [key(clip.name), clip]));
    for (const action of actions) {
      const names = [m.animation_map[action], action, ...(aliases[action] ?? [])];
      const clip = names.map((n) => (n ? byName.get(key(n)) : undefined)).find((c) => c !== undefined);
      if (clip && clip.tracks.length && clip.validate()) this.clips.set(action, clip);
      else missing.push(action);
    }
    if (missing.length)
      this.warnings.push(
        "缺少动作 " + missing.join("、") + (this.clips.has("idle") ? "，回退 idle" : "，使用静态 idle"),
      );
    const absent = [];
    for (const expr of expressions) {
      const name = m.expression_map[expr] ?? expr;
      const handlers: ((on: boolean) => void)[] = [];
      for (const mesh of this.meshes) {
        const index = mesh.morphTargetDictionary?.[name],
          weights = mesh.morphTargetInfluences;
        if (weights && typeof index === "number")
          handlers.push((on) => {
            weights[index] = Number(on);
          });
      }
      const node = this.nodes.get(key(name));
      // Never let a mapped expression hide the entire character.
      if (
        node &&
        node !== scene &&
        !(node instanceof T.Bone) &&
        this.meshes.some((mesh) => !node.getObjectById(mesh.id))
      ) {
        handlers.push((on) => {
          node.visible = on;
        });
      }
      if (handlers.length) this.faces.set(expr, handlers);
      else absent.push(expr);
    }
    if (absent.length) this.warnings.push("缺少表情 " + absent.join("、") + "，使用默认面容");
    // Match the stage's toon response. PBR would also allocate a renderer-wide
    // DFG lookup texture that outlives a pet in Three r188.
    const toon = (m: T.Material) => {
      if (m instanceof T.MeshBasicMaterial) this.glow.set(m, m.color.clone());
      if (!(m instanceof T.MeshStandardMaterial)) return m;
      const existing = this.originals.get(m);
      if (existing) return existing;
      const t = new T.MeshToonMaterial({
        name: m.name,
        color: m.color,
        map: m.map,
        alphaMap: m.alphaMap,
        alphaTest: m.alphaTest,
        normalMap: m.normalMap,
        normalScale: m.normalScale,
        aoMap: m.aoMap,
        aoMapIntensity: m.aoMapIntensity,
        emissive: m.emissive,
        emissiveMap: m.emissiveMap,
        emissiveIntensity: m.emissiveIntensity,
        side: m.side,
        vertexColors: m.vertexColors,
        transparent: m.transparent,
        opacity: m.opacity,
        depthWrite: m.depthWrite,
      });
      this.originals.set(m, t);
      this.glow.set(t, t.emissive.clone());
      return t;
    };
    for (const mesh of this.meshes)
      mesh.material = Array.isArray(mesh.material) ? mesh.material.map(toon) : toon(mesh.material);
    this.playAnimation("idle");
    this.setExpression("neutral");
    if (
      !this.hitColliderMeshes.some((mesh) => [mesh.material].flat().some((m) => m.visible && m.opacity > 0))
    )
      throw Error("缺少可见网格");
  }
  playAnimation(state: PetAnimationState, crossFadeSec = 0.23) {
    const clip = this.clips.get(state) ?? this.clips.get("idle");
    if (this.active?.getClip() === clip) return;
    const duration = clamp(crossFadeSec, 0.15, 0.35);
    this.active?.fadeOut(duration);
    const next = clip ? this.mixer.clipAction(clip).reset().play() : undefined;
    if (this.active) next?.fadeIn(duration);
    this.active = next;
  }
  setExpression(expr: PetExpression) {
    this.expression = this.faces.has(expr) ? expr : "neutral";
    this.applyFace();
  }
  private applyFace() {
    for (const [name, handlers] of this.faces) for (const set of handlers) set(name === this.expression);
  }
  setLookAtTarget(x: number, y: number) {
    this.aim.set(clamp(x, -1, 1), clamp(y, -1, 1)).multiplyScalar(Math.PI / 15);
  }
  setChargeIntensity(level: number) {
    for (const [m, c] of this.glow)
      (m instanceof T.MeshBasicMaterial ? m.color : m.emissive).copy(c).addScalar(0.38 * clamp(level, 0, 1));
  }
  getSocketWorldPosition(socket: Socket, out: T.Vector3) {
    if (this.disposed || !Object.hasOwn(this.fallback, socket)) return false;
    const node = this.nodes.get(key("socket_" + socket)) ?? this.nodes.get(key(socket));
    if (node) node.getWorldPosition(out);
    else this.root.localToWorld(out.copy(this.fallback[socket]));
    return true;
  }
  update(dt: number, _elapsed: number) {
    if (this.disposed) return;
    if (this.head) this.head.quaternion.copy(this.original);
    this.mixer.update(dt);
    this.applyFace();
    if (this.head) {
      this.original.copy(this.head.quaternion);
      this.gaze.x = T.MathUtils.damp(this.gaze.x, this.aim.y, 9, dt);
      this.gaze.y = T.MathUtils.damp(this.gaze.y, this.aim.x, 9, dt);
      this.head.quaternion.multiply(new T.Quaternion().setFromEuler(this.gaze));
    }
    this.root.updateMatrixWorld(true);
    for (const mesh of this.meshes) if (mesh instanceof T.SkinnedMesh) mesh.boundingSphere = null;
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.mixer.stopAllAction();
    this.mixer.uncacheRoot(this.asset.scene);
    release(this.asset.scenes, this.textures, [...this.originals.keys()]);
    this.originals.clear();
    this.root.removeFromParent();
    this.root.clear();
    this.meshes.length = 0;
    this.faces.clear();
    this.glow.clear();
    this.nodes.clear();
  }
}
