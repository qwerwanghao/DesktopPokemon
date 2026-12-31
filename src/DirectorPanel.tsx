import { useState } from "react";
import { pets, petLabels } from "./engine3d/types";
import * as ipc from "./ipc";
import { failure } from "./windows/dashboard/session";
import { Gauge } from "./windows/dashboard/Budget";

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
  Unknown: "未知 · Unknown",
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

export function DirectorPanel({
  state: s,
  connected,
}: {
  state: ipc.DirectorSnapshot | null;
  connected: boolean;
}) {
  const [error, fail] = useState("");
  const [switching, setSwitching] = useState(false);
  const b = s?.behavior;
  return (
    <section className="companion">
      <div className="spread">
        <h2>桌面伙伴</h2>
        {connected && s && <a href={"?window=preview3d&pet=" + s.pet_id}>独立预览 · {petLabels[s.pet_id]}</a>}
      </div>
      <div className="actions" role="group" aria-label="切换桌面宠物">
        {pets.map((id) => (
          <button
            key={id}
            disabled={!connected || !s || switching}
            aria-pressed={id === s?.pet_id}
            onClick={async () => {
              fail("");
              setSwitching(true);
              try {
                await ipc.behaviorEvent({ switch_pet: id });
              } catch (e) {
                fail(failure(e));
              } finally {
                setSwitching(false);
              }
            }}
          >
            {petLabels[id]}
          </button>
        ))}
      </div>
      <div className="spread">
        {s ? petLabels[s.pet_id] + "的心情" : "心情"}
        <strong>{b ? emotions[b.primary_emotion] : "—"}</strong>
      </div>
      <Gauge label="精力" value={b?.energy} max={100} />
      <Gauge label="亲密度" value={b?.bond_score} max={1000} />
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
