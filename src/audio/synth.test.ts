import { afterEach, expect, it, vi } from "vitest";
import { skills } from "../engine3d/skills";
import { Synth, interactions, type Sound } from "./synth";

const parameter = () => ({ value: 0, setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() });
class Node {
  start = vi.fn();
  stop = vi.fn();
  connect = vi.fn();
  disconnect = vi.fn();
  frequency = parameter();
  gain = parameter();
  onended?: () => void;
}
class Context {
  currentTime = 2;
  sampleRate = 8000;
  destination = new Node();
  nodes: Node[] = [];
  state = "running";
  create = () => {
    const node = new Node();
    this.nodes.push(node);
    return node;
  };
  createGain = this.create;
  createBiquadFilter = this.create;
  createOscillator = this.create;
  createBufferSource = this.create;
  createConvolver = this.create;
  createBuffer = (_: number, n: number) => ({ getChannelData: () => new Float32Array(n) });
  close = vi.fn(async () => {});
  resume = vi.fn(async () => {
    this.state = "running";
  });
}
function setup() {
  const ctx = new Context();
  vi.stubGlobal(
    "AudioContext",
    class {
      constructor() {
        return ctx;
      }
    },
  );
  return { ctx, s: new Synth() };
}
afterEach(() => vi.unstubAllGlobals());
it.each<Sound>([...skills, ...(Object.keys(interactions) as Sound[])])(
  "schedules and retires %s without retaining nodes",
  async (id) => {
    const { ctx, s } = setup();
    await s.play(id);
    const sources = ctx.nodes.filter((n) => n.start.mock.calls.length);
    expect(sources.length).toBeGreaterThan(0);
    for (const n of sources) {
      expect(n.stop.mock.calls[0][0]).toBeGreaterThan(n.start.mock.calls[0][0]);
      n.onended?.();
    }
    expect(ctx.nodes.slice(1).every((n) => n.disconnect.mock.calls.length === 1)).toBe(true);
    s.dispose();
    s.dispose();
    expect(ctx.close).toHaveBeenCalledTimes(1);
    expect(ctx.nodes.every((n) => n.disconnect.mock.calls.length === 1)).toBe(true);
  },
);
it("clamps gain, stops all voices on mute and prevents playback while hidden, DND or fullscreen", async () => {
  const { ctx, s } = setup();
  s.setVolume(9);
  await s.play("pet_head");
  expect(ctx.nodes[0].gain.value).toBe(1);
  s.setVolume(0.21);
  expect(ctx.nodes[0].gain.value).toBe(0.21);
  s.setMuted(true);
  const count = ctx.nodes.length;
  expect(ctx.nodes.slice(1).every((n) => n.disconnect.mock.calls.length)).toBe(true);
  await s.play("shadow_ball");
  s.setMuted(false);
  for (let i = 0; i < 3; i++) {
    s.setEnvironment(i === 0, i === 1, i === 2);
    await s.play("shadow_ball");
  }
  s.setEnvironment(false, false, false);
  s.setVolume(-1);
  expect(ctx.nodes[0].gain.value).toBe(0);
  await s.play("shadow_ball");
  expect(ctx.nodes).toHaveLength(count);
  s.setVolume(0.4);
  await s.play("thunder_wave");
  await s.play("shadow_ball");
  const voices = ctx.nodes.slice(count).filter((n) => n.onended);
  expect(voices.length).toBeGreaterThan(2);
  s.stopAll();
  for (const voice of voices) expect(voice.stop).toHaveBeenLastCalledWith();
  s.dispose();
});
it("never replays a pending resume after emergency cancellation", async () => {
  const { ctx, s } = setup();
  ctx.state = "suspended";
  const p = s.play("quick_attack");
  s.stopAll();
  await p;
  expect(ctx.nodes).toHaveLength(0);
  s.dispose();
  await s.play("pet_head");
  expect(ctx.nodes).toHaveLength(0);
});
it("degrades silently when missing, blocked or suspended", async () => {
  vi.stubGlobal("AudioContext", undefined);
  await new Synth().play("thunderbolt");
  vi.stubGlobal(
    "AudioContext",
    class {
      constructor() {
        throw Error("blocked");
      }
    },
  );
  await new Synth().play("thunderbolt");
  const { ctx, s } = setup();
  ctx.state = "suspended";
  ctx.resume.mockRejectedValue(Error("blocked"));
  await s.play("thunderbolt");
  expect(ctx.nodes).toHaveLength(0);
  s.dispose();
});
