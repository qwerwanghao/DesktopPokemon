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
export const ignoreCursor = (ignore: boolean) => call<void>("set_pet_ignore_cursor_events", { ignore });
export const dragPet = () => call<void>("drag_pet");
export const report = (sample: Telemetry) => call<void>("spike_telemetry", { sample });

// [V1-Must] M7 trusted-window commands. Rule edits cannot carry tool calls or permissions.
export type Preset = "gentle" | "standard" | "strict" | "self_discipline" | "dnd";
export type ReminderKind = "drink_water" | "stand_up" | "look_away";
export type RuleKind = ReminderKind | "custom_schedule" | "custom_condition";
export interface Rule {
  id: string;
  title: string;
  rule_type: RuleKind;
  schedule_json: { minutes?: number; interval_ms?: number };
  enabled: boolean;
}
export type RuleEdit =
  | { operation: "create"; rule_type: ReminderKind; minutes: number }
  | { operation: "toggle"; id: string; enabled: boolean };
export interface ActiveReminder {
  run_id: string;
  rule_id: string;
  title: string;
  rule_type: RuleKind;
  rung: number;
  verification_class:
    "system_inferred" | "countdown_completed" | "user_confirmed" | "unverifiable" | "skipped" | null;
  started_at_ms: number;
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
export const overlayReady = (runId: string) => call<void>("director_overlay_ready", { runId });
export const emergencyRecover = () =>
  call<{ elapsed_ms: number; restored: number }>("director_emergency_recover");
export const behaviorEvent = (event: "pet_head" | "drag_start" | { switch_pet: PetId }) =>
  call<void>("director_behavior_event", { event });
export const listRules = () => call<Rule[]>("director_list_rules");
export const saveRule = (edit: RuleEdit) => call<void>("director_save_rule", { edit });
export const deleteRule = (id: string) => call<void>("director_delete_rule", { id });

export function onHost<T>(target: "main" | "pet-stage", name: string, callback: (value: T) => void) {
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
