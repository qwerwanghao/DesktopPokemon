import { renderToReadableStream } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import { visiblePets } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { Dashboard, pages } from "./Dashboard";
import { computeMaxRung, isLockScreenActive } from "./Reminders";
import { formatHotkeyDisplay, hotkeyFromKeyboardEvent } from "./Settings";
import { Session, subscribe, required, type useSession } from "./session";
import { director, settings } from "./fixture.test-data";

vi.mock("../preview3d/Preview", () => ({
  Lab: ({ embedded }: { embedded: boolean }) => <canvas data-embedded={embedded} />,
}));
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

async function render(page: number, preview = false, visible = true) {
  const session: ReturnType<typeof useSession> = {
    platform: preview ? null : "linux_mock",
    info: null,
    director: preview ? null : director,
    live: null,
    updates: { checking: false, progress: null, install: vi.fn() },
    select: vi.fn(),
    target: undefined,
    settings: preview ? null : settings,
    visible,
    connected: !preview,
    reload: vi.fn(),
    error: "",
    retry: vi.fn(),
    message: undefined,
    announce: vi.fn(),
    tick: 0,
  };
  const stream = await renderToReadableStream(
    <Session.Provider value={session}>
      <Dashboard initialPage={page} />
    </Session.Provider>,
  );
  await stream.allReady;
  return (await new Response(stream).text()).replaceAll("<!-- -->", "");
}

it.each([true, false])("renders streamlined 4-tab layout and isolates developer tools (preview=%s)", async (preview) => {
  expect(pages.map(([label]) => label)).toEqual(["伙伴", "提醒", "Hermes", "设置"]);
  for (const [i, marker] of [
    "键鼠静默不等于已休息",
    "高级干预选项",
    "默认关闭：不接入 Hermes 时仅使用轻量桌宠与提醒",
    "备份与数据迁移",
  ].entries()) {
    const html = await render(i, preview);
    expect(html).toContain(preview ? "预览模式" : "已连接");
    expect(html).toContain(marker);
    expect(html).not.toMatch(/只读 SQL 沙箱|彻底清除本机数据|data-embedded|Whisper HTTP|伙伴性格/);
    expect(html.includes("<canvas")).toBe(i === 0);
    if (i === 0) {
      expect(html).toContain("brand-mark");
      expect(html).toContain("nav-ball");
      expect(html).toContain("宝可梦");
      expect(html).not.toContain("桌宠伙伴");
      expect(html.includes("确认已完成")).toBe(!preview);
      if (!preview) {
        expect(html).toContain("稍后提醒 ▾");
        expect(html).toContain("暂停提醒 ▾");
        expect(html).toContain("今日完成 14 次");
        expect(html).toContain("还有 12 分钟");
      }
      for (const max of [100, 1000]) expect(html).toContain('aria-valuemax="' + max + '"');
    }
    if (i === 2) {
      expect(html).toContain("Hermes 智能体接入");
      expect(html).toContain("检测本机 Hermes");
      expect(html).toContain("未开启");
    }
    if (i === 3) {
      expect(html).toContain("Hermes 助手");
      expect(html).toContain("快捷对话");
      expect(html).toContain("修改快捷键");
      expect(html).toContain("全屏或专注时自动隐藏宝可梦");
      expect(html).toContain("启动与更新");
      expect(html).toContain("导出诊断包 (.zip)");
      expect(html).toContain("导出核心数据 JSON");
    }
  }
  expect(await render(0, preview, false)).not.toContain("<canvas");
});

it("renders rollback alert banner when repeated post-update startup failures occur", async () => {
  const session: ReturnType<typeof useSession> = {
    platform: "win32",
    info: null,
    director,
    live: null,
    updates: { checking: false, progress: null, install: vi.fn() },
    select: vi.fn(),
    target: undefined,
    settings: {
      ...settings,
      pending_update: {
        from_version: "0.4.0",
        to_version: "0.5.0",
        failed_starts: 2,
        rollback_recommended: true,
        created_at_ms: 1,
      },
    },
    visible: true,
    connected: true,
    reload: vi.fn(),
    error: "",
    retry: vi.fn(),
    message: undefined,
    announce: vi.fn(),
    tick: 0,
  };
  const stream = await renderToReadableStream(
    <Session.Provider value={session}>
      <Dashboard initialPage={3} />
    </Session.Provider>,
  );
  await stream.allReady;
  const html = (await new Response(stream).text()).replaceAll("<!-- -->", "");
  expect(html).toContain("一键回滚并退出");
  expect(html).toContain("继续使用当前版本");
});

it("renders merged reminder batch and pause state without leaking internal keys", async () => {
  const session: ReturnType<typeof useSession> = {
    platform: "win32",
    info: null,
    director: {
      ...director,
      paused_until_ms: Date.now() + 30 * 60_000,
      active: {
        ...director.active!,
        title: "休息一下吧！",
        rest_started: false,
        items: [
          {
            run_id: "r1",
            rule_id: "water",
            rule_type: "drink_water",
            title: "喝杯水吧",
            verification_class: null,
            interval_minutes: 60,
            settled: false,
          },
          {
            run_id: "r2",
            rule_id: "stand",
            rule_type: "stand_up",
            title: "起来活动一下吧",
            verification_class: null,
            interval_minutes: 45,
            settled: false,
          },
          {
            run_id: "r3",
            rule_id: "eye",
            rule_type: "look_away",
            title: "放松双眼，看看远处",
            verification_class: null,
            interval_minutes: 20,
            settled: false,
          },
        ],
      },
    },
    live: null,
    updates: { checking: false, progress: null, install: vi.fn() },
    select: vi.fn(),
    target: undefined,
    settings,
    visible: true,
    connected: true,
    reload: vi.fn(),
    error: "",
    retry: vi.fn(),
    message: undefined,
    announce: vi.fn(),
    tick: 0,
  };
  const stream = await renderToReadableStream(
    <Session.Provider value={session}>
      <Dashboard initialPage={0} />
    </Session.Provider>,
  );
  await stream.allReady;
  const html = (await new Response(stream).text()).replaceAll("<!-- -->", "");
  expect(html).toContain("☀️ 休息一下吧！");
  expect(html).toContain("💧 喝一杯水");
  expect(html).toContain("🧍 站起来活动 2 分钟");
  expect(html).toContain("👀 看看远处，放松眼睛");
  expect(html).toContain("开始休息");
  expect(html).toContain("恢复提醒");
  expect(html).not.toMatch(/system_inferred|user_confirmed|countdown_completed|work_schedule|snooze_until_ms/);
});

it("maps keyboard events to canonical Spotlight hotkeys and rejects reserved combos", () => {
  const base = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };
  expect(hotkeyFromKeyboardEvent({ ...base, altKey: true, code: "Space", key: " " })).toEqual({
    kind: "ok",
    hotkey: "Alt+Space",
  });
  expect(
    hotkeyFromKeyboardEvent({ ...base, ctrlKey: true, shiftKey: true, code: "KeyK", key: "K" }),
  ).toEqual({ kind: "ok", hotkey: "Ctrl+Shift+K" });
  expect(hotkeyFromKeyboardEvent({ ...base, code: "ShiftLeft", key: "Shift" })).toEqual({
    kind: "ignore",
  });
  expect(hotkeyFromKeyboardEvent({ ...base, code: "Escape", key: "Escape" })).toEqual({
    kind: "cancel",
  });
  expect(hotkeyFromKeyboardEvent({ ...base, code: "KeyK", key: "k" }).kind).toBe("error");
  expect(
    hotkeyFromKeyboardEvent({ ...base, ctrlKey: true, altKey: true, code: "Delete", key: "Delete" }).kind,
  ).toBe("error");
  expect(hotkeyFromKeyboardEvent({ ...base, metaKey: true, code: "KeyL", key: "l" }).kind).toBe("error");
  expect(formatHotkeyDisplay("Ctrl+Alt+Backquote")).toBe("Ctrl + Alt + `");
});

it("keeps lock-screen opt-in explicit, removes jargon, and moves hotkeys to Settings", async () => {
  const reminders = await render(1);
  expect(reminders).toContain("标准陪伴：先轻声提醒");
  expect(reminders).toContain("升级节奏与音量");
  expect(reminders).toContain("升级前等待（秒）");
  expect(reminders).toContain("临时降低系统音量（%）");
  expect(reminders).toContain("允许的桌面干预动作");
  expect(reminders).toContain("暂停媒体播放");
  expect(reminders).toContain("最小化当前窗口");
  expect(reminders).toContain("弹出休息遮罩");
  expect(reminders).toContain("高危：允许自动锁定电脑");
  expect(reminders).toContain("保存自定义提醒策略");
  expect(reminders).toContain('aria-label="锁屏独立授权"');
  expect(reminders).not.toContain("干预剧本拖拽编辑器");
  expect(reminders).not.toContain("L1-OptIn");
  expect(reminders).not.toContain("V1-Optional");
  expect(reminders).not.toMatch(/>R[0-4]</);
  expect(reminders).not.toContain("全局快捷键状态");

  const settingsHtml = await render(3);
  expect(settingsHtml).toContain("全局快捷键状态");
  expect(settingsHtml).toContain("Ctrl+Alt+Shift+Esc");
  expect(settingsHtml).toContain("已注册");

  const homeHtml = await render(0);
  expect(homeHtml).not.toContain("枫糖");
  expect(visiblePets).toEqual(["pikachu", "gengar"]);

  expect(
    computeMaxRung({
      allow_lock_screen: true,
      allow_overlay: false,
      allow_media_pause: false,
      allow_minimize: false,
      volume_dim_percent: 0,
    }),
  ).toBe("R4");
  expect(
    computeMaxRung({
      allow_lock_screen: false,
      allow_overlay: true,
      allow_media_pause: false,
      allow_minimize: false,
      volume_dim_percent: 0,
    }),
  ).toBe("R3");
  expect(
    computeMaxRung({
      allow_lock_screen: false,
      allow_overlay: false,
      allow_media_pause: true,
      allow_minimize: false,
      volume_dim_percent: 0,
    }),
  ).toBe("R2");
  expect(
    computeMaxRung({
      allow_lock_screen: false,
      allow_overlay: false,
      allow_media_pause: false,
      allow_minimize: true,
      volume_dim_percent: 0,
    }),
  ).toBe("R2");
  expect(
    computeMaxRung({
      allow_lock_screen: false,
      allow_overlay: false,
      allow_media_pause: false,
      allow_minimize: false,
      volume_dim_percent: 30,
    }),
  ).toBe("R2");
  expect(
    computeMaxRung({
      allow_lock_screen: false,
      allow_overlay: false,
      allow_media_pause: false,
      allow_minimize: false,
      volume_dim_percent: 0,
    }),
  ).toBe("R1");

  expect(isLockScreenActive(false, "self_discipline", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(false);
  expect(isLockScreenActive(true, "gentle", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(false);
  expect(isLockScreenActive(true, "standard", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(false);
  expect(isLockScreenActive(true, "strict", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(false);
  expect(isLockScreenActive(true, "dnd", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(false);
  expect(isLockScreenActive(true, "self_discipline", { allow_lock_screen: false, max_rung: "R3", allow_overlay: true })).toBe(true);
  expect(isLockScreenActive(true, "custom", { allow_lock_screen: true, max_rung: "R4", allow_overlay: true })).toBe(true);
  expect(isLockScreenActive(true, "custom", { allow_lock_screen: true, max_rung: "R4", allow_overlay: false })).toBe(false);
  expect(isLockScreenActive(true, "custom", { allow_lock_screen: false, max_rung: "R3", allow_overlay: true })).toBe(false);

  expect(() => required(null)).toThrow("未连接");
});

it("stops all polling on pause_refresh, host hide and document hide, ignoring stale work", async () => {
  vi.useFakeTimers();
  const doc = Object.assign(new EventTarget(), { hidden: false });
  const host = new EventTarget();
  vi.stubGlobal("window", host);
  vi.stubGlobal("document", doc);
  vi.spyOn(ipc, "directorSnapshot")
    .mockResolvedValue(director)
    .mockResolvedValueOnce({ ...director, pause_refresh: true });
  vi.spyOn(ipc, "samplePresence").mockResolvedValue({
    sampled_at_ms: 0,
    session_locked: null,
    display_off: null,
    suspended: null,
    audio_active: null,
    fullscreen_or_presentation: null,
    idle_ms: null,
  });
  vi.spyOn(ipc, "listMonitors").mockResolvedValue([]);
  const status = vi
    .spyOn(ipc, "status")
    .mockResolvedValue({ stage: false, hidden: true, overlay: false, telemetry: null });
  const events = { visibility: vi.fn(), snapshot: vi.fn(), live: vi.fn(), refresh: vi.fn(), error: vi.fn() };
  const stop = subscribe(true, events);
  const emit = (name: string) => host.dispatchEvent(new Event(name));
  await vi.advanceTimersByTimeAsync(60000);
  expect(status).not.toHaveBeenCalled();
  expect(events.visibility).toHaveBeenLastCalledWith(false);
  expect(events.live).not.toHaveBeenCalled();
  emit("main-shown");
  emit("main-shown");
  await vi.advanceTimersByTimeAsync(2000);
  expect(status).toHaveBeenCalledTimes(3);
  emit("main-hidden");
  await vi.advanceTimersByTimeAsync(60000);
  doc.hidden = true;
  emit("main-shown");
  await vi.advanceTimersByTimeAsync(60000);
  expect(status).toHaveBeenCalledTimes(3);
  doc.hidden = false;
  doc.dispatchEvent(new Event("visibilitychange"));
  await Promise.resolve();
  emit("main-hidden");
  await vi.advanceTimersByTimeAsync(60000);
  expect(events.live).toHaveBeenCalledTimes(3);
  expect(status).toHaveBeenCalledTimes(4);
  stop();
  emit("main-shown");
  expect(vi.getTimerCount()).toBe(0);
});
