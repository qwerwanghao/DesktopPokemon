// Client-side WebAudio capture, adaptive VAD, WAV encoding, Markdown speech normalization,
// and playback engine (Hermes Desktop Audio HTTP primary, OS speechSynthesis fallback).
// Never invokes Hermes PortAudio/sounddevice RPCs.

export const TARGET_SAMPLE_RATE = 16_000;
export const MAX_DICTATION_DURATION_MS = 60_000;
export const MIN_DICTATION_DURATION_MS = 220;
export const MAX_CHAT_UTTERANCE_MS = 45_000;
export const MIN_CHAT_UTTERANCE_MS = 280;
export const VOICE_SILENCE_ENDPOINT_MS = 1_400;
export const VOICE_CALIBRATION_MS = 350;
export const VOICE_PRE_ROLL_MS = 600;
export const VOICE_ONSET_HOLD_MS = 160;
export const VOICE_RESPEECH_HOLD_MS = 90;
export const ECHO_GUARD_MS = 220;

export interface EncodedWavAudio {
  base64: string;
  mimeType: "audio/wav";
  durationMs: number;
  rms: number;
}

export interface SpeechPlaybackResult {
  source: "hermes" | "system_fallback";
  notice: string | null;
}

export interface SpeechSpeakOptions {
  profile?: string;
  speakAudio?: (text: string, profile?: string) => Promise<{
    data_url: string;
    mime_type: string;
    provider?: string | null;
  }>;
  onPlaying?: () => void;
  onFallback?: (notice: string) => void;
}

const STOP_PHRASES = new Set([
  "停止语音",
  "结束语音",
  "关闭语音",
  "退出语音",
  "停止聊天",
  "结束聊天",
  "再见",
  "拜拜",
  "stop",
  "stop voice",
  "bye",
  "goodbye",
]);

function concatChunks(chunks: readonly Float32Array[]): Float32Array {
  let total = 0;
  for (const chunk of chunks) total += chunk.length;
  const merged = new Float32Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.length;
  }
  return merged;
}

export function computeRms(samples: Float32Array): number {
  if (samples.length === 0) return 0;
  let sumSq = 0;
  for (let i = 0; i < samples.length; i++) {
    const v = samples[i];
    if (Number.isFinite(v)) sumSq += v * v;
  }
  return Math.sqrt(sumSq / samples.length);
}

/**
 * Resample mono Float32 samples from any realistic device rate (8 kHz – 384 kHz,
 * including Windows Bluetooth HFP 8 kHz mics and 192/384 kHz USB/Realtek DACs)
 * to 16 kHz PCM16 mono.
 */
export function resampleTo16kMono(
  samples: Float32Array,
  inputSampleRate: number,
): { pcm: Int16Array; sampleRate: number } {
  const safeRate =
    Number.isFinite(inputSampleRate) && inputSampleRate >= 8_000 && inputSampleRate <= 384_000
      ? inputSampleRate
      : TARGET_SAMPLE_RATE;

  if (samples.length === 0) {
    return { pcm: new Int16Array(0), sampleRate: TARGET_SAMPLE_RATE };
  }

  const outLen = Math.max(1, Math.round((samples.length * TARGET_SAMPLE_RATE) / safeRate));
  const pcm = new Int16Array(outLen);

  if (Math.abs(safeRate - TARGET_SAMPLE_RATE) < 1) {
    for (let i = 0; i < outLen; i++) {
      const raw = samples[Math.min(i, samples.length - 1)];
      const clamped = Number.isFinite(raw) ? Math.max(-1, Math.min(1, raw)) : 0;
      pcm[i] = Math.round(clamped < 0 ? clamped * 32768 : clamped * 32767);
    }
    return { pcm, sampleRate: TARGET_SAMPLE_RATE };
  }

  if (safeRate > TARGET_SAMPLE_RATE) {
    // Box-averaging downsampler prevents aliasing artifacts on speech.
    const ratio = safeRate / TARGET_SAMPLE_RATE;
    for (let i = 0; i < outLen; i++) {
      const start = Math.floor(i * ratio);
      const end = Math.min(samples.length, Math.max(start + 1, Math.floor((i + 1) * ratio)));
      let sum = 0;
      let count = 0;
      for (let j = start; j < end; j++) {
        const s = samples[j];
        if (Number.isFinite(s)) {
          sum += s;
          count += 1;
        }
      }
      const avg = count > 0 ? sum / count : 0;
      const clamped = Math.max(-1, Math.min(1, avg));
      pcm[i] = Math.round(clamped < 0 ? clamped * 32768 : clamped * 32767);
    }
    return { pcm, sampleRate: TARGET_SAMPLE_RATE };
  }

  // Linear interpolation upsampler for 8 kHz / 11.025 kHz / 12 kHz Bluetooth HFP inputs.
  const maxSrcIdx = samples.length - 1;
  const ratio = safeRate / TARGET_SAMPLE_RATE;
  for (let i = 0; i < outLen; i++) {
    const pos = i * ratio;
    const idx = Math.floor(pos);
    const frac = pos - idx;
    const a = Number.isFinite(samples[idx]) ? samples[idx] : 0;
    const bIdx = Math.min(idx + 1, maxSrcIdx);
    const b = Number.isFinite(samples[bIdx]) ? samples[bIdx] : a;
    const interp = a + (b - a) * frac;
    const clamped = Math.max(-1, Math.min(1, interp));
    pcm[i] = Math.round(clamped < 0 ? clamped * 32768 : clamped * 32767);
  }
  return { pcm, sampleRate: TARGET_SAMPLE_RATE };
}

function bytesToBase64Chunked(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, Math.min(i + chunkSize, bytes.length));
    let part = "";
    for (let j = 0; j < slice.length; j++) {
      part += String.fromCharCode(slice[j]);
    }
    binary += part;
  }
  if (typeof btoa === "function") {
    return btoa(binary);
  }
  return Buffer.from(bytes).toString("base64");
}

export function encodeWavBase64(
  chunks: readonly Float32Array[],
  inputSampleRate: number,
): EncodedWavAudio {
  const merged = concatChunks(chunks);
  const rms = computeRms(merged);
  const { pcm, sampleRate } = resampleTo16kMono(merged, inputSampleRate);
  const dataBytes = pcm.byteLength;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);

  const writeAscii = (offset: number, str: string) => {
    for (let i = 0; i < str.length; i++) {
      view.setUint8(offset + i, str.charCodeAt(i));
    }
  };

  writeAscii(0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true);
  writeAscii(8, "WAVE");
  writeAscii(12, "fmt ");
  view.setUint32(16, 16, true); // PCM fmt chunk length
  view.setUint16(20, 1, true); // PCM format
  view.setUint16(22, 1, true); // mono
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true); // byte rate
  view.setUint16(32, 2, true); // block align
  view.setUint16(34, 16, true); // bits per sample
  writeAscii(36, "data");
  view.setUint32(40, dataBytes, true);

  for (let i = 0; i < pcm.length; i++) {
    view.setInt16(44 + i * 2, pcm[i], true);
  }

  return {
    base64: bytesToBase64Chunked(new Uint8Array(buffer)),
    mimeType: "audio/wav",
    durationMs: sampleRate > 0 ? Math.round((pcm.length * 1000) / sampleRate) : 0,
    rms,
  };
}

export function stripMarkdownForSpeech(markdown: string): string {
  if (!markdown) return "";
  let text = markdown;
  // Remove fenced code blocks completely while preserving surrounding prose.
  text = text.replace(/```[\s\S]*?```/g, " ");
  text = text.replace(/~~~[\s\S]*?~~~/g, " ");
  // Remove inline images and turn links [label](url) into label.
  text = text.replace(/!\[[^\]]*\]\([^)]*\)/g, " ");
  text = text.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");
  // Remove inline code backticks, keeping the identifier/word.
  text = text.replace(/`([^`]+)`/g, "$1");
  // Strip headings, blockquotes, horizontal rules, and list bullets.
  text = text.replace(/^\s{0,3}#{1,6}\s+/gm, "");
  text = text.replace(/^\s{0,3}>\s?/gm, "");
  text = text.replace(/^\s{0,3}(?:[-*+]|\d+\.)\s+/gm, "");
  text = text.replace(/^\s*(?:[-*_]){3,}\s*$/gm, " ");
  // Strip bold/italic/strikethrough markers and stray HTML tags.
  text = text.replace(/(\*\*|__|\*|_|~~)/g, "");
  text = text.replace(/<\/?[a-zA-Z][^>]*>/g, " ");
  // Drop emojis / decorative symbols that trip up Edge TTS while keeping CJK, letters, digits, punctuation.
  text = text.replace(
    /[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{FE0F}★☆♪♫•◆◇▸▹►]/gu,
    " ",
  );
  // Collapse whitespace cleanly.
  text = text.replace(/\s+/g, " ").trim();
  return text;
}

export function isVoiceStopPhrase(raw: string): boolean {
  const normalized = raw
    .trim()
    .toLowerCase()
    .replace(/[\p{P}\p{S}]+/gu, " ")
    .replace(/\s+/g, " ")
    .trim();
  return STOP_PHRASES.has(normalized);
}

export interface VadCallbacks {
  onSpeechStateChange?: (capturing: boolean) => void;
  onUtterance?: (chunks: Float32Array[], sampleRate: number) => void;
}

export interface VadOptions {
  sampleRate: number;
  calibrationMs?: number;
  preRollMs?: number;
  onsetHoldMs?: number;
  silenceEndpointMs?: number;
  minUtteranceMs?: number;
  maxUtteranceMs?: number;
}

/**
 * Deterministic adaptive Voice Activity Detection state machine with:
 * - 350ms ambient noise-floor calibration
 * - 400ms pre-roll ring buffer (keeps first syllable intact)
 * - 160ms speech onset hold (rejects key clicks / mouse taps)
 * - 1400ms trailing silence endpoint
 * - 280ms minimum utterance duration & 45s hard cap
 */
export class VadStateMachine {
  private readonly sampleRate: number;
  private readonly calibrationMs: number;
  private readonly preRollMs: number;
  private readonly onsetHoldMs: number;
  private readonly silenceEndpointMs: number;
  private readonly minUtteranceMs: number;
  private readonly maxUtteranceMs: number;

  private calibrationElapsedMs = 0;
  private calibrationRmsSamples: number[] = [];
  private noiseFloor = 0.012;
  private preRoll: Float32Array[] = [];
  private preRollMsCount = 0;

  private onsetAccumMs = 0;
  private onsetBuffer: Float32Array[] = [];
  private silenceAccumMs = 0;
  private respeechAccumMs = 0;
  private utteranceChunks: Float32Array[] = [];
  private utteranceMs = 0;
  private capturing = false;
  private paused = false;

  constructor(
    options: VadOptions,
    private readonly callbacks: VadCallbacks = {},
  ) {
    this.sampleRate =
      Number.isFinite(options.sampleRate) && options.sampleRate >= 8_000
        ? options.sampleRate
        : TARGET_SAMPLE_RATE;
    this.calibrationMs = options.calibrationMs ?? VOICE_CALIBRATION_MS;
    this.preRollMs = options.preRollMs ?? VOICE_PRE_ROLL_MS;
    this.onsetHoldMs = options.onsetHoldMs ?? VOICE_ONSET_HOLD_MS;
    this.silenceEndpointMs = options.silenceEndpointMs ?? VOICE_SILENCE_ENDPOINT_MS;
    this.minUtteranceMs = options.minUtteranceMs ?? MIN_CHAT_UTTERANCE_MS;
    this.maxUtteranceMs = options.maxUtteranceMs ?? MAX_CHAT_UTTERANCE_MS;
  }

  get isCapturing(): boolean {
    return this.capturing;
  }

  get threshold(): number {
    return Math.max(0.02, Math.min(0.18, this.noiseFloor * 2.8));
  }

  setPaused(paused: boolean): void {
    this.paused = paused;
    if (paused) {
      this.dropCaptureState();
    }
  }

  reset(): void {
    this.dropCaptureState();
    this.calibrationElapsedMs = 0;
    this.calibrationRmsSamples = [];
    this.noiseFloor = 0.012;
    this.preRoll = [];
    this.preRollMsCount = 0;
  }

  private dropCaptureState(): void {
    const wasCapturing = this.capturing;
    this.capturing = false;
    this.onsetAccumMs = 0;
    this.onsetBuffer = [];
    this.silenceAccumMs = 0;
    this.respeechAccumMs = 0;
    this.utteranceChunks = [];
    this.utteranceMs = 0;
    this.preRoll = [];
    this.preRollMsCount = 0;
    if (wasCapturing) {
      this.callbacks.onSpeechStateChange?.(false);
    }
  }

  private pushPreRoll(chunk: Float32Array, chunkMs: number): void {
    this.preRoll.push(chunk);
    this.preRollMsCount += chunkMs;
    while (this.preRoll.length > 1 && this.preRollMsCount - (this.preRoll[0].length * 1000) / this.sampleRate > this.preRollMs) {
      const shifted = this.preRoll.shift()!;
      this.preRollMsCount -= (shifted.length * 1000) / this.sampleRate;
    }
  }

  private emitUtterance(forceKeep = false): boolean {
    const duration = this.utteranceMs;
    const chunks = this.utteranceChunks;
    this.capturing = false;
    this.onsetAccumMs = 0;
    this.onsetBuffer = [];
    this.silenceAccumMs = 0;
    this.respeechAccumMs = 0;
    this.utteranceChunks = [];
    this.utteranceMs = 0;
    this.preRoll = [];
    this.preRollMsCount = 0;
    this.callbacks.onSpeechStateChange?.(false);
    if (chunks.length > 0 && (forceKeep || duration >= this.minUtteranceMs)) {
      this.callbacks.onUtterance?.(chunks, this.sampleRate);
      return true;
    }
    return false;
  }

  /** Flush current captured utterance immediately (e.g. user clicked "立即发送"). */
  flushNow(): boolean {
    if (!this.capturing) {
      if (this.onsetBuffer.length > 0) {
        this.utteranceChunks = [...this.preRoll, ...this.onsetBuffer];
        this.utteranceMs =
          this.utteranceChunks.reduce((acc, c) => acc + c.length, 0) * (1000 / this.sampleRate);
        return this.emitUtterance(true);
      }
      return false;
    }
    return this.emitUtterance(false);
  }

  /** Feed one mono PCM frame; returns normalized visual level `0..1`. */
  pushFrame(frame: Float32Array): number {
    if (frame.length === 0) return 0;
    const rms = computeRms(frame);
    const visualLevel = Math.min(1, rms * 3.8);
    if (this.paused) return 0;

    const copy = frame.slice();
    const chunkMs = (copy.length * 1000) / this.sampleRate;

    if (this.calibrationElapsedMs < this.calibrationMs) {
      if (rms > 1e-5) {
        this.calibrationRmsSamples.push(rms);
      }
      this.calibrationElapsedMs += chunkMs;
      this.pushPreRoll(copy, chunkMs);
      if (this.calibrationElapsedMs >= this.calibrationMs) {
        if (this.calibrationRmsSamples.length > 0) {
          const sorted = [...this.calibrationRmsSamples].sort((a, b) => a - b);
          const q25 = sorted[Math.floor(sorted.length * 0.25)];
          this.noiseFloor = Math.max(0.005, Math.min(0.025, q25));
        } else {
          this.noiseFloor = 0.01;
        }
      }
      return visualLevel;
    }

    const isSpeech = rms >= this.threshold;

    if (!this.capturing) {
      if (isSpeech) {
        this.onsetBuffer.push(copy);
        this.onsetAccumMs += chunkMs;
        if (this.onsetAccumMs >= this.onsetHoldMs) {
          this.capturing = true;
          this.utteranceChunks = [...this.preRoll, ...this.onsetBuffer];
          this.utteranceMs = this.utteranceChunks.reduce(
            (acc, c) => acc + (c.length * 1000) / this.sampleRate,
            0,
          );
          this.preRoll = [];
          this.preRollMsCount = 0;
          this.onsetBuffer = [];
          this.onsetAccumMs = 0;
          this.silenceAccumMs = 0;
          this.callbacks.onSpeechStateChange?.(true);
        }
      } else {
        // Slowly track quiet room drift without letting speech or hum inflate the floor.
        this.noiseFloor = Math.min(
          0.035,
          this.noiseFloor * 0.985 + Math.min(rms, this.noiseFloor * 1.5) * 0.015,
        );
        this.onsetAccumMs = 0;
        this.onsetBuffer = [];
        this.pushPreRoll(copy, chunkMs);
      }
      return visualLevel;
    }

    // Active speech utterance accumulation.
    this.utteranceChunks.push(copy);
    this.utteranceMs += chunkMs;

    if (isSpeech) {
      if (this.silenceAccumMs === 0) {
        this.respeechAccumMs = 0;
      } else {
        this.respeechAccumMs += chunkMs;
        if (this.respeechAccumMs >= VOICE_RESPEECH_HOLD_MS) {
          this.silenceAccumMs = 0;
          this.respeechAccumMs = 0;
        }
      }
    } else {
      this.respeechAccumMs = 0;
      this.silenceAccumMs += chunkMs;
    }

    if (this.utteranceMs >= this.maxUtteranceMs || this.silenceAccumMs >= this.silenceEndpointMs) {
      this.emitUtterance(false);
    }

    return visualLevel;
  }
}

function getMicErrorZh(err: unknown): Error {
  const name = err instanceof Error ? err.name : "";
  if (name === "NotAllowedError" || name === "PermissionDeniedError") {
    return new Error("未获得麦克风权限，请在系统隐私设置中允许使用麦克风。");
  }
  if (name === "NotFoundError" || name === "DevicesNotFoundError") {
    return new Error("未检测到可用麦克风，接上耳机或麦克风后会自动恢复。");
  }
  return new Error("麦克风暂时不可用，请检查设备连接后重试。");
}

async function openMicStream(): Promise<MediaStream> {
  if (
    typeof navigator === "undefined" ||
    !navigator.mediaDevices ||
    typeof navigator.mediaDevices.getUserMedia !== "function" ||
    typeof AudioContext === "undefined"
  ) {
    throw new Error("当前环境不支持麦克风录音，请直接打字。");
  }
  try {
    return await navigator.mediaDevices.getUserMedia({
      audio: {
        channelCount: 1,
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      },
      video: false,
    });
  } catch (err) {
    throw getMicErrorZh(err);
  }
}

function createCaptureAudioContext(): AudioContext {
  try {
    return new AudioContext({ sampleRate: TARGET_SAMPLE_RATE });
  } catch {
    return new AudioContext();
  }
}

function connectSilentProcessor(
  context: AudioContext,
  stream: MediaStream,
  onFrame: (samples: Float32Array) => void,
): { source: MediaStreamAudioSourceNode; processor: ScriptProcessorNode; muteGain: GainNode } {
  const source = context.createMediaStreamSource(stream);
  const bufferSize =
    context.sampleRate <= 24_000 ? 1024 : context.sampleRate <= 64_000 ? 2048 : 4096;
  const processor = context.createScriptProcessor(bufferSize, 1, 1);
  // Route through a zero-gain GainNode so ScriptProcessor fires without audible mic feedback.
  const muteGain = context.createGain();
  muteGain.gain.value = 0;
  processor.onaudioprocess = (event: AudioProcessingEvent) => {
    const channel = event.inputBuffer.getChannelData(0);
    if (channel && channel.length > 0) {
      onFrame(channel);
    }
  };
  source.connect(processor);
  processor.connect(muteGain);
  muteGain.connect(context.destination);
  return { source, processor, muteGain };
}

export interface VoiceDictationOptions {
  onLevel?: (level: number) => void;
  onElapsed?: (elapsedMs: number) => void;
  onMaxDuration?: () => void;
}

export class VoiceDictationRecorder {
  private stream: MediaStream | null = null;
  private context: AudioContext | null = null;
  private source: MediaStreamAudioSourceNode | null = null;
  private processor: ScriptProcessorNode | null = null;
  private muteGain: GainNode | null = null;
  private chunks: Float32Array[] = [];
  private startedAt = 0;
  private timerId: ReturnType<typeof setInterval> | null = null;
  private maxTimerId: ReturnType<typeof setTimeout> | null = null;
  private sampleRate = TARGET_SAMPLE_RATE;
  private active = false;
  private generation = 0;

  get isActive(): boolean {
    return this.active;
  }

  get elapsedRecordingMs(): number {
    return this.active && this.startedAt > 0 ? Math.max(0, Date.now() - this.startedAt) : 0;
  }

  async start(options: VoiceDictationOptions = {}): Promise<void> {
    this.stop(true);
    const gen = ++this.generation;
    this.chunks = [];
    const stream = await openMicStream();
    if (gen !== this.generation) {
      stream.getTracks().forEach((t) => t.stop());
      return;
    }
    this.stream = stream;
    const context = createCaptureAudioContext();
    this.context = context;
    this.sampleRate = context.sampleRate || TARGET_SAMPLE_RATE;
    const nodes = connectSilentProcessor(context, stream, (frame) => {
      if (!this.active || gen !== this.generation) return;
      const copy = frame.slice();
      this.chunks.push(copy);
      const rms = computeRms(copy);
      options.onLevel?.(Math.min(1, rms * 3.8));
    });
    this.source = nodes.source;
    this.processor = nodes.processor;
    this.muteGain = nodes.muteGain;
    this.active = true;
    this.startedAt = Date.now();
    await context.resume().catch(() => {});
    if (gen !== this.generation) {
      this.stop(true);
      return;
    }
    this.timerId = setInterval(() => {
      if (!this.active) return;
      options.onElapsed?.(Date.now() - this.startedAt);
    }, 100);
    this.maxTimerId = setTimeout(() => {
      if (this.active && gen === this.generation) {
        options.onMaxDuration?.();
      }
    }, MAX_DICTATION_DURATION_MS);
  }

  stop(cancel = false): EncodedWavAudio | null {
    this.generation += 1;
    const wasActive = this.active;
    this.active = false;
    if (this.timerId !== null) {
      clearInterval(this.timerId);
      this.timerId = null;
    }
    if (this.maxTimerId !== null) {
      clearTimeout(this.maxTimerId);
      this.maxTimerId = null;
    }
    if (this.processor) {
      this.processor.onaudioprocess = null;
      this.processor.disconnect();
      this.processor = null;
    }
    this.source?.disconnect();
    this.source = null;
    this.muteGain?.disconnect();
    this.muteGain = null;
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
    const ctx = this.context;
    this.context = null;
    if (ctx) {
      void ctx.close().catch(() => {});
    }

    const captured = this.chunks;
    this.chunks = [];
    if (cancel || !wasActive || captured.length === 0) {
      return null;
    }

    const encoded = encodeWavBase64(captured, this.sampleRate);
    if (encoded.durationMs < MIN_DICTATION_DURATION_MS || encoded.rms < 0.002) {
      return null;
    }
    return encoded;
  }
}

export interface VoiceChatMonitorOptions {
  onLevel?: (level: number) => void;
  onSpeechStateChange?: (capturing: boolean) => void;
  onUtterance?: (audio: EncodedWavAudio) => void;
}

export class VoiceChatMonitor {
  private stream: MediaStream | null = null;
  private context: AudioContext | null = null;
  private source: MediaStreamAudioSourceNode | null = null;
  private processor: ScriptProcessorNode | null = null;
  private muteGain: GainNode | null = null;
  private vad: VadStateMachine | null = null;
  private generation = 0;
  private paused = false;

  async start(options: VoiceChatMonitorOptions): Promise<void> {
    this.stop();
    const gen = ++this.generation;
    const stream = await openMicStream();
    if (gen !== this.generation) {
      stream.getTracks().forEach((t) => t.stop());
      return;
    }
    this.stream = stream;
    const context = createCaptureAudioContext();
    this.context = context;
    const sampleRate = context.sampleRate || TARGET_SAMPLE_RATE;
    const vad = new VadStateMachine(
      { sampleRate },
      {
        onSpeechStateChange: (capturing) => {
          if (gen === this.generation) options.onSpeechStateChange?.(capturing);
        },
        onUtterance: (chunks, rate) => {
          if (gen !== this.generation) return;
          const wav = encodeWavBase64(chunks, rate);
          if (wav.durationMs >= MIN_CHAT_UTTERANCE_MS) {
            options.onUtterance?.(wav);
          }
        },
      },
    );
    vad.setPaused(this.paused);
    this.vad = vad;

    const nodes = connectSilentProcessor(context, stream, (frame) => {
      if (gen !== this.generation || !this.vad) return;
      const lvl = this.vad.pushFrame(frame);
      options.onLevel?.(lvl);
    });
    this.source = nodes.source;
    this.processor = nodes.processor;
    this.muteGain = nodes.muteGain;
    await context.resume().catch(() => {});
  }

  setPaused(paused: boolean): void {
    this.paused = paused;
    this.vad?.setPaused(paused);
  }

  flushNow(): boolean {
    return this.vad?.flushNow() ?? false;
  }

  stop(): void {
    this.generation += 1;
    this.paused = false;
    this.vad?.reset();
    this.vad = null;
    if (this.processor) {
      this.processor.onaudioprocess = null;
      this.processor.disconnect();
      this.processor = null;
    }
    this.source?.disconnect();
    this.source = null;
    this.muteGain?.disconnect();
    this.muteGain = null;
    this.stream?.getTracks().forEach((t) => t.stop());
    this.stream = null;
    const ctx = this.context;
    this.context = null;
    if (ctx) {
      void ctx.close().catch(() => {});
    }
  }
}

function decodeDataUrlToBytes(dataUrl: string): { bytes: Uint8Array; mime: string } | null {
  const match = /^data:([^;,]+);base64,([\s\S]+)$/i.exec(dataUrl.trim());
  if (!match) return null;
  const mime = match[1].trim() || "audio/wav";
  const b64 = match[2].replace(/\s+/g, "");
  try {
    if (typeof atob === "function") {
      const binary = atob(b64);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) {
        bytes[i] = binary.charCodeAt(i);
      }
      return { bytes, mime };
    }
    const buf = Buffer.from(b64, "base64");
    return { bytes: new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength), mime };
  } catch {
    return null;
  }
}

function playDataUrl(
  dataUrl: string,
  isCancelled: () => boolean,
  onAudioCreated: (audio: HTMLAudioElement) => void,
  onObjectUrlCreated?: (url: string | null) => void,
): Promise<void> {
  return new Promise((resolve, reject) => {
    if (typeof Audio === "undefined") {
      reject(new Error("当前环境不支持音频播放"));
      return;
    }
    if (isCancelled()) {
      resolve();
      return;
    }
    let src = dataUrl;
    let objectUrl: string | null = null;
    if (
      typeof Blob !== "undefined" &&
      typeof URL !== "undefined" &&
      typeof URL.createObjectURL === "function"
    ) {
      const decoded = decodeDataUrlToBytes(dataUrl);
      if (decoded) {
        const blobBytes = new Uint8Array(decoded.bytes);
        objectUrl = URL.createObjectURL(new Blob([blobBytes], { type: decoded.mime }));
        src = objectUrl;
      }
    }
    onObjectUrlCreated?.(objectUrl);
    const cleanupUrl = () => {
      if (objectUrl && typeof URL !== "undefined" && typeof URL.revokeObjectURL === "function") {
        try {
          URL.revokeObjectURL(objectUrl);
        } catch {
          // Ignore revoke errors during teardown.
        }
        objectUrl = null;
        onObjectUrlCreated?.(null);
      }
    };
    const audio = new Audio(src);
    onAudioCreated(audio);
    audio.onended = () => {
      cleanupUrl();
      resolve();
    };
    audio.onerror = () => {
      cleanupUrl();
      reject(new Error("语音音频解码或播放失败"));
    };
    const playPromise = audio.play();
    if (playPromise && typeof playPromise.catch === "function") {
      playPromise.catch((err) => {
        cleanupUrl();
        reject(err instanceof Error ? err : new Error("语音播放被阻止"));
      });
    }
  });
}

function pickLocalVoice(text: string): SpeechSynthesisVoice | null {
  if (typeof window === "undefined" || !("speechSynthesis" in window)) return null;
  const voices = window.speechSynthesis.getVoices?.() ?? [];
  if (voices.length === 0) return null;
  const hasCjk = /[\u4e00-\u9fff]/.test(text);
  if (hasCjk) {
    return (
      voices.find((v) => v.lang.toLowerCase() === "zh-cn") ??
      voices.find((v) => v.lang.toLowerCase().startsWith("zh")) ??
      null
    );
  }
  return (
    voices.find((v) => v.lang.toLowerCase().startsWith("en")) ??
    voices[0] ??
    null
  );
}

function speakWithSystemSynthesis(text: string, isCancelled: () => boolean): Promise<void> {
  return new Promise((resolve, reject) => {
    if (
      typeof window === "undefined" ||
      typeof SpeechSynthesisUtterance === "undefined" ||
      !("speechSynthesis" in window)
    ) {
      reject(new Error("系统本地语音朗读不可用"));
      return;
    }
    if (isCancelled()) {
      resolve();
      return;
    }
    const synth = window.speechSynthesis;
    const hadPending = Boolean(synth.speaking || synth.pending);
    if (hadPending) {
      try {
        synth.cancel();
      } catch {
        // Ignore cancel failures before speaking a replacement utterance.
      }
    }
    const startSpeak = () => {
      if (isCancelled()) {
        resolve();
        return;
      }
      const utterance = new SpeechSynthesisUtterance(text);
      const chosen = pickLocalVoice(text);
      if (chosen) {
        utterance.voice = chosen;
        utterance.lang = chosen.lang;
      } else if (/[\u4e00-\u9fff]/.test(text)) {
        utterance.lang = "zh-CN";
      }
      utterance.onend = () => resolve();
      utterance.onerror = () => reject(new Error("系统本地语音朗读失败"));
      synth.speak(utterance);
    };
    if (hadPending) {
      setTimeout(startSpeak, 40);
    } else {
      startSpeak();
    }
  });
}

export class VoiceSpeechPlayer {
  private currentAudio: HTMLAudioElement | null = null;
  private currentObjectUrl: string | null = null;
  private audioContext: AudioContext | null = null;
  private currentBufferSource: AudioBufferSourceNode | null = null;
  private generation = 0;
  private speakingActive = false;

  unlock(): void {
    if (typeof AudioContext === "undefined") return;
    try {
      if (!this.audioContext || this.audioContext.state === "closed") {
        this.audioContext = new AudioContext();
      }
      if (this.audioContext.state === "suspended") {
        void this.audioContext.resume().catch(() => {});
      }
    } catch {
      // Ignore environments where AudioContext cannot be constructed.
    }
  }

  private playViaWebAudio(dataUrl: string, isCancelled: () => boolean): Promise<void> {
    return new Promise((resolve, reject) => {
      if (typeof AudioContext === "undefined") {
        reject(new Error("WebAudio 不可用"));
        return;
      }
      const decoded = decodeDataUrlToBytes(dataUrl);
      if (!decoded) {
        reject(new Error("音频数据格式无效"));
        return;
      }
      try {
        if (!this.audioContext || this.audioContext.state === "closed") {
          this.audioContext = new AudioContext();
        }
      } catch (err) {
        reject(err instanceof Error ? err : new Error("WebAudio 初始化失败"));
        return;
      }
      const ctx = this.audioContext;
      const arrayBuf = decoded.bytes.buffer.slice(
        decoded.bytes.byteOffset,
        decoded.bytes.byteOffset + decoded.bytes.byteLength,
      ) as ArrayBuffer;
      ctx
        .resume()
        .catch(() => {})
        .then(() => ctx.decodeAudioData(arrayBuf))
        .then((buffer) => {
          if (isCancelled()) {
            resolve();
            return;
          }
          const source = ctx.createBufferSource();
          source.buffer = buffer;
          source.connect(ctx.destination);
          this.currentBufferSource = source;
          source.onended = () => {
            if (this.currentBufferSource === source) {
              this.currentBufferSource = null;
            }
            resolve();
          };
          source.start(0);
        })
        .catch((err) => {
          reject(err instanceof Error ? err : new Error("WebAudio 解码播放失败"));
        });
    });
  }

  stop(): void {
    this.generation += 1;
    const hadActiveSpeech = this.speakingActive;
    this.speakingActive = false;
    if (this.currentBufferSource) {
      const src = this.currentBufferSource;
      this.currentBufferSource = null;
      src.onended = null;
      try {
        src.stop();
      } catch {
        // Ignore already-stopped source errors.
      }
      try {
        src.disconnect();
      } catch {
        // Ignore disconnect errors.
      }
    }
    if (this.currentAudio) {
      this.currentAudio.onended = null;
      this.currentAudio.onerror = null;
      this.currentAudio.pause();
      this.currentAudio.src = "";
      this.currentAudio = null;
    }
    if (
      this.currentObjectUrl &&
      typeof URL !== "undefined" &&
      typeof URL.revokeObjectURL === "function"
    ) {
      try {
        URL.revokeObjectURL(this.currentObjectUrl);
      } catch {
        // Ignore revoke errors during teardown.
      }
      this.currentObjectUrl = null;
    } else {
      this.currentObjectUrl = null;
    }
    if (typeof window !== "undefined" && "speechSynthesis" in window) {
      const synth = window.speechSynthesis;
      if (hadActiveSpeech || synth.speaking || synth.pending) {
        try {
          synth.cancel();
        } catch {
          // Ignore browser cancel errors during teardown.
        }
      }
    }
  }

  async speak(rawText: string, options: SpeechSpeakOptions = {}): Promise<SpeechPlaybackResult> {
    this.stop();
    this.unlock();
    const gen = this.generation;
    const isCancelled = () => gen !== this.generation;
    const cleaned = stripMarkdownForSpeech(rawText);
    if (!cleaned) {
      return { source: "hermes", notice: null };
    }

    let primaryError: unknown = null;
    if (options.speakAudio) {
      try {
        const res = await options.speakAudio(cleaned, options.profile);
        if (isCancelled()) return { source: "hermes", notice: null };
        if (!res?.data_url) {
          throw new Error("Hermes 未返回可播放音频");
        }
        options.onPlaying?.();
        this.speakingActive = true;
        try {
          await playDataUrl(
            res.data_url,
            isCancelled,
            (audio) => {
              this.currentAudio = audio;
            },
            (url) => {
              this.currentObjectUrl = url;
            },
          );
        } catch (audioErr) {
          this.currentAudio = null;
          if (isCancelled()) return { source: "hermes", notice: null };
          if (typeof AudioContext !== "undefined") {
            await this.playViaWebAudio(res.data_url, isCancelled);
          } else {
            throw audioErr;
          }
        }
        this.currentAudio = null;
        if (!isCancelled()) this.speakingActive = false;
        return { source: "hermes", notice: null };
      } catch (err) {
        this.currentAudio = null;
        if (!isCancelled()) this.speakingActive = false;
        if (isCancelled()) return { source: "hermes", notice: null };
        primaryError = err;
      }
    }

    const fallbackNotice = "Hermes 语音播报暂不可用，已用系统本地朗读";
    try {
      options.onPlaying?.();
      options.onFallback?.(fallbackNotice);
      this.speakingActive = true;
      await speakWithSystemSynthesis(cleaned, isCancelled);
      if (!isCancelled()) this.speakingActive = false;
      return { source: "system_fallback", notice: fallbackNotice };
    } catch (fallbackErr) {
      if (!isCancelled()) this.speakingActive = false;
      if (isCancelled()) return { source: "system_fallback", notice: null };
      if (primaryError instanceof Error) {
        throw primaryError;
      }
      throw fallbackErr instanceof Error ? fallbackErr : new Error("语音朗读失败");
    }
  }
}
