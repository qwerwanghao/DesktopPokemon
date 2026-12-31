export function maskParams(search: string) {
  const params = new URLSearchParams(search);
  const ms = Number(params.get("duration_ms"));
  return { runId: params.get("run_id"), duration: Number.isSafeInteger(ms) && ms > 0 ? ms : 20_000 };
}

// Both Esc and the button share this one-shot exit. A natural end never confirms
// a health outcome. The director owns the clock and the verification class.
export function countdown(
  { runId, duration }: ReturnType<typeof maskParams>,
  display: (seconds: number) => void,
  skip: (id: string) => Promise<unknown>,
  close: () => void,
  waitForDisplay = false,
) {
  let ended = false;
  let timer: ReturnType<typeof setInterval> | undefined;
  function start() {
    if (ended || timer !== undefined) return;
    const end = Date.now() + duration;
    timer = setInterval(() => {
      const seconds = Math.max(0, Math.ceil((end - Date.now()) / 1000));
      display(seconds);
      if (!seconds) void finish(false);
    }, 100);
  }
  if (!waitForDisplay) start();
  function dispose() {
    ended = true;
    clearInterval(timer);
  }
  async function finish(skipped: boolean) {
    if (ended) return;
    dispose();
    try {
      if (skipped && runId) await skip(runId);
    } finally {
      close();
    }
  }
  return { skip: () => finish(true), dispose, start };
}
