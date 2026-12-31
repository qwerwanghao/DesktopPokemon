// Invalidate both the timer and in-flight writes, including hide/show during an IPC.
export function visiblePolling(refresh: (current: () => boolean) => Promise<void>) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  let visible = false;
  return {
    setVisible(next: boolean) {
      if (visible === next) return;
      visible = next;
      clearTimeout(timer);
      const epoch = ++generation;
      if (!visible) return;
      const current = () => generation === epoch;
      async function run() {
        await refresh(current);
        if (current()) timer = setTimeout(run, 1000);
      }
      void run();
    },
    get visible() {
      return visible;
    },
  };
}
