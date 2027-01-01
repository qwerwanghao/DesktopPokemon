import { useState } from "react";
import { userMessage } from "../shared/errors";
import { petLabels } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { failure, required, useAction, useDashboard, useRead } from "./session";
import { Confirm, Tag, Disclosure, Segments } from "./shared";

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
  // Preserve the exact header (including CRLF and BOM) while editing the prose.
  const header = /^\uFEFF?---\r?\n[\s\S]*?\r?\n---\r?\n/.exec(text)?.[0] ?? "";
  const meta = dirty ? preview(text) : soul?.metadata;
  function save(restore: boolean) {
    void run(async () => {
      fail("");
      try {
        const next = required(await (restore ? ipc.restoreSoul(id) : ipc.saveSoul(id, text)));
        setDraft(next.markdown);
        if (!next.valid) fail(userMessage(next.error, "性格文件未通过校验，请检查格式和必填项。"));
        resource.reload();
      } catch (e) {
        fail(failure(e));
      }
    });
  }
  return (
    <>
      <div className="spread">
        <strong>Markdown</strong>
        <Tag tone={error || soul?.valid === false ? "bad" : dirty ? "warn" : soul ? "good" : ""}>
          {error
            ? "保存失败"
            : dirty
              ? "草稿待校验"
              : soul
                ? soul.valid
                  ? "校验通过"
                  : "校验未通过"
                : "未读取"}
        </Tag>
      </div>
      {(error || resource.error || soul?.error) && (
        <p role="alert">
          {error || resource.error || userMessage(soul?.error, "性格文件未通过校验，请检查格式和必填项。")}
        </p>
      )}
      <div className="editor">
        <textarea
          aria-label="soul.md Markdown"
          spellCheck={false}
          value={text.slice(header.length)}
          disabled={disabled || !soul}
          onChange={(e) => {
            setDraft(header + e.target.value);
            fail("");
          }}
        />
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
        <Disclosure title="校验与元数据详情">
          <div>
            <label>
              完整文件（含 YAML）
              <textarea
                aria-label="完整性格文件"
                value={text}
                disabled={disabled || !soul}
                spellCheck={false}
                onChange={(e) => {
                  setDraft(e.target.value);
                  fail("");
                }}
              />
            </label>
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
        </Disclosure>
      </div>
    </>
  );
}
export function SoulEditor() {
  const { director } = useDashboard();
  const [id, select] = useState<ipc.SoulId>(director?.pet_id === "gengar" ? "gengar" : "pikachu");
  return (
    <section>
      <div className="spread">
        <h2>伙伴性格</h2>
        <Segments
          names={["皮卡丘", "耿鬼"]}
          current={id === "pikachu" ? 0 : 1}
          label="编辑伙伴"
          select={(i) => select(i ? "gengar" : "pikachu")}
        />
      </div>
      <p>枫糖没有独立的性格文件（soul.md）。</p>
      <Editor key={id} id={id} />
    </section>
  );
}
