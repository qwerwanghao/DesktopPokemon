// Lightweight local-only WebAudio microphone amplitude meter for live PTT visual bars.
// Never records or uploads audio; Hermes handles actual voice capture and ASR.

export interface MicLevelHandle {
  stop(): void;
}

export async function startMicLevelMeter(
  onLevel: (level: number) => void,
): Promise<MicLevelHandle | null> {
  if (
    typeof navigator === "undefined" ||
    !navigator.mediaDevices ||
    typeof navigator.mediaDevices.getUserMedia !== "function" ||
    typeof AudioContext === "undefined"
  ) {
    return null;
  }

  let stream: MediaStream | null = null;
  let ctx: AudioContext | null = null;
  let rafId = 0;
  let stopped = false;

  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true },
      video: false,
    });
    if (stopped) {
      stream.getTracks().forEach((t) => t.stop());
      return null;
    }
    ctx = new AudioContext();
    const source = ctx.createMediaStreamSource(stream);
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 256;
    analyser.smoothingTimeConstant = 0.65;
    source.connect(analyser);
    const samples = new Uint8Array(analyser.frequencyBinCount);

    const tick = () => {
      if (stopped) return;
      analyser.getByteTimeDomainData(samples);
      let sumSq = 0;
      for (let i = 0; i < samples.length; i++) {
        const norm = (samples[i] - 128) / 128;
        sumSq += norm * norm;
      }
      const rms = Math.sqrt(sumSq / samples.length);
      onLevel(Math.min(1, rms * 3.2));
      rafId = requestAnimationFrame(tick);
    };
    await ctx.resume().catch(() => {});
    rafId = requestAnimationFrame(tick);

    return {
      stop() {
        if (stopped) return;
        stopped = true;
        if (rafId) cancelAnimationFrame(rafId);
        stream?.getTracks().forEach((t) => t.stop());
        void ctx?.close().catch(() => {});
        onLevel(0);
      },
    };
  } catch {
    stopped = true;
    stream?.getTracks().forEach((t) => t.stop());
    void ctx?.close().catch(() => {});
    return null;
  }
}

export async function probeAudioInputAvailable(): Promise<boolean> {
  if (
    typeof navigator === "undefined" ||
    !navigator.mediaDevices ||
    typeof navigator.mediaDevices.enumerateDevices !== "function"
  ) {
    return false;
  }
  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    if (!Array.isArray(devices)) return false;
    // Before microphone permission is granted, browsers still expose unlabeled
    // audioinput entries (label === "", deviceId === "") when a mic exists.
    return devices.some((device) => device.kind === "audioinput");
  } catch {
    return false;
  }
}

export function watchAudioDeviceChanges(onChange: () => void): () => void {
  if (typeof navigator === "undefined" || !navigator.mediaDevices) {
    return () => {};
  }
  const mediaDevices = navigator.mediaDevices;
  const handler = () => {
    onChange();
  };
  if (typeof mediaDevices.addEventListener === "function") {
    mediaDevices.addEventListener("devicechange", handler);
    return () => {
      mediaDevices.removeEventListener?.("devicechange", handler);
    };
  }
  return () => {};
}
