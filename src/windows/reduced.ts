import { useEffect, useState } from "react";

// Stage and the transient overlay share the same local webview origin.
const key = "pet.reduced";
export function readReduced() {
  const fallback = matchMedia("(prefers-reduced-motion: reduce)").matches;
  try {
    const value = localStorage.getItem(key);
    return value === null ? fallback : value === "true";
  } catch {
    return fallback;
  }
}
export function useReduced() {
  const [value, set] = useState(readReduced);
  useEffect(() => {
    const sync = () => set(readReduced());
    window.addEventListener("storage", sync);
    return () => window.removeEventListener("storage", sync);
  }, []);
  return [
    value,
    (next: boolean) => {
      set(next);
      try {
        localStorage.setItem(key, String(next));
      } catch {
        /* Retain window-local choice. */
      }
    },
  ] as const;
}
