import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { Spotlight } from "./Spotlight";
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import { pets, petLabels } from "../../engine3d/types";
import { DEFAULT_HERMES_SETTINGS } from "../shared/hermesTypes";

it("renders clean Hermes-not-connected guide card without legacy voice/approval controls", () => {
  const html = renderToStaticMarkup(<Spotlight />);
  expect(html).toContain("尚未接入 Hermes");
  expect(html).toContain("打开 Hermes 设置");
  expect(html).toContain("关闭");
  expect(html).not.toMatch(/按住说话|AI 与语音|需要你的授权/);
});

it("renders connected Hermes Spotlight with markdown, code copy, approval card, expand button, and mic fallback", () => {
  const html = renderToStaticMarkup(
    <Spotlight
      pet="pikachu"
      initialStatus={{
        enabled: true,
        installed: true,
        version: "1.1.2",
        gateway_state: "running",
        connection_state: "connected",
        active_profile: "u76ae-u5361-u4e18",
        error: null,
        mcp_bridge_running: true,
      }}
      initialSettings={{
        ...DEFAULT_HERMES_SETTINGS,
        enabled: true,
        pet_profiles: { pikachu: "u76ae-u5361-u4e18" },
      }}
      initialEphemeral
      initialMessages={[
        { id: "u1", role: "user", content: "写一个 hello", created_at: 1000 },
        {
          id: "a1",
          role: "assistant",
          content: "```rust\nfn main() {}\n```",
          created_at: 1001,
          pet_id: "pikachu",
        },
      ]}
      initialPendingApproval={{
        request_id: "srq-99",
        kind: "approval",
        command: "git status",
        description: "查看工作区状态",
        path: null,
        host: null,
        risk: "low",
        choices: [],
      }}
      initialVoice={{
        available: false,
        recording: false,
        speaking: false,
        level: 0,
        partial: "",
        remote: false,
        provider_label: null,
        fee_notice: null,
        error: null,
      }}
    />,
  );
  expect(html).toContain("展开到对话窗");
  expect(html).toContain("临时");
  expect(html).toContain("u76ae-u5361-u4e18");
  expect(html).toContain("复制代码");
  expect(html).toContain("查看工作区状态");
  expect(html).toContain("单次允许");
  expect(html).toContain("麦克风不可用，已切换为文字输入。");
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
