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
