import { expect, it } from "vitest";
import { userMessage } from "./errors";

it("never puts low-level or sensitive errors on everyday surfaces", () => {
  for (const error of [
    { code: "OsFailure", detail: "runtime error: failed to get cursor position" },
    { detail: "失败 C:\\Users\\alice\\private" },
    '报错 {"token":"private"}',
    new Error("服务失败 sk-not-for-display"),
    "错误 /home/alice/test",
    null,
  ])
    expect(userMessage(error, "重试")).toBe("重试");
  expect(userMessage({ detail: "os api failed: 快捷键已占用" })).toBe("快捷键已占用");
  expect(userMessage(new Error("network request timed out"))).toContain("超时");
  expect(userMessage("NotAllowedError")).toContain("打字");
});
