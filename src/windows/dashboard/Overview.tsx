import { lazy, Suspense, useState } from "react";
import { kinds, DirectorPanel } from "../../DirectorPanel";
import { type PetId, type PetPackManifest } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { Icon } from "../shared/icons";
import { EditRule, minutes } from "./Reminders";
import { PetPickerDialog } from "./PetPickerDialog";
import { useDashboard, useRead, useAction } from "./session";
import { Reminder } from "./shared";

const PetShowcase3D = lazy(() => import("./PetShowcase3D"));
const care = [
  ["drink_water", "喝水提醒", "drop"],
  ["stand_up", "起身走走", "walk"],
  ["look_away", "远眺护眼", "eye"],
] as const;
function Care() {
  const { tick } = useDashboard();
  const { data, error, reload } = useRead(ipc.listRules, tick);
  const { run, disabled } = useAction();
  const [edit, setEdit] = useState<ipc.ReminderKind>();
  return (
    <section className="care">
      <h2>今日照顾</h2>
      {error && <p role="alert">{error}</p>}
      {care.map(([type, label, icon]) => {
        const matching = data?.filter((r) => r.rule_type === type);
        const rule = matching?.find((r) => r.enabled) ?? matching?.[0];
        const interval = rule ? minutes(rule) : kinds[type][1];
        return (
          <div className="care-line" key={type}>
            <div className="spread">
              <div className="actions">
                <Icon name={icon} />
                <strong>{label}</strong>
              </div>
              <div className="actions">
                <button
                  aria-label={"编辑" + label + "间隔"}
                  disabled={!data}
                  onClick={() => setEdit(edit === type ? undefined : type)}
                >
                  {rule ? interval + " 分钟" : data ? "设置 " + interval + " 分钟" : "待连接"}
                  <Icon name="next" size={16} />
                </button>
                <input
                  type="checkbox"
                  role="switch"
                  aria-label={label}
                  checked={!!rule?.enabled}
                  disabled={disabled || !data}
                  onChange={() =>
                    void run(async () => {
                      await ipc.saveRule(
                        rule
                          ? { operation: "toggle", id: rule.id, enabled: !rule.enabled }
                          : { operation: "create", rule_type: type, minutes: interval },
                      );
                      reload();
                    })
                  }
                />
              </div>
            </div>
            {matching && matching.length > 1 && (
              <small>这里只控制一条提醒，全部 {matching.length} 条可在「提醒」中管理。</small>
            )}
            {edit === type && (
              <EditRule
                key={rule?.id}
                initial={type}
                rule={rule}
                done={() => {
                  setEdit(undefined);
                  reload();
                }}
                cancel={() => setEdit(undefined)}
              />
            )}
          </div>
        );
      })}
    </section>
  );
}
function Companion({ pet }: { pet: PetId }) {
  const { director: s, live, target } = useDashboard();
  const { run, disabled } = useAction();
  const stage = live?.status;
  const on = !!stage?.stage && !stage.hidden && !s?.auto_hidden_for_dnd;
  return (
    <DirectorPanel state={s} pet={pet}>
      <label className="spread">
        <span className="actions">
          <Icon name="stage" size={19} />
          显示桌面伙伴 {s?.auto_hidden_for_dnd && <small>专注中，暂时隐藏</small>}
        </span>
        <input
          role="switch"
          type="checkbox"
          checked={on}
          disabled={disabled || !stage || (!stage.stage && !target) || s?.auto_hidden_for_dnd}
          onChange={() =>
            void run(() =>
              ipc.changeWindow(!stage?.stage ? "open_stage" : on ? "hide_stage" : "show_stage", target?.id),
            )
          }
        />
      </label>
    </DirectorPanel>
  );
}
export function Overview() {
  const { director, visible } = useDashboard();
  const [preview, choose] = useState<PetId>("pikachu");
  const [pack, setPack] = useState<PetPackManifest>();
  const pet = director?.pet_id ?? preview;
  const external = preview === pet ? pack : undefined;
  return (
    <div className="stack">
      <Reminder />
      <div className="home">
        <section className="showcase" data-pet={pet}>
          <div className="spread">
            <h2>{external ? external.display_name + " · 仅预览" : "我的伙伴"}</h2>
            <PetPickerDialog
              pet={pet}
              choose={(id, m) => {
                choose(id);
                setPack(m);
              }}
            />
          </div>
          <div className="platform">
            {visible && (
              <Suspense fallback={<small>正在准备模型…</small>}>
                <PetShowcase3D key={pet + ":" + external?.pack_id} pet={pet} pack={external?.pack_id} />
              </Suspense>
            )}
          </div>
          <small className="actions">
            <Icon name="rotate" size={20} />
            拖动旋转 · 360°
          </small>
        </section>
        <Companion pet={pet} />
        <Care />
      </div>
    </div>
  );
}
