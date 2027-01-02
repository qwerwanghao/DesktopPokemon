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

  it("downsamples 192 kHz and 384 kHz inputs accurately without stretching duration or pitch", () => {
    const durationSec = 0.5;
    const freqHz = 440;
    const makeSine = (rate: number) => {
      const len = Math.round(rate * durationSec);
      const buf = new Float32Array(len);
      for (let i = 0; i < len; i++) {
        buf[i] = 0.5 * Math.sin((2 * Math.PI * freqHz * i) / rate);
      }
      return buf;
    };

    const countZeroCrossings = (pcm: Int16Array) => {
      let crossings = 0;
      for (let i = 1; i < pcm.length; i++) {
        if ((pcm[i - 1] < 0 && pcm[i] >= 0) || (pcm[i - 1] >= 0 && pcm[i] < 0)) {
          crossings += 1;
        }
      }
      return crossings;
    };

    const src192 = makeSine(192_000);
    const down192 = resampleTo16kMono(src192, 192_000);
    expect(down192.sampleRate).toBe(16_000);
    expect(down192.pcm).toHaveLength(8_000);
    const estFreq192 = countZeroCrossings(down192.pcm) / (2 * durationSec);
    expect(Math.abs(estFreq192 - freqHz)).toBeLessThan(10);

    const wav192 = encodeWavBase64([src192], 192_000);
    expect(wav192.durationMs).toBe(500);
    const bytes192 = Buffer.from(wav192.base64, "base64");
    expect(bytes192.readUInt32LE(24)).toBe(16_000);
    expect(bytes192.readUInt32LE(40)).toBe(8_000 * 2);

    const src384 = makeSine(384_000);
    const down384 = resampleTo16kMono(src384, 384_000);
    expect(down384.sampleRate).toBe(16_000);
    expect(down384.pcm).toHaveLength(8_000);
    const estFreq384 = countZeroCrossings(down384.pcm) / (2 * durationSec);
    expect(Math.abs(estFreq384 - freqHz)).toBeLessThan(10);

    const wav384 = encodeWavBase64([src384], 384_000);
    expect(wav384.durationMs).toBe(500);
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

  it("ignores isolated short spikes during trailing silence while honoring sustained respeech and all-zero startup", () => {
    const utterances: Float32Array[][] = [];
    const vad = new VadStateMachine(
      { sampleRate: 16_000 },
      { onUtterance: (chunks) => utterances.push(chunks) },
    );

    const frameSamples = 1_024; // 64ms per frame (matches 16 kHz capture buffer)
    const zeros = new Float32Array(frameSamples);
    const quiet = makeFrame(frameSamples, 0.004);
    const loud = makeFrame(frameSamples, 0.15);

    // All-zero BT HFP startup calibration keeps a sane floor (0.010 -> threshold 0.028)
    for (let i = 0; i < 6; i++) vad.pushFrame(zeros);
    expect(vad.threshold).toBeCloseTo(0.028, 3);

    // Sustained speech (3 * 64ms = 192ms >= 160ms onset hold)
    for (let i = 0; i < 3; i++) vad.pushFrame(loud);
    expect(vad.isCapturing).toBe(true);

    // Silence interrupted by single 64ms noise spikes (< 90ms respeech hold) must still endpoint at ~1.4s
    for (let i = 0; i < 10; i++) vad.pushFrame(quiet);
    vad.pushFrame(loud); // single 64ms pop
    for (let i = 0; i < 12; i++) vad.pushFrame(quiet); // 22 quiet frames = 1408ms >= 1400ms
    expect(vad.isCapturing).toBe(false);
    expect(utterances).toHaveLength(1);

    // Sustained respeech (2 * 64ms = 128ms >= 90ms respeech hold) MUST reset silence timer
    for (let i = 0; i < 3; i++) vad.pushFrame(loud);
    expect(vad.isCapturing).toBe(true);
    for (let i = 0; i < 15; i++) vad.pushFrame(quiet); // 960ms silence
    vad.pushFrame(loud);
    vad.pushFrame(loud); // 128ms sustained respeech resets silence timer
    for (let i = 0; i < 15; i++) vad.pushFrame(quiet); // another 960ms silence (< 1400ms)
    expect(vad.isCapturing).toBe(true);
    expect(utterances).toHaveLength(1);
    for (let i = 0; i < 8; i++) vad.pushFrame(quiet); // push past 1400ms
    expect(vad.isCapturing).toBe(false);
    expect(utterances).toHaveLength(2);
  });

  it("caps noise floor during loud startup calibration and preserves 600ms pre-roll", () => {
    const utterances: Float32Array[][] = [];
    const vad = new VadStateMachine(
      { sampleRate: 16_000 },
      { onUtterance: (chunks) => utterances.push(chunks) },
    );

    const frameSamples = 1_600; // 100ms per frame
    const quiet = makeFrame(frameSamples, 0.004);
    const moderate = makeFrame(frameSamples, 0.08);
    const loud = makeFrame(frameSamples, 0.15);

    // Loud speech during 350ms calibration must NOT push threshold past 0.07 (0.025 * 2.8)
    for (let i = 0; i < 4; i++) vad.pushFrame(loud);
    expect(vad.threshold).toBeCloseTo(0.07, 4);

    // Wait out quiet tail so pre-roll fills cleanly with 600ms of quiet audio
    for (let i = 0; i < 8; i++) vad.pushFrame(quiet);
    // Moderate speech (0.08 RMS >= 0.07 threshold) must trigger capture cleanly
    vad.pushFrame(moderate);
    vad.pushFrame(moderate);
    expect(vad.isCapturing).toBe(true);
    expect(vad.flushNow()).toBe(true);
    expect(utterances).toHaveLength(1);
    const totalSamples = utterances[0].reduce((acc, c) => acc + c.length, 0);
    // Ring buffer retains >= 600ms pre-roll (7 x 100ms frames) + 200ms onset speech (2 frames)
    expect(totalSamples).toBe(9 * frameSamples);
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

  it("plays via Blob URL with revoke cleanup and falls back to WebAudio before speechSynthesis", async () => {
    const createObjectURL = vi.fn(() => "blob:mock-audio-1");
    const revokeObjectURL = vi.fn();
    vi.stubGlobal("URL", { createObjectURL, revokeObjectURL });
    const start = vi.fn();
    const connect = vi.fn();
    let createdSource: { onended?: (() => void) | null } | null = null;
    const decodeAudioData = vi.fn(async () => ({ duration: 0.5 }));
    vi.stubGlobal(
      "AudioContext",
      class MockAudioContext {
        state = "running";
        destination = {};
        resume = vi.fn(async () => {});
        decodeAudioData = decodeAudioData;
        createBufferSource() {
          const src = {
            buffer: null,
            connect,
            disconnect: vi.fn(),
            stop: vi.fn(),
            start: () => {
              start();
              queueMicrotask(() => src.onended?.());
            },
            onended: null as (() => void) | null,
          };
          createdSource = src;
          return src;
        }
      },
    );
    const speakSynth = vi.fn();
    vi.stubGlobal("window", {
      speechSynthesis: { getVoices: () => [], cancel: vi.fn(), speak: speakSynth },
    });
    vi.stubGlobal(
      "Audio",
      class RejectingAudio {
        onended: (() => void) | null = null;
        onerror: (() => void) | null = null;
        src: string;
        constructor(url: string) {
          this.src = url;
        }
        play() {
          return Promise.reject(new Error("NotAllowedError"));
        }
        pause() {}
      },
    );

    const onPlaying = vi.fn();
    const player = new VoiceSpeechPlayer();
    const res = await player.speak("你好", {
      speakAudio: async () => ({
        data_url: "data:audio/wav;base64,UklGRg==",
        mime_type: "audio/wav",
        provider: "local_qwen3",
      }),
      onPlaying,
    });

    expect(createObjectURL).toHaveBeenCalledOnce();
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:mock-audio-1");
    expect(onPlaying).toHaveBeenCalledOnce();
    expect(decodeAudioData).toHaveBeenCalledOnce();
    expect(start).toHaveBeenCalledOnce();
    expect(connect).toHaveBeenCalledOnce();
    expect(createdSource).not.toBeNull();
    expect(speakSynth).not.toHaveBeenCalled();
    expect(res).toEqual({ source: "hermes", notice: null });
  });
});
