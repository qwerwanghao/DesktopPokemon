import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { type PetId, petLabels } from "../../engine3d/types";
import { userMessage } from "./errors";
import {
  DEFAULT_APPROVAL_CHOICES,
  type ChatMessage,
  type HermesApprovalChoice,
  type HermesApprovalKind,
  type HermesApprovalRequest,
  type HermesApprovalRisk,
  type HermesAttachment,
  type HermesEvent,
  type HermesSlashCompletion,
  type HermesStatus,
  type HermesVoiceState,
  type ToolActivity,
} from "./hermesTypes";
import { Icon, PetAvatar, PetCrestIcon } from "./icons";
import { CopyButton, MarkdownView } from "./markdown";
import "./chat-primitives.css";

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

const ATTACHMENT_KIND_BADGE: Record<HermesAttachment["kind"], string> = {
  image: "图片",
  pdf: "PDF",
  media: "媒体",
  file: "文件",
};

export const MAX_ATTACHMENT_BYTES = 16 * 1024 * 1024;
export const TEXTAREA_MIN_HEIGHT_PX = 28;
export const TEXTAREA_MAX_HEIGHT_PX = 148;
export const MIC_HOLD_THRESHOLD_MS = 600;
export const DEFAULT_MIC_FALLBACK_NOTICE =
  "麦克风暂时不可用，接上耳机或麦克风后会自动恢复，也可以直接打字。";

export function formatElapsedTime(ms: number): string {
  const totalSec = Math.max(0, Math.floor((Number.isFinite(ms) ? ms : 0) / 1000));
  const mins = Math.floor(totalSec / 60);
  const secs = String(totalSec % 60).padStart(2, "0");
  return `${mins}:${secs}`;
}

function sanitizePetId(id: string | undefined): PetId {
  return id === "gengar" || id === "maple" ? id : "pikachu";
}

function isSafePreviewUrl(url: string | undefined): boolean {
  if (!url) return false;
  return url.startsWith("blob:") || /^data:image\/(?:png|jpeg|jpg|webp|gif|bmp);base64,/i.test(url);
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

export function classifyAttachmentKind(mime: string, filename: string): HermesAttachment["kind"] {
  const m = mime.trim().toLowerCase();
  const ext = filename.trim().toLowerCase().split(".").pop() ?? "";
  if (m.startsWith("image/") || ["png", "jpg", "jpeg", "webp", "gif", "bmp"].includes(ext)) {
    return "image";
  }
  if (m === "application/pdf" || ext === "pdf") {
    return "pdf";
  }
  if (
    m.startsWith("audio/") ||
    m.startsWith("video/") ||
    ["mp3", "wav", "m4a", "ogg", "flac", "mp4", "webm", "mov", "mkv"].includes(ext)
  ) {
    return "media";
  }
  return "file";
}

export function inferAttachmentMime(mime: string, filename: string): string {
  const trimmed = mime.trim().toLowerCase();
  if (trimmed) return trimmed;
  const ext = filename.trim().toLowerCase().split(".").pop() ?? "";
  const map: Record<string, string> = {
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
    gif: "image/gif",
    bmp: "image/bmp",
    pdf: "application/pdf",
    mp3: "audio/mpeg",
    wav: "audio/wav",
    m4a: "audio/mp4",
    ogg: "audio/ogg",
    flac: "audio/flac",
    mp4: "video/mp4",
    webm: "video/webm",
    mov: "video/quicktime",
    txt: "text/plain",
    md: "text/markdown",
    json: "application/json",
    csv: "text/csv",
  };
  return map[ext] ?? "application/octet-stream";
}

export function validateAttachmentFile(file: {
  name: string;
  type: string;
  size: number;
}): { ok: true; kind: HermesAttachment["kind"]; mime: string } | { ok: false; error: string } {
  const name = file.name.trim() || "未命名文件";
  if (file.size <= 0) {
    return { ok: false, error: `附件「${name}」内容为空。` };
  }
  if (file.size > MAX_ATTACHMENT_BYTES) {
    return { ok: false, error: `附件「${name}」超过 16 MB 上限，请压缩后再试。` };
  }
  const mime = inferAttachmentMime(file.type, name);
  const kind = classifyAttachmentKind(mime, name);
  return { ok: true, kind, mime };
}

export function formatBytes(bytes?: number): string {
  if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function detectSlashQuery(input: string): string | null {
  if (!input.startsWith("/") || input.includes("\n")) return null;
  return input;
}

export function isDirectSlashCommand(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed.startsWith("/") || trimmed.includes("\n")) return false;
  return /^\/[a-zA-Z0-9_-]+(?:\s.*)?$/.test(trimmed);
}

export function applySlashCompletion(input: string, item: HermesSlashCompletion): string {
  const replacement = item.text.trim();
  if (!replacement) return input;
  const lastSpace = input.lastIndexOf(" ");
  if (lastSpace >= 0 && !replacement.startsWith("/")) {
    const prefix = input.slice(0, lastSpace + 1);
    const next = `${prefix}${replacement}`;
    return next === input.trim() ? next : `${next} `;
  }
  const withSlash = replacement.startsWith("/") ? replacement : `/${replacement}`;
  if (withSlash === input.trim()) return withSlash;
  return `${withSlash} `;
}

export function formatVoiceFallbackNotice(
  voice: HermesVoiceState | null | undefined,
): string | null {
  if (!voice || voice.recording) return null;
  const rawError = voice.error?.trim();
  if (!rawError && voice.available !== false) return null;
  if (!rawError) return DEFAULT_MIC_FALLBACK_NOTICE;
  if (isMicUnavailableError(rawError)) {
    return DEFAULT_MIC_FALLBACK_NOTICE;
  }
  const sanitized = userMessage(rawError, "语音暂时不可用，请稍后重试。");
  if (/直接打字|文字输入/.test(sanitized) || voice.voice_mode_enabled) {
    return sanitized;
  }
  const clean = sanitized.replace(/[。.\s]+$/, "");
  return `${clean}，也可以直接打字。`;
}

function isMicUnavailableError(text: string): boolean {
  return /NotFoundError|DevicesNotFoundError|no\s+(?:audio\s+)?input|未检测到可用麦克风|麦克风(?:暂时)?不可用|没有可用麦克风|音频输入(?:设备)?不可用|microphone\s+(?:is\s+)?(?:unavailable|not\s+found)/i.test(
    text,
  );
}

export function applyVoiceHotPlugState(
  prev: HermesVoiceState,
  micDetected: boolean,
  probed?: HermesVoiceState | null,
  fromDeviceChange = false,
): HermesVoiceState {
  if (
    micDetected &&
    (prev.voice_mode_enabled || prev.recording || (prev.phase && prev.phase !== "idle"))
  ) {
    const patch: Partial<HermesVoiceState> = {};
    if (probed) {
      patch.remote = probed.remote;
      patch.provider_label = probed.provider_label;
      patch.fee_notice = probed.fee_notice;
      if (probed.details !== undefined) patch.details = probed.details;
      if (probed.stt_language !== undefined) patch.stt_language = probed.stt_language;
      if (probed.stt_enabled !== undefined) patch.stt_enabled = probed.stt_enabled;
      if (probed.stt_provider !== undefined) patch.stt_provider = probed.stt_provider;
      if (probed.stt_local_model !== undefined) patch.stt_local_model = probed.stt_local_model;
      if (probed.stt_idle_unload_seconds !== undefined)
        patch.stt_idle_unload_seconds = probed.stt_idle_unload_seconds;
      if (probed.tts_provider !== undefined) patch.tts_provider = probed.tts_provider;
      if (probed.tts_voice !== undefined) patch.tts_voice = probed.tts_voice;
    }
    return {
      ...prev,
      ...patch,
      available: true,
      error: prev.error && isMicUnavailableError(prev.error) ? null : prev.error,
    };
  }
  const base: HermesVoiceState = probed ? { ...prev, ...probed } : { ...prev };
  if (micDetected) {
    const probedHasNonMicError = Boolean(probed?.error && !isMicUnavailableError(probed.error));
    const clearStaleError =
      !probedHasNonMicError && (!base.error || isMicUnavailableError(base.error));
    return {
      ...base,
      available: fromDeviceChange ? true : probed ? probed.available || micDetected : true,
      error: clearStaleError ? null : base.error,
    };
  }
  if (fromDeviceChange) {
    return {
      ...base,
      recording: false,
      available: false,
      error: null,
    };
  }
  return base;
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
      active_profile_display_name: event.active_profile_display_name ?? null,
      error: event.error ?? null,
      mcp_bridge_running: event.mcp_bridge_running ?? false,
    };
  }
  return {
    ...prev,
    connection_state: event.connection_state,
    gateway_state: gatewayState,
    active_profile:
      event.active_profile !== undefined ? event.active_profile : prev.active_profile,
    active_profile_display_name:
      event.active_profile_display_name !== undefined
        ? event.active_profile_display_name
        : prev.active_profile_display_name,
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
  let userMsg: ChatMessage | undefined;
  for (let i = idx - 1; i >= 0; i--) {
    if (messages[i].role === "user") {
      userMsg = messages[i];
      break;
    }
  }
  if (!userMsg?.content) return null;
  return {
    promptText: userMsg.content,
    sliced: messages.slice(0, idx),
    snapshot: [...messages],
    rowId: userMsg.row_id,
  };
}

function PlusIcon() {
  return (
    <svg
      aria-hidden="true"
      width="18"
      height="18"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

function CloseSmallIcon() {
  return (
    <svg
      aria-hidden="true"
      width="13"
      height="13"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.1"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  );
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
    return (
      choice.value === "reject" ||
      choice.value === "cancel" ||
      choice.value === "deny" ||
      choice.tone === "danger"
    );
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
            className={
              choice.tone === "primary" ? "primary" : choice.tone === "danger" ? "danger" : ""
            }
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
  speakingPending?: boolean;
  voiceAvailable?: boolean;
  pendingApproval?: HermesApprovalRequest | null;
  approvalBusy?: boolean;
  onRespondApproval?: (requestId: string, decision: string, extraValue?: string) => void;
  onSpeak?: (messageId: string, text: string) => void;
  onStopSpeaking?: () => void;
  onRegenerate?: (message: ChatMessage) => void;
  emptyState?: ReactNode;
  compact?: boolean;
  showTools?: boolean;
  error?: string | null;
}

export function MessageStreamView({
  messages,
  pet = "pikachu",
  streaming = false,
  speakingMessageId = null,
  speakingPending = false,
  voiceAvailable = true,
  pendingApproval = null,
  approvalBusy = false,
  onRespondApproval,
  onSpeak,
  onStopSpeaking,
  onRegenerate,
  emptyState,
  compact = false,
  showTools = true,
  error = null,
}: MessageStreamViewProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedToBottom = useRef(true);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el || !pinnedToBottom.current) return;
    el.scrollTop = el.scrollHeight;
  }, [messages, pendingApproval, streaming, error]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      if (pinnedToBottom.current) {
        el.scrollTop = el.scrollHeight;
      }
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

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
              <PetAvatar pet={pet} size={compact ? 38 : 48} />
              <strong>跟{petLabels[pet]}开始聊聊吧</strong>
              <small>支持 / 命令、粘贴图片、拖拽附件与语音对话。</small>
            </>
          )}
        </div>
      )}

      {messages.map((msg) => {
        if (msg.role === "system") {
          const richSystem = msg.content.includes("\n") || msg.content.length > 84;
          return (
            <div key={msg.id} className="chat-row chat-row-system">
              {richSystem ? (
                <div className="chat-system-card">
                  <MarkdownView content={msg.content} />
                </div>
              ) : (
                <span className="chat-system-note">{msg.content}</span>
              )}
            </div>
          );
        }

        if (msg.role === "user") {
          return (
            <div key={msg.id} className="chat-row chat-row-user">
              <div className="chat-user-stack">
                {msg.attachments && msg.attachments.length > 0 && (
                  <div className="chat-msg-attachments" aria-label="随消息附带的附件">
                    {msg.attachments.map((att) => (
                      <span key={att.id} className="chat-msg-att-chip">
                        {att.kind === "image" && isSafePreviewUrl(att.previewUrl) ? (
                          <img
                            className="chat-msg-att-thumb"
                            src={att.previewUrl}
                            alt={att.name}
                          />
                        ) : (
                          <span>{ATTACHMENT_KIND_BADGE[att.kind]}</span>
                        )}
                        <span className="chat-msg-att-name">{att.name}</span>
                      </span>
                    ))}
                  </div>
                )}
                {msg.content && <div className="chat-bubble chat-bubble-user">{msg.content}</div>}
              </div>
            </div>
          );
        }

        const msgPet = sanitizePetId(msg.pet_id ?? pet);
        const isSpeaking = speakingMessageId === msg.id;
        if (
          !msg.streaming &&
          !msg.content.trim() &&
          !msg.error &&
          (!showTools || !msg.tools || msg.tools.length === 0)
        ) {
          return null;
        }

        return (
          <div key={msg.id} className="chat-row chat-row-assistant" data-pet={msgPet}>
            <PetAvatar pet={msgPet} size={compact ? 28 : 34} />
            <div className="chat-msg-body">
              {showTools && msg.tools && msg.tools.length > 0 && <ToolChips tools={msg.tools} />}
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
                      title={!voiceAvailable && !isSpeaking ? "尝试语音朗读" : undefined}
                      onClick={() => {
                        if (isSpeaking) onStopSpeaking?.();
                        else onSpeak(msg.id, msg.content);
                      }}
                    >
                      {isSpeaking ? (speakingPending ? "合成中…" : "停止朗读") : "朗读"}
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
          {userMessage(error, "操作未完成，请重试。")}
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
  onDictationStart?: () => void;
  onDictationFinish?: () => void;
  onDictationCancel?: () => void;
  onToggleVoiceMode?: () => void;
  onVoiceChatToggleMute?: () => void;
  onVoiceChatFlush?: () => void;
  onVoiceChatInterrupt?: () => void;
  onStopSpeaking?: () => void;
  onFilePickerOpenChange?: (open: boolean) => void | Promise<void>;
  onCompleteSlash?: (text: string) => Promise<HermesSlashCompletion[]>;
  initialSlashCompletions?: readonly HermesSlashCompletion[];
  attachments?: readonly HermesAttachment[];
  onAddFiles?: (files: File[]) => void;
  onRemoveAttachment?: (id: string) => void;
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
  onDictationStart,
  onDictationFinish,
  onDictationCancel,
  onToggleVoiceMode,
  onVoiceChatToggleMute,
  onVoiceChatFlush,
  onVoiceChatInterrupt,
  onStopSpeaking,
  onFilePickerOpenChange,
  onCompleteSlash,
  initialSlashCompletions = [],
  attachments = [],
  onAddFiles,
  onRemoveAttachment,
  compact = false,
}: VoiceComposerBarProps) {
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const filePickerActiveRef = useRef(false);
  const filePickerSuppressPromiseRef = useRef<Promise<void> | null>(null);
  const filePickerFocusTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const filePickerPointerTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const micPressStartedAtRef = useRef<number | null>(null);
  const micStopOnReleaseRef = useRef(false);
  const slashReqIdRef = useRef(0);
  const dragDepthRef = useRef(0);
  const listboxId = useId();

  const [slashItems, setSlashItems] = useState<HermesSlashCompletion[]>([
    ...initialSlashCompletions,
  ]);
  const [slashIndex, setSlashIndex] = useState(0);
  const [slashDismissedValue, setSlashDismissedValue] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);

  const phase = voice?.phase ?? (voice?.recording ? "recording" : voice?.speaking ? "speaking" : "idle");
  const starting = phase === "starting";
  const recording = phase === "recording" || phase === "capturing";
  const transcribing = phase === "transcribing";
  const voiceModeEnabled = Boolean(voice?.voice_mode_enabled);
  const muted = Boolean(voice?.muted);
  const dictationActive = !voiceModeEnabled && (starting || phase === "recording" || phase === "transcribing");
  const level = Math.max(0, Math.min(1, voice?.level ?? 0));
  const fallbackNotice = formatVoiceFallbackNotice(voice);
  const elapsedLabel = formatElapsedTime(voice?.elapsed_ms ?? 0);

  const slashQuery = detectSlashQuery(value);
  const showSlashPopover =
    !voiceModeEnabled &&
    Boolean(slashQuery) &&
    slashDismissedValue !== value &&
    slashItems.length > 0;

  const readyAttachmentsCount = attachments.filter((a) => !a.uploading && !a.error).length;
  const uploadingAny = attachments.some((a) => a.uploading);
  const canSend =
    !disabled && !streaming && !uploadingAny && (value.trim().length > 0 || readyAttachmentsCount > 0);

  const releaseFilePickerGuard = useRef(() => {});
  releaseFilePickerGuard.current = () => {
    if (filePickerFocusTimerRef.current !== null) {
      clearTimeout(filePickerFocusTimerRef.current);
      filePickerFocusTimerRef.current = null;
    }
    if (filePickerPointerTimerRef.current !== null) {
      clearTimeout(filePickerPointerTimerRef.current);
      filePickerPointerTimerRef.current = null;
    }
    filePickerSuppressPromiseRef.current = null;
    if (filePickerActiveRef.current) {
      filePickerActiveRef.current = false;
      void onFilePickerOpenChange?.(false);
    }
  };

  function beginFilePickerGuard(): Promise<void> {
    if (filePickerFocusTimerRef.current !== null) {
      clearTimeout(filePickerFocusTimerRef.current);
      filePickerFocusTimerRef.current = null;
    }
    if (filePickerPointerTimerRef.current !== null) {
      clearTimeout(filePickerPointerTimerRef.current);
      filePickerPointerTimerRef.current = null;
    }
    filePickerActiveRef.current = true;
    const p = Promise.resolve(onFilePickerOpenChange?.(true)).catch(() => {});
    filePickerSuppressPromiseRef.current = p;
    return p;
  }

  useEffect(() => {
    const input = fileInputRef.current;
    const onCancel = () => releaseFilePickerGuard.current();
    const onWindowFocus = () => {
      if (!filePickerActiveRef.current) return;
      if (filePickerFocusTimerRef.current !== null) {
        clearTimeout(filePickerFocusTimerRef.current);
      }
      filePickerFocusTimerRef.current = setTimeout(() => {
        releaseFilePickerGuard.current();
      }, 250);
    };
    input?.addEventListener("cancel", onCancel);
    window.addEventListener("focus", onWindowFocus);
    return () => {
      input?.removeEventListener("cancel", onCancel);
      window.removeEventListener("focus", onWindowFocus);
      releaseFilePickerGuard.current();
    };
  }, []);

  useEffect(() => {
    if (voiceModeEnabled || phase === "idle") {
      micPressStartedAtRef.current = null;
      micStopOnReleaseRef.current = false;
    }
  }, [voiceModeEnabled, phase]);

  // Auto-resize textarea smoothly (1 line min, 148px max, zero scrollbar arrows below max height).
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = "auto";
    const scrollH = el.scrollHeight || TEXTAREA_MIN_HEIGHT_PX;
    const clamped = Math.max(TEXTAREA_MIN_HEIGHT_PX, Math.min(TEXTAREA_MAX_HEIGHT_PX, scrollH));
    el.style.height = `${clamped}px`;
    el.style.overflowY = scrollH > TEXTAREA_MAX_HEIGHT_PX ? "auto" : "hidden";
  }, [value]);

  // Debounced slash completion lookup when typing a single-line "/" command.
  useEffect(() => {
    if (!slashQuery || !onCompleteSlash) {
      if (!slashQuery && initialSlashCompletions.length === 0) {
        setSlashItems([]);
      }
      return;
    }
    if (slashDismissedValue === value) return;
    const reqId = ++slashReqIdRef.current;
    const timer = setTimeout(() => {
      void onCompleteSlash(slashQuery)
        .then((items) => {
          if (slashReqIdRef.current !== reqId) return;
          setSlashItems(items.slice(0, 8));
          setSlashIndex(0);
        })
        .catch(() => {
          if (slashReqIdRef.current === reqId) setSlashItems([]);
        });
    }, 120);
    return () => clearTimeout(timer);
  }, [slashQuery, value, slashDismissedValue, onCompleteSlash, initialSlashCompletions.length]);

  function sendCurrent() {
    if (!canSend) return;
    onSubmit(value.trim());
  }

  function acceptSlashItem(item: HermesSlashCompletion) {
    const next = applySlashCompletion(value, item);
    setSlashDismissedValue(next);
    setSlashItems([]);
    onChange(next);
    inputRef.current?.focus();
  }

  function handleKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (showSlashPopover) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSlashIndex((i) => (i + 1) % slashItems.length);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSlashIndex((i) => (i - 1 + slashItems.length) % slashItems.length);
        return;
      }
      if (e.key === "Tab") {
        e.preventDefault();
        const chosen = slashItems[slashIndex] ?? slashItems[0];
        if (chosen) acceptSlashItem(chosen);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setSlashDismissedValue(value);
        return;
      }
      if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
        const chosen = slashItems[slashIndex] ?? slashItems[0];
        if (chosen && applySlashCompletion(value, chosen).trim() !== value.trim()) {
          e.preventDefault();
          acceptSlashItem(chosen);
          return;
        }
      }
    }

    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      sendCurrent();
    }
  }

  function handleSubmit(e: FormEvent) {
    e.preventDefault();
    sendCurrent();
  }

  function handlePaste(e: ClipboardEvent<HTMLTextAreaElement>) {
    if (!onAddFiles) return;
    const files: File[] = [];
    const items = e.clipboardData?.items;
    if (items) {
      for (let i = 0; i < items.length; i++) {
        const item = items[i];
        if (item.kind === "file") {
          const file = item.getAsFile();
          if (file) files.push(file);
        }
      }
    }
    if (files.length === 0 && e.clipboardData?.files?.length) {
      for (let i = 0; i < e.clipboardData.files.length; i++) {
        const file = e.clipboardData.files[i];
        if (file) files.push(file);
      }
    }
    if (files.length > 0) {
      const plain = e.clipboardData?.getData("text/plain") ?? "";
      if (!plain) e.preventDefault();
      onAddFiles(files);
    }
  }

  function handleDragEnter(e: DragEvent<HTMLFormElement>) {
    if (!onAddFiles) return;
    if (e.dataTransfer?.types && !Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    dragDepthRef.current += 1;
    setDragging(true);
  }

  function handleDragOver(e: DragEvent<HTMLFormElement>) {
    if (!onAddFiles) return;
    if (e.dataTransfer?.types && !Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
  }

  function handleDragLeave(e: DragEvent<HTMLFormElement>) {
    if (!onAddFiles) return;
    e.preventDefault();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) setDragging(false);
  }

  function handleDrop(e: DragEvent<HTMLFormElement>) {
    if (!onAddFiles) return;
    e.preventDefault();
    e.stopPropagation();
    dragDepthRef.current = 0;
    setDragging(false);
    const dropped = Array.from(e.dataTransfer?.files ?? []);
    if (dropped.length > 0) {
      onAddFiles(dropped);
    }
  }

  async function handleAttachButtonClick() {
    if (disabled) return;
    if (filePickerPointerTimerRef.current !== null) {
      clearTimeout(filePickerPointerTimerRef.current);
      filePickerPointerTimerRef.current = null;
    }
    const guardPromise = filePickerSuppressPromiseRef.current ?? beginFilePickerGuard();
    await Promise.race([
      guardPromise,
      new Promise<void>((resolve) => {
        setTimeout(resolve, 120);
      }),
    ]);
    fileInputRef.current?.click();
  }

  const micHint =
    voice?.available === false
      ? "点击重试麦克风（接上耳机或麦克风后会自动恢复）"
      : starting
        ? "正在开启麦克风…"
        : phase === "recording"
          ? "点击完成听写，或按 Enter 结束"
          : phase === "transcribing"
          ? "正在识别语音…"
          : voice?.remote
            ? "点击开始听写，或按住说话（将上传至远程识别服务，可能计费）"
            : autoSend
              ? "点击开始听写或按住说话，完成后直接发送"
              : "点击开始听写或按住说话，完成后填入输入框";

  const voiceDockCopy = (() => {
    if (muted) {
      return {
        title: "已静音",
        sub: "麦克风已暂停收音，点击取消静音继续对话",
      };
    }
    switch (phase) {
      case "starting":
        return {
          title: "正在准备语音…",
          sub: "正在开启麦克风并预热 Hermes 语音识别",
        };
      case "capturing":
        return {
          title: "正在收音…",
          sub: "说完停顿约 1.4 秒自动发送，也可点立即发送",
        };
      case "transcribing":
        return {
          title: "正在识别语音…",
          sub: "正在把刚才说的话转成文字",
        };
      case "thinking":
        return {
          title: "正在思考回答…",
          sub: "生成完成后会自动朗读回复",
        };
      case "speaking":
        return {
          title: "正在播报回复…",
          sub: "随时点击打断说话即可继续开口",
        };
      default:
        return {
          title: "正在聆听…",
          sub: "直接开口说话即可，说「停止语音」也可退出",
        };
    }
  })();

  const dockPrimaryAction = (() => {
    if (phase === "capturing" && onVoiceChatFlush) {
      return { label: "立即发送", onClick: () => onVoiceChatFlush() };
    }
    if (phase === "thinking" && onVoiceChatInterrupt) {
      return { label: "停止思考", onClick: () => onVoiceChatInterrupt() };
    }
    if (phase === "speaking" && (onVoiceChatInterrupt || onStopSpeaking)) {
      return {
        label: "打断说话",
        onClick: () => (onVoiceChatInterrupt ? onVoiceChatInterrupt() : onStopSpeaking?.()),
      };
    }
    if (onToggleVoiceMode) {
      return { label: "切回打字", onClick: () => onToggleVoiceMode() };
    }
    return null;
  })();

  return (
    <form
      className="chat-composer"
      data-pet={pet}
      data-compact={compact ? "true" : undefined}
      data-dragging={dragging ? "true" : undefined}
      data-voice-mode={voiceModeEnabled ? "true" : undefined}
      onSubmit={handleSubmit}
      onDragEnter={handleDragEnter}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      {dragging && (
        <div className="chat-drop-hint" role="status">
          松开即可添加图片、PDF 或文件附件
        </div>
      )}

      {voice?.remote && !voiceModeEnabled && (
        <div className="chat-remote-badge" role="note">
          <span>
            远程语音识别
            {voice.provider_label ? `（${voice.provider_label}）` : ""}
            ：{voice.fee_notice || "录音片段将上传至远程服务，可能产生费用。"}
          </span>
        </div>
      )}

      {dictationActive && (
        <div
          className="chat-voice-banner chat-dictation-strip"
          data-phase={phase}
          role="status"
          aria-live="polite"
        >
          <span className="chat-audio-bars" aria-hidden="true">
            {[0.38, 0.78, 1, 0.65, 0.42].map((scale) => (
              <i
                key={scale}
                style={{
                  transform: `scaleY(${transcribing ? 0.28 + 0.22 * scale : 0.18 + 0.82 * level * scale})`,
                }}
              />
            ))}
          </span>
          <span className="chat-voice-elapsed">{elapsedLabel}</span>
          <span className="chat-voice-partial">
            {starting
              ? "正在开启麦克风…"
              : transcribing
                ? "正在识别语音…"
                : voice?.partial
                  ? voice.partial
                  : "正在听写… 说完点完成，或按 Enter 结束"}
          </span>
          <span className="chat-voice-banner-actions">
            {onDictationCancel && (
              <button
                type="button"
                disabled={transcribing}
                onClick={() => {
                  micPressStartedAtRef.current = null;
                  micStopOnReleaseRef.current = false;
                  onDictationCancel();
                }}
              >
                取消
              </button>
            )}
            {onDictationFinish && (
              <button
                type="button"
                className="primary"
                disabled={starting || transcribing}
                onClick={() => {
                  micPressStartedAtRef.current = null;
                  micStopOnReleaseRef.current = false;
                  onDictationFinish();
                }}
              >
                {starting ? "准备中…" : transcribing ? "识别中…" : "完成"}
              </button>
            )}
          </span>
        </div>
      )}

      {fallbackNotice && (
        <p className="chat-voice-fallback" role="status">
          {fallbackNotice}
        </p>
      )}

      {!voiceModeEnabled && voice?.tts_fallback_notice && (
        <p className="chat-voice-fallback" role="status">
          {voice.tts_fallback_notice}
        </p>
      )}

      {showSlashPopover && (
        <div
          id={listboxId}
          className="chat-slash-popover"
          role="listbox"
          aria-label="Hermes 斜杠命令补全"
        >
          {slashItems.map((item, idx) => {
            const kindLabel =
              item.kind === "skill" ? "技能" : item.kind === "command" ? "命令" : item.kind;
            const rawCmd = item.display || item.text;
            const cmdDisplay =
              !value.includes(" ") && rawCmd && !rawCmd.startsWith("/") ? `/${rawCmd}` : rawCmd;
            return (
              <button
                key={`${item.text}-${idx}`}
                type="button"
                role="option"
                aria-selected={idx === slashIndex}
                className="chat-slash-item"
                onMouseDown={(e) => {
                  e.preventDefault();
                  acceptSlashItem(item);
                }}
              >
                <span className="chat-slash-cmd">{cmdDisplay}</span>
                {kindLabel && <span className="chat-slash-kind">{kindLabel}</span>}
                {item.meta && <span className="chat-slash-meta">{item.meta}</span>}
              </button>
            );
          })}
        </div>
      )}

      {attachments.length > 0 && !voiceModeEnabled && (
        <div className="chat-attachments-bar" aria-label="待发送附件">
          {attachments.map((att) => (
            <div
              key={att.id}
              className="chat-att-chip"
              data-error={att.error ? "true" : undefined}
            >
              {att.kind === "image" && isSafePreviewUrl(att.previewUrl) ? (
                <img className="chat-att-thumb" src={att.previewUrl} alt={att.name} />
              ) : (
                <span className="chat-att-badge">{ATTACHMENT_KIND_BADGE[att.kind]}</span>
              )}
              <div className="chat-att-info">
                <span className="chat-att-name">{att.name}</span>
                <span className="chat-att-sub">
                  {att.error
                    ? userMessage(att.error, "上传失败")
                    : att.uploading
                      ? "上传中…"
                      : formatBytes(att.size) || ATTACHMENT_KIND_BADGE[att.kind]}
                </span>
              </div>
              {onRemoveAttachment && (
                <button
                  type="button"
                  className="chat-att-remove"
                  aria-label={`移除附件 ${att.name}`}
                  onClick={() => onRemoveAttachment(att.id)}
                >
                  <CloseSmallIcon />
                </button>
              )}
            </div>
          ))}
        </div>
      )}

      {voiceModeEnabled ? (
        <div
          className="chat-voice-dock"
          data-phase={phase}
          data-muted={muted ? "true" : undefined}
          role="region"
          aria-label="连续语音聊天"
        >
          <div className="chat-voice-dock-status">
            <span className="chat-voice-dock-indicator" aria-hidden="true">
              <span className="chat-voice-live-dot" />
              <span className="chat-audio-bars">
                {[0.4, 0.82, 1, 0.68, 0.44].map((scale) => (
                  <i
                    key={scale}
                    style={{
                      transform: `scaleY(${muted ? 0.16 : phase === "speaking" || phase === "thinking" || phase === "transcribing" ? 0.32 + 0.42 * scale : 0.18 + 0.82 * level * scale})`,
                    }}
                  />
                ))}
              </span>
            </span>
            <div className="chat-voice-dock-copy">
              <strong>{voiceDockCopy.title}</strong>
              <small>{voiceDockCopy.sub}</small>
            </div>
          </div>

          {(voice?.tts_fallback_notice || voice?.remote) && (
            <div className="chat-voice-dock-notes">
              {voice?.tts_fallback_notice && (
                <span className="chat-voice-note-pill" role="status">
                  {voice.tts_fallback_notice}
                </span>
              )}
              {voice?.remote && (
                <span className="chat-voice-note-pill" data-tone="warn" role="note">
                  {voice.fee_notice || "当前使用远程语音服务，可能产生费用。"}
                </span>
              )}
            </div>
          )}

          <div className="chat-voice-dock-actions">
            {onVoiceChatToggleMute && (
              <button
                type="button"
                className="chat-dock-btn"
                aria-pressed={muted}
                aria-label={muted ? "取消静音" : "静音麦克风"}
                onClick={() => onVoiceChatToggleMute()}
              >
                <Icon name="mic" size={16} />
                <span>{muted ? "取消静音" : "静音"}</span>
              </button>
            )}
            {dockPrimaryAction && (
              <button
                type="button"
                className="primary chat-dock-btn"
                onClick={dockPrimaryAction.onClick}
              >
                {dockPrimaryAction.label}
              </button>
            )}
            {onToggleVoiceMode && (
              <button
                type="button"
                className="chat-dock-btn chat-dock-end-btn"
                aria-label="关闭语音聊天"
                onClick={() => onToggleVoiceMode()}
              >
                结束语音
              </button>
            )}
          </div>
        </div>
      ) : (
        <div className="chat-composer-row">
          {onAddFiles ? (
            <>
              <input
                ref={fileInputRef}
                type="file"
                multiple
                className="chat-file-input"
                aria-hidden="true"
                tabIndex={-1}
                accept="image/*,.pdf,audio/*,video/*,.txt,.md,.json,.csv,.log,.ts,.tsx,.js,.py,.rs,.toml,.yaml,.yml"
                onChange={(e) => {
                  const picked = Array.from(e.target.files ?? []);
                  releaseFilePickerGuard.current();
                  if (picked.length > 0) onAddFiles(picked);
                  e.target.value = "";
                }}
              />
              <button
                type="button"
                className="chat-icon-btn"
                aria-label="添加附件"
                title="添加图片、PDF、音视频或文件"
                disabled={disabled}
                onPointerDown={(e) => {
                  if (e.button === 0 && !disabled) {
                    void beginFilePickerGuard();
                  }
                }}
                onPointerCancel={() => releaseFilePickerGuard.current()}
                onPointerUp={() => {
                  if (filePickerPointerTimerRef.current !== null) {
                    clearTimeout(filePickerPointerTimerRef.current);
                  }
                  filePickerPointerTimerRef.current = setTimeout(() => {
                    releaseFilePickerGuard.current();
                  }, 300);
                }}
                onClick={() => {
                  void handleAttachButtonClick();
                }}
              >
                <PlusIcon />
              </button>
            </>
          ) : (
            <PetCrestIcon pet={pet} />
          )}

          <textarea
            ref={inputRef}
            className="chat-textarea"
            rows={1}
            aria-label="发送消息"
            aria-expanded={showSlashPopover ? "true" : undefined}
            aria-controls={showSlashPopover ? listboxId : undefined}
            placeholder={placeholder ?? `跟${petLabels[pet]}聊点什么…`}
            value={value}
            disabled={disabled}
            onChange={(e) => {
              setSlashDismissedValue(null);
              onChange(e.target.value);
            }}
            onKeyDown={handleKeyDown}
            onPaste={handlePaste}
          />

          {onDictationStart && (
            <button
              type="button"
              className="chat-icon-btn chat-mic-btn"
              data-recording={phase === "recording" ? "true" : undefined}
              data-unavailable={voice?.available === false ? "true" : undefined}
              aria-pressed={starting || phase === "recording"}
              aria-label={phase === "recording" ? "结束听写" : starting ? "正在开启麦克风" : "语音输入"}
              title={micHint}
              disabled={disabled || starting || transcribing || (streaming && !recording)}
              onPointerDown={(e) => {
                if (e.button !== 0 || disabled || starting || transcribing || (streaming && !recording)) {
                  return;
                }
                try {
                  e.currentTarget.setPointerCapture?.(e.pointerId);
                } catch {
                  // Ignore synthetic pointer events without active pointer ids.
                }
                if (phase === "recording") {
                  micStopOnReleaseRef.current = true;
                  return;
                }
                micStopOnReleaseRef.current = false;
                micPressStartedAtRef.current = Date.now();
                onDictationStart();
              }}
              onPointerUp={(e) => {
                try {
                  e.currentTarget.releasePointerCapture?.(e.pointerId);
                } catch {
                  // Ignore synthetic pointer events without active pointer ids.
                }
                if (micStopOnReleaseRef.current) {
                  micStopOnReleaseRef.current = false;
                  micPressStartedAtRef.current = null;
                  onDictationFinish?.();
                  return;
                }
                micPressStartedAtRef.current = null;
                if (phase === "recording" && (voice?.elapsed_ms ?? 0) >= MIC_HOLD_THRESHOLD_MS) {
                  onDictationFinish?.();
                }
              }}
              onPointerCancel={() => {
                micPressStartedAtRef.current = null;
                micStopOnReleaseRef.current = false;
              }}
              onClick={(e) => {
                // Handle keyboard activation (Enter/Space emits detail === 0).
                if (e.detail !== 0 || disabled || starting || transcribing) return;
                if (phase === "recording") {
                  onDictationFinish?.();
                } else if (!streaming) {
                  onDictationStart();
                }
              }}
            >
              <Icon name="mic" size={18} />
            </button>
          )}

          {onToggleVoiceMode && (
            <button
              type="button"
              className="chat-voice-mode-btn"
              aria-pressed={voiceModeEnabled}
              aria-label={voiceModeEnabled ? "关闭语音聊天" : "开启语音聊天"}
              title={voiceModeEnabled ? "关闭连续语音聊天" : "开启连续语音聊天"}
              disabled={disabled}
              onClick={() => onToggleVoiceMode()}
            >
              <Icon name="waveform" size={16} />
              <span>{voiceModeEnabled ? "语音中" : "语音聊天"}</span>
            </button>
          )}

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
              disabled={!canSend}
            >
              发送
            </button>
          )}
        </div>
      )}
    </form>
  );
}
