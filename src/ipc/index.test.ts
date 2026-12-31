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
    name: "DesktopPokemonPet",
    version: "0.1.0",
    config_version: 1,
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
