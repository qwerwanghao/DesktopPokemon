import { useRef, useState } from "react";
import * as ipc from "../../ipc";
import { LimitsForm, Paid, readLimits, UsageGauges } from "./Budget";
import { failure, required, useAction, useDashboard } from "./session";
import { useSpeech } from "../shared/useSpeech";
import { Disclosure, Check, Confirm, Field, field, Lines, lines, Secret, Select, Tag } from "./shared";

const protocols: Record<ipc.Protocol, string> = {
  openai_compat: "OpenAI 兼容",
  anthropic: "Anthropic",
  gemini: "Gemini",
  ollama: "本地 Ollama",
  codex_cli: "本机订阅 CLI · Codex",
  claude_cli: "本机订阅 CLI · Claude",
  gemini_cli: "本机订阅 CLI · Gemini",
  cli_custom: "自定义 CLI",
};
const billing = { api_pay_as_you_go: "按量付费", subscription_cli: "使用本机订阅", local_free: "本地免费" };
const auth = { api_key_dpapi: "使用密钥", none_local: "无需密钥", local_cli_session: "使用本机登录状态" };
const endpoints: Partial<Record<ipc.Protocol, string>> = {
  openai_compat: "https://api.openai.com/v1",
  anthropic: "https://api.anthropic.com",
  gemini: "https://generativelanguage.googleapis.com",
  ollama: "http://127.0.0.1:11434",
};
function CliFields({ cli: c }: { cli?: ipc.CliTemplate | null }) {
  return (
    <>
      <h3>自定义 CLI · 使用本机订阅</h3>
      <p>二进制路径和 ID 沿用上方字段。仅限纯推理，禁用原生工具。参数占位符需单独一行 {"{prompt}"}。</p>
      <div className="fields">
        <Field label="显示名称" name="display_name" defaultValue={c?.display_name} required />
        <Select
          label="输入方式"
          name="input_mode"
          choices={["stdin_text", "stdin_json", "arg_placeholder"]}
          value={c?.input_mode}
        />
        <Select
          label="输出方式"
          name="output_mode"
          choices={["stdout_text", "json_path", "jsonl_last_event"]}
          value={c?.output_mode}
        />
        <Lines label="参数模板" name="args_template" lines={c?.args_template} />
        <Lines label="环境变量白名单" name="env_allowlist" lines={c?.env_allowlist} />
        <Field label="文本路径" name="output_text_path" defaultValue={c?.output_text_path ?? ""} />
        <Field
          label="Token 用量路径"
          name="output_usage_tokens_path"
          defaultValue={c?.output_usage_tokens_path ?? ""}
        />
        {(["timeout_ms", "max_stdout_bytes", "max_stderr_bytes"] as const).map((k, i) => {
          const max = [60000, 262144, 65536][i];
          return (
            <Field
              key={k}
              name={k}
              label={["超时（毫秒）", "最大输出字节", "最大错误字节"][i]}
              type="number"
              required
              min={1}
              max={max}
              defaultValue={c?.[k] ?? max}
            />
          );
        })}
      </div>
      <Check
        label="已核验该命令仅做纯推理"
        name="pure_inference_verified"
        value={c?.pure_inference_verified}
      />
    </>
  );
}
function readCli(f: FormData, id: string, binary_path: string): ipc.CliTemplate {
  return {
    id,
    binary_path,
    protocol: "cli_custom",
    billing_source: "subscription_cli",
    display_name: field(f, "display_name"),
    args_template: lines(f, "args_template"),
    env_allowlist: lines(f, "env_allowlist"),
    input_mode: field(f, "input_mode") as ipc.CliTemplate["input_mode"],
    output_mode: field(f, "output_mode") as ipc.CliTemplate["output_mode"],
    output_text_path: field(f, "output_text_path") || null,
    output_usage_tokens_path: field(f, "output_usage_tokens_path") || null,
    timeout_ms: +field(f, "timeout_ms"),
    max_stdout_bytes: +field(f, "max_stdout_bytes"),
    max_stderr_bytes: +field(f, "max_stderr_bytes"),
    pure_inference_verified: f.has("pure_inference_verified"),
  };
}
type Provider = ipc.WorkspaceSettings["providers"][number];
function ProviderEditor({ item, select }: { item?: Provider; select: (id: string) => void }) {
  const p = item?.config;
  const { settings, announce, reload, platform } = useDashboard();
  const { run, disabled, busy } = useAction();
  const [protocol, choose] = useState<ipc.Protocol>(p?.protocol ?? "openai_compat");
  const key = useRef<HTMLInputElement>(null);
  const cli = protocol.includes("cli"),
    paid = !cli && protocol !== "ollama";
  const d = protocol === p?.protocol ? item?.descriptor : undefined;
  const first = settings && !settings.routes.fast && !settings.routes.strong;
  async function save(f: FormData, probe: boolean) {
    const secret = key.current?.value;
    if (key.current) key.current.value = "";
    const id = field(f, "id") || "model-" + crypto.randomUUID().slice(0, 8),
      endpoint = field(f, "endpoint");
    if (!p && settings?.providers.some((v) => v.config.id === id))
      throw Error("此标识已存在，请选择已保存的模型");
    await ipc.saveProvider({
      id,
      protocol,
      endpoint,
      model: field(f, "model"),
      input_usd_per_million: +field(f, "input"),
      output_usd_per_million: +field(f, "output"),
      limits: readLimits(f),
      custom: protocol === "cli_custom" ? readCli(f, id, endpoint) : null,
    });
    select(id);
    try {
      if (secret) {
        try {
          if (!required(await ipc.saveSecret({ provider: id }, secret)).has_secret) throw Error();
        } catch {
          throw Error("已提交模型，但密钥保存未确认，请重新输入并重试。");
        }
      }
      if (probe) {
        const result = required(await ipc.probeProvider(id));
        if (!result.healthy) throw Error("模型已提交，连接测试失败。请检查服务地址、密钥或登录状态。");
      }
      if (first && f.has("defaultRoute")) await ipc.saveRoutes({ ...settings.routes, fast: id, strong: id });
      announce({ text: probe ? "连接测试通过，正在回读配置。" : "已提交模型，正在回读配置。" });
    } finally {
      reload();
    }
  }
  return (
    <>
      <div className="fields">
        <label>
          服务商
          <select value={protocol} disabled={busy} onChange={(e) => choose(e.target.value as ipc.Protocol)}>
            {Object.entries(protocols).map(([value, label]) => (
              <option value={value} key={value}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <Field form="model-settings" label="模型名称" name="model" required defaultValue={p?.model} />
        <Field
          form="model-settings"
          key={protocol}
          label={cli ? "可执行文件绝对路径" : "服务地址"}
          name="endpoint"
          required
          defaultValue={protocol === p?.protocol ? p.endpoint : (endpoints[protocol] ?? "")}
        />
      </div>
      {paid && (
        <div className="actions secret">
          <label>
            API Key
            <input
              key={protocol}
              form="model-settings"
              type="password"
              autoComplete="new-password"
              ref={key}
              disabled={disabled}
              placeholder={item?.has_secret ? "留空保留现有密钥" : "输入密钥，仅写入"}
            />
          </label>
          <Tag tone={item?.has_secret ? "good" : ""}>
            {item?.has_secret
              ? platform === "linux_mock"
                ? "已暂存于内存"
                : "已安全加密保存"
              : "未配置密钥"}
          </Tag>
          {item?.has_secret && p && (
            <Confirm
              disabled={disabled}
              label="删除密钥"
              title="删除已保存的密钥？"
              confirm={() =>
                run(async () => {
                  if (key.current) key.current.value = "";
                  if (required(await ipc.deleteSecret({ provider: p.id })).has_secret)
                    throw Error("密钥仍存在，请重试");
                }, true)
              }
            >
              <p>删除后需要重新输入，才能使用此服务。</p>
            </Confirm>
          )}
        </div>
      )}
      <p>
        {d
          ? auth[d.auth_mode] +
            " · " +
            d.subscription_scope_note +
            " " +
            (cli ? "仅限纯推理，工具权限由桌宠管理。" : d.tos_compliance_note)
          : paid
            ? "使用 API 密钥，按量计费，不含订阅额度。请遵守服务商条款与速率限制。"
            : cli
              ? "使用本机登录的订阅，仅限纯推理。请遵守订阅条款与限额。"
              : "无需密钥，使用本地服务不收 API 费用。请遵守模型许可。"}
      </p>
      {first && (
        <label className="check">
          <input type="checkbox" name="defaultRoute" form="model-settings" />
          设为日常对话和复杂任务的默认模型{paid ? "（将按量计费）" : ""}
        </label>
      )}
      <div className="actions">
        <button className="primary" form="model-settings" disabled={disabled || !settings}>
          {busy ? "正在处理…" : "保存并测试连接"}
        </button>
        {p && (
          <Confirm
            disabled={disabled}
            label="删除模型"
            title={"删除模型 " + p.model + "？"}
            confirm={() =>
              run(async () => {
                await ipc.deleteProvider(p.id);
                select("");
              }, true)
            }
          >
            <p>同时移除密钥与相关路由。</p>
          </Confirm>
        )}
      </div>
      <Disclosure
        key={protocol === "cli_custom" ? "custom" : "regular"}
        initial={protocol === "cli_custom"}
        title="高级选项（多模型路由、预算上限、单价与自定义 CLI）"
      >
        <form
          id="model-settings"
          autoComplete="off"
          onSubmit={(e) => {
            e.preventDefault();
            const f = new FormData(e.currentTarget);
            const probe = (e.nativeEvent as SubmitEvent).submitter?.id !== "only-save";
            void run(() => save(f, probe));
          }}
        >
          <h3>当前模型</h3>
          <div className="fields">
            <Field
              label="模型标识（留空自动生成）"
              name="id"
              pattern={"[a-z0-9_\\-]{1,64}"}
              readOnly={!!p}
              defaultValue={p?.id}
            />
            <Field
              label="输入单价（美元 / 百万 Token）"
              type="number"
              min={0}
              step="any"
              name="input"
              required
              defaultValue={p?.input_usd_per_million ?? 0}
            />
            <Field
              label="输出单价（美元 / 百万 Token）"
              type="number"
              min={0}
              step="any"
              name="output"
              required
              defaultValue={p?.output_usd_per_million ?? 0}
            />
          </div>
          {protocol === "cli_custom" && <CliFields cli={p?.custom} />}
          <LimitsForm limits={p?.limits} />
          {item && <UsageGauges usage={item.usage_totals} limits={p?.limits} />}
          <button id="only-save" disabled={disabled || !settings}>
            仅保存模型
          </button>
        </form>
        <Routing key={JSON.stringify(settings?.routes)} />
      </Disclosure>
    </>
  );
}
function Routing() {
  const { settings: s, announce } = useDashboard();
  const r = s?.routes;
  const [paid, setPaid] = useState(r?.allow_paid_fallback ?? false);
  const [fallback, setFallback] = useState(r?.fallback ?? "");
  const { run, disabled } = useAction();
  return (
    <article id="routing">
      <div className="spread">
        <h2>路由与全局预算</h2>
        <Paid enabled={r?.allow_paid_fallback} />
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          void run(async () => {
            await ipc.saveRoutes({
              fast: field(f, "fast") || null,
              strong: field(f, "strong") || null,
              fallback: fallback || null,
              allow_paid_fallback: paid,
              limits: readLimits(f),
            });
            announce({ text: "已提交路由和额度，正在回读。" });
          }, true);
        }}
      >
        <div className="fields">
          {(["fast", "strong", "fallback"] as const).map((key, i) => (
            <label key={key}>
              {["快速", "强推理", "备用"][i]}
              <select
                name={key}
                defaultValue={r?.[key] ?? ""}
                onChange={(e) => {
                  if (key === "fallback") {
                    setFallback(e.target.value);
                    setPaid(false);
                  }
                }}
              >
                <option value="">未配置</option>
                {s?.providers.map(({ config: p, descriptor: d }) => (
                  <option key={p.id} value={p.id}>
                    {p.model}（{p.id}） · {billing[d.billing_source]}
                  </option>
                ))}
              </select>
            </label>
          ))}
        </div>
        <label className="check">
          <input
            type="checkbox"
            role="switch"
            name="allow_paid_fallback"
            checked={paid}
            disabled={!fallback || disabled}
            onChange={(e) => setPaid(e.target.checked)}
          />
          允许切换至按量付费的备用模型
        </label>
        <p className="caution">
          默认关闭。开启后主模型失败或超额时可能产生额外费用，切换备用模型需重新授权。
        </p>
        <LimitsForm limits={r?.limits} />
        <UsageGauges usage={s?.usage_totals} limits={r?.limits} />
        <button className="primary" disabled={disabled || !s}>
          保存路由与预算
        </button>
      </form>
    </article>
  );
}

function Voice() {
  const { settings: s, announce } = useDashboard();
  const v = s?.voice,
    status = s?.voice_status;
  const { run, disabled } = useAction();
  const { speaking, play } = useSpeech((e) => announce({ error: true, text: failure(e) }));
  const availability = (v?: ipc.Availability) =>
    v === "Ready" ? "已就绪" : v === "Disabled" ? "已停用" : "未配置";
  const [disclosed, setDisclosed] = useState(v?.remote_audio_upload_disclosed ?? false);
  return (
    <section id="voice">
      <div className="spread">
        <h2>语音与朗读</h2>
        <div className="actions">
          <Tag>识别 · {availability(status?.asr)}</Tag>
          <Tag>朗读 · {availability(status?.tts)}</Tag>
          {status && <Tag>{status.remote ? "远程端点" : "未连接远程"}</Tag>}
        </div>
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          void run(async () => {
            await ipc.saveVoice({
              base_url: field(f, "base_url"),
              model: field(f, "model"),
              language: field(f, "language") || null,
              remote_audio_upload_disclosed: disclosed,
              usd_per_minute: +field(f, "usd_per_minute"),
              tts_enabled: f.has("tts_enabled"),
              voice: field(f, "voice") || "default",
              rate: +field(f, "rate"),
              pitch: +field(f, "pitch"),
              volume: +field(f, "volume"),
            });
            announce({ text: "已提交语音设置，正在回读。" });
          }, true);
        }}
      >
        <h3>Windows 原生 SAPI</h3>
        <Check name="tts_enabled" label="启用系统朗读" value={v?.tts_enabled} />
        <div className="fields">
          <Field
            label="声音"
            name="voice"
            placeholder="系统默认"
            defaultValue={v?.voice === "default" ? "" : (v?.voice ?? "")}
          />
          <Field
            label="语速（0.5–2）"
            name="rate"
            type="number"
            min={0.5}
            max={2}
            step="any"
            required
            defaultValue={v?.rate ?? 1}
          />
          <Field
            label="音高（−12–12）"
            name="pitch"
            type="number"
            min={-12}
            max={12}
            step="any"
            required
            defaultValue={v?.pitch ?? 0}
          />
          <Field
            label="音量（0–1）"
            name="volume"
            type="number"
            min={0}
            max={1}
            step="any"
            required
            defaultValue={v?.volume ?? 0.7}
          />
        </div>
        <div className="actions">
          <button
            type="button"
            disabled={disabled || !!speaking || status?.tts !== "Ready"}
            onClick={() => play("test", "你好，记得喝水，放松双眼。")}
          >
            试听已保存声音
          </button>
          <button type="button" disabled={!speaking} onClick={() => play()}>
            停止朗读
          </button>
        </div>{" "}
        <h3>Whisper HTTP 识别</h3>
        <div className="fields">
          <Field
            label="服务地址（留空停用）"
            name="base_url"
            defaultValue={v?.base_url}
            onChange={() => setDisclosed(false)}
          />
          <Field label="模型" name="model" defaultValue={v?.model ?? "whisper-1"} />
          <Field label="语言（可留空）" name="language" defaultValue={v?.language ?? ""} />
          <Field
            label="USD / 分钟"
            name="usd_per_minute"
            type="number"
            min={0}
            step="any"
            required
            defaultValue={v?.usd_per_minute ?? 0}
          />
        </div>
        <label className="check">
          <input
            type="checkbox"
            name="remote_audio_upload_disclosed"
            checked={disclosed}
            onChange={(e) => setDisclosed(e.target.checked)}
          />
          我了解录音将上传至以上远程端点，可能产生费用
        </label>
        <button className="primary" disabled={disabled || !s}>
          保存语音设置
        </button>{" "}
      </form>
      <h3>Whisper 密钥</h3>
      {s ? <Secret target="whisper" has={s.whisper_has_secret} /> : <p>桌面连接后可配置只写凭据</p>}
      <div className="actions">
        <Tag>[V1-Optional] 云端朗读 · 未配置</Tag>
        <Tag>[Future] 本地离线识别 · 未启用</Tag>
      </div>
    </section>
  );
}
export function Models() {
  const { settings: s } = useDashboard();
  const [id, select] = useState<string>();
  const selected = id ?? s?.providers[0]?.config.id ?? "";
  const item = s?.providers.find((v) => v.config.id === selected);
  return (
    <div className="stack">
      <section id="provider">
        <div className="spread">
          <h2>AI 助手</h2>
          <div className="actions">
            <select aria-label="选择模型" value={selected} onChange={(e) => select(e.target.value)}>
              <option value="">新建模型</option>
              {s?.providers.map(({ config: p }) => (
                <option key={p.id} value={p.id}>
                  {p.model} · {protocols[p.protocol]}
                </option>
              ))}
            </select>
            <button onClick={() => select("")}>新增模型</button>
          </div>
        </div>
        <ProviderEditor key={item?.config.id ?? "new"} item={item} select={select} />
      </section>

      <Voice key={JSON.stringify(s?.voice)} />
    </div>
  );
}
