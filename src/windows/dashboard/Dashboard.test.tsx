import { renderToReadableStream } from "react-dom/server";
import { afterEach, expect, it, vi } from "vitest";
import * as ipc from "../../ipc";
import { Dashboard, pages } from "./Dashboard";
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

it.each([true, false])("renders all eight pages with preview=%s and isolates lazy QA", async (preview) => {
  const markers = [
    "输入静默无法证明离席",
    "Whisper HTTP",
    "soul_sha256",
    "FTS5",
    "L1-OptIn",
    "MCP 服务器",
    "data-embedded",
    "Win32 原生探针",
  ];
  expect(pages).toHaveLength(8);
  for (const [index, marker] of markers.entries()) {
    const html = await render(index, preview);
    expect(html).toContain(preview ? "浏览器预览模式" : "Linux Mock");
    expect(html).toContain(marker);
    expect(html.includes("<canvas")).toBe(index === 6);
    if (preview) expect(html).toMatch(/class="urgent" disabled=""/);
  }
  expect(await render(6, preview, false)).not.toContain("<canvas");
});

it("advertises only write-only credentials and explicit disabled features", async () => {
  const models = await render(1);
  expect(models).toContain("allow_paid_fallback · false");
  expect(models).not.toMatch(/name="allow_paid_fallback"[^>]*checked/);
  expect(models).toContain("cloud_tts · NotConfigured");
  expect(models).toContain("local_whisper_cpp · Disabled");
  expect(models).toContain("接近上限");
  expect(await render(4)).toContain("干预剧本拖拽编辑器 · Disabled");
  const trust = await render(5);
  expect(trust).toContain("远程技能仓库导入 · Disabled");
  for (const html of [models, trust]) {
    expect(html).toContain("has_secret · true");
    expect(html).toContain('type="password"');
    expect(html).not.toMatch(/<input[^>]*type="password"[^>]*value=/);
  }
  expect(await render(7)).toMatch(/disabled="">永久清除并退出/);
  expect(await render(4)).toContain('aria-label="锁屏独立授权"');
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
