import { defaultStage, onHost, stagePreferences, zoomPet, type StageSettings } from "../../ipc";

// A burst of wheel events should resize once, not rewrite the config for each tick.
export function bindStageSettings(
  canvas: HTMLCanvasElement,
  apply: (settings: StageSettings) => void,
  failed: () => void,
) {
  let current = defaultStage;
  let serial = 0;
  let pending: number | undefined;
  let timeout: number | undefined;
  let disposed = false;
  const receive = (next: StageSettings) => {
    if (disposed) return;
    serial++;
    if (next.click_through || next.scale_percent !== current.scale_percent) {
      window.clearTimeout(timeout);
      pending = undefined;
    }
    current = next;
    apply(next);
  };
  const refresh = () => {
    const id = ++serial;
    void stagePreferences()
      .then((data) => {
        if (serial === id && data) receive(data);
      })
      .catch(() => {
        if (!disposed && serial === id) failed();
      });
  };
  const stop = onHost<StageSettings>("pet-stage", "stage-settings", receive);
  refresh();
  function wheel(event: WheelEvent) {
    if (!event.ctrlKey) return;
    event.preventDefault();
    if (current.click_through || !event.deltaY) return;
    pending = Math.max(75, Math.min(150, (pending ?? current.scale_percent) - 5 * Math.sign(event.deltaY)));
    window.clearTimeout(timeout);
    timeout = window.setTimeout(() => {
      const scale = pending;
      pending = undefined;
      if (scale === undefined || scale === current.scale_percent || disposed) return;
      const id = ++serial;
      void zoomPet(scale)
        .then((next) => {
          if (id === serial && next) receive(next);
        })
        .catch(() => {
          if (!disposed) failed();
        });
    }, 100);
  }
  canvas.addEventListener("wheel", wheel, { passive: false });
  return {
    refresh,
    dispose() {
      disposed = true;
      window.clearTimeout(timeout);
      canvas.removeEventListener("wheel", wheel);
      stop();
    },
  };
}
