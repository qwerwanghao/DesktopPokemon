import { invoke, isTauri } from "@tauri-apps/api/core";

export interface AppInfo {
  name: string;
  version: string;
  config_version: number;
  allow_paid_fallback: boolean;
  crates: string[];
}

// Only browser preview returns null. A failed native command must remain visible.
export async function getAppInfo(): Promise<AppInfo | null> {
  return isTauri() ? invoke<AppInfo>("app_info") : null;
}
