import { useCallback, useEffect, useRef, useState } from "react";

const messages = {
  pointer: "暂时无法定位鼠标，正在重试。",
  cursor: "点击穿透暂时不可用，请从托盘隐藏桌宠。",
  position: "位置调整失败，请在设置中找回桌宠。",
  preferences: "外观设置未生效，请重新调整。",
  reminder: "提醒状态未更新，请在主控面板重试。",
  interaction: "互动未完成，请稍后再试。",
  chat: "无法打开快捷对话，请从托盘重试。",
  context: "正在恢复桌宠画面…",
  graphics: "画面暂时不可用，请检查显卡或重新打开桌宠。",
} as const;
export type StageIssue = keyof typeof messages;

// Keep transient failures away from the pet's face and out of daily reminders.
// Only fixed category names ever leave the stage via diagnostics.
export function useStageFeedback() {
  const [issue, setIssue] = useState<StageIssue | null>(null);
  const current = useRef<StageIssue | null>(null);
  const last = useRef(new Map<StageIssue, number>());
  const timer = useRef<number | undefined>(undefined);
  const clearIssue = useCallback((kind?: StageIssue) => {
    if (kind && current.current !== kind) return;
    window.clearTimeout(timer.current);
    current.current = null;
    setIssue(null);
  }, []);
  const warn = useCallback(
    (kind: StageIssue) => {
      const now = performance.now();
      if (now - (last.current.get(kind) ?? -Infinity) < 30_000) return;
      last.current.set(kind, now);
      window.clearTimeout(timer.current);
      current.current = kind;
      setIssue(kind);
      timer.current = window.setTimeout(() => clearIssue(kind), 4000);
    },
    [clearIssue],
  );
  useEffect(() => () => window.clearTimeout(timer.current), []);
  return { problem: issue && messages[issue], current, warn, clearIssue };
}
