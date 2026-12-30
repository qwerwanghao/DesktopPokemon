import { afterEach, expect, it, vi } from "vitest";
import { getAppInfo, type AppInfo } from "./index";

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
