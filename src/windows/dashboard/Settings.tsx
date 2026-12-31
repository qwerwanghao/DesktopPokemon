import { lazy, Suspense, useState } from "react";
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
  const [updateInfo, setUpdateInfo] = useState<ipc.UpdateCheckResult | null>(null);
  const [updateNote, setUpdateNote] = useState("");
  const recovery = director?.recovery;
  const ready = s?.providers.some(
    ({ config, descriptor, has_secret }) =>
      [s.routes.fast, s.routes.strong].includes(config.id) &&
      (descriptor.auth_mode !== "api_key_dpapi" || has_secret),
  );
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
            <kbd>Alt + Space</kbd>
            <button className="primary" disabled={disabled} onClick={() => run(ipc.openSpotlight)}>
              打开快捷对话
            </button>
          </div>
          {s && !s.hotkeys.spotlight && <small>快捷键未注册，可使用按钮打开。</small>}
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
