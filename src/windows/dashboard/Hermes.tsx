import { useEffect, useRef, useState, type FormEvent } from "react";
import { petLabels, visiblePets, type PetId } from "../../engine3d/types";
import { userMessage } from "../shared/errors";
import {
  connectionStateMeta,
  decodeHermesProfileSlug,
  DEFAULT_HERMES_SETTINGS,
  formatProfileLabel,
  type HermesHubApi,
  type HermesLocalTtsStatus,
  type HermesMemoryResetTarget,
  type HermesPersonaMemory,
  type HermesProfile,
  type HermesSettings,
  type HermesStatus,
  type HermesSttConfigPatch,
  type HermesSttLanguage,
  type HermesSttModel,
  type HermesVoiceState,
} from "../shared/hermesTypes";
import { PetAvatar } from "../shared/icons";
import { Confirm, Disclosure, Segments, Tag } from "./shared";

export interface HermesProps {
  api?: HermesHubApi;
  initialStatus?: HermesStatus;
  initialSettings?: HermesSettings;
  initialProfiles?: HermesProfile[];
  initialPersona?: HermesPersonaMemory | null;
  initialSelectedProfile?: string;
  initialVoiceState?: HermesVoiceState | null;
  initialLocalTts?: HermesLocalTtsStatus | null;
  onOpenChat?: () => void;
  onAnnounce?: (msg: { text: string; error?: boolean } | undefined) => void;
}

const DEFAULT_STATUS: HermesStatus = {
  enabled: false,
  installed: false,
  version: null,
  gateway_state: "unknown",
  connection_state: "disconnected",
  active_profile: null,
  error: null,
  mcp_bridge_running: false,
};

const GATEWAY_LABELS: Record<HermesStatus["gateway_state"], string> = {
  unknown: "待检测",
  not_installed: "未安装",
  stopped: "未运行",
  running: "运行中",
  error: "异常",
};

const PROFILE_NAME_PATTERN = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/;

const STT_MODEL_OPTIONS: ReadonlyArray<{ value: HermesSttModel; label: string }> = [
  { value: "tinyasr", label: "TinyASR（极速超轻，不常驻显存）" },
  { value: "tiny", label: "Whisper tiny（轻量快速）" },
  { value: "base", label: "Whisper base（基础均衡）" },
  { value: "small", label: "Whisper small（较准）" },
  { value: "medium", label: "Whisper medium（高准确度）" },
  { value: "turbo", label: "Whisper turbo（推荐 · 高准高速）" },
  { value: "large-v3", label: "Whisper large-v3（最高精度，显存占用高）" },
];

const IDLE_UNLOAD_PRESETS: readonly number[] = [0, 300, 900, 1800];
const IDLE_UNLOAD_LABELS = ["常驻", "5 分钟", "15 分钟", "30 分钟"];

function formatIdleUnloadLabel(secs: number): string {
  if (secs <= 0) return "常驻不释放";
  if (secs % 60 === 0) return `${secs / 60} 分钟`;
  return `${secs} 秒`;
}

function formatVramGb(mb: number): string {
  return `${(mb / 1024).toFixed(1)} GB`;
}

export function formatHermesVersion(version: string): string {
  const clean = version.trim().replace(/^v/i, "");
  return clean ? `v${clean}` : "";
}

export function decodeProfileSlug(slug: string): string {
  const trimmed = slug.trim();
  if (!trimmed) return "";
  if (trimmed.toLowerCase() === "default") return "默认智能体";
  return decodeHermesProfileSlug(trimmed) ?? trimmed;
}

export function friendlyProfileName(
  profile: Pick<HermesProfile, "name" | "display_name">,
): string {
  return formatProfileLabel(profile);
}

export function Hermes({
  api,
  initialStatus,
  initialSettings,
  initialProfiles = [],
  initialPersona = null,
  initialSelectedProfile,
  initialVoiceState = null,
  initialLocalTts = null,
  onOpenChat,
  onAnnounce,
}: HermesProps) {
  const [status, setStatus] = useState<HermesStatus>(initialStatus ?? DEFAULT_STATUS);
  const [settings, setSettings] = useState<HermesSettings>(
    initialSettings ?? DEFAULT_HERMES_SETTINGS,
  );
  const [profiles, setProfiles] = useState<HermesProfile[]>(initialProfiles);
  const [selectedProfile, setSelectedProfile] = useState<string>(
    initialSelectedProfile ??
      initialPersona?.profile ??
      initialStatus?.active_profile ??
      initialProfiles[0]?.name ??
      "default",
  );
  const [persona, setPersona] = useState<HermesPersonaMemory | null>(initialPersona);
  const [soulDraft, setSoulDraft] = useState<string>(initialPersona?.soul_markdown ?? "");
  const [resetTarget, setResetTarget] = useState<HermesMemoryResetTarget>("memory");
  const [busy, setBusy] = useState(false);
  const [probing, setProbing] = useState(false);
  const [savingSoul, setSavingSoul] = useState(false);
  const [savingLang, setSavingLang] = useState(false);
  const [savingStt, setSavingStt] = useState(false);
  const [voiceState, setVoiceState] = useState<HermesVoiceState | null>(initialVoiceState);
  const [localTts, setLocalTts] = useState<HermesLocalTtsStatus | null>(initialLocalTts);
  const [localTtsBusy, setLocalTtsBusy] = useState(false);
  const [localTtsAction, setLocalTtsAction] = useState<"start" | "stop" | "autostart" | "refresh" | null>(null);
  const [localError, setLocalError] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);

  // Create profile form state
  const [newName, setNewName] = useState("");
  const [newDisplayName, setNewDisplayName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newModel, setNewModel] = useState("");
  const [newProvider, setNewProvider] = useState("");
  const [formError, setFormError] = useState<string | null>(null);

  const isEnabled = settings.enabled;
  const isConnected = isEnabled && status.connection_state === "connected";
  const connMeta = connectionStateMeta[status.connection_state];
  const soulDirty = persona !== null && soulDraft !== persona.soul_markdown;
  const loadedConnectedRef = useRef(false);
  const activeProfileRef = useRef<string | undefined>(status.active_profile ?? undefined);
  activeProfileRef.current = status.active_profile ?? undefined;
  const voiceProfile = selectedProfile || status.active_profile || "default";
  const sttLanguageRaw = (voiceState?.stt_language ?? "").trim().toLowerCase();
  const sttLanguageIndex = sttLanguageRaw === "zh" ? 0 : sttLanguageRaw === "en" ? 2 : 1;
  const sttEnabled = voiceState?.stt_enabled !== false;
  const sttProviderRaw = (voiceState?.stt_provider ?? "").trim().toLowerCase();
  const isLocalStt = !sttProviderRaw || sttProviderRaw.startsWith("local") || sttProviderRaw.includes("whisper");
  const sttModel = (voiceState?.stt_local_model ?? "tinyasr").trim().toLowerCase() || "tinyasr";
  const hasKnownSttModel = STT_MODEL_OPTIONS.some((opt) => opt.value === sttModel);
  const idleUnloadSecs = voiceState?.stt_idle_unload_seconds ?? 0;
  const idleUnloadIndex = IDLE_UNLOAD_PRESETS.indexOf(idleUnloadSecs);
  const canEditSttConfig = Boolean(api?.setSttConfig);

  function notify(text: string, isError = false) {
    setFeedback(isError ? null : text);
    setLocalError(isError ? text : null);
    onAnnounce?.({ text, error: isError });
  }

  function profileLabel(name: string): string {
    const found = profiles.find((p) => p.name === name);
    return found ? friendlyProfileName(found) : decodeProfileSlug(name) || name;
  }

  async function loadConnectedData(client: HermesHubApi, preferredProfile?: string) {
    loadedConnectedRef.current = true;
    try {
      const nextProfiles = await client.listProfiles();
      setProfiles(nextProfiles);
      const chosen =
        preferredProfile && nextProfiles.some((p) => p.name === preferredProfile)
          ? preferredProfile
          : nextProfiles.find((p) => p.is_default)?.name ?? nextProfiles[0]?.name ?? "default";
      setSelectedProfile(chosen);
      if (nextProfiles.length > 0 || preferredProfile) {
        const nextPersona = await client.getPersonaMemory(chosen);
        setPersona(nextPersona);
        setSoulDraft(nextPersona.soul_markdown);
      }
    } catch (e) {
      loadedConnectedRef.current = false;
      throw e;
    }
  }

  useEffect(() => {
    if (!api) return;
    let alive = true;
    const bootstrap = async () => {
      try {
        const [nextStatus, nextSettings] = await Promise.all([api.getStatus(), api.getSettings()]);
        if (!alive) return;
        setStatus(nextStatus);
        setSettings(nextSettings);
        if (nextSettings.enabled && nextStatus.connection_state === "connected" && !loadedConnectedRef.current) {
          await loadConnectedData(api, nextStatus.active_profile ?? undefined);
        }
      } catch (e) {
        if (alive) setLocalError(userMessage(e, "无法读取 Hermes 状态，请稍后重试。"));
      }
    };
    void bootstrap();

    const unsubscribe = api.subscribe?.((event) => {
      if (event.type === "connection_changed") {
        setStatus((prev) => ({
          ...prev,
          connection_state: event.connection_state,
          gateway_state: event.gateway_state ?? prev.gateway_state,
          active_profile:
            event.active_profile !== undefined ? event.active_profile : prev.active_profile,
          mcp_bridge_running:
            event.mcp_bridge_running !== undefined
              ? event.mcp_bridge_running
              : prev.mcp_bridge_running,
          error: event.error ?? null,
        }));
      }
    });
    return () => {
      alive = false;
      unsubscribe?.();
    };
  }, [api]);

  // Reload profiles & persona whenever connection transitions to connected (e.g. via connection_changed event).
  useEffect(() => {
    if (!api) return;
    if (!isConnected) {
      loadedConnectedRef.current = false;
      return;
    }
    if (loadedConnectedRef.current) return;
    let alive = true;
    void loadConnectedData(api, activeProfileRef.current).catch((e) => {
      if (alive) setLocalError(userMessage(e, "无法加载 Hermes 智能体列表，请稍后重试。"));
    });
    return () => {
      alive = false;
    };
  }, [api, isConnected]);

  useEffect(() => {
    if (!api?.getVoiceState || !isConnected) return;
    let alive = true;
    void api
      .getVoiceState(voiceProfile)
      .then((next) => {
        if (alive) setVoiceState(next);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [api, isConnected, voiceProfile]);

  useEffect(() => {
    if (!api?.getLocalTtsStatus) return;
    let alive = true;
    void api
      .getLocalTtsStatus()
      .then((next) => {
        if (alive) setLocalTts(next);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [api]);

  async function handleProbe() {
    if (!api) return;
    setProbing(true);
    setLocalError(null);
    try {
      const next = await api.probe();
      setStatus(next);
      const ver = next.version ? ` ${formatHermesVersion(next.version)}` : "";
      notify(
        next.installed
          ? `已检测到本机 Hermes${ver}（网关：${GATEWAY_LABELS[next.gateway_state]}）。`
          : "未在本机检测到 Hermes CLI。",
      );
    } catch (e) {
      notify(userMessage(e, "检测本机 Hermes 失败。"), true);
    } finally {
      setProbing(false);
    }
  }

  async function handleToggleEnabled(nextEnabled: boolean) {
    if (!api) return;
    setBusy(true);
    setLocalError(null);
    try {
      if (nextEnabled) {
        const saved = await api.saveSettings({ ...settings, enabled: true });
        setSettings(saved);
        const currentStatus = await api.getStatus().catch(() => null);
        const nextStatus =
          currentStatus?.connection_state === "connected"
            ? currentStatus
            : api.connect
              ? await api.connect(status.active_profile ?? undefined)
              : (currentStatus ?? (await api.getStatus()));
        setStatus(nextStatus);
        if (nextStatus.connection_state === "connected") {
          await loadConnectedData(api, nextStatus.active_profile ?? undefined);
          notify("已开启并接入 Hermes。");
        } else {
          notify("已开启 Hermes，但网关暂未连接成功。", true);
        }
      } else {
        const saved = await api.saveSettings({ ...settings, enabled: false });
        setSettings(saved);
        if (api.disconnect) {
          setStatus(await api.disconnect());
        } else {
          setStatus((prev) => ({ ...prev, enabled: false, connection_state: "disconnected", mcp_bridge_running: false }));
        }
        notify("已关闭 Hermes 接入，仅保留轻量桌宠与提醒。");
      }
    } catch (e) {
      notify(userMessage(e, "切换 Hermes 状态失败。"), true);
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveVoiceLanguage(language: HermesSttLanguage) {
    if (!api?.setVoiceLanguage) return;
    setSavingLang(true);
    setLocalError(null);
    try {
      const next = await api.setVoiceLanguage(language, voiceProfile);
      setVoiceState(next);
      const label = language === "zh" ? "中文" : language === "en" ? "英文" : "自动检测";
      notify(`已将「${profileLabel(voiceProfile)}」的语音识别语言设为${label}。`);
    } catch (e) {
      notify(userMessage(e, "切换语音识别语言失败。"), true);
    } finally {
      setSavingLang(false);
    }
  }

  async function handleSaveSttConfig(patch: HermesSttConfigPatch, note: string) {
    if (!api?.setSttConfig) return;
    setSavingStt(true);
    setLocalError(null);
    try {
      const next = await api.setSttConfig(patch, voiceProfile);
      setVoiceState(next);
      notify(note);
    } catch (e) {
      notify(userMessage(e, "更新语音识别设置失败。"), true);
    } finally {
      setSavingStt(false);
    }
  }

  async function handleRefreshLocalTts() {
    if (!api?.getLocalTtsStatus) return;
    setLocalTtsBusy(true);
    setLocalTtsAction("refresh");
    setLocalError(null);
    try {
      setLocalTts(await api.getLocalTtsStatus());
    } catch (e) {
      notify(userMessage(e, "刷新本地语音合成服务状态失败。"), true);
    } finally {
      setLocalTtsBusy(false);
      setLocalTtsAction(null);
    }
  }

  async function handleStartLocalTts() {
    if (!api?.startLocalTts) return;
    setLocalTtsBusy(true);
    setLocalTtsAction("start");
    setLocalError(null);
    try {
      const next = await api.startLocalTts();
      setLocalTts(next);
      if (next.ready) {
        notify("本地语音合成服务已启动就绪。");
      } else if (next.error) {
        notify(next.error, true);
      } else {
        notify("本地语音合成服务正在后台启动，请稍后刷新状态。");
      }
    } catch (e) {
      notify(userMessage(e, "启动本地语音合成服务失败。"), true);
    } finally {
      setLocalTtsBusy(false);
      setLocalTtsAction(null);
    }
  }

  async function handleStopLocalTts() {
    if (!api?.stopLocalTts) return;
    setLocalTtsBusy(true);
    setLocalTtsAction("stop");
    setLocalError(null);
    try {
      const next = await api.stopLocalTts();
      setLocalTts(next);
      if (next.running) {
        notify(next.error || "服务进程尚未退出，请稍后刷新。", true);
      } else {
        notify("已停止本地语音合成服务并释放显存。");
      }
    } catch (e) {
      notify(userMessage(e, "停止本地语音合成服务失败。"), true);
    } finally {
      setLocalTtsBusy(false);
      setLocalTtsAction(null);
    }
  }

  async function handleToggleLocalTtsAutostart(enabled: boolean) {
    if (!api?.setLocalTtsAutostart) return;
    setLocalTtsBusy(true);
    setLocalTtsAction("autostart");
    setLocalError(null);
    try {
      const next = await api.setLocalTtsAutostart(enabled);
      setLocalTts(next);
      notify(
        enabled
          ? "已开启本地语音合成服务开机自启。"
          : "已关闭本地语音合成服务开机自启，保留已下载模型与音色。",
      );
    } catch (e) {
      notify(userMessage(e, "更新本地语音合成服务开机自启失败。"), true);
    } finally {
      setLocalTtsBusy(false);
      setLocalTtsAction(null);
    }
  }

  async function handleSaveSettings(patch: Partial<HermesSettings>, note?: string) {
    if (!api) return;
    setBusy(true);
    setLocalError(null);
    const merged: HermesSettings = { ...settings, ...patch };
    try {
      const saved = await api.saveSettings(merged);
      setSettings(saved);
      const nextStatus = await api.getStatus().catch(() => null);
      if (nextStatus) setStatus(nextStatus);
      if (note) notify(note);
    } catch (e) {
      notify(userMessage(e, "保存设置失败。"), true);
    } finally {
      setBusy(false);
    }
  }

  async function handleBindPet(petId: PetId, profileName: string) {
    const nextMap = { ...settings.pet_profiles, [petId]: profileName };
    await handleSaveSettings(
      { pet_profiles: nextMap },
      `已将${petLabels[petId]}指定为智能体「${profileLabel(profileName)}」。`,
    );
  }

  async function handleSelectPersonaProfile(profileName: string) {
    setSelectedProfile(profileName);
    if (!api) return;
    setBusy(true);
    setLocalError(null);
    try {
      const nextPersona = await api.getPersonaMemory(profileName);
      setPersona(nextPersona);
      setSoulDraft(nextPersona.soul_markdown);
    } catch (e) {
      notify(userMessage(e, "读取人格与记忆失败。"), true);
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveSoul() {
    if (!api || !selectedProfile) return;
    setSavingSoul(true);
    setLocalError(null);
    try {
      const updated = await api.saveSoulMarkdown(selectedProfile, soulDraft);
      setPersona(updated);
      setSoulDraft(updated.soul_markdown);
      notify(`已保存「${profileLabel(selectedProfile)}」的 SOUL.md。`);
    } catch (e) {
      notify(userMessage(e, "保存 SOUL.md 失败。"), true);
    } finally {
      setSavingSoul(false);
    }
  }

  async function handleResetMemory() {
    if (!api || !selectedProfile) return;
    setBusy(true);
    setLocalError(null);
    try {
      const updated = await api.resetProfileMemory(selectedProfile, resetTarget);
      setPersona(updated);
      setSoulDraft(updated.soul_markdown);
      notify(`已重置「${profileLabel(selectedProfile)}」的内置记忆。`);
    } catch (e) {
      notify(userMessage(e, "重置记忆失败。"), true);
    } finally {
      setBusy(false);
    }
  }

  async function handleCreateProfile(e: FormEvent) {
    e.preventDefault();
    setFormError(null);
    const trimmedName = newName.trim();
    if (!trimmedName) {
      setFormError("请填写智能体标识（name）。");
      return;
    }
    if (!PROFILE_NAME_PATTERN.test(trimmedName)) {
      setFormError("标识需以字母或数字开头，仅支持字母、数字、点、短横线与下划线。");
      return;
    }
    if (profiles.some((p) => p.name === trimmedName)) {
      setFormError(`智能体「${trimmedName}」已存在。`);
      return;
    }
    if (!api) return;
    setBusy(true);
    try {
      const created = await api.createProfile({
        name: trimmedName,
        display_name: newDisplayName.trim() || undefined,
        description: newDesc.trim() || undefined,
        model: newModel.trim() || undefined,
        provider: newProvider.trim() || undefined,
      });
      setProfiles((prev) => [...prev, created]);
      setNewName("");
      setNewDisplayName("");
      setNewDesc("");
      setNewModel("");
      setNewProvider("");
      notify(`已新建智能体「${friendlyProfileName(created)}」。`);
    } catch (err) {
      setFormError(userMessage(err, "新建智能体失败。"));
    } finally {
      setBusy(false);
    }
  }

  async function handleReconnect() {
    if (!api?.connect) return;
    setBusy(true);
    setLocalError(null);
    try {
      const next = await api.connect(status.active_profile ?? undefined);
      setStatus(next);
      if (next.connection_state === "connected") {
        await loadConnectedData(api, next.active_profile ?? undefined);
        notify("已重新连接 Hermes 网关。");
      } else {
        notify("重连未成功，请确认 Hermes 网关正在运行。", true);
      }
    } catch (e) {
      notify(userMessage(e, "重连 Hermes 网关失败。"), true);
    } finally {
      setBusy(false);
    }
  }

  const localTtsSection = localTts?.installed ? (
    <section aria-labelledby="hermes-local-tts-title">
      <div className="spread">
        <div className="actions">
          <h2 id="hermes-local-tts-title">本地语音合成服务</h2>
          <Tag
            tone={
              localTts.running && localTts.ready
                ? "good"
                : localTts.running
                  ? "warn"
                  : ""
            }
          >
            {localTts.running && localTts.ready
              ? "运行中"
              : localTts.running
                ? "启动中…"
                : "已停止"}
          </Tag>
          {localTts.running && localTts.vram_allocated_mb != null && (
            <Tag>显存约 {formatVramGb(localTts.vram_allocated_mb)}</Tag>
          )}
        </div>
        <div className="actions">
          {localTts.running ? (
            <button
              type="button"
              disabled={localTtsBusy || !api?.stopLocalTts}
              onClick={() => void handleStopLocalTts()}
            >
              {localTtsAction === "stop" ? "停止中…" : "停止服务"}
            </button>
          ) : (
            <button
              type="button"
              className="primary"
              disabled={localTtsBusy || !api?.startLocalTts}
              onClick={() => void handleStartLocalTts()}
            >
              {localTtsAction === "start" ? "启动中…（约 20–30 秒）" : "启动服务"}
            </button>
          )}
          <button
            type="button"
            disabled={localTtsBusy || !api?.getLocalTtsStatus}
            onClick={() => void handleRefreshLocalTts()}
          >
            {localTtsAction === "refresh" ? "刷新中…" : "刷新状态"}
          </button>
        </div>
      </div>

      <p>
        {localTts.running
          ? [
              localTts.model || "PokemonLocalTTS",
              localTts.device ? localTts.device.toUpperCase() : null,
              localTts.voices.length > 0 ? `音色：${localTts.voices.join("、")}` : null,
            ]
              .filter(Boolean)
              .join(" · ")
          : "当前未运行，不占用显存；需要朗读时可随时启动。"}
      </p>

      {localTts.error && <p role="alert">{localTts.error}</p>}

      <label className="switch-row">
        <span style={{ display: "grid", gap: "2px" }}>
          <strong>开机自动启动本地语音合成服务</strong>
          <small>
            关闭后不会在开机时自动占用显存；保留已下载模型与音色，需要时随时在此启动。
          </small>
        </span>
        <input
          type="checkbox"
          role="switch"
          aria-label="开机自动启动本地语音合成服务"
          checked={localTts.autostart}
          disabled={
            localTtsBusy || !localTts.autostart_supported || !api?.setLocalTtsAutostart
          }
          onChange={(e) => void handleToggleLocalTtsAutostart(e.target.checked)}
        />
      </label>
    </section>
  ) : null;

  return (
    <div className="stack">
      {/* Top master switch card */}
      <section aria-labelledby="hermes-master-title">
        <div className="spread">
          <div className="actions">
            <h2 id="hermes-master-title">智能体引擎（Hermes）</h2>
            <Tag tone={!isEnabled ? "" : isConnected ? "good" : connMeta.tone}>
              {!isEnabled ? "未开启" : connMeta.label}
            </Tag>
            {status.version && formatHermesVersion(status.version) && (
              <Tag>{formatHermesVersion(status.version)}</Tag>
            )}
          </div>
          <label className="check">
            <input
              type="checkbox"
              role="switch"
              aria-label="启用 Hermes 接入"
              checked={isEnabled}
              disabled={busy || !api || (!isEnabled && !status.installed)}
              onChange={(e) => void handleToggleEnabled(e.target.checked)}
            />
            {isEnabled ? "已开启" : "已关闭"}
          </label>
        </div>

        <div className="facts" style={{ display: "grid", gap: "4px" }}>
          <div className="actions" style={{ justifyContent: "space-between" }}>
            <small>本机检测状态</small>
            <Tag tone={status.installed ? "good" : "warn"}>
              {status.installed ? "已安装" : "未检测到"}
            </Tag>
          </div>
          <div className="actions" style={{ justifyContent: "space-between" }}>
            <small>网关服务</small>
            <Tag tone={status.gateway_state === "running" ? "good" : status.gateway_state === "error" ? "bad" : ""}>
              {GATEWAY_LABELS[status.gateway_state]}
            </Tag>
          </div>
          {isEnabled && (
            <div className="actions" style={{ justifyContent: "space-between" }}>
              <small>本地 MCP 桥接</small>
              <Tag tone={status.mcp_bridge_running ? "good" : ""}>
                {status.mcp_bridge_running ? "运行中" : "未启动"}
              </Tag>
            </div>
          )}
        </div>

        {!isEnabled && (
          <div className="banner" role="status">
            <strong>默认关闭：不开启智能体时仅使用轻量桌宠与提醒</strong>
            <p>通过接入本机 Hermes 引擎，为宝可梦提供 AI 对话、长期记忆、人格与语音能力；客户端自身不保存模型密钥。</p>
          </div>
        )}

        {!isEnabled && !status.installed && (
          <div className="caution" role="note">
            <strong>未在本机检测到 Hermes CLI</strong>
            <p>请先按 Hermes 官方说明完成本机安装与网关初始化，再点击下方「检测本机 Hermes」。</p>
          </div>
        )}

        {isEnabled && !isConnected && (
          <div role="alert" className="banner">
            <strong>
              {status.error ? userMessage(status.error, "尚未连接到 Hermes 网关，请检查网关状态。") : "已开启智能体能力，请确认本机 Hermes 网关服务正在运行。"}
            </strong>
          </div>
        )}

        {localError && <p role="alert">{localError}</p>}
        {!onAnnounce && feedback && (
          <p className="feedback" role="status">
            {feedback}
          </p>
        )}

        <div className="actions">
          <button
            type="button"
            disabled={probing || busy || !api}
            onClick={() => void handleProbe()}
          >
            {probing ? "正在检测…" : "检测本机 Hermes"}
          </button>

          {!isEnabled ? (
            <button
              type="button"
              className="primary"
              disabled={busy || !api || !status.installed}
              onClick={() => void handleToggleEnabled(true)}
            >
              开启并接入
            </button>
          ) : !isConnected && api?.connect ? (
            <button
              type="button"
              className="primary"
              disabled={busy}
              onClick={() => void handleReconnect()}
            >
              重试连接
            </button>
          ) : (
            onOpenChat && (
              <button type="button" className="primary" onClick={onOpenChat}>
                唤起快捷对话
              </button>
            )
          )}
        </div>
      </section>

      {/* Local TTS service card remains accessible even when Hermes master switch is OFF */}
      {!isConnected && localTtsSection}

      {/* Connected sections */}
      {isConnected && (
        <>
          {/* 1. Pet -> Hermes profile binding */}
          <section aria-labelledby="hermes-binding-title">
            <div className="spread">
              <h2 id="hermes-binding-title">宝可梦智能体</h2>
              <Tag>{profiles.length} 个可用智能体</Tag>
            </div>
            <p>为每只宝可梦指定对应的 Hermes 智能体，对话时自动使用其人格与记忆。</p>

            <div className="stack">
              {visiblePets.map((petId) => {
                const boundName =
                  settings.pet_profiles[petId] ??
                  profiles.find((p) => p.is_default)?.name ??
                  profiles[0]?.name ??
                  "default";
                const boundProfile = profiles.find((p) => p.name === boundName);
                return (
                  <article key={petId} className="spread" data-pet={petId}>
                    <div className="actions">
                      <PetAvatar pet={petId} size={38} />
                      <div style={{ display: "grid", gap: "2px" }}>
                        <strong>{petLabels[petId]}</strong>
                        <small>
                          {boundProfile
                            ? [
                                boundProfile.provider && boundProfile.model
                                  ? `${boundProfile.provider} / ${boundProfile.model}`
                                  : boundProfile.model || boundProfile.provider || "默认模型",
                                `${boundProfile.skill_count} 个技能`,
                                boundProfile.has_soul ? "含 SOUL" : null,
                              ]
                                .filter(Boolean)
                                .join(" · ")
                            : "尚未匹配到本机档案"}
                        </small>
                        {boundProfile?.last_session_preview && (
                          <small>最近：{boundProfile.last_session_preview}</small>
                        )}
                      </div>
                    </div>
                    <label style={{ display: "grid", gap: "4px", minWidth: "min(220px, 100%)" }}>
                      <small>{petLabels[petId]}智能体</small>
                      <select
                        aria-label={`${petLabels[petId]}智能体`}
                        value={boundName}
                        disabled={busy || !api || profiles.length === 0}
                        onChange={(e) => void handleBindPet(petId, e.target.value)}
                      >
                        {profiles.length === 0 ? (
                          <option value={boundName}>{profileLabel(boundName)}</option>
                        ) : (
                          profiles.map((p) => (
                            <option key={p.name} value={p.name}>
                              {friendlyProfileName(p)}
                            </option>
                          ))
                        )}
                      </select>
                    </label>
                  </article>
                );
              })}
            </div>

            <Disclosure title="新建智能体">
              <form className="stack" onSubmit={(e) => void handleCreateProfile(e)}>
                <div className="fields">
                  <label>
                    标识（name，必填）
                    <input
                      type="text"
                      name="profile_name"
                      autoComplete="off"
                      placeholder="例如 coding-helper"
                      value={newName}
                      disabled={busy}
                      onChange={(e) => setNewName(e.target.value)}
                    />
                  </label>
                  <label>
                    显示名称（可选）
                    <input
                      type="text"
                      name="profile_display_name"
                      autoComplete="off"
                      placeholder="例如 耿鬼代码助手"
                      value={newDisplayName}
                      disabled={busy}
                      onChange={(e) => setNewDisplayName(e.target.value)}
                    />
                  </label>
                  <label>
                    职责简介
                    <input
                      type="text"
                      name="profile_description"
                      autoComplete="off"
                      placeholder="简要说明用途"
                      value={newDesc}
                      disabled={busy}
                      onChange={(e) => setNewDesc(e.target.value)}
                    />
                  </label>
                  <label>
                    模型（model，可选）
                    <input
                      type="text"
                      name="profile_model"
                      autoComplete="off"
                      placeholder="留空继承默认"
                      value={newModel}
                      disabled={busy}
                      onChange={(e) => setNewModel(e.target.value)}
                    />
                  </label>
                  <label>
                    提供方（provider，可选）
                    <input
                      type="text"
                      name="profile_provider"
                      autoComplete="off"
                      placeholder="留空继承默认"
                      value={newProvider}
                      disabled={busy}
                      onChange={(e) => setNewProvider(e.target.value)}
                    />
                  </label>
                </div>
                {formError && <p role="alert">{formError}</p>}
                <div className="actions">
                  <button type="submit" className="primary" disabled={busy || !api}>
                    创建智能体
                  </button>
                </div>
              </form>
            </Disclosure>
          </section>

          {/* 2. Persona & Memory (managed by Hermes) */}
          <section className="editor" aria-labelledby="hermes-persona-title">
            <div className="spread">
              <div className="actions">
                <h2 id="hermes-persona-title">人格与记忆（由 Hermes 管理）</h2>
                {soulDirty && <Tag tone="warn">SOUL.md 有未保存修改</Tag>}
              </div>
              {persona?.memory_provider && <Tag>{persona.memory_provider}</Tag>}
            </div>
            <p>人格与记忆文件保存在对应 Hermes 智能体目录中，此处提供快捷编辑与只读查看。</p>

            <div className="spread">
              <label style={{ display: "grid", gap: "4px", minWidth: "min(240px, 100%)" }}>
                <small>选择智能体</small>
                <select
                  aria-label="选择要管理人格与记忆的智能体"
                  value={selectedProfile}
                  disabled={busy || profiles.length === 0}
                  onChange={(e) => void handleSelectPersonaProfile(e.target.value)}
                >
                  {profiles.length === 0 ? (
                    <option value={selectedProfile}>{profileLabel(selectedProfile)}</option>
                  ) : (
                    profiles.map((p) => (
                      <option key={p.name} value={p.name}>
                        {friendlyProfileName(p)}
                      </option>
                    ))
                  )}
                </select>
              </label>
            </div>

            <Disclosure title="SOUL.md（人格设定）">
              <textarea
                aria-label="SOUL.md 内容"
                value={soulDraft}
                disabled={busy || savingSoul || !api}
                placeholder="在此编辑当前智能体的人格设定 Markdown…"
                onChange={(e) => setSoulDraft(e.target.value)}
              />
              <div className="actions">
                <button
                  type="button"
                  className="primary"
                  disabled={busy || savingSoul || !api || !soulDirty}
                  onClick={() => void handleSaveSoul()}
                >
                  {savingSoul ? "保存中…" : "保存 SOUL.md"}
                </button>
                <button
                  type="button"
                  disabled={busy || savingSoul || !soulDirty}
                  onClick={() => setSoulDraft(persona?.soul_markdown ?? "")}
                >
                  还原修改
                </button>
              </div>
            </Disclosure>

            <Disclosure title="MEMORY.md（长期记忆，只读）">
              <pre className="copy">{persona?.memory_markdown || "暂无 MEMORY.md 内容"}</pre>
            </Disclosure>

            <Disclosure title="USER.md（用户画像，只读）">
              <pre className="copy">{persona?.user_markdown || "暂无 USER.md 内容"}</pre>
            </Disclosure>

            <div className="spread" style={{ borderTop: "1px solid var(--line)", paddingTop: "14px" }}>
              <label style={{ display: "grid", gap: "4px" }}>
                <small>重置范围</small>
                <select
                  aria-label="重置记忆范围"
                  value={resetTarget}
                  disabled={busy}
                  onChange={(e) => setResetTarget(e.target.value as HermesMemoryResetTarget)}
                >
                  <option value="memory">仅 MEMORY.md</option>
                  <option value="user">仅 USER.md</option>
                  <option value="all">MEMORY.md 与 USER.md</option>
                </select>
              </label>
              <Confirm
                label="重置内置记忆"
                title="重置 Hermes 内置记忆？"
                button="确认重置"
                disabled={busy || !api}
                confirm={() => void handleResetMemory()}
              >
                <p>
                  将调用 Hermes 重置「{profileLabel(selectedProfile)}」的内置记忆（范围：
                  {resetTarget === "all"
                    ? "MEMORY.md 与 USER.md"
                    : resetTarget === "user"
                      ? "USER.md"
                      : "MEMORY.md"}
                  ）。此操作无法撤销，SOUL.md 不受影响。
                </p>
              </Confirm>
            </div>
          </section>

          {/* 3. Voice & interaction preferences */}
          <section aria-labelledby="hermes-voice-title">
            <h2 id="hermes-voice-title">语音与交互偏好</h2>

            <div className="stack" style={{ gap: "10px" }}>
              <label className="switch-row">
                <span style={{ display: "grid", gap: "2px" }}>
                  <span className="actions">
                    <strong>启用语音识别（语音输入 / 语音聊天）</strong>
                    <Tag tone={!sttEnabled ? "" : isLocalStt ? "good" : "warn"}>
                      {!sttEnabled ? "已停用" : isLocalStt ? "本地引擎" : "云端引擎"}
                    </Tag>
                  </span>
                  <small>
                    关闭后停用快捷对话里的语音听写与语音聊天；当前作用于「{profileLabel(voiceProfile)}」。
                  </small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="启用语音识别"
                  checked={sttEnabled}
                  disabled={busy || savingStt || !canEditSttConfig}
                  onChange={(e) =>
                    void handleSaveSttConfig(
                      { enabled: e.target.checked },
                      e.target.checked ? "已启用语音识别。" : "已停用语音识别。",
                    )
                  }
                />
              </label>

              <div className="spread">
                <div style={{ display: "grid", gap: "2px" }}>
                  <strong>本地语音识别模型（Hermes STT）</strong>
                  <small>
                    首次切换大模型时 Hermes 会自动下载权重；日常中文对话推荐 turbo。
                  </small>
                </div>
                <select
                  aria-label="本地语音识别模型"
                  value={sttModel}
                  disabled={busy || savingStt || !canEditSttConfig || !sttEnabled || !isLocalStt}
                  onChange={(e) => {
                    const nextModel = e.target.value as HermesSttModel;
                    void handleSaveSttConfig(
                      { local_model: nextModel },
                      `已将本地语音识别模型切换为 ${nextModel}。`,
                    );
                  }}
                >
                  {!hasKnownSttModel && <option value={sttModel}>{sttModel}</option>}
                  {STT_MODEL_OPTIONS.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </div>

              <div className="spread">
                <div style={{ display: "grid", gap: "2px" }}>
                  <div className="actions">
                    <strong>识别模型显存自动释放</strong>
                    {idleUnloadIndex < 0 && (
                      <Tag>当前 {formatIdleUnloadLabel(idleUnloadSecs)}</Tag>
                    )}
                  </div>
                  <small>
                    本地识别模型仅在首次说话时按需加载；设定时长后，闲置超时会自动卸载释放显存（30 秒内生效）。
                  </small>
                </div>
                <Segments
                  label="识别模型显存自动释放"
                  names={IDLE_UNLOAD_LABELS}
                  current={idleUnloadIndex}
                  disabled={
                    busy ||
                    savingStt ||
                    !canEditSttConfig ||
                    !sttEnabled ||
                    !isLocalStt ||
                    sttModel === "tinyasr"
                  }
                  select={(i) => {
                    const secs = IDLE_UNLOAD_PRESETS[i];
                    void handleSaveSttConfig(
                      { idle_unload_seconds: secs },
                      secs === 0
                        ? "已设为常驻显存（不自动释放）。"
                        : `已设为闲置 ${formatIdleUnloadLabel(secs)}后自动释放显存。`,
                    );
                  }}
                />
              </div>

              <div className="spread">
                <div style={{ display: "grid", gap: "2px" }}>
                  <div className="actions">
                    <strong>语音识别语言（Hermes STT）</strong>
                    {sttLanguageRaw === "en" && <Tag tone="warn">当前仅英文</Tag>}
                  </div>
                  <small>
                    Hermes 默认强制英文识别（en），中文场景建议设为「中文」或「自动」；当前作用于「
                    {profileLabel(voiceProfile)}」。
                  </small>
                </div>
                <Segments
                  label="语音识别语言"
                  names={["中文", "自动", "英文"]}
                  current={sttLanguageIndex}
                  disabled={busy || savingLang || !api?.setVoiceLanguage}
                  select={(i) => {
                    const code: HermesSttLanguage = i === 0 ? "zh" : i === 2 ? "en" : "auto";
                    void handleSaveVoiceLanguage(code);
                  }}
                />
              </div>

              <div className="spread">
                <div style={{ display: "grid", gap: "2px" }}>
                  <strong>语音识别结果处理</strong>
                  <small>控制单次语音听写完成后的默认动作。</small>
                </div>
                <Segments
                  label="语音识别结果处理"
                  names={["先填入输入框编辑", "识别后直接发送"]}
                  current={settings.voice_auto_send ? 1 : 0}
                  disabled={busy || !api}
                  select={(i) =>
                    void handleSaveSettings(
                      { voice_auto_send: i === 1 },
                      i === 1 ? "已切换为识别后直接发送。" : "已切换为先填入输入框编辑。",
                    )
                  }
                />
              </div>

              <label className="switch-row">
                <span style={{ display: "grid", gap: "2px" }}>
                  <strong>自动朗读回答</strong>
                  <small>回复生成完成后自动调用 Hermes TTS 播报。</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="自动朗读回答"
                  checked={settings.voice_auto_tts}
                  disabled={busy || !api}
                  onChange={(e) => void handleSaveSettings({ voice_auto_tts: e.target.checked })}
                />
              </label>

              <label className="switch-row">
                <span style={{ display: "grid", gap: "2px" }}>
                  <strong>已了解远程语音识别风险与计费</strong>
                  <small>使用云端 ASR/TTS 时录音片段可能上传至远程服务并产生费用；本地引擎不会外传。</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="确认远程语音识别上传与计费提示"
                  checked={settings.voice_remote_disclosed}
                  disabled={busy || !api}
                  onChange={(e) =>
                    void handleSaveSettings({ voice_remote_disclosed: e.target.checked })
                  }
                />
              </label>

              <label className="switch-row">
                <span style={{ display: "grid", gap: "2px" }}>
                  <strong>允许 Hermes 对话操控桌宠提醒与切宠（本地 MCP）</strong>
                  <small>仅监听 127.0.0.1 回环地址，使用随机会话令牌鉴权，关闭后立即停止桥接。</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="允许 Hermes 对话操控桌宠提醒与切宠（本地 MCP）"
                  checked={settings.mcp_bridge_enabled}
                  disabled={busy || !api}
                  onChange={(e) =>
                    void handleSaveSettings(
                      { mcp_bridge_enabled: e.target.checked },
                      e.target.checked ? "已开启本地 MCP 桥接。" : "已关闭本地 MCP 桥接。",
                    )
                  }
                />
              </label>
            </div>
          </section>

          {localTtsSection}
        </>
      )}
    </div>
  );
}
