import { useRef, useState } from "react";
import { kinds, modes } from "../../DirectorPanel";
import * as ipc from "../../ipc";
import {
  doneCount,
  formatMinute,
  formatNextDue,
  formatScheduleRestSummary,
  formatWorkSchedule,
  parseMinute,
  validateWindows,
  WEEKDAY_LABELS,
  WORKDAY_PRESET,
} from "../shared/reminders";
import { useAction, useDashboard, useRead } from "./session";
import {
  Check,
  Confirm,
  Disclosure,
  Segments,
  Field,
  field,
  Hotkeys,
  PauseControl,
  Reminder,
  Select,
  Tag,
} from "./shared";

const isCustom = (kind: ipc.RuleKind) => kind === "custom_schedule" || kind === "custom_condition";
export function minutes(rule: ipc.Rule) {
  return rule.schedule_json.minutes ?? (rule.schedule_json.interval_ms ?? 0) / 60000;
}
function WorkScheduleEditor({
  enabled,
  setEnabled,
  days,
  setDays,
  windows,
  setWindows,
  error,
}: {
  enabled: boolean;
  setEnabled: (v: boolean) => void;
  days: number[];
  setDays: (v: number[]) => void;
  windows: ipc.TimeWindow[];
  setWindows: (v: ipc.TimeWindow[]) => void;
  error: string;
}) {
  function toggleDay(day: number) {
    setDays(
      days.includes(day) ? days.filter((d) => d !== day) : [...days, day].sort((a, b) => a - b),
    );
  }
  function updateWindow(index: number, part: "start_minute" | "end_minute", raw: string) {
    const parsed = parseMinute(raw);
    if (parsed === null) return;
    setWindows(windows.map((w, i) => (i === index ? { ...w, [part]: parsed } : w)));
  }
  return (
    <div className="schedule-editor">
      <div className="spread">
        <Segments
          label="生效时段"
          names={["全天生效", "工作时段"]}
          current={enabled ? 1 : 0}
          select={(i) => setEnabled(i === 1)}
        />
        {enabled && (
          <button
            type="button"
            onClick={() => {
              setDays([...WORKDAY_PRESET.days]);
              setWindows(WORKDAY_PRESET.windows.map((w) => ({ ...w })));
            }}
          >
            套用工作日预设
          </button>
        )}
      </div>
      {enabled && (
        <>
          <div className="weekday-picks" role="group" aria-label="生效日期">
            {WEEKDAY_LABELS.map(([day, name]) => (
              <button
                key={day}
                type="button"
                aria-pressed={days.includes(day)}
                onClick={() => toggleDay(day)}
              >
                {name}
              </button>
            ))}
          </div>
          <div className="window-list">
            {windows.map((w, i) => (
              <div className="window-row" key={i}>
                <input
                  type="time"
                  aria-label={`第 ${i + 1} 段开始`}
                  value={formatMinute(w.start_minute)}
                  onChange={(e) => updateWindow(i, "start_minute", e.target.value)}
                />
                <span>至</span>
                <input
                  type="time"
                  aria-label={`第 ${i + 1} 段结束`}
                  value={formatMinute(w.end_minute)}
                  onChange={(e) => updateWindow(i, "end_minute", e.target.value)}
                />
                {windows.length > 1 && (
                  <button
                    type="button"
                    aria-label="移除时段"
                    onClick={() => setWindows(windows.filter((_, idx) => idx !== i))}
                  >
                    移除
                  </button>
                )}
              </div>
            ))}
            {windows.length < 6 && (
              <button
                type="button"
                onClick={() => {
                  const last = windows[windows.length - 1];
                  const start = Math.min(1380, (last?.end_minute ?? 840) + 60);
                  const end = Math.min(1440, start + 60);
                  if (start < end) setWindows([...windows, { start_minute: start, end_minute: end }]);
                }}
              >
                添加时段
              </button>
            )}
          </div>
          <small>{formatScheduleRestSummary({ days, windows })}</small>
          {error && <p role="alert">{error}</p>}
        </>
      )}
    </div>
  );
}
export function EditRule({
  rule,
  initial,
  done,
  cancel,
}: {
  rule?: ipc.Rule;
  initial?: ipc.ReminderKind;
  done: () => void;
  cancel?: () => void;
}) {
  const [kind, select] = useState<ipc.RuleKind>(rule?.rule_type ?? initial ?? "drink_water");
  const initialWs = rule?.schedule_json.work_schedule ?? null;
  const [scheduleEnabled, setScheduleEnabled] = useState(!!initialWs);
  const [days, setDays] = useState<number[]>(() =>
    initialWs ? [...initialWs.days] : [...WORKDAY_PRESET.days],
  );
  const [windows, setWindows] = useState<ipc.TimeWindow[]>(() =>
    initialWs
      ? initialWs.windows.map((w) => ({ ...w }))
      : WORKDAY_PRESET.windows.map((w) => ({ ...w })),
  );
  const [scheduleError, setScheduleError] = useState("");
  const { run, disabled } = useAction();
  const custom = isCustom(kind);
  const form = useRef<HTMLFormElement>(null);
  function save() {
    if (scheduleEnabled) {
      const invalid = validateWindows(days, windows);
      if (invalid) {
        setScheduleError(invalid);
        return;
      }
    }
    setScheduleError("");
    const work_schedule = scheduleEnabled ? { days, windows } : undefined;
    const clear_work_schedule = !scheduleEnabled && !!initialWs;
    const f = new FormData(form.current!);
    const interval = +field(f, "minutes");
    void run(async () => {
      if (isCustom(kind)) {
        await ipc.saveRule({
          operation: "custom",
          id: rule?.id,
          title: field(f, "title"),
          condition: kind === "custom_condition",
          repeat: f.has("repeat"),
          minutes: interval,
          work_schedule,
          clear_work_schedule,
        });
      } else if (rule) {
        await ipc.saveRule({
          operation: "update",
          id: rule.id,
          minutes: interval,
          work_schedule,
          clear_work_schedule,
        });
      } else {
        await ipc.saveRule({
          operation: "create",
          rule_type: kind as ipc.ReminderKind,
          minutes: interval,
          work_schedule,
        });
      }
      done();
    });
  }
  return (
    <form
      ref={form}
      className="rule-form"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <div className="actions">
        <label>
          提醒类型
          <select
            disabled={!!initial || (!!rule && !custom)}
            value={kind}
            onChange={(e) => select(e.target.value as ipc.RuleKind)}
          >
            {(!rule || !custom) &&
              Object.entries(kinds).map(([key, [label]]) => (
                <option key={key} value={key}>
                  {label}
                </option>
              ))}
            {(!rule || custom) && (
              <>
                <option value="custom_schedule">自定义定时</option>
                <option value="custom_condition">自定义活跃时长</option>
              </>
            )}
          </select>
        </label>
        {custom && <Field name="title" label="提醒内容" required defaultValue={rule?.title} />}
        <Field
          key={kind}
          name="minutes"
          type="number"
          label={kind === "custom_condition" ? "活跃分钟" : "间隔分钟"}
          required
          min={1}
          max={custom ? 10080 : 1440}
          defaultValue={rule ? minutes(rule) : custom ? 30 : kinds[kind as ipc.ReminderKind][1]}
        />
        {custom && <Check name="repeat" label="重复" value={rule?.schedule_json.repeat ?? true} />}
      </div>
      <WorkScheduleEditor
        enabled={scheduleEnabled}
        setEnabled={(v) => {
          setScheduleEnabled(v);
          setScheduleError("");
        }}
        days={days}
        setDays={(v) => {
          setDays(v);
          setScheduleError("");
        }}
        windows={windows}
        setWindows={(v) => {
          setWindows(v);
          setScheduleError("");
        }}
        error={scheduleError}
      />
      <div className="actions">
        <button className="primary" disabled={disabled}>
          {rule ? "保存修改" : "添加提醒"}
        </button>
        {cancel && (
          <button type="button" onClick={cancel}>
            取消
          </button>
        )}
      </div>
    </form>
  );
}
function Rules() {
  const { tick, director } = useDashboard();
  const { data, error, reload } = useRead(ipc.listRules, tick);
  const [editing, edit] = useState("");
  const { run, disabled } = useAction();
  const summaries = director?.reminders;
  const pausedUntil = director?.paused_until_ms ?? null;
  return (
    <section>
      <div className="spread">
        <h2>提醒规则</h2>
        <div className="actions">
          <PauseControl />
          <button disabled={disabled} onClick={reload}>
            刷新规则
          </button>
        </div>
      </div>
      <EditRule done={reload} />
      {error && <p role="alert">{error}</p>}
      {data?.length === 0 && <p>尚未设置提醒。</p>}
      {data?.map((r) => {
        const summary = summaries?.find((s) => s.rule_id === r.id);
        return (
          <article key={r.id}>
            {editing === r.id ? (
              <EditRule
                rule={r}
                cancel={() => edit("")}
                done={() => {
                  edit("");
                  reload();
                }}
              />
            ) : (
              <div className="spread">
                <div>
                  <label className="check">
                    <input
                      role="switch"
                      type="checkbox"
                      disabled={disabled}
                      checked={r.enabled}
                      onChange={(e) => {
                        const enabled = e.target.checked;
                        void run(async () => {
                          await ipc.saveRule({ operation: "toggle", id: r.id, enabled });
                          reload();
                        });
                      }}
                    />
                    {r.title}
                  </label>
                  <div className="rule-meta">
                    <small>{formatNextDue(summary, pausedUntil)}</small>
                    {summary && (
                      <small>
                        今日完成 {doneCount(summary)} 次
                        {summary.inferred_today > 0 ? ` · 待确认 ${summary.inferred_today}` : ""}
                      </small>
                    )}
                    <small>{formatWorkSchedule(r.schedule_json.work_schedule)}</small>
                  </div>
                </div>
                <div className="actions">
                  <Tag>
                    {r.rule_type === "custom_condition" ? "活跃 " : ""}
                    {minutes(r)} 分钟 · {r.schedule_json.repeat === false ? "一次" : "重复"}
                  </Tag>
                  <button onClick={() => edit(r.id)}>编辑</button>
                  <Confirm
                    label="删除"
                    title="删除提醒规则？"
                    disabled={disabled}
                    confirm={() =>
                      run(async () => {
                        await ipc.deleteRule(r.id);
                        reload();
                      })
                    }
                  >
                    <p>{r.title}</p>
                  </Confirm>
                </div>
              </div>
            )}
          </article>
        );
      })}
    </section>
  );
}
export function LockPermission() {
  const dialog = useRef<HTMLDialogElement>(null);
  const { director } = useDashboard();
  const { run, disabled } = useAction();
  return (
    <>
      <label className="check">
        <input
          type="checkbox"
          disabled={disabled || !director}
          checked={director?.lock_opt_in ?? false}
          onChange={(e) =>
            e.target.checked ? dialog.current?.showModal() : void run(() => ipc.setLockOptIn(false), true)
          }
        />
        独立授权锁屏 · L1-OptIn
      </label>
      <dialog ref={dialog} aria-label="锁屏独立授权">
        <h2>允许高强度提醒锁定电脑？</h2>
        <p>授权且模式允许时，最高档干预会锁定 Windows 会话，需要自行登录。取消勾选可撤回授权。</p>
        <p>
          {director?.hotkey.registered ? "按 Ctrl+Alt+Shift+Esc" : "热键不可用，请用托盘或主控面板"}{" "}
          可紧急恢复音量与窗口，无法解锁系统。
        </p>
        <div className="actions">
          <button onClick={() => dialog.current?.close()}>取消</button>
          <button
            className="urgent"
            disabled={disabled}
            onClick={() => {
              dialog.current?.close();
              void run(() => ipc.setLockOptIn(true), true);
            }}
          >
            明确授权锁屏
          </button>
        </div>
      </dialog>
    </>
  );
}
function Policy() {
  const { settings, director, announce } = useDashboard();
  const p = settings?.policy;
  const { run, disabled } = useAction();
  return (
    <section>
      <div className="spread">
        <h2>提醒方式</h2>
        <Tag>
          {modes.find(([mode]) => mode === director?.mode)?.[1] ??
            (director?.mode === "custom" ? "自定义" : "待连接")}
        </Tag>
      </div>
      <Segments
        label="提醒方式"
        names={modes.map(([, name]) => name)}
        current={modes.findIndex(([mode]) => mode === director?.mode)}
        disabled={disabled}
        select={(index) => void run(() => ipc.setMode(modes[index][0]), true)}
      />
      <Disclosure title="高级干预选项">
        <div className="spread">
          <LockPermission />
          <Hotkeys />
        </div>
        <h3>自定义策略</h3>
        <form
          key={JSON.stringify(p)}
          onSubmit={(e) => {
            e.preventDefault();
            const f = new FormData(e.currentTarget);
            void run(async () => {
              await ipc.savePolicy({
                mode: "custom",
                max_rung: field(f, "max_rung") as ipc.Policy["max_rung"],
                volume_dim_percent: +field(f, "volume_dim_percent"),
                grace_seconds: +field(f, "grace_seconds"),
                allow_media_pause: f.has("allow_media_pause"),
                allow_minimize: f.has("allow_minimize"),
                allow_overlay: f.has("allow_overlay"),
                allow_lock_screen: f.has("allow_lock_screen"),
              });
              announce({ text: "已提交自定义策略，等待状态更新。" });
            }, true);
          }}
        >
          <div className="fields">
            <Select
              name="max_rung"
              label="最高强度"
              choices={["R0", "R1", "R2", "R3", "R4"]}
              value={p?.max_rung}
            />
            <Field
              label="音量调低比例 %"
              name="volume_dim_percent"
              type="number"
              required
              min={0}
              max={100}
              defaultValue={p?.volume_dim_percent}
            />
            <Field
              label="宽限期（秒）"
              name="grace_seconds"
              type="number"
              required
              min={1}
              max={86400}
              defaultValue={p?.grace_seconds}
            />
          </div>
          <div className="actions">
            <Check name="allow_media_pause" label="暂停媒体" value={p?.allow_media_pause} />
            <Check name="allow_minimize" label="最小化窗口" value={p?.allow_minimize} />
            <Check name="allow_overlay" label="休息遮罩" value={p?.allow_overlay} />
            <Check name="allow_lock_screen" label="允许锁屏（另需独立授权）" value={p?.allow_lock_screen} />
            <button className="primary" disabled={disabled || !p}>
              保存并启用自定义策略
            </button>
          </div>
        </form>
        <Tag>[V1-Optional] 干预剧本拖拽编辑器 · 已停用</Tag>
      </Disclosure>
    </section>
  );
}
export function Reminders() {
  return (
    <div className="stack">
      <Reminder />
      <Policy />
      <Rules />
    </div>
  );
}
