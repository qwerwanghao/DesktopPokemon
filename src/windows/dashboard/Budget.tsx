import type { Limits, Usage } from "../../ipc";
import { Field, field, Tag } from "./shared";

const labels = {
  daily_tokens: "今日 Token",
  monthly_tokens: "本月 Token",
  daily_usd: "今日 USD",
  monthly_usd: "本月 USD",
  rpm: "每分钟请求",
  rph: "每小时请求",
};
const keys = Object.keys(labels) as (keyof Limits)[];
const format = (n: number) => n.toLocaleString("zh-CN", { maximumFractionDigits: 6 });
export function Gauge({
  label,
  value,
  max,
  budget = false,
}: {
  label: string;
  value?: number;
  max?: number | null;
  budget?: boolean;
}) {
  const fraction = value == null || max == null ? null : max === 0 ? 1 : value / max;
  const warn = budget && fraction != null && fraction >= 0.8;
  return (
    <div className="gauge">
      <div className="spread">
        {label}
        <strong>{value == null ? "—" : format(value) + " / " + (max == null ? "不限" : format(max))}</strong>
        {warn && <Tag tone={fraction >= 1 ? "bad" : "warn"}>{fraction >= 1 ? "已达上限" : "接近上限"}</Tag>}
      </div>
      {fraction != null && (
        <progress aria-label={label} max={1} value={fraction} className={warn ? "warning" : ""} />
      )}
    </div>
  );
}
export function UsageGauges({ usage, limits }: { usage?: Usage; limits?: Limits }) {
  return (
    <div className="pairs">
      {keys.map((k) => (
        <Gauge key={k} label={labels[k]} value={usage?.[k]} max={limits?.[k]} budget />
      ))}
    </div>
  );
}
export function LimitsForm({ limits }: { limits?: Limits }) {
  return (
    <>
      <h3>
        额度与频率上限 <small>留空表示不限，日月按 UTC 结算</small>
      </h3>
      <div className="fields">
        {keys.map((k) => (
          <Field
            key={k}
            label={labels[k] + " 上限"}
            type="number"
            step={k.endsWith("usd") ? "any" : 1}
            min={0}
            name={k}
            defaultValue={limits?.[k] ?? ""}
          />
        ))}
      </div>
    </>
  );
}
export function readLimits(f: FormData) {
  const limits: Limits = {};
  for (const k of keys) limits[k] = field(f, k) === "" ? null : Number(field(f, k));
  return limits;
}
export function Paid({ enabled = false }: { enabled?: boolean }) {
  return <Tag tone={enabled ? "warn" : ""}>allow_paid_fallback · {String(enabled)}</Tag>;
}
