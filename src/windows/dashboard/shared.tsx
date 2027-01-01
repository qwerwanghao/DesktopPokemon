import { Collapse } from "../shared/Collapse";
import { Icon } from "../shared/icons";
import { verification } from "../shared/labels";
import {
  batchItemCopy,
  formatClock,
  hasRestAction,
  PAUSE_OPTIONS,
  SNOOZE_OPTIONS,
} from "../shared/reminders";
import { useRef, useState, type ReactNode, type InputHTMLAttributes } from "react";
import * as ipc from "../../ipc";
import { required, useAction, useDashboard } from "./session";

export function Tag({ children, tone = "" }: { children: ReactNode; tone?: "good" | "warn" | "bad" | "" }) {
  return <span className={"tag " + tone}>{children}</span>;
}
export function Check({
  name,
  label,
  value = false,
  disabled = false,
}: {
  name: string;
  label: string;
  value?: boolean;
  disabled?: boolean;
}) {
  return (
    <label className="check">
      <input type="checkbox" role="switch" name={name} defaultChecked={value} disabled={disabled} />
      {label}
    </label>
  );
}
export function Field({ label, ...input }: InputHTMLAttributes<HTMLInputElement> & { label: string }) {
  return (
    <label>
      {label}
      <input autoComplete="off" {...input} />
    </label>
  );
}
export function Lines({ name, label, lines }: { name: string; label: string; lines?: string[] }) {
  return (
    <label>
      {label}（每行一项）
      <textarea name={name} rows={3} defaultValue={lines?.join("\n")} spellCheck={false} />
    </label>
  );
}
export function Select({
  label,
  name,
  choices,
  value,
}: {
  label: string;
  name: string;
  choices: readonly string[];
  value?: string;
}) {
  return (
    <label>
      {label}
      <select name={name} defaultValue={value}>
        {choices.map((c) => (
          <option key={c}>{c}</option>
        ))}
      </select>
    </label>
  );
}
export const field = (f: FormData, name: string) => String(f.get(name) ?? "").trim();
export const lines = (f: FormData, name: string) =>
  field(f, name)
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);
export function Confirm({
  label,
  title,
  children,
  confirm,
  disabled,
  button = label,
  primary = false,
}: {
  label: string;
  title: string;
  children: ReactNode;
  confirm: () => void;
  disabled?: boolean;
  button?: string;
  primary?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button
        type="button"
        className={primary ? "primary" : "danger"}
        disabled={disabled}
        onClick={() => ref.current?.showModal()}
      >
        {label}
      </button>
      <dialog ref={ref} aria-label={title}>
        <h2>{title}</h2>
        {children}
        <div className="actions">
          <button type="button" onClick={() => ref.current?.close()}>
            取消
          </button>
          <button
            type="button"
            className={primary ? "primary" : "urgent"}
            disabled={disabled}
            onClick={() => {
              ref.current?.close();
              confirm();
            }}
          >
            {button}
          </button>
        </div>
      </dialog>
    </>
  );
}

export function Secret({ target, has }: { target: ipc.SecretTarget; has: boolean }) {
  const { run, disabled } = useAction();
  const { platform } = useDashboard();
  const input = useRef<HTMLInputElement>(null);
  function submit(remove: boolean) {
    const value = remove ? "" : input.current?.value;
    if (input.current) input.current.value = "";
    if (!remove && !value) return;
    void run(async () => {
      try {
        const response = required(await (value ? ipc.saveSecret(target, value) : ipc.deleteSecret(target)));
        if (response.has_secret !== !!value) throw Error();
      } catch {
        throw Error("凭据状态未确认，请检查存储和连接后重试");
      }
    }, true);
  }
  return (
    <form
      autoComplete="off"
      className="actions secret"
      onSubmit={(e) => {
        e.preventDefault();
        submit(false);
      }}
    >
      <Tag tone={has ? "good" : ""}>
        {has ? (platform === "linux_mock" ? "已暂存于内存" : "已安全加密保存") : "未配置密钥"}
      </Tag>
      <label>
        密钥（仅写入）
        <input
          ref={input}
          type="password"
          name="credential"
          autoComplete="new-password"
          required
          disabled={disabled}
        />
      </label>
      <button disabled={disabled}>保存密钥</button>
      <Confirm
        disabled={disabled || !has}
        label="删除密钥"
        title="删除已保存的凭据？"
        confirm={() => submit(true)}
      >
        <p>此操作无法撤销，之后需要重新输入。</p>
      </Confirm>
    </form>
  );
}

export function download(name: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
export function downloadBinary(name: string, bytes: Uint8Array, mime: string) {
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  const url = URL.createObjectURL(new Blob([copy], { type: mime }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
export function ImportFile({ label, load }: { label: string; load: (text: string) => Promise<void> }) {
  const ref = useRef<HTMLInputElement>(null);
  const { run, disabled } = useAction();
  return (
    <>
      <input
        hidden
        type="file"
        accept=".json,application/json"
        ref={ref}
        aria-label={label}
        onChange={(e) => {
          const file = e.target.files?.[0];
          e.target.value = "";
          if (file) void run(async () => load(await file.text()));
        }}
      />
      <button type="button" disabled={disabled} onClick={() => ref.current?.click()}>
        {label}
      </button>
    </>
  );
}

export function Emergency({ compact = false }: { compact?: boolean }) {
  const { run, disabled } = useAction();
  const { announce } = useDashboard();
  return (
    <button
      className={compact ? "stop-icon" : "danger"}
      aria-label="紧急恢复"
      disabled={disabled}
      title="紧急恢复 · Ctrl+Alt+Shift+Esc"
      onClick={() =>
        run(async () => {
          const r = required(await ipc.emergencyRecover());
          announce({
            text: "恢复 " + r.restored + " 项快照，耗时 " + r.elapsed_ms + " ms。进入 15 分钟冷静期。",
          });
        })
      }
    >
      {compact ? <Icon name="shield" /> : "立即恢复"}
    </button>
  );
}
export function Hotkeys() {
  const { settings, director } = useDashboard();
  const status = (ok?: boolean) => (
    <Tag tone={ok ? "good" : ok === false ? "warn" : ""}>
      {ok ? "已注册" : ok === false ? "未注册" : "未知"}
    </Tag>
  );
  return (
    <div className="actions">
      <kbd>Ctrl+Alt+Shift+Esc</kbd>
      {status(director?.hotkey.registered ?? settings?.hotkeys.emergency)}
      <kbd>{settings?.shortcuts.spotlight ?? "Alt+Space"}</kbd>
      {status(settings?.hotkeys.spotlight)}
      {director?.hotkey.error && <p role="alert">紧急热键注册失败，请改用托盘或面板按钮。</p>}
    </div>
  );
}
export function PauseControl() {
  const { director, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [open, setOpen] = useState(false);
  const pausedUntil = director?.paused_until_ms ?? null;
  const paused = !!pausedUntil && pausedUntil > Date.now();
  if (paused) {
    return (
      <div className="pause-control actions">
        <Tag tone="warn">已暂停至 {formatClock(pausedUntil)}</Tag>
        <button
          type="button"
          disabled={disabled}
          onClick={() =>
            void run(async () => {
              await ipc.resumeReminders();
              announce({ text: "已恢复提醒。" });
            })
          }
        >
          恢复提醒
        </button>
      </div>
    );
  }
  return (
    <div className="pause-control">
      <button
        type="button"
        disabled={disabled || !director}
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        暂停提醒 ▾
      </button>
      {open && (
        <div className="pause-menu" role="menu" aria-label="暂停提醒时长">
          {PAUSE_OPTIONS.map(([preset, label]) => (
            <button
              key={preset}
              type="button"
              role="menuitem"
              disabled={disabled}
              onClick={() => {
                setOpen(false);
                void run(async () => {
                  await ipc.pauseReminders(preset);
                  announce({ text: "提醒已暂停：" + label + "。" });
                });
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

export function Reminder() {
  const { director, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [snoozeOpen, setSnoozeOpen] = useState(false);
  const active = director?.active;
  if (!active) return null;
  const items = active.items ?? [];
  const isBatch = items.length >= 2;
  const canSnooze = active.verification_class !== "system_inferred";
  if (isBatch) {
    return (
      <div className="banner batch-banner" role="status">
        <div className="spread">
          <strong>☀️ 休息一下吧！</strong>
          <Tag>{items.filter((i) => !i.settled).length} 项待处理</Tag>
        </div>
        <ul className="batch-list">
          {items.map((item) => (
            <li key={item.run_id} className="spread">
              <span>{batchItemCopy(item)}</span>
              {item.settled ? (
                <Tag tone={item.verification_class === "skipped" ? "" : "good"}>
                  {item.verification_class ? verification[item.verification_class] : "已处理"}
                </Tag>
              ) : (
                <div className="actions">
                  {item.verification_class === "system_inferred" && (
                    <small>系统推测，待确认</small>
                  )}
                  <button
                    type="button"
                    disabled={disabled}
                    onClick={() => void run(() => ipc.confirmReminder(item.run_id))}
                  >
                    {item.verification_class === "system_inferred" ? "确认已休息" : "完成"}
                  </button>
                  <button
                    type="button"
                    disabled={disabled}
                    onClick={() => void run(() => ipc.skipReminder(item.run_id))}
                  >
                    跳过
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
        <div className="actions">
          {!active.rest_started && hasRestAction(items) && (
            <button
              type="button"
              disabled={disabled}
              className="primary"
              onClick={() => void run(() => ipc.startRest(active.run_id))}
            >
              开始休息
            </button>
          )}
          {canSnooze && (
            <div className="snooze-wrap">
              <button
                type="button"
                disabled={disabled}
                aria-expanded={snoozeOpen}
                onClick={() => setSnoozeOpen((v) => !v)}
              >
                稍后提醒 ▾
              </button>
              {snoozeOpen && (
                <div className="snooze-menu" role="menu" aria-label="延期时长">
                  {SNOOZE_OPTIONS.map(([mins, label]) => (
                    <button
                      key={mins}
                      type="button"
                      role="menuitem"
                      disabled={disabled}
                      onClick={() => {
                        setSnoozeOpen(false);
                        void run(async () => {
                          await ipc.snoozeReminder(active.run_id, mins, true);
                          announce({ text: "已延期提醒：" + label + "。" });
                        });
                      }}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )}
          <button
            type="button"
            disabled={disabled}
            onClick={() => void run(() => ipc.skipBatch(active.run_id))}
          >
            跳过全部
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="actions banner">
      <strong>{active.title}</strong>
      {active.verification_class === "system_inferred"
        ? "系统推测已休息，待你确认"
        : active.verification_class && verification[active.verification_class]}
      <button
        type="button"
        disabled={disabled}
        className="primary"
        onClick={() => void run(() => ipc.confirmReminder(active.run_id))}
      >
        确认已完成
      </button>
      {canSnooze && (
        <div className="snooze-wrap">
          <button
            type="button"
            disabled={disabled}
            aria-expanded={snoozeOpen}
            onClick={() => setSnoozeOpen((v) => !v)}
          >
            稍后提醒 ▾
          </button>
          {snoozeOpen && (
            <div className="snooze-menu" role="menu" aria-label="延期时长">
              {SNOOZE_OPTIONS.map(([mins, label]) => (
                <button
                  key={mins}
                  type="button"
                  role="menuitem"
                  disabled={disabled}
                  onClick={() => {
                    setSnoozeOpen(false);
                    void run(async () => {
                      await ipc.snoozeReminder(active.run_id, mins, false);
                      announce({ text: "已延期提醒：" + label + "。" });
                    });
                  }}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
        </div>
      )}
      <button type="button" disabled={disabled} onClick={() => void run(() => ipc.skipReminder(active.run_id))}>
        跳过
      </button>
    </div>
  );
}

export function StageControls({ full = false }: { full?: boolean }) {
  const { live, target, director } = useDashboard();
  const status = live?.status;
  const { run, disabled } = useAction();
  const [delay, setDelay] = useState(false);
  function control(action: ipc.WindowAction, title: string, blocked: boolean) {
    return (
      <button
        disabled={disabled || !status || blocked}
        onClick={() =>
          run(async () => {
            if (action === "vfx") {
              setDelay(true);
              await new Promise((resolve) => setTimeout(resolve, 3000));
              setDelay(false);
            }
            await ipc.changeWindow(action, target?.id);
          })
        }
      >
        {title}
      </button>
    );
  }
  return (
    <div className="actions">
      <Tag>
        {!status
          ? "舞台未连接"
          : !status.stage
            ? "舞台已关闭"
            : director?.auto_hidden_for_dnd
              ? "专注隐藏"
              : status.hidden
                ? "舞台已隐藏"
                : "舞台运行中"}
      </Tag>
      {status?.stage ? control("close_stage", "关闭舞台", false) : control("open_stage", "打开舞台", !target)}
      {status?.hidden
        ? control("show_stage", "显示舞台", !status.stage)
        : control("hide_stage", "隐藏舞台", !status?.stage)}
      {full && (
        <>
          {control("snap_stage", "贴靠目标屏", !target || !status?.stage)}
          {control("vfx", delay ? "即将播放…" : "播放角色技能 · 延时 3s", !target || !!status?.overlay)}
          {control("rest_mask", "休息遮罩", !target || !!status?.overlay)}
          {control("close_overlay", "关闭覆盖层", !status?.overlay)}
        </>
      )}
    </div>
  );
}

export function Disclosure({
  title,
  children,
  initial = false,
}: {
  title: string;
  initial?: boolean;
  children: ReactNode;
}) {
  const [open, set] = useState(initial);
  return (
    <div className="disclosure" onInvalidCapture={() => set(true)}>
      <button type="button" aria-expanded={open} onClick={() => set(!open)}>
        {title}
        <Icon name="down" size={18} />
      </button>
      <Collapse open={open}>
        <div className="extra">{children}</div>
      </Collapse>
    </div>
  );
}
export function Segments({
  names,
  current,
  select,
  disabled,
  label,
}: {
  names: string[];
  current: number;
  select: (i: number) => void;
  disabled?: boolean;
  label: string;
}) {
  return (
    <div role="group" aria-label={label} className="segments">
      {current >= 0 && (
        <i style={{ width: 100 / names.length + "%", transform: "translateX(" + current * 100 + "%)" }} />
      )}
      {names.map((name, i) => (
        <button
          type="button"
          key={name}
          aria-pressed={current === i}
          disabled={disabled}
          onClick={() => select(i)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}
