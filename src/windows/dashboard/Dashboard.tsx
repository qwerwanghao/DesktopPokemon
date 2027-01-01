import { useEffect, useState } from "react";
import * as ipc from "../../ipc";
import { PokeballBrandMark, PokeballNavIcon, Icon } from "../shared/icons";
import { useAction, useDashboard, failure } from "./session";
import { Confirm, Emergency, Tag } from "./shared";
import { Overview } from "./Overview";
import { Reminders } from "./Reminders";
import { Settings } from "./Settings";

function HermesPlaceholder() {
  const { settings } = useDashboard();
  const enabled = settings?.hermes.enabled ?? false;
  return (
    <section className="stack">
      <div className="spread">
        <h2>Hermes 智能体接入</h2>
        <Tag tone={enabled ? "good" : ""}>{enabled ? "已开启" : "默认关闭"}</Tag>
      </div>
      <p>
        v0.5.0 起，AI 对话、人格（SOUL.md）、长期记忆与语音能力统一由本机 Hermes Agent 提供。
        未接入时，桌宠 3D 互动与智能提醒仍可完全独立运行。
      </p>
      <dl className="facts">
        <div>
          <dt>接入状态</dt>
          <dd>{enabled ? "hermes.enabled = true" : "hermes.enabled = false"}</dd>
        </div>
        <div>
          <dt>本地 MCP 桥接</dt>
          <dd>{settings?.hermes.mcp_bridge_enabled ? "已允许" : "默认关闭"}</dd>
        </div>
      </dl>
      <small>完整 Hermes 绑定、人格与记忆管理面板将在集成阶段接入。</small>
    </section>
  );
}

export const pages = [
  ["伙伴", "ball", Overview],
  ["提醒", "bell", Reminders],
  ["Hermes", "chat", HermesPlaceholder],
  ["设置", "gear", Settings],
] as const;

const tabIndex: Record<ipc.DashboardTabId, number> = {
  companion: 0,
  reminders: 1,
  hermes: 2,
  settings: 3,
};

export function Dashboard({ initialPage = 0 }: { initialPage?: number }) {
  const [page, choose] = useState(initialPage);
  const { platform, info, director, settings, error, retry, message, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [title, , Page] = pages[page];
  const updateReady = platform === "win32" && settings?.updates.auto_check && settings.update_status?.notify;
  const mode = error
    ? "连接失败"
    : platform === undefined
      ? "连接中…"
      : platform === null
        ? "预览模式"
        : "已连接";
  function navigate(index: number) {
    choose(index);
    announce(undefined);
    window.scrollTo(0, 0);
  }
  useEffect(() => {
    return ipc.onHost<string>("main", "navigate-tab", (tab) => {
      if (tab in tabIndex) {
        navigate(tabIndex[tab as ipc.DashboardTabId]);
      }
    });
  }, []);
  return (
    <div className="dashboard">
      <header className="toolbar">
        <div className="brand">
          <PokeballBrandMark />
          宝可梦
        </div>
        <Tag tone={error ? "bad" : platform ? "good" : ""}>{mode}</Tag>
        <Emergency compact />
      </header>
      <nav aria-label="控制中心">
        {pages.map(([label, icon], i) => (
          <button
            key={label}
            title={icon === "gear" && updateReady ? "设置 · 有新版本" : label}
            aria-label={label}
            aria-current={i === page ? "page" : undefined}
            onClick={() => navigate(i)}
          >
            {icon === "gear" && updateReady && (
              <span className="update-dot" role="status" aria-label="有新版本" />
            )}
            {icon === "ball" ? <PokeballNavIcon /> : <Icon name={icon} size={24} />}
          </button>
        ))}
      </nav>
      <main aria-label={title} data-page={page + 1}>
        {error && (
          <div role="alert" className="spread">
            无法读取桌面状态<button onClick={retry}>重试连接</button>
            <details>
              <summary>详情</summary>
              {error}
            </details>
          </div>
        )}
        {settings?.config_warning && (
          <p role="alert">
            {settings.config_warning_detail || "配置校验失败，已使用默认值。保存前请检查配置。"}
          </p>
        )}
        {settings?.pending_update &&
          !settings.pending_update.rollback_recommended &&
          settings.pending_update.failed_starts > 0 &&
          info &&
          info.version !== settings.pending_update.to_version && (
            <div role="alert" className="actions banner">
              <strong>上次更新未完成，当前仍在运行 v{info.version}。</strong>
              <button disabled={disabled} onClick={() => run(ipc.dismissRollback, true)}>
                继续使用当前版本
              </button>
            </div>
          )}
        {settings?.pending_update?.rollback_recommended && (
          <div role="alert" className="actions banner">
            <strong>
              检测到更新后连续启动异常（{settings.pending_update.from_version} →{" "}
              {settings.pending_update.to_version}，已记录 {settings.pending_update.failed_starts} 次）
            </strong>
            <Confirm
              label="一键回滚并退出"
              title="回滚到更新前备份并退出？"
              disabled={disabled}
              confirm={() => run(ipc.rollbackUpdate)}
            >
              <p>将校验并恢复更新前的数据库和配置快照，然后退出应用。请重新打开以完成回滚。</p>
            </Confirm>
            <button disabled={disabled} onClick={() => run(ipc.dismissRollback, true)}>
              继续使用当前版本
            </button>
          </div>
        )}
        {director?.error && (
          <details role="alert">
            <summary>伙伴运行异常，查看详情</summary>
            {failure(director.error)}
          </details>
        )}
        {message && (
          <div className="feedback spread" role={message.error ? "alert" : "status"}>
            {message.text}
            <button onClick={() => announce(undefined)}>关闭</button>
          </div>
        )}
        <div className="page" key={title}>
          {page !== 0 && <h1>{title}</h1>}
          <Page configure={() => navigate(2)} />
        </div>
      </main>
    </div>
  );
}
