import { useEffect, useRef, useState } from "react";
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
  PauseControl,
  Reminder,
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
const MODE_DESCRIPTIONS: Record<ipc.Preset, string> = {
  gentle: "温柔提醒：仅用桌面气泡和伙伴动画轻声提示，不打断正在进行的工作，最多等待 10 分钟。",
  standard: "标准陪伴：先轻声提醒，5 分钟未回应后温和加强提示，并可弹出随时可跳过的休息遮罩。",
  strict: "严格督促：3 分钟未处理会逐步加强提醒，可临时降低音量、暂停媒体或最小化普通窗口，提醒你按时休息。",
  self_discipline:
    "强力自律：90 秒未处理即加强提醒；若已在下方授权锁屏，最高可自动锁定电脑督促休息。",
  dnd: "静默勿扰：专注期间不弹窗也不干预桌面，仅在后台安静记录提醒状态。",
  custom: "自定义策略：按你在下方设定的等待时长、音量调节和桌面干预动作执行，可随时一键切回预设模式。",
};

export function computeMaxRung(input: {
  allow_lock_screen: boolean;
  allow_overlay: boolean;
  allow_media_pause: boolean;
  allow_minimize: boolean;
  volume_dim_percent: number;
}): ipc.Policy["max_rung"] {
  if (input.allow_lock_screen) return "R4";
  if (input.allow_overlay) return "R3";
  if (input.allow_media_pause || input.allow_minimize || input.volume_dim_percent > 0) return "R2";
  return "R1";
}

export function isLockScreenActive(
  lockOptIn: boolean,
  mode: ipc.Preset | undefined,
  policy: Pick<ipc.Policy, "allow_lock_screen" | "max_rung" | "allow_overlay"> | undefined,
): boolean {
  if (!lockOptIn) return false;
  if (mode === "self_discipline") return true;
  return (
    mode === "custom" &&
    Boolean(policy?.allow_lock_screen) &&
    policy?.max_rung === "R4" &&
    Boolean(policy?.allow_overlay)
  );
}

function Policy() {
  const { settings, director, announce } = useDashboard();
  const p = settings?.policy;
  const { run, disabled } = useAction();
  const lockDialog = useRef<HTMLDialogElement>(null);
  const lockOptIn = director?.lock_opt_in ?? settings?.lock_screen_opt_in ?? false;
  const activeMode = director?.mode ?? p?.mode;
  const effectiveLockActive = isLockScreenActive(lockOptIn, activeMode, p);

  const [graceInput, setGraceInput] = useState(String(p?.grace_seconds ?? 300));
  const [volumeDim, setVolumeDim] = useState(p?.volume_dim_percent ?? 50);
  const [allowMediaPause, setAllowMediaPause] = useState(p?.allow_media_pause ?? false);
  const [allowMinimize, setAllowMinimize] = useState(p?.allow_minimize ?? false);
  const [allowOverlay, setAllowOverlay] = useState(p?.allow_overlay ?? true);
  const [allowLock, setAllowLock] = useState(effectiveLockActive);

  const policySignature = p
    ? [
        p.mode,
        p.max_rung,
        p.grace_seconds,
        p.volume_dim_percent,
        p.allow_media_pause,
        p.allow_minimize,
        p.allow_overlay,
        p.allow_lock_screen,
      ].join("|")
    : "";
  const lockSyncSignature = `${activeMode ?? ""}|${lockOptIn}|${effectiveLockActive}`;
  const prevPolicySig = useRef(policySignature);
  const prevLockSyncSig = useRef(lockSyncSignature);

  useEffect(() => {
    if (!p || prevPolicySig.current === policySignature) return;
    prevPolicySig.current = policySignature;
    setGraceInput(String(p.grace_seconds));
    setVolumeDim(p.volume_dim_percent);
    setAllowMediaPause(p.allow_media_pause);
    setAllowMinimize(p.allow_minimize);
    setAllowOverlay(p.allow_overlay);
    setAllowLock(effectiveLockActive);
  }, [p, policySignature, effectiveLockActive]);

  useEffect(() => {
    if (prevLockSyncSig.current === lockSyncSignature) return;
    prevLockSyncSig.current = lockSyncSignature;
    setAllowLock(effectiveLockActive);
  }, [lockSyncSignature, effectiveLockActive]);

  function buildCustomPolicy(overrides?: { allowLock?: boolean; allowOverlay?: boolean }): ipc.Policy {
    const nextLock = overrides?.allowLock ?? allowLock;
    const nextOverlay = nextLock ? true : (overrides?.allowOverlay ?? allowOverlay);
    const graceSeconds = Math.max(1, Math.min(86400, Math.round(Number(graceInput) || p?.grace_seconds || 300)));
    return {
      mode: "custom",
      max_rung: computeMaxRung({
        allow_lock_screen: nextLock,
        allow_overlay: nextOverlay,
        allow_media_pause: allowMediaPause,
        allow_minimize: allowMinimize,
        volume_dim_percent: volumeDim,
      }),
      volume_dim_percent: volumeDim,
      grace_seconds: graceSeconds,
      allow_media_pause: allowMediaPause,
      allow_minimize: allowMinimize,
      allow_overlay: nextOverlay,
      allow_lock_screen: nextLock,
    };
  }

  function handleConfirmLock() {
    lockDialog.current?.close();
    void run(async () => {
      await ipc.setLockOptIn(true);
      if (activeMode !== "self_discipline" && p) {
        await ipc.savePolicy(buildCustomPolicy({ allowLock: true, allowOverlay: true }));
        setAllowOverlay(true);
      }
      setAllowLock(true);
      announce({ text: "已授权并启用自动锁屏干预。" });
    }, true);
  }

  function handleDisableLock() {
    void run(async () => {
      await ipc.setLockOptIn(false);
      if (activeMode === "custom" && p) {
        await ipc.savePolicy(buildCustomPolicy({ allowLock: false }));
      }
      setAllowLock(false);
      announce({ text: "已关闭自动锁屏并撤回锁屏授权。" });
    }, true);
  }

  return (
    <section>
      <div className="spread">
        <h2>提醒方式</h2>
        <Tag>
          {modes.find(([mode]) => mode === activeMode)?.[1] ??
            (activeMode === "custom" ? "自定义" : "待连接")}
        </Tag>
      </div>
      <Segments
        label="提醒方式"
        names={modes.map(([, name]) => name)}
        current={modes.findIndex(([mode]) => mode === activeMode)}
        disabled={disabled}
        select={(index) => void run(() => ipc.setMode(modes[index][0]), true)}
      />
      <p className="mode-summary">
        {activeMode
          ? MODE_DESCRIPTIONS[activeMode]
          : "连接桌面服务后，可选择提醒出现时伙伴的介入强度与方式。"}
      </p>
      <Disclosure title="高级干预选项">
        <form
          className="policy-form"
          onSubmit={(e) => {
            e.preventDefault();
            const policy = buildCustomPolicy();
            void run(async () => {
              await ipc.savePolicy(policy);
              announce({ text: "已保存自定义提醒策略。" });
            }, true);
          }}
        >
          <div className="policy-group">
            <h3>升级节奏与音量</h3>
            <div className="policy-pacing">
              <label className="policy-field">
                <span>升级前等待（秒）</span>
                <input
                  name="grace_seconds"
                  type="number"
                  required
                  min={1}
                  max={86400}
                  value={graceInput}
                  disabled={disabled || !p}
                  onChange={(e) => setGraceInput(e.target.value)}
                />
                <small>提醒出现后等待多久未处理才加强提醒。</small>
              </label>
              <label className="policy-slider">
                <div className="spread">
                  <span>临时降低系统音量（%）</span>
                  <output>{volumeDim === 0 ? "0%（不调音量）" : `${volumeDim}%`}</output>
                </div>
                <input
                  name="volume_dim_percent"
                  type="range"
                  min={0}
                  max={100}
                  step={5}
                  value={volumeDim}
                  disabled={disabled || !p}
                  onChange={(e) => setVolumeDim(Number(e.target.value))}
                />
                <small>设为 0% 表示不调音量；休息结束后会自动恢复原音量。</small>
              </label>
            </div>
          </div>

          <div className="policy-group">
            <h3>允许的桌面干预动作</h3>
            <div className="policy-switches">
              <label className="switch-row">
                <span className="switch-copy">
                  <strong>暂停媒体播放</strong>
                  <small>提醒升级时暂停正在播放的视频或音乐</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  name="allow_media_pause"
                  checked={allowMediaPause}
                  disabled={disabled || !p}
                  onChange={(e) => setAllowMediaPause(e.target.checked)}
                />
              </label>

              <label className="switch-row">
                <span className="switch-copy">
                  <strong>最小化当前窗口</strong>
                  <small>仅作用于普通权限窗口，不会强制关闭应用</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  name="allow_minimize"
                  checked={allowMinimize}
                  disabled={disabled || !p}
                  onChange={(e) => setAllowMinimize(e.target.checked)}
                />
              </label>

              <label className="switch-row">
                <span className="switch-copy">
                  <strong>弹出休息遮罩</strong>
                  <small>
                    {allowLock
                      ? "显示倒计时休息提示层（开启自动锁屏时需保持启用）"
                      : "显示倒计时休息提示层，可随时点击跳过"}
                  </small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  name="allow_overlay"
                  checked={allowLock || allowOverlay}
                  disabled={disabled || !p || allowLock}
                  onChange={(e) => setAllowOverlay(e.target.checked)}
                />
              </label>

              <label className="switch-row check danger-switch">
                <span className="switch-copy">
                  <strong>高危：允许自动锁定电脑</strong>
                  <small>提醒升至最高档时自动锁定电脑；开启需二次确认，关闭后同步撤回授权</small>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="高危：允许自动锁定电脑"
                  checked={allowLock}
                  disabled={disabled || !director}
                  onChange={(e) => {
                    if (e.target.checked) lockDialog.current?.showModal();
                    else handleDisableLock();
                  }}
                />
              </label>
            </div>
          </div>

          <div className="actions">
            <button type="submit" className="primary" disabled={disabled || !p}>
              保存自定义提醒策略
            </button>
          </div>
        </form>

        <dialog ref={lockDialog} aria-label="锁屏独立授权">
          <h2>允许自动锁定电脑？</h2>
          <p>
            确认后将同时授权锁屏并启用该干预动作。当提醒升级到最高档时，系统可能会直接锁定 Windows
            会话，需要你重新登录。随时关闭此开关即可撤回授权。
          </p>
          <p>
            {director?.hotkey.registered ? "按 Ctrl+Alt+Shift+Esc" : "热键不可用，请用托盘或控制中心"}{" "}
            可紧急恢复音量与窗口，但无法解锁已锁定的系统。
          </p>
          <div className="actions">
            <button type="button" onClick={() => lockDialog.current?.close()}>
              取消
            </button>
            <button type="button" className="urgent" disabled={disabled} onClick={handleConfirmLock}>
              确认授权并启用
            </button>
          </div>
        </dialog>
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
