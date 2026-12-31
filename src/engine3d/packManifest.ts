import { version } from "../../package.json";
import { actions, expressions, type PetPackManifest } from "./types";

export const maxGlbBytes = 25 * 1024 * 1024;
export type GlbPack = { manifest: PetPackManifest; bytes: ArrayBuffer };

export function previewManifest(name: string): PetPackManifest {
  return {
    pack_id: "local-preview",
    display_name: name,
    pack_version: "1.0.0",
    min_app_version: version,
    render_mode: "glb",
    glb_path: name,
    soul_path: "soul.md",
    scale_multiplier: 1,
    camera_framing_height: 2.5,
    expression_map: {},
    animation_map: {},
    skill_bindings: { primary: "thunderbolt", secondary: "none", utility: "none" },
    signature_colors: { primary: "#ffda33", accent: "#78eeff", outline: "#402a16" },
  };
}

function semver(s: string) {
  const m =
    /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*))?(?:\+[a-zA-Z0-9-]+(?:\.[a-zA-Z0-9-]+)*)?$/.exec(
      s,
    );
  if (!m || m[0] !== s || m[4]?.split(".").some((x) => /^0\d+$/.test(x))) throw Error("无效 SemVer");
  return { core: m.slice(1, 4).map((x) => BigInt(x)), pre: m[4]?.split(".") };
}
function compatible(current: string, min: string) {
  const a = semver(current),
    b = semver(min);
  for (let i = 0; i < 3; i++) if (a.core[i] !== b.core[i]) return a.core[i] > b.core[i];
  if (!a.pre || !b.pre) return !a.pre;
  for (let i = 0; i < b.pre.length; i++) {
    const x = a.pre[i],
      y = b.pre[i];
    if (x === y) continue;
    if (!x) return false;
    const n = /^\d+$/;
    if (n.test(x) && n.test(y)) return BigInt(x) > BigInt(y);
    return n.test(x) === n.test(y) ? x > y : n.test(y);
  }
  return true;
}
function path(s: string) {
  if (!s || s.split(/[\\/]/).some((p) => !p || /[. ]$|[:\0]/.test(p))) throw Error("拒绝路径穿越或非法路径");
}
export function validateManifest(m: PetPackManifest) {
  if (!/^[a-zA-Z0-9_-][\w.-]*$/.test(m.pack_id) || m.pack_id.endsWith(".") || !m.display_name?.trim())
    throw Error("宠物标识或名称无效");
  semver(m.pack_version);
  if (!compatible(version, m.min_app_version)) throw Error("版本不兼容，最低要求 " + m.min_app_version);
  if (m.render_mode !== "glb" || !m.glb_path?.toLowerCase().endsWith(".glb")) throw Error("需要 glb_path");
  path(m.glb_path);
  path(m.soul_path);
  const h = m.scale_multiplier * m.camera_framing_height;
  if (!(h > 0 && m.scale_multiplier > 0 && Number.isFinite(h))) throw Error("无效比例或构图高度");
  const { primary, secondary, utility } = m.skill_bindings;
  const colors = m.signature_colors;
  if (
    [primary, secondary, utility].some((s) => !s?.trim()) ||
    [colors.primary, colors.accent, colors.outline].some((s) => !/^#[\da-f]{6}$/i.test(s)) ||
    Object.entries(m.animation_map).some(([k, v]) => !actions.some((x) => x === k) || !v.trim()) ||
    Object.entries(m.expression_map).some(([k, v]) => !expressions.some((x) => x === k) || !v.trim())
  )
    throw Error("映射、技能或颜色无效");
}

// Reject foreign resource requests before GLTFLoader resolves dependencies.
export function validateGlb(bytes: ArrayBuffer) {
  if (bytes.byteLength > maxGlbBytes) throw Error("GLB 超过 25 MiB");
  const view = new DataView(bytes);
  if (view.byteLength < 4 || view.getUint32(0, true) !== 0x46546c67) throw Error("GLB 魔数错误");
  if (
    view.byteLength < 20 ||
    view.getUint32(4, true) !== 2 ||
    view.getUint32(8, true) !== view.byteLength ||
    view.getUint32(16, true) !== 0x4e4f534a
  )
    throw Error("GLB 头损坏或版本错误");
  const end = 20 + view.getUint32(12, true);
  if (end > view.byteLength || end % 4) throw Error("GLB 清单长度错误");
  const doc = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes.slice(20, end)));
  if (doc.asset?.version !== "2.0") throw Error("只支持 glTF 2.0");
  for (const r of [...(doc.buffers ?? []), ...(doc.images ?? [])])
    if (r.uri !== undefined) throw Error("仅支持 GLB 内嵌资源，禁止外部 URI");
  if (doc.buffers?.length) {
    if (
      doc.buffers.length !== 1 ||
      end + 8 > view.byteLength ||
      view.getUint32(end + 4, true) !== 0x004e4942 ||
      view.getUint32(end, true) + end + 8 !== view.byteLength ||
      doc.buffers[0].byteLength > view.getUint32(end, true)
    )
      throw Error("GLB 二进制块损坏");
  }
  const nodes = doc.nodes ?? [];
  const visiting = new Set<number>(),
    done = new Set<number>();
  function visit(i: number) {
    if (done.has(i)) return;
    if (!nodes[i] || visiting.has(i)) throw Error("GLB 节点无效或存在循环");
    visiting.add(i);
    for (const child of nodes[i].children ?? []) visit(child);
    visiting.delete(i);
    done.add(i);
  }
  nodes.forEach((_: unknown, i: number) => visit(i));
  for (const v of doc.bufferViews ?? []) {
    const start = v.byteOffset ?? 0;
    if (
      !Number.isSafeInteger(start) ||
      start < 0 ||
      !Number.isSafeInteger(v.byteLength) ||
      v.byteLength < 1 ||
      v.buffer !== 0 ||
      !doc.buffers?.length ||
      start + v.byteLength > doc.buffers[0].byteLength
    )
      throw Error("GLB 数据视图越界");
  }
  for (const a of doc.accessors ?? []) {
    if (!Number.isSafeInteger(a.count) || a.count <= 0 || a.count > maxGlbBytes)
      throw Error("GLB 顶点数据长度错误");
  }
}
