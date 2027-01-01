import { useEffect, useMemo, useRef, useState } from "react";
import { petLabels, type PetId } from "../../engine3d/types";
import * as ipc from "../../ipc";
import {
  applyConnectionChangedEvent,
  MessageStreamView,
  planRegenerate,
  shouldCommitVoiceTranscript,
  VoiceComposerBar,
  type VoiceTranscriptDedupeState,
} from "../chat/ChatWindow";
import { userMessage } from "../shared/errors";
import {
  DEFAULT_HERMES_SETTINGS,
  type ChatMessage,
  type HermesApprovalRequest,
  type HermesChatApi,
  type HermesEvent,
  type HermesSettings,
  type HermesStatus,
  type HermesVoiceState,
} from "../shared/hermesTypes";
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import { startMicLevelMeter, type MicLevelHandle } from "../shared/micLevel";
import "./spotlight.css";

export interface SpotlightProps {
  api?: HermesChatApi;
  pet?: PetId;
  initialStatus?: HermesStatus | null;
  initialSettings?: HermesSettings | null;
  initialMessages?: ChatMessage[];
  initialActiveSessionId?: string | null;
  initialPendingApproval?: HermesApprovalRequest | null;
  initialVoice?: HermesVoiceState | null;
  initialEphemeral?: boolean;
  initialStreaming?: boolean;
}

const DEFAULT_VOICE: HermesVoiceState = {
  available: true,
  recording: false,
  speaking: false,
  level: 0,
  partial: "",
  remote: false,
  provider_label: null,
  fee_notice: null,
  error: null,
};

function readInitialQuery(): { sessionId: string | null; requestId: string | null } {
  if (typeof location === "undefined") return { sessionId: null, requestId: null };
  const params = new URLSearchParams(location.search);
  return {
    sessionId: params.get("session"),
    requestId: params.get("request"),
  };
}

function toPetId(id: string | null | undefined, fallback: PetId): PetId {
  return id === "pikachu" || id === "gengar" || id === "maple" ? id : fallback;
}

export function Spotlight({
  api,
  pet: initialPet = "pikachu",
  initialStatus = null,
  initialSettings = null,
  initialMessages = [],
  initialActiveSessionId = null,
  initialPendingApproval = null,
  initialVoice = null,
  initialEphemeral = false,
  initialStreaming = false,
}: SpotlightProps = {}) {
  const client = useMemo(() => api ?? ipc.createHermesApi("spotlight"), [api]);
  const initialQuery = useMemo(readInitialQuery, []);
  const [pet, setPet] = useState<PetId>(toPetId(initialStatus?.active_pet, initialPet));
  const [status, setStatus] = useState<HermesStatus | null>(initialStatus);
  const [settings, setSettings] = useState<HermesSettings | null>(initialSettings);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(
    initialActiveSessionId ?? initialQuery.sessionId,
  );
  const [messages, setMessages] = useState<ChatMessage[]>(initialMessages);
  const [ephemeral, setEphemeral] = useState(initialEphemeral);
  const [composerText, setComposerText] = useState("");
  const [streaming, setStreaming] = useState(initialStreaming);
  const [pendingApproval, setPendingApproval] = useState<HermesApprovalRequest | null>(
    initialPendingApproval,
  );
  const [approvalBusy, setApprovalBusy] = useState(false);
  const [voice, setVoice] = useState<HermesVoiceState>(initialVoice ?? DEFAULT_VOICE);
  const [speakingMessageId, setSpeakingMessageId] = useState<string | null>(null);
  const [error, setError] = useState("");

  const bar = useRef<HTMLDivElement>(null);
  const activeSessionRef = useRef<string | null>(activeSessionId);
  activeSessionRef.current = activeSessionId;
  const settingsRef = useRef<HermesSettings | null>(settings);
  settingsRef.current = settings;
  const ephemeralRef = useRef(ephemeral);
  ephemeralRef.current = ephemeral;
  const micMeterRef = useRef<MicLevelHandle | null>(null);
  const voiceDedupeRef = useRef<VoiceTranscriptDedupeState>({
    turnId: 0,
    turnActive: false,
    turnCommitted: false,
    lastText: "",
    lastAt: 0,
  });

  const enabled = settings?.enabled ?? status?.enabled ?? false;
  const connected = enabled && status?.connection_state === "connected";
  const boundProfile =
    settings?.pet_profiles[pet] ?? status?.active_profile ?? "default";
  const boundProfileRef = useRef(boundProfile);
  boundProfileRef.current = boundProfile;

  const fail = (e: unknown) => setError(userMessage(e, "操作未完成，请重试。"));

  async function resumeTargetSession(sessionId: string, requestId?: string | null) {
    try {
      const resumed = await client.resumeSession(sessionId);
      setActiveSessionId(resumed.session.id);
      activeSessionRef.current = resumed.session.id;
      setMessages(resumed.messages);
      setEphemeral(resumed.session.ephemeral);
      if (resumed.open_requests?.length) {
        const matched = requestId
          ? resumed.open_requests.find((r) => r.request_id === requestId)
          : undefined;
        setPendingApproval(matched ?? resumed.open_requests[0]);
      } else {
        setPendingApproval(null);
      }
      setStreaming(resumed.messages.some((m) => m.streaming));
      void ipc.hermesMarkRead(resumed.session.id).catch(() => {});
    } catch (e) {
      fail(e);
    }
  }

  useEffect(() => {
    let alive = true;
    let lastHeight = 0;
    let lastDpr = 0;

    const syncHeight = () => {
      if (!bar.current) return;
      document.documentElement.scrollTop = 0;
      document.body.scrollTop = 0;
      const goal = Math.max(72, Math.min(540, Math.ceil(bar.current.getBoundingClientRect().height)));
      const dpr = window.devicePixelRatio || 1;
      if (goal === lastHeight && dpr === lastDpr) return;
      lastHeight = goal;
      lastDpr = dpr;
      void ipc.spotlightHeight(goal, dpr).catch(fail);
    };

    const refresh = async () => {
      try {
        const [nextSettings, nextStatus] = await Promise.all([
          client.getSettings ? client.getSettings() : ipc.hermesSettingsGet(),
          client.getStatus ? client.getStatus() : Promise.resolve(null),
        ]);
        if (!alive) return;
        const resolvedSettings = nextSettings ?? DEFAULT_HERMES_SETTINGS;
        setSettings(resolvedSettings);
        if (nextStatus) {
          setStatus(nextStatus);
          if (nextStatus.active_pet) setPet((cur) => toPetId(nextStatus.active_pet, cur));
        }
        setError("");
        if (resolvedSettings.enabled && nextStatus?.connection_state === "connected") {
          if (client.getVoiceState) {
            const v = await client.getVoiceState().catch(() => null);
            if (alive && v) setVoice(v);
          }
          const sid = activeSessionRef.current ?? nextStatus.active_session_id ?? null;
          if (sid) {
            await resumeTargetSession(sid, initialQuery.requestId);
          }
        }
      } catch (e) {
        if (alive) fail(e);
      }
    };

    // CRITICAL: Blur & Escape hide Spotlight ONLY — NEVER cancel an active Hermes turn!
    const closeOnly = () => {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      void ipc.hideSpotlight().catch(fail);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) closeOnly();
    };

    const observe = new ResizeObserver(syncHeight);
    if (bar.current) observe.observe(bar.current);

    const stopShown = ipc.onHost("spotlight", "spotlight-shown", () => {
      syncHeight();
      void ipc.hermesMarkRead(activeSessionRef.current ?? undefined).catch(() => {});
      void refresh();
    });

    const stopFocus = ipc.onHost<ipc.FocusSessionPayload>(
      "spotlight",
      "hermes-focus-session",
      (payload) => {
        if (payload?.session_id) {
          void resumeTargetSession(payload.session_id, payload.request_id);
        } else {
          void refresh();
        }
      },
    );

    const stopEmergency = ipc.onHost("spotlight", "spotlight-emergency", () => {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      setStreaming(false);
      setSpeakingMessageId(null);
      setVoice((prev) => ({ ...prev, recording: false, speaking: false, level: 0, partial: "" }));
      setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
    });

    const stopPet = ipc.onHost<string>("spotlight", "pet-changed", (nextPet) => {
      if (nextPet) setPet((cur) => toPetId(nextPet, cur));
    });

    const stopHermes = client.subscribe?.((event: HermesEvent) => {
      if (!alive) return;
      switch (event.type) {
        case "connection_changed":
          setStatus((prev) =>
            applyConnectionChangedEvent(prev ?? undefined, event, boundProfileRef.current),
          );
          if (event.connection_state === "connected") {
            setSettings((prev) => ({ ...(prev ?? DEFAULT_HERMES_SETTINGS), enabled: true }));
          } else if (event.connection_state === "disconnected") {
            void (client.getSettings ? client.getSettings() : ipc.hermesSettingsGet())
              .then((next) => {
                if (alive && next) setSettings(next);
              })
              .catch(() => {});
          }
          break;
        case "message_start":
          if (!activeSessionRef.current || event.session_id === activeSessionRef.current) {
            if (!activeSessionRef.current) {
              setActiveSessionId(event.session_id);
              activeSessionRef.current = event.session_id;
            }
            setStreaming(true);
            setMessages((prev) => {
              if (prev.some((m) => m.id === event.message_id)) return prev;
              return [
                ...prev,
                {
                  id: event.message_id,
                  row_id: event.row_id,
                  role: "assistant",
                  content: "",
                  created_at: Date.now(),
                  streaming: true,
                  profile: event.profile ?? boundProfileRef.current,
                  pet_id: pet,
                  tools: [],
                },
              ];
            });
          }
          break;
        case "message_delta":
          if (event.session_id === activeSessionRef.current) {
            setStreaming(true);
            setMessages((prev) => {
              const exists = prev.some((m) => m.id === event.message_id);
              if (!exists) {
                return [
                  ...prev,
                  {
                    id: event.message_id,
                    role: "assistant",
                    content: event.delta,
                    created_at: Date.now(),
                    streaming: true,
                    pet_id: pet,
                  },
                ];
              }
              return prev.map((m) =>
                m.id === event.message_id
                  ? { ...m, content: m.content + event.delta, streaming: true }
                  : m,
              );
            });
          }
          break;
        case "message_interim":
          if (event.session_id === activeSessionRef.current) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === event.message_id ? { ...m, content: event.content, interim: true } : m,
              ),
            );
          }
          break;
        case "message_complete":
          if (event.session_id === activeSessionRef.current) {
            setStreaming(false);
            setMessages((prev) => {
              const exists = prev.some((m) => m.id === event.message_id);
              if (!exists) {
                if (!event.content && !event.error) return prev;
                return [
                  ...prev,
                  {
                    id: event.message_id,
                    row_id: event.row_id,
                    role: "assistant",
                    content: event.content ?? "",
                    created_at: Date.now(),
                    streaming: false,
                    interim: false,
                    error: event.error ?? null,
                    pet_id: pet,
                    profile: boundProfileRef.current,
                  },
                ];
              }
              return prev.map((m) =>
                m.id === event.message_id
                  ? {
                      ...m,
                      row_id: event.row_id ?? m.row_id,
                      content: event.content ?? m.content,
                      error: event.error ?? m.error,
                      streaming: false,
                      interim: false,
                    }
                  : m,
              );
            });
            if (settingsRef.current?.voice_auto_tts && event.content && client.speakText) {
              setSpeakingMessageId(event.message_id);
              void client
                .speakText(event.message_id, event.content, boundProfileRef.current)
                .catch(() => setSpeakingMessageId(null));
            }
          }
          break;
        case "tool_start":
          if (event.session_id === activeSessionRef.current) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === event.message_id ? { ...m, tools: [...(m.tools ?? []), event.tool] } : m,
              ),
            );
          }
          break;
        case "tool_progress":
          if (event.session_id === activeSessionRef.current) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === event.message_id
                  ? {
                      ...m,
                      tools: (m.tools ?? []).map((t) =>
                        t.id === event.tool_id
                          ? {
                              ...t,
                              summary: event.summary ?? t.summary,
                              result_preview: event.result_preview ?? t.result_preview,
                            }
                          : t,
                      ),
                    }
                  : m,
              ),
            );
          }
          break;
        case "tool_complete":
          if (event.session_id === activeSessionRef.current) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === event.message_id
                  ? {
                      ...m,
                      tools: (m.tools ?? []).map((t) =>
                        t.id === event.tool_id
                          ? {
                              ...t,
                              status: event.status,
                              summary: event.summary ?? t.summary,
                              result_preview: event.result_preview ?? t.result_preview,
                              duration_ms: event.duration_ms ?? t.duration_ms,
                            }
                          : t,
                      ),
                    }
                  : m,
              ),
            );
          }
          break;
        case "approval_opened":
          if (!event.session_id || event.session_id === activeSessionRef.current) {
            setPendingApproval(event.request);
          }
          break;
        case "approval_cancelled":
          setPendingApproval((prev) => (prev?.request_id === event.request_id ? null : prev));
          break;
        case "voice_state":
          setVoice(event.voice);
          if (!event.voice.speaking) setSpeakingMessageId(null);
          break;
        case "voice_partial":
          setVoice((prev) => ({
            ...prev,
            recording: true,
            partial: event.partial,
            level: event.level ?? prev.level,
          }));
          break;
        case "voice_transcript":
          setVoice((prev) => ({ ...prev, recording: false, partial: "", level: 0 }));
          commitVoiceTranscript(event.transcript);
          break;
        case "voice_interrupted":
          setVoice((prev) => ({
            ...prev,
            recording: false,
            speaking: false,
            partial: "",
            level: 0,
            error: event.reason ?? null,
          }));
          setSpeakingMessageId(null);
          break;
      }
    });

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", closeOnly);
    window.addEventListener("resize", syncHeight);
    syncHeight();
    void refresh();

    return () => {
      alive = false;
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      stopShown();
      stopFocus();
      stopEmergency();
      stopPet();
      stopHermes?.();
      observe.disconnect();
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", closeOnly);
      window.removeEventListener("resize", syncHeight);
    };
  }, [client, pet]);

  async function ensureSession(): Promise<string> {
    if (activeSessionRef.current) return activeSessionRef.current;
    const created = await client.createSession({
      profile: boundProfileRef.current,
      ephemeral: ephemeralRef.current,
    });
    setActiveSessionId(created.id);
    activeSessionRef.current = created.id;
    return created.id;
  }

  function commitVoiceTranscript(rawTranscript: string, stopTurnId?: number) {
    const transcript = shouldCommitVoiceTranscript(
      voiceDedupeRef.current,
      rawTranscript,
      Date.now(),
      stopTurnId,
    );
    if (!transcript) return;
    if (settingsRef.current?.voice_auto_send) {
      void sendPromptText(transcript);
    } else {
      setComposerText((prev) => (prev ? `${prev} ${transcript}` : transcript));
    }
  }

  async function sendPromptText(
    text: string,
    options?: {
      regenerateFromRowId?: number;
      isRegenerate?: boolean;
      restoreMessagesOnError?: ChatMessage[];
    },
  ) {
    setError("");
    const trimmed = text.trim();
    if (!trimmed) return;
    try {
      const sid = await ensureSession();
      if (!options?.isRegenerate) {
        setMessages((prev) => [
          ...prev,
          {
            id: `u-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
            role: "user",
            content: trimmed,
            created_at: Date.now(),
          },
        ]);
        setComposerText("");
      }
      setStreaming(true);
      await client.submitPrompt({
        sessionId: sid,
        text: trimmed,
        profile: boundProfileRef.current,
        ephemeral: ephemeralRef.current,
        regenerateFromRowId: options?.regenerateFromRowId,
      });
    } catch (e) {
      setStreaming(false);
      if (options?.restoreMessagesOnError) {
        setMessages(options.restoreMessagesOnError);
      }
      fail(e);
    }
  }

  async function handleStopGeneration() {
    if (!activeSessionRef.current) return;
    try {
      await client.stopGeneration(activeSessionRef.current);
      setStreaming(false);
      setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
    } catch (e) {
      fail(e);
    }
  }

  async function handleApprovalRespond(requestId: string, decision: string, extraValue?: string) {
    setApprovalBusy(true);
    try {
      await client.respondApproval(requestId, decision, extraValue);
      setPendingApproval((prev) => (prev?.request_id === requestId ? null : prev));
    } catch (e) {
      fail(e);
    } finally {
      setApprovalBusy(false);
    }
  }

  function handleRegenerate(assistantMsg: ChatMessage) {
    const plan = planRegenerate(messages, assistantMsg.id);
    if (!plan) return;
    setMessages(plan.sliced);
    void sendPromptText(plan.promptText, {
      regenerateFromRowId: plan.rowId,
      isRegenerate: true,
      restoreMessagesOnError: plan.snapshot,
    });
  }

  async function handleNewQuickSession() {
    setError("");
    setPendingApproval(null);
    if (ephemeral && activeSessionRef.current) {
      void ipc.hermesSessionCloseEphemeral(activeSessionRef.current).catch(() => {});
    }
    setActiveSessionId(null);
    activeSessionRef.current = null;
    setMessages([]);
    setStreaming(false);
  }

  async function handleExpandToChat() {
    try {
      await ipc.openChatWindow(
        activeSessionRef.current ?? undefined,
        pendingApproval?.request_id ?? undefined,
      );
      await ipc.hideSpotlight();
    } catch (e) {
      fail(e);
    }
  }

  async function handleVoiceStart() {
    if (!client.startVoiceRecord) return;
    setError("");
    voiceDedupeRef.current = {
      turnId: voiceDedupeRef.current.turnId + 1,
      turnActive: true,
      turnCommitted: false,
      lastText: "",
      lastAt: 0,
    };
    setVoice((prev) => ({ ...prev, recording: true, partial: "", error: null }));
    micMeterRef.current?.stop();
    void startMicLevelMeter((lvl) => {
      setVoice((prev) => (prev.recording ? { ...prev, level: lvl } : prev));
    }).then((handle) => {
      if (voiceDedupeRef.current.turnActive) {
        micMeterRef.current = handle;
      } else {
        handle?.stop();
      }
    });
    try {
      await client.startVoiceRecord(activeSessionRef.current ?? undefined);
    } catch (e) {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      voiceDedupeRef.current.turnActive = false;
      setVoice((prev) => ({
        ...prev,
        recording: false,
        available: false,
        error: userMessage(e, "麦克风不可用"),
      }));
    }
  }

  async function handleVoiceStop(cancel = false) {
    if (!client.stopVoiceRecord) return;
    micMeterRef.current?.stop();
    micMeterRef.current = null;
    const stopTurnId = voiceDedupeRef.current.turnId;
    setVoice((prev) => ({ ...prev, recording: false, partial: "", level: 0 }));
    try {
      const transcript = await client.stopVoiceRecord(activeSessionRef.current ?? undefined, cancel);
      if (!cancel && typeof transcript === "string") {
        commitVoiceTranscript(transcript, stopTurnId);
      } else {
        voiceDedupeRef.current.turnActive = false;
      }
    } catch (e) {
      voiceDedupeRef.current.turnActive = false;
      setVoice((prev) => ({
        ...prev,
        error: userMessage(e, "语音识别失败"),
      }));
    }
  }

  async function handleSpeak(messageId: string, text: string) {
    if (!client.speakText) return;
    setSpeakingMessageId(messageId);
    try {
      await client.speakText(messageId, text, boundProfileRef.current);
    } catch (e) {
      setSpeakingMessageId(null);
      fail(e);
    }
  }

  async function handleStopSpeaking() {
    setSpeakingMessageId(null);
    if (!client.stopSpeaking) return;
    try {
      await client.stopSpeaking();
    } catch (e) {
      fail(e);
    }
  }

  if (!connected) {
    return (
      <div className="spotlight" ref={bar}>
        <section className="spot-bar" style={{ flexWrap: "wrap", gap: "10px" }}>
          <PetCrestIcon pet={pet} />
          <div style={{ flex: "1 1 240px", minWidth: 0 }}>
            <strong>{enabled ? "Hermes 网关未连接" : "尚未接入 Hermes"}</strong>
            <p className="notice" style={{ margin: "2px 0 0" }}>
              {enabled
                ? "已开启 Hermes 设置，请前往控制面板检查本机 Hermes 网关连接状态。"
                : "开启并连接本机 Hermes Agent 后即可对话；未接入时桌宠与智能提醒仍可独立运行。"}
            </p>
          </div>
          <div className="spot-actions">
            <button
              type="button"
              className="primary"
              onClick={() => {
                void ipc
                  .openDashboardTab("hermes")
                  .then(() => ipc.hideSpotlight())
                  .catch(fail);
              }}
            >
              打开 Hermes 设置
            </button>
            <button type="button" onClick={() => void ipc.hideSpotlight().catch(fail)}>
              关闭
            </button>
          </div>
        </section>
        {error && (
          <p role="alert" className="notice">
            {error}
          </p>
        )}
      </div>
    );
  }

  return (
    <div className="spotlight spotlight-connected" data-pet={pet} ref={bar}>
      <header className="spot-head">
        <div className="spot-identity">
          <PetAvatar pet={pet} size={24} />
          <strong>{petLabels[pet]}</strong>
          <small>{boundProfile}</small>
          {ephemeral && <span className="spot-ephemeral-pill">临时</span>}
        </div>
        <div className="spot-head-tools">
          <label className="spot-ephemeral-toggle">
            <input
              type="checkbox"
              role="switch"
              aria-label="临时对话"
              checked={ephemeral}
              onChange={(e) => setEphemeral(e.target.checked)}
            />
            <span>临时</span>
          </label>
          <button type="button" onClick={() => void handleNewQuickSession()}>
            新对话
          </button>
          <button type="button" className="primary" onClick={() => void handleExpandToChat()}>
            展开到对话窗
          </button>
          <button type="button" aria-label="收起快捷对话" onClick={() => void ipc.hideSpotlight().catch(fail)}>
            收起
          </button>
        </div>
      </header>

      {(messages.length > 0 || pendingApproval || error) && (
        <div className="spot-stream-wrap">
          <MessageStreamView
            messages={messages}
            pet={pet}
            compact
            streaming={streaming}
            speakingMessageId={speakingMessageId}
            voiceAvailable={voice.available}
            pendingApproval={pendingApproval}
            approvalBusy={approvalBusy}
            onRespondApproval={(id, decision, extra) =>
              void handleApprovalRespond(id, decision, extra)
            }
            onSpeak={client.speakText ? (id, text) => void handleSpeak(id, text) : undefined}
            onStopSpeaking={() => void handleStopSpeaking()}
            onRegenerate={handleRegenerate}
            error={error || null}
          />
        </div>
      )}

      <VoiceComposerBar
        value={composerText}
        onChange={setComposerText}
        onSubmit={(text) => void sendPromptText(text)}
        streaming={streaming}
        onStop={() => void handleStopGeneration()}
        pet={pet}
        compact
        voice={voice}
        autoSend={Boolean(settings?.voice_auto_send)}
        onVoiceStart={client.startVoiceRecord ? () => void handleVoiceStart() : undefined}
        onVoiceStop={client.stopVoiceRecord ? (cancel) => void handleVoiceStop(cancel) : undefined}
      />
    </div>
  );
}
