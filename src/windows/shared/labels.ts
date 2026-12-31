import type { VerificationClass, RunStatus } from "../../ipc";
export const verification: Record<VerificationClass, string> = {
  system_inferred: "系统推测，待确认",
  user_confirmed: "你已确认",
  countdown_completed: "计时结束，实际情况待确认",
  skipped: "已跳过",
  unverifiable: "无法核验",
  not_applicable: "无需核验",
};
export const runStatus: Record<RunStatus, string> = {
  running: "处理中",
  awaiting_permission: "等待授权",
  verifying: "正在核验",
  completed: "已回复",
  completed_with_fallback: "已使用备用方案",
  failed: "请求失败",
  cancelled: "已取消",
  interrupted: "已中断",
};
