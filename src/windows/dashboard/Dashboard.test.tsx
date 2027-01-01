import { renderToReadableStream } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import * as ipc from "../../ipc";
import { Dashboard, pages } from "./Dashboard";
import { formatHotkeyDisplay, hotkeyFromKeyboardEvent } from "./Settings";
import { Session, subscribe, required, type useSession } from "./session";
import { director, settings } from "./fixture.test-data";
import { readLimits } from "./Budget";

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

it.each([true, false])("isolates everyday screens and developer tools (preview=%s)", async (preview) => {
  expect(pages.map(([label]) => label)).toEqual(["伙伴", "提醒", "AI 与语音", "记忆与性格", "设置"]);
  for (const [i, marker] of [
    "键鼠静默不等于已休息",
    "高级干预选项",
    "Whisper HTTP",
    "伙伴性格",
    "备份与数据迁移",
  ].entries()) {
    const html = await render(i, preview);
    expect(html).toContain(preview ? "预览模式" : "已连接");
    expect(html).toContain(marker);
    expect(html).not.toMatch(
      /只读 SQL 沙箱|彻底清除本机数据|data-embedded|MCP 服务器|auth_mode|billing_source|tos_compliance_note|has_secret/,
    );
    expect(html.includes("<canvas")).toBe(i === 0);
    if (i === 0) {
      expect(html).toContain("brand-mark");
      expect(html).toContain("nav-ball");
      expect(html).toContain("宝可梦");
      expect(html).not.toContain("桌宠伙伴");
      expect(html).not.toMatch(/AI 助手|快捷对话/);
      expect(html.includes("确认已完成")).toBe(!preview);
      if (!preview) {
        expect(html).toContain("稍后提醒 ▾");
        expect(html).toContain("暂停提醒 ▾");
        expect(html).toContain("今日完成 14 次");
        expect(html).toContain("还有 12 分钟");
        expect(html).toContain("4 次");
        expect(html).toContain("3 次");
        expect(html).toContain("7 次");
      }
      for (const max of [100, 1000]) expect(html).toContain('aria-valuemax="' + max + '"');
    }
    if (i === 4) {
      expect(html).toContain("AI 助手");
      expect(html).toContain("快捷对话");
      expect(html).toContain("修改快捷键");
      expect(html).toContain("全屏或专注时自动隐藏宝可梦");
      expect(html).toContain("启动与更新");
      expect(html).toContain("导出诊断包 (.zip)");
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
        from_version: "0.1.0",
        to_version: "0.2.0",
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
      <Dashboard initialPage={4} />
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

it("keeps keys write-only, optional features honest and lock consent separate", async () => {
  const models = await render(2);
  expect(models).toContain("付费回退已关闭");
  expect(models).not.toMatch(/name="allow_paid_fallback"[^>]*checked/);
  expect(models).toContain("云端朗读 · 未配置");
  expect(models).toContain("本地离线识别 · 未启用");
  expect(models).toContain("接近上限");
  expect(models).toContain("已暂存于内存");
  expect(models).toContain('type="password"');
  expect(models).not.toMatch(/<input[^>]*type="password"[^>]*value=/);
  const reminders = await render(1);
  expect(reminders).toContain("干预剧本拖拽编辑器 · 已停用");
  expect(reminders).toContain('aria-label="锁屏独立授权"');
  expect(() => required(null)).toThrow("未连接");
});
it("keeps zero budgets distinct from unlimited and accepts fractional USD", () => {
  const f = new FormData();
  f.set("daily_tokens", "0");
  f.set("monthly_usd", "1.25");
  f.set("rpm", "12");
  expect(readLimits(f)).toEqual({
    daily_tokens: 0,
    monthly_tokens: null,
    daily_usd: null,
    monthly_usd: 1.25,
    rpm: 12,
    rph: null,
  });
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
