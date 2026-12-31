import { afterEach, expect, it, vi } from "vitest";
import { PushToTalk, toPcm } from "./ptt";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("mixes each sample window, clamps signed little endian PCM and bounds recording", () => {
  expect([...toPcm(Float32Array.of(-2, 0, 2, NaN), 16000)]).toEqual([0, 128, 0, 0, 255, 127, 0, 0]);
  expect([...toPcm(Float32Array.of(1, 0, -1, 0.5, 0.5, 0.5), 48000)]).toEqual([0, 0, 0, 64]);
  expect(toPcm(new Float32Array(44100), 44100)).toHaveLength(32000);
  expect(toPcm(new Float32Array(500000), 16000)).toHaveLength(960000);
  expect(() => toPcm(new Float32Array(), 0)).toThrow();
});

function capture() {
  const stops = [vi.fn(), vi.fn()];
  const stream = { getTracks: () => stops.map((stop) => ({ stop })) };
  const request = vi.fn(async () => stream);
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia: request } });
  const node = {
    connect: vi.fn(),
    disconnect: vi.fn(),
    onaudioprocess: null as null | ((v: unknown) => void),
  };
  vi.stubGlobal(
    "AudioContext",
    class {
      sampleRate = 48000;
      createMediaStreamSource() {
        return { connect: vi.fn() };
      }
      createScriptProcessor() {
        return node;
      }
      async resume() {}
      async close() {}
    },
  );
  const upload = vi.fn(async (_pcm: Uint8Array) => {
    stops.forEach((stop) => expect(stop).toHaveBeenCalledOnce());
    await Promise.resolve();
  });
  const fail = vi.fn();
  const controller = new PushToTalk(vi.fn(), upload, fail);
  const sample = () =>
    node.onaudioprocess!({ inputBuffer: { getChannelData: () => Float32Array.of(1, 1, 1) } });
  return { controller, stops, sample, upload, fail };
}

it("stops every track before awaiting ASR and releases once", async () => {
  const { controller, stops, sample, upload, fail } = capture();
  await controller.start();
  sample();
  controller.release();
  controller.release();
  stops.forEach((stop) => expect(stop).toHaveBeenCalledOnce());
  expect(upload).toHaveBeenCalledOnce();
  expect([...upload.mock.calls[0][0]]).toEqual([255, 127]);
  await vi.waitFor(() => expect([...upload.mock.calls[0][0]]).toEqual([0, 0]));
  expect(fail).not.toHaveBeenCalled();
});

it("closes the device on the 30 second deadline even without pointerup", async () => {
  vi.useFakeTimers();
  const { controller, sample, stops, upload } = capture();
  await controller.start();
  sample();
  vi.advanceTimersByTime(29999);
  expect(upload).not.toHaveBeenCalled();
  vi.advanceTimersByTime(1);
  stops.forEach((stop) => expect(stop).toHaveBeenCalledOnce());
  expect(upload).toHaveBeenCalledOnce();
});

it("drops late microphone authorization and discards buffers on blur", async () => {
  const { controller, stops, upload, sample } = capture();
  const starting = controller.start();
  controller.release(false);
  await starting;
  stops.forEach((stop) => expect(stop).toHaveBeenCalledOnce());
  await controller.start();
  sample();
  controller.release(false);
  stops.forEach((stop) => expect(stop).toHaveBeenCalledTimes(2));
  expect(upload).not.toHaveBeenCalled();
});
