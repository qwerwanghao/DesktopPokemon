import { useEffect, useRef, useState } from "react";
import { petLabels } from "./engine3d/types";
import * as ipc from "./ipc";

const modes: [ipc.Preset, string][] = [
  ["gentle", "温柔"],
  ["standard", "标准"],
  ["strict", "严格"],
  ["self_discipline", "自律"],
  ["dnd", "勿扰"],
];
const kinds: Record<ipc.ReminderKind, [string, number]> = {
  drink_water: ["喝水", 60],
  stand_up: ["久坐", 45],
  look_away: ["护眼", 20],
};
const presence = {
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

export function DirectorPanel({
  state: s,
  connected,
}: {
  state: ipc.DirectorSnapshot | null;
  connected: boolean;
}) {
  const [rules, setRules] = useState<ipc.Rule[]>([]);
  const [kind, setKind] = useState<ipc.ReminderKind>("drink_water");
  const [minutes, setMinutes] = useState("60");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const dialog = useRef<HTMLDialogElement>(null);
  const active = s?.active;
  const recovery = s?.recovery;
  const behavior = s?.behavior;
  function fail(e: unknown) {
    setError(e instanceof Error ? e.message : JSON.stringify(e));
  }
  async function run(command: Promise<unknown>, reload = false) {
    setError("");
    setNotice("");
    try {
      await command;
      if (reload) setRules((await ipc.listRules()) ?? []);
    } catch (e) {
      fail(e);
    }
  }
  useEffect(() => {
    if (connected)
      void ipc
        .listRules()
        .then((data) => setRules(data ?? []))
        .catch(fail);
  }, [connected]);
  const readings = [
    ["在席估计", s ? presence[s.presence] + " · " + Math.round(s.confidence * 100) + "%" : "—"],
    ["累计久坐", s ? Math.floor(s.sitting_ms / 60000) + " 分钟" : "—"],
    ["舞台", s ? (s.manual_hidden ? "手动隐藏" : s.auto_hidden_for_dnd ? "专注自动隐藏" : "正常") : "—"],
    [s ? petLabels[s.pet_id] + "的心情" : "心情", behavior ? emotions[behavior.primary_emotion] : "—"],
    ["精力 / 亲密度", behavior ? Math.round(behavior.energy) + " / " + Math.round(behavior.bond_score) : "—"],
  ];
  return (
    <section className="director">
      <div className="row">
        <h2>M7 在席、提醒与干预控制</h2>
        {connected && s && (
          <a href={"?window=preview3d&pet=" + s.pet_id}>预览{petLabels[s.pet_id]}与技能</a>
        )}
        <button
          disabled={!connected}
          className="emergency"
          onClick={() => {
            setError("");
            setNotice("");
            void ipc
              .emergencyRecover()
              .then((result) => {
                if (result)
                  setNotice("紧急解除已执行，恢复 " + result.restored + " 项快照，进入 15 分钟冷静期。");
              })
              .catch(fail);
          }}
        >
          紧急解除并恢复系统状态 <kbd>Ctrl+Alt+Shift+Esc</kbd>
        </button>
      </div>
      <dl className="metrics">
        {readings.map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <div className="controls" role="group" aria-label="干预模式">
        {modes.map(([mode, title]) => (
          <button
            key={mode}
            disabled={!s}
            aria-pressed={s?.mode === mode}
            onClick={() => run(ipc.setMode(mode))}
          >
            {title}
          </button>
        ))}
        <label>
          <input
            type="checkbox"
            checked={s?.lock_opt_in ?? false}
            disabled={!s}
            onChange={(e) =>
              e.target.checked ? dialog.current?.showModal() : void run(ipc.setLockOptIn(false))
            }
          />
          独立授权锁屏 · L1-OptIn
        </label>
      </div>
      <dialog ref={dialog} aria-labelledby="lock-title">
        <h2 id="lock-title">允许自律模式锁定电脑？</h2>
        <p>
          提醒升级至最高档时，Windows
          会锁定当前会话，需要你自行登录。紧急解除可中止干预、恢复音量和窗口，无法解锁系统。
        </p>
        <p>
          {s?.hotkey.registered
            ? "可按 Ctrl+Alt+Shift+Esc 紧急解除。"
            : "全局热键不可用，请用托盘或主控的紧急解除。"}{" "}
          取消勾选即可撤回授权。
        </p>
        <form method="dialog" className="controls">
          <button>取消</button>
          <button className="emergency" onClick={() => run(ipc.setLockOptIn(true))}>
            明确授权锁屏
          </button>
        </form>
      </dialog>
      {s && recovery && (
        <p>
          全局热键 · {s.hotkey.registered ? "已注册" : s.hotkey.error}　启动对账 · 已恢复或清理{" "}
          {recovery.restored} 项，已中断 {recovery.interrupted} 项，待核验 {recovery.reverify} 项，需人工检查{" "}
          {recovery.manual_review} 项
        </p>
      )}
      {!!notice && <p role="status">{notice}</p>}
      {(error || s?.error) && <p role="alert">{error || s?.error}</p>}
      {active && (
        <div className="controls reminder">
          <strong>
            {active.title} · R{active.rung}
          </strong>
          {active.verification_class === "system_inferred" && "系统推测已休息，待你确认"}
          <button onClick={() => run(ipc.confirmReminder(active.run_id))}>确认已完成</button>
          <button onClick={() => run(ipc.skipReminder(active.run_id))}>跳过</button>
        </div>
      )}
      <hr />
      <form
        className="controls"
        onSubmit={(e) => {
          e.preventDefault();
          void run(ipc.saveRule({ operation: "create", rule_type: kind, minutes: Number(minutes) }), true);
        }}
      >
        <strong>提醒规则</strong>
        <select
          aria-label="提醒类型"
          value={kind}
          onChange={(e) => {
            const next = e.target.value as ipc.ReminderKind;
            setKind(next);
            setMinutes(String(kinds[next][1]));
          }}
        >
          {Object.entries(kinds).map(([k, [name]]) => (
            <option key={k} value={k}>
              {name}
            </option>
          ))}
        </select>
        <label>
          每{" "}
          <input
            aria-label="间隔分钟"
            type="number"
            required
            min={1}
            max={1440}
            value={minutes}
            onChange={(e) => setMinutes(e.target.value)}
          />{" "}
          分钟
        </label>
        <button disabled={!s}>添加提醒</button>
      </form>
      {rules.map((rule) => (
        <div className="row rule" key={rule.id}>
          <label>
            <input
              type="checkbox"
              checked={rule.enabled}
              onChange={(e) =>
                run(ipc.saveRule({ operation: "toggle", id: rule.id, enabled: e.target.checked }), true)
              }
            />
            {rule.title} {rule.schedule_json?.minutes && " · 每 " + rule.schedule_json.minutes + " 分钟"}
          </label>
          <button onClick={() => run(ipc.deleteRule(rule.id), true)}>删除</button>
        </div>
      ))}
    </section>
  );
}
