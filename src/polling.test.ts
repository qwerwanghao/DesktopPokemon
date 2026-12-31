import { afterEach, expect, it, vi } from "vitest";
import { visiblePolling } from "./polling";

afterEach(() => vi.useRealTimers());

it("cancels polling while hidden and starts only one timer after duplicate shown events", async () => {
  vi.useFakeTimers();
  const refresh = vi.fn(async () => {});
  const poll = visiblePolling(refresh);
  poll.setVisible(false);
  expect(refresh).not.toHaveBeenCalled();
  poll.setVisible(true);
  poll.setVisible(true);
  await vi.advanceTimersByTimeAsync(2000);
  expect(refresh).toHaveBeenCalledTimes(3);
  poll.setVisible(false);
  expect(vi.getTimerCount()).toBe(0);
  await vi.advanceTimersByTimeAsync(900000);
  expect(refresh).toHaveBeenCalledTimes(3);
  poll.setVisible(true);
  await vi.advanceTimersByTimeAsync(1000);
  expect(refresh).toHaveBeenCalledTimes(5);
  poll.setVisible(false);
});

it("ignores late replies from a previous visible interval", async () => {
  vi.useFakeTimers();
  let finish!: () => void;
  const first = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const rendered: number[] = [];
  let n = 0;
  const poll = visiblePolling(async (current) => {
    const id = ++n;
    if (id === 1) await first;
    if (current()) rendered.push(id);
  });
  poll.setVisible(true);
  poll.setVisible(false);
  poll.setVisible(true);
  finish();
  await vi.advanceTimersByTimeAsync(1000);
  expect(rendered).toEqual([2, 3]);
  expect(vi.getTimerCount()).toBe(1);
  poll.setVisible(false);
});
