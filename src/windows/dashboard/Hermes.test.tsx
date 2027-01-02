import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_HERMES_SETTINGS,
  type HermesHubApi,
  type HermesPersonaMemory,
  type HermesProfile,
  type HermesSettings,
  type HermesStatus,
} from "../shared/hermesTypes";
import { decodeProfileSlug, formatHermesVersion, friendlyProfileName, Hermes } from "./Hermes";

const PROFILES: HermesProfile[] = [
  {
    name: "default",
    display_name: "默认",
    model: "claude-sonnet-4",
    provider: "anthropic",
    description: "通用助手",
    skill_count: 5,
    is_default: true,
    has_soul: true,
    last_session_preview: "昨天整理了待办",
  },
  {
    name: "u76ae-u5361-u4e18",
    display_name: "皮卡丘",
    model: "gpt-5",
    provider: "openai",
    description: "活泼桌面伙伴",
    skill_count: 8,
    is_default: false,
    has_soul: true,
    last_session_preview: "刚刚聊完 Rust",
  },
];

const PERSONA: HermesPersonaMemory = {
  profile: "u76ae-u5361-u4e18",
  soul_markdown: "# 皮卡丘\n元气满满地回应。",
  memory_markdown: "- 用户偏好简短回答",
  user_markdown: "- 使用中文交流",
  memory_provider: "hermes-builtin",
};

function mockApi(): HermesHubApi {
  return {
    getStatus: vi.fn(),
    probe: vi.fn(),
    getSettings: vi.fn(),
    saveSettings: vi.fn(),
    listProfiles: vi.fn(),
    createProfile: vi.fn(),
    getPersonaMemory: vi.fn(),
    saveSoulMarkdown: vi.fn(),
    resetProfileMemory: vi.fn(),
  };
}

describe("Hermes dashboard hub", () => {
  it("renders default OFF gate with install hint when Hermes is not installed", () => {
    const status: HermesStatus = {
      enabled: false,
      installed: false,
      version: null,
      gateway_state: "not_installed",
      connection_state: "disconnected",
      active_profile: null,
      error: null,
      mcp_bridge_running: false,
    };

    const html = renderToStaticMarkup(
      <Hermes api={mockApi()} initialStatus={status} initialSettings={DEFAULT_HERMES_SETTINGS} />,
    );
    expect(html).toContain("默认关闭：不开启智能体时仅使用轻量桌宠与提醒");
    expect(html).toContain("检测本机 Hermes");
    expect(html).toContain("未在本机检测到 Hermes CLI");
    expect(html).toMatch(/<button[^>]*disabled[^>]*>开启并接入<\/button>/);
    expect(html).not.toContain("宝可梦智能体");
    expect(html).not.toContain("人格与记忆（由 Hermes 管理）");
  });

  it("enables the connect CTA when Hermes is installed while OFF", () => {
    const status: HermesStatus = {
      enabled: false,
      installed: true,
      version: "1.1.2",
      gateway_state: "running",
      connection_state: "disconnected",
      active_profile: "default",
      error: null,
      mcp_bridge_running: false,
    };

    const html = renderToStaticMarkup(
      <Hermes api={mockApi()} initialStatus={status} initialSettings={DEFAULT_HERMES_SETTINGS} />,
    );
    expect(html).toContain("v1.1.2");
    expect(html).toContain("已安装");
    expect(html).toContain("运行中");
    expect(html).not.toMatch(/<button[^>]*disabled[^>]*>开启并接入<\/button>/);
  });

  it("reports disconnected errors honestly when enabled without connection", () => {
    const status: HermesStatus = {
      enabled: true,
      installed: true,
      version: "1.1.2",
      gateway_state: "error",
      connection_state: "error",
      active_profile: "default",
      error: "Bearer sk-secret-should-never-leak",
      mcp_bridge_running: false,
    };
    const api = { ...mockApi(), connect: vi.fn() };

    const html = renderToStaticMarkup(
      <Hermes
        api={api}
        initialStatus={status}
        initialSettings={{ ...DEFAULT_HERMES_SETTINGS, enabled: true }}
      />,
    );
    expect(html).toContain("尚未连接到 Hermes 网关，请检查网关状态。");
    expect(html).toContain("重试连接");
    expect(html).not.toContain("sk-secret-should-never-leak");
    expect(html).not.toContain("宝可梦智能体");
  });

  it("renders pet bindings, persona/memory editor, and voice/MCP preferences when connected", () => {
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
    const settings: HermesSettings = {
      enabled: true,
      pet_profiles: { pikachu: "u76ae-u5361-u4e18", gengar: "default", maple: "default" },
      voice_auto_send: false,
      voice_auto_tts: true,
      voice_remote_disclosed: false,
      mcp_bridge_enabled: true,
    };

    const html = renderToStaticMarkup(
      <Hermes
        api={mockApi()}
        initialStatus={status}
        initialSettings={settings}
        initialProfiles={PROFILES}
        initialPersona={PERSONA}
        onOpenChat={vi.fn()}
      />,
    );

    expect(html).toContain("唤起快捷对话");
    expect(html).not.toContain("打开对话窗口");
    expect(html).toContain("宝可梦智能体");
    expect(html).not.toContain("宠物智能体绑定");
    expect(html).toContain("皮卡丘智能体");
    expect(html).toContain("耿鬼智能体");
    expect(html).not.toContain("枫糖");
    expect(html).not.toContain('data-pet="maple"');
    expect(html).toContain(">皮卡丘<");
    expect(html).toContain(">默认<");
    expect(html).not.toContain("皮卡丘 (u76ae-u5361-u4e18)");
    expect(html).not.toContain("默认 (default)");
    expect(html).toContain("新建智能体");

    expect(html).toContain("人格与记忆（由 Hermes 管理）");
    expect(html).toContain("hermes-builtin");
    expect(html).toMatch(/<button[^>]*aria-expanded="false"[^>]*>SOUL\.md（人格设定）/);
    expect(html).toMatch(/<button[^>]*aria-expanded="false"[^>]*>MEMORY\.md（长期记忆，只读）/);
    expect(html).toMatch(/<button[^>]*aria-expanded="false"[^>]*>USER\.md（用户画像，只读）/);
    expect(html).not.toContain('aria-expanded="true"');
    expect(html).toContain("# 皮卡丘\n元气满满地回应。");
    expect(html).toContain("- 用户偏好简短回答");
    expect(html).toContain("- 使用中文交流");
    expect(html).toContain("保存 SOUL.md");
    expect(html).toContain("重置内置记忆");

    expect(html).toContain("语音与交互偏好");
    expect(html).toContain("语音识别语言（Hermes STT）");
    expect(html).toContain("中文");
    expect(html).toContain("自动");
    expect(html).toContain("英文");
    expect(html).toContain("先填入输入框编辑");
    expect(html).toContain("识别后直接发送");
    expect(html).toContain("自动朗读回答");
    expect(html).toContain("允许 Hermes 对话操控桌宠提醒与切宠（本地 MCP）");
    expect(html).not.toContain('type="password"');
  });

  it("normalizes version prefixes without duplicating v", () => {
    expect(formatHermesVersion("1.1.2")).toBe("v1.1.2");
    expect(formatHermesVersion("v1.1.2")).toBe("v1.1.2");
    expect(formatHermesVersion("V2.0.0")).toBe("v2.0.0");

    const html = renderToStaticMarkup(
      <Hermes
        api={mockApi()}
        initialStatus={{
          enabled: false,
          installed: true,
          version: "v1.1.2",
          gateway_state: "running",
          connection_state: "disconnected",
          active_profile: "default",
          error: null,
          mcp_bridge_running: false,
        }}
        initialSettings={DEFAULT_HERMES_SETTINGS}
      />,
    );
    expect(html).toContain(">v1.1.2<");
    expect(html).not.toContain("vv1.1.2");
  });

  it("formats human-friendly profile names without exposing raw slugs", () => {
    expect(decodeProfileSlug("default")).toBe("默认智能体");
    expect(decodeProfileSlug("u76ae-u5361-u4e18")).toBe("皮卡丘");
    expect(decodeProfileSlug("u803f-u9b3c")).toBe("耿鬼");
    expect(decodeProfileSlug("coding-helper")).toBe("coding-helper");
    expect(decodeProfileSlug("ud800-udfff")).toBe("ud800-udfff");

    expect(friendlyProfileName({ name: "default", display_name: "" })).toBe("默认智能体");
    expect(friendlyProfileName({ name: "default", display_name: "default" })).toBe("默认智能体");
    expect(friendlyProfileName({ name: "u76ae-u5361-u4e18", display_name: "" })).toBe("皮卡丘");
    expect(friendlyProfileName({ name: "u76ae-u5361-u4e18", display_name: "u76ae-u5361-u4e18" })).toBe(
      "皮卡丘",
    );
    expect(friendlyProfileName({ name: "u76ae-u5361-u4e18", display_name: "皮卡丘" })).toBe("皮卡丘");
    expect(friendlyProfileName({ name: "coding-helper", display_name: "代码助手" })).toBe("代码助手");
    expect(friendlyProfileName({ name: "coding-helper", display_name: "" })).toBe("coding-helper");
  });

  it("warns when Hermes STT language is forced to English and enables language switcher", () => {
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
    const settings: HermesSettings = {
      ...DEFAULT_HERMES_SETTINGS,
      enabled: true,
      pet_profiles: { pikachu: "u76ae-u5361-u4e18" },
    };
    const setVoiceLanguage = vi.fn();
    const html = renderToStaticMarkup(
      <Hermes
        api={{ ...mockApi(), setVoiceLanguage }}
        initialStatus={status}
        initialSettings={settings}
        initialProfiles={PROFILES}
        initialPersona={PERSONA}
        initialVoiceState={{
          available: true,
          recording: false,
          speaking: false,
          level: 0,
          partial: "",
          remote: false,
          provider_label: "local",
          fee_notice: null,
          stt_language: "en",
          error: null,
        }}
      />,
    );
    expect(html).toContain("当前仅英文");
    expect(html).toMatch(/<button[^>]*aria-pressed="true"[^>]*>英文<\/button>/);
  });

  it("renders STT enable/model/idle-unload controls and hides local TTS card when not installed", () => {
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
    const settings: HermesSettings = {
      ...DEFAULT_HERMES_SETTINGS,
      enabled: true,
      pet_profiles: { pikachu: "u76ae-u5361-u4e18" },
    };
    const html = renderToStaticMarkup(
      <Hermes
        api={{ ...mockApi(), setSttConfig: vi.fn() }}
        initialStatus={status}
        initialSettings={settings}
        initialProfiles={PROFILES}
        initialPersona={PERSONA}
        initialVoiceState={{
          available: true,
          recording: false,
          speaking: false,
          level: 0,
          partial: "",
          remote: false,
          provider_label: "local",
          fee_notice: null,
          stt_enabled: true,
          stt_provider: "local",
          stt_language: "zh",
          stt_local_model: "turbo",
          stt_idle_unload_seconds: 300,
          error: null,
        }}
        initialLocalTts={{
          installed: false,
          running: false,
          ready: false,
          autostart: false,
          autostart_supported: true,
          model: null,
          device: null,
          voices: [],
          vram_allocated_mb: null,
          error: null,
        }}
      />,
    );
    expect(html).toContain("启用语音识别（语音输入 / 语音聊天）");
    expect(html).toContain("本地语音识别模型（Hermes STT）");
    expect(html).toMatch(/<option[^>]*value="turbo"[^>]*selected=""[^>]*>/);
    expect(html).toContain("识别模型显存自动释放");
    expect(html).toMatch(/<button[^>]*aria-pressed="true"[^>]*>5 分钟<\/button>/);
    expect(html).not.toContain("本地语音合成服务");
  });

  it("renders local TTS start/stop and autostart card even when Hermes is OFF", () => {
    const status: HermesStatus = {
      enabled: false,
      installed: true,
      version: "1.1.2",
      gateway_state: "running",
      connection_state: "disconnected",
      active_profile: null,
      error: null,
      mcp_bridge_running: false,
    };
    const html = renderToStaticMarkup(
      <Hermes
        api={{
          ...mockApi(),
          getLocalTtsStatus: vi.fn(),
          startLocalTts: vi.fn(),
          stopLocalTts: vi.fn(),
          setLocalTtsAutostart: vi.fn(),
        }}
        initialStatus={status}
        initialSettings={DEFAULT_HERMES_SETTINGS}
        initialLocalTts={{
          installed: true,
          running: true,
          ready: true,
          autostart: true,
          autostart_supported: true,
          model: "Qwen/Qwen3-TTS-12Hz-1.7B-Base",
          device: "cuda",
          voices: ["pikachu", "gengar"],
          vram_allocated_mb: 4341.6,
          error: null,
        }}
      />,
    );
    expect(html).toContain("本地语音合成服务");
    expect(html).toContain("运行中");
    expect(html).toContain("显存约 4.2 GB");
    expect(html).toContain("停止服务");
    expect(html).toContain("开机自动启动本地语音合成服务");
  });
});
