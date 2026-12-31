// In-memory glTF 2.0 triangle shared by Vitest and the browser file-picker smoke test.
export function triangleGlb({ empty = false, uri = "", image = new Uint8Array() } = {}) {
  // prettier-ignore
  const floats = new Float32Array([
    1,-1,2, 3,-1,2, 2,1,2, // positions
    0,0,0, 0,0,0, 0,.15,0, // smile target
    0,1, // time
    0,0,0, 1,0,0, // stride
    0,0,0, 0,0,0, // idle
    0,0, 1,0, .5,1 // UV
  ]);
  const size = floats.byteLength + image.length;
  const json = {
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: empty ? [] : [0, 1, 2, 3] }],
    nodes: [
      { name: "body", mesh: 0 },
      { name: "head", translation: [2, 1, 2] },
      { name: "socket_tail", translation: [3, 0, 1] },
      { name: "wink" },
    ],
    meshes: [
      {
        primitives: [{ attributes: { POSITION: 0, TEXCOORD_0: 5 }, targets: [{ POSITION: 1 }], material: 0 }],
        weights: [0],
        extras: { targetNames: ["Smile"] },
      },
    ],
    materials: [image.length ? { pbrMetallicRoughness: { baseColorTexture: { index: 0 } } } : {}],
    images: image.length ? [{ bufferView: 6, mimeType: "image/png" }] : [],
    textures: image.length ? [{ source: 0 }] : [],
    buffers: [{ byteLength: size, uri: uri || undefined }],
    bufferViews: [
      [0, 36],
      [36, 36],
      [72, 8],
      [80, 24],
      [104, 24],
      [128, 24],
      ...(image.length ? [[152, image.length]] : []),
    ].map(([byteOffset, byteLength]) => ({ buffer: 0, byteOffset, byteLength })),
    accessors: [
      { count: 3, type: "VEC3", min: [1, -1, 2], max: [3, 1, 2] },
      { count: 3, type: "VEC3", min: [0, 0, 0], max: [0, 0.15, 0] },
      { count: 2, type: "SCALAR", min: [0], max: [1] },
      { count: 2, type: "VEC3" },
      { count: 2, type: "VEC3" },
      { count: 3, type: "VEC2" },
    ].map((a, bufferView) => ({ ...a, componentType: 5126, bufferView })),
    animations: ["Stride", "Idle"].map((name, i) => ({
      name,
      samplers: [{ input: 2, output: 3 + i }],
      channels: [{ sampler: 0, target: { node: 0, path: "translation" } }],
    })),
  };
  const contents = new TextEncoder().encode(JSON.stringify(json));
  const align = (n: number) => Math.ceil(n / 4) * 4;
  const n = align(contents.length),
    bytes = new ArrayBuffer(28 + n + align(size));
  new Uint32Array(bytes, 0, 5).set([0x46546c67, 2, bytes.byteLength, n, 0x4e4f534a]);
  new Uint8Array(bytes, 20, n).fill(32).set(contents);
  new Uint32Array(bytes, 20 + n, 2).set([align(size), 0x004e4942]);
  new Float32Array(bytes, 28 + n, floats.length).set(floats);
  new Uint8Array(bytes, 28 + n + floats.byteLength).set(image);
  return bytes;
}
