import type {
  ActiveReminder,
  ActiveReminderItem,
  PausePreset,
  RuleKind,
  RuleScheduleSummary,
  TimeWindow,
  WorkSchedule,
} from "../../ipc";

export const SNOOZE_OPTIONS = [
  [5, "5 分钟后"],
  [10, "10 分钟后"],
  [30, "30 分钟后"],
  [60, "1 小时后"],
] as const;

export const PAUSE_OPTIONS: readonly [PausePreset, string][] = [
  ["minutes_30", "暂停 30 分钟"],
  ["hours_2", "暂停 2 小时"],
  ["rest_of_today", "今天剩余时间"],
];

export const WEEKDAY_LABELS = [
  [1, "一"],
  [2, "二"],
  [3, "三"],
  [4, "四"],
  [5, "五"],
  [6, "六"],
  [7, "日"],
] as const;

export const WORKDAY_PRESET: WorkSchedule = {
  days: [1, 2, 3, 4, 5],
  windows: [
    { start_minute: 9 * 60, end_minute: 12 * 60 },
    { start_minute: 14 * 60, end_minute: 18 * 60 + 30 },
  ],
};

export function formatMinute(total: number): string {
  const clamped = Math.max(0, Math.min(1440, Math.round(total)));
  const h = Math.floor(clamped / 60);
  const m = clamped % 60;
  return String(h).padStart(2, "0") + ":" + String(m).padStart(2, "0");
}

export function parseMinute(value: string): number | null {
  const match = /^(\d{1,2}):(\d{2})$/.exec(value.trim());
  if (!match) return null;
  const h = Number(match[1]);
  const m = Number(match[2]);
  if (h === 24 && m === 0) return 1440;
  if (h < 0 || h > 23 || m < 0 || m > 59) return null;
  return h * 60 + m;
}

export function formatClock(ms: number): string {
  const d = new Date(ms);
  return String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
}

export function formatRemaining(ms: number): string {
  if (ms < 60_000) return "不到 1 分钟";
  const totalMin = Math.ceil(ms / 60_000);
  if (totalMin < 60) return totalMin + " 分钟";
  const h = Math.floor(totalMin / 60);
  const m = totalMin % 60;
  return m === 0 ? h + " 小时" : h + " 小时 " + m + " 分钟";
}

function formatDays(days: number[]): string {
  const sorted = [...new Set(days)].sort((a, b) => a - b);
  const key = sorted.join(",");
  if (key === "1,2,3,4,5,6,7") return "每天";
  if (key === "1,2,3,4,5") return "周一至周五";
  if (key === "6,7") return "周末";
  const names = ["", "一", "二", "三", "四", "五", "六", "日"];
  return "周" + sorted.map((d) => names[d] ?? d).join("、");
}

export function formatWorkSchedule(ws?: WorkSchedule | null): string {
  if (!ws || !ws.days.length || !ws.windows.length) return "全天生效";
  const spans = ws.windows
    .map((w) => formatMinute(w.start_minute) + "–" + formatMinute(w.end_minute))
    .join("、");
  return formatDays(ws.days) + " " + spans;
}

export function formatScheduleRestSummary(ws: WorkSchedule): string {
  const sorted = [...ws.windows].sort((a, b) => a.start_minute - b.start_minute);
  const notes: string[] = [];
  for (let i = 0; i < sorted.length - 1; i++) {
    if (sorted[i].end_minute < sorted[i + 1].start_minute) {
      notes.push(
        formatMinute(sorted[i].end_minute) + "–" + formatMinute(sorted[i + 1].start_minute) + " 不提醒",
      );
    }
  }
  const hasSat = ws.days.includes(6);
  const hasSun = ws.days.includes(7);
  if (!hasSat && !hasSun) notes.push("周末不提醒");
  else if (!hasSat) notes.push("周六不提醒");
  else if (!hasSun) notes.push("周日不提醒");
  return notes.length ? notes.join(" · ") : "所选时段内正常提醒";
}

export function validateWindows(days: number[], windows: TimeWindow[]): string | null {
  if (!days.length) return "请至少选择一天。";
  if (!windows.length) return "请至少添加一个工作时段。";
  if (windows.length > 6) return "最多支持 6 个时段。";
  for (const w of windows) {
    if (w.start_minute >= w.end_minute || w.end_minute > 1440) {
      return "时段结束时间必须晚于开始时间。";
    }
  }
  const sorted = [...windows].sort((a, b) => a.start_minute - b.start_minute);
  for (let i = 0; i < sorted.length - 1; i++) {
    if (sorted[i].end_minute > sorted[i + 1].start_minute) {
      return "工作时段不能重叠。";
    }
  }
  return null;
}

export function formatNextDue(
  summary: RuleScheduleSummary | undefined,
  pausedUntilMs?: number | null,
): string {
  if (!summary) return "待连接";
  if (!summary.enabled || summary.state === "disabled") return "未开启";
  if (summary.state === "active_now") return "提醒进行中";
  if (summary.state === "paused" || (pausedUntilMs && pausedUntilMs > Date.now())) {
    const until = pausedUntilMs ?? summary.next_due_ms;
    return until ? "已暂停至 " + formatClock(until) : "已暂停";
  }
  if (summary.state === "snoozed" && summary.next_due_ms) {
    const rem = summary.remaining_ms ?? Math.max(0, summary.next_due_ms - Date.now());
    return "已延期至 " + formatClock(summary.next_due_ms) + " · 还有 " + formatRemaining(rem);
  }
  if (summary.state === "outside_schedule") {
    return summary.next_due_ms
      ? "非工作时段 · " + formatClock(summary.next_due_ms) + " 恢复"
      : "非工作时段";
  }
  if (summary.next_due_ms) {
    const rem = summary.remaining_ms ?? Math.max(0, summary.next_due_ms - Date.now());
    return formatClock(summary.next_due_ms) + " · 还有 " + formatRemaining(rem);
  }
  return "等待触发";
}

export function doneCount(summary: RuleScheduleSummary): number {
  return summary.confirmed_today + (summary.rule_type === "look_away" ? summary.countdown_today : 0);
}

export function ruleEmoji(kind: RuleKind): string {
  if (kind === "drink_water") return "💧";
  if (kind === "stand_up") return "🧍";
  if (kind === "look_away") return "👀";
  return "⏰";
}

export function singleConfirmLabel(kind: RuleKind): string {
  if (kind === "drink_water") return "喝过了";
  if (kind === "stand_up") return "站起来了";
  if (kind === "look_away") return "看远处了";
  return "确认";
}

export function batchItemCopy(item: ActiveReminderItem): string {
  if (item.rule_type === "drink_water") return "💧 喝一杯水";
  if (item.rule_type === "stand_up") return "🧍 站起来活动 2 分钟";
  if (item.rule_type === "look_away") return "👀 看看远处，放松眼睛";
  return "⏰ " + item.title;
}

export function singleBubbleCopy(active: ActiveReminder, fallbackText: string): string {
  if (active.verification_class === "system_inferred") {
    return fallbackText || "系统推测你可能休息过了，要确认一下吗？";
  }
  if (active.rule_type === "drink_water" && active.interval_minutes) {
    return `💧 该喝点水啦，已经过去 ${active.interval_minutes} 分钟了！`;
  }
  return ruleEmoji(active.rule_type) + " " + (fallbackText || active.title);
}

export function hasRestAction(items: ActiveReminderItem[]): boolean {
  return items.some(
    (item) =>
      !item.settled &&
      item.verification_class === null &&
      (item.rule_type === "stand_up" || item.rule_type === "look_away"),
  );
}
