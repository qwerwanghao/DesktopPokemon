import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { petLabels, pets } from "../../engine3d/types";
import {
  applyVoiceHotPlugState,
  ApprovalCard,
  applySlashCompletion,
  DEFAULT_MIC_FALLBACK_NOTICE,
  detectSlashQuery,
  formatBytes,
  formatVoiceFallbackNotice,
  isDirectSlashCommand,
  MAX_ATTACHMENT_BYTES,
  MessageStreamView,
  planRegenerate,
  validateAttachmentFile,
  VoiceComposerBar,
} from "../shared/ChatPrimitives";
import {
  decodeHermesProfileSlug,
  DEFAULT_HERMES_SETTINGS,
  formatProfileLabel,
  type HermesChatApi,
  type HermesStatus,
  type HermesVoiceState,
} from "../shared/hermesTypes";
import { PetAvatar, PetCrestIcon } from "../shared/icons";
import { probeAudioInputAvailable, watchAudioDeviceChanges } from "../shared/micLevel";
import {
  buildPromptTextWithAttachments,
  buildSpotlightClearCutoff,
  computeSpotlightMaxHeight,
  computeSpotlightTargetWidth,
  filterClearedSpotlightMessages,
  hydrateBotChatSession,
  measureSpotlightDesiredHeight,
  resolvePetBoundProfile,
  resolveSpotlightDisplayName,
  shouldDispatchVoiceStop,
  shouldHideSpotlightOnBlur,
  shouldStartSpotlightDrag,
  Spotlight,
} from "./Spotlight";

afterEach(() => {
  vi.unstubAllGlobals();
});

const CONNECTED_STATUS: HermesStatus = {
  enabled: true,
  installed: true,
  version: "1.1.2",
  gateway_state: "running",
  connection_state: "connected",
  active_profile: "u76ae-u5361-u4e18",
  active_profile_display_name: "皮卡丘",
  error: null,
  mcp_bridge_running: true,
};

const CONNECTED_SETTINGS = {
  ...DEFAULT_HERMES_SETTINGS,
  enabled: true,
  pet_profiles: { pikachu: "u76ae-u5361-u4e18" },
};

describe("Spotlight disconnected state", () => {
  it("renders clean Hermes-not-connected guide card without legacy voice/approval controls", () => {
    const html = renderToStaticMarkup(<Spotlight />);
    expect(html).toContain("尚未开启智能体");
    expect(html).toContain("打开智能体设置");
    expect(html).toContain("关闭");
    expect(html).not.toMatch(/按住说话|AI 与语音|需要你的授权|展开到对话窗|新对话/);
  });
});

describe("Spotlight minimal single-row header and friendly profile names", () => {
  it("decodes Hermes Unicode slugs and formats clean friendly labels without slug suffixes", () => {
    expect(decodeHermesProfileSlug("u76ae-u5361-u4e18")).toBe("皮卡丘");
    expect(decodeHermesProfileSlug("u803f-u9b3c")).toBe("耿鬼");
    expect(decodeHermesProfileSlug("default")).toBeNull();
    expect(decodeHermesProfileSlug("coder-bot")).toBeNull();

    expect(formatProfileLabel({ name: "u76ae-u5361-u4e18", display_name: "皮卡丘" })).toBe("皮卡丘");
    expect(formatProfileLabel({ name: "u76ae-u5361-u4e18", display_name: "" })).toBe("皮卡丘");
    expect(
      formatProfileLabel({ name: "u76ae-u5361-u4e18", display_name: "u76ae-u5361-u4e18" }),
    ).toBe("皮卡丘");
    expect(formatProfileLabel({ name: "default", display_name: "" })).toBe("默认智能体");
    expect(formatProfileLabel({ name: "default", display_name: "default" })).toBe("默认智能体");
    expect(formatProfileLabel({ name: "coder", display_name: "代码助手" })).toBe("代码助手");

    expect(resolveSpotlightDisplayName("pikachu", "u76ae-u5361-u4e18", CONNECTED_STATUS)).toEqual({
      primary: "皮卡丘",
      secondary: null,
    });
    expect(resolveSpotlightDisplayName("pikachu", "default", null)).toEqual({
      primary: "皮卡丘",
      secondary: "默认智能体",
    });

    // Unbound pet (gengar) MUST fall back to "default" instead of inheriting Pikachu's bound profile.
    expect(resolvePetBoundProfile("pikachu", CONNECTED_SETTINGS, CONNECTED_STATUS)).toBe(
      "u76ae-u5361-u4e18",
    );
    expect(resolvePetBoundProfile("gengar", CONNECTED_SETTINGS, CONNECTED_STATUS)).toBe("default");
    expect(resolvePetBoundProfile("gengar", DEFAULT_HERMES_SETTINGS, CONNECTED_STATUS)).toBe(
      "u76ae-u5361-u4e18",
    );
    expect(resolvePetBoundProfile("gengar", null, null)).toBe("default");
  });

  it("renders single-row minimal header with friendly name only, wide/pin/hide buttons, and zero legacy controls", () => {
    const html = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={{ ...CONNECTED_STATUS, active_profile_display_name: null }}
        initialSettings={CONNECTED_SETTINGS}
        initialMessages={[
          { id: "u1", role: "user", content: "写一个 hello", created_at: 1000 },
          {
            id: "a1",
            role: "assistant",
            content: "```rust\nfn main() {}\n```",
            created_at: 1001,
            pet_id: "pikachu",
            tools: [
              {
                id: "t1",
                name: "skill_view",
                status: "completed",
                summary: "hermes-agent",
                duration_ms: 120,
              },
              {
                id: "t2",
                name: "terminal",
                status: "completed",
                summary: "hermes --help",
                duration_ms: 340,
              },
            ],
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
      />,
    );

    expect(html).toContain("皮卡丘");
    expect(html).not.toContain("u76ae-u5361-u4e18");
    expect(html).not.toContain("新对话");
    expect(html).not.toContain("展开到对话窗");
    expect(html).not.toContain("临时对话");
    expect(html).toContain('data-drag-handle="true"');
    expect(html).toContain("清空");
    expect(html).toContain("加宽");
    expect(html).toContain("固定");
    expect(html).toContain("收起");
    expect(html).not.toContain("chat-tool-chips");
    expect(html).not.toContain("skill_view");
    expect(html).not.toContain("terminal");
    expect(html).toContain('placeholder="跟皮卡丘聊点什么…"');
    expect(html).not.toContain("/ 命令 · Ctrl+V 贴图");
    expect(html).toContain('rows="1"');
    expect(html).toContain("复制代码");
    expect(html).toContain("查看工作区状态");
    expect(html).toContain("单次允许");
  });

  it("reflects wide and pinned toggle states in markup and enforces pin/blur-suppression rules", () => {
    expect(shouldHideSpotlightOnBlur(false)).toBe(true);
    expect(shouldHideSpotlightOnBlur(true)).toBe(false);
    expect(shouldHideSpotlightOnBlur(false, true)).toBe(false);
    expect(shouldHideSpotlightOnBlur(false, false)).toBe(true);
    expect(computeSpotlightTargetWidth(false)).toBe(640);
    expect(computeSpotlightTargetWidth(true)).toBe(860);
    expect(computeSpotlightMaxHeight(1080)).toBe(700);
    expect(computeSpotlightMaxHeight(800)).toBe(520);

    const html = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={CONNECTED_STATUS}
        initialSettings={CONNECTED_SETTINGS}
        initialPinned
        initialWide
      />,
    );
    expect(html).toContain('data-wide="true"');
    expect(html).toContain('data-pinned="true"');
    expect(html).toContain("紧凑");
    expect(html).toMatch(/aria-pressed="true"[^>]*aria-label="取消固定窗口"/);
  });
});

describe("Permanent Bot Chat hydration", () => {
  function baseMockApi(overrides: Partial<HermesChatApi> = {}): HermesChatApi {
    return {
      listSessions: vi.fn(async () => []),
      createSession: vi.fn(),
      resumeSession: vi.fn(async (sessionId: string) => ({
        session: {
          id: sessionId,
          title: "Bot Chat",
          preview: "历史",
          started_at: 1000,
          last_active: 2000,
          message_count: 1,
          ephemeral: false,
        },
        messages: [
          { id: "m1", role: "assistant" as const, content: "皮卡！", created_at: 2000 },
        ],
      })),
      renameSession: vi.fn(),
      deleteSession: vi.fn(),
      submitPrompt: vi.fn(),
      stopGeneration: vi.fn(),
      respondApproval: vi.fn(),
      ...overrides,
    };
  }

  it("uses openBotChat when available to hydrate the permanent Bot Chat thread", async () => {
    const openBotChat = vi.fn(async (profile?: string) => ({
      session: {
        id: "bot-chat-pika",
        title: "Bot Chat",
        preview: "继续聊",
        started_at: 1000,
        last_active: 3000,
        message_count: 2,
        ephemeral: false,
        profile,
      },
      messages: [
        { id: "u1", role: "user" as const, content: "上次聊到哪了", created_at: 2900 },
        { id: "a1", role: "assistant" as const, content: "上次聊到 Rust 并发。", created_at: 3000 },
      ],
      running: false,
    }));
    const api = baseMockApi({ openBotChat });

    const opened = await hydrateBotChatSession(api, "u76ae-u5361-u4e18");
    expect(openBotChat).toHaveBeenCalledWith("u76ae-u5361-u4e18");
    expect(api.resumeSession).not.toHaveBeenCalled();
    expect(opened?.session.id).toBe("bot-chat-pika");
    expect(opened?.messages).toHaveLength(2);
  });

  it("falls back to resumeSession when openBotChat is absent on legacy mocks", async () => {
    const api = baseMockApi();
    const opened = await hydrateBotChatSession(api, "default", "legacy-sess-7");
    expect(api.resumeSession).toHaveBeenCalledWith("legacy-sess-7");
    expect(opened?.session.id).toBe("legacy-sess-7");
    expect(opened?.messages[0].content).toBe("皮卡！");
  });
});

describe("Slash commands and attachments", () => {
  it("detects slash queries, formats completions, and renders slash popover options", () => {
    expect(detectSlashQuery("/he")).toBe("/he");
    expect(detectSlashQuery("/model gpt")).toBe("/model gpt");
    expect(detectSlashQuery("你好 /help")).toBeNull();
    expect(detectSlashQuery("/a\n/b")).toBeNull();

    expect(isDirectSlashCommand("/help")).toBe(true);
    expect(isDirectSlashCommand("/model gpt-5")).toBe(true);
    expect(isDirectSlashCommand("普通文本")).toBe(false);
    expect(isDirectSlashCommand("/help\n第二行")).toBe(false);

    expect(
      applySlashCompletion("/he", { text: "help", display: "help", meta: "查看命令帮助" }),
    ).toBe("/help ");
    expect(
      applySlashCompletion("/he", { text: "/help", display: "/help", meta: "查看命令帮助" }),
    ).toBe("/help ");
    expect(
      applySlashCompletion("/help", { text: "help", display: "help", meta: "查看命令帮助" }),
    ).toBe("/help");
    expect(
      applySlashCompletion("/model cl", {
        text: "claude-sonnet-4",
        display: "claude-sonnet-4",
        meta: "Anthropic",
      }),
    ).toBe("/model claude-sonnet-4 ");
    expect(
      applySlashCompletion("/model gpt-5", { text: "gpt-5", display: "gpt-5", meta: "OpenAI" }),
    ).toBe("/model gpt-5");

    const html = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={CONNECTED_STATUS}
        initialSettings={CONNECTED_SETTINGS}
        initialComposerText="/he"
        initialSlashCompletions={[
          { text: "/help", display: "/help", meta: "列出可用斜杠命令", kind: "command" },
          { text: "/hello-skill", display: "/hello-skill", meta: "打招呼技能", kind: "skill" },
        ]}
      />,
    );
    expect(html).toContain('role="listbox"');
    expect(html).toContain('role="option"');
    expect(html).toContain("/help");
    expect(html).toContain("列出可用斜杠命令");
    expect(html).toContain("命令");
    expect(html).toContain("技能");
  });

  it("validates attachment sizes/types and renders safe thumbnails, file chips, and removal buttons", () => {
    expect(validateAttachmentFile({ name: "shot.png", type: "image/png", size: 2048 })).toEqual({
      ok: true,
      kind: "image",
      mime: "image/png",
    });
    expect(validateAttachmentFile({ name: "spec.pdf", type: "", size: 4096 })).toEqual({
      ok: true,
      kind: "pdf",
      mime: "application/pdf",
    });
    expect(validateAttachmentFile({ name: "clip.mp4", type: "video/mp4", size: 4096 })).toEqual({
      ok: true,
      kind: "media",
      mime: "video/mp4",
    });
    expect(validateAttachmentFile({ name: "empty.txt", type: "text/plain", size: 0 }).ok).toBe(
      false,
    );
    expect(
      validateAttachmentFile({
        name: "huge.png",
        type: "image/png",
        size: MAX_ATTACHMENT_BYTES + 1,
      }).ok,
    ).toBe(false);
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(2 * 1024 * 1024)).toBe("2.0 MB");

    const html = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={CONNECTED_STATUS}
        initialSettings={CONNECTED_SETTINGS}
        initialAttachments={[
          {
            id: "a1",
            name: "screenshot.png",
            mime: "image/png",
            size: 120_000,
            kind: "image",
            previewUrl: "blob:https://local/shot-1",
          },
          {
            id: "a2",
            name: "unsafe.png",
            mime: "image/png",
            size: 4096,
            kind: "image",
            previewUrl: "javascript:alert(1)",
          },
          {
            id: "a3",
            name: "report.pdf",
            mime: "application/pdf",
            size: 262_144,
            kind: "pdf",
          },
        ]}
      />,
    );
    expect(html).toContain('aria-label="添加附件"');
    expect(html).toContain('src="blob:https://local/shot-1"');
    expect(html).not.toContain("javascript:alert(1)");
    expect(html).toContain("report.pdf");
    expect(html).toContain("PDF");
    expect(html).toContain('aria-label="移除附件 screenshot.png"');
    expect(html).toContain('aria-label="移除附件 report.pdf"');

    // Inline staged text attachments (without path) are preserved in wire prompt text.
    expect(
      buildPromptTextWithAttachments("请帮我总结", [
        {
          id: "t1",
          name: "notes.txt",
          mime: "text/plain",
          kind: "file",
          inlineText: "@file:notes.txt\n关键内容",
        },
        {
          id: "i1",
          name: "shot.png",
          mime: "image/png",
          kind: "image",
          path: "/tmp/shot.png",
        },
      ]),
    ).toBe("请帮我总结\n\n@file:notes.txt\n关键内容");
    expect(
      buildPromptTextWithAttachments("", [
        {
          id: "t2",
          name: "only.md",
          mime: "text/markdown",
          kind: "file",
          inlineText: "@file:only.md",
        },
      ]),
    ).toBe("@file:only.md");
  });
});

describe("Voice input, continuous voice chat mode, and Bluetooth hot-plug recovery", () => {
  const unavailableVoice: HermesVoiceState = {
    available: false,
    recording: false,
    speaking: false,
    level: 0,
    partial: "",
    remote: false,
    provider_label: null,
    fee_notice: null,
    error: "麦克风不可用，请检查设备或权限，也可以直接打字。",
    voice_mode_enabled: false,
  };

  it("never permanently disables mic button after error and never duplicates typing fallback copy", () => {
    const html = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={CONNECTED_STATUS}
        initialSettings={CONNECTED_SETTINGS}
        initialVoice={unavailableVoice}
      />,
    );

    expect(html).toContain(DEFAULT_MIC_FALLBACK_NOTICE);
    expect((html.match(/直接打字/g) ?? []).length).toBe(1);

    // The mic button MUST remain clickable so users can retry anytime.
    const micBtnMatch = html.match(/<button[^>]*aria-label="语音输入"[^>]*>/);
    expect(micBtnMatch).not.toBeNull();
    expect(micBtnMatch![0]).not.toMatch(/\bdisabled\b/);
    expect(html).toContain("语音聊天");

    // Sanitized error messages must never leak secrets or repeat typing notice.
    const secretNotice = formatVoiceFallbackNotice({
      ...unavailableVoice,
      error: "Bearer sk-secret-123 runtime error",
    });
    expect(secretNotice).not.toContain("sk-secret-123");
    expect((secretNotice?.match(/直接打字/g) ?? []).length).toBe(1);

    // Voice stop MUST NOT dispatch when startVoiceRecord failed or did not start capture.
    expect(shouldDispatchVoiceStop(false, false)).toBe(false);
    expect(shouldDispatchVoiceStop(true, false)).toBe(false);
    expect(shouldDispatchVoiceStop(false, true)).toBe(false);
    expect(shouldDispatchVoiceStop(true, true)).toBe(true);
  });

  it("renders connecting and inline reconnecting states cleanly", () => {
    const connectingHtml = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={{ ...CONNECTED_STATUS, connection_state: "connecting" }}
        initialSettings={CONNECTED_SETTINGS}
      />,
    );
    expect(connectingHtml).toContain("正在连接智能体…");
    expect(connectingHtml).not.toContain("智能体引擎未连接");

    const reconnectingHtml = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={{ ...CONNECTED_STATUS, connection_state: "reconnecting" }}
        initialSettings={CONNECTED_SETTINGS}
      />,
    );
    expect(reconnectingHtml).toContain("与 Hermes 暂时断开，正在自动重连…");
    expect(reconnectingHtml).toContain('aria-label="语音输入"');
  });

  it("renders inline dictation strip for recording and transcribing phases", () => {
    const recHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{
          ...unavailableVoice,
          available: true,
          error: null,
          recording: true,
          phase: "recording",
          elapsed_ms: 12_400,
          level: 0.6,
        }}
        onDictationStart={vi.fn()}
        onDictationFinish={vi.fn()}
        onDictationCancel={vi.fn()}
      />,
    );
    expect(recHtml).toContain("chat-dictation-strip");
    expect(recHtml).toContain("0:12");
    expect(recHtml).toContain("取消");
    expect(recHtml).toContain("完成");

    const trHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{
          ...unavailableVoice,
          available: true,
          error: null,
          phase: "transcribing",
          elapsed_ms: 12_400,
        }}
        onDictationStart={vi.fn()}
        onDictationFinish={vi.fn()}
        onDictationCancel={vi.fn()}
      />,
    );
    expect(trHtml).toContain("正在识别语音…");
    expect(trHtml).toContain("识别中…");
  });

  it("renders dedicated Voice Chat dock across listening, capturing, thinking, speaking, muted, and fallback states", () => {
    const cases: Array<{ patch: Partial<HermesVoiceState>; expectText: string[] }> = [
      { patch: { phase: "listening" }, expectText: ["正在聆听…", "静音", "切回打字", "结束语音"] },
      { patch: { phase: "capturing", recording: true }, expectText: ["正在收音…", "立即发送", "结束语音"] },
      { patch: { phase: "thinking" }, expectText: ["正在思考回答…", "停止思考", "结束语音"] },
      {
        patch: {
          phase: "speaking",
          speaking: true,
          tts_fallback_notice: "Hermes 语音播报暂不可用，已用系统本地朗读",
        },
        expectText: ["正在播报回复…", "打断说话", "已用系统本地朗读", "结束语音"],
      },
      { patch: { phase: "listening", muted: true }, expectText: ["已静音", "取消静音"] },
    ];

    for (const c of cases) {
      const html = renderToStaticMarkup(
        <VoiceComposerBar
          value=""
          onChange={vi.fn()}
          onSubmit={vi.fn()}
          voice={{
            ...unavailableVoice,
            available: true,
            error: null,
            voice_mode_enabled: true,
            ...c.patch,
          }}
          onToggleVoiceMode={vi.fn()}
          onVoiceChatToggleMute={vi.fn()}
          onVoiceChatFlush={vi.fn()}
          onVoiceChatInterrupt={vi.fn()}
        />,
      );
      expect(html).toContain("chat-voice-dock");
      for (const expected of c.expectText) {
        expect(html).toContain(expected);
      }
    }
  });

  it("recovers automatically from mic error when a Bluetooth headset connects and handles disconnect cleanly", () => {
    const recovered = applyVoiceHotPlugState(unavailableVoice, true, null, true);
    expect(recovered.available).toBe(true);
    expect(recovered.error).toBeNull();
    expect(formatVoiceFallbackNotice(recovered)).toBeNull();

    const disconnected = applyVoiceHotPlugState(
      { ...recovered, recording: true },
      false,
      null,
      true,
    );
    expect(disconnected.recording).toBe(false);
    expect(disconnected.available).toBe(false);
    expect(formatVoiceFallbackNotice(disconnected)).toBe(DEFAULT_MIC_FALLBACK_NOTICE);
  });

  it("preserves specific speech/permission errors instead of overwriting them as mic unavailable", () => {
    const base: HermesVoiceState = {
      available: true,
      recording: false,
      speaking: false,
      level: 0,
      elapsed_ms: 0,
      partial: "",
      remote: false,
      provider_label: null,
      fee_notice: null,
      error: null,
      voice_mode_enabled: false,
    };

    for (const msg of [
      "未识别到清晰人声，请靠近些再试一次。",
      "未检测到清晰人声，请靠近麦克风重试。",
      "未获得麦克风权限，请在系统隐私设置中允许使用麦克风。",
    ]) {
      const notice = formatVoiceFallbackNotice({ ...base, error: msg });
      expect(notice).not.toBe(DEFAULT_MIC_FALLBACK_NOTICE);
      expect(notice).toContain(msg.replace(/。$/, ""));
    }

    // In continuous Voice Chat mode, transient empty-transcript feedback stays concise.
    expect(
      formatVoiceFallbackNotice({
        ...base,
        voice_mode_enabled: true,
        error: "未识别到清晰人声，请再说一次。",
      }),
    ).toBe("未识别到清晰人声，请再说一次。");

    // Genuine missing/unavailable device errors still show the standard fallback copy.
    expect(
      formatVoiceFallbackNotice({
        ...base,
        error: "NotFoundError: no audio input device",
      }),
    ).toBe(DEFAULT_MIC_FALLBACK_NOTICE);
    expect(
      formatVoiceFallbackNotice({
        ...base,
        error: "麦克风暂时不可用，请检查设备连接后重试。",
      }),
    ).toBe(DEFAULT_MIC_FALLBACK_NOTICE);
  });

  it("preserves live recording/voice-chat phase when devicechange returns read-only backend disclosure", () => {
    const activeRecording: HermesVoiceState = {
      available: true,
      recording: true,
      speaking: false,
      phase: "recording",
      voice_mode_enabled: false,
      level: 0.42,
      elapsed_ms: 1800,
      partial: "",
      remote: false,
      provider_label: "local",
      fee_notice: null,
      stt_language: "en",
      error: null,
    };
    const backendDisclosure: HermesVoiceState = {
      available: true,
      recording: false,
      speaking: false,
      phase: "idle",
      voice_mode_enabled: false,
      level: 0,
      elapsed_ms: 0,
      partial: "",
      remote: true,
      provider_label: "local / edge:zh-CN-XiaoxiaoNeural",
      fee_notice: "远程计费提示",
      stt_language: "zh",
      error: null,
    };
    const merged = applyVoiceHotPlugState(activeRecording, true, backendDisclosure, true);
    expect(merged.recording).toBe(true);
    expect(merged.phase).toBe("recording");
    expect(merged.level).toBe(0.42);
    expect(merged.elapsed_ms).toBe(1800);
    expect(merged.remote).toBe(true);
    expect(merged.stt_language).toBe("zh");
    expect(merged.provider_label).toBe("local / edge:zh-CN-XiaoxiaoNeural");
  });

  it("renders starting dictation state with disabled 完成 button and hides ghost empty assistant bubbles", () => {
    const startingHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{
          available: true,
          recording: false,
          speaking: false,
          phase: "starting",
          voice_mode_enabled: false,
          level: 0,
          elapsed_ms: 0,
          partial: "",
          remote: false,
          provider_label: "local",
          fee_notice: null,
          error: null,
        }}
        onDictationStart={vi.fn()}
        onDictationFinish={vi.fn()}
        onDictationCancel={vi.fn()}
      />,
    );
    expect(startingHtml).toContain("正在开启麦克风…");
    expect(startingHtml).toMatch(/<button[^>]*disabled[^>]*>准备中…<\/button>/);
    expect(startingHtml).toMatch(/<button type="button">取消<\/button>/);

    const streamHtml = renderToStaticMarkup(
      <Spotlight
        pet="pikachu"
        initialStatus={CONNECTED_STATUS}
        initialSettings={CONNECTED_SETTINGS}
        initialMessages={[
          { id: "m-empty-done", role: "assistant", content: "", created_at: 1, streaming: false },
          { id: "m-empty-stream", role: "assistant", content: "", created_at: 2, streaming: true },
          { id: "m-ok", role: "assistant", content: "皮卡你好", created_at: 3, streaming: false },
        ]}
      />,
    );
    expect(streamHtml).not.toContain("（空回复）");
    expect(streamHtml).toContain("正在思考…");
    expect(streamHtml).toContain("皮卡你好");
  });

  it("probes audioinput devices (including pre-permission unlabeled entries) and watches devicechange", async () => {
    const listeners = new Set<() => void>();
    const enumerateDevices = vi
      .fn()
      .mockResolvedValueOnce([{ kind: "audiooutput", deviceId: "out-1", label: "Speaker" }])
      .mockResolvedValueOnce([{ kind: "audioinput", deviceId: "", label: "" }]);

    vi.stubGlobal("navigator", {
      mediaDevices: {
        enumerateDevices,
        addEventListener: (_event: string, fn: () => void) => listeners.add(fn),
        removeEventListener: (_event: string, fn: () => void) => listeners.delete(fn),
      },
    });

    expect(await probeAudioInputAvailable()).toBe(false);
    expect(await probeAudioInputAvailable()).toBe(true);

    const onChange = vi.fn();
    const stop = watchAudioDeviceChanges(onChange);
    expect(listeners.size).toBe(1);
    for (const fn of listeners) fn();
    expect(onChange).toHaveBeenCalledOnce();
    stop();
    expect(listeners.size).toBe(0);
  });
});

describe("Shared primitives safety and companion art", () => {
  it("sanitizes approval details and stream errors without dangerouslySetInnerHTML", () => {
    const approvalHtml = renderToStaticMarkup(
      <ApprovalCard
        request={{
          request_id: "sec-1",
          kind: "secret",
          command: "echo <script>alert(1)</script>",
          description: "输入一次性凭证",
          path: null,
          host: null,
          risk: "critical",
          choices: [],
        }}
        onRespond={vi.fn()}
      />,
    );
    expect(approvalHtml).toContain('type="password"');
    expect(approvalHtml).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(approvalHtml).not.toContain("<script>");

    const streamHtml = renderToStaticMarkup(
      <MessageStreamView
        messages={[
          {
            id: "e1",
            role: "assistant",
            content: "",
            created_at: 1000,
            error: "Bearer sk-secret-token /home/user/.hermes",
          },
        ]}
      />,
    );
    expect(streamHtml).toContain("回复生成失败，请稍后重试。");
    expect(streamHtml).not.toContain("sk-secret-token");
    expect(streamHtml).not.toContain("/home/user");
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
});

describe("measureSpotlightDesiredHeight", () => {
  it("measures full natural height of .chat-stream even when .spot-stream-wrap is viewport-capped", () => {
    const styles = new Map<object, Record<string, string>>();
    vi.stubGlobal("getComputedStyle", (el: object) => styles.get(el) ?? {});

    const head = {
      classList: { contains: () => false },
      scrollHeight: 32,
      getBoundingClientRect: () => ({ height: 32 }),
    };
    const stream = {
      scrollHeight: 540,
      getBoundingClientRect: () => ({ height: 112 }),
    };
    const wrap = {
      classList: { contains: (cls: string) => cls === "spot-stream-wrap" },
      scrollHeight: 120,
      getBoundingClientRect: () => ({ height: 120 }),
      querySelector: (sel: string) => (sel === ".chat-stream" ? stream : null),
    };
    const composer = {
      classList: { contains: () => false },
      scrollHeight: 54,
      getBoundingClientRect: () => ({ height: 54 }),
    };
    const root = {
      children: [head, wrap, composer],
      scrollHeight: 240,
      getBoundingClientRect: () => ({ height: 240 }),
    };

    styles.set(root, {
      paddingTop: "10px",
      paddingBottom: "12px",
      borderTopWidth: "1px",
      borderBottomWidth: "1px",
      rowGap: "8px",
      gap: "8px",
    });
    styles.set(wrap, {
      paddingTop: "4px",
      paddingBottom: "0px",
      borderTopWidth: "1px",
      borderBottomWidth: "0px",
    });

    // padBorder (10+12+1+1 = 24) + head (32) + gap (8) + wrapExtra (5) + stream (540) + gap (8) + composer (54) = 671
    expect(measureSpotlightDesiredHeight(root as unknown as HTMLElement)).toBe(671);
  });

  it("includes child vertical margins so stray margins cannot under-measure height", () => {
    const styles = new Map<object, Record<string, string>>();
    vi.stubGlobal("getComputedStyle", (el: object) => styles.get(el) ?? {});

    const head = {
      classList: { contains: () => false },
      scrollHeight: 32,
      getBoundingClientRect: () => ({ height: 32 }),
    };
    const errorNote = {
      classList: { contains: () => false },
      scrollHeight: 20,
      getBoundingClientRect: () => ({ height: 20 }),
    };
    const root = {
      children: [head, errorNote],
      scrollHeight: 80,
      getBoundingClientRect: () => ({ height: 80 }),
    };
    styles.set(root, {
      paddingTop: "10px",
      paddingBottom: "12px",
      borderTopWidth: "1px",
      borderBottomWidth: "1px",
      rowGap: "8px",
      gap: "8px",
    });
    styles.set(head, { marginTop: "0px", marginBottom: "24px" });
    styles.set(errorNote, { marginTop: "12px", marginBottom: "4px" });

    // padBorder (24) + head (32 + 24) + gap (8) + errorNote (20 + 12 + 4) = 124
    expect(measureSpotlightDesiredHeight(root as unknown as HTMLElement)).toBe(124);
  });

  it("controls native window drag initiation safely across buttons and header", () => {
    const headerBlank = { closest: () => null } as unknown as EventTarget;
    const buttonChild = {
      closest: (sel: string) => (sel.includes("button") ? {} : null),
    } as unknown as EventTarget;
    const textareaChild = {
      closest: (sel: string) => (sel.includes("textarea") ? {} : null),
    } as unknown as EventTarget;

    expect(shouldStartSpotlightDrag(headerBlank, 0)).toBe(true);
    expect(shouldStartSpotlightDrag(headerBlank, 2)).toBe(false);
    expect(shouldStartSpotlightDrag(buttonChild, 0)).toBe(false);
    expect(shouldStartSpotlightDrag(textareaChild, 0)).toBe(false);
  });

  it("persists local clear cutoffs by row_id and unindexed tail fingerprint", () => {
    const durableRaw = [
      { id: "row-10", row_id: 10, role: "user" as const, content: "旧问题", created_at: 1000 },
      { id: "row-11", row_id: 11, role: "assistant" as const, content: "旧回答", created_at: 2000 },
    ];
    const cutoff = buildSpotlightClearCutoff(null, durableRaw, durableRaw, 5000);
    expect(cutoff.maxRowId).toBe(11);
    expect(cutoff.hadUnindexedTail).toBe(false);
    // Reopening with identical history keeps it empty.
    expect(filterClearedSpotlightMessages(durableRaw, cutoff)).toEqual([]);
    // New message with row_id > 11 shows cleanly while older rows stay hidden.
    const withNew = [
      ...durableRaw,
      { id: "row-12", row_id: 12, role: "user" as const, content: "新问题", created_at: 6000 },
    ];
    expect(filterClearedSpotlightMessages(withNew, cutoff).map((m) => m.content)).toEqual(["新问题"]);

    // Unindexed / mock fallback uses tail fingerprint + hiddenCount + timestamp cutoff.
    const unindexed = [
      { id: "u-live", role: "user" as const, content: "刚才那句", created_at: 4000 },
      { id: "a-live", role: "assistant" as const, content: "刚才回复", created_at: 4500 },
    ];
    const unindexedCutoff = buildSpotlightClearCutoff(null, [], unindexed, 5000);
    expect(unindexedCutoff.maxRowId).toBeNull();
    expect(unindexedCutoff.hadUnindexedTail).toBe(true);
    expect(unindexedCutoff.tailFingerprint).toEqual({ role: "assistant", content: "刚才回复" });
    const rehydrated = [
      { id: "row-a", role: "user" as const, content: "刚才那句", created_at: 4000 },
      { id: "row-b", role: "assistant" as const, content: "刚才回复", created_at: 4500 },
      { id: "row-c", role: "user" as const, content: "清空后的新话", created_at: 8000 },
    ];
    expect(filterClearedSpotlightMessages(rehydrated, unindexedCutoff).map((m) => m.content)).toEqual([
      "清空后的新话",
    ]);
  });

  it("measures disconnected .spot-bar layout and falls back safely for an empty root", () => {
    const styles = new Map<object, Record<string, string>>();
    vi.stubGlobal("getComputedStyle", (el: object) => styles.get(el) ?? {});

    const bar = {
      classList: { contains: () => false },
      scrollHeight: 74,
      getBoundingClientRect: () => ({ height: 74 }),
    };
    const disconnectedRoot = {
      children: [bar],
      scrollHeight: 98,
      getBoundingClientRect: () => ({ height: 98 }),
    };
    styles.set(disconnectedRoot, {
      paddingTop: "10px",
      paddingBottom: "12px",
      borderTopWidth: "1px",
      borderBottomWidth: "1px",
      rowGap: "0px",
      gap: "0px",
    });
    expect(measureSpotlightDesiredHeight(disconnectedRoot as unknown as HTMLElement)).toBe(98);

    const emptyRoot = {
      children: [],
      scrollHeight: 88,
      getBoundingClientRect: () => ({ height: 90.2 }),
    };
    styles.set(emptyRoot, {
      paddingTop: "10px",
      paddingBottom: "12px",
      borderTopWidth: "1px",
      borderBottomWidth: "1px",
    });
    expect(measureSpotlightDesiredHeight(emptyRoot as unknown as HTMLElement)).toBe(91);
  });

  it("plans regenerate using the preceding user message row_id instead of the assistant row_id", () => {
    const plan = planRegenerate(
      [
        { id: "u-1", role: "user", content: "第一句", row_id: 41, created_at: 1 },
        { id: "a-1", role: "assistant", content: "回复一", row_id: 42, created_at: 2 },
        { id: "u-2", role: "user", content: "hi", row_id: 50, created_at: 3 },
        { id: "a-2", role: "assistant", content: "搭档嗨呀", row_id: 51, created_at: 4 },
      ],
      "a-2",
    );
    expect(plan).not.toBeNull();
    expect(plan?.promptText).toBe("hi");
    expect(plan?.rowId).toBe(50);
    expect(plan?.sliced.map((m) => m.id)).toEqual(["u-1", "a-1", "u-2"]);
  });

  it("shows synthesizing label while speaking is pending and surfaces fallback notice in text mode", () => {
    const pendingHtml = renderToStaticMarkup(
      <MessageStreamView
        messages={[
          { id: "u-1", role: "user", content: "你好", created_at: 1 },
          { id: "a-1", role: "assistant", content: "你好呀", created_at: 2 },
        ]}
        speakingMessageId="a-1"
        speakingPending
        onSpeak={vi.fn()}
        onStopSpeaking={vi.fn()}
      />,
    );
    expect(pendingHtml).toContain("合成中…");

    const playingHtml = renderToStaticMarkup(
      <MessageStreamView
        messages={[
          { id: "u-1", role: "user", content: "你好", created_at: 1 },
          { id: "a-1", role: "assistant", content: "你好呀", created_at: 2 },
        ]}
        speakingMessageId="a-1"
        speakingPending={false}
        onSpeak={vi.fn()}
        onStopSpeaking={vi.fn()}
      />,
    );
    expect(playingHtml).toContain("停止朗读");

    const composerHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{
          available: true,
          recording: false,
          speaking: false,
          level: 0,
          elapsed_ms: 0,
          partial: "",
          remote: false,
          provider_label: null,
          fee_notice: null,
          error: null,
          voice_mode_enabled: false,
          tts_fallback_notice: "Hermes 语音播报暂不可用，已用系统本地朗读",
        }}
      />,
    );
    expect(composerHtml).toContain("Hermes 语音播报暂不可用，已用系统本地朗读");
  });
});
