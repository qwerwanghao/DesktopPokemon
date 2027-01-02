import { lazy, Suspense, useState } from "react";
import { kinds, DirectorPanel } from "../../DirectorPanel";
import { type PetId, type PetPackManifest } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { Icon } from "../shared/icons";
import { doneCount, formatNextDue, formatWorkSchedule } from "../shared/reminders";
import { EditRule, minutes } from "./Reminders";
import { PetPickerDialog } from "./PetPickerDialog";
import { useDashboard, useRead, useAction } from "./session";
import { PauseControl, Reminder, Tag } from "./shared";

const PetShowcase3D = lazy(() => import("./PetShowcase3D"));
const care = [
  ["drink_water", "喝水", "drop"],
  ["stand_up", "久坐", "walk"],
  ["look_away", "护眼", "eye"],
] as const;
function Care() {
  const { tick, director } = useDashboard();
  const { data, error, reload } = useRead(ipc.listRules, tick);
  const { run, disabled } = useAction();
  const [edit, setEdit] = useState<ipc.ReminderKind>();
  const summaries = director?.reminders;
  const totalDone = summaries?.reduce((sum, s) => sum + doneCount(s), 0) ?? null;
  const pausedUntil = director?.paused_until_ms ?? null;
  const customSummaries = summaries?.filter(
    (s) => s.enabled && (s.rule_type === "custom_schedule" || s.rule_type === "custom_condition"),
  );
  return (
    <section className="care">
      <div className="spread care-header">
        <div className="actions">
          <h2>今日照顾</h2>
          <Tag>{totalDone === null ? "今日 — 次" : `今日完成 ${totalDone} 次`}</Tag>
        </div>
        <PauseControl />
      </div>
      {error && <p role="alert">{error}</p>}
      {care.map(([type, label, icon]) => {
        const matching = data?.filter((r) => r.rule_type === type);
        const rule = matching?.find((r) => r.enabled) ?? matching?.[0];
        const summary =
          (rule && summaries?.find((s) => s.rule_id === rule.id)) ??
          summaries?.find((s) => s.rule_type === type && s.enabled) ??
          summaries?.find((s) => s.rule_type === type);
        const interval = rule ? minutes(rule) : summary?.interval_minutes ?? kinds[type][1];
        const done = summary ? doneCount(summary) : null;
        const progress =
          summary?.interval_ms && summary.interval_ms > 0
            ? Math.min(1, Math.max(0, summary.credited_ms / summary.interval_ms))
            : 0;
        return (
          <div className="care-line" key={type}>
            <div className="spread">
              <div className="actions">
                <Icon name={icon} />
                <strong>{label}</strong>
                {done !== null && <Tag tone={done > 0 ? "good" : ""}>{done} 次</Tag>}
                {summary && summary.inferred_today > 0 && (
                  <small>待确认 {summary.inferred_today}</small>
                )}
              </div>
              <div className="actions">
                <button
                  aria-label={"编辑" + label + "间隔"}
                  disabled={!data}
                  onClick={() => setEdit(edit === type ? undefined : type)}
                >
                  {rule ? interval + " 分钟" : data ? "设置 " + interval + " 分钟" : "待连接"}
                  <Icon name="next" size={16} />
                </button>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label={label}
                  checked={!!rule?.enabled}
                  disabled={disabled || !data}
                  onChange={() =>
                    void run(async () => {
                      await ipc.saveRule(
                        rule
                          ? { operation: "toggle", id: rule.id, enabled: !rule.enabled }
                          : { operation: "create", rule_type: type, minutes: interval },
                      );
                      reload();
                    })
                  }
                />
              </div>
            </div>
            <div className="care-meta">
              <div className="spread">
                <small>{formatNextDue(summary, pausedUntil)}</small>
                {summary?.work_schedule && (
                  <small className="care-schedule">{formatWorkSchedule(summary.work_schedule)}</small>
                )}
              </div>
              <div className="care-progress" aria-hidden="true">
                <i style={{ transform: `scaleX(${progress})` }} />
              </div>
            </div>
            {matching && matching.length > 1 && (
              <small>这里只控制一条提醒，全部 {matching.length} 条可在「提醒」中管理。</small>
            )}
            {edit === type && (
              <EditRule
                key={rule?.id}
                initial={type}
                rule={rule}
                done={() => {
                  setEdit(undefined);
                  reload();
                }}
                cancel={() => setEdit(undefined)}
              />
            )}
          </div>
        );
      })}
      {customSummaries && customSummaries.length > 0 && (
        <div className="care-custom">
          {customSummaries.slice(0, 3).map((s) => (
            <div className="spread" key={s.rule_id}>
              <small>{s.title}</small>
              <small>
                {formatNextDue(s, pausedUntil)} · {doneCount(s)} 次
              </small>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
function Companion({ pet }: { pet: PetId }) {
  const { director: s, live, target } = useDashboard();
  const { run, disabled } = useAction();
  const stage = live?.status;
  const on = !!stage?.stage && !stage.hidden && !s?.auto_hidden_for_dnd;
  return (
    <DirectorPanel state={s} pet={pet}>
      <label className="spread">
        <span className="actions">
          <Icon name="stage" size={19} />
          显示桌面伙伴 {s?.auto_hidden_for_dnd && <small>专注中，暂时隐藏</small>}
        </span>
        <input
          role="switch"
          type="checkbox"
          checked={on}
          disabled={disabled || !stage || (!stage.stage && !target) || s?.auto_hidden_for_dnd}
          onChange={() =>
            void run(() =>
              ipc.changeWindow(!stage?.stage ? "open_stage" : on ? "hide_stage" : "show_stage"),
            )
          }
        />
      </label>
    </DirectorPanel>
  );
}
export function Overview() {
  const { director, visible } = useDashboard();
  const [preview, choose] = useState<PetId>("pikachu");
  const [pack, setPack] = useState<PetPackManifest>();
  const pet = director?.pet_id ?? preview;
  const external = preview === pet ? pack : undefined;
  return (
    <div className="stack overview-stack">
      <Reminder />
      <div className="home">
        <section className="showcase" data-pet={pet}>
          <div className="spread">
            <h2>{external ? external.display_name + " · 仅预览" : "我的伙伴"}</h2>
            <PetPickerDialog
              pet={pet}
              choose={(id, m) => {
                choose(id);
                setPack(m);
              }}
            />
          </div>
          <div className="platform">
            {visible && (
              <Suspense fallback={<small>正在准备模型…</small>}>
                <PetShowcase3D key={pet + ":" + external?.pack_id} pet={pet} pack={external?.pack_id} />
              </Suspense>
            )}
          </div>
          <small className="actions">
            <Icon name="rotate" size={20} />
            拖动旋转 · 360°
          </small>
        </section>
        <Companion pet={pet} />
        <Care />
      </div>
    </div>
  );
}
