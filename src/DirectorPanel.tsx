import type { ReactNode } from "react";
import { petLabels, type PetId } from "./engine3d/types";
import { Icon } from "./windows/shared/icons";
import { Tag } from "./windows/dashboard/shared";
import type * as ipc from "./ipc";
export const modes: [ipc.Preset, string][] = [
  ["gentle", "温柔"],
  ["standard", "标准"],
  ["strict", "严格"],
  ["self_discipline", "自律"],
  ["dnd", "勿扰"],
];
export const kinds: Record<ipc.ReminderKind, [string, number]> = {
  drink_water: ["喝水", 60],
  stand_up: ["久坐", 45],
  look_away: ["护眼", 20],
};
export const presence = {
  Present: "在席",
  LikelyPresent: "可能在席",
  LikelyAway: "可能离席",
  Away: "推测离席",
  Locked: "已锁屏",
  Suspended: "已挂起",
  Unknown: "未知",
};
const emotions = {
  happy: "开心",
  content: "满足",
  playful: "活泼",
  mischievous: "调皮",
  sleepy: "困倦",
  bored: "无聊",
  concerned: "担心",
  annoyed: "烦躁",
  proud: "得意",
};
function Metric({ label, value, max }: { label: string; value?: number; max: number }) {
  return (
    <div className="meter">
      <div className="spread">
        <span className="actions">
          <Icon name={max === 100 ? "bolt" : "heart"} size={18} />
          {label}
        </span>
        <span>
          <strong>{value ?? "—"}</strong> / {max}
        </span>
      </div>
      <div role="meter" aria-label={label} aria-valuemin={0} aria-valuenow={value} aria-valuemax={max}>
        <i style={{ transform: "scaleX(" + Math.min(1, Math.max(0, (value ?? 0) / max)) + ")" }} />
      </div>
    </div>
  );
}

export function DirectorPanel({
  state: s,
  pet,
  children,
}: {
  state: ipc.DirectorSnapshot | null;
  pet: PetId;
  children: ReactNode;
}) {
  return (
    <section className="companion">
      <div className="actions">
        <h1>{petLabels[pet]}</h1>
        <Tag>{s ? emotions[s.behavior.primary_emotion] : "心情未知"}</Tag>
      </div>
      <div>
        <div className="spread">
          <strong>
            <span className="presence-state">{s ? presence[s.presence] : "在席未知"}</span>{" "}
            <small>置信度 {s ? Math.round(s.confidence * 100) + "%" : "—"}</small>
          </strong>
          <span className="sitting">
            累计久坐 <strong>{s ? Math.floor(s.sitting_ms / 60000) + " 分钟" : "—"}</strong>
          </span>
        </div>
        <small>键鼠静默不等于已休息</small>
      </div>
      <Metric label="精力" max={100} value={s?.behavior.energy} />
      <Metric label="亲密度" max={1000} value={s?.behavior.bond_score} />
      {children}
    </section>
  );
}
