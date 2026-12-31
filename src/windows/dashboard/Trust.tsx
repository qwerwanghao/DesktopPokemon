import { useState } from "react";
import * as ipc from "../../ipc";
import { required, useAction, useDashboard, useRead } from "./session";
import { Check, Confirm, download, Field, field, ImportFile, Lines, lines, Secret, Tag } from "./shared";

function Skill({ item: s, reload }: { item: ipc.SkillRecord; reload: () => void }) {
  const { run, disabled } = useAction();
  const [contents, show] = useState<ipc.SkillPackage>();
  function update(action: Parameters<typeof ipc.updateSkill>[1]) {
    void run(async () => {
      await ipc.updateSkill(s.skill_id, action);
      reload();
    });
  }
  return (
    <article>
      <div className="actions">
        <strong>{s.name}</strong>
        <Tag>{s.source}</Tag>
        <Tag>v{s.version}</Tag>
        <Tag tone={s.trust_level === "trusted" ? "good" : "warn"}>{s.trust_level}</Tag>
        <Tag>{s.enabled ? "已启用" : "已停用"}</Tag>
      </div>
      <p>
        {s.skill_id} · {s.description}
      </p>
      <p>
        SHA-256　<code>{s.content_sha256}</code>
      </p>
      <div className="pairs">
        <p>请求权限 · {s.requested_permissions.join("、") || "无"}</p>
        <p>所需工具 · {s.required_tools.join("、") || "无"}</p>
      </div>
      <div className="actions">
        <button
          disabled={disabled}
          onClick={() =>
            run(async () => show(contents ? undefined : required(await ipc.exportSkill(s.skill_id))))
          }
        >
          {contents ? "收起内容" : "查看内容"}
        </button>
        <button disabled={disabled} onClick={() => update("review")}>
          标记已审阅
        </button>
        <Confirm
          label="信任"
          title={"信任 " + s.name + "？"}
          disabled={disabled}
          confirm={() => update("trust")}
        >
          <p>请核对文件和权限声明。信任不会绕过权限网关。</p>
        </Confirm>
        <button disabled={disabled} onClick={() => update("reset")}>
          重置信任
        </button>
        <button disabled={disabled} onClick={() => update(s.enabled ? "disable" : "enable")}>
          {s.enabled ? "停用" : "启用"}
        </button>
        <button
          disabled={disabled}
          onClick={() =>
            run(async () =>
              download(
                s.skill_id + ".json",
                JSON.stringify(required(await ipc.exportSkill(s.skill_id)), null, 2),
              ),
            )
          }
        >
          导出 JSON
        </button>
      </div>
      {contents && (
        <pre>
          {contents.markdown}
          {"\n"}
          {JSON.stringify(contents.references, null, 2)}
        </pre>
      )}
    </article>
  );
}
function Skills() {
  const { connected } = useDashboard();
  const { data, error, reload } = useRead(ipc.listSkills);
  return (
    <section id="skills">
      <div className="spread">
        <h2>本地 Skills</h2>
        <div className="actions">
          <button disabled={!connected} onClick={reload}>
            重新扫描
          </button>
          <ImportFile
            label="导入技能 JSON"
            load={async (text) => {
              let pkg: ipc.SkillPackage;
              try {
                pkg = JSON.parse(text);
              } catch {
                throw Error("无法解析技能 JSON");
              }
              if (
                typeof pkg?.markdown !== "string" ||
                !pkg.references ||
                typeof pkg.references !== "object" ||
                Array.isArray(pkg.references) ||
                Object.values(pkg.references).some((v) => typeof v !== "string")
              )
                throw Error("请提供包含 markdown 与 references 的技能包");
              await ipc.importSkill({ markdown: pkg.markdown, references: pkg.references });
              reload();
            }}
          />
        </div>
      </div>
      <Tag>[V1-Optional] 远程技能仓库导入 · Disabled</Tag>
      {error && <p role="alert">{error}</p>}
      {data?.length === 0 && <p>未发现本地技能。</p>}
      {data?.map((s) => (
        <Skill key={s.skill_id + s.content_sha256} item={s} reload={reload} />
      ))}
    </section>
  );
}
function Review({ server: s }: { server: ipc.McpServer }) {
  const [probe, setProbe] = useState<Awaited<ReturnType<typeof ipc.probeServer>>>();
  const { run, disabled, busy } = useAction();
  return (
    <>
      <div className="spread">
        <h3>审核已保存的服务器</h3>
        <Tag tone={s.server_reviewed ? "good" : "warn"}>{s.server_reviewed ? "已审核" : "待审核"}</Tag>
      </div>
      <p>
        {s.transport} · {s.endpoint} {s.args.join(" ")}
      </p>
      <p>
        探测会启动进程或连接端点，并刷新运行时工具。请先审阅来源和命令。仅填写已核实的本地工具名，无需 mcp.
        {s.id}. 前缀。其他工具默认 L2。
      </p>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          void run(async () => {
            setProbe(undefined);
            await ipc.reviewServer(s.id, f.has("reviewed"), lines(f, "read_only"));
          }, true);
        }}
      >
        <Lines label="只读工具白名单" name="read_only" lines={s.read_only} />
        <div className="actions">
          <Check name="reviewed" value={s.server_reviewed} label="已审阅并允许连接此服务器" />
          <button disabled={disabled}>保存审核决定</button>
          <button
            type="button"
            className="primary"
            disabled={disabled || !s.server_reviewed}
            onClick={() =>
              run(async () => {
                setProbe(undefined);
                setProbe(required(await ipc.probeServer(s.id)));
              })
            }
          >
            {busy ? "处理中…" : "探测服务器"}
          </button>
        </div>
      </form>
      {probe && (
        <>
          <h3>MCP 协议版本 · {probe.version}</h3>
          {probe.tools.length === 0 && <p>未发现工具。</p>}
          {probe.tools.map((t) => (
            <details key={t.id}>
              <summary>
                {t.id}　
                <Tag tone={t.risk_level === "L0" ? "good" : "warn"}>
                  {t.risk_level === "L0" ? "L0 只读" : "L2 需审批"}
                </Tag>
                　JSON Schema
              </summary>
              <pre>{JSON.stringify(t.input_schema, null, 2)}</pre>
            </details>
          ))}
        </>
      )}
    </>
  );
}
type Server = ipc.WorkspaceSettings["servers"][number];
function ServerEditor({ item, select }: { item?: Server; select: (id: string) => void }) {
  const s = item?.config;
  const [transport, choose] = useState<ipc.McpServer["transport"]>(s?.transport ?? "stdio");
  const { run, disabled } = useAction();
  const { settings } = useDashboard();
  const http = transport === "streamable_http";
  return (
    <>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const f = new FormData(e.currentTarget);
          void run(async () => {
            const id = field(f, "id"),
              auth = field(f, "auth");
            if (!s && settings?.servers.some((v) => v.config.id === id))
              throw Error("ID 已存在，请选择已有服务器进行编辑");
            if (auth && auth !== "bearer" && !/^x-[a-z0-9-]+$/.test(auth))
              throw Error("仅支持 bearer 或小写 x- 请求头");
            await ipc.saveServer({
              id,
              transport,
              endpoint: field(f, "endpoint"),
              args: lines(f, "args"),
              auth: (auth || null) as ipc.McpServer["auth"],
              server_reviewed: false,
              read_only: [],
            });
            select(id);
          }, true);
        }}
      >
        <div className="fields">
          <Field label="服务器 ID" name="id" required readOnly={!!s} defaultValue={s?.id} />
          <label>
            传输方式
            <select value={transport} onChange={(e) => choose(e.target.value as typeof transport)}>
              <option>stdio</option>
              <option>streamable_http</option>
            </select>
          </label>
          <Field
            label={http ? "HTTP 地址" : "可执行文件绝对路径"}
            required
            name="endpoint"
            defaultValue={s?.endpoint}
          />
          {http ? (
            <Field label="认证头（留空、bearer 或 x- 名称）" name="auth" defaultValue={s?.auth ?? ""} />
          ) : (
            <Lines label="命令行参数（禁止携带凭据）" name="args" lines={s?.args} />
          )}
        </div>
        <div className="actions">
          <button className="primary" disabled={disabled || !settings}>
            保存服务器
          </button>
          {s && (
            <Confirm
              disabled={disabled}
              label="删除服务器"
              title={"移除 " + s.id + "？"}
              confirm={() =>
                run(async () => {
                  await ipc.deleteServer(s.id);
                  select("");
                }, true)
              }
            >
              <p>将断开连接并删除对应凭据。</p>
            </Confirm>
          )}
          <small>保存后需要重新审核，原只读白名单将清空。</small>
        </div>
      </form>
      {s && item && (
        <>
          {s.auth ? (
            <Secret target={{ server: s.id }} has={item.has_secret} />
          ) : (
            <Tag>has_secret · {String(item.has_secret)}</Tag>
          )}
          <Review server={s} />
        </>
      )}
    </>
  );
}
export function Trust() {
  const { settings } = useDashboard();
  const [id, select] = useState<string>();
  const selected = id ?? settings?.servers[0]?.config.id ?? "";
  const item = settings?.servers.find((v) => v.config.id === selected);
  return (
    <div className="stack">
      <div className="actions jumps">
        <a href="#skills">技能管理</a>
        <a href="#mcp">MCP 服务器</a>
      </div>
      <Skills />
      <section id="mcp">
        <div className="spread">
          <h2>MCP 服务器</h2>
          <div className="actions">
            <select aria-label="选择服务器" value={selected} onChange={(e) => select(e.target.value)}>
              <option value="">新建服务器</option>
              {settings?.servers.map(({ config: s }) => (
                <option key={s.id} value={s.id}>
                  {s.id}
                </option>
              ))}
            </select>
            <button onClick={() => select("")}>新增服务器</button>
          </div>
        </div>
        <ServerEditor key={JSON.stringify(item?.config)} item={item} select={select} />
      </section>
    </div>
  );
}
