import { useState } from "react";
import { petLabels } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { failure, required, useAction, useDashboard, useRead } from "./session";
import { Confirm, Tag } from "./shared";

const metadata = [
  "pet_id",
  "display_name",
  "species",
  "soul_version",
  "default_intervention_style",
  "max_prompt_chars",
] as const;
// Preview the six simple scalars only. Full YAML validation and the active hash
// are authoritative only after the workspace parses the document.
function preview(text: string) {
  const header = /^\uFEFF?---\r?\n([\s\S]*?)\r?\n---\r?\n/.exec(text)?.[1];
  return Object.fromEntries(
    (header ?? "").split(/\r?\n/).flatMap((line) => {
      const match = /^(\w+):\s*(.*?)\s*$/.exec(line);
      return match ? [[match[1], match[2]]] : [];
    }),
  );
}
function Editor({ id }: { id: ipc.SoulId }) {
  const resource = useRead(() => ipc.readSoul(id));
  const { run, disabled, busy } = useAction();
  const [draft, setDraft] = useState<string>();
  const [error, fail] = useState("");
  const soul = resource.data;
  const text = draft ?? soul?.markdown ?? "";
  const dirty = draft !== undefined && draft !== soul?.markdown;
  const meta = dirty ? preview(text) : soul?.metadata;
  function save(restore: boolean) {
    void run(async () => {
      fail("");
      try {
        const next = required(await (restore ? ipc.restoreSoul(id) : ipc.saveSoul(id, text)));
        setDraft(next.markdown);
        if (!next.valid) fail(next.error ?? "校验未通过");
        resource.reload();
      } catch (e) {
        fail(failure(e));
      }
    });
  }
  return (
    <section>
      <div className="spread">
        <h2>Markdown</h2>
        <Tag tone={error || soul?.valid === false ? "bad" : dirty ? "warn" : soul ? "good" : ""}>
          {error ? "保存失败" : dirty ? "草稿待校验" : soul ? "valid · " + String(soul.valid) : "未读取"}
        </Tag>
      </div>
      {(error || resource.error || soul?.error) && (
        <p role="alert">{error || resource.error || soul?.error}</p>
      )}
      <div className="editor">
        <textarea
          aria-label="soul.md Markdown"
          spellCheck={false}
          value={text}
          disabled={disabled || !soul}
          onChange={(e) => {
            setDraft(e.target.value);
            fail("");
          }}
        />
        <div>
          <h3>{dirty ? "草稿字段预览" : "当前生效的元数据"}</h3>
          <dl className="facts">
            {metadata.map((k) => (
              <div key={k}>
                <dt>{k}</dt>
                <dd>{meta?.[k] ?? "—"}</dd>
              </div>
            ))}
          </dl>
          <h3>生效版本 · soul_sha256</h3>
          <code>{soul?.soul_sha256 ?? "—"}</code>
          <p>保存时由桌面端校验 YAML 和正文，失败会保留上一份有效人格。</p>
        </div>
      </div>
      <div className="actions">
        <button className="primary" disabled={disabled || !dirty} onClick={() => save(false)}>
          {busy ? "正在校验…" : "保存并热重载"}
        </button>
        <Confirm
          label="恢复默认"
          title={"恢复" + petLabels[id] + "的默认人格？"}
          disabled={disabled || !soul}
          confirm={() => save(true)}
        >
          <p>将覆盖当前文件和未保存的草稿。</p>
        </Confirm>
      </div>
    </section>
  );
}
export function SoulEditor() {
  const { director } = useDashboard();
  const [id, select] = useState<ipc.SoulId>(director?.pet_id === "gengar" ? "gengar" : "pikachu");
  return (
    <div className="stack">
      <div className="actions">
        {(["pikachu", "gengar"] as const).map((k) => (
          <button key={k} aria-pressed={id === k} onClick={() => select(k)}>
            {petLabels[k]}
          </button>
        ))}
        <small>枫糖（maple）仅使用程序化角色，没有 soul.md。</small>
      </div>
      <Editor key={id} id={id} />
    </div>
  );
}
