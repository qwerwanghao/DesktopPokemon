import { useRef, useState } from "react";
import { kinds, modes } from "../../DirectorPanel";
import * as ipc from "../../ipc";
import { useAction, useDashboard, useRead } from "./session";
import { Check, Confirm, Disclosure, Segments, Field, field, Hotkeys, Reminder, Select, Tag } from "./shared";

const isCustom = (kind: ipc.RuleKind) => kind === "custom_schedule" || kind === "custom_condition";
export function minutes(rule: ipc.Rule) {
  return rule.schedule_json.minutes ?? (rule.schedule_json.interval_ms ?? 0) / 60000;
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
  const { run, disabled } = useAction();
  const custom = isCustom(kind);
  const replace = useRef<HTMLDialogElement>(null);
  const form = useRef<HTMLFormElement>(null);
  function save() {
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
        });
      } else {
        await ipc.saveRule({ operation: "create", rule_type: kind as ipc.ReminderKind, minutes: interval });
        // The native contract has no in-place update for built-in rules.
        if (rule) {
          try {
            await ipc.deleteRule(rule.id);
          } catch {
            done();
            throw Error("已提交新规则，但旧规则删除失败。请检查列表，避免重复提醒。");
          }
        }
      }
      done();
    });
  }
  return (
    <>
      <form
        ref={form}
        className="actions"
        onSubmit={(e) => {
          e.preventDefault();
          if (rule && !custom) replace.current?.showModal();
          else save();
        }}
      >
        <label>
          提醒类型
          <select disabled={!!initial} value={kind} onChange={(e) => select(e.target.value as ipc.RuleKind)}>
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
        <button className="primary" disabled={disabled}>
          {rule ? "保存修改" : "添加提醒"}
        </button>
        {cancel && (
          <button type="button" onClick={cancel}>
            取消
          </button>
        )}
      </form>
      <dialog ref={replace} aria-label="替换内置规则">
        <h2>替换内置规则？</h2>
        <p>将先新建一条启用的规则，再删除原规则。原标识与调度进度不会保留。</p>
        <div className="actions">
          <button onClick={() => replace.current?.close()}>取消</button>
          <button
            className="urgent"
            onClick={() => {
              replace.current?.close();
              save();
            }}
          >
            确认替换
          </button>
        </div>
      </dialog>
    </>
  );
}
function Rules() {
  const { tick } = useDashboard();
  const { data, error, reload } = useRead(ipc.listRules, tick);
  const [editing, edit] = useState("");
  const { run, disabled } = useAction();
  return (
    <section>
      <div className="spread">
        <h2>提醒规则</h2>
        <button disabled={disabled} onClick={reload}>
          刷新规则
        </button>
      </div>
      <EditRule done={reload} />
      {error && <p role="alert">{error}</p>}
      {data?.length === 0 && <p>尚未设置提醒。</p>}
      {data?.map((r) => (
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
      ))}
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
