// [V1-Must] One user gesture owns one stream, including a late permission reply.
const rate = 16_000;
const seconds = 30;

export function toPcm(samples: Float32Array, sampleRate: number): Uint8Array {
  if (!Number.isFinite(sampleRate) || sampleRate < rate) throw Error("不支持的采样率");
  const stride = sampleRate / rate;
  const length = Math.min(rate * seconds, Math.floor(samples.length / stride));
  const pcm = new Uint8Array(length * 2);
  const view = new DataView(pcm.buffer);
  for (let i = 0, start = 0; i < length; ++i) {
    const end = Math.floor((i + 1) * stride);
    let sum = 0;
    for (let j = start; j < end; ++j) sum += samples[j];
    const v = Math.min(1, Math.max(-1, sum / (end - start)));
    view.setInt16(2 * i, Math.round(v < 0 ? v * 32768 : v * 32767), true);
    start = end;
  }
  return pcm;
}

interface Capture {
  stream?: MediaStream;
  context?: AudioContext;
  processor?: ScriptProcessorNode;
  chunks: Float32Array[];
  timer: ReturnType<typeof setTimeout>;
}

export class PushToTalk {
  private capture?: Capture;
  constructor(
    private level: (amplitude: number | null) => void,
    private upload: (pcm: Uint8Array) => Promise<void>,
    private fail: (e: unknown) => void,
  ) {}

  async start() {
    if (this.capture) return;
    const session: Capture = { chunks: [], timer: setTimeout(() => this.release(), seconds * 1000) };
    this.capture = session;
    this.level(0);
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 }, video: false });
      if (this.capture !== session) {
        stream.getTracks().forEach((track) => track.stop());
        return;
      }
      session.stream = stream;
      const context = (session.context = new AudioContext());
      const source = context.createMediaStreamSource(stream);
      // Let Web Audio mix multi-channel input down before collecting mono samples.
      const node = (session.processor = context.createScriptProcessor(2048, 1, 1));
      let count = 0;
      node.onaudioprocess = (event) => {
        if (this.capture !== session) return;
        const data = event.inputBuffer.getChannelData(0).slice(0, seconds * context.sampleRate - count);
        session.chunks.push(data);
        count += data.length;
        let peak = 0;
        for (const v of data) peak = Math.max(peak, Math.abs(v));
        this.level(Math.min(1, peak));
        if (count >= seconds * context.sampleRate) this.release();
      };
      source.connect(node);
      node.connect(context.destination); // output buffer is silent
      await context.resume();
    } catch {
      if (this.capture === session) {
        this.release(false);
        this.fail(Error("麦克风不可用，请检查设备或授权"));
      }
    }
  }

  release(send = true) {
    const session = this.capture;
    if (!session) return;
    this.capture = undefined;
    clearTimeout(session.timer);
    session.stream?.getTracks().forEach((track) => track.stop());
    if (session.processor) {
      session.processor.onaudioprocess = null;
      session.processor.disconnect();
    }
    void session.context?.close().catch(() => {});
    this.level(null);
    const { chunks, context } = session;
    if (!send || !context || !chunks.length) {
      chunks.forEach((chunk) => chunk.fill(0));
      if (send) this.fail(Error("未录到声音，请按住说话"));
      return;
    }
    const all = new Float32Array(chunks.reduce((size, chunk) => size + chunk.length, 0));
    let start = 0;
    for (const chunk of chunks) {
      all.set(chunk, start);
      start += chunk.length;
      chunk.fill(0);
    }
    try {
      const pcm = toPcm(all, context.sampleRate);
      void this.upload(pcm)
        .catch(this.fail)
        .finally(() => pcm.fill(0));
    } catch (e) {
      this.fail(e);
    } finally {
      all.fill(0);
    }
  }
}
