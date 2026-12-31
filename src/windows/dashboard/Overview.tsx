import { DirectorPanel, kinds, presence } from "../../DirectorPanel";
import * as ipc from "../../ipc";
import { Paid, UsageGauges } from "./Budget";
import { useDashboard, useRead } from "./session";
import { Hotkeys, Reminder, StageControls, Tag } from "./shared";

function Today() {
  const { director } = useDashboard();
  const day = new Date().setHours(0, 0, 0, 0);
  const key = day + ":" + (director?.active?.run_id ?? "");
  const rules = useRead(ipc.listRules, key);
  const history = useRead(ipc.timeline, key);
  // Timeline is capped at 200 and does not include rule_id. Group reminder runs in
  // the read-only sandbox so an unrelated user prompt cannot inflate these counts.
  const summary = useRead(
    () =>
      ipc.memorySqlQuery(
        "SELECT r.rule_type, tr.verification_class, count(tr.id) FROM task_runs tr " +
          "JOIN tasks t ON t.id=tr.task_id LEFT JOIN rules r ON t.rule_id=r.id " +
          "WHERE t.origin='rule_trigger' AND tr.started_at_ms >= " +
          day +
          " GROUP BY r.rule_type, tr.verification_class",
      ),
    key,
  );
  const today = history.data?.task_runs.filter((r) => r.started_at_ms >= day);
  const error = rules.error || history.error || summary.error;
  const rows = summary.data?.rows;
  return (
    <section>
      <div className="spread">
        <h2>今日提醒与核验</h2>
        <Tag>{rules.data ? rules.data.filter((r) => r.enabled).length + " 条规则启用" : "尚无规则数据"}</Tag>
      </div>
      <div className="table">
        <table>
          <thead>
            <tr>
              <th>提醒</th>
              <th>触发</th>
              <th>用户确认</th>
              <th>推测</th>
              <th>倒计时</th>
              <th>跳过</th>
            </tr>
          </thead>
          <tbody>
            {[...Object.keys(kinds), "other"].map((k) => {
              const group = rows?.filter(([type]) =>
                k === "other" ? !Object.hasOwn(kinds, String(type)) : type === k,
              );
              const sum = (v?: string) =>
                group?.reduce((n, [, cls, count]) => n + (!v || cls === v ? Number(count) : 0), 0) ?? "—";
              return (
                <tr key={k}>
                  <td>{k === "other" ? "其他" : kinds[k as ipc.ReminderKind][0]}</td>
                  <td>{sum()}</td>
                  <td>{sum("user_confirmed")}</td>
                  <td>{sum("system_inferred")}</td>
                  <td>{sum("countdown_completed")}</td>
                  <td>{sum("skipped")}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {today && (
        <small>
          最近 200 次任务中，今日 {today.length} 次，无法核验{" "}
          {today.filter((t) => t.verification_class === "unverifiable").length} 次。推测和计时不代表实际完成。
        </small>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
export function Overview() {
  const { director: s, settings, connected } = useDashboard();
  const recovery = s?.recovery;
  return (
    <div className="stack">
      <Reminder />
      <div className="overview">
        <DirectorPanel state={s} connected={connected} />
        <section>
          <div className="spread">
            <h2>在席与舞台</h2>
            <Tag>{s?.mode ?? "模式未知"}</Tag>
          </div>
          <div className="spread">
            <strong className="reading">{s ? presence[s.presence] : "Unknown"}</strong>
            <strong>{s ? Math.round(s.confidence * 100) + "%" : "—"} 置信度</strong>
          </div>
          <div className="spread">
            累计久坐 <strong>{s ? Math.floor(s.sitting_ms / 60000) + " 分钟" : "—"}</strong>
          </div>
          <p>输入静默无法证明离席，也无法核实健康任务。</p>
          <StageControls />
        </section>
        <Today />
        <section>
          <div className="spread">
            <h2>预算与用量</h2>
            <Paid enabled={settings?.routes.allow_paid_fallback} />
          </div>
          <UsageGauges usage={settings?.usage_totals} limits={settings?.routes.limits} />
        </section>
      </div>
      <section>
        <div className="spread">
          <h2>全局热键与启动恢复</h2>
          <Hotkeys />
        </div>
        {recovery ? (
          <div className="actions">
            已恢复或清理 {recovery.restored} 项　已中断 {recovery.interrupted} 项　待核验 {recovery.reverify}{" "}
            项　需人工检查 {recovery.manual_review} 项
          </div>
        ) : (
          <p>暂无启动对账数据</p>
        )}
      </section>
    </div>
  );
}
