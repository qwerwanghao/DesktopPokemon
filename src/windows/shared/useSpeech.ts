import { useEffect, useRef, useState } from "react";
import * as ipc from "../../ipc";

// A stop invalidates the preceding invocation before the native cancellation rejects it.
export function useSpeech(fail: (error: unknown) => void) {
  const epoch = useRef(0);
  const active = useRef(false);
  const [speaking, set] = useState("");
  useEffect(
    () => () => {
      epoch.current++;
      if (active.current) void ipc.ttsStop().catch(() => {});
    },
    [],
  );
  async function play(key = "", text = "") {
    const generation = ++epoch.current;
    active.current = !!key;
    set(key);
    try {
      if (key) await ipc.ttsSpeak(text);
      else await ipc.ttsStop();
    } catch (e) {
      if (generation === epoch.current) fail(e);
    } finally {
      if (generation === epoch.current) {
        active.current = false;
        set("");
      }
    }
  }
  return { speaking, play };
}
