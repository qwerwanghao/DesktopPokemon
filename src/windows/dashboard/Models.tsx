import { useState } from "react";
import * as ipc from "../../ipc";
import { LimitsForm, Paid, readLimits, UsageGauges } from "./Budget";
import { failure, required, useAction, useDashboard } from "./session";
import { Check, Confirm, Field, field, Lines, lines, Secret, Select, Tag } from "./shared";

const protocols: ipc.Protocol[] = [
  "openai_compat",
  "anthropic",
  "gemini",
  "ollama",
  "codex_cli",
  "claude_cli",
  "gemini_cli",
  "cli_custom",
];
function CliFields({ cli: c }: { cli?: ipc.CliTemplate | null }) {
  return (
    <>
      <h3>自定义 CLI · subscription_cli</h3>
      <p>二进制路径和 ID 沿用上方字段。仅限纯推理，禁用原生工具。arg_placeholder 需单独一行 {"{prompt}"}。</p>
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
              label={k}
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
  const { settings, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [protocol, choose] = useState<ipc.Protocol>(p?.protocol ?? "openai_compat");
  const [probe, setProbe] = useState<Awaited<ReturnType<typeof ipc.probeProvider>>>();
  const d = probe?.descriptor ?? item?.descriptor;
  function save(f: FormData) {
    const id = field(f, "id"),
      endpoint = field(f, "endpoint");
    if (!p && settings?.providers.some((v) => v.config.id === id))
      throw Error("ID 已存在，请选择已有模型进行编辑");
    return ipc
      .saveProvider({
        id,
        endpoint,
        protocol,
        model: field(f, "model"),
        input_usd_per_million: +field(f, "input"),
        output_usd_per_million: +field(f, "output"),
        limits: readLimits(f),
        custom: protocol === "cli_custom" ? readCli(f, id, endpoint) : null,
      })
      .then(() => {
        setProbe(undefined);
        select(id);
        announce({ text: "已提交模型配置，正在回读。" });
      });
  }
  return (
    <>
      {d && p && item && (
        <>
          <div className="actions">
            <strong>{d.display_name}</strong>
            <Tag>auth_mode · {d.auth_mode}</Tag>
            <Tag>billing_source · {d.billing_source}</Tag>
            <button
              disabled={disabled}
              onClick={() =>
                run(async () => {
                  setProbe(undefined);
                  setProbe(required(await ipc.probeProvider(p.id)));
                })
              }
            >
              探测已保存配置
            </button>
            {probe && (
              <Tag tone={probe.healthy ? "good" : "bad"}>{probe.healthy ? "探测正常" : "探测失败"}</Tag>
            )}
          </div>
          {probe?.error && <p role="alert">{failure(probe.error)}</p>}
          <p>subscription_scope_note · {d.subscription_scope_note}</p>
          <p>tos_compliance_note · {d.tos_compliance_note}</p>
          <UsageGauges usage={item.usage_totals} limits={p.limits} />
          {d.auth_mode === "api_key_dpapi" ? (
            <Secret target={{ provider: p.id }} has={item.has_secret} />
          ) : (
            <Tag>has_secret · {String(item.has_secret)}</Tag>
          )}
        </>
      )}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          void run(() => save(f), true);
        }}
      >
        <div className="fields">
          <Field
            label="模型 ID"
            name="id"
            pattern={"[a-z0-9_\\-]{1,64}"}
            required
            readOnly={!!p}
            defaultValue={p?.id}
          />
          <label>
            协议
            <select value={protocol} onChange={(e) => choose(e.target.value as ipc.Protocol)}>
              {protocols.map((v) => (
                <option key={v}>{v}</option>
              ))}
            </select>
          </label>
          <Field label="模型名称" name="model" required defaultValue={p?.model} />
          <Field
            label={protocol.includes("cli") ? "可执行文件绝对路径" : "服务地址（不含密钥）"}
            name="endpoint"
            required
            defaultValue={p?.endpoint}
          />
          <Field
            label="输入 USD / 百万 Token"
            type="number"
            min={0}
            step="any"
            name="input"
            required
            defaultValue={p?.input_usd_per_million ?? 0}
          />
          <Field
            label="输出 USD / 百万 Token"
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
        <div className="actions">
          <button className="primary" disabled={disabled || !settings}>
            {p ? "更新模型" : "保存新模型"}
          </button>
          {p ? (
            <Confirm
              disabled={disabled}
              label="删除模型"
              title={"删除模型 " + p.id + "？"}
              confirm={() =>
                run(async () => {
                  await ipc.deleteProvider(p.id);
                  select("");
                }, true)
              }
            >
              <p>同时移除密钥与相关路由。</p>
            </Confirm>
          ) : (
            <small>保存后可探测连接，API 密钥通过单独的只写表单配置。</small>
          )}
        </div>
      </form>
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
    <section id="routing">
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
              {["快速", "强推理", "备用"][i]} · {key}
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
                    {p.id} · {d.billing_source}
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
        <button className="primary" disabled={disabled || !s}>
          保存路由与预算
        </button>
      </form>
    </section>
  );
}

function Voice() {
  const { settings: s, announce } = useDashboard();
  const v = s?.voice,
    status = s?.voice_status;
  const { run, disabled } = useAction();
  const stop = useAction();
  const [disclosed, setDisclosed] = useState(v?.remote_audio_upload_disclosed ?? false);
  return (
    <section id="voice">
      <div className="spread">
        <h2>语音与按住说话</h2>
        <div className="actions">
          <Tag>ASR · {status?.asr ?? "未知"}</Tag>
          <Tag>TTS · {status?.tts ?? "未知"}</Tag>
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
              voice: field(f, "voice"),
              rate: +field(f, "rate"),
              pitch: +field(f, "pitch"),
              volume: +field(f, "volume"),
            });
            announce({ text: "已提交语音设置，正在回读。" });
          }, true);
        }}
      >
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
        <h3>Windows 原生 SAPI</h3>
        <Check name="tts_enabled" label="启用 TTS 朗读" value={v?.tts_enabled} />
        <div className="fields">
          <Field label="声音" name="voice" defaultValue={v?.voice ?? "default"} required />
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
          <button className="primary" disabled={disabled || !s}>
            保存语音设置
          </button>
          <button
            type="button"
            disabled={disabled || status?.tts !== "Ready"}
            onClick={() => run(() => ipc.ttsSpeak("你好，记得喝水，放松双眼。"))}
          >
            试听已保存声音
          </button>
          <button type="button" disabled={stop.disabled} onClick={() => stop.run(ipc.ttsStop)}>
            停止朗读
          </button>
        </div>
      </form>
      <h3>Whisper 密钥</h3>
      {s ? <Secret target="whisper" has={s.whisper_has_secret} /> : <p>桌面连接后可配置只写凭据</p>}
      <div className="actions">
        <Tag>[V1-Optional] cloud_tts · {status?.cloud_tts ?? "NotConfigured"}</Tag>
        <Tag>[Future] local_whisper_cpp · {status?.local_whisper_cpp ?? "Disabled"}</Tag>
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
      <div className="actions jumps">
        <a href="#provider">模型与凭据</a>
        <a href="#routing">路由与预算</a>
        <a href="#voice">语音配置</a>
      </div>
      <section id="provider">
        <div className="spread">
          <h2>模型与凭据</h2>
          <div className="actions">
            <select aria-label="选择模型" value={selected} onChange={(e) => select(e.target.value)}>
              <option value="">新建模型</option>
              {s?.providers.map(({ config: p }) => (
                <option key={p.id} value={p.id}>
                  {p.id} · {p.protocol}
                </option>
              ))}
            </select>
            <button onClick={() => select("")}>新增模型</button>
          </div>
        </div>
        <ProviderEditor key={item?.config.id ?? "new"} item={item} select={select} />
      </section>
      <Routing key={JSON.stringify(s?.routes)} />
      <Voice key={JSON.stringify(s?.voice)} />
    </div>
  );
}
