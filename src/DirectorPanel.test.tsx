import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { pets, petLabels } from "./engine3d/types";
import { director } from "./windows/dashboard/fixture.test-data";
import { DirectorPanel, modes } from "./DirectorPanel";

it.each(pets)("shows honest status for %s without hard-coding a switcher", (pet) => {
  const html = renderToStaticMarkup(
    <DirectorPanel state={{ ...director, pet_id: pet }} pet={pet}>
      {null}
    </DirectorPanel>,
  );
  expect(html).toContain(petLabels[pet]);
  for (const text of [
    "满足",
    "未知",
    "38%",
    "42 分钟",
    "键鼠静默不等于已休息",
    'aria-valuenow="76"',
    'aria-valuenow="285"',
  ])
    expect(html).toContain(text);
  expect(html).not.toContain("button");
});
it("labels all five everyday modes", () => {
  expect(modes.map(([, name]) => name)).toEqual(["温柔", "标准", "严格", "自律", "勿扰"]);
});
