import { lazy, Suspense, useState, type KeyboardEvent } from "react";
import { petLabels } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { Collapse } from "../shared/Collapse";
import { Icon } from "../shared/icons";
import { Explorer } from "./Explorer";
import { Trust } from "./Trust";
import { Bundles, Privacy } from "./Privacy";
import { Today } from "./Today";
import { version } from "../../../package.json";
import { Confirm, Emergency, Tag, Segments } from "./shared";
import { useAction, useDashboard } from "./session";

const DEFAULT_HOTKEY = "Alt+Space";
const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "MetaLeft",
  "MetaRight",
]);
const CODE_KEY_MAP: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Insert: "Insert",
  Delete: "Delete",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Backquote: "Backquote",
  Minus: "Minus",
  Equal: "Equal",
  BracketLeft: "BracketLeft",
  BracketRight: "BracketRight",
  Semicolon: "Semicolon",
  Quote: "Quote",
  Comma: "Comma",
  Period: "Period",
  Slash: "Slash",
  Backslash: "Backslash",
};

export function formatHotkeyDisplay(hotkey: string): string {
  return hotkey
    .split("+")
    .map((part) => (part === "Backquote" ? "`" : part))
    .join(" + ");
}

export function hotkeyFromKeyboardEvent(
  event: Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "code" | "key">,
): { kind: "ignore" } | { kind: "cancel" } | { kind: "error"; message: string } | { kind: "ok"; hotkey: string } {
  if (event.code === "Escape" || event.key === "Escape") {
    return { kind: "cancel" };
  }
  if (MODIFIER_CODES.has(event.code) || ["Control", "Alt", "Shift", "Meta"].includes(event.key)) {
    return { kind: "ignore" };
  }
  let mainKey = CODE_KEY_MAP[event.code];
  if (!mainKey && /^Key[A-Z]$/.test(event.code)) {
    mainKey = event.code.slice(3);
  } else if (!mainKey && /^Digit[0-9]$/.test(event.code)) {
    mainKey = event.code.slice(5);
  } else if (!mainKey && /^F([1-9]|1[0-2])$/.test(event.code)) {
    mainKey = event.code;
  }
  if (!mainKey) {
    return { kind: "error", message: "暂不支持该按键，请尝试字母、数字、空格或 F1–F12。" };
  }
  const mods: string[] = [];
  if (event.ctrlKey) mods.push("Ctrl");
  if (event.altKey) mods.push("Alt");
  if (event.shiftKey) mods.push("Shift");
  if (event.metaKey) mods.push("Win");
  if (mods.length === 0) {
    return { kind: "error", message: "请至少按住一个修饰键（Ctrl / Alt / Shift / Win）。" };
  }
  if (event.ctrlKey && event.altKey && mainKey === "Delete") {
    return { kind: "error", message: "Ctrl + Alt + Delete 为系统保留快捷键。" };
  }
  if (event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && mainKey === "L") {
    return { kind: "error", message: "Win + L 为系统锁屏保留快捷键。" };
  }
  return { kind: "ok", hotkey: [...mods, mainKey].join("+") };
}

const Lab = lazy(async () => ({ default: (await import("../preview3d/Preview")).Lab }));
function Studio() {
  const { visible, director } = useDashboard();
  if (!visible) return null;
  const pet = director?.pet_id ?? "pikachu";
  return (
    <Suspense fallback={<p>正在载入 3D 预览室…</p>}>
      <a href={"?window=preview3d&pet=" + pet}>独立预览 · {petLabels[pet]}</a>
      <Lab key={pet} embedded initial={pet} />
    </Suspense>
  );
}
const tabs = ["SQL 与审计", "Skills 与 MCP", "3D QA Lab", "系统诊断与清除"];
export function Settings({ configure }: { configure: () => void }) {
  const { settings: s, director, platform } = useDashboard();
  const { run, disabled } = useAction();
  const [developer, set] = useState(false);
  const [index, select] = useState(0);
  const [revision, refresh] = useState(0);
  const [recording, setRecording] = useState(false);
  const [hotkeyNote, setHotkeyNote] = useState("");
  const [updateInfo, setUpdateInfo] = useState<ipc.UpdateCheckResult | null>(null);
  const [updateNote, setUpdateNote] = useState("");
  const currentHotkey = s?.shortcuts.spotlight ?? DEFAULT_HOTKEY;
  const recovery = director?.recovery;
  const ready = s?.providers.some(
    ({ config, descriptor, has_secret }) =>
      [s.routes.fast, s.routes.strong].includes(config.id) &&
      (descriptor.auth_mode !== "api_key_dpapi" || has_secret),
  );
  function applyHotkey(next: string) {
    setRecording(false);
    setHotkeyNote("");
    void run(async () => {
      const result = await ipc.setSpotlightHotkey(next);
      if (result) {
        setHotkeyNote(
          result.registered
            ? "已更新为 " + formatHotkeyDisplay(result.spotlight) + "，立即生效。"
            : "已保存为 " + formatHotkeyDisplay(result.spotlight) + "（Windows 桌面版即时注册）。",
        );
      }
    }, true);
  }
  function onCaptureKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    event.preventDefault();
    event.stopPropagation();
    const parsed = hotkeyFromKeyboardEvent(event);
    if (parsed.kind === "ignore") return;
    if (parsed.kind === "cancel") {
      setRecording(false);
      setHotkeyNote("已取消修改。");
      return;
    }
    if (parsed.kind === "error") {
      setHotkeyNote(parsed.message);
      return;
    }
    applyHotkey(parsed.hotkey);
  }
  return (
    <div className="stack">
      <div className="pairs">
        <section>
          <div className="spread">
            <h2>AI 助手</h2>
            <Icon name="waveform" />
          </div>
          <div className="spread">
            <Tag tone={ready ? "good" : ""}>{ready ? "已就绪" : "未配置"}</Tag>
            <button onClick={configure}>
              前往 AI 与语音
              <Icon name="next" size={16} />
            </button>
          </div>
        </section>
        <section>
          <div className="spread">
            <h2>快捷对话</h2>
            <Icon name="chat" />
          </div>
          <div className="spread">
            <kbd>{formatHotkeyDisplay(currentHotkey)}</kbd>
            <div className="actions">
              <button className="primary" disabled={disabled} onClick={() => run(ipc.openSpotlight)}>
                打开快捷对话
              </button>
            </div>
          </div>
          <div className="actions">
            {recording ? (
              <>
                <button
                  type="button"
                  autoFocus
                  className="primary"
                  aria-label="录制快捷键"
                  onKeyDown={onCaptureKeyDown}
                >
                  请按下组合键（Esc 取消）
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setRecording(false);
                    setHotkeyNote("");
                  }}
                >
                  取消
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  disabled={disabled || !s}
                  onClick={() => {
                    setHotkeyNote("");
                    setRecording(true);
                  }}
                >
                  修改快捷键
                </button>
                {currentHotkey !== DEFAULT_HOTKEY && (
                  <button
                    type="button"
                    disabled={disabled || !s}
                    onClick={() => applyHotkey(DEFAULT_HOTKEY)}
                  >
                    恢复默认
                  </button>
                )}
              </>
            )}
          </div>
          {hotkeyNote && <small role="status">{hotkeyNote}</small>}
          {s && !s.hotkeys.spotlight && <small>快捷键未注册，可使用按钮打开或改用其他组合键。</small>}
        </section>
      </div>
      <section>
        <div className="spread">
          <h2>紧急恢复</h2>
          <kbd>Ctrl + Alt + Shift + Esc</kbd>
          <Emergency />
        </div>
        <p>停止进行中的干预，恢复音量和窗口，并进入 15 分钟冷静期。</p>
        {director && !director.hotkey.registered && <p role="alert">紧急热键未注册，请使用上方按钮。</p>}
        {recovery && (
          <small>
            启动时已恢复或清理 {recovery.restored} 项，已中断 {recovery.interrupted} 项，待核验{" "}
            {recovery.reverify} 项，需人工检查 {recovery.manual_review} 项
          </small>
        )}
      </section>
      <section>
        <div className="spread">
          <h2>启动与更新</h2>
          <Tag>v{version}</Tag>
        </div>
        <label className="spread">
          <span>全屏或专注时自动隐藏宝可梦</span>
          <input
            type="checkbox"
            role="switch"
            checked={s ? s.stage.auto_hide_on_fullscreen : true}
            disabled={disabled || !s}
            onChange={(e) => {
              const auto_hide_on_fullscreen = e.target.checked;
              void run(() => ipc.saveStage({ auto_hide_on_fullscreen }), true);
            }}
          />
        </label>
        <small>
          开启时，后台全屏游戏、演示或无边框全屏窗口在前台会暂时隐藏宝可梦（最小化主窗口暴露出全屏应用时也会触发）。关闭后仍可通过托盘或主页开关手动隐藏。
        </small>
        <label className="spread">
          <span>开机自启</span>
          <input
            type="checkbox"
            role="switch"
            checked={!!s?.autostart}
            disabled={disabled || !s || platform !== "win32"}
            onChange={(e) => {
              const enabled = e.target.checked;
              void run(() => ipc.setAutostart(enabled), true);
            }}
          />
        </label>
        {platform !== "win32" && <small>开机自启仅在 Windows 桌面版可用。</small>}
        <label className="spread">
          <span>自动检查更新</span>
          <input
            type="checkbox"
            role="switch"
            checked={!!s?.updates.auto_check}
            disabled={disabled || !s}
            onChange={(e) => {
              const auto_check = e.target.checked;
              void run(() => ipc.saveUpdates({ auto_check }), true);
            }}
          />
        </label>
        <div className="actions">
          <button
            disabled={disabled}
            onClick={() =>
              run(async () => {
                setUpdateNote("");
                const result = await ipc.checkForUpdate();
                setUpdateInfo(result);
                if (result && !result.available) setUpdateNote("当前已是最新版本。");
              })
            }
          >
            检查更新
          </button>
          {updateInfo?.available && updateInfo.target_version && (
            <Confirm
              label={"备份并安装 v" + updateInfo.target_version}
              title={"更新到 v" + updateInfo.target_version + "？"}
              disabled={disabled}
              confirm={() =>
                run(async () => {
                  const target = await ipc.installUpdate();
                  setUpdateNote("已校验签名并启动 v" + target + " 安装程序。");
                })
              }
            >
              <p>安装前会自动验证签名，并创建数据库与配置快照，失败可回滚。</p>
              {updateInfo.notes && <pre>{updateInfo.notes}</pre>}
            </Confirm>
          )}
        </div>
        {updateNote && <small role="status">{updateNote}</small>}
        {updateInfo?.available && updateInfo.target_version && (
          <small role="status">
            发现新版本 v{updateInfo.target_version}（当前 v{updateInfo.current_version}）。
          </small>
        )}
      </section>
      <Bundles refresh={() => refresh((n) => n + 1)} />
      <section className="developer">
        <label className="spread">
          <strong>高级 / 开发者模式</strong>
          <input type="checkbox" role="switch" checked={developer} onChange={(e) => set(e.target.checked)} />
        </label>
        <Collapse open={developer}>
          <Segments names={tabs} label="开发者工具" current={index} select={select} />
        </Collapse>
      </section>
      {developer && (
        <div key={index} className="stack page">
          {index === 0 && (
            <>
              <Explorer />
              <Today />
            </>
          )}
          {index === 1 && <Trust />}
          {index === 2 && <Studio />}
          {index === 3 && (
            <>
              {platform === null && (
                <div className="actions">
                  <a href="?window=pet-stage">透明舞台</a>
                  <a href="?window=spotlight">快捷对话</a>
                  <a href="?window=vfx-overlay&mode=vfx">技能特效</a>
                  <a href="?window=vfx-overlay&mode=rest_mask">休息遮罩</a>
                </div>
              )}
              <Privacy revision={revision} />
            </>
          )}
        </div>
      )}
    </div>
  );
}
