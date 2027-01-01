import { version } from "../../../package.json";
import * as ipc from "../../ipc";
import { Confirm, Tag } from "./shared";
import { useAction, useDashboard, required } from "./session";

function Progress({ progress }: { progress: ipc.UpdateProgress }) {
  const { step, total, received } = progress;
  const label = {
    check: "正在确认版本",
    download: "正在下载",
    verify: "正在验证签名",
    backup: "正在备份数据和配置",
    install: "正在启动安装程序",
  }[step];
  const percent = total && step === "download" ? Math.min(100, Math.floor((100 * received) / total)) : null;
  return (
    <div className="update-progress" role="status">
      <div className="spread">
        <strong>
          {label} · v{progress.version}
        </strong>
        {step === "download" && (
          <span>{percent === null ? (received / 1048576).toFixed(1) + " MB" : percent + "%"}</span>
        )}
      </div>
      <progress aria-label={label} value={percent ?? undefined} max={100} />
    </div>
  );
}

export function UpdateSettings() {
  const { settings, updates, platform, info } = useDashboard();
  const { run, disabled } = useAction();
  const status = settings?.update_status;
  const target = status?.target_version;
  const windows = platform === "win32";
  const pending = disabled || updates.checking || !!updates.progress || !settings || !windows;
  const remind = (action: "later" | "skip" | "resume") =>
    target && void run(() => ipc.setUpdateReminder(target, action), true);
  const last = status?.last_attempt_ms
    ? new Date(status.last_attempt_ms).toLocaleString("zh-CN", {
        month: "numeric",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : null;
  return (
    <section className="updates">
      <div className="spread">
        <div className="actions">
          <h2>启动与更新</h2>
          <Tag>v{info?.version ?? version}</Tag>
        </div>
        <button
          type="button"
          className="check-update"
          disabled={pending}
          onClick={() =>
            void run(async () => {
              required(await ipc.checkForUpdate());
            }, true)
          }
        >
          {updates.checking ? "正在检查…" : "检查更新"}
        </button>
      </div>
      <div className="pairs">
        <label className="switch-row">
          开机自启
          <input
            type="checkbox"
            role="switch"
            checked={!!settings?.autostart}
            disabled={pending}
            onChange={(e) => {
              const enabled = e.target.checked;
              void run(async () => {
                const result = required(await ipc.setAutostart(enabled));
                if (result.autostart !== enabled) throw Error("开机自启未生效，请检查系统启动设置。");
              }, true);
            }}
          />
        </label>
        <label className="switch-row">
          自动检查更新
          <input
            type="checkbox"
            role="switch"
            checked={!!settings?.updates.auto_check}
            disabled={pending}
            onChange={(e) => {
              const auto_check = e.target.checked;
              void run(() => ipc.saveUpdates({ auto_check }), true);
            }}
          />
        </label>
      </div>
      <div className="update-state">
        {windows && updates.progress ? (
          <Progress progress={updates.progress} />
        ) : (
          <div className="update-offer">
            <div className="update-copy" role="status">
              <strong>
                {!windows
                  ? "仅支持 Windows 桌面版"
                  : updates.checking
                    ? "正在读取版本信息…"
                    : status?.failed
                      ? "上次检查未完成，请检查网络后重试。"
                      : target
                        ? "发现新版本 v" + target
                        : last
                          ? "当前已是最新版本"
                          : "检查可用版本"}
              </strong>
              <small>
                {!windows
                  ? "当前环境无法设置开机自启或安装更新。"
                  : status?.failed
                    ? "无法获取最新版本信息。"
                    : status?.skipped
                      ? "已跳过此版本"
                      : target && !status?.notify
                        ? "已推迟提醒"
                        : !settings?.updates.auto_check
                          ? "仅手动检查，安装前会征求你的同意。"
                          : last && !status?.failed && !target
                            ? "上次检查 " + last
                            : "每天最多自动检查一次，安装前会征求你的同意。"}
              </small>
            </div>
            {windows && target && status && !status.failed && !updates.checking && (
              <div className="actions">
                <Confirm
                  primary
                  key={target}
                  label="查看更新"
                  button="备份并安装"
                  title={"更新到 v" + target + "？"}
                  disabled={pending || !!settings?.pending_update}
                  confirm={() => void run(() => updates.install(target))}
                >
                  {status.notes && <p className="update-notes">{status.notes}</p>}
                  <p>安装前会验证签名并备份数据库与配置。安装时应用将关闭，请先保存工作。</p>
                </Confirm>
                {status.notify ? (
                  <>
                    {settings?.updates.auto_check && (
                      <button disabled={pending} onClick={() => remind("later")}>
                        明天提醒
                      </button>
                    )}
                    <button disabled={pending} onClick={() => remind("skip")}>
                      跳过此版
                    </button>
                  </>
                ) : (
                  <button disabled={pending} onClick={() => remind("resume")}>
                    恢复提醒
                  </button>
                )}
              </div>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
