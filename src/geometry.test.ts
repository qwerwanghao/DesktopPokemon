import { expect, it } from "vitest";
import { hitState, snapTarget } from "./geometry";

it("releases after two misses, reacquires immediately, and skips redundant transitions", () => {
  let state = 0;
  const toggles: boolean[] = [];
  for (const hit of [false, true, true, false, true, false, false, false, true, null]) {
    const next = hitState(state, hit);
    if (!!next !== !!state) toggles.push(!next);
    state = next;
  }
  expect(toggles).toEqual([false, true, false, true]);
});

it("resolves the selected display and falls back after unplug", () => {
  const main = {
    id: "main",
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
    work_area_width: 1920,
    work_area_height: 1040,
    work_area_x: 0,
    work_area_y: 0,
    dpi_scale: 1.5,
    is_primary: true,
  };
  const other = { ...main, id: "left", x: -1920, dpi_scale: 1, is_primary: false };
  expect(snapTarget([other, main], "left")).toBe(other);
  expect(snapTarget([other, main], "unplugged")).toBe(main);
  expect(snapTarget([], "main")).toBeUndefined();
});
