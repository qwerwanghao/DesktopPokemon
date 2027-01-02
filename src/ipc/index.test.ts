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
    version: "0.4.0",
    config_version: 4,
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

it("keeps streamlined workspace and Hermes settings IPC contracts intact", async () => {
  const ipc = await import("./index");
  expect(await ipc.workspaceSettings()).toBeNull();
  expect(await ipc.hermesSettingsGet()).toBeNull();
  const invoke = vi.fn();
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });
  const hermes = { ...ipc.defaultHermesSettings, enabled: true, mcp_bridge_enabled: true };
  await ipc.workspaceSettings();
  await ipc.saveHermes(hermes);
  await ipc.timeline("unverifiable");
  await ipc.saveRetention([30, 90, 180]);
  await ipc.exportCoreData();
  await ipc.hermesSettingsGet();
  await ipc.hermesSettingsSave(hermes);
  await ipc.openDashboardTab("hermes");
  await ipc.restoreDatabase("manual.db");
  await ipc.factoryWipe("DELETE", false, false);
  await ipc.openSpotlight();
  await ipc.spotlightHeight(111.2);
  await ipc.hideSpotlight();
  expect(invoke.mock.calls.map((args) => args.slice(0, 2))).toEqual([
    ...[
      { op: "settings" },
      { op: "save_hermes", hermes },
      { op: "timeline", verification_class: "unverifiable" },
      { op: "save_retention", days: [30, 90, 180] },
      { op: "export_core_data" },
    ].map((command) => ["workspace_admin", { command }]),
    ["hermes_settings_get", {}],
    ["hermes_settings_save", { settings: hermes }],
    ["open_dashboard_tab", { tab: "hermes" }],
    ["workspace_maintenance", { command: { op: "restore", name: "manual.db" } }],
    [
      "workspace_maintenance",
      { command: { op: "factory_wipe", confirmation: "DELETE", delete_pets: false, delete_skills: false } },
    ],
    ["open_spotlight", {}],
    ["spotlight_height", { height: 112 }],
    ["hide_spotlight", {}],
  ]);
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
  await ipc.installUpdate("0.5.0");
  await ipc.setUpdateReminder("0.5.0", "later");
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
    ["install_update", { targetVersion: "0.5.0" }],
    ["workspace_admin", { command: { op: "set_update_reminder", version: "0.5.0", action: "later" } }],
    ["stage_preferences", {}],
    ["zoom_pet", { scalePercent: 125 }],
    ["spike_window", { action: "recover_stage", monitor: "" }],
  ]);
});

it("wires all Hermes IPC commands and safe preview fallbacks cleanly", async () => {
  const ipc = await import("./index");
  // Removed v0.5.0 chat window & ephemeral close IPCs must stay absent.
  expect("openChatWindow" in ipc).toBe(false);
  expect("hermesSessionCloseEphemeral" in ipc).toBe(false);

  // Safe preview fallbacks outside Tauri
  const previewStatus = await ipc.hermesApi.getStatus();
  expect(previewStatus.enabled).toBe(false);
  expect(previewStatus.connection_state).toBe("disconnected");
  expect(await ipc.hermesApi.listProfiles()).toEqual([]);
  expect(await ipc.hermesApi.listSessions()).toEqual([]);
  expect(await ipc.hermesApi.completeSlash?.("/he")).toEqual([]);
  expect(await ipc.spotlightSetPinned(true)).toBeNull();
  expect(await ipc.hermesMarkRead("s1")).toBeNull();

  const invoke = vi.fn().mockImplementation(async (name: string) => {
    if (name === "hermes_profile_create") return { name: "coder", display_name: "Coder" };
    if (name === "hermes_soul_save" || name === "hermes_memory_reset")
      return { profile: "default", soul_markdown: "", memory_markdown: "", user_markdown: "", memory_provider: null };
    if (name === "hermes_session_create" || name === "hermes_session_rename")
      return { id: "s1", title: "Hi", preview: "", started_at: 1, last_active: 1, message_count: 0, ephemeral: false };
    if (name === "hermes_session_resume" || name === "hermes_bot_chat_open")
      return {
        session: { id: "s1", title: "Bot Chat", preview: "", started_at: 1, last_active: 1, message_count: 0, ephemeral: false },
        messages: [],
        open_requests: [],
        running: false,
      };
    if (name === "hermes_complete_slash")
      return { items: [{ text: "/help", display: "/help", meta: "查看命令", kind: "command" }], replace_from: 0 };
    if (name === "hermes_slash_exec")
      return { output: "可用命令：/help", handled: true, error: null };
    if (name === "hermes_attach_bytes")
      return { attached: true, path: "/tmp/shot.png", mime: "image/png", name: "shot.png", bytes: 4 };
    if (name === "hermes_voice_warm")
      return { ok: true, provider: "local", warmed: true, action: "cached" };
    if (name === "hermes_voice_transcribe")
      return { transcript: "你好皮卡丘", provider: "local" };
    if (name === "hermes_voice_speak")
      return { data_url: "data:audio/mpeg;base64,SUQz", mime_type: "audio/mpeg", provider: "edge" };
    if (name === "hermes_voice_set_language")
      return {
        available: true,
        voice_mode_enabled: false,
        recording: false,
        speaking: false,
        level: 0,
        partial: "",
        remote: false,
        provider_label: "local",
        fee_notice: null,
        stt_language: "zh",
        error: null,
      };
    if (name === "hermes_voice_set_stt_config")
      return {
        available: true,
        voice_mode_enabled: false,
        recording: false,
        speaking: false,
        level: 0,
        partial: "",
        remote: false,
        provider_label: "local",
        fee_notice: null,
        stt_language: "zh",
        stt_enabled: true,
        stt_provider: "local",
        stt_local_model: "turbo",
        stt_idle_unload_seconds: 300,
        error: null,
      };
    if (
      name === "hermes_local_tts_status" ||
      name === "hermes_local_tts_start" ||
      name === "hermes_local_tts_stop" ||
      name === "hermes_local_tts_set_autostart"
    )
      return {
        installed: true,
        running: name !== "hermes_local_tts_stop",
        ready: name !== "hermes_local_tts_stop",
        autostart: name === "hermes_local_tts_set_autostart" ? false : true,
        autostart_supported: true,
        model: "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
        device: "cuda",
        voices: ["pikachu", "gengar"],
        vram_allocated_mb: 4341.6,
        error: null,
      };
    if (name === "spotlight_set_pinned" || name === "spotlight_set_blur_suppressed") return true;
    return {};
  });
  vi.stubGlobal("isTauri", true);
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke } });

  const spotApi = ipc.createHermesApi("spotlight");
  await ipc.hermesApi.probe();
  await ipc.hermesApi.getStatus();
  await ipc.hermesApi.connect?.("u76ae-u5361-u4e18");
  await ipc.hermesApi.disconnect?.();
  await ipc.hermesApi.listProfiles();
  await ipc.hermesApi.createProfile({ name: "coder" });
  await ipc.hermesProfileConfigure({ name: "coder" });
  await ipc.hermesApi.getPersonaMemory("default");
  await ipc.hermesApi.saveSoulMarkdown("default", "# Soul");
  await ipc.hermesApi.resetProfileMemory("default", "all");
  await ipc.hermesApi.listSessions("default");
  await ipc.hermesApi.createSession({ profile: "default", ephemeral: false });
  const botChat = await spotApi.openBotChat?.("u76ae-u5361-u4e18");
  expect(botChat?.session.title).toBe("Bot Chat");
  expect(botChat?.running).toBe(false);
  await ipc.hermesApi.resumeSession("s1");
  await ipc.hermesSessionHistory("s1", "default");
  await ipc.hermesApi.renameSession("s1", "Renamed");
  await ipc.hermesApi.deleteSession("s1");
  const slashItems = await spotApi.completeSlash?.("/he", "s1", "u76ae-u5361-u4e18");
  expect(slashItems).toEqual([{ text: "/help", display: "/help", meta: "查看命令", kind: "command" }]);
  const slashRes = await spotApi.execSlash?.("/help", "s1", "u76ae-u5361-u4e18");
  expect(slashRes?.handled).toBe(true);
  const attachRes = await spotApi.attachBytes?.({
    sessionId: "s1",
    filename: "shot.png",
    mime: "image/png",
    contentBase64: "AQIDBA==",
    profile: "u76ae-u5361-u4e18",
  });
  expect(attachRes?.attached).toBe(true);
  await spotApi.submitPrompt({
    sessionId: "s1",
    text: "看看截图",
    profile: "u76ae-u5361-u4e18",
    regenerateFromRowId: 42,
    voiceTurn: true,
    attachments: [{ path: "/tmp/shot.png", mime: "image/png" }],
  });
  await ipc.hermesApi.stopGeneration("s1");
  await ipc.hermesApi.respondApproval("srq-1", "once", undefined);
  const warmed = await spotApi.warmVoice?.("u76ae-u5361-u4e18");
  expect(warmed?.ok).toBe(true);
  const transcribed = await spotApi.transcribeAudio?.("UklGRg==", "audio/wav", "u76ae-u5361-u4e18");
  expect(transcribed?.transcript).toBe("你好皮卡丘");
  const spoken = await spotApi.speakAudio?.("你好", "u76ae-u5361-u4e18");
  expect(spoken?.mime_type).toBe("audio/mpeg");
  await ipc.hermesApi.getVoiceState?.();
  await ipc.hermesApi.setVoiceLanguage?.("zh", "u76ae-u5361-u4e18");
  await ipc.hermesApi.setSttConfig?.(
    { enabled: true, local_model: "turbo", idle_unload_seconds: 300 },
    "u76ae-u5361-u4e18",
  );
  await ipc.hermesApi.getLocalTtsStatus?.();
  await ipc.hermesApi.startLocalTts?.();
  await ipc.hermesApi.stopLocalTts?.();
  await ipc.hermesApi.setLocalTtsAutostart?.(false);
  await spotApi.resizeSpotlight?.(860.4, 412.2, 1.5);
  await spotApi.setSpotlightPinned?.(true);
  await spotApi.setSpotlightBlurSuppressed?.(true);
  await ipc.hermesMarkRead("s1");

  expect(invoke.mock.calls.map((c) => c[0])).toEqual([
    "hermes_probe",
    "hermes_status",
    "hermes_connect",
    "hermes_disconnect",
    "hermes_profiles_list",
    "hermes_profile_create",
    "hermes_profile_configure",
    "hermes_persona_get",
    "hermes_soul_save",
    "hermes_memory_reset",
    "hermes_sessions_list",
    "hermes_session_create",
    "hermes_bot_chat_open",
    "hermes_session_resume",
    "hermes_session_history",
    "hermes_session_rename",
    "hermes_session_delete",
    "hermes_complete_slash",
    "hermes_slash_exec",
    "hermes_attach_bytes",
    "hermes_prompt_submit",
    "hermes_session_interrupt",
    "hermes_approval_respond",
    "hermes_voice_warm",
    "hermes_voice_transcribe",
    "hermes_voice_speak",
    "hermes_voice_disclosure",
    "hermes_voice_set_language",
    "hermes_voice_set_stt_config",
    "hermes_local_tts_status",
    "hermes_local_tts_start",
    "hermes_local_tts_stop",
    "hermes_local_tts_set_autostart",
    "spotlight_height",
    "spotlight_set_pinned",
    "spotlight_set_blur_suppressed",
    "hermes_mark_read",
  ]);

  // Verify exact camelCase Tauri arg names matching Rust snake_case params.
  const byName = new Map(invoke.mock.calls.map((c) => [c[0] as string, c[1]]));
  expect(byName.get("hermes_bot_chat_open")).toEqual({ profile: "u76ae-u5361-u4e18" });
  expect(byName.get("hermes_complete_slash")).toEqual({
    text: "/he",
    sessionId: "s1",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_slash_exec")).toEqual({
    command: "/help",
    sessionId: "s1",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_attach_bytes")).toEqual({
    sessionId: "s1",
    filename: "shot.png",
    mime: "image/png",
    contentBase64: "AQIDBA==",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_prompt_submit")).toEqual({
    sessionId: "s1",
    text: "看看截图",
    profile: "u76ae-u5361-u4e18",
    regenerateFromRowId: 42,
    voiceTurn: true,
    attachments: [{ path: "/tmp/shot.png", mime: "image/png" }],
  });
  expect(byName.get("hermes_voice_warm")).toEqual({
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_voice_transcribe")).toEqual({
    audioBase64: "UklGRg==",
    mimeType: "audio/wav",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_voice_speak")).toEqual({
    text: "你好",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_voice_set_language")).toEqual({
    language: "zh",
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_voice_set_stt_config")).toEqual({
    patch: { enabled: true, local_model: "turbo", idle_unload_seconds: 300 },
    profile: "u76ae-u5361-u4e18",
  });
  expect(byName.get("hermes_local_tts_set_autostart")).toEqual({ enabled: false });
  expect(byName.get("spotlight_height")).toEqual({ height: 413, dpr: 1.5, width: 861 });
  expect(byName.get("spotlight_set_pinned")).toEqual({ pinned: true });
  expect(byName.get("spotlight_set_blur_suppressed")).toEqual({ suppressed: true });
});
