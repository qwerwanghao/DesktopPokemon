import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type DragEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { petLabels, type PetId } from "../../engine3d/types";
import * as ipc from "../../ipc";
import {
  applyConnectionChangedEvent,
  applyVoiceHotPlugState,
  isDirectSlashCommand,
  MessageStreamView,
  planRegenerate,
  shouldCommitVoiceTranscript,
  validateAttachmentFile,
  VoiceComposerBar,
  type VoiceTranscriptDedupeState,
} from "../shared/ChatPrimitives";
import { userMessage } from "../shared/errors";
import {
  DEFAULT_HERMES_SETTINGS,
  formatProfileLabel,
  parseHermesTimestampMs,
  type ChatMessage,
  type HermesApprovalRequest,
  type HermesAttachment,
  type HermesBotChatSession,
  type HermesChatApi,
  type HermesEvent,
  type HermesSettings,
  type HermesSlashCompletion,
  type HermesStatus,
  type HermesVoiceState,
} from "../shared/hermesTypes";
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import {
  probeAudioInputAvailable,
  startMicLevelMeter,
  watchAudioDeviceChanges,
  type MicLevelHandle,
} from "../shared/micLevel";
import "./spotlight.css";

export const SPOTLIGHT_DEFAULT_WIDTH = 640;
export const SPOTLIGHT_WIDE_WIDTH = 860;
export const SPOTLIGHT_MIN_HEIGHT = 72;
export const SPOTLIGHT_MAX_HEIGHT_CAP = 700;
export const SPOTLIGHT_CLEAR_STORAGE_KEY = "desktop-pokemon:spotlight-clear-cutoffs:v1";
const SPOTLIGHT_CLEAR_MAX_IDS = 200;
const SPOTLIGHT_CLEAR_MAX_SESSIONS = 64;

export interface SpotlightClearCutoff {
  maxRowId: number | null;
  hiddenIds: string[];
  hiddenCount: number;
  clearedAtMs: number;
  hadUnindexedTail: boolean;
  tailFingerprint: { role: ChatMessage["role"]; content: string } | null;
}

export function shouldStartSpotlightDrag(target: EventTarget | null, button: number): boolean {
  if (button !== 0) return false;
  if (target && typeof (target as Element).closest === "function") {
    if (
      (target as Element).closest(
        'button, a, input, textarea, select, summary, [role="button"], [data-no-drag="true"]',
      )
    ) {
      return false;
    }
  }
  return true;
}

export function buildSpotlightClearCutoff(
  existing: SpotlightClearCutoff | null,
  rawHydrated: readonly ChatMessage[],
  visibleMessages: readonly ChatMessage[],
  nowMs: number = Date.now(),
): SpotlightClearCutoff {
  let maxRowId: number | null =
    existing && typeof existing.maxRowId === "number" && Number.isFinite(existing.maxRowId)
      ? existing.maxRowId
      : null;
  for (const list of [rawHydrated, visibleMessages]) {
    for (const msg of list) {
      if (typeof msg.row_id === "number" && Number.isFinite(msg.row_id)) {
        maxRowId = maxRowId === null ? msg.row_id : Math.max(maxRowId, msg.row_id);
      }
    }
  }

  const seen = new Set<string>();
  const hiddenIds: string[] = [];
  for (const id of existing?.hiddenIds ?? []) {
    if (!seen.has(id)) {
      seen.add(id);
      hiddenIds.push(id);
    }
  }
  for (const list of [rawHydrated, visibleMessages]) {
    for (const msg of list) {
      if (msg.id && !seen.has(msg.id)) {
        seen.add(msg.id);
        hiddenIds.push(msg.id);
      }
    }
  }
  const cappedIds =
    hiddenIds.length > SPOTLIGHT_CLEAR_MAX_IDS
      ? hiddenIds.slice(hiddenIds.length - SPOTLIGHT_CLEAR_MAX_IDS)
      : hiddenIds;

  const prevIds = new Set(existing?.hiddenIds ?? []);
  const rawIds = new Set(rawHydrated.map((m) => m.id));
  const newLiveCount = visibleMessages.filter(
    (m) => !rawIds.has(m.id) && !prevIds.has(m.id),
  ).length;
  const hiddenCount = Math.max(
    (existing?.hiddenCount ?? 0) + newLiveCount,
    rawHydrated.length,
    visibleMessages.length,
  );

  const tailMsg = visibleMessages.length > 0 ? visibleMessages[visibleMessages.length - 1] : null;
  const hadUnindexedTail = tailMsg
    ? typeof tailMsg.row_id !== "number"
    : (existing?.hadUnindexedTail ?? false);
  const tailFingerprint = tailMsg
    ? typeof tailMsg.row_id !== "number"
      ? { role: tailMsg.role, content: tailMsg.content }
      : null
    : (existing?.tailFingerprint ?? null);

  return {
    maxRowId,
    hiddenIds: cappedIds,
    hiddenCount,
    clearedAtMs: nowMs,
    hadUnindexedTail,
    tailFingerprint,
  };
}

export function filterClearedSpotlightMessages(
  messages: readonly ChatMessage[],
  cutoff: SpotlightClearCutoff | null,
): ChatMessage[] {
  if (!cutoff) return [...messages];
  const hiddenSet = new Set(cutoff.hiddenIds);
  let cutIndex = -1;
  for (let i = 0; i < messages.length; i++) {
    const msg = messages[i];
    const ts = parseHermesTimestampMs(msg.created_at);
    const hitRowId =
      cutoff.maxRowId !== null &&
      typeof msg.row_id === "number" &&
      Number.isFinite(msg.row_id) &&
      msg.row_id <= cutoff.maxRowId;
    const hitId = hiddenSet.has(msg.id);
    const hitFingerprint =
      cutoff.hadUnindexedTail &&
      cutoff.tailFingerprint !== null &&
      msg.role === cutoff.tailFingerprint.role &&
      msg.content === cutoff.tailFingerprint.content &&
      (ts === 0 || ts <= cutoff.clearedAtMs + 5000);
    const hitUnindexedCount =
      cutoff.maxRowId === null && typeof msg.row_id !== "number" && i < cutoff.hiddenCount;
    const hitTimestamp = cutoff.hadUnindexedTail && ts > 0 && ts <= cutoff.clearedAtMs;
    if (hitRowId || hitId || hitFingerprint || hitUnindexedCount || hitTimestamp) {
      cutIndex = i;
    }
  }
  return messages.slice(cutIndex + 1);
}

function readClearCutoffMap(): Record<string, SpotlightClearCutoff> {
  try {
    if (typeof localStorage === "undefined") return {};
    const raw = localStorage.getItem(SPOTLIGHT_CLEAR_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, SpotlightClearCutoff>)
      : {};
  } catch {
    return {};
  }
}

export function loadSpotlightClearCutoff(sessionId: string): SpotlightClearCutoff | null {
  if (!sessionId) return null;
  const map = readClearCutoffMap();
  const entry = map[sessionId];
  if (!entry || typeof entry !== "object") return null;
  return entry;
}

export function saveSpotlightClearCutoff(sessionId: string, cutoff: SpotlightClearCutoff): void {
  if (!sessionId) return;
  try {
    if (typeof localStorage === "undefined") return;
    const map = readClearCutoffMap();
    map[sessionId] = cutoff;
    const entries = Object.entries(map).sort(
      (a, b) => (b[1]?.clearedAtMs ?? 0) - (a[1]?.clearedAtMs ?? 0),
    );
    const trimmed = Object.fromEntries(entries.slice(0, SPOTLIGHT_CLEAR_MAX_SESSIONS));
    localStorage.setItem(SPOTLIGHT_CLEAR_STORAGE_KEY, JSON.stringify(trimmed));
  } catch {
    // Ignore storage quota or private-mode restrictions cleanly.
  }
}

export interface SpotlightProps {
  api?: HermesChatApi;
  pet?: PetId;
  initialStatus?: HermesStatus | null;
  initialSettings?: HermesSettings | null;
  initialMessages?: ChatMessage[];
  initialActiveSessionId?: string | null;
  initialPendingApproval?: HermesApprovalRequest | null;
  initialVoice?: HermesVoiceState | null;
  initialStreaming?: boolean;
  initialPinned?: boolean;
  initialWide?: boolean;
  initialAttachments?: HermesAttachment[];
  initialComposerText?: string;
  initialSlashCompletions?: readonly HermesSlashCompletion[];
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
  voice_mode_enabled: false,
  details: null,
};

export function computeSpotlightTargetWidth(wide: boolean): number {
  return wide ? SPOTLIGHT_WIDE_WIDTH : SPOTLIGHT_DEFAULT_WIDTH;
}

export function computeSpotlightMaxHeight(availHeight?: number): number {
  const screenH =
    typeof availHeight === "number" && Number.isFinite(availHeight) && availHeight > 0
      ? availHeight
      : 900;
  return Math.min(Math.round(screenH * 0.65), SPOTLIGHT_MAX_HEIGHT_CAP);
}

export function measureSpotlightDesiredHeight(root: HTMLElement): number {
  const parsePx = (value: string | undefined): number => {
    const n = Number.parseFloat(value ?? "");
    return Number.isFinite(n) ? n : 0;
  };
  const rootStyle = getComputedStyle(root);
  const padBorder =
    parsePx(rootStyle.paddingTop) +
    parsePx(rootStyle.paddingBottom) +
    parsePx(rootStyle.borderTopWidth) +
    parsePx(rootStyle.borderBottomWidth);
  const rowGap = parsePx(rootStyle.rowGap || rootStyle.gap);
  const children = Array.from(root.children) as HTMLElement[];
  if (children.length === 0) {
    return Math.ceil(Math.max(root.getBoundingClientRect().height, root.scrollHeight));
  }
  let contentH = 0;
  for (let i = 0; i < children.length; i++) {
    if (i > 0) contentH += rowGap;
    const child = children[i];
    const childStyle = getComputedStyle(child);
    const childMargin = parsePx(childStyle.marginTop) + parsePx(childStyle.marginBottom);
    if (child.classList.contains("spot-stream-wrap")) {
      const wrapExtra =
        parsePx(childStyle.paddingTop) +
        parsePx(childStyle.paddingBottom) +
        parsePx(childStyle.borderTopWidth) +
        parsePx(childStyle.borderBottomWidth);
      const stream = child.querySelector?.(".chat-stream") as HTMLElement | null;
      if (stream) {
        contentH +=
          childMargin +
          wrapExtra +
          Math.max(stream.scrollHeight, Math.ceil(stream.getBoundingClientRect().height));
      } else {
        contentH +=
          childMargin + Math.max(child.scrollHeight, Math.ceil(child.getBoundingClientRect().height));
      }
    } else {
      contentH +=
        childMargin + Math.max(child.scrollHeight, Math.ceil(child.getBoundingClientRect().height));
    }
  }
  return Math.ceil(padBorder + contentH);
}

export function shouldHideSpotlightOnBlur(pinned: boolean): boolean {
  return !pinned;
}

export function resolvePetBoundProfile(
  pet: PetId,
  settings?: HermesSettings | null,
  status?: HermesStatus | null,
): string {
  const direct = settings?.pet_profiles?.[pet]?.trim();
  if (direct) return direct;
  const hasExplicitBindings = Boolean(
    settings?.pet_profiles && Object.values(settings.pet_profiles).some((v) => v?.trim()),
  );
  if (hasExplicitBindings) return "default";
  return status?.active_profile?.trim() || "default";
}

export function buildPromptTextWithAttachments(
  trimmedText: string,
  readyAttachments: readonly HermesAttachment[],
): string {
  const inlineNotes = readyAttachments
    .filter((a) => !a.path && Boolean(a.inlineText?.trim()))
    .map((a) => a.inlineText!.trim());
  if (inlineNotes.length === 0) return trimmedText;
  return [trimmedText, ...inlineNotes].filter(Boolean).join("\n\n");
}

export function shouldDispatchVoiceStop(
  turnActive: boolean,
  captureStarted: boolean,
): boolean {
  return turnActive && captureStarted;
}

export function resolveSpotlightDisplayName(
  pet: PetId,
  boundProfile: string,
  status?: HermesStatus | null,
): { primary: string; secondary: string | null } {
  const petName = petLabels[pet];
  const matchingDisplay =
    status?.active_profile && status.active_profile === boundProfile
      ? (status.active_profile_display_name ?? "")
      : "";
  const friendlyAgent = formatProfileLabel({
    name: boundProfile,
    display_name: matchingDisplay,
  });
  if (!friendlyAgent || friendlyAgent === petName) {
    return { primary: petName, secondary: null };
  }
  return { primary: petName, secondary: friendlyAgent };
}

export async function hydrateBotChatSession(
  client: HermesChatApi,
  profile: string,
  fallbackSessionId?: string | null,
): Promise<HermesBotChatSession | null> {
  if (client.openBotChat) {
    return await client.openBotChat(profile);
  }
  if (fallbackSessionId) {
    const resumed = await client.resumeSession(fallbackSessionId);
    return {
      session: resumed.session,
      messages: resumed.messages,
      open_requests: resumed.open_requests,
      running: Boolean(resumed.running) || resumed.messages.some((m) => m.streaming),
    };
  }
  return null;
}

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

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const comma = result.indexOf(",");
      resolve(comma >= 0 ? result.slice(comma + 1) : result);
    };
    reader.onerror = () => reject(reader.error ?? new Error("读取附件失败"));
    reader.readAsDataURL(file);
  });
}

function ClearIcon() {
  return (
    <svg
      aria-hidden="true"
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M3 6h18" />
      <path d="M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2" />
      <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6" />
      <path d="M10 11v6M14 11v6" />
    </svg>
  );
}

function PinIcon({ pinned }: { pinned: boolean }) {
  return (
    <svg
      aria-hidden="true"
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill={pinned ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M12 17v5" />
      <path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z" />
    </svg>
  );
}

function WidthToggleIcon({ wide }: { wide: boolean }) {
  return (
    <svg
      aria-hidden="true"
      width="14"
      height="14"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {wide ? (
        <path d="M4 12h6m0 0-3-3m3 3-3 3M20 12h-6m0 0 3-3m-3 3 3 3" />
      ) : (
        <path d="M10 12H4m0 0 3-3m-3 3 3 3M14 12h6m0 0-3-3m3 3-3 3" />
      )}
    </svg>
  );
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
  initialStreaming = false,
  initialPinned = false,
  initialWide = false,
  initialAttachments = [],
  initialComposerText = "",
  initialSlashCompletions = [],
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
  const [composerText, setComposerText] = useState(initialComposerText);
  const [attachments, setAttachments] = useState<HermesAttachment[]>(initialAttachments);
  const [streaming, setStreaming] = useState(initialStreaming);
  const [pinned, setPinned] = useState(initialPinned);
  const [wide, setWide] = useState(initialWide);
  const [rootDragging, setRootDragging] = useState(false);
  const [pendingApproval, setPendingApproval] = useState<HermesApprovalRequest | null>(
    initialPendingApproval,
  );
  const [approvalBusy, setApprovalBusy] = useState(false);
  const [voice, setVoice] = useState<HermesVoiceState>(initialVoice ?? DEFAULT_VOICE);
  const [speakingMessageId, setSpeakingMessageId] = useState<string | null>(null);
  const [error, setError] = useState("");

  const bar = useRef<HTMLDivElement>(null);
  const petRef = useRef<PetId>(pet);
  petRef.current = pet;
  const activeSessionRef = useRef<string | null>(activeSessionId);
  activeSessionRef.current = activeSessionId;
  const settingsRef = useRef<HermesSettings | null>(settings);
  settingsRef.current = settings;
  const pinnedRef = useRef(pinned);
  pinnedRef.current = pinned;
  const wideRef = useRef(wide);
  wideRef.current = wide;
  const streamingRef = useRef(streaming);
  streamingRef.current = streaming;
  const rawHydratedMessagesRef = useRef<ChatMessage[]>(initialMessages);
  const micMeterRef = useRef<MicLevelHandle | null>(null);
  const voiceCaptureStartedRef = useRef(false);
  const voiceModeBusyRef = useRef(false);
  const blobUrlsRef = useRef<Set<string>>(new Set());
  const rootDragDepthRef = useRef(0);
  const lastBoundsRef = useRef<{ width: number; height: number; dpr: number }>({
    width: 0,
    height: 0,
    dpr: 0,
  });
  const voiceDedupeRef = useRef<VoiceTranscriptDedupeState>({
    turnId: 0,
    turnActive: false,
    turnCommitted: false,
    lastText: "",
    lastAt: 0,
  });

  const enabled = settings?.enabled ?? status?.enabled ?? false;
  const connected =
    enabled &&
    (status?.connection_state === "connected" || status?.connection_state === "reconnecting");
  const boundProfile = resolvePetBoundProfile(pet, settings, status);
  const boundProfileRef = useRef(boundProfile);
  boundProfileRef.current = boundProfile;

  const identity = useMemo(
    () => resolveSpotlightDisplayName(pet, boundProfile, status),
    [pet, boundProfile, status],
  );

  const fail = useCallback((e: unknown) => {
    setError(userMessage(e, "操作未完成，请重试。"));
  }, []);

  const maxSpotlightHeight = computeSpotlightMaxHeight(
    typeof window !== "undefined" ? window.screen?.availHeight : undefined,
  );
  const rootStyle = useMemo(
    () => ({ "--spot-max-h": `${maxSpotlightHeight}px` }) as CSSProperties,
    [maxSpotlightHeight],
  );

  const syncBounds = useCallback(
    (forceWidth?: number) => {
      if (!bar.current) return;
      document.documentElement.scrollTop = 0;
      document.body.scrollTop = 0;
      const maxH = computeSpotlightMaxHeight(
        typeof window !== "undefined" ? window.screen?.availHeight : undefined,
      );
      const desiredHeight = measureSpotlightDesiredHeight(bar.current);
      const goalHeight = Math.max(SPOTLIGHT_MIN_HEIGHT, Math.min(maxH, desiredHeight));
      const targetWidth = forceWidth ?? computeSpotlightTargetWidth(wideRef.current);
      const dpr = (typeof window !== "undefined" ? window.devicePixelRatio : 1) || 1;
      const prev = lastBoundsRef.current;
      if (prev.width === targetWidth && prev.height === goalHeight && prev.dpr === dpr) {
        return;
      }
      lastBoundsRef.current = { width: targetWidth, height: goalHeight, dpr };
      if (client.resizeSpotlight) {
        void client.resizeSpotlight(targetWidth, goalHeight, dpr).catch(fail);
      } else {
        void ipc.spotlightHeight(goalHeight, dpr).catch(fail);
      }
    },
    [client, fail],
  );

  const applyHydratedSession = useCallback(
    (opened: HermesBotChatSession, requestId?: string | null) => {
      setActiveSessionId(opened.session.id);
      activeSessionRef.current = opened.session.id;
      rawHydratedMessagesRef.current = opened.messages;
      const cutoff = loadSpotlightClearCutoff(opened.session.id);
      setMessages(filterClearedSpotlightMessages(opened.messages, cutoff));
      if (opened.open_requests?.length) {
        const matched = requestId
          ? opened.open_requests.find((r) => r.request_id === requestId)
          : undefined;
        setPendingApproval(matched ?? opened.open_requests[0]);
      } else {
        setPendingApproval(null);
      }
      setStreaming(Boolean(opened.running) || opened.messages.some((m) => m.streaming));
      void ipc.hermesMarkRead(opened.session.id).catch(() => {});
    },
    [],
  );

  const openPermanentBotChat = useCallback(
    async (profileOverride?: string, requestId?: string | null, fallbackSessionId?: string | null) => {
      try {
        const targetProfile = profileOverride ?? boundProfileRef.current;
        const opened = await hydrateBotChatSession(
          client,
          targetProfile,
          fallbackSessionId ?? activeSessionRef.current,
        );
        if (opened) {
          applyHydratedSession(opened, requestId);
        }
      } catch (e) {
        fail(e);
      }
    },
    [applyHydratedSession, client, fail],
  );

  const resumeSpecificSession = useCallback(
    async (sessionId: string, requestId?: string | null) => {
      try {
        const resumed = await client.resumeSession(sessionId);
        applyHydratedSession(
          {
            session: resumed.session,
            messages: resumed.messages,
            open_requests: resumed.open_requests,
            running: Boolean(resumed.running) || resumed.messages.some((m) => m.streaming),
          },
          requestId,
        );
      } catch (e) {
        fail(e);
      }
    },
    [applyHydratedSession, client, fail],
  );

  const refreshVoiceAvailability = useCallback(
    async (fromDeviceChange = false) => {
      const [micDetected, probed] = await Promise.all([
        probeAudioInputAvailable().catch(() => false),
        client.getVoiceState ? client.getVoiceState().catch(() => null) : Promise.resolve(null),
      ]);
      setVoice((prev) => applyVoiceHotPlugState(prev, micDetected, probed, fromDeviceChange));
    },
    [client],
  );

  const closeOnly = useCallback(() => {
    micMeterRef.current?.stop();
    micMeterRef.current = null;
    void ipc.hideSpotlight().catch(fail);
  }, [fail]);

  useEffect(() => {
    syncBounds(computeSpotlightTargetWidth(wide));
  }, [wide, syncBounds]);

  useLayoutEffect(() => {
    syncBounds();
  }, [
    connected,
    messages,
    composerText,
    attachments,
    pendingApproval,
    error,
    voice.recording,
    voice.voice_mode_enabled,
    voice.partial,
    voice.error,
    voice.available,
    wide,
    syncBounds,
  ]);

  useEffect(() => {
    const root = bar.current;
    if (!root) return;
    const observe = new ResizeObserver(() => syncBounds());
    observe.observe(root);
    for (const child of Array.from(root.children)) {
      if (child instanceof HTMLElement && !child.classList.contains("spot-stream-wrap")) {
        observe.observe(child);
      }
    }
    const onToggle = () => syncBounds();
    root.addEventListener("toggle", onToggle, true);
    return () => {
      observe.disconnect();
      root.removeEventListener("toggle", onToggle, true);
    };
  }, [connected, syncBounds]);

  useEffect(() => {
    void client.setSpotlightPinned?.(pinned).catch(() => {});
  }, [client, pinned]);

  useEffect(() => {
    const urls = blobUrlsRef.current;
    return () => {
      for (const url of urls) {
        URL.revokeObjectURL(url);
      }
      urls.clear();
    };
  }, []);

  useEffect(() => {
    let alive = true;

    const refresh = async () => {
      try {
        const [nextSettings, nextStatus] = await Promise.all([
          client.getSettings ? client.getSettings() : ipc.hermesSettingsGet(),
          client.getStatus ? client.getStatus() : Promise.resolve(null),
        ]);
        if (!alive) return;
        const resolvedSettings = nextSettings ?? DEFAULT_HERMES_SETTINGS;
        setSettings(resolvedSettings);
        let effectivePet = petRef.current;
        if (nextStatus) {
          setStatus(nextStatus);
          if (nextStatus.active_pet) {
            effectivePet = toPetId(nextStatus.active_pet, petRef.current);
            setPet(effectivePet);
            petRef.current = effectivePet;
          }
        }
        setError("");
        const effectiveProfile = resolvePetBoundProfile(effectivePet, resolvedSettings, nextStatus);
        boundProfileRef.current = effectiveProfile;

        if (
          resolvedSettings.enabled &&
          (nextStatus?.connection_state === "connected" ||
            nextStatus?.connection_state === "reconnecting")
        ) {
          await refreshVoiceAvailability(false);
          if (!alive) return;
          if (initialQuery.sessionId) {
            await resumeSpecificSession(initialQuery.sessionId, initialQuery.requestId);
          } else {
            await openPermanentBotChat(
              effectiveProfile,
              initialQuery.requestId,
              activeSessionRef.current ?? nextStatus.active_session_id ?? null,
            );
          }
        }
      } catch (e) {
        if (alive) fail(e);
      }
    };

    // CRITICAL: Blur (when unpinned) & Escape hide Spotlight ONLY — NEVER cancel an active Hermes turn!
    const onBlur = () => {
      if (!shouldHideSpotlightOnBlur(pinnedRef.current)) return;
      closeOnly();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing && !e.defaultPrevented) {
        closeOnly();
      }
    };

    const stopDeviceWatch = watchAudioDeviceChanges(() => {
      if (!alive) return;
      void refreshVoiceAvailability(true);
    });

    const stopShown = ipc.onHost("spotlight", "spotlight-shown", () => {
      syncBounds();
      void ipc.hermesMarkRead(activeSessionRef.current ?? undefined).catch(() => {});
      void refreshVoiceAvailability(false);
      void refresh();
    });

    const stopFocus = ipc.onHost<ipc.FocusSessionPayload>(
      "spotlight",
      "hermes-focus-session",
      (payload) => {
        if (payload?.session_id) {
          void resumeSpecificSession(payload.session_id, payload.request_id);
        } else {
          void openPermanentBotChat(undefined, payload?.request_id ?? null);
        }
      },
    );

    const stopEmergency = ipc.onHost("spotlight", "spotlight-emergency", () => {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      voiceCaptureStartedRef.current = false;
      voiceDedupeRef.current.turnActive = false;
      setStreaming(false);
      setSpeakingMessageId(null);
      setVoice((prev) => ({
        ...prev,
        recording: false,
        speaking: false,
        voice_mode_enabled: false,
        level: 0,
        partial: "",
      }));
      setMessages((prev) => prev.map((m) => (m.streaming ? { ...m, streaming: false } : m)));
    });

    const stopPet = ipc.onHost<string>("spotlight", "pet-changed", (nextPet) => {
      if (!nextPet) return;
      const resolvedPet = toPetId(nextPet, petRef.current);
      petRef.current = resolvedPet;
      setPet(resolvedPet);
      const nextProfile = settingsRef.current?.pet_profiles[resolvedPet]?.trim() || "default";
      if (nextProfile !== boundProfileRef.current) {
        boundProfileRef.current = nextProfile;
        if (client.openBotChat) {
          void openPermanentBotChat(nextProfile);
        }
      }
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
            if (client.openBotChat && !activeSessionRef.current && !streamingRef.current) {
              void openPermanentBotChat(event.active_profile ?? boundProfileRef.current);
            }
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
                  pet_id: petRef.current,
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
                    pet_id: petRef.current,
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
                    pet_id: petRef.current,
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
        case "tool_progress":
        case "tool_complete":
          // Tool execution steps are intentionally hidden in Spotlight; approvals still surface separately.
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
          setVoice((prev) => ({ ...prev, ...event.voice }));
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

    const onResize = () => syncBounds();
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    window.addEventListener("resize", onResize);
    syncBounds();
    void refresh();

    return () => {
      alive = false;
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      stopDeviceWatch();
      stopShown();
      stopFocus();
      stopEmergency();
      stopPet();
      stopHermes?.();
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("resize", onResize);
    };
  }, [
    client,
    initialQuery.requestId,
    initialQuery.sessionId,
    closeOnly,
    fail,
    openPermanentBotChat,
    refreshVoiceAvailability,
    resumeSpecificSession,
    syncBounds,
  ]);

  async function ensureSession(): Promise<string> {
    if (activeSessionRef.current) return activeSessionRef.current;
    if (client.openBotChat) {
      const opened = await client.openBotChat(boundProfileRef.current);
      setActiveSessionId(opened.session.id);
      activeSessionRef.current = opened.session.id;
      return opened.session.id;
    }
    const created = await client.createSession({
      profile: boundProfileRef.current,
      ephemeral: false,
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

  async function handleAddFiles(files: File[]) {
    setError("");
    for (const file of files) {
      const check = validateAttachmentFile(file);
      if (!check.ok) {
        setError(check.error);
        continue;
      }
      const attId = `att-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
      const previewUrl =
        check.kind === "image" && typeof URL !== "undefined" && typeof URL.createObjectURL === "function"
          ? URL.createObjectURL(file)
          : undefined;
      if (previewUrl) blobUrlsRef.current.add(previewUrl);

      const pending: HermesAttachment = {
        id: attId,
        name: file.name || "剪贴板图片.png",
        mime: check.mime,
        size: file.size,
        previewUrl,
        kind: check.kind,
        uploading: true,
        error: null,
      };
      setAttachments((prev) => [...prev, pending]);

      if (!client.attachBytes) {
        setAttachments((prev) =>
          prev.map((a) =>
            a.id === attId ? { ...a, uploading: false, error: "当前版本暂不支持上传附件" } : a,
          ),
        );
        continue;
      }

      try {
        const contentBase64 = await fileToBase64(file);
        const sid = activeSessionRef.current ?? (await ensureSession().catch(() => undefined));
        const res = await client.attachBytes({
          sessionId: sid,
          filename: pending.name,
          mime: check.mime,
          contentBase64,
          profile: boundProfileRef.current,
        });
        if (res.attached) {
          const inlineText = !res.path && res.message?.trim() ? res.message.trim() : undefined;
          setAttachments((prev) =>
            prev.map((a) =>
              a.id === attId
                ? {
                    ...a,
                    uploading: false,
                    path: res.path,
                    inlineText,
                    mime: res.mime ?? a.mime,
                    name: res.name ?? a.name,
                    size: res.bytes ?? a.size,
                    error: null,
                  }
                : a,
            ),
          );
        } else {
          setAttachments((prev) =>
            prev.map((a) =>
              a.id === attId
                ? {
                    ...a,
                    uploading: false,
                    error: userMessage(res.message, "附件上传失败"),
                  }
                : a,
            ),
          );
        }
      } catch (e) {
        setAttachments((prev) =>
          prev.map((a) =>
            a.id === attId ? { ...a, uploading: false, error: userMessage(e, "附件上传失败") } : a,
          ),
        );
      }
    }
  }

  function handleRemoveAttachment(id: string) {
    setAttachments((prev) => {
      const target = prev.find((a) => a.id === id);
      if (target?.previewUrl?.startsWith("blob:")) {
        URL.revokeObjectURL(target.previewUrl);
        blobUrlsRef.current.delete(target.previewUrl);
      }
      return prev.filter((a) => a.id !== id);
    });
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
    const readyAttachments = options?.isRegenerate
      ? []
      : attachments.filter((a) => !a.uploading && !a.error);
    const wireAttachments = readyAttachments
      .filter((a): a is HermesAttachment & { path: string } => Boolean(a.path))
      .map((a) => ({ path: a.path, mime: a.mime }));

    if (!trimmed && readyAttachments.length === 0) return;

    let optimisticUserId: string | null = null;
    try {
      const sid = await ensureSession();

      // Dispatch direct /slash commands through Hermes execSlash when supported.
      if (
        !options?.isRegenerate &&
        readyAttachments.length === 0 &&
        isDirectSlashCommand(trimmed) &&
        client.execSlash
      ) {
        const result = await client.execSlash(trimmed, sid, boundProfileRef.current);
        if (result.handled) {
          setComposerText("");
          const outputText = result.output.trim();
          const errText = result.error ? userMessage(result.error, "命令执行失败。") : "";
          setMessages((prev) => [
            ...prev,
            {
              id: `u-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
              role: "user",
              content: trimmed,
              created_at: Date.now(),
            },
            {
              id: `sys-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
              role: "system",
              content: outputText || errText || "命令已执行。",
              created_at: Date.now(),
            },
          ]);
          if (errText) setError(errText);
          return;
        }
      }

      if (!options?.isRegenerate) {
        optimisticUserId = `u-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`;
        const createdId = optimisticUserId;
        setMessages((prev) => [
          ...prev,
          {
            id: createdId,
            role: "user",
            content: trimmed,
            attachments:
              readyAttachments.length > 0
                ? readyAttachments.map((a) => ({
                    id: a.id,
                    name: a.name,
                    mime: a.mime,
                    kind: a.kind,
                    previewUrl: a.previewUrl,
                  }))
                : undefined,
            created_at: Date.now(),
          },
        ]);
        setComposerText("");
        if (readyAttachments.length > 0) {
          setAttachments((prev) => prev.filter((a) => !readyAttachments.some((r) => r.id === a.id)));
        }
      }
      setStreaming(true);
      const wireText = options?.isRegenerate
        ? trimmed
        : buildPromptTextWithAttachments(trimmed, readyAttachments);
      await client.submitPrompt({
        sessionId: sid,
        text: wireText,
        profile: boundProfileRef.current,
        regenerateFromRowId: options?.regenerateFromRowId,
        attachments: wireAttachments.length > 0 ? wireAttachments : undefined,
      });
    } catch (e) {
      setStreaming(false);
      if (options?.restoreMessagesOnError) {
        setMessages(options.restoreMessagesOnError);
      } else if (!options?.isRegenerate && optimisticUserId) {
        const failedId = optimisticUserId;
        setMessages((prev) => prev.filter((m) => m.id !== failedId));
        setComposerText((cur) => (cur ? cur : trimmed));
        if (readyAttachments.length > 0) {
          setAttachments((prev) => [...readyAttachments, ...prev]);
        }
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

  const handleCompleteSlash = useCallback(
    async (text: string): Promise<HermesSlashCompletion[]> => {
      if (!client.completeSlash) return [];
      try {
        return await client.completeSlash(
          text,
          activeSessionRef.current ?? undefined,
          boundProfileRef.current,
        );
      } catch {
        return [];
      }
    },
    [client],
  );

  async function handleVoiceStart() {
    if (!client.startVoiceRecord) return;
    setError("");
    const turnId = voiceDedupeRef.current.turnId + 1;
    voiceCaptureStartedRef.current = false;
    voiceDedupeRef.current = {
      turnId,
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
      if (voiceDedupeRef.current.turnActive && voiceDedupeRef.current.turnId === turnId) {
        micMeterRef.current = handle;
      } else {
        handle?.stop();
      }
    });
    try {
      const sid = activeSessionRef.current ?? (await ensureSession().catch(() => undefined));
      if (!voiceDedupeRef.current.turnActive || voiceDedupeRef.current.turnId !== turnId) {
        micMeterRef.current?.stop();
        micMeterRef.current = null;
        return;
      }
      voiceCaptureStartedRef.current = true;
      await client.startVoiceRecord(sid);
    } catch (e) {
      micMeterRef.current?.stop();
      micMeterRef.current = null;
      voiceCaptureStartedRef.current = false;
      if (voiceDedupeRef.current.turnId === turnId) {
        voiceDedupeRef.current.turnActive = false;
      }
      // Never permanently lock the mic button; user can retry anytime or plug in a headset.
      setVoice((prev) => ({
        ...prev,
        recording: false,
        available: false,
        error: userMessage(e, "麦克风暂时不可用"),
      }));
    }
  }

  async function handleVoiceStop(cancel = false) {
    if (!client.stopVoiceRecord) return;
    micMeterRef.current?.stop();
    micMeterRef.current = null;
    const wasTurnActive = voiceDedupeRef.current.turnActive;
    const wasCapturing = voiceCaptureStartedRef.current;
    voiceCaptureStartedRef.current = false;
    if (!wasTurnActive) return;
    const stopTurnId = voiceDedupeRef.current.turnId;
    setVoice((prev) => ({ ...prev, recording: false, partial: "", level: 0 }));
    if (!shouldDispatchVoiceStop(wasTurnActive, wasCapturing)) {
      voiceDedupeRef.current.turnActive = false;
      return;
    }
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

  async function handleToggleVoiceMode() {
    if (voiceModeBusyRef.current) return;
    setError("");
    const nextEnabled = !voice.voice_mode_enabled;
    if (!client.toggleVoiceMode) {
      setVoice((prev) => ({
        ...prev,
        error: "当前版本暂不支持连续语音聊天",
      }));
      return;
    }
    voiceModeBusyRef.current = true;
    try {
      const sid = activeSessionRef.current ?? (await ensureSession().catch(() => undefined));
      const nextState = await client.toggleVoiceMode(
        nextEnabled,
        sid,
        boundProfileRef.current,
      );
      setVoice((prev) => ({
        ...prev,
        ...nextState,
        voice_mode_enabled: nextState.voice_mode_enabled ?? nextEnabled,
      }));
    } catch (e) {
      setVoice((prev) => ({
        ...prev,
        error: userMessage(e, "语音聊天切换失败"),
      }));
    } finally {
      voiceModeBusyRef.current = false;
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

  const handleDragStart = useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      if (!shouldStartSpotlightDrag(e.target, e.button)) return;
      e.preventDefault();
      void (client.dragSpotlight ? client.dragSpotlight() : ipc.dragSpotlight()).catch(() => {});
    },
    [client],
  );

  function handleClearHistory() {
    if (streamingRef.current) return;
    const sid = activeSessionRef.current;
    if (sid) {
      const existing = loadSpotlightClearCutoff(sid);
      const next = buildSpotlightClearCutoff(existing, rawHydratedMessagesRef.current, messages);
      saveSpotlightClearCutoff(sid, next);
    }
    setMessages([]);
    setError("");
    setSpeakingMessageId(null);
  }

  function handleRootDragEnter(e: DragEvent<HTMLDivElement>) {
    if (e.dataTransfer?.types && !Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    rootDragDepthRef.current += 1;
    setRootDragging(true);
  }

  function handleRootDragOver(e: DragEvent<HTMLDivElement>) {
    if (e.dataTransfer?.types && !Array.from(e.dataTransfer.types).includes("Files")) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
  }

  function handleRootDragLeave(e: DragEvent<HTMLDivElement>) {
    e.preventDefault();
    rootDragDepthRef.current = Math.max(0, rootDragDepthRef.current - 1);
    if (rootDragDepthRef.current === 0) setRootDragging(false);
  }

  function handleRootDrop(e: DragEvent<HTMLDivElement>) {
    e.preventDefault();
    rootDragDepthRef.current = 0;
    setRootDragging(false);
    const dropped = Array.from(e.dataTransfer?.files ?? []);
    if (dropped.length > 0) {
      void handleAddFiles(dropped);
    }
  }

  if (!connected) {
    return (
      <div className="spotlight" style={rootStyle} ref={bar}>
        <section
          className="spot-bar spot-guide"
          data-drag-handle="true"
          onPointerDown={handleDragStart}
        >
          <PetCrestIcon pet={pet} />
          <div className="spot-guide-copy">
            <strong>{enabled ? "智能体引擎未连接" : "尚未开启智能体"}</strong>
            <p className="notice">
              {enabled
                ? "已开启智能体能力，请前往「智能体」页面检查本机 Hermes 网关连接状态。"
                : "开启并接入本机 Hermes 引擎后即可与宝可梦对话；未开启时桌宠与智能提醒仍可独立运行。"}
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
              打开智能体设置
            </button>
            <button type="button" onClick={() => closeOnly()}>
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

  const statusDot =
    status?.connection_state === "reconnecting"
      ? { tone: "warn", label: "正在重连 Hermes…" }
      : voice.voice_mode_enabled
        ? { tone: "live", label: "语音聊天已开启" }
        : null;

  return (
    <div
      className="spotlight spotlight-connected"
      style={rootStyle}
      data-pet={pet}
      data-wide={wide ? "true" : undefined}
      data-pinned={pinned ? "true" : undefined}
      data-dragging={rootDragging ? "true" : undefined}
      ref={bar}
      onDragEnter={handleRootDragEnter}
      onDragOver={handleRootDragOver}
      onDragLeave={handleRootDragLeave}
      onDrop={handleRootDrop}
    >
      <header
        className="spot-head"
        data-drag-handle="true"
        onPointerDown={handleDragStart}
      >
        <div className="spot-identity">
          <PetAvatar pet={pet} size={24} />
          <strong className="spot-name">{identity.primary}</strong>
          {identity.secondary && (
            <span className="spot-agent-sub" title={identity.secondary}>
              · {identity.secondary}
            </span>
          )}
          {statusDot && (
            <span
              className="spot-status-dot"
              data-tone={statusDot.tone}
              title={statusDot.label}
              aria-label={statusDot.label}
            />
          )}
        </div>
        <div className="spot-head-tools">
          <button
            type="button"
            className="spot-tool-btn"
            aria-label="清空当前聊天记录"
            title={
              streaming
                ? "回复生成中，请先停止生成"
                : "清空当前窗口记录（保留 Hermes 侧历史与记忆）"
            }
            disabled={streaming || (messages.length === 0 && !error)}
            onClick={() => handleClearHistory()}
          >
            <ClearIcon />
            <span>清空</span>
          </button>
          <button
            type="button"
            className="spot-tool-btn"
            aria-pressed={wide}
            aria-label={wide ? "切换为紧凑宽度" : "加宽对话窗口"}
            title={wide ? "恢复 640px 紧凑宽度" : "加宽至 860px"}
            onClick={() => setWide((v) => !v)}
          >
            <WidthToggleIcon wide={wide} />
            <span>{wide ? "紧凑" : "加宽"}</span>
          </button>
          <button
            type="button"
            className="spot-tool-btn"
            aria-pressed={pinned}
            aria-label={pinned ? "取消固定窗口" : "固定窗口"}
            title={
              pinned
                ? "已固定：切换其他窗口时不会收起（按 Esc 或点收起关闭）"
                : "固定窗口：方便与编辑器对照查看"
            }
            onClick={() => setPinned((v) => !v)}
          >
            <PinIcon pinned={pinned} />
            <span>固定</span>
          </button>
          <button
            type="button"
            className="spot-tool-btn"
            aria-label="收起快捷对话"
            onClick={() => closeOnly()}
          >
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
            showTools={false}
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
        onToggleVoiceMode={() => void handleToggleVoiceMode()}
        onStopSpeaking={() => void handleStopSpeaking()}
        onCompleteSlash={client.completeSlash ? handleCompleteSlash : undefined}
        initialSlashCompletions={initialSlashCompletions}
        attachments={attachments}
        onAddFiles={(files) => void handleAddFiles(files)}
        onRemoveAttachment={handleRemoveAttachment}
      />
    </div>
  );
}
