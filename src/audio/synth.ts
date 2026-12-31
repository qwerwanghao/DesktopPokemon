// [V1-Must] No files or network. One lazy AudioContext per window.
import type { Skill } from "../engine3d/skills";

export const interactions = { pet_head: "摸头", drink_water: "喝水", cheat_caught: "抓包" };
export type Sound = Skill | keyof typeof interactions;
export class Synth {
  private context?: AudioContext;
  private master?: GainNode;
  private voices = new Set<() => void>();
  private generation = 0;
  private disposed = false;
  private quiet = false;
  private volume = 0.38;
  private muted = false;
  setVolume(value: number) {
    this.volume = Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0;
    if (this.master) this.master.gain.value = this.volume;
    if (!this.volume) this.stopAll();
  }
  setMuted(value: boolean) {
    this.muted = value;
    if (value) this.stopAll();
  }
  setEnvironment(hidden: boolean, dnd: boolean, fullscreen: boolean) {
    this.quiet = hidden || dnd || fullscreen;
    if (this.quiet) this.stopAll();
  }
  async play(id: Sound) {
    if (this.disposed || this.muted || this.quiet || !this.volume || typeof AudioContext === "undefined")
      return;
    const generation = this.generation;
    try {
      const ctx = (this.context ??= new AudioContext());
      if (ctx.state === "suspended") {
        // Browsers may leave resume pending until a much later user gesture.
        const requested = performance.now();
        await ctx.resume();
        if (performance.now() - requested > 250) return;
      }
      if (ctx.state !== "running" || generation !== this.generation) return;
      if (!this.master) {
        this.master = ctx.createGain();
        this.master.gain.value = this.volume;
        this.master.connect(ctx.destination);
      }
      if (this.voices.size >= 6) this.voices.values().next().value?.();
      this.schedule(ctx, this.master, id);
    } catch {
      // WebView autoplay policies and device failures must not block visuals.
      this.stopAll();
    }
  }
  private schedule(ctx: AudioContext, out: GainNode, id: Sound) {
    const nodes: AudioNode[] = [],
      sources: AudioScheduledSourceNode[] = [];
    const now = ctx.currentTime;
    const own = <T extends AudioNode>(node: T) => {
      nodes.push(node);
      return node;
    };
    const stop = () => {
      if (!this.voices.delete(stop)) return;
      for (const node of sources) {
        node.onended = null;
        try {
          node.stop();
        } catch {
          /* source may have failed to start */
        }
      }
      for (const node of nodes) node.disconnect();
    };
    this.voices.add(stop);
    let pending = 0;
    function start(node: AudioScheduledSourceNode, at: number, end: number) {
      sources.push(node);
      pending++;
      node.onended = () => {
        if (!--pending) stop();
      };
      node.start(at);
      node.stop(end);
    }
    function envelope(at: number, len: number, level: number, destination: AudioNode = out) {
      const gain = own(ctx.createGain());
      gain.gain.setValueAtTime(0.0001, at);
      gain.gain.exponentialRampToValueAtTime(level, at + Math.min(0.06, len * 0.14));
      gain.gain.exponentialRampToValueAtTime(0.0001, at + len);
      gain.connect(destination);
      return gain;
    }
    function tone(
      type: OscillatorType,
      from: number,
      to: number,
      delay: number,
      len: number,
      level: number,
      destination: AudioNode = out,
    ) {
      const osc = own(ctx.createOscillator()),
        at = now + delay;
      osc.type = type;
      osc.frequency.setValueAtTime(from, at);
      osc.frequency.exponentialRampToValueAtTime(to, at + len);
      osc.connect(envelope(at, len, level, destination));
      start(osc, at, at + len);
      return osc;
    }
    function noiseBuffer(len: number, decay = 0) {
      const buffer = ctx.createBuffer(1, Math.ceil(ctx.sampleRate * len), ctx.sampleRate);
      const data = buffer.getChannelData(0);
      for (let i = 0; i < data.length; i++)
        data[i] = (Math.random() * 2 - 1) * (1 - i / data.length) ** decay;
      return buffer;
    }
    function wind(
      type: BiquadFilterType,
      from: number,
      to: number,
      delay: number,
      len: number,
      level: number,
    ) {
      const src = own(ctx.createBufferSource()),
        filter = own(ctx.createBiquadFilter()),
        at = now + delay;
      src.buffer = noiseBuffer(len);
      filter.type = type;
      filter.frequency.setValueAtTime(from, at);
      filter.frequency.exponentialRampToValueAtTime(to, at + len);
      src.connect(filter);
      filter.connect(envelope(at, len, level));
      start(src, at, at + len);
    }
    switch (id) {
      case "pet_head":
        tone("sine", 590, 840, 0, 0.21, 0.23);
        tone("sine", 840, 1180, 0.095, 0.31, 0.19);
        break;
      case "drink_water":
        tone("sine", 440, 1540, 0, 0.145, 0.32);
        tone("sine", 1230, 1610, 0.072, 0.32, 0.115);
        break;
      case "cheat_caught":
        tone("triangle", 590, 185, 0, 0.31, 0.33);
        break;
      case "quick_attack":
      case "thunderbolt":
      case "thunder_wave": {
        const bolt = id === "thunderbolt",
          dash = id === "quick_attack";
        const at = dash ? 0.28 : 0.61;
        wind("bandpass", dash ? 690 : 4900, dash ? 3800 : 590, at, 0.49, 0.31);
        const arc = tone("sawtooth", dash ? 320 : 780, bolt ? 98 : 1240, at, bolt ? 0.41 : 0.28, 0.092);
        const fm = own(ctx.createOscillator()),
          depth = own(ctx.createGain());
        fm.frequency.value = bolt ? 94 : 46;
        depth.gain.value = bolt ? 194 : 62;
        fm.connect(depth);
        depth.connect(arc.frequency);
        start(fm, now + at, now + at + 0.41);
        if (bolt) wind("lowpass", 280, 54, 0.66, 0.89, 0.55);
        if (!dash) tone("sine", 160, 780, 0, 0.64, 0.18);
        break;
      }
      default: {
        const f = id === "shadow_ball" ? 128 : id === "will_o_wisp" ? 520 : 284;
        const len = id === "hypnosis_night_shade" ? 2.25 : 1.35;
        const verb = own(ctx.createConvolver());
        verb.buffer = noiseBuffer(0.38, 3);
        verb.connect(out);
        const lfo = own(ctx.createOscillator()),
          depth = own(ctx.createGain());
        lfo.frequency.value = 4.3;
        depth.gain.value = f * 0.028;
        lfo.connect(depth);
        for (const detune of [0, 5]) {
          const osc = tone(detune ? "triangle" : "sine", f + detune, f * 0.58 + detune, 0, len, 0.19);
          depth.connect(osc.frequency);
          osc.connect(envelope(now, len, 0.052, verb));
        }
        start(lfo, now, now + len + 0.38);
        wind("bandpass", 280, 1900, 0, len, 0.15);
        if (id === "shadow_ball") tone("sine", 193, 48, 0.93, 0.54, 0.28);
      }
    }
  }
  stopAll() {
    this.generation++;
    for (const stop of this.voices) stop();
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.stopAll();
    this.master?.disconnect();
    void this.context?.close().catch(() => {});
  }
}
