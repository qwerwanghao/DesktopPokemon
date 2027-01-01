import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { type PetId, petLabels } from "../../engine3d/types";
import { userMessage } from "../shared/errors";
import {
  connectionStateMeta,
  DEFAULT_APPROVAL_CHOICES,
  filterSessions,
  formatRelativeSessionTime,
  groupSessionsByRecency,
  type ChatMessage,
  type HermesApprovalChoice,
  type HermesApprovalKind,
  type HermesApprovalRequest,
  type HermesApprovalRisk,
  type HermesChatApi,
  type HermesEvent,
  type HermesSessionSummary,
  type HermesSettings,
  type HermesStatus,
  type HermesVoiceState,
  type ToolActivity,
} from "../shared/hermesTypes";
import { Icon, PetAvatar, PetCrestIcon } from "../shared/icons";
import { CopyButton, MarkdownView } from "../shared/markdown";
import { startMicLevelMeter, type MicLevelHandle } from "../shared/micLevel";
import "./chat.css";

const APPROVAL_KIND_LABELS: Record<HermesApprovalKind, string> = {
  approval: "命令审批",
  clarify: "确认提问",
  sudo: "提权确认",
  secret: "敏感信息",
};

const APPROVAL_RISK_LABELS: Record<HermesApprovalRisk, string> = {
  low: "低风险",
  medium: "中风险",
  high: "高风险",
  critical: "严重风险",
};

const TOOL_STATUS_LABELS: Record<ToolActivity["status"], string> = {
  running: "执行中…",
  completed: "已完成",
  failed: "失败",
  cancelled: "已取消",
};

function sanitizePetId(id: string | undefined): PetId {
  return id === "gengar" || id === "maple" ? id : "pikachu";
}

function defaultChoicesFor(request: HermesApprovalRequest): readonly HermesApprovalChoice[] {
  if (request.choices.length > 0) return request.choices;
  if (request.kind === "secret") {
    return [
      { id: "submit_secret", label: "提交", value: "submit", tone: "primary" },
      { id: "reject", label: "拒绝", value: "reject", tone: "danger" },
    ];
  }
  return DEFAULT_APPROVAL_CHOICES;
}

export interface ApprovalCardProps {
  request: HermesApprovalRequest;
  busy?: boolean;
  onRespond: (requestId: string, decision: string, extraValue?: string) => void;
}

export function ApprovalCard({ request, busy = false, onRespond }: ApprovalCardProps) {
  const [inputValue, setInputValue] = useState("");
  const choices = defaultChoicesFor(request);
  const isPasswordKind = request.kind === "secret" || request.kind === "sudo";
  const needsInput = isPasswordKind || request.kind === "clarify";

  function isRejectChoice(choice: HermesApprovalChoice): boolean {
    return choice.value === "reject" || choice.value === "cancel" || choice.value === "deny" || choice.tone === "danger";
  }

  function handleChoice(choice: HermesApprovalChoice) {
    const extra = needsInput && !isRejectChoice(choice) ? inputValue : undefined;
    if (isPasswordKind) setInputValue("");
    onRespond(request.request_id, choice.value, extra);
  }

  return (
    <section
      className="chat-approval"
      data-risk={request.risk}
      aria-label={`${APPROVAL_KIND_LABELS[request.kind]}请求`}
    >
      <div className="chat-approval-head">
        <strong>{APPROVAL_KIND_LABELS[request.kind]}</strong>
        <span className="chat-approval-badge">{APPROVAL_RISK_LABELS[request.risk]}</span>
      </div>
      <p>{request.description}</p>
      {request.command && <pre className="chat-approval-cmd">{request.command}</pre>}
      {(request.path || request.host) && (
        <div className="chat-approval-meta">
          {request.path && <span>路径：{request.path}</span>}
          {request.host && <span>目标主机：{request.host}</span>}
        </div>
      )}
      {needsInput && (
        <input
          className="chat-approval-input"
          type={isPasswordKind ? "password" : "text"}
          autoComplete={isPasswordKind ? "new-password" : "off"}
          aria-label={isPasswordKind ? "输入敏感信息（仅本次发送）" : "填写补充答复"}
          placeholder={isPasswordKind ? "仅写入本次请求，不会保存到界面" : "输入你的答复…"}
          value={inputValue}
          disabled={busy}
          onChange={(e) => setInputValue(e.target.value)}
        />
      )}
      <div className="chat-approval-actions">
        {choices.map((choice) => (
          <button
            key={choice.id}
            type="button"
            disabled={busy || (isPasswordKind && !isRejectChoice(choice) && !inputValue)}
            className={choice.tone === "primary" ? "primary" : choice.tone === "danger" ? "danger" : ""}
            onClick={() => handleChoice(choice)}
          >
            {choice.label}
          </button>
        ))}
      </div>
    </section>
  );
}

export const HermesApprovalCard = ApprovalCard;

function ToolChips({ tools }: { tools: readonly ToolActivity[] }) {
  if (tools.length === 0) return null;
  return (
    <div className="chat-tool-chips" aria-label="工具调用记录">
      {tools.map((tool) => (
        <details key={tool.id} className="chat-tool-chip" data-status={tool.status}>
          <summary>
            <span className="chat-tool-dot" aria-hidden="true" />
            <span className="chat-tool-name">{tool.name}</span>
            {tool.summary && <span>· {tool.summary}</span>}
            <span className="chat-tool-status">
              {TOOL_STATUS_LABELS[tool.status]}
              {tool.duration_ms !== undefined ? ` (${tool.duration_ms} ms)` : ""}
            </span>
          </summary>
          {(tool.args_preview || tool.result_preview || tool.summary) && (
            <div className="chat-tool-detail">
              {tool.summary && <small>{tool.summary}</small>}
              {tool.args_preview && <pre>{tool.args_preview}</pre>}
              {tool.result_preview && <pre>{tool.result_preview}</pre>}
            </div>
          )}
        </details>
      ))}
    </div>
  );
}

export interface MessageStreamViewProps {
  messages: readonly ChatMessage[];
  pet?: PetId;
  streaming?: boolean;
  speakingMessageId?: string | null;
  voiceAvailable?: boolean;
  pendingApproval?: HermesApprovalRequest | null;
  approvalBusy?: boolean;
  onRespondApproval?: (requestId: string, decision: string, extraValue?: string) => void;
  onSpeak?: (messageId: string, text: string) => void;
  onStopSpeaking?: () => void;
  onRegenerate?: (message: ChatMessage) => void;
  emptyState?: ReactNode;
  compact?: boolean;
  error?: string | null;
}

export function MessageStreamView({
  messages,
  pet = "pikachu",
  streaming = false,
  speakingMessageId = null,
  voiceAvailable = true,
  pendingApproval = null,
  approvalBusy = false,
  onRespondApproval,
  onSpeak,
  onStopSpeaking,
  onRegenerate,
  emptyState,
  compact = false,
  error = null,
}: MessageStreamViewProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedToBottom = useRef(true);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || !pinnedToBottom.current) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, pendingApproval, streaming, error]);

  function handleScroll() {
    const el = scrollRef.current;
    if (!el) return;
    pinnedToBottom.current = el.scrollHeight - el.scrollTop - el.clientHeight < 64;
  }

  return (
    <div
      className="chat-stream"
      data-compact={compact ? "true" : undefined}
      ref={scrollRef}
      onScroll={handleScroll}
      aria-live="polite"
    >
      {messages.length === 0 && !pendingApproval && !error && (
        <div className="chat-empty">
          {emptyState ?? (
            <>
              <PetAvatar pet={pet} size={compact ? 40 : 48} />
              <strong>跟{petLabels[pet]}开始聊聊吧</strong>
              <small>支持多轮对话、代码高亮、工具审批与按住说话。</small>
            </>
          )}
        </div>
      )}

      {messages.map((msg) => {
        if (msg.role === "system") {
          return (
            <div key={msg.id} className="chat-row chat-row-system">
              <span className="chat-system-note">{msg.content}</span>
            </div>
          );
        }

        if (msg.role === "user") {
          return (
            <div key={msg.id} className="chat-row chat-row-user">
              <div className="chat-bubble chat-bubble-user">{msg.content}</div>
            </div>
          );
        }

        const msgPet = sanitizePetId(msg.pet_id ?? pet);
        const isSpeaking = speakingMessageId === msg.id;
        const canSpeak = Boolean(onSpeak) && (voiceAvailable || isSpeaking);

        return (
          <div key={msg.id} className="chat-row chat-row-assistant" data-pet={msgPet}>
            <PetAvatar pet={msgPet} size={compact ? 30 : 34} />
            <div className="chat-msg-body">
              {msg.tools && msg.tools.length > 0 && <ToolChips tools={msg.tools} />}
              <div className="chat-bubble chat-bubble-assistant">
                {msg.content ? (
                  <>
                    <MarkdownView content={msg.content} streaming={Boolean(msg.streaming)} />
                    {msg.streaming && <span className="chat-stream-cursor" aria-hidden="true" />}
                  </>
                ) : msg.streaming ? (
                  <span className="chat-thinking">正在思考…</span>
                ) : (
                  <span className="chat-thinking">（空回复）</span>
                )}
              </div>
              {msg.error && (
                <p className="chat-msg-error" role="alert">
                  {userMessage(msg.error, "回复生成失败，请稍后重试。")}
                </p>
              )}
              {!msg.streaming && msg.content && (
                <div className="chat-msg-actions">
                  <CopyButton text={msg.content} label="复制" copiedLabel="已复制" />
                  {onSpeak && (
                    <button
                      type="button"
                      disabled={!canSpeak}
                      title={!voiceAvailable && !isSpeaking ? "朗读未配置" : undefined}
                      onClick={() => {
                        if (isSpeaking) onStopSpeaking?.();
                        else onSpeak(msg.id, msg.content);
                      }}
                    >
                      {isSpeaking ? "停止朗读" : voiceAvailable ? "朗读" : "朗读未配置"}
                    </button>
                  )}
                  {onRegenerate && (
                    <button
                      type="button"
                      disabled={streaming}
                      onClick={() => onRegenerate(msg)}
                    >
                      重新生成
                    </button>
                  )}
                </div>
              )}
            </div>
          </div>
        );
      })}

      {pendingApproval && onRespondApproval && (
        <ApprovalCard
          request={pendingApproval}
          busy={approvalBusy}
          onRespond={onRespondApproval}
        />
      )}

      {error && (
        <p className="chat-msg-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

export interface VoiceComposerBarProps {
  value: string;
  onChange: (value: string) => void;
  onSubmit: (text: string) => void;
  streaming?: boolean;
  onStop?: () => void;
  disabled?: boolean;
  pet?: PetId;
  placeholder?: string;
  voice?: HermesVoiceState | null;
  autoSend?: boolean;
  onVoiceStart?: () => void;
  onVoiceStop?: (cancel?: boolean) => void;
  compact?: boolean;
}

export function VoiceComposerBar({
  value,
  onChange,
  onSubmit,
  streaming = false,
  onStop,
  disabled = false,
  pet = "pikachu",
  placeholder,
  voice = null,
  autoSend = false,
  onVoiceStart,
  onVoiceStop,
  compact = false,
}: VoiceComposerBarProps) {
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const micActiveRef = useRef(false);

  const recording = Boolean(voice?.recording);
  const micAvailable = Boolean(onVoiceStart) && voice?.available !== false;
  const level = Math.max(0, Math.min(1, voice?.level ?? 0));

  function sendCurrent() {
    const trimmed = value.trim();
    if (!trimmed || disabled || streaming) return;
    onSubmit(trimmed);
  }

  function handleKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      sendCurrent();
    }
  }

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    sendCurrent();
  }

  function startMic() {
    if (!micAvailable || disabled || streaming || micActiveRef.current) return;
    micActiveRef.current = true;
    onVoiceStart?.();
  }

  function stopMic(cancel = false) {
    if (!micActiveRef.current) return;
    micActiveRef.current = false;
    onVoiceStop?.(cancel);
  }

  function cancelMic() {
    micActiveRef.current = false;
    onVoiceStop?.(true);
  }

  const micHint = !micAvailable
    ? "麦克风不可用，请直接打字"
    : voice?.remote
      ? "按住说话（将上传至远程识别服务，可能计费）"
      : autoSend
        ? "按住说话，松开后直接发送"
        : "按住说话，松开后填入输入框";

  return (
    <form
      className="chat-composer"
      data-pet={pet}
      data-compact={compact ? "true" : undefined}
      onSubmit={handleSubmit}
    >
      {voice?.remote && (
        <div className="chat-remote-badge" role="note">
          <span>
            远程语音识别
            {voice.provider_label ? `（${voice.provider_label}）` : ""}
            ：{voice.fee_notice || "录音片段将上传至远程服务，可能产生费用。"}
          </span>
        </div>
      )}

      {recording && (
        <div className="chat-voice-banner" role="status">
          <span className="chat-audio-bars" aria-hidden="true">
            {[0.38, 0.78, 1, 0.65, 0.42].map((scale) => (
              <i
                key={scale}
                style={{ transform: `scaleY(${0.18 + 0.82 * level * scale})` }}
              />
            ))}
          </span>
          <span className="chat-voice-partial">
            {voice?.partial ? voice.partial : "正在聆听，松开结束录音…"}
          </span>
          <button type="button" onClick={cancelMic}>
            取消
          </button>
        </div>
      )}

      {(voice?.available === false || voice?.error) && (
        <p className="chat-voice-fallback" role="status">
          {voice?.error
            ? `${userMessage(voice.error, "语音暂时不可用")} · 已保留文字输入，可直接打字。`
            : "麦克风不可用，已切换为文字输入。"}
        </p>
      )}

      <div className="chat-composer-row">
        <PetCrestIcon pet={pet} />
        <textarea
          ref={inputRef}
          className="chat-textarea"
          rows={1}
          aria-label="发送消息"
          placeholder={placeholder ?? `跟${petLabels[pet]}说点什么…（Enter 发送，Shift+Enter 换行）`}
          value={value}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={handleKeyDown}
        />
        <button
          type="button"
          className="chat-mic-btn"
          data-recording={recording ? "true" : undefined}
          aria-label="按住说话"
          title={micHint}
          disabled={!micAvailable || disabled || streaming}
          onPointerDown={(e) => {
            if (e.button === 0) {
              e.currentTarget.setPointerCapture?.(e.pointerId);
              startMic();
            }
          }}
          onPointerUp={() => stopMic(false)}
          onPointerCancel={() => stopMic(true)}
          onLostPointerCapture={() => stopMic(true)}
          onKeyDown={(e) => {
            if ((e.key === " " || e.key === "Enter") && !e.repeat) {
              e.preventDefault();
              startMic();
            }
          }}
          onKeyUp={(e) => {
            if (e.key === " " || e.key === "Enter") {
              e.preventDefault();
              stopMic(false);
            }
          }}
          onBlur={() => stopMic(true)}
        >
          <Icon name="mic" size={19} />
        </button>

        {streaming ? (
          <button
            type="button"
            className="chat-stop-btn"
            onClick={() => onStop?.()}
          >
            停止生成
          </button>
        ) : (
          <button
            type="submit"
            className="primary chat-send-btn"
            disabled={!value.trim() || disabled}
          >
            发送
          </button>
        )}
      </div>
    </form>
  );
}

export function applyConnectionChangedEvent(
  prev: HermesStatus | undefined,
  event: Extract<HermesEvent, { type: "connection_changed" }>,
  fallbackProfile?: string,
): HermesStatus {
  const gatewayState =
    event.gateway_state ??
    prev?.gateway_state ??
    (event.connection_state === "connected" ? "running" : "unknown");
  if (!prev) {
    return {
      enabled: true,
      installed: true,
      version: null,
      gateway_state: gatewayState,
      connection_state: event.connection_state,
      active_profile: event.active_profile ?? fallbackProfile ?? null,
      error: event.error ?? null,
      mcp_bridge_running: event.mcp_bridge_running ?? false,
    };
  }
  return {
    ...prev,
    connection_state: event.connection_state,
    gateway_state: gatewayState,
    active_profile: event.active_profile !== undefined ? event.active_profile : prev.active_profile,
    mcp_bridge_running:
      event.mcp_bridge_running !== undefined ? event.mcp_bridge_running : prev.mcp_bridge_running,
    error: event.error ?? null,
  };
}

export interface VoiceTranscriptDedupeState {
  turnId: number;
  turnActive: boolean;
  turnCommitted: boolean;
  lastText: string;
  lastAt: number;
}

export function shouldCommitVoiceTranscript(
  state: VoiceTranscriptDedupeState,
  rawTranscript: string,
  nowMs: number = Date.now(),
  stopTurnId?: number,
): string | null {
  const text = rawTranscript.trim();
  if (!text) return null;
  if (stopTurnId !== undefined) {
    if (stopTurnId !== state.turnId || state.turnCommitted) return null;
    state.turnCommitted = true;
    state.turnActive = false;
    state.lastText = text;
    state.lastAt = nowMs;
    return text;
  }
  if (state.turnActive && state.turnCommitted) return null;
  if (state.lastText === text && nowMs - state.lastAt < 2000) return null;
  if (state.turnActive) state.turnCommitted = true;
  state.lastText = text;
  state.lastAt = nowMs;
  return text;
}

export function planRegenerate(
  messages: readonly ChatMessage[],
  assistantMessageId: string,
): { promptText: string; sliced: ChatMessage[]; snapshot: ChatMessage[]; rowId?: number } | null {
  const idx = messages.findIndex((m) => m.id === assistantMessageId);
  if (idx <= 0) return null;
  const target = messages[idx];
  let promptText = "";
  for (let i = idx - 1; i >= 0; i--) {
    if (messages[i].role === "user") {
      promptText = messages[i].content;
      break;
    }
  }
  if (!promptText) return null;
  return {
    promptText,
    sliced: messages.slice(0, idx),
    snapshot: [...messages],
    rowId: target.row_id,
  };
}

export interface ChatWindowProps {
  api?: HermesChatApi;
  pet?: PetId;
  profile?: string;
  initialStatus?: HermesStatus;
  initialSettings?: HermesSettings;
  initialSessions?: HermesSessionSummary[];
  initialMessages?: ChatMessage[];
  initialActiveSessionId?: string | null;
  initialPendingApproval?: HermesApprovalRequest | null;
  initialVoice?: HermesVoiceState | null;
  initialEphemeral?: boolean;
  initialStreaming?: boolean;
  initialSidebarOpen?: boolean;
  focusSession?: { sessionId?: string | null; requestId?: string | null; nonce: number } | null;
  emergencyNonce?: number;
  nowMs?: number;
  onOpenSettings?: () => void;
  onSessionFocused?: (sessionId: string) => void;
}

const DEFAULT_VOICE_STATE: HermesVoiceState = {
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

export function ChatWindow({
  api,
  pet = "pikachu",
  profile,
  initialStatus,
  initialSettings,
  initialSessions = [],
  initialMessages = [],
  initialActiveSessionId = null,
  initialPendingApproval = null,
  initialVoice = null,
  initialEphemeral = false,
  initialStreaming = false,
  initialSidebarOpen = true,
  focusSession = null,
  emergencyNonce = 0,
  nowMs,
  onOpenSettings,
  onSessionFocused,
}: ChatWindowProps) {
  const [sidebarOpen, setSidebarOpen] = useState(initialSidebarOpen);
  const [status, setStatus] = useState<HermesStatus | undefined>(initialStatus);
  const [settings, setSettings] = useState<HermesSettings | undefined>(initialSettings);
  const [sessions, setSessions] = useState<HermesSessionSummary[]>(initialSessions);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(initialActiveSessionId);
  const [messages, setMessages] = useState<ChatMessage[]>(initialMessages);
  const [ephemeral, setEphemeral] = useState(initialEphemeral);
  const [searchQuery, setSearchQuery] = useState("");
  const [composerText, setComposerText] = useState("");
  const [streaming, setStreaming] = useState(initialStreaming);
  const [pendingApproval, setPendingApproval] = useState<HermesApprovalRequest | null>(
    initialPendingApproval,
  );
  const [approvalBusy, setApprovalBusy] = useState(false);
  const [voice, setVoice] = useState<HermesVoiceState>(initialVoice ?? DEFAULT_VOICE_STATE);
  const [speakingMessageId, setSpeakingMessageId] = useState<string | null>(null);
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [reconnecting, setReconnecting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const activeSessionRef = useRef<string | null>(activeSessionId);
  activeSessionRef.current = activeSessionId;
  const focusSessionRef = useRef(focusSession);
  focusSessionRef.current = focusSession;
  const settingsRef = useRef<HermesSettings | undefined>(settings);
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

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeSessionId) ?? null,
    [sessions, activeSessionId],
  );
  const isEphemeralActive = ephemeral || Boolean(activeSession?.ephemeral);
  const boundProfile =
    profile ?? settings?.pet_profiles[pet] ?? status?.active_profile ?? "default";
  const boundProfileRef = useRef(boundProfile);
  boundProfileRef.current = boundProfile;
  const connState = status?.connection_state ?? (api ? "connecting" : "disconnected");
  const connMeta = connectionStateMeta[connState];

  const groupedSessions = useMemo(() => {
    const filtered = filterSessions(sessions, searchQuery);
    return groupSessionsByRecency(filtered, nowMs ?? Date.now());
  }, [sessions, searchQuery, nowMs]);

  // Initial load & live event subscription
  useEffect(() => {
    if (!api) return;
    let alive = true;

    const loadInitial = async () => {
      try {
        const [nextStatus, nextSettings, nextVoice] = await Promise.all([
          api.getStatus?.(),
          api.getSettings?.(),
          api.getVoiceState?.(),
        ]);
        if (!alive) return;
        if (nextStatus) setStatus(nextStatus);
        if (nextSettings) setSettings(nextSettings);
        if (nextVoice) setVoice(nextVoice);
        const resolvedProfile =
          profile ?? nextSettings?.pet_profiles[pet] ?? nextStatus?.active_profile ?? undefined;
        const nextSessions = await api.listSessions(resolvedProfile);
        if (!alive) return;
        setSessions(nextSessions);
        // When focusSession is present on mount, let the dedicated focusSession effect
        // perform a single resumeSession with requestId matching (avoid duplicate resume).
        if (!focusSessionRef.current?.sessionId) {
          const targetSessionId = activeSessionRef.current ?? nextStatus?.active_session_id ?? null;
          if (targetSessionId) {
            const resumed = await api.resumeSession(targetSessionId).catch(() => null);
            if (!alive || !resumed) return;
            setActiveSessionId(resumed.session.id);
            activeSessionRef.current = resumed.session.id;
            setMessages(resumed.messages);
            setEphemeral(resumed.session.ephemeral);
            if (resumed.open_requests?.length) {
              setPendingApproval(resumed.open_requests[0]);
            }
            setStreaming(resumed.messages.some((m) => m.streaming));
            onSessionFocused?.(resumed.session.id);
          }
        }
      } catch (e) {
        if (alive) setError(userMessage(e, "无法加载 Hermes 对话状态，请检查连接。"));
      }
    };
    void loadInitial();

    const handleEvent = (event: HermesEvent) => {
      switch (event.type) {
        case "connection_changed":
          setStatus((prev) => applyConnectionChangedEvent(prev, event, boundProfileRef.current));
          break;
        case "message_start":
          if (event.session_id === activeSessionRef.current) {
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
                m.id === event.message_id ? { ...m, content: m.content + event.delta, streaming: true } : m,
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
        case "message_complete": {
          const isCurrent = event.session_id === activeSessionRef.current;
          if (isCurrent) {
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
            if (settingsRef.current?.voice_auto_tts && event.content && api.speakText) {
              setSpeakingMessageId(event.message_id);
              void api.speakText(event.message_id, event.content, boundProfileRef.current).catch(() => {
                setSpeakingMessageId(null);
              });
            }
          }
          setSessions((prev) =>
            prev.map((s) =>
              s.id === event.session_id
                ? {
                    ...s,
                    preview: event.preview ?? event.content?.slice(0, 80) ?? s.preview,
                    last_active: Date.now(),
                    unread: isCurrent ? false : Boolean(event.unread ?? true),
                  }
                : s,
            ),
          );
          break;
        }
        case "tool_start":
          if (event.session_id === activeSessionRef.current) {
            setMessages((prev) =>
              prev.map((m) =>
                m.id === event.message_id
                  ? { ...m, tools: [...(m.tools ?? []), event.tool] }
                  : m,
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
        case "session_title_updated":
          setSessions((prev) =>
            prev.map((s) => (s.id === event.session_id ? { ...s, title: event.title } : s)),
          );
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
        case "voice_transcript": {
          setVoice((prev) => ({ ...prev, recording: false, partial: "", level: 0 }));
          commitVoiceTranscript(event.transcript);
          break;
        }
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
    };

    const unsubscribe = api.subscribe?.(handleEvent);
    return () => {
      alive = false;
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      unsubscribe?.();
    };
  }, [api, profile, pet]);

  // Focus a specific session requested by Spotlight ("展开到对话窗") or pet-stage bubble.
  useEffect(() => {
    if (!api || !focusSession?.sessionId) return;
    let alive = true;
    const sid = focusSession.sessionId;
    void api
      .resumeSession(sid)
      .then((resumed) => {
        if (!alive) return;
        setActiveSessionId(resumed.session.id);
        activeSessionRef.current = resumed.session.id;
        setMessages(resumed.messages);
        setEphemeral(resumed.session.ephemeral);
        setSessions((prev) => {
          const exists = prev.some((s) => s.id === resumed.session.id);
          return exists
            ? prev.map((s) => (s.id === resumed.session.id ? { ...resumed.session, unread: false } : s))
            : [{ ...resumed.session, unread: false }, ...prev];
        });
        if (resumed.open_requests?.length) {
          const matched = focusSession.requestId
            ? resumed.open_requests.find((r) => r.request_id === focusSession.requestId)
            : undefined;
          setPendingApproval(matched ?? resumed.open_requests[0]);
        }
        setStreaming(resumed.messages.some((m) => m.streaming));
        onSessionFocused?.(resumed.session.id);
      })
      .catch((e) => {
        if (alive) setError(userMessage(e, "恢复会话失败。"));
      });
    return () => {
      alive = false;
    };
  }, [api, focusSession?.nonce]);

  // Clear local streaming / voice UI immediately on Emergency Stop.
  useEffect(() => {
    if (emergencyNonce === 0) return;
    micMeterRef.current?.stop();
    micMeterRef.current = null;
    setStreaming(false);
    setSpeakingMessageId(null);
    setVoice((prev) => ({ ...prev, recording: false, speaking: false, level: 0, partial: "" }));
    setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
  }, [emergencyNonce]);

  // Close mobile sidebar on Escape
  useEffect(() => {
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape" && sidebarOpen && typeof window !== "undefined" && window.innerWidth < 720) {
        setSidebarOpen(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [sidebarOpen]);

  async function ensureSession(): Promise<string> {
    if (activeSessionRef.current) return activeSessionRef.current;
    if (!api) throw new Error("未连接 Hermes 服务");
    const created = await api.createSession({
      profile: boundProfileRef.current,
      ephemeral: ephemeralRef.current,
    });
    setSessions((prev) => [created, ...prev.filter((s) => s.id !== created.id)]);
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
    if (!api) {
      setError("未连接 Hermes 服务，无法发送消息。");
      return;
    }
    setError(null);
    const trimmed = text.trim();
    if (!trimmed) return;
    try {
      const sid = await ensureSession();
      if (!options?.isRegenerate) {
        const userMsg: ChatMessage = {
          id: `u-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          role: "user",
          content: trimmed,
          created_at: Date.now(),
        };
        setMessages((prev) => [...prev, userMsg]);
        setComposerText("");
      }
      setStreaming(true);
      await api.submitPrompt({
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
      setError(userMessage(e, "发送失败，请稍后重试。"));
    }
  }

  async function handleNewChat() {
    setError(null);
    setPendingApproval(null);
    setConfirmDeleteId(null);
    setRenamingId(null);
    if (!api) {
      setActiveSessionId(null);
      setMessages([]);
      return;
    }
    try {
      const created = await api.createSession({ profile: boundProfile, ephemeral });
      setSessions((prev) => [created, ...prev.filter((s) => s.id !== created.id)]);
      setActiveSessionId(created.id);
      setMessages([]);
      setStreaming(false);
    } catch (e) {
      setError(userMessage(e, "创建对话失败。"));
    }
  }

  async function handleSelectSession(session: HermesSessionSummary) {
    if (!api) {
      setActiveSessionId(session.id);
      return;
    }
    setError(null);
    setPendingApproval(null);
    setConfirmDeleteId(null);
    setRenamingId(null);
    try {
      const resumed = await api.resumeSession(session.id);
      setActiveSessionId(resumed.session.id);
      setMessages(resumed.messages);
      setEphemeral(resumed.session.ephemeral);
      setPendingApproval(resumed.open_requests?.[0] ?? null);
      setSessions((prev) =>
        prev.map((s) => (s.id === session.id ? { ...resumed.session, unread: false } : s)),
      );
      setStreaming(resumed.messages.some((m) => m.streaming));
      onSessionFocused?.(resumed.session.id);
    } catch (e) {
      setError(userMessage(e, "恢复会话失败。"));
    }
  }

  async function handleRenameSubmit(sessionId: string) {
    const title = renameDraft.trim();
    if (!title || !api) {
      setRenamingId(null);
      return;
    }
    try {
      const updated = await api.renameSession(sessionId, title);
      setSessions((prev) => prev.map((s) => (s.id === sessionId ? { ...s, title: updated.title } : s)));
      setRenamingId(null);
    } catch (e) {
      setError(userMessage(e, "重命名失败。"));
    }
  }

  async function handleDeleteConfirm(sessionId: string) {
    if (!api) return;
    try {
      await api.deleteSession(sessionId);
      setSessions((prev) => prev.filter((s) => s.id !== sessionId));
      setConfirmDeleteId(null);
      if (activeSessionId === sessionId) {
        setActiveSessionId(null);
        setMessages([]);
        setStreaming(false);
      }
    } catch (e) {
      setError(userMessage(e, "删除会话失败。"));
    }
  }

  async function handleStop() {
    if (!api || !activeSessionId) return;
    try {
      await api.stopGeneration(activeSessionId);
      setStreaming(false);
      setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
    } catch (e) {
      setError(userMessage(e, "停止生成失败。"));
    }
  }

  async function handleApprovalRespond(requestId: string, decision: string, extraValue?: string) {
    if (!api) return;
    setApprovalBusy(true);
    try {
      await api.respondApproval(requestId, decision, extraValue);
      setPendingApproval((prev) => (prev?.request_id === requestId ? null : prev));
    } catch (e) {
      setError(userMessage(e, "提交审批决定失败。"));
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

  async function handleSpeak(messageId: string, text: string) {
    if (!api?.speakText) return;
    setSpeakingMessageId(messageId);
    try {
      await api.speakText(messageId, text, boundProfileRef.current);
    } catch (e) {
      setSpeakingMessageId(null);
      setError(userMessage(e, "朗读失败。"));
    }
  }

  async function handleStopSpeaking() {
    setSpeakingMessageId(null);
    if (!api?.stopSpeaking) return;
    try {
      await api.stopSpeaking();
    } catch (e) {
      setError(userMessage(e, "停止朗读失败。"));
    }
  }

  async function handleVoiceStart() {
    if (!api?.startVoiceRecord) return;
    setError(null);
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
      await api.startVoiceRecord(activeSessionId ?? undefined);
    } catch (e) {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      voiceDedupeRef.current.turnActive = false;
      setVoice((prev) => ({
        ...prev,
        recording: false,
        available: false,
        error: userMessage(e, "无法启动麦克风"),
      }));
    }
  }

  async function handleVoiceStop(cancel = false) {
    if (!api?.stopVoiceRecord) return;
    micMeterRef.current?.stop();
    micMeterRef.current = null;
    const stopTurnId = voiceDedupeRef.current.turnId;
    setVoice((prev) => ({ ...prev, recording: false, partial: "", level: 0 }));
    try {
      const transcript = await api.stopVoiceRecord(activeSessionId ?? undefined, cancel);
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

  async function handleReconnect() {
    if (!api?.connect || reconnecting) return;
    setReconnecting(true);
    setError(null);
    try {
      const nextStatus = await api.connect(boundProfileRef.current);
      setStatus(nextStatus);
      if (nextStatus.connection_state === "connected") {
        const nextSessions = await api.listSessions(boundProfileRef.current).catch(() => null);
        if (nextSessions) setSessions(nextSessions);
      } else {
        setError("重连未成功，请确认本机 Hermes 网关正在运行。");
      }
    } catch (e) {
      setError(userMessage(e, "重连 Hermes 网关失败。"));
    } finally {
      setReconnecting(false);
    }
  }

  return (
    <div
      className="chat-window"
      data-pet={pet}
      data-sidebar={sidebarOpen ? "open" : "collapsed"}
    >
      <button
        type="button"
        className="chat-sidebar-backdrop"
        aria-label="关闭会话侧栏"
        onClick={() => setSidebarOpen(false)}
      />

      <aside className="chat-sidebar" aria-label="对话会话列表">
        <div className="chat-sidebar-top">
          <button type="button" className="primary" onClick={() => void handleNewChat()}>
            新对话
          </button>
          <button
            type="button"
            className="chat-sidebar-close"
            aria-label="收起侧栏"
            onClick={() => setSidebarOpen(false)}
          >
            收起
          </button>
        </div>

        <label className="chat-ephemeral-toggle" data-active={ephemeral ? "true" : undefined}>
          <span>临时对话</span>
          <input
            type="checkbox"
            role="switch"
            aria-label="临时对话"
            checked={ephemeral}
            onChange={(e) => setEphemeral(e.target.checked)}
          />
        </label>
        {ephemeral && (
          <div className="chat-ephemeral-badge" role="status">
            临时模式 · 不保存历史
          </div>
        )}

        <input
          type="search"
          className="chat-search"
          aria-label="搜索会话"
          placeholder="搜索历史对话…"
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.target.value)}
        />

        <div className="chat-session-list">
          {groupedSessions.length === 0 ? (
            <div className="chat-sidebar-empty">
              {searchQuery.trim() ? "没有找到匹配的对话" : "暂无对话记录"}
            </div>
          ) : (
            groupedSessions.map((group) => (
              <div key={group.label} className="chat-session-group">
                <p className="chat-session-group-label">{group.label}</p>
                <ul>
                  {group.sessions.map((session) => {
                    const isActive = session.id === activeSessionId;
                    const isRenaming = renamingId === session.id;
                    const isConfirmingDelete = confirmDeleteId === session.id;

                    return (
                      <li
                        key={session.id}
                        className="chat-session-item"
                        data-active={isActive ? "true" : undefined}
                      >
                        {isRenaming ? (
                          <form
                            className="chat-rename-form"
                            onSubmit={(e) => {
                              e.preventDefault();
                              void handleRenameSubmit(session.id);
                            }}
                          >
                            <input
                              type="text"
                              aria-label="新的会话标题"
                              value={renameDraft}
                              autoFocus
                              onChange={(e) => setRenameDraft(e.target.value)}
                              onKeyDown={(e) => {
                                if (e.key === "Escape") setRenamingId(null);
                              }}
                            />
                            <button type="submit" className="primary">
                              保存
                            </button>
                            <button type="button" onClick={() => setRenamingId(null)}>
                              取消
                            </button>
                          </form>
                        ) : (
                          <>
                            <button
                              type="button"
                              className="chat-session-select"
                              aria-current={isActive ? "true" : undefined}
                              onClick={() => void handleSelectSession(session)}
                            >
                              <span className="chat-session-title-row">
                                {session.unread && (
                                  <span className="chat-unread-dot" aria-label="有未读回复" />
                                )}
                                <span className="chat-session-title">{session.title || "未命名对话"}</span>
                                {session.ephemeral && <small>临时</small>}
                              </span>
                              <span className="chat-session-meta">
                                <span className="chat-session-preview">{session.preview || "暂无摘要"}</span>
                                <span>{formatRelativeSessionTime(session.last_active, nowMs ?? Date.now())}</span>
                              </span>
                            </button>

                            <div className="chat-session-actions">
                              {isConfirmingDelete ? (
                                <>
                                  <button
                                    type="button"
                                    className="danger"
                                    onClick={() => void handleDeleteConfirm(session.id)}
                                  >
                                    确认删除
                                  </button>
                                  <button type="button" onClick={() => setConfirmDeleteId(null)}>
                                    取消
                                  </button>
                                </>
                              ) : (
                                <>
                                  <button
                                    type="button"
                                    aria-label={`重命名 ${session.title}`}
                                    onClick={() => {
                                      setConfirmDeleteId(null);
                                      setRenamingId(session.id);
                                      setRenameDraft(session.title);
                                    }}
                                  >
                                    重命名
                                  </button>
                                  <button
                                    type="button"
                                    aria-label={`删除 ${session.title}`}
                                    onClick={() => {
                                      setRenamingId(null);
                                      setConfirmDeleteId(session.id);
                                    }}
                                  >
                                    删除
                                  </button>
                                </>
                              )}
                            </div>
                          </>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </div>
            ))
          )}
        </div>
      </aside>

      <main className="chat-main" aria-label="Hermes 对话窗口">
        <header className="chat-header">
          <div className="chat-header-left">
            <button
              type="button"
              aria-expanded={sidebarOpen}
              aria-label={sidebarOpen ? "收起会话列表" : "展开会话列表"}
              onClick={() => setSidebarOpen((v) => !v)}
            >
              <Icon name="chat" size={18} />
              <span>会话</span>
            </button>
            <div className="chat-identity">
              <PetAvatar pet={pet} size={30} />
              <div className="chat-identity-copy">
                <strong>{petLabels[pet]}</strong>
                <small>智能体：{boundProfile}</small>
              </div>
            </div>
          </div>

          <div className="chat-header-right">
            {isEphemeralActive && (
              <span className="chat-ephemeral-badge">临时模式 · 不保存历史</span>
            )}
            <span className={`chat-pill ${connMeta.tone}`}>{connMeta.label}</span>
            {status?.enabled &&
              connState !== "connected" &&
              connState !== "connecting" &&
              api?.connect && (
                <button
                  type="button"
                  className="primary"
                  disabled={reconnecting}
                  onClick={() => void handleReconnect()}
                >
                  {reconnecting ? "连接中…" : "重试连接"}
                </button>
              )}
            {onOpenSettings && (
              <button type="button" aria-label="打开 Hermes 设置" onClick={onOpenSettings}>
                <Icon name="gear" size={18} />
              </button>
            )}
          </div>
        </header>

        {isEphemeralActive && (
          <div className="chat-ephemeral-banner" role="note">
            当前处于临时模式：对话不会写入 Hermes 长期历史，关闭或切换后自动清理。
          </div>
        )}

        <MessageStreamView
          messages={messages}
          pet={pet}
          streaming={streaming}
          speakingMessageId={speakingMessageId}
          voiceAvailable={voice.available}
          pendingApproval={pendingApproval}
          approvalBusy={approvalBusy}
          onRespondApproval={api ? (id, decision, extra) => void handleApprovalRespond(id, decision, extra) : undefined}
          onSpeak={api?.speakText ? (id, text) => void handleSpeak(id, text) : undefined}
          onStopSpeaking={() => void handleStopSpeaking()}
          onRegenerate={api ? handleRegenerate : undefined}
          error={error}
        />

        <VoiceComposerBar
          value={composerText}
          onChange={setComposerText}
          onSubmit={(text) => void sendPromptText(text)}
          streaming={streaming}
          onStop={() => void handleStop()}
          disabled={!api}
          pet={pet}
          voice={voice}
          autoSend={Boolean(settings?.voice_auto_send)}
          onVoiceStart={api?.startVoiceRecord ? () => void handleVoiceStart() : undefined}
          onVoiceStop={api?.stopVoiceRecord ? (cancel) => void handleVoiceStop(cancel) : undefined}
        />
      </main>
    </div>
  );
}
