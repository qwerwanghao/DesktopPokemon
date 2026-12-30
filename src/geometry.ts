import type { Monitor } from "./ipc";

export function snapTarget(monitors: Monitor[], selected: string) {
  return monitors.find((m) => m.id === selected) ?? monitors.find((m) => m.is_primary) ?? monitors[0];
}

// Enter on the first hit. A single missed ray at the silhouette must not
// interrupt a drag. Leaving the window entirely always releases immediately.
export function hitState(previous: number, hit: boolean | null) {
  return hit === null ? 0 : hit ? 2 : Math.max(0, previous - 1);
}
