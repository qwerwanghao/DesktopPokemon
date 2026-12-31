import { afterEach, expect, it, vi } from "vitest";
import { countdown, maskParams } from "./countdown";
afterEach(() => vi.useRealTimers());

it("closes at the requested deadline without sending a skip or a user confirmation", async () => {
  vi.useFakeTimers();
  const close = vi.fn(),
    skip = vi.fn(),
    display = vi.fn();
  const timer = countdown(maskParams("?duration_ms=2300&run_id=r"), display, skip, close);
  await vi.advanceTimersByTimeAsync(2200);
  expect(display).toHaveBeenLastCalledWith(1);
  expect(close).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(100);
  await timer.skip();
  expect(display).toHaveBeenLastCalledWith(0);
  expect(close).toHaveBeenCalledOnce();
  expect(skip).not.toHaveBeenCalled();
  expect(vi.getTimerCount()).toBe(0);
});

it("Esc and button presses only skip the same run once, closing even on IPC failure", async () => {
  vi.useFakeTimers();
  const skip = vi.fn().mockRejectedValue(new Error("expired")),
    close = vi.fn();
  const timer = countdown(maskParams("?run_id=test"), vi.fn(), skip, close);
  await expect(timer.skip()).rejects.toThrow("expired");
  await timer.skip();
  await vi.advanceTimersByTimeAsync(30000);
  expect(skip).toHaveBeenCalledExactlyOnceWith("test");
  expect(close).toHaveBeenCalledOnce();
  expect(skip).toHaveBeenCalledBefore(close);
});

it("keeps the standalone M1 mask independent from the director", async () => {
  vi.useFakeTimers();
  const params = maskParams("?duration_ms=-1");
  expect(params).toEqual({ runId: null, duration: 20000 });
  const close = vi.fn(),
    skip = vi.fn();
  const timer = countdown(params, vi.fn(), skip, close);
  await timer.skip();
  expect(skip).not.toHaveBeenCalled();
  expect(close).toHaveBeenCalledOnce();
});

it("starts only after display and ignores an acknowledgement arriving after Esc", async () => {
  vi.useFakeTimers();
  const close = vi.fn(),
    skip = vi.fn();
  const timer = countdown(maskParams("?duration_ms=500&run_id=r"), vi.fn(), skip, close, true);
  await vi.advanceTimersByTimeAsync(1000);
  expect(close).not.toHaveBeenCalled();
  await timer.skip();
  timer.start();
  expect(skip).toHaveBeenCalledExactlyOnceWith("r");
  expect(vi.getTimerCount()).toBe(0);
});
