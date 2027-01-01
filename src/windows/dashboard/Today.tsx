import { kinds } from "../../DirectorPanel";
import * as ipc from "../../ipc";
import { useDashboard, useRead } from "./session";
import { Tag } from "./shared";

export function Today() {
  const { director } = useDashboard();
  const day = new Date().setHours(0, 0, 0, 0);
  const key = day + ":" + (director?.active?.run_id ?? "");
  const rules = useRead(ipc.listRules, key);
  const history = useRead(ipc.timeline, key);
  const summaries = director?.reminders;
  const today = history.data?.task_runs.filter((r) => r.started_at_ms >= day);
  const error = rules.error || history.error;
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
              const group = summaries?.filter((s) =>
                k === "other" ? !Object.hasOwn(kinds, s.rule_type) : s.rule_type === k,
              );
              const sum = (pick: (s: ipc.RuleScheduleSummary) => number) =>
                group?.reduce((n, s) => n + pick(s), 0) ?? "—";
              return (
                <tr key={k}>
                  <td>{k === "other" ? "其他" : kinds[k as ipc.ReminderKind][0]}</td>
                  <td>{sum((s) => s.triggered_today)}</td>
                  <td>{sum((s) => s.confirmed_today)}</td>
                  <td>{sum((s) => s.inferred_today)}</td>
                  <td>{sum((s) => s.countdown_today)}</td>
                  <td>{sum((s) => s.skipped_today)}</td>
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
