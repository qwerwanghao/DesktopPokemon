import type { ReactNode } from "react";
export function Collapse({ open, children }: { open: boolean; children: ReactNode }) {
  return (
    <div className="collapse" inert={!open} aria-hidden={!open}>
      <div>{children}</div>
    </div>
  );
}
