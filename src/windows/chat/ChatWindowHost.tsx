import { useEffect, useMemo, useState } from "react";
import type { PetId } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { ChatWindow } from "./ChatWindow";

function readInitialFocus(): { sessionId: string | null; requestId: string | null } {
  if (typeof location === "undefined") return { sessionId: null, requestId: null };
  const params = new URLSearchParams(location.search);
  return {
    sessionId: params.get("session"),
    requestId: params.get("request"),
  };
}

function toPetId(id: string | null | undefined): PetId {
  return id === "gengar" || id === "maple" ? id : "pikachu";
}

export function ChatWindowHost() {
  const api = useMemo(() => ipc.createHermesApi("chat"), []);
  const initial = useMemo(readInitialFocus, []);
  const [pet, setPet] = useState<PetId>("pikachu");
  const [focusSession, setFocusSession] = useState<{
    sessionId?: string | null;
    requestId?: string | null;
    nonce: number;
  } | null>(
    initial.sessionId ? { sessionId: initial.sessionId, requestId: initial.requestId, nonce: 1 } : null,
  );
  const [emergencyNonce, setEmergencyNonce] = useState(0);

  useEffect(() => {
    void api
      .getStatus()
      .then((st) => {
        if (st.active_pet) setPet(toPetId(st.active_pet));
      })
      .catch(() => {});
    const stopFocus = ipc.onHost<ipc.FocusSessionPayload>("chat", "chat-focus-session", (payload) => {
      if (payload?.session_id) {
        setFocusSession({
          sessionId: payload.session_id,
          requestId: payload.request_id ?? null,
          nonce: Date.now(),
        });
      }
      void ipc.hermesMarkRead(payload?.session_id ?? undefined).catch(() => {});
    });
    const stopEmergency = ipc.onHost("chat", "chat-emergency", () => {
      setEmergencyNonce((n) => n + 1);
    });
    const stopPet = ipc.onHost<string>("chat", "pet-changed", (nextPet) => {
      if (nextPet) setPet(toPetId(nextPet));
    });
    const onFocus = () => {
      void ipc.hermesMarkRead().catch(() => {});
    };
    window.addEventListener("focus", onFocus);
    return () => {
      stopFocus();
      stopEmergency();
      stopPet();
      window.removeEventListener("focus", onFocus);
    };
  }, [api]);

  return (
    <ChatWindow
      api={api}
      pet={pet}
      initialActiveSessionId={initial.sessionId}
      focusSession={focusSession}
      emergencyNonce={emergencyNonce}
      onOpenSettings={() => void ipc.openDashboardTab("hermes")}
      onSessionFocused={(sessionId) => void ipc.hermesMarkRead(sessionId).catch(() => {})}
    />
  );
}
