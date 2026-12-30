import { CanvasTexture } from "three";
import { expressions, type PetExpression, type PetId } from "./types";

function draw(c: CanvasRenderingContext2D, e: PetExpression, pika: boolean) {
  const ink = pika ? "#2C221E" : "#311d2a",
    shine = "#fff9e8";
  c.lineCap = c.lineJoin = "round";
  function oval(x: number, y: number, w: number, h: number, color = ink) {
    c.fillStyle = color;
    c.beginPath();
    c.ellipse(x, y, w, h, 0, 0, Math.PI * 2);
    c.fill();
  }
  function stroke(d: string, width = 9, color = ink) {
    c.lineWidth = width;
    c.strokeStyle = color;
    c.stroke(new Path2D(d));
  }
  for (const side of [-1, 1]) {
    c.save();
    c.scale(side, 1);
    c.translate(106, pika ? -31 : -12);
    if (pika) c.scale(1.09, 0.97);
    if (e === "happy") stroke("M -30 8 Q -1 -39 30 8", 13);
    else if (e === "sleepy") stroke("M -29 4 Q 0 27 30 3", 11);
    else if (e === "proud_smug" && side === 1) stroke("M -29 9 Q 0 -22 31 0", 11);
    else {
      const large = e === "surprised",
        mad = e === "angry" || e === "casting";
      if (mad || e === "sulking" || e === "proud_smug") {
        const slope = mad ? -26 : e === "sulking" ? 20 : -3;
        stroke(`M -35 ${-13 - slope / 2} Q 3 -10 37 ${-13 + slope / 2}`, 10);
        c.beginPath();
        c.moveTo(-42, -13 - slope / 2);
        c.lineTo(42, -13 + slope / 2);
        c.lineTo(42, 48);
        c.lineTo(-42, 48);
        c.clip();
      }
      oval(0, 0, large ? 39 : 33, large ? 44 : 39);
      oval(0, 19, 21, 13, e === "casting" ? "#ffb324" : "#91402b");
      oval(0, 8, 21, 16);
      oval(-side * 10, large ? -17 : -12, 11, 12, shine);
      oval(side * 12, 9, 5, 5, shine);
      if (e === "casting") stroke("M -10 7 L 3 0 L -1 12 L 11 5", 4, shine);
    }
    c.restore();
  }
  c.save();
  if (pika) c.scale(0.55, 0.46);
  c.fillStyle = ink;
  c.fill(new Path2D("M -18 9 C -21 -3 21 -3 18 9 Q 0 35 -18 9"));
  oval(-5, 6, 6, 2.6, "#ab7670");
  c.restore();
  if (pika) c.scale(1.28, 1.03);
  if (e === "surprised" || e === "sleepy") {
    oval(0, 54, 16, 19);
    oval(0, 61, 10, 8, "#ff8783");
  } else if (e === "happy" || e === "casting") {
    oval(0, 52, 34, 31);
    oval(0, 64, 25, 15, "#ff8783");
    stroke("M -37 34 Q -19 46 0 30 Q 19 46 37 34", 7);
  } else if (e === "angry" || e === "sulking") {
    stroke(e === "sulking" ? "M -24 44 Q -9 32 0 43 Q 10 54 24 42" : "M -25 53 Q 0 32 25 53", 8);
  } else if (e === "proud_smug") stroke("M -27 44 Q 3 61 37 31", 9);
  else stroke("M -33 36 Q -21 54 0 34 Q 21 54 33 36", pika ? 6.5 : 8);
}

// Encode signed distance to the ink boundary in alpha with two chamfer
// passes. Propagate edge colours outside for clean bilinear filtering.
function distanceAlpha(image: ImageData) {
  const { data, width: w, height: h } = image;
  const dist = new Float32Array(w * h);
  for (let i = 0; i < dist.length; i++) {
    const a = data[4 * i + 3];
    dist[i] = a > 0 && a < 255 ? Math.abs(a / 255 - 0.5) : 8;
  }
  function relax(i: number, j: number, cost: number) {
    const inside = data[4 * i + 3] >= 128;
    const d = inside !== data[4 * j + 3] >= 128 ? cost * 0.5 : dist[j] + cost;
    if (d >= dist[i]) return;
    dist[i] = d;
    if (!inside) for (let k = 0; k < 3; k++) data[4 * i + k] = data[4 * j + k];
  }
  for (const step of [1, -1]) {
    for (let i = step === 1 ? w + 1 : dist.length - w - 2; i > w && i < dist.length - w - 1; i += step) {
      relax(i, i - step, 1);
      relax(i, i - step * w, 1);
      relax(i, i - step * w - 1, Math.SQRT2);
      relax(i, i - step * w + 1, Math.SQRT2);
    }
  }
  for (let i = 0; i < dist.length; i++) {
    const k = 4 * i + 3;
    data[k] = 127.5 + (data[k] >= 128 ? 1 : -1) * dist[i] * 16;
  }
}

export function faceAtlas(id: PetId) {
  const canvas = document.createElement("canvas");
  canvas.width = 2048;
  canvas.height = 640;
  const c = canvas.getContext("2d")!;
  expressions.forEach((e, i) => {
    c.save();
    c.translate(256 + 512 * (i % 4), 160 + 320 * Math.floor(i / 4));
    draw(c, e, id === "pikachu");
    c.restore();
  });
  const image = c.getImageData(0, 0, canvas.width, canvas.height);
  distanceAlpha(image);
  c.putImageData(image, 0, 0);
  const map = new CanvasTexture(canvas);
  map.flipY = false;
  return map;
}
