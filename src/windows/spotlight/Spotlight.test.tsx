import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { ApprovalCard, ResultCard, Spotlight } from "./Spotlight";
import type { ApprovalPrompt, Reply, VerificationClass } from "../../ipc";

it("renders only escaped approval data and dispatches the three exact decisions", () => {
  const choose = vi.fn();
  const prompt: ApprovalPrompt = {
    source: "mcp",
    principal: "notes",
    tool_id: "mcp.notes.save",
    target_scope: "args-123",
    risk_explanation: "写入笔记",
    argument_summary: { text: "<script>" },
  };
  const card = ApprovalCard({ prompt, choose });
  const html = renderToStaticMarkup(card);
  expect(html).toContain("mcp.notes.save");
  expect(html).toContain("&lt;script&gt;");
  expect(html).toMatch(/<details>.*<pre>/s);
  for (const label of ["单次允许", "以后同类自动允许", "拒绝"]) expect(html).toContain(label);
  const actions = card.props.children.at(-1).props.children;
  for (const action of actions) action.props.onClick();
  expect(choose.mock.calls).toEqual([["approve_once"], ["approve_rule"], ["reject"]]);
});

it("preserves every verification class and calls out fallback without inventing speech", () => {
  const classes: VerificationClass[] = [
    "system_inferred",
    "user_confirmed",
    "skipped",
    "countdown_completed",
    "unverifiable",
    "not_applicable",
  ];
  for (const verification_class of classes) {
    const reply: Reply = {
      kind: "finished",
      run_id: "r",
      status: "failed",
      verification_class,
      evidence: "未回读",
      output: { text: "休息一下" },
      message: "服务不可用",
      fallback_notice: "本地离线台词，未执行请求",
    };
    const html = renderToStaticMarkup(
      <ResultCard reply={reply} status={null} speaking={false} speak={vi.fn()} />,
    );
    for (const token of [verification_class, "未回读", "本地离线台词", "休息一下", "朗读未配置", "disabled"])
      expect(html).toContain(token);
  }
  expect(renderToStaticMarkup(<Spotlight />)).toContain("语音未配置");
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
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import { pets, petLabels } from "../../engine3d/types";
