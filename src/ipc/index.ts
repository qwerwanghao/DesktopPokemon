import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GlbPack } from "../engine3d/packManifest";
import type { Skill } from "../engine3d/skills";
import type { PetId, PetPackManifest } from "../engine3d/types";
import {
  DEFAULT_HERMES_SETTINGS,
  type ChatMessage,
  type CreateHermesProfileInput,
  type HermesAttachBytesInput,
  type HermesAttachBytesResult,
  type HermesBotChatSession,
  type HermesClientApi,
  type HermesEvent,
  type HermesLocalTtsStatus,
  type HermesMemoryResetTarget,
  type HermesPersonaMemory,
  type HermesProfile,
  type HermesSessionSummary,
  type HermesSlashCompletion,
  type HermesSlashExecResult,
  type HermesStatus,
  type HermesVoiceSpeakResult,
  type HermesVoiceState,
  type HermesVoiceTranscribeResult,
  type HermesVoiceWarmResult,
} from "../windows/shared/hermesTypes";

export interface AppInfo {
  name: string;
  version: string;
  config_version: number;
  allow_paid_fallback: boolean;
  crates: string[];
}

export interface Monitor {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
  work_area_x: number;
  work_area_y: number;
  work_area_width: number;
  work_area_height: number;
  dpi_scale: number;
  is_primary: boolean;
}

export interface Signals {
  idle_ms: number | null;
  session_locked: boolean | null;
  display_off: boolean | null;
  suspended: boolean | null;
  audio_active: boolean | null;
  fullscreen_or_presentation: boolean | null;
  sampled_at_ms: number;
}

export interface Telemetry {
  fps: number;
  draw_calls: number;
  hit_test_state: "mesh" | "background";
  ignore_cursor_events: boolean;
  webgl_context_losses: number;
  error: string | null;
}

export type WindowAction =
  | "open_stage"
  | "hide_stage"
  | "show_stage"
  | "snap_stage"
  | "recover_stage"
  | "close_stage"
  | "vfx"
  | "rest_mask"
  | "close_overlay";
export type Probe = "spike_test_dpapi" | "spike_test_uipi" | "spike_spawn_job_probe" | "spike_kill_job_probe";
export type Status = { stage: boolean; hidden: boolean; overlay: boolean; telemetry: Telemetry | null };
export type Platform = "win32" | "linux_mock";

// Null means preview for native queries. Never translate a rejected command into success.
async function call<T>(name: string, args?: Record<string, unknown>): Promise<T | null> {
  return isTauri() ? invoke<T>(name, args) : null;
}
export interface PackInventory {
  available: PetPackManifest[];
  rejected: { pack_id: string; reason: string }[];
}
function packFailure(error: unknown): never {
  if (error && typeof error === "object" && "detail" in error) throw Error(String(error.detail));
  throw error;
}
export const petPacksList = () => call<PackInventory>("pet_packs_list").catch(packFailure);
export async function petPackLoadGlb(packId: string): Promise<GlbPack> {
  const payload = await call<ArrayBuffer>("pet_pack_load_glb", { packId }).catch(packFailure);
  if (!payload) throw Error("本地包仅桌面版可用");
  const end = 4 + new DataView(payload).getUint32(0, true);
  const manifest = JSON.parse(new TextDecoder().decode(payload.slice(4, end))) as PetPackManifest;
  if (manifest.pack_id !== packId) throw Error("包标识不匹配");
  return { manifest, bytes: payload.slice(end) };
}
export const getAppInfo = () => call<AppInfo>("app_info");
export const platformKind = () => call<Platform>("platform_kind");
export const samplePresence = () => call<Signals>("spike_sample_presence");
export const listMonitors = () => call<Monitor[]>("spike_list_monitors");
export const status = () => call<Status>("spike_status");
export const probe = (name: Probe) => call<unknown>(name);
export const changeWindow = (action: WindowAction, monitor = "") =>
  call<void>("spike_window", { action, monitor });
export const petPointer = () => call<[number, number]>("pet_pointer");
export const ignoreCursor = (ignore: boolean) => call<boolean>("set_pet_ignore_cursor_events", { ignore });
export const stagePreferences = () => call<StageSettings>("stage_preferences");
export const zoomPet = (scalePercent: number) => call<StageSettings>("zoom_pet", { scalePercent });
export const dragPet = () => call<void>("drag_pet");
export const report = (sample: Telemetry) => call<void>("spike_telemetry", { sample });

// [V1-Must] Trusted-window reminder & director commands. Rule edits cannot carry tool calls or permissions.
export type Preset = "gentle" | "standard" | "strict" | "self_discipline" | "dnd" | "custom";
export type ReminderKind = "drink_water" | "stand_up" | "look_away";
export type RuleKind = ReminderKind | "custom_schedule" | "custom_condition";
export interface TimeWindow {
  start_minute: number;
  end_minute: number;
}
export interface WorkSchedule {
  days: number[];
  windows: TimeWindow[];
}
export type PausePreset = "minutes_30" | "hours_2" | "rest_of_today";
export interface Rule {
  id: string;
  title: string;
  rule_type: RuleKind;
  schedule_json: {
    minutes?: number;
    interval_ms?: number;
    condition?: "active_minutes" | null;
    repeat?: boolean;
    work_schedule?: WorkSchedule | null;
    snooze_until_ms?: number | null;
  };
  enabled: boolean;
}
export type RuleEdit =
  | { operation: "create"; rule_type: ReminderKind; minutes: number; work_schedule?: WorkSchedule }
  | {
      operation: "update";
      id: string;
      minutes: number;
      title?: string;
      work_schedule?: WorkSchedule;
      clear_work_schedule?: boolean;
    }
  | {
      operation: "custom";
      id?: string;
      title: string;
      minutes: number;
      condition: boolean;
      repeat: boolean;
      work_schedule?: WorkSchedule;
      clear_work_schedule?: boolean;
    }
  | { operation: "toggle"; id: string; enabled: boolean };
export interface ActiveReminderItem {
  run_id: string;
  rule_id: string;
  title: string;
  rule_type: RuleKind;
  verification_class:
    | "system_inferred"
    | "countdown_completed"
    | "user_confirmed"
    | "unverifiable"
    | "skipped"
    | null;
  interval_minutes?: number | null;
  settled?: boolean;
}
export interface ActiveReminder {
  run_id: string;
  rule_id: string;
  title: string;
  rule_type: RuleKind;
  rung: number;
  verification_class:
    | "system_inferred"
    | "countdown_completed"
    | "user_confirmed"
    | "unverifiable"
    | "skipped"
    | null;
  started_at_ms: number;
  interval_minutes?: number | null;
  rest_started?: boolean;
  items?: ActiveReminderItem[];
}
export type RuleScheduleState =
  | "scheduled"
  | "snoozed"
  | "outside_schedule"
  | "paused"
  | "active_now"
  | "disabled";
export interface RuleScheduleSummary {
  rule_id: string;
  rule_type: RuleKind;
  title: string;
  enabled: boolean;
  interval_minutes: number | null;
  credited_ms: number;
  interval_ms: number | null;
  next_due_ms: number | null;
  remaining_ms: number | null;
  state: RuleScheduleState;
  work_schedule: WorkSchedule | null;
  snooze_until_ms: number | null;
  triggered_today: number;
  confirmed_today: number;
  inferred_today: number;
  countdown_today: number;
  skipped_today: number;
}
export type Emotion =
  "happy" | "content" | "playful" | "mischievous" | "sleepy" | "bored" | "concerned" | "annoyed" | "proud";
export interface DirectorSnapshot {
  pet_id: PetId;
  mode: Preset;
  lock_opt_in: boolean;
  presence: "Present" | "LikelyPresent" | "LikelyAway" | "Away" | "Locked" | "Suspended" | "Unknown";
  confidence: number;
  sitting_ms: number;
  pause_refresh?: boolean;
  manual_hidden: boolean;
  auto_hidden_for_dnd: boolean;
  paused_until_ms?: number | null;
  reminders?: RuleScheduleSummary[];
  active: ActiveReminder | null;
  behavior: { primary_emotion: Emotion; energy: number; bond_score: number };
  hotkey: { registered: boolean; error: string | null };
  recovery: { restored: number; interrupted: number; manual_review: number; reverify: number };
  error: string | null;
}
export interface StageUpdate {
  mode?: Preset;
  skill?: Skill;
  pet_id: PetId;
  active: ActiveReminder | null;
  directive: {
    animation_state: string;
    expression: Emotion;
    target_fps_tier: "paused_zero" | "low_sleep" | "idle" | "interactive";
    bubble_text: string | null;
  };
  actions: (
    | { kind: "bubble"; data: string }
    | {
        kind:
          | "click_through_vfx"
          | "clear_intervention"
          | "quiet_badge"
          | "toast"
          | "rest_overlay"
          | "window_minimized"
          | "volume_adjusted"
          | "media_pause_requested"
          | "lock_requested"
          | "cheat_caught"
          | "verification"
          | "failed"
          | "denied";
      }
  )[];
}
export const directorSnapshot = () => call<DirectorSnapshot>("director_snapshot");
export const setMode = (mode: Preset) => call<void>("director_set_mode", { mode });
export const setLockOptIn = (enabled: boolean) => call<void>("director_set_lock_opt_in", { enabled });
export const confirmReminder = (runId: string) => call<void>("director_confirm_reminder", { runId });
export const skipReminder = (runId: string) => call<void>("director_skip_reminder", { runId });
export const skipBatch = (runId: string) => call<void>("director_skip_batch", { runId });
export const snoozeReminder = (runId: string, minutes: number, all = false) =>
  call<void>("director_snooze_reminder", { runId, minutes, all });
export const startRest = (runId: string) => call<void>("director_start_rest", { runId });
export const pauseReminders = (preset: PausePreset) =>
  call<{ paused_until_ms: number }>("director_pause_reminders", { preset });
export const resumeReminders = () => call<void>("director_resume_reminders");
export const overlayReady = (runId: string) => call<void>("director_overlay_ready", { runId });
export const emergencyRecover = () =>
  call<{ elapsed_ms: number; restored: number }>("director_emergency_recover");
export const behaviorEvent = (event: "pet_head" | "drag_start" | { switch_pet: PetId }) =>
  call<void>("director_behavior_event", { event });
export const listRules = () => call<Rule[]>("director_list_rules");
export const saveRule = (edit: RuleEdit) => call<void>("director_save_rule", { edit });
export const deleteRule = (id: string) => call<void>("director_delete_rule", { id });

export type HostWindowTarget = "main" | "pet-stage" | "spotlight";

export type StageHermesBubble =
  | { kind: "reply_ready"; preview: string; session_id: string }
  | { kind: "approval_needed"; summary: string; request_id: string; session_id: string }
  | { kind: "clear" };

export interface FocusSessionPayload {
  session_id?: string | null;
  request_id?: string | null;
}

export function onHost<T>(
  target: HostWindowTarget,
  name: string,
  callback: (value: T) => void,
) {
  if (!isTauri()) {
    if (typeof window === "undefined") return () => {};
    const handler = (event: Event) => callback((event as CustomEvent<T>).detail);
    window.addEventListener(name, handler);
    return () => window.removeEventListener(name, handler);
  }
  let disposed = false;
  const pending = listen<T>(
    name,
    ({ payload }) => {
      if (!disposed) callback(payload);
    },
    { target },
  ).catch(console.error);
  return () => {
    disposed = true;
    void pending.then((unlisten) => unlisten?.()).catch(console.error);
  };
}

// [V1-Must] v0.5.0 streamlined workspace & Hermes settings gate.
export type VerificationClass = NonNullable<ActiveReminder["verification_class"]> | "not_applicable";
export type RunStatus =
  | "running"
  | "awaiting_permission"
  | "verifying"
  | "completed"
  | "completed_with_fallback"
  | "failed"
  | "cancelled"
  | "interrupted";
export type Risk = "L0" | "L1" | "L1_OPT_IN" | "L2";

export interface HermesSettings {
  enabled: boolean;
  pet_profiles: Record<string, string>;
  voice_auto_send: boolean;
  voice_auto_tts: boolean;
  voice_remote_disclosed: boolean;
  mcp_bridge_enabled: boolean;
}

export const defaultHermesSettings: HermesSettings = {
  enabled: false,
  pet_profiles: {},
  voice_auto_send: false,
  voice_auto_tts: false,
  voice_remote_disclosed: false,
  mcp_bridge_enabled: false,
};

export interface Policy {
  mode: Preset;
  max_rung: "R0" | "R1" | "R2" | "R3" | "R4";
  volume_dim_percent: number;
  grace_seconds: number;
  allow_media_pause: boolean;
  allow_minimize: boolean;
  allow_overlay: boolean;
  allow_lock_screen: boolean;
}
export interface ShortcutSettings {
  spotlight: string;
}
export interface StageSettings {
  auto_hide_on_fullscreen: boolean;
  scale_percent: number;
  opacity_percent: number;
  snap_to_edges: boolean;
  lock_position: boolean;
  click_through: boolean;
}
export const defaultStage: StageSettings = {
  auto_hide_on_fullscreen: true,
  scale_percent: 100,
  opacity_percent: 100,
  snap_to_edges: true,
  lock_position: false,
  click_through: false,
};
export interface UpdateStatus {
  installed_notes?: string | null;
  last_attempt_ms: number | null;
  target_version: string | null;
  notes: string | null;
  failed: boolean;
  notify: boolean;
  skipped: boolean;
  later_until_ms: number | null;
}
export interface UpdateProgress {
  step: "check" | "download" | "verify" | "backup" | "install";
  version: string;
  received: number;
  total: number | null;
}
export interface UpdateSettings {
  auto_check: boolean;
}
export interface PendingUpdateStatus {
  from_version: string;
  to_version: string;
  failed_starts: number;
  rollback_recommended: boolean;
  created_at_ms: number;
}
export interface UpdateCheckResult {
  current_version: string;
  available: boolean;
  target_version: string | null;
  notes: string | null;
  pub_date: string | null;
}
export type RetentionDays = 30 | 90 | 180 | 365;
export interface WorkspaceSettings {
  config_version: number;
  config_warning: boolean;
  config_warning_detail?: string | null;
  policy: Policy;
  hermes: HermesSettings;
  lock_screen_opt_in: boolean;
  hotkeys: { emergency: boolean; spotlight: boolean };
  retention: [RetentionDays, RetentionDays, RetentionDays];
  updates: UpdateSettings;
  update_status?: UpdateStatus;
  shortcuts: ShortcutSettings;
  stage: StageSettings;
  autostart: boolean;
  pending_update?: PendingUpdateStatus | null;
}
interface HistoryEntry {
  id: string;
  verification_class: VerificationClass | null;
  started_at_ms: number;
  finished_at_ms: number | null;
  error_code: string | null;
}
export interface Timeline {
  task_runs: (HistoryEntry & {
    task_id: string;
    status: RunStatus;
    verification_detail: string | null;
    plan_json: unknown;
  })[];
  tool_calls: (HistoryEntry & {
    task_run_id: string;
    tool_id: string;
    risk_level: Risk;
    status: string;
    permission_decision: string;
    args_redacted_json: unknown;
    verified: boolean;
    verification_note: string | null;
    output_summary_json: unknown;
  })[];
}
export interface AuditEvent {
  id: string;
  category: string;
  severity: string;
  actor: string;
  summary_redacted: string;
  metadata_json: unknown;
  created_at_ms: number;
}

const admin = <T = void>(op: string, args: Record<string, unknown> = {}) =>
  call<T>("workspace_admin", { command: { op, ...args } }).catch(packFailure);
export const workspaceSettings = () => admin<WorkspaceSettings>("settings");
export const timeline = (verification_class?: VerificationClass) =>
  admin<Timeline>("timeline", { verification_class });
export const auditEvents = (category?: string) => admin<AuditEvent[]>("audit", { category });
export const savePolicy = (policy: Policy) => admin("save_policy", { policy });
export const saveHermes = (hermes: HermesSettings) =>
  admin<HermesSettings>("save_hermes", { hermes });
export const hermesSettingsGet = () => call<HermesSettings>("hermes_settings_get").catch(packFailure);
export const hermesSettingsSave = (settings: HermesSettings) =>
  call<HermesSettings>("hermes_settings_save", { settings }).catch(packFailure);
export type DashboardTabId = "companion" | "reminders" | "hermes" | "settings";
export const openDashboardTab = (tab: DashboardTabId) =>
  call<void>("open_dashboard_tab", { tab }).catch(packFailure);
export const saveRetention = (days: WorkspaceSettings["retention"]) => admin("save_retention", { days });
export const prune = () =>
  admin<{ messages: number; presence_sessions: number; tool_calls: number }>("prune");
export const exportCoreData = () => admin<string>("export_core_data");
export const backupDatabase = () => admin<string>("backup");
export const listBackups = () => admin<string[]>("backups");
export const exportDiagnostics = () => admin<string>("diagnostics");
export const saveUpdates = (updates: UpdateSettings) => admin("save_updates", { updates });
export const saveStage = (stage: Partial<StageSettings>) => admin<StageSettings>("save_stage", { stage });
export const setUpdateReminder = (version: string, action: "later" | "skip" | "resume") =>
  admin("set_update_reminder", { version, action });
export const setSpotlightHotkey = (hotkey: string) =>
  call<{ spotlight: string; registered: boolean }>("set_spotlight_hotkey", { hotkey }).catch(packFailure);
export const setAutostart = (enabled: boolean) =>
  admin<{ autostart: boolean }>("set_autostart", { enabled });
export const dismissRollback = () => admin<{ cleared: boolean }>("dismiss_rollback");
export const rollbackUpdate = () =>
  call<void>("workspace_maintenance", { command: { op: "rollback_update" } }).catch(packFailure);
export const confirmStartupHealthy = () => call<boolean>("confirm_startup_healthy").catch(packFailure);
export const checkForUpdate = () => call<UpdateCheckResult>("check_for_update").catch(packFailure);
export const installUpdate = (targetVersion: string) =>
  call<string>("install_update", { targetVersion }).catch(packFailure);
export async function exportDiagnosticZip(): Promise<{ filename: string; bytes: Uint8Array } | null> {
  const payload = await call<ArrayBuffer>("export_diagnostic_zip").catch(packFailure);
  if (!payload) return null;
  const view = new DataView(payload);
  const nameLen = view.getUint32(0, true);
  const nameEnd = 4 + nameLen;
  if (nameEnd > payload.byteLength) throw Error("诊断包响应格式无效");
  const filename = new TextDecoder().decode(payload.slice(4, nameEnd));
  return { filename, bytes: new Uint8Array(payload.slice(nameEnd)) };
}
export const restoreDatabase = (name: string) =>
  call<void>("workspace_maintenance", { command: { op: "restore", name } }).catch(packFailure);
export const factoryWipe = (confirmation: string, delete_pets: boolean, delete_skills: boolean) =>
  call<void>("workspace_maintenance", {
    command: { op: "factory_wipe", confirmation, delete_pets, delete_skills },
  }).catch(packFailure);
export const openSpotlight = (sessionId?: string, requestId?: string) => {
  const args: Record<string, unknown> = {};
  if (sessionId) args.sessionId = sessionId;
  if (requestId) args.requestId = requestId;
  return (Object.keys(args).length > 0
    ? call<void>("open_spotlight", args)
    : call<void>("open_spotlight")
  ).catch(packFailure);
};
export const hermesMarkRead = (sessionId?: string) =>
  call<void>("hermes_mark_read", sessionId ? { sessionId } : {}).catch(packFailure);
export const hermesProfileConfigure = (params: Record<string, unknown>) =>
  call<unknown>("hermes_profile_configure", { params }).catch(packFailure);
export const hermesSessionHistory = (sessionId: string, profile?: string) =>
  call<ChatMessage[]>("hermes_session_history", { sessionId, profile }).catch(packFailure);
export const hideSpotlight = () => call<void>("hide_spotlight").catch(packFailure);
export const spotlightHeight = (height: number, dpr?: number, width?: number) => {
  const rounded = Math.ceil(height);
  const args: Record<string, unknown> = { height: rounded };
  if (typeof dpr === "number" && Number.isFinite(dpr) && dpr > 0) {
    args.dpr = dpr;
  }
  if (typeof width === "number" && Number.isFinite(width) && width > 0) {
    args.width = Math.ceil(width);
  }
  return call<void>("spotlight_height", args).catch(packFailure);
};
export const spotlightSetPinned = (pinned: boolean) =>
  call<boolean>("spotlight_set_pinned", { pinned }).catch(packFailure);
export const spotlightSetBlurSuppressed = (suppressed: boolean) =>
  call<boolean>("spotlight_set_blur_suppressed", { suppressed }).catch(packFailure);
export const dragSpotlight = () => call<void>("drag_spotlight").catch(packFailure);

const PREVIEW_HERMES_STATUS: HermesStatus = {
  enabled: false,
  installed: false,
  version: null,
  gateway_state: "unknown",
  connection_state: "disconnected",
  active_profile: null,
  active_profile_display_name: null,
  error: null,
  mcp_bridge_running: false,
};

const PREVIEW_HERMES_VOICE: HermesVoiceState = {
  available: false,
  recording: false,
  speaking: false,
  level: 0,
  partial: "",
  remote: false,
  provider_label: null,
  fee_notice: null,
  error: null,
  stt_language: null,
  stt_enabled: null,
  stt_provider: null,
  stt_local_model: null,
  stt_idle_unload_seconds: null,
  tts_provider: null,
  tts_voice: null,
  voice_mode_enabled: false,
  details: null,
};

const PREVIEW_LOCAL_TTS_STATUS: HermesLocalTtsStatus = {
  installed: false,
  running: false,
  ready: false,
  autostart: false,
  autostart_supported: false,
  model: null,
  device: null,
  voices: [],
  vram_allocated_mb: null,
  error: null,
};

function requireNative<T>(result: T | null): T {
  if (result === null) throw Error("未连接桌面服务");
  return result;
}

export function createHermesApi(target: "main" | "spotlight" = "main"): HermesClientApi {
  return {
    async getStatus() {
      return (await call<HermesStatus>("hermes_status").catch(packFailure)) ?? { ...PREVIEW_HERMES_STATUS };
    },
    async probe() {
      return (await call<HermesStatus>("hermes_probe").catch(packFailure)) ?? { ...PREVIEW_HERMES_STATUS };
    },
    async getSettings() {
      return (
        (await call<HermesSettings>("hermes_settings_get").catch(packFailure)) ?? {
          ...DEFAULT_HERMES_SETTINGS,
          pet_profiles: {},
        }
      );
    },
    async saveSettings(settings) {
      return (
        (await call<HermesSettings>("hermes_settings_save", { settings }).catch(packFailure)) ?? settings
      );
    },
    async connect(profile) {
      return (
        (await call<HermesStatus>("hermes_connect", profile ? { profile } : {}).catch(packFailure)) ?? {
          ...PREVIEW_HERMES_STATUS,
        }
      );
    },
    async disconnect() {
      return (
        (await call<HermesStatus>("hermes_disconnect").catch(packFailure)) ?? { ...PREVIEW_HERMES_STATUS }
      );
    },
    async listProfiles() {
      return (await call<HermesProfile[]>("hermes_profiles_list").catch(packFailure)) ?? [];
    },
    async createProfile(input: CreateHermesProfileInput) {
      return requireNative(await call<HermesProfile>("hermes_profile_create", { input }).catch(packFailure));
    },
    async getPersonaMemory(profile) {
      return (
        (await call<HermesPersonaMemory>("hermes_persona_get", { profile }).catch(packFailure)) ?? {
          profile,
          soul_markdown: "",
          memory_markdown: "",
          user_markdown: "",
          memory_provider: null,
        }
      );
    },
    async saveSoulMarkdown(profile, soulMarkdown) {
      return requireNative(
        await call<HermesPersonaMemory>("hermes_soul_save", { profile, soulMarkdown }).catch(packFailure),
      );
    },
    async resetProfileMemory(profile, targetStore: HermesMemoryResetTarget = "memory") {
      return requireNative(
        await call<HermesPersonaMemory>("hermes_memory_reset", {
          profile,
          target: targetStore,
        }).catch(packFailure),
      );
    },
    async listSessions(profile) {
      return (
        (await call<HermesSessionSummary[]>("hermes_sessions_list", profile ? { profile } : {}).catch(
          packFailure,
        )) ?? []
      );
    },
    async createSession(options) {
      return requireNative(
        await call<HermesSessionSummary>("hermes_session_create", {
          profile: options?.profile,
          ephemeral: options?.ephemeral,
        }).catch(packFailure),
      );
    },
    async resumeSession(sessionId) {
      return requireNative(
        await call<HermesBotChatSession>("hermes_session_resume", { sessionId }).catch(packFailure),
      );
    },
    async openBotChat(profile) {
      return requireNative(
        await call<HermesBotChatSession>(
          "hermes_bot_chat_open",
          profile ? { profile } : {},
        ).catch(packFailure),
      );
    },
    async renameSession(sessionId, title) {
      return requireNative(
        await call<HermesSessionSummary>("hermes_session_rename", { sessionId, title }).catch(packFailure),
      );
    },
    async deleteSession(sessionId) {
      await call<void>("hermes_session_delete", { sessionId }).catch(packFailure);
    },
    async submitPrompt(input) {
      const result = await call<import("../windows/shared/hermesTypes").HermesSubmitPromptResult>(
        "hermes_prompt_submit",
        {
          sessionId: input.sessionId,
          text: input.text,
          profile: input.profile,
          regenerateFromRowId: input.regenerateFromRowId,
          voiceTurn: input.voiceTurn,
          attachments: input.attachments,
        },
      ).catch(packFailure);
      return result ?? undefined;
    },
    async completeSlash(text, sessionId, profile) {
      const result = await call<{ items?: HermesSlashCompletion[] }>("hermes_complete_slash", {
        text,
        sessionId,
        profile,
      }).catch(packFailure);
      return Array.isArray(result?.items) ? result.items : [];
    },
    async execSlash(command, sessionId, profile) {
      return requireNative(
        await call<HermesSlashExecResult>("hermes_slash_exec", {
          command,
          sessionId,
          profile,
        }).catch(packFailure),
      );
    },
    async attachBytes(input: HermesAttachBytesInput) {
      return requireNative(
        await call<HermesAttachBytesResult>("hermes_attach_bytes", {
          sessionId: input.sessionId,
          filename: input.filename,
          mime: input.mime,
          contentBase64: input.contentBase64,
          profile: input.profile,
        }).catch(packFailure),
      );
    },
    async stopGeneration(sessionId) {
      await call<unknown>("hermes_session_interrupt", { sessionId }).catch(packFailure);
    },
    async respondApproval(requestId, decision, extraValue) {
      await call<void>("hermes_approval_respond", {
        requestId,
        decision,
        extraValue,
      }).catch(packFailure);
    },
    async getVoiceState(profile) {
      return (
        (await call<HermesVoiceState>(
          "hermes_voice_disclosure",
          profile ? { profile } : {},
        ).catch(packFailure)) ?? {
          ...PREVIEW_HERMES_VOICE,
        }
      );
    },
    async setVoiceLanguage(language, profile) {
      return requireNative(
        await call<HermesVoiceState>("hermes_voice_set_language", {
          language,
          profile,
        }).catch(packFailure),
      );
    },
    async setSttConfig(patch, profile) {
      return requireNative(
        await call<HermesVoiceState>("hermes_voice_set_stt_config", {
          patch,
          profile,
        }).catch(packFailure),
      );
    },
    async getLocalTtsStatus() {
      return (
        (await call<HermesLocalTtsStatus>("hermes_local_tts_status").catch(packFailure)) ?? {
          ...PREVIEW_LOCAL_TTS_STATUS,
        }
      );
    },
    async startLocalTts() {
      return requireNative(
        await call<HermesLocalTtsStatus>("hermes_local_tts_start").catch(packFailure),
      );
    },
    async stopLocalTts() {
      return requireNative(
        await call<HermesLocalTtsStatus>("hermes_local_tts_stop").catch(packFailure),
      );
    },
    async setLocalTtsAutostart(enabled) {
      return requireNative(
        await call<HermesLocalTtsStatus>("hermes_local_tts_set_autostart", { enabled }).catch(
          packFailure,
        ),
      );
    },
    async warmVoice(profile) {
      return requireNative(
        await call<HermesVoiceWarmResult>(
          "hermes_voice_warm",
          profile ? { profile } : {},
        ).catch(packFailure),
      );
    },
    async transcribeAudio(audioBase64, mimeType, profile) {
      return requireNative(
        await call<HermesVoiceTranscribeResult>("hermes_voice_transcribe", {
          audioBase64,
          mimeType,
          profile,
        }).catch(packFailure),
      );
    },
    async speakAudio(text, profile) {
      return requireNative(
        await call<HermesVoiceSpeakResult>("hermes_voice_speak", {
          text,
          profile,
        }).catch(packFailure),
      );
    },
    async resizeSpotlight(width, height, dpr) {
      await spotlightHeight(height, dpr, width);
    },
    async setSpotlightPinned(pinned) {
      await spotlightSetPinned(pinned);
    },
    async setSpotlightBlurSuppressed(suppressed) {
      await spotlightSetBlurSuppressed(suppressed);
    },
    async dragSpotlight() {
      await dragSpotlight();
    },
    subscribe(listener: (event: HermesEvent) => void) {
      return onHost<HermesEvent>(target, "hermes-event", listener);
    },
  };
}

export const hermesApi: HermesClientApi = createHermesApi("main");
