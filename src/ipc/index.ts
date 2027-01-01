import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { GlbPack } from "../engine3d/packManifest";
import type { Skill } from "../engine3d/skills";
import type { PetId, PetPackManifest } from "../engine3d/types";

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

// [V1-Must] M7 trusted-window commands. Rule edits cannot carry tool calls or permissions.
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

export function onHost<T>(
  target: "main" | "pet-stage" | "spotlight",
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

// [V1-Must] M8-B workspace. Keep secret values out of all response types.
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
export type Billing = "api_pay_as_you_go" | "subscription_cli" | "local_free";
export type Protocol =
  | "openai_compat"
  | "anthropic"
  | "gemini"
  | "ollama"
  | "codex_cli"
  | "claude_cli"
  | "gemini_cli"
  | "cli_custom";
export interface Limits {
  daily_tokens?: number | null;
  monthly_tokens?: number | null;
  daily_usd?: number | null;
  monthly_usd?: number | null;
  rpm?: number | null;
  rph?: number | null;
}
export type Usage = Record<keyof Limits, number>;
export interface CliTemplate {
  id: string;
  protocol: "cli_custom";
  display_name: string;
  billing_source: "subscription_cli";
  binary_path: string;
  args_template: string[];
  input_mode: "stdin_text" | "stdin_json" | "arg_placeholder";
  output_mode: "stdout_text" | "json_path" | "jsonl_last_event";
  output_text_path?: string | null;
  output_usage_tokens_path?: string | null;
  timeout_ms: number;
  max_stdout_bytes: number;
  max_stderr_bytes: number;
  env_allowlist: string[];
  pure_inference_verified: boolean;
}
export interface ProviderConfig {
  id: string;
  protocol: Protocol;
  endpoint: string;
  model: string;
  custom?: CliTemplate | null;
  input_usd_per_million?: number;
  output_usd_per_million?: number;
  limits?: Limits;
}
export interface ProviderDescriptor {
  id: string;
  display_name: string;
  protocol: string;
  billing_source: Billing;
  auth_mode: "none_local" | "api_key_dpapi" | "local_cli_session";
  subscription_scope_note: string;
  tos_compliance_note: string;
  capabilities: {
    supports_streaming: boolean;
    supports_tool_calling: boolean;
    supports_json_mode: boolean;
    supports_vision: boolean;
    max_context_tokens: number;
    pure_inference_only: boolean;
  };
}
export interface Routes {
  fast: string | null;
  strong: string | null;
  fallback: string | null;
  allow_paid_fallback: boolean;
  limits: Limits;
}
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
export interface McpServer {
  id: string;
  transport: "stdio" | "streamable_http";
  endpoint: string;
  args: string[];
  auth: "bearer" | `x-${string}` | null;
  server_reviewed: boolean;
  read_only: string[];
}
export interface VoiceSettings {
  base_url: string;
  model: string;
  language: string | null;
  remote_audio_upload_disclosed: boolean;
  usd_per_minute: number;
  tts_enabled: boolean;
  voice: string;
  rate: number;
  pitch: number;
  volume: number;
}
export type Availability = "NotConfigured" | "Ready" | "Disabled";
export interface VoiceStatus {
  active_pet_id?: PetId;
  asr: Availability;
  remote: boolean;
  tts: Availability;
  cloud_tts: Availability;
  local_whisper_cpp: Availability;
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
  providers: {
    config: ProviderConfig;
    descriptor: ProviderDescriptor;
    has_secret: boolean;
    usage_totals: Usage;
  }[];
  servers: { config: McpServer; has_secret: boolean }[];
  routes: Routes;
  usage_totals: Usage;
  policy: Policy;
  lock_screen_opt_in: boolean;
  hotkeys: { emergency: boolean; spotlight: boolean };
  retention: [RetentionDays, RetentionDays, RetentionDays];
  voice: VoiceSettings;
  voice_status: VoiceStatus;
  whisper_has_secret: boolean;
  updates: UpdateSettings;
  update_status?: UpdateStatus;
  shortcuts: ShortcutSettings;
  stage: StageSettings;
  autostart: boolean;
  pending_update?: PendingUpdateStatus | null;
}
export type SoulId = "pikachu" | "gengar";
export interface Soul {
  markdown: string;
  metadata: {
    pet_id: SoulId;
    display_name: string;
    soul_version: number;
    species: string;
    default_intervention_style: string;
    max_prompt_chars: number;
  };
  soul_sha256: string;
  valid: boolean;
  error: string | null;
}
export interface MemoryEntry {
  id: string;
  data: {
    pet_id: string | null;
    category: string;
    subject_key: string | null;
    content: string;
    sensitivity: "normal" | "local_only" | "restricted";
    importance: number;
    expires_at_ms: number | null;
    pinned: boolean;
  };
  confidence: number;
  source_type: string;
  conflict_status: "none" | "superseded" | "unresolved" | "resolved_by_user";
  status: "active" | "archived" | "deleted_tombstone";
  updated_at_ms: number;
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
export interface SkillRecord {
  skill_id: string;
  name: string;
  description: string;
  source: "builtin" | "user_local";
  version: string;
  content_sha256: string;
  enabled: boolean;
  trust_level: "untrusted" | "reviewed" | "trusted";
  requested_permissions: string[];
  required_tools: string[];
}
export interface SkillPackage {
  markdown: string;
  references: Record<string, string>;
}
export type SecretTarget = { provider: string } | { server: string } | "whisper";
const admin = <T = void>(op: string, args: Record<string, unknown> = {}) =>
  call<T>("workspace_admin", { command: { op, ...args } }).catch(packFailure);
export const workspaceSettings = () => admin<WorkspaceSettings>("settings");
export const saveProvider = (provider: ProviderConfig) => admin("save_provider", { provider });
export const deleteProvider = (id: string) => admin("delete_provider", { id });
export const probeProvider = (id: string) =>
  admin<{ descriptor: ProviderDescriptor; healthy: boolean; error: string | null }>("probe_provider", { id });
export const saveRoutes = (routes: Routes) => admin("save_routes", { routes });
export const saveSecret = (target: SecretTarget, value: string) =>
  admin<{ has_secret: boolean }>("secret", { target, value });
export const deleteSecret = (target: SecretTarget) =>
  admin<{ has_secret: boolean }>("secret", { target, value: null });
export const readSoul = (id: SoulId) => admin<Soul>("read_soul", { id });
export const saveSoul = (id: SoulId, markdown: string) => admin<Soul>("save_soul", { id, markdown });
export const restoreSoul = (id: SoulId) => admin<Soul>("restore_soul", { id });
export const listMemories = (conflicts = false) => admin<MemoryEntry[]>("memories", { conflicts });
export const memorySearch = (query: string, pet_id?: string) =>
  admin<MemoryEntry[]>("memory_search", { query, pet_id });
export const memoryCorrect = (id: string, content: string) =>
  admin<string>("memory_correct", { id, content });
export const memoryPin = (id: string, pinned: boolean) => admin("memory_pin", { id, pinned });
export const memoryDelete = (id: string) => admin("memory_delete", { id });
export const resolveConflict = (id: string) => admin("resolve_conflict", { id });
export const memorySqlQuery = (sql: string) =>
  admin<{ columns: string[]; rows: unknown[][]; truncated: boolean }>("memory_sql_query", { sql });
export const timeline = (verification_class?: VerificationClass) =>
  admin<Timeline>("timeline", { verification_class });
export const auditEvents = (category?: string) => admin<AuditEvent[]>("audit", { category });
export const savePolicy = (policy: Policy) => admin("save_policy", { policy });
export const listSkills = () => admin<SkillRecord[]>("skills");
export const updateSkill = (id: string, action: "review" | "trust" | "reset" | "enable" | "disable") =>
  admin("skill", { id, action });
export const importSkill = (pkg: SkillPackage) => admin("import_skill", { package: pkg });
export const exportSkill = (id: string) => admin<SkillPackage>("export_skill", { id });
export const saveServer = (server: McpServer) => admin("save_server", { server });
export const reviewServer = (id: string, server_reviewed: boolean, read_only: string[]) =>
  admin("review_server", { id, server_reviewed, read_only });
export const deleteServer = (id: string) => admin("delete_server", { id });
export const probeServer = (id: string) =>
  admin<{ version: string; tools: { id: string; risk_level: Risk; input_schema: unknown }[] }>(
    "probe_server",
    { id },
  );
export const saveRetention = (days: WorkspaceSettings["retention"]) => admin("save_retention", { days });
export const prune = () =>
  admin<{ messages: number; presence_sessions: number; tool_calls: number }>("prune");
export const exportMemories = () => admin<string>("export_memories");
export const importMemories = (bundle: string) => admin<string[]>("import_memories", { bundle });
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
export const saveVoice = (voice: VoiceSettings) => admin("save_voice", { voice });
export const voiceStatus = () => call<VoiceStatus>("voice_status").catch(packFailure);
export const transcribePttPcm = (pcm: Uint8Array) =>
  isTauri() ? invoke<string>("transcribe_ptt_pcm", pcm).catch(packFailure) : Promise.resolve(null);
export const ttsSpeak = (text: string) => call<void>("tts_speak", { text }).catch(packFailure);
export const ttsStop = () => call<void>("tts_stop").catch(packFailure);
export interface ApprovalPrompt {
  source: "agent" | "mcp" | "skill" | "scheduler";
  principal: string;
  tool_id: string;
  target_scope: string;
  argument_summary: unknown;
  risk_explanation: string;
}
export type Approval = "approve_once" | "approve_rule" | "reject";
export type Reply =
  | { kind: "deduplicated"; task_id: string; status: RunStatus | "pending" }
  | { kind: "awaiting_permission"; run_id: string; prompt: ApprovalPrompt }
  | {
      kind: "finished";
      run_id: string;
      status: RunStatus;
      message: string;
      output: unknown;
      verification_class: VerificationClass | null;
      evidence: string | null;
      fallback_notice: string | null;
    };
export const submitPrompt = (input: string, key: string = crypto.randomUUID()) =>
  call<Reply>("submit_prompt", { input, key }).catch(packFailure);
export const resolveApproval = (runId: string, action: Approval) =>
  call<Reply>("resolve_approval", { runId, action }).catch(packFailure);
export const cancelRun = () => call<void>("cancel_run").catch(packFailure);
export const openSpotlight = () => call<void>("open_spotlight").catch(packFailure);
export const hideSpotlight = () => call<void>("hide_spotlight").catch(packFailure);
export const spotlightHeight = (height: number, dpr?: number) => {
  const rounded = Math.ceil(height);
  const args =
    typeof dpr === "number" && Number.isFinite(dpr) && dpr > 0
      ? { height: rounded, dpr }
      : { height: rounded };
  return call<void>("spotlight_height", args).catch(packFailure);
};
