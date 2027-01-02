import { afterEach, describe, expect, it, vi } from "vitest";
import {
  encodeWavBase64,
  isVoiceStopPhrase,
  resampleTo16kMono,
  stripMarkdownForSpeech,
  VadStateMachine,
  VoiceSpeechPlayer,
} from "./voiceEngine";

afterEach(() => {
  vi.unstubAllGlobals();
});

function makeFrame(size: number, amplitude: number): Float32Array {
  const frame = new Float32Array(size);
  for (let i = 0; i < size; i++) {
    frame[i] = i % 2 === 0 ? amplitude : -amplitude;
  }
  return frame;
}

describe("resampleTo16kMono", () => {
  it("handles 8 kHz Bluetooth HFP upsampling, 16 kHz passthrough, and 48 kHz downsampling", () => {
    const src8k = new Float32Array(800);
    for (let i = 0; i < src8k.length; i++) src8k[i] = 0.25;
    const up = resampleTo16kMono(src8k, 8_000);
    expect(up.sampleRate).toBe(16_000);
    expect(up.pcm).toHaveLength(1_600);
    expect(up.pcm[100]).toBeGreaterThan(7_000);

    const same = resampleTo16kMono(Float32Array.of(-2, 0, 2, Number.NaN), 16_000);
    expect([...same.pcm]).toEqual([-32768, 0, 32767, 0]);

    const src48k = new Float32Array(4_800).fill(0.5);
    const down = resampleTo16kMono(src48k, 48_000);
    expect(down.sampleRate).toBe(16_000);
    expect(down.pcm).toHaveLength(1_600);
    expect(down.pcm[50]).toBe(Math.round(0.5 * 32767));
  });
});

describe("encodeWavBase64", () => {
  it("produces a valid 44-byte RIFF/WAVE PCM16 mono buffer", () => {
    const wav = encodeWavBase64([makeFrame(1_600, 0.2), makeFrame(1_600, 0.2)], 16_000);
    expect(wav.mimeType).toBe("audio/wav");
    expect(wav.durationMs).toBe(200);
    expect(wav.rms).toBeCloseTo(0.2, 3);

    const bytes = Buffer.from(wav.base64, "base64");
    expect(bytes.subarray(0, 4).toString("ascii")).toBe("RIFF");
    expect(bytes.subarray(8, 12).toString("ascii")).toBe("WAVE");
    expect(bytes.subarray(12, 16).toString("ascii")).toBe("fmt ");
    expect(bytes.readUInt16LE(20)).toBe(1); // PCM
    expect(bytes.readUInt16LE(22)).toBe(1); // mono
    expect(bytes.readUInt32LE(24)).toBe(16_000);
    expect(bytes.readUInt16LE(34)).toBe(16);
    expect(bytes.subarray(36, 40).toString("ascii")).toBe("data");
    expect(bytes.readUInt32LE(40)).toBe(3_200 * 2);
    expect(bytes.byteLength).toBe(44 + 3_200 * 2);
  });
});

describe("stripMarkdownForSpeech and isVoiceStopPhrase", () => {
  it("strips code fences, markdown markers, links, and emojis while keeping readable prose", () => {
    const input = [
      "### 你好 **皮卡丘** ⚡",
      "看下 [文档](https://example.com) 里的 `foo()`：",
      "```rust",
      "fn main() { println!(\"skip me\"); }",
      "```",
      "- 记得喝水 ~♪",
    ].join("\n");
    const cleaned = stripMarkdownForSpeech(input);
    expect(cleaned).toContain("你好 皮卡丘");
    expect(cleaned).toContain("看下 文档 里的 foo()");
    expect(cleaned).toContain("记得喝水");
    expect(cleaned).not.toContain("skip me");
    expect(cleaned).not.toContain("https://example.com");
    expect(cleaned).not.toContain("```");
    expect(cleaned).not.toContain("**");
  });

  it("matches bare stop commands ignoring punctuation and case", () => {
    expect(isVoiceStopPhrase("停止语音。")).toBe(true);
    expect(isVoiceStopPhrase("  STOP!  ")).toBe(true);
    expect(isVoiceStopPhrase("结束语音")).toBe(true);
    expect(isVoiceStopPhrase("再见！")).toBe(true);
    expect(isVoiceStopPhrase("请帮我停止语音识别功能")).toBe(false);
  });
});

describe("VadStateMachine", () => {
  it("calibrates noise floor, rejects short clicks, preserves pre-roll, and endpoints after 1.4s silence", () => {
    const states: boolean[] = [];
    const utterances: Float32Array[][] = [];
    const vad = new VadStateMachine(
      { sampleRate: 16_000 },
      {
        onSpeechStateChange: (capturing) => states.push(capturing),
        onUtterance: (chunks) => utterances.push(chunks),
      },
    );

    const frameSamples = 1_600; // 100ms per frame
    const quiet = makeFrame(frameSamples, 0.004);
    const loud = makeFrame(frameSamples, 0.15);

    // 400ms ambient noise calibration
    for (let i = 0; i < 4; i++) vad.pushFrame(quiet);
    expect(vad.isCapturing).toBe(false);

    // Single 100ms click (< 160ms onset hold) must NOT trigger speech capture
    vad.pushFrame(loud);
    vad.pushFrame(quiet);
    expect(states).toEqual([]);
    expect(utterances).toHaveLength(0);

    // Sustained speech (300ms) triggers capture and preserves pre-roll frames
    vad.pushFrame(loud);
    vad.pushFrame(loud);
    vad.pushFrame(loud);
    expect(vad.isCapturing).toBe(true);
    expect(states).toEqual([true]);

    // 1.3s silence must NOT close utterance yet
    for (let i = 0; i < 13; i++) vad.pushFrame(quiet);
    expect(vad.isCapturing).toBe(true);
    expect(utterances).toHaveLength(0);

    // 1.4s silence closes utterance and includes pre-roll + speech + tail
    vad.pushFrame(quiet);
    expect(vad.isCapturing).toBe(false);
    expect(states).toEqual([true, false]);
    expect(utterances).toHaveLength(1);
    const totalSamples = utterances[0].reduce((acc, c) => acc + c.length, 0);
    expect(totalSamples).toBeGreaterThan(3 * frameSamples + 14 * frameSamples);
  });

  it("supports manual flushNow during active speech", () => {
    const utterances: Float32Array[][] = [];
    const vad = new VadStateMachine(
      { sampleRate: 16_000 },
      { onUtterance: (chunks) => utterances.push(chunks) },
    );
    const quiet = makeFrame(1_600, 0.004);
    const loud = makeFrame(1_600, 0.18);
    for (let i = 0; i < 4; i++) vad.pushFrame(quiet);
    vad.pushFrame(loud);
    vad.pushFrame(loud);
    expect(vad.isCapturing).toBe(true);
    expect(vad.flushNow()).toBe(true);
    expect(vad.isCapturing).toBe(false);
    expect(utterances).toHaveLength(1);
  });
});

describe("VoiceSpeechPlayer", () => {
  it("plays Hermes audio when speakAudio succeeds", async () => {
    const play = vi.fn(async () => {});
    let audioInstance: { onended?: (() => void) | null } | null = null;
    vi.stubGlobal(
      "Audio",
      class MockAudio {
        onended: (() => void) | null = null;
        onerror: (() => void) | null = null;
        src = "";
        constructor(url: string) {
          this.src = url;
          audioInstance = this;
        }
        play() {
          queueMicrotask(() => audioInstance?.onended?.());
          return play();
        }
        pause() {}
      },
    );

    const player = new VoiceSpeechPlayer();
    const res = await player.speak("你好 **皮卡丘**", {
      speakAudio: vi.fn(async (text) => {
        expect(text).toBe("你好 皮卡丘");
        return { data_url: "data:audio/mpeg;base64,SUQz", mime_type: "audio/mpeg", provider: "edge" };
      }),
    });
    expect(res).toEqual({ source: "hermes", notice: null });
    expect(play).toHaveBeenCalledOnce();
  });

  it("falls back to system speechSynthesis when Hermes TTS rejects", async () => {
    const onFallback = vi.fn();
    const speak = vi.fn((utt: { onend?: (() => void) | null }) => {
      queueMicrotask(() => utt.onend?.());
    });
    vi.stubGlobal(
      "SpeechSynthesisUtterance",
      class MockUtterance {
        text: string;
        lang = "";
        voice: unknown = null;
        onend: (() => void) | null = null;
        onerror: (() => void) | null = null;
        constructor(text: string) {
          this.text = text;
        }
      },
    );
    vi.stubGlobal("window", {
      speechSynthesis: {
        getVoices: () => [{ lang: "zh-CN", name: "Microsoft Xiaoxiao" }],
        cancel: vi.fn(),
        speak,
      },
    });

    const player = new VoiceSpeechPlayer();
    const res = await player.speak("你好皮卡丘", {
      speakAudio: vi.fn(async () => {
        throw new Error("Edge 英文音色无法朗读中文");
      }),
      onFallback,
    });
    expect(res.source).toBe("system_fallback");
    expect(res.notice).toContain("系统本地朗读");
    expect(onFallback).toHaveBeenCalledOnce();
    expect(speak).toHaveBeenCalledOnce();
  });

  it("rejects honestly when both Hermes TTS and system speechSynthesis are unavailable", async () => {
    vi.stubGlobal("window", {});
    const player = new VoiceSpeechPlayer();
    await expect(
      player.speak("你好皮卡丘", {
        speakAudio: vi.fn(async () => {
          throw new Error("Hermes 语音播报失败");
        }),
      }),
    ).rejects.toThrow("Hermes 语音播报失败");
  });
});
