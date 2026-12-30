import { useEffect, useState } from "react";
import { version } from "../package.json";
import { getAppInfo, type AppInfo } from "./ipc";
import mark from "./mark.svg";

export default function App() {
  const [status, setStatus] = useState<AppInfo | "loading" | "preview" | "error">("loading");

  useEffect(() => {
    getAppInfo().then(
      (info) => setStatus(info ?? "preview"),
      () => setStatus("error"),
    );
  }, []);

  const info = typeof status === "object" ? status : null;
  return (
    <main>
      <header>
        <img src={mark} width="52" height="52" alt="" />
        <div>
          <small>M0 · 工作区基线</small>
          <h1>{info?.name ?? "DesktopPokemonPet"}</h1>
        </div>
      </header>
      <dl>
        <div><dt>前端版本</dt><dd>v{version}</dd></div>
        <div>
          <dt>运行环境</dt>
          <dd aria-live="polite">
            {status === "loading" && "正在读取宿主信息…"}
            {status === "preview" && "浏览器预览"}
            {status === "error" && "宿主通信失败"}
            {info && `Tauri · v${info.version}`}
          </dd>
        </div>
        {info && (
          <>
            <div><dt>配置版本</dt><dd>{info.config_version}</dd></div>
            <div><dt>自动切换付费 API</dt><dd>{info.allow_paid_fallback ? "默认开启" : "默认关闭"}</dd></div>
          </>
        )}
      </dl>
      {status === "preview" && <p>在桌面应用中可查看 Rust 模块和默认配置。</p>}
      {status === "error" && <p role="alert">无法读取 app_info，请重新打开桌面应用。</p>}
      {info && (
        <section>
          <h2>Rust 模块 · {info.crates.length}</h2>
          <ul>{info.crates.map((name) => <li key={name}>{name}</li>)}</ul>
        </section>
      )}
    </main>
  );
}
