import { lazy, Suspense, useState } from "react";
import { version } from "../../../package.json";
import mark from "../../mark.svg";
import { petLabels } from "../../engine3d/types";
import { presence } from "../../DirectorPanel";
import * as ipc from "../../ipc";
import { useDashboard, useAction } from "./session";
import { Emergency, Tag } from "./shared";
import { Overview } from "./Overview";
import { Models } from "./Models";
import { SoulEditor } from "./SoulEditor";
import { Explorer } from "./Explorer";
import { Reminders } from "./Reminders";
import { Trust } from "./Trust";
import { Privacy } from "./Privacy";

const Lab = lazy(async () => ({ default: (await import("../preview3d/Preview")).Lab }));
function Studio() {
  const { visible, director } = useDashboard();
  if (!visible) return null;
  return (
    <Suspense fallback={<p>正在载入 3D 预览室…</p>}>
      <Lab key={director?.pet_id} embedded initial={director?.pet_id ?? "pikachu"} />
    </Suspense>
  );
}

export const pages = [
  ["总览与状态", "M3 3h7v10H3zM14 3h7v6h-7zM3 17h7v4H3zM14 13h7v8h-7z", Overview],
  ["模型、路由与语音", "M3 6h4m4 0h10M3 18h10m4 0h4M7 4h4v4H7zM13 16h4v4h-4z", Models],
  ["soul.md 人格编辑器", "M13 4H4v16h16v-9M9 15l1-4 9-9 3 3-9 9z", SoulEditor],
  ["记忆与任务审计", "M4 6a8 3 0 1 0 16 0a8 3 0 1 0-16 0v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0", Explorer],
  ["提醒与干预", "M5 11a7 7 0 0 1 14 0q0 4 2 6H3q2-2 2-6M10 20q2 3 4 0", Reminders],
  ["Skills 与 MCP", "M12 2l9 4v6q-1 6-9 10-8-4-9-10V6zM8 12l3 3 5-6", Trust],
  ["3D 与特效 QA Lab", "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10", Studio],
  ["隐私、备份与诊断", "M4 10h16v11H4zM7 10V7a5 5 0 0 1 10 0v3m-5 4v3", Privacy],
] as const;
export function Dashboard({ initialPage = 0 }: { initialPage?: number }) {
  const [page, choose] = useState(initialPage);
  const { platform, director, settings, error, retry, message, announce } = useDashboard();
  const { run, disabled } = useAction();
  const [title, , Page] = pages[page];
  const preview = platform === null;
  const mode = error
    ? "连接失败"
    : preview
      ? "浏览器预览模式"
      : platform === "win32"
        ? "Win32 Native"
        : platform === "linux_mock"
          ? "Linux Mock"
          : "连接中…";
  function navigate(next: number) {
    choose(next);
    announce(undefined);
    window.scrollTo(0, 0);
  }
  return (
    <div className="dashboard">
      <div className="sidebar">
        <div className="brand">
          <img src={mark} width="36" height="36" alt="" />
          <div>
            桌宠工作室<small>DesktopPokemonPet</small>
          </div>
        </div>
        <nav aria-label="工作室页面">
          {pages.map(([name, path], i) => (
            <button key={name} aria-current={i === page ? "page" : undefined} onClick={() => navigate(i)}>
              <svg
                width="19"
                height="19"
                aria-hidden="true"
                viewBox="0 0 24 24"
                stroke="currentColor"
                strokeWidth="1.8"
                fill="none"
                strokeLinejoin="round"
                strokeLinecap="round"
              >
                <path d={path} />
              </svg>
              {name}
            </button>
          ))}
        </nav>
        <div className="foot">
          <strong>{director?.active ? "有待处理提醒" : director ? "暂无待处理提醒" : "提醒未连接"}</strong>
          <small>工作室 v{version}</small>
        </div>
      </div>
      <div className="workspace">
        <header className="toolbar">
          <select
            className="compact-nav"
            aria-label="选择页面"
            value={page}
            onChange={(e) => navigate(+e.target.value)}
          >
            {pages.map(([name], i) => (
              <option key={name} value={i}>
                {name}
              </option>
            ))}
          </select>
          <div className="actions identity">
            <strong>{director ? petLabels[director.pet_id] : "宠物未连接"}</strong>
            <Tag>{director ? presence[director.presence] : "Unknown"}</Tag>
          </div>
          <Tag tone={error ? "bad" : preview ? "warn" : platform ? "good" : ""}>{mode}</Tag>
          <button className="spot" disabled={disabled} onClick={() => run(ipc.openSpotlight)}>
            Spotlight <kbd>Alt+Space</kbd>
          </button>
          <Emergency />
        </header>
        <main data-page={page + 1}>
          <div className="spread heading">
            <h1>{title}</h1>
            {preview && <small>仅预览界面与本地 3D，桌面操作不可用</small>}
          </div>
          {preview && page === 0 && (
            <div className="actions preview-links">
              <a href="?window=pet-stage">透明舞台</a>
              <a href="?window=spotlight">快捷对话</a>
              <a href="?window=preview3d">独立 3D 预览</a>
              <a href="?window=vfx-overlay&mode=vfx">技能特效</a>
              <a href="?window=vfx-overlay&mode=rest_mask">休息遮罩</a>
            </div>
          )}
          {error && (
            <div className="banner" role="alert">
              {error} <button onClick={retry}>重试连接</button>
            </div>
          )}
          {settings?.config_warning && (
            <p className="banner" role="alert">
              配置校验失败，已使用默认值。保存前请检查配置。
            </p>
          )}
          {director?.error && <p role="alert">{director.error}</p>}
          {message && (
            <div className="feedback spread" role={message.error ? "alert" : "status"}>
              {message.text}
              <button onClick={() => announce(undefined)}>关闭</button>
            </div>
          )}
          {page === 0 && !error && (platform === undefined || (platform && (!director || !settings))) ? (
            <p role="status">正在读取桌面状态…</p>
          ) : (
            <Page />
          )}
        </main>
      </div>
    </div>
  );
}
