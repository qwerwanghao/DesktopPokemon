import { invoke, isTauri } from "@tauri-apps/api/core";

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
