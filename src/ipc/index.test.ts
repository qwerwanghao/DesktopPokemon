import { afterEach, expect, it, vi } from "vitest";
import {
  getAppInfo,
  type AppInfo,
  changeWindow,
  ignoreCursor,
  listMonitors,
  petPointer,
  platformKind,
  samplePresence,
  probe,
} from "./index";

afterEach(() => vi.unstubAllGlobals());

it("does not invent native metadata in browser preview", async () => {
  await expect(getAppInfo()).resolves.toBeNull();
});

it("invokes app_info and keeps native command failures distinct from preview", async () => {
  const info: AppInfo = {
    name: "DesktopPokemon",
    version: "0.2.0",
    config_version: 2,
    allow_paid_fallback: false,
    crates: ["pet-core"],
  };
  const invoke = vi.fn().mockResolvedValueOnce(info).mockRejectedValueOnce(new Error("IPC failed"));
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });

  await expect(getAppInfo()).resolves.toEqual(info);
  expect(invoke.mock.calls[0][0]).toBe("app_info");
  await expect(getAppInfo()).rejects.toThrow("IPC failed");
});

it("has no native side effects or fabricated signals in preview", async () => {
  const results = await Promise.all([
    platformKind(),
    samplePresence(),
    listMonitors(),
    petPointer(),
    changeWindow("open_stage"),
    probe("spike_test_dpapi"),
    ignoreCursor(false),
  ]);
  expect(results).toEqual(Array(7).fill(null));
});

it("passes window identifiers and click-through state without renaming", async () => {
  const invoke = vi.fn();
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  await changeWindow("rest_mask", "left");
  await ignoreCursor(true);
  await probe("spike_test_uipi");
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual([
    "spike_window",
    { action: "rest_mask", monitor: "left" },
  ]);
  expect(invoke.mock.calls[1].slice(0, 2)).toEqual(["set_pet_ignore_cursor_events", { ignore: true }]);
  expect(invoke.mock.calls[2][0]).toBe("spike_test_uipi");
});

it("preserves director IPC names, per-run identifiers, and typed host edits", async () => {
  const ipc = await import("./index");
  expect(await ipc.directorSnapshot()).toBeNull();
  const invoke = vi.fn();
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  const edit = { operation: "create", rule_type: "look_away", minutes: 20 } as const;
  await ipc.directorSnapshot();
  await ipc.setMode("self_discipline");
  await ipc.setLockOptIn(false);
  await ipc.confirmReminder("run");
  await ipc.skipReminder("run");
  await ipc.skipBatch("run");
  await ipc.snoozeReminder("run", 10, true);
  await ipc.startRest("run");
  await ipc.pauseReminders("minutes_30");
  await ipc.resumeReminders();
  await ipc.overlayReady("run");
  await ipc.emergencyRecover();
  for (const id of ["pikachu", "gengar", "maple"] as const) await ipc.behaviorEvent({ switch_pet: id });
  await ipc.listRules();
  await ipc.saveRule(edit);
  await ipc.deleteRule("rule");
  expect(invoke.mock.calls.map((args) => args.slice(0, 2))).toEqual([
    ["director_snapshot", {}],
    ["director_set_mode", { mode: "self_discipline" }],
    ["director_set_lock_opt_in", { enabled: false }],
    ["director_confirm_reminder", { runId: "run" }],
    ["director_skip_reminder", { runId: "run" }],
    ["director_skip_batch", { runId: "run" }],
    ["director_snooze_reminder", { runId: "run", minutes: 10, all: true }],
    ["director_start_rest", { runId: "run" }],
    ["director_pause_reminders", { preset: "minutes_30" }],
    ["director_resume_reminders", {}],
    ["director_overlay_ready", { runId: "run" }],
    ["director_emergency_recover", {}],
    ...["pikachu", "gengar", "maple"].map((switch_pet) => [
      "director_behavior_event",
      { event: { switch_pet } },
    ]),
    ["director_list_rules", {}],
    ["director_save_rule", { edit }],
    ["director_delete_rule", { id: "rule" }],
  ]);
});

it("passes in-place update and work_schedule edits through director_save_rule", async () => {
  const ipc = await import("./index");
  const invoke = vi.fn();
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  const edit = {
    operation: "update" as const,
    id: "water",
    minutes: 45,
    work_schedule: { days: [1, 2, 3, 4, 5], windows: [{ start_minute: 540, end_minute: 720 }] },
  };
  await ipc.saveRule(edit);
  expect(invoke.mock.calls[0].slice(0, 2)).toEqual(["director_save_rule", { edit }]);
});

it("falls back to window events outside Tauri and is safe without window", async () => {
  const { onHost } = await import("./index");
  expect(() => onHost("pet-stage", "stage-hidden", () => {})()).not.toThrow();

  const target = new EventTarget();
  vi.stubGlobal("window", target);
  const received: unknown[] = [];
  const stop = onHost<string>("pet-stage", "stage-hidden", (value) => received.push(value));
  target.dispatchEvent(new CustomEvent("stage-hidden", { detail: "ok" }));
  stop();
  target.dispatchEvent(new CustomEvent("stage-hidden", { detail: "ignored" }));
  expect(received).toEqual(["ok"]);
});

it("keeps workspace edits, approval and raw PCM on separate IPC contracts", async () => {
  const ipc = await import("./index");
  const pcm = Uint8Array.of(1, 2, 3, 4);
  expect(await ipc.transcribePttPcm(pcm)).toBeNull();
  expect(await ipc.workspaceSettings()).toBeNull();
  expect(await ipc.submitPrompt("你好", "test")).toBeNull();
  const invoke = vi.fn();
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  await ipc.workspaceSettings();
  await ipc.saveSecret({ provider: "model" }, "test");
  await ipc.deleteSecret("whisper");
  await ipc.restoreSoul("gengar");
  await ipc.memorySqlQuery("SELECT id FROM tasks");
  await ipc.timeline("unverifiable");
  await ipc.reviewServer("safe", true, ["read"]);
  await ipc.updateSkill("example", "reset");
  await ipc.saveRetention([30, 90, 180]);
  await ipc.restoreDatabase("manual.db");
  await ipc.factoryWipe("DELETE", false, false);
  await ipc.submitPrompt("你好", "k");
  await ipc.resolveApproval("run", "approve_once");
  await ipc.cancelRun();
  await ipc.voiceStatus();
  await ipc.transcribePttPcm(pcm);
  await ipc.ttsSpeak("你好");
  await ipc.ttsStop();
  await ipc.openSpotlight();
  await ipc.spotlightHeight(111.2);
  await ipc.hideSpotlight();
  expect(invoke.mock.calls.map((args) => args.slice(0, 2))).toEqual([
    ...[
      { op: "settings" },
      { op: "secret", target: { provider: "model" }, value: "test" },
      { op: "secret", target: "whisper", value: null },
      { op: "restore_soul", id: "gengar" },
      { op: "memory_sql_query", sql: "SELECT id FROM tasks" },
      { op: "timeline", verification_class: "unverifiable" },
      { op: "review_server", id: "safe", server_reviewed: true, read_only: ["read"] },
      { op: "skill", id: "example", action: "reset" },
      { op: "save_retention", days: [30, 90, 180] },
    ].map((command) => ["workspace_admin", { command }]),
    ["workspace_maintenance", { command: { op: "restore", name: "manual.db" } }],
    [
      "workspace_maintenance",
      { command: { op: "factory_wipe", confirmation: "DELETE", delete_pets: false, delete_skills: false } },
    ],
    ["submit_prompt", { input: "你好", key: "k" }],
    ["resolve_approval", { runId: "run", action: "approve_once" }],
    ["cancel_run", {}],
    ["voice_status", {}],
    ["transcribe_ptt_pcm", pcm],
    ["tts_speak", { text: "你好" }],
    ["tts_stop", {}],
    ["open_spotlight", {}],
    ["spotlight_height", { height: 112 }],
    ["hide_spotlight", {}],
  ]);
  expect(invoke.mock.calls[15][1]).toBe(pcm);
});

it("decodes diagnostic ZIP binary framing and dispatches release IPC commands", async () => {
  const ipc = await import("./index");
  expect(await ipc.exportDiagnosticZip()).toBeNull();
  const name = new TextEncoder().encode("diagnostics-1.zip");
  const zipBody = Uint8Array.of(0x50, 0x4b, 0x05, 0x06);
  const frame = new Uint8Array(4 + name.length + zipBody.length);
  new DataView(frame.buffer).setUint32(0, name.length, true);
  frame.set(name, 4);
  frame.set(zipBody, 4 + name.length);
  const invoke = vi.fn().mockResolvedValueOnce(frame.buffer);
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  const zip = await ipc.exportDiagnosticZip();
  expect(zip?.filename).toBe("diagnostics-1.zip");
  expect(Array.from(zip?.bytes ?? [])).toEqual(Array.from(zipBody));
  await ipc.setAutostart(true);
  await ipc.saveUpdates({ auto_check: false });
  await ipc.saveStage({ auto_hide_on_fullscreen: false });
  await ipc.setSpotlightHotkey("Ctrl+Shift+K");
  await ipc.dismissRollback();
  await ipc.rollbackUpdate();
  await ipc.confirmStartupHealthy();
  await ipc.spotlightHeight(122, 1.875);
  await ipc.checkForUpdate();
  await ipc.installUpdate("0.3.0");
  await ipc.setUpdateReminder("0.3.0", "later");
  await ipc.stagePreferences();
  await ipc.zoomPet(125);
  await ipc.changeWindow("recover_stage");
  expect(invoke.mock.calls.slice(1).map((args) => args.slice(0, 2))).toEqual([
    ["workspace_admin", { command: { op: "set_autostart", enabled: true } }],
    ["workspace_admin", { command: { op: "save_updates", updates: { auto_check: false } } }],
    ["workspace_admin", { command: { op: "save_stage", stage: { auto_hide_on_fullscreen: false } } }],
    ["set_spotlight_hotkey", { hotkey: "Ctrl+Shift+K" }],
    ["workspace_admin", { command: { op: "dismiss_rollback" } }],
    ["workspace_maintenance", { command: { op: "rollback_update" } }],
    ["confirm_startup_healthy", {}],
    ["spotlight_height", { height: 122, dpr: 1.875 }],
    ["check_for_update", {}],
    ["install_update", { targetVersion: "0.3.0" }],
    ["workspace_admin", { command: { op: "set_update_reminder", version: "0.3.0", action: "later" } }],
    ["stage_preferences", {}],
    ["zoom_pet", { scalePercent: 125 }],
    ["spike_window", { action: "recover_stage", monitor: "" }],
  ]);
});
