// Native failures may contain paths, tokens, serialized errors or provider replies.
// Only short, actionable messages are suitable for everyday UI.
export function userMessage(error: unknown, fallback = "操作未完成，请稍后重试。"): string {
  const message =
    error instanceof Error
      ? error.message
      : typeof error === "string"
        ? error
        : error && typeof error === "object" && "detail" in error && typeof error.detail === "string"
          ? error.detail
          : "";
  if (/timeout|timed out|超时/i.test(message)) return "连接超时，请检查网络后重试。";
  if (/failed to fetch|network error|dns error|connection refused/i.test(message))
    return "暂时无法连接服务，请检查网络和服务设置。";
  if (
    /NotAllowedError|NotFoundError|DevicesNotFoundError|microphone\s+(?:is\s+)?(?:unavailable|not\s+found|denied)|no\s+(?:audio\s+)?input|未检测到可用麦克风|麦克风(?:暂时)?不可用|没有可用麦克风/i.test(
      message,
    )
  )
    return "麦克风不可用，请检查设备或权限，也可以直接打字。";
  const text = message.trim().replace(/^os api failed: /, "");
  if (
    text.length > 140 ||
    !/[\u4e00-\u9fff]/.test(text) ||
    /[{}\r\n\\]|https?:\/\/|\/(?:home|Users|tmp)\/|runtime error|stack trace|bearer\s|(?:token|secret|password|key)\s*[=:]|sk-|AIza|ghp_|xoxb-|AKIA/i.test(
      text,
    )
  )
    return fallback;
  return text;
}
