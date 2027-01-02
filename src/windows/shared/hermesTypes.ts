import type { PetId } from "../../engine3d/types";

export type HermesTimestamp = number | string;

export type HermesGatewayState = "unknown" | "not_installed" | "stopped" | "running" | "error";

export type HermesConnectionState =
  | "disconnected"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "error";

export interface HermesStatus {
  enabled: boolean;
  installed: boolean;
  version: string | null;
  gateway_state: HermesGatewayState;
  connection_state: HermesConnectionState;
  active_profile: string | null;
  active_profile_display_name?: string | null;
  active_pet?: PetId | string | null;
  active_session_id?: string | null;
  error: string | null;
  mcp_bridge_running: boolean;
}

export interface HermesSettings {
  enabled: boolean;
  pet_profiles: Partial<Record<PetId, string>> & Record<string, string>;
  voice_auto_send: boolean;
  voice_auto_tts: boolean;
  voice_remote_disclosed: boolean;
  mcp_bridge_enabled: boolean;
}

export const DEFAULT_HERMES_SETTINGS: HermesSettings = {
  enabled: false,
  pet_profiles: {},
  voice_auto_send: false,
  voice_auto_tts: false,
  voice_remote_disclosed: false,
  mcp_bridge_enabled: false,
};

export interface HermesProfile {
  name: string;
  display_name: string;
  model: string | null;
  provider: string | null;
  description: string;
  skill_count: number;
  is_default: boolean;
  has_soul: boolean;
  last_session_preview: string | null;
}

export interface CreateHermesProfileInput {
  name: string;
  display_name?: string;
  description?: string;
  model?: string;
  provider?: string;
}

export interface HermesPersonaMemory {
  profile: string;
  soul_markdown: string;
  memory_markdown: string;
  user_markdown: string;
  memory_provider: string | null;
}

export type HermesMemoryResetTarget = "memory" | "user" | "all";

export interface HermesSessionSummary {
  id: string;
  title: string;
  preview: string;
  started_at: HermesTimestamp;
  last_active: HermesTimestamp;
  message_count: number;
  ephemeral: boolean;
  profile?: string;
  unread?: boolean;
}

export type SessionRecencyLabel = "今天" | "昨天" | "更早";

export interface SessionRecencyGroup {
  label: SessionRecencyLabel;
  sessions: HermesSessionSummary[];
}

export type ToolActivityStatus = "running" | "completed" | "failed" | "cancelled";

export interface ToolActivity {
  id: string;
  name: string;
  status: ToolActivityStatus;
  summary?: string;
  args_preview?: string;
  result_preview?: string;
  started_at?: HermesTimestamp;
  duration_ms?: number;
}

export type ChatMessageRole = "user" | "assistant" | "system";

export interface HermesSlashCompletion {
  text: string;
  display: string;
  meta: string;
  kind?: string | null;
}

export interface HermesSlashExecResult {
  output: string;
  handled: boolean;
  error?: string | null;
  directive_type?: string | null;
  display?: string | null;
}

export interface HermesAttachment {
  id: string;
  name: string;
  mime: string;
  path?: string;
  inlineText?: string;
  size?: number;
  previewUrl?: string;
  kind: "image" | "pdf" | "media" | "file";
  uploading?: boolean;
  error?: string | null;
}

export interface HermesPromptAttachment {
  path: string;
  mime: string;
}

export interface HermesAttachBytesInput {
  sessionId?: string;
  filename: string;
  mime: string;
  contentBase64: string;
  profile?: string;
}

export interface HermesAttachBytesResult {
  attached: boolean;
  path?: string;
  mime?: string;
  name?: string;
  bytes?: number;
  message?: string;
  kind?: string | null;
  ref_text?: string | null;
  text_preview?: string | null;
}

export interface HermesBotChatSession {
  session: HermesSessionSummary;
  messages: ChatMessage[];
  open_requests?: HermesApprovalRequest[];
  running?: boolean;
}

export interface ChatMessage {
  id: string;
  row_id?: number;
  role: ChatMessageRole;
  content: string;
  created_at: HermesTimestamp;
  streaming?: boolean;
  interim?: boolean;
  error?: string | null;
  tools?: ToolActivity[];
  attachments?: Array<Pick<HermesAttachment, "id" | "name" | "mime" | "kind" | "previewUrl">>;
  pet_id?: PetId;
  profile?: string;
  unread?: boolean;
}

export type HermesApprovalKind = "approval" | "clarify" | "sudo" | "secret";

export type HermesApprovalRisk = "low" | "medium" | "high" | "critical";

export interface HermesApprovalChoice {
  id: string;
  label: string;
  value: string;
  tone?: "primary" | "default" | "danger";
}

export interface HermesApprovalRequest {
  request_id: string;
  kind: HermesApprovalKind;
  command: string | null;
  description: string;
  path: string | null;
  host: string | null;
  risk: HermesApprovalRisk;
  choices: HermesApprovalChoice[];
}

export const DEFAULT_APPROVAL_CHOICES: readonly HermesApprovalChoice[] = [
  { id: "approve_once", label: "单次允许", value: "approve_once", tone: "primary" },
  { id: "approve_session", label: "本次会话允许", value: "approve_session", tone: "default" },
  { id: "approve_always", label: "始终允许", value: "approve_always", tone: "default" },
  { id: "reject", label: "拒绝", value: "reject", tone: "danger" },
] as const;

export type VoicePhase =
  | "idle"
  | "recording"
  | "transcribing"
  | "starting"
  | "listening"
  | "capturing"
  | "thinking"
  | "speaking";

export interface HermesVoiceWarmResult {
  ok: boolean;
  provider?: string | null;
  warmed?: boolean | null;
  action?: string | null;
  error?: string | null;
}

export interface HermesVoiceTranscribeResult {
  transcript: string;
  provider?: string | null;
}

export interface HermesVoiceSpeakResult {
  data_url: string;
  mime_type: string;
  provider?: string | null;
}

export type HermesSttLanguage = "zh" | "auto" | "en";

export type HermesSttModel =
  | "tinyasr"
  | "tiny"
  | "base"
  | "small"
  | "medium"
  | "turbo"
  | "large-v3";

export interface HermesSttConfigPatch {
  enabled?: boolean;
  language?: HermesSttLanguage;
  local_model?: HermesSttModel;
  idle_unload_seconds?: number;
}

export interface HermesLocalTtsStatus {
  installed: boolean;
  running: boolean;
  ready: boolean;
  autostart: boolean;
  autostart_supported: boolean;
  model: string | null;
  device: string | null;
  voices: string[];
  vram_allocated_mb: number | null;
  error: string | null;
}

export interface HermesVoiceState {
  available: boolean;
  recording: boolean;
  speaking: boolean;
  level: number;
  partial: string;
  remote: boolean;
  provider_label: string | null;
  fee_notice: string | null;
  error: string | null;
  stt_language?: string | null;
  stt_enabled?: boolean | null;
  stt_provider?: string | null;
  stt_local_model?: string | null;
  stt_idle_unload_seconds?: number | null;
  tts_provider?: string | null;
  tts_voice?: string | null;
  voice_mode_enabled?: boolean;
  details?: string | null;
  phase?: VoicePhase;
  muted?: boolean;
  elapsed_ms?: number;
  tts_fallback_notice?: string | null;
}

export type HermesEvent =
  | {
      type: "connection_changed";
      connection_state: HermesConnectionState;
      gateway_state?: HermesGatewayState;
      active_profile?: string | null;
      active_profile_display_name?: string | null;
      mcp_bridge_running?: boolean;
      error?: string | null;
    }
  | {
      type: "message_start";
      session_id: string;
      message_id: string;
      row_id?: number;
      profile?: string;
    }
  | {
      type: "message_delta";
      session_id: string;
      message_id: string;
      delta: string;
    }
  | {
      type: "message_interim";
      session_id: string;
      message_id: string;
      content: string;
    }
  | {
      type: "message_complete";
      session_id: string;
      message_id: string;
      row_id?: number;
      user_row_id?: number | null;
      content?: string;
      error?: string | null;
      unread?: boolean;
      preview?: string;
    }
  | {
      type: "tool_start";
      session_id: string;
      message_id: string;
      tool: ToolActivity;
    }
  | {
      type: "tool_progress";
      session_id: string;
      message_id: string;
      tool_id: string;
      summary?: string;
      result_preview?: string;
    }
  | {
      type: "tool_complete";
      session_id: string;
      message_id: string;
      tool_id: string;
      status: Exclude<ToolActivityStatus, "running">;
      summary?: string;
      result_preview?: string;
      duration_ms?: number;
    }
  | {
      type: "session_title_updated";
      session_id: string;
      title: string;
    }
  | {
      type: "approval_opened";
      session_id?: string;
      request: HermesApprovalRequest;
    }
  | {
      type: "approval_cancelled";
      request_id: string;
    }
  | {
      type: "voice_state";
      voice: HermesVoiceState;
    }
  | {
      type: "voice_partial";
      partial: string;
      level?: number;
    }
  | {
      type: "voice_transcript";
      session_id?: string;
      transcript: string;
    }
  | {
      type: "voice_interrupted";
      reason?: string | null;
    };

export interface HermesSubmitPromptInput {
  sessionId: string;
  text: string;
  profile?: string;
  ephemeral?: boolean;
  regenerateFromRowId?: number;
  voiceTurn?: boolean;
  attachments?: Array<{ path: string; mime: string }>;
}

export interface HermesSubmitPromptResult {
  status?: string | null;
  user_row_id?: number | null;
}

export interface HermesClientApi {
  getStatus(): Promise<HermesStatus>;
  probe(): Promise<HermesStatus>;
  getSettings(): Promise<HermesSettings>;
  saveSettings(settings: HermesSettings): Promise<HermesSettings>;
  connect?(profile?: string): Promise<HermesStatus>;
  disconnect?(): Promise<HermesStatus>;

  listProfiles(): Promise<HermesProfile[]>;
  createProfile(input: CreateHermesProfileInput): Promise<HermesProfile>;
  getPersonaMemory(profile: string): Promise<HermesPersonaMemory>;
  saveSoulMarkdown(profile: string, soulMarkdown: string): Promise<HermesPersonaMemory>;
  resetProfileMemory(
    profile: string,
    target?: HermesMemoryResetTarget,
  ): Promise<HermesPersonaMemory>;

  listSessions(profile?: string): Promise<HermesSessionSummary[]>;
  createSession(options?: { profile?: string; ephemeral?: boolean }): Promise<HermesSessionSummary>;
  resumeSession(
    sessionId: string,
  ): Promise<{
    session: HermesSessionSummary;
    messages: ChatMessage[];
    open_requests?: HermesApprovalRequest[];
    running?: boolean;
  }>;
  renameSession(sessionId: string, title: string): Promise<HermesSessionSummary>;
  deleteSession(sessionId: string): Promise<void>;
  submitPrompt(input: HermesSubmitPromptInput): Promise<HermesSubmitPromptResult | void>;
  stopGeneration(sessionId: string): Promise<void>;
  respondApproval(requestId: string, decision: string, extraValue?: string): Promise<void>;

  getVoiceState?(profile?: string): Promise<HermesVoiceState>;
  setVoiceLanguage?(language: HermesSttLanguage, profile?: string): Promise<HermesVoiceState>;
  setSttConfig?(patch: HermesSttConfigPatch, profile?: string): Promise<HermesVoiceState>;
  getLocalTtsStatus?(): Promise<HermesLocalTtsStatus>;
  startLocalTts?(): Promise<HermesLocalTtsStatus>;
  stopLocalTts?(): Promise<HermesLocalTtsStatus>;
  setLocalTtsAutostart?(enabled: boolean): Promise<HermesLocalTtsStatus>;
  warmVoice?(profile?: string): Promise<HermesVoiceWarmResult>;
  transcribeAudio?(
    audioBase64: string,
    mimeType: string,
    profile?: string,
  ): Promise<HermesVoiceTranscribeResult>;
  speakAudio?(text: string, profile?: string): Promise<HermesVoiceSpeakResult>;

  openBotChat?(profile?: string): Promise<HermesBotChatSession>;
  completeSlash?(
    text: string,
    sessionId?: string,
    profile?: string,
  ): Promise<HermesSlashCompletion[]>;
  execSlash?(
    command: string,
    sessionId: string,
    profile?: string,
  ): Promise<HermesSlashExecResult>;
  attachBytes?(input: HermesAttachBytesInput): Promise<HermesAttachBytesResult>;
  resizeSpotlight?(width: number, height: number, dpr?: number): Promise<void>;
  setSpotlightPinned?(pinned: boolean): Promise<void>;
  setSpotlightBlurSuppressed?(suppressed: boolean): Promise<void>;
  dragSpotlight?(): Promise<void>;

  subscribe?(listener: (event: HermesEvent) => void): () => void;
}

export type HermesHubApi = Pick<
  HermesClientApi,
  | "getStatus"
  | "probe"
  | "getSettings"
  | "saveSettings"
  | "listProfiles"
  | "createProfile"
  | "getPersonaMemory"
  | "saveSoulMarkdown"
  | "resetProfileMemory"
> &
  Partial<
    Pick<
      HermesClientApi,
      | "connect"
      | "disconnect"
      | "subscribe"
      | "getVoiceState"
      | "setVoiceLanguage"
      | "setSttConfig"
      | "getLocalTtsStatus"
      | "startLocalTts"
      | "stopLocalTts"
      | "setLocalTtsAutostart"
    >
  >;

export type HermesChatApi = Pick<
  HermesClientApi,
  | "listSessions"
  | "createSession"
  | "resumeSession"
  | "renameSession"
  | "deleteSession"
  | "submitPrompt"
  | "stopGeneration"
  | "respondApproval"
> &
  Partial<
    Pick<
      HermesClientApi,
      | "getStatus"
      | "getSettings"
      | "connect"
      | "getVoiceState"
      | "warmVoice"
      | "transcribeAudio"
      | "speakAudio"
      | "openBotChat"
      | "completeSlash"
      | "execSlash"
      | "attachBytes"
      | "resizeSpotlight"
      | "setSpotlightPinned"
      | "setSpotlightBlurSuppressed"
      | "dragSpotlight"
      | "subscribe"
    >
  >;

export function parseHermesTimestampMs(value: HermesTimestamp): number {
  if (typeof value === "number") {
    if (!Number.isFinite(value)) return 0;
    // Values below 1e12 represent Unix epoch seconds; convert to milliseconds.
    return value > 0 && value < 1_000_000_000_000 ? value * 1000 : value;
  }
  const trimmed = value.trim();
  if (!trimmed) return 0;
  const numeric = Number(trimmed);
  if (Number.isFinite(numeric)) {
    return numeric > 0 && numeric < 1_000_000_000_000 ? numeric * 1000 : numeric;
  }
  const parsed = Date.parse(trimmed);
  return Number.isFinite(parsed) ? parsed : 0;
}

function startOfLocalDayMs(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

export function groupSessionsByRecency(
  sessions: readonly HermesSessionSummary[],
  nowMs: number = Date.now(),
): SessionRecencyGroup[] {
  const todayStart = startOfLocalDayMs(nowMs);
  const yesterdayStart = startOfLocalDayMs(todayStart - 12 * 3_600_000);

  const buckets: Record<SessionRecencyLabel, { session: HermesSessionSummary; ts: number }[]> = {
    今天: [],
    昨天: [],
    更早: [],
  };

  for (const session of sessions) {
    const ts = parseHermesTimestampMs(session.last_active ?? session.started_at);
    if (ts >= todayStart) {
      buckets["今天"].push({ session, ts });
    } else if (ts >= yesterdayStart) {
      buckets["昨天"].push({ session, ts });
    } else {
      buckets["更早"].push({ session, ts });
    }
  }

  const labels: readonly SessionRecencyLabel[] = ["今天", "昨天", "更早"];
  return labels
    .filter((label) => buckets[label].length > 0)
    .map((label) => ({
      label,
      sessions: buckets[label].sort((a, b) => b.ts - a.ts).map((entry) => entry.session),
    }));
}

export function filterSessions(
  sessions: readonly HermesSessionSummary[],
  query: string,
): HermesSessionSummary[] {
  const q = query.trim().toLowerCase();
  if (!q) return [...sessions];
  return sessions.filter((session) => {
    const haystack = [session.title, session.preview, session.id, session.profile ?? ""]
      .join("\n")
      .toLowerCase();
    return haystack.includes(q);
  });
}

export function formatRelativeSessionTime(
  timestamp: HermesTimestamp,
  nowMs: number = Date.now(),
): string {
  const ts = parseHermesTimestampMs(timestamp);
  if (!ts) return "";
  const diffMs = nowMs - ts;
  if (diffMs >= 0 && diffMs < 60_000) return "刚刚";
  if (diffMs >= 60_000 && diffMs < 3_600_000) return `${Math.floor(diffMs / 60_000)} 分钟前`;
  const todayStart = startOfLocalDayMs(nowMs);
  const yesterdayStart = startOfLocalDayMs(todayStart - 12 * 3_600_000);
  const d = new Date(ts);
  if (ts >= todayStart) {
    const hh = String(d.getHours()).padStart(2, "0");
    const mm = String(d.getMinutes()).padStart(2, "0");
    return `${hh}:${mm}`;
  }
  if (ts >= yesterdayStart) return "昨天";
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

export function decodeHermesProfileSlug(slug: string): string | null {
  const trimmed = slug.trim();
  if (!trimmed) return null;
  const segments = trimmed.split("-");
  if (segments.length === 0) return null;
  const chars: string[] = [];
  for (const segment of segments) {
    const match = /^u([0-9a-fA-F]{4,6})$/.exec(segment);
    if (!match) return null;
    const codePoint = Number.parseInt(match[1], 16);
    if (
      !Number.isFinite(codePoint) ||
      codePoint < 0x20 ||
      (codePoint >= 0x7f && codePoint <= 0x9f) ||
      codePoint > 0x10ffff ||
      (codePoint >= 0xd800 && codePoint <= 0xdfff)
    ) {
      return null;
    }
    chars.push(String.fromCodePoint(codePoint));
  }
  return chars.join("");
}

export function formatProfileLabel(profile: Pick<HermesProfile, "name" | "display_name">): string {
  const name = (profile.name ?? "").trim();
  const display = (profile.display_name ?? "").trim();
  if (display && display !== name) {
    return decodeHermesProfileSlug(display) ?? display;
  }
  if (name === "default") return "默认智能体";
  const decoded = decodeHermesProfileSlug(name);
  if (decoded) return decoded;
  return display || name || "默认智能体";
}

export const connectionStateMeta: Record<
  HermesConnectionState,
  { label: string; tone: "good" | "warn" | "bad" | "" }
> = {
  disconnected: { label: "未连接", tone: "" },
  connecting: { label: "连接中…", tone: "warn" },
  connected: { label: "已连接", tone: "good" },
  reconnecting: { label: "重连中…", tone: "warn" },
  error: { label: "连接异常", tone: "bad" },
};
