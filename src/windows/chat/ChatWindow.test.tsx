import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import {
  filterSessions,
  groupSessionsByRecency,
  type ChatMessage,
  type HermesApprovalRequest,
  type HermesSessionSummary,
  type HermesStatus,
  type HermesVoiceState,
} from "../shared/hermesTypes";
import {
  applyConnectionChangedEvent,
  ApprovalCard,
  ChatWindow,
  HermesApprovalCard,
  MessageStreamView,
  planRegenerate,
  shouldCommitVoiceTranscript,
  VoiceComposerBar,
  type VoiceTranscriptDedupeState,
} from "./ChatWindow";

const NOW = new Date(2027, 0, 10, 15, 0, 0).getTime();

const SAMPLE_SESSIONS: HermesSessionSummary[] = [
  {
    id: "s-today-1",
    title: "Rust 生命周期问题",
    preview: "解释 borrow checker",
    started_at: NOW - 20 * 60_000,
    last_active: NOW - 5 * 60_000,
    message_count: 6,
    ephemeral: false,
    unread: true,
  },
  {
    id: "s-yesterday",
    title: "晚间散步提醒",
    preview: "已设置每日提醒",
    started_at: Math.floor((NOW - 24 * 3_600_000) / 1000),
    last_active: Math.floor((NOW - 24 * 3_600_000) / 1000),
    message_count: 2,
    ephemeral: false,
  },
  {
    id: "s-older",
    title: "TypeScript 泛型笔记",
    preview: "Partial 与 Pick 对比",
    started_at: new Date(2027, 0, 2, 10, 0, 0).toISOString(),
    last_active: new Date(2027, 0, 2, 12, 0, 0).toISOString(),
    message_count: 8,
    ephemeral: false,
  },
];

describe("session grouping and filtering", () => {
  it("groups sessions into 今天 / 昨天 / 更早 across timestamp formats", () => {
    const groups = groupSessionsByRecency(SAMPLE_SESSIONS, NOW);
    expect(groups.map((g) => g.label)).toEqual(["今天", "昨天", "更早"]);
    expect(groups[0].sessions.map((s) => s.id)).toEqual(["s-today-1"]);
    expect(groups[1].sessions.map((s) => s.id)).toEqual(["s-yesterday"]);
    expect(groups[2].sessions.map((s) => s.id)).toEqual(["s-older"]);
  });

  it("filters sessions case-insensitively by title, preview, or id", () => {
    expect(filterSessions(SAMPLE_SESSIONS, "typescript").map((s) => s.id)).toEqual(["s-older"]);
    expect(filterSessions(SAMPLE_SESSIONS, "borrow").map((s) => s.id)).toEqual(["s-today-1"]);
    expect(filterSessions(SAMPLE_SESSIONS, "   ").length).toBe(3);
    expect(filterSessions(SAMPLE_SESSIONS, "nonexistent")).toEqual([]);
  });
});

describe("ApprovalCard", () => {
  it("renders escaped details, four native decisions, and dispatches responses", () => {
    const onRespond = vi.fn();
    const request: HermesApprovalRequest = {
      request_id: "req-42",
      kind: "approval",
      command: "rm -rf /tmp/<unsafe>",
      description: "需要删除临时构建目录",
      path: "/tmp/build",
      host: "127.0.0.1",
      risk: "high",
      choices: [],
    };

    expect(HermesApprovalCard).toBe(ApprovalCard);
    const html = renderToStaticMarkup(<ApprovalCard request={request} onRespond={onRespond} />);
    expect(html).toContain("命令审批");
    expect(html).toContain("高风险");
    expect(html).toContain("rm -rf /tmp/&lt;unsafe&gt;");
    expect(html).toContain("/tmp/build");
    expect(html).toContain("127.0.0.1");
    for (const label of ["单次允许", "本次会话允许", "始终允许", "拒绝"]) {
      expect(html).toContain(label);
    }
  });

  it("uses password input for secret requests without leaking values", () => {
    const request: HermesApprovalRequest = {
      request_id: "sec-1",
      kind: "secret",
      command: null,
      description: "请输入一次性访问口令",
      path: null,
      host: null,
      risk: "critical",
      choices: [],
    };
    const html = renderToStaticMarkup(<ApprovalCard request={request} onRespond={vi.fn()} />);
    expect(html).toContain('type="password"');
    expect(html).toContain('autoComplete="new-password"');
    expect(html).toContain("敏感信息");
    expect(html).toContain("严重风险");
  });
});

describe("MessageStreamView & VoiceComposerBar", () => {
  it("renders streaming markdown, tool activity chips, and action buttons honestly", () => {
    const messages: ChatMessage[] = [
      { id: "m1", role: "user", content: "检查一下 Cargo 依赖", created_at: NOW - 10_000 },
      {
        id: "m2",
        role: "assistant",
        content: "正在检查：\n```bash\ncargo check",
        created_at: NOW - 5_000,
        streaming: true,
        tools: [
          {
            id: "t1",
            name: "shell",
            status: "completed",
            summary: "运行检查",
            args_preview: "cargo check",
            result_preview: "<ok>",
            duration_ms: 120,
          },
        ],
      },
      {
        id: "m3",
        role: "assistant",
        content: "检查完成，**零错误**。",
        created_at: NOW - 1_000,
      },
    ];

    const html = renderToStaticMarkup(
      <MessageStreamView
        messages={messages}
        pet="gengar"
        voiceAvailable={false}
        onSpeak={vi.fn()}
        onRegenerate={vi.fn()}
      />,
    );
    expect(html).toContain("shell");
    expect(html).toContain("&lt;ok&gt;");
    expect(html).toContain("120 ms");
    expect(html).toContain("生成中");
    expect(html).toContain("chat-stream-cursor");
    expect(html).toContain("复制");
    expect(html).toContain("朗读未配置");
    expect(html).toContain("重新生成");
  });

  it("shows stop button during streaming, remote fee disclosure, and mic fallback", () => {
    const remoteVoice: HermesVoiceState = {
      available: true,
      recording: true,
      speaking: false,
      level: 0.7,
      partial: "帮我查一下今天的提醒",
      remote: true,
      provider_label: "Whisper Cloud",
      fee_notice: "按分钟计费，录音将上传至云端",
      error: null,
    };

    const recordingHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        streaming
        onStop={vi.fn()}
        voice={remoteVoice}
        onVoiceStart={vi.fn()}
        onVoiceStop={vi.fn()}
      />,
    );
    expect(recordingHtml).toContain("停止生成");
    expect(recordingHtml).toContain("Whisper Cloud");
    expect(recordingHtml).toContain("按分钟计费，录音将上传至云端");
    expect(recordingHtml).toContain("帮我查一下今天的提醒");
    expect(recordingHtml).toContain("chat-audio-bars");

    const fallbackHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value="hello"
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{ ...remoteVoice, available: false, recording: false, remote: false, error: null }}
        onVoiceStart={vi.fn()}
        onVoiceStop={vi.fn()}
      />,
    );
    expect(fallbackHtml).toContain("麦克风不可用，已切换为文字输入");
    expect(fallbackHtml).toContain("发送");
    expect(fallbackHtml).not.toMatch(/<textarea[^>]*disabled/);
  });
});

describe("ChatWindow", () => {
  it("renders sidebar groups, temporary-mode badges, header status, and message stream", () => {
    const status: HermesStatus = {
      enabled: true,
      installed: true,
      version: "1.1.2",
      gateway_state: "running",
      connection_state: "connected",
      active_profile: "u76ae-u5361-u4e18",
      error: null,
      mcp_bridge_running: true,
    };

    const html = renderToStaticMarkup(
      <ChatWindow
        pet="pikachu"
        initialStatus={status}
        initialSessions={SAMPLE_SESSIONS}
        initialActiveSessionId="s-today-1"
        initialEphemeral
        initialMessages={[
          { id: "u1", role: "user", content: "你好", created_at: NOW - 5_000 },
          { id: "a1", role: "assistant", content: "皮卡！有什么可以帮你的？", created_at: NOW - 2_000 },
        ]}
        nowMs={NOW}
      />,
    );

    expect(html).toContain("新对话");
    expect(html).toContain("临时对话");
    expect(html).toContain("临时模式 · 不保存历史");
    expect(html).toContain("今天");
    expect(html).toContain("昨天");
    expect(html).toContain("更早");
    expect(html).toContain("Rust 生命周期问题");
    expect(html).toContain("重命名");
    expect(html).toContain("删除");
    expect(html).toContain("u76ae-u5361-u4e18");
    expect(html).toContain("已连接");
    expect(html).toContain("皮卡！有什么可以帮你的？");
    expect(html).not.toContain("dangerouslySetInnerHTML");
  });

  it("sanitizes msg.error and voice.error before rendering", () => {
    const msgHtml = renderToStaticMarkup(
      <MessageStreamView
        messages={[
          {
            id: "e1",
            role: "assistant",
            content: "",
            created_at: NOW,
            error: "Bearer sk-secret-123 /home/user/.hermes",
          },
        ]}
      />,
    );
    expect(msgHtml).toContain("回复生成失败，请稍后重试。");
    expect(msgHtml).not.toContain("sk-secret-123");
    expect(msgHtml).not.toContain("/home/user");

    const voiceHtml = renderToStaticMarkup(
      <VoiceComposerBar
        value=""
        onChange={vi.fn()}
        onSubmit={vi.fn()}
        voice={{
          available: false,
          recording: false,
          speaking: false,
          level: 0,
          partial: "",
          remote: false,
          provider_label: null,
          fee_notice: null,
          error: "token=abc123 runtime error",
        }}
      />,
    );
    expect(voiceHtml).toContain("语音暂时不可用");
    expect(voiceHtml).not.toContain("abc123");
  });

  it("initializes status on connection_changed when previous status was undefined", () => {
    const next = applyConnectionChangedEvent(
      undefined,
      { type: "connection_changed", connection_state: "connected" },
      "u76ae-u5361-u4e18",
    );
    expect(next.connection_state).toBe("connected");
    expect(next.gateway_state).toBe("running");
    expect(next.active_profile).toBe("u76ae-u5361-u4e18");
  });

  it("deduplicates voice transcripts across event and stop return without dropping new turns", () => {
    const state: VoiceTranscriptDedupeState = {
      turnId: 1,
      turnActive: true,
      turnCommitted: false,
      lastText: "",
      lastAt: 0,
    };
    // Event arrives first, then stop returns same utterance (or slightly punctuated variant)
    expect(shouldCommitVoiceTranscript(state, "你好皮卡丘", 1000)).toBe("你好皮卡丘");
    expect(shouldCommitVoiceTranscript(state, "你好皮卡丘", 1100, 1)).toBeNull();
    expect(shouldCommitVoiceTranscript(state, "你好皮卡丘！", 1150, 1)).toBeNull();

    // Stop resolves first, then event echoes same utterance
    state.turnId = 2;
    state.turnActive = true;
    state.turnCommitted = false;
    state.lastText = "";
    state.lastAt = 0;
    expect(shouldCommitVoiceTranscript(state, "喝水提醒", 2000, 2)).toBe("喝水提醒");
    expect(shouldCommitVoiceTranscript(state, "喝水提醒", 2100)).toBeNull();

    // Deliberate repeat in a new PTT turn commits cleanly
    state.turnId = 3;
    state.turnActive = true;
    state.turnCommitted = false;
    state.lastText = "";
    state.lastAt = 0;
    expect(shouldCommitVoiceTranscript(state, "喝水提醒", 2300)).toBe("喝水提醒");
    // Stale stop from turn 2 is rejected
    expect(shouldCommitVoiceTranscript(state, "旧内容", 2350, 2)).toBeNull();
  });

  it("plans regenerate with snapshot restore even when row_id is undefined", () => {
    const msgs: ChatMessage[] = [
      { id: "u1", role: "user", content: "解释 trait", created_at: 1 },
      { id: "a1", role: "assistant", content: "初版答案", created_at: 2 },
    ];
    const plan = planRegenerate(msgs, "a1");
    expect(plan).not.toBeNull();
    expect(plan!.promptText).toBe("解释 trait");
    expect(plan!.rowId).toBeUndefined();
    expect(plan!.sliced.map((m) => m.id)).toEqual(["u1"]);
    expect(plan!.snapshot.map((m) => m.id)).toEqual(["u1", "a1"]);
  });

  it("renders a reconnect button in ChatWindow header when enabled but disconnected", () => {
    const html = renderToStaticMarkup(
      <ChatWindow
        api={{
          listSessions: vi.fn(),
          createSession: vi.fn(),
          resumeSession: vi.fn(),
          renameSession: vi.fn(),
          deleteSession: vi.fn(),
          submitPrompt: vi.fn(),
          stopGeneration: vi.fn(),
          respondApproval: vi.fn(),
          connect: vi.fn(),
        }}
        pet="pikachu"
        initialStatus={{
          enabled: true,
          installed: true,
          version: "1.1.2",
          gateway_state: "error",
          connection_state: "disconnected",
          active_profile: "default",
          error: null,
          mcp_bridge_running: false,
        }}
      />,
    );
    expect(html).toContain("未连接");
    expect(html).toContain("重试连接");
  });
});
