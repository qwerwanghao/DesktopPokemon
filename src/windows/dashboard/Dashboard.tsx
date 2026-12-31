import { useState } from "react";
import { PokeballBrandMark, PokeballNavIcon, Icon } from "../shared/icons";
import { useDashboard } from "./session";
import { Emergency, Tag } from "./shared";
import { Overview } from "./Overview";
import { Models } from "./Models";
import { SoulEditor } from "./SoulEditor";
import { Memories } from "./Explorer";
import { Reminders } from "./Reminders";
import { Settings } from "./Settings";

function MemoryPage() {
  return (
    <div className="stack">
      <Memories />
      <SoulEditor />
    </div>
  );
}
export const pages = [
  ["伙伴", "ball", Overview],
  ["提醒", "bell", Reminders],
  ["AI 与语音", "waveform", Models],
  ["记忆与性格", "book", MemoryPage],
  ["设置", "gear", Settings],
] as const;
export function Dashboard({ initialPage = 0 }: { initialPage?: number }) {
  const [page, choose] = useState(initialPage);
  const { platform, director, settings, error, retry, message, announce } = useDashboard();
  const [title, , Page] = pages[page];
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
  return (
    <div className="dashboard">
      <header className="toolbar">
        <div className="brand">
          <PokeballBrandMark />
          桌宠伙伴
        </div>
        <Tag tone={error ? "bad" : platform ? "good" : ""}>{mode}</Tag>
        <Emergency compact />
      </header>
      <nav aria-label="控制中心">
        {pages.map(([label, icon], i) => (
          <button
            key={label}
            title={label}
            aria-label={label}
            aria-current={i === page ? "page" : undefined}
            onClick={() => navigate(i)}
          >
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
        {settings?.config_warning && <p role="alert">配置校验失败，已使用默认值。保存前请检查配置。</p>}
        {director?.error && (
          <details role="alert">
            <summary>伙伴运行异常，查看详情</summary>
            {director.error}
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
