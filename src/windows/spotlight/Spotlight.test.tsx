import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { Spotlight } from "./Spotlight";
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import { pets, petLabels } from "../../engine3d/types";

it("renders clean Hermes-not-connected guide card without legacy voice/approval controls", () => {
  const html = renderToStaticMarkup(<Spotlight />);
  expect(html).toContain("尚未接入 Hermes");
  expect(html).toContain("打开 Hermes 设置");
  expect(html).toContain("关闭");
  expect(html).not.toMatch(/按住说话|AI 与语音|需要你的授权/);
});

it("uses distinct reply art and single-color crests for all companions", () => {
  const avatars = new Set<string>(),
    crests = new Set<string>();
  for (const pet of pets) {
    const avatar = renderToStaticMarkup(<PetAvatar pet={pet} />),
      crest = renderToStaticMarkup(<PetCrestIcon pet={pet} />);
    expect(avatar).toContain("circle");
    expect(crest).toContain("currentColor");
    expect(crest).not.toContain("#");
    avatars.add(avatar.replace(pet, "").replace(petLabels[pet], ""));
    crests.add(crest.replace(pet, ""));
  }
  expect(avatars.size).toBe(3);
  expect(crests.size).toBe(3);
});
