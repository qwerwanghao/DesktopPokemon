import { useEffect, useRef, useState } from "react";
import { WebGLRenderer } from "three";
import { angles, offset } from "./angles";
import {
  Player,
  framingCenter as pivot,
  actionLabels,
  cameraForPet,
  defaultFace,
  faceLabels,
} from "../../engine3d/player";
import type { Skill } from "../../engine3d/skills";
import { faceAtlas } from "../../engine3d/face";
import { createRig } from "../../engine3d/rig";
import {
  petLabels,
  type PetId,
  actions,
  expressions,
  type PetAnimationState,
  type PetExpression,
} from "../../engine3d/types";

type Shot = {
  label: string;
  angle?: number[];
  wall?: string;
  action?: PetAnimationState;
  face?: PetExpression;
  target?: number;
  pixelRatio?: number;
  burst?: boolean;
  skill?: Skill;
  time?: number;
};
type Board = { title: string; columns: number; size: number; shots: Shot[] };
const keyTimes: Partial<Record<PetAnimationState, number>> = {
  walk: 0.65,
  angry: 0.3,
  bounce_happy: 0.35,
  surprised: 0.55,
  cast_primary: 0.31,
  cast_secondary: 0.48,
  charge: 0.52,
};
const boards: Record<string, Board> = {
  angles: {
    title: "八向机位",
    columns: 4,
    size: 338,
    shots: Object.entries(angles).map(([label, angle]) => ({ label, angle })),
  },
  silhouette: { title: "剪影", columns: 1, size: 674, shots: [{ label: "正面", wall: "black" }] },
  wallpapers: {
    title: "壁纸融合",
    columns: 3,
    size: 432,
    shots: [
      { label: "深色", wall: "dark" },
      { label: "浅色", wall: "light" },
      { label: "花哨", wall: "pattern" },
    ],
  },
  expressions: {
    title: "表情",
    columns: 4,
    size: 338,
    shots: expressions.map((face) => ({ label: faceLabels[face], face })),
  },
  "actions-vfx": {
    title: "动作与闪电",
    columns: 4,
    size: 300,
    shots: [
      ...actions.map((action) => ({
        label: actionLabels[action],
        action,
        time: keyTimes[action] ?? 0.93,
      })),
      { label: "放电 · 充能", wall: "dark", burst: true, time: 0.48 },
      { label: "放电 · 分支", wall: "dark", burst: true, time: 0.72 },
      { label: "放电 · 火花", wall: "dark", burst: true, angle: [-31, 15], time: 0.94 },
      { label: "放电 · 消散", wall: "dark", burst: true, angle: [37, 9], time: 1.25 },
    ],
  },
  "desktop-sizes": {
    title: "桌面尺寸 · 物理像素 1:1",
    columns: 3,
    size: 406,
    shots: [100, 125, 150].flatMap((dpi) =>
      [160, 200, 240].map((size) => ({
        label: `${size} px × ${dpi}%`,
        target: (size * dpi) / 100,
        pixelRatio: dpi / 100,
        wall: dpi === 125 ? "dark" : "light",
      })),
    ),
  },
};

const gengarActions: Board = {
  title: "动作与幽灵系技能",
  columns: 4,
  size: 300,
  shots: [
    ...boards["actions-vfx"].shots.slice(0, 12),
    { label: "暗影球 · 凝聚", wall: "dark", skill: "shadow_ball", time: 0.42 },
    { label: "暗影球 · 收束", wall: "dark", skill: "shadow_ball", time: 0.63 },
    { label: "暗影球 · 发射", wall: "dark", skill: "shadow_ball", time: 0.85 },
    { label: "暗影球 · 冲击", wall: "dark", skill: "shadow_ball", time: 1.16 },
    { label: "鬼火 · 升腾", wall: "dark", skill: "will_o_wisp", time: 0.46 },
    { label: "鬼火 · 环绕", wall: "dark", skill: "will_o_wisp", time: 1.45 },
    { label: "催眠术 · 起雾", wall: "light", skill: "hypnosis_night_shade", time: 0.63 },
    { label: "黑夜魔影 · 波纹", wall: "light", skill: "hypnosis_night_shade", time: 1.86 },
  ],
};
const gengarAngles: Board = {
  ...boards.angles,
  shots: ["正面", "前左", "左侧", "后左", "背面", "后右", "右侧", "前右"].map((label, i) => ({
    label,
    angle: [i * 45, i > 2 && i < 6 ? 9 : 0],
  })),
};

function inspect(c: CanvasRenderingContext2D, size: number, black: boolean, ghost: boolean) {
  const pixels = c.getImageData(0, 0, size, size).data;
  let low = size,
    high = 0,
    left = size,
    right = 0,
    opaque = 0,
    colour = 0;
  for (let i = 0; i < pixels.length; i += 4) {
    if (pixels[i + 3] < 128) continue;
    const y = Math.floor(i / 4 / size),
      x = (i / 4) % size;
    low = Math.min(low, y);
    high = Math.max(high, y);
    left = Math.min(left, x);
    right = Math.max(right, x);
    opaque++;
    if (ghost ? pixels[i + 2] > 85 && pixels[i + 2] > pixels[i] + 18 : pixels[i] > 150 && pixels[i + 1] > 65)
      colour++;
  }
  if (opaque < size * size * 0.035 || (black ? colour > 0 : colour < opaque * 0.12))
    throw Error("像素校验失败，画面空白或主体着色异常");
  return { height: high - low + 1, margin: Math.min(low, left, size - 1 - high, size - 1 - right) };
}

function renderBoard(board: Board, grid: HTMLDivElement, pet: PetId) {
  const renderer = new WebGLRenderer({ antialias: true, alpha: true });
  const atlas = faceAtlas(pet);
  const results = [];
  const { size } = board;
  try {
    for (const [i, shot] of board.shots.entries()) {
      const canvas = grid.querySelectorAll("canvas")[i];
      const c = canvas.getContext("2d", { willReadFrequently: true })!;
      const camera = cameraForPet();

      // Use a longer lens around the turntable so the rear plate keeps
      // its proportions as it swings towards the camera.
      const turntable = pet === "pikachu" && shot.angle;
      const focus =
        pet === "gengar"
          ? pivot.clone().set(0, 1.29, 0)
          : turntable
            ? pivot.clone().set(0.31, 1.26, -0.29)
            : pivot;
      const distance = turntable
        ? 21
        : shot.target
          ? 5.75
          : shot.burst || shot.skill
            ? 7.2
            : shot.angle || shot.action
              ? 6.65
              : 6.1;
      camera.position.copy(focus).add(offset(shot.angle ?? [0, 0], distance));
      camera.lookAt(focus);
      const player = new Player(createRig(pet, atlas.clone()));
      const black = shot.wall === "black";
      try {
        player.action = shot.action ?? "idle";
        player.face = shot.face ?? defaultFace[player.action] ?? "neutral";
        player.charge = player.action === "charge" ? 1 : 0;
        const dpi = shot.pixelRatio ?? 1;
        renderer.setPixelRatio(dpi);
        renderer.setSize((size + 0.01) / dpi, (size + 0.01) / dpi, false);
        camera.zoom = shot.target
          ? (shot.target * (pet === "pikachu" ? 1.245 : 1.36)) / size
          : turntable
            ? 3
            : 1;
        if (shot.burst || shot.skill) player.cast(shot.skill);
        const time = shot.time ?? 0.93;
        for (let step = 0; step < Math.floor(time * 60); step++) player.advance(1 / 60);
        let lower = 0,
          upper = Infinity;
        for (let pass = 0; pass < 10; pass++) {
          camera.updateProjectionMatrix();
          player.render(renderer, camera, pass === 0 ? time - Math.floor(time * 60) / 60 : 0, black);
          const gl = renderer.getContext();
          if (gl.getError() !== gl.NO_ERROR) throw Error("WebGL error");
          c.clearRect(0, 0, size, size);
          c.drawImage(renderer.domElement, 0, 0);
          const { height, margin } = inspect(c, size, black, pet === "gengar");
          if (shot.target && height !== shot.target) {
            if (pass === 9) throw Error(`尺寸偏差 ${height}/${shot.target}`);
            // Fit the projected ink bounds, keeping a 1:1 canvas pixel grid.
            if (height < shot.target) lower = camera.zoom;
            else upper = camera.zoom;
            camera.zoom =
              lower && Number.isFinite(upper) ? (lower + upper) / 2 : (camera.zoom * shot.target) / height;
            continue;
          }
          if (margin < 2 && !shot.skill) throw Error("画面裁切 " + shot.label);
          const {
            render: { calls, triangles },
            memory: { geometries, textures },
          } = renderer.info;
          if (triangles < 8000 || triangles > 50000 || calls > 12 || !calls) throw Error("超出绘制预算");
          results.push({ label: shot.label, height, margin, calls, triangles, geometries, textures });
          break;
        }
      } finally {
        player.dispose();
      }
      const { geometries, textures } = renderer.info.memory;
      if (geometries || textures) throw Error(`释放后残留 Geometry ${geometries}, Texture ${textures}`);
    }
    return results;
  } finally {
    atlas.dispose();
    renderer.dispose();
  }
}

export function Sheets({ sheet, pet }: { sheet: string; pet: PetId }) {
  const board =
    pet === "gengar" && sheet === "angles"
      ? gengarAngles
      : pet === "gengar" && sheet === "actions-vfx"
        ? gengarActions
        : Object.hasOwn(boards, sheet)
          ? boards[sheet]
          : undefined;
  const ref = useRef<HTMLDivElement>(null);
  const [result, setResult] = useState("");
  useEffect(() => {
    if (board) setResult(JSON.stringify(renderBoard(board, ref.current!, pet)));
  }, [board, pet]);
  if (!board) return <p role="alert">未知对照图</p>;
  return (
    <div className="sheet" data-results={result}>
      <header>
        <h1>{board.title}</h1>
        <span>
          {petLabels[pet]}　/　{pet === "gengar" ? "M8-A" : "M2"} · 3D 视觉验收
        </span>
        <a href={"?window=preview3d&pet=" + pet}>返回预览</a>
      </header>
      <div
        ref={ref}
        style={{ display: "grid", gap: 12, gridTemplateColumns: `repeat(${board.columns},max-content)` }}
      >
        {board.shots.map((s) => (
          <div key={s.label} className={s.wall ?? "light"}>
            <canvas
              width={board.size}
              height={board.size}
              style={{ width: board.size / devicePixelRatio, height: board.size / devicePixelRatio }}
            />
            <div className="shot-label">
              {s.label}
              {s.target && `　·　${s.target} px`}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
