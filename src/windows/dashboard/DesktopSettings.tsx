import { useRef, useState } from "react";
import * as ipc from "../../ipc";
import { PetAvatar } from "../shared/icons";
import { required, useAction, useDashboard } from "./session";

type Slider = "scale_percent" | "opacity_percent";
const toggles = [
  ["snap_to_edges", "靠近屏幕边缘时吸附"],
  ["lock_position", "锁定位置"],
  ["auto_hide_on_fullscreen", "全屏或专注时自动隐藏宝可梦"],
  ["click_through", "完全点击穿透"],
] as const;

export function DesktopSettings() {
  const { director, settings, announce } = useDashboard();
  const { run, busy: saving } = useAction();
  const { run: recover, disabled } = useAction();
  const [preview, setPreview] = useState<Partial<ipc.StageSettings>>({});
  const [edits, setEdits] = useState<Partial<ipc.StageSettings>>({});
  const queued = useRef<Partial<ipc.StageSettings> | null>(null);
  const pendingSlider = useRef<Slider | null>(null);
  const stage = { ...(settings?.stage ?? ipc.defaultStage), ...edits, ...preview };
  const unavailable = disabled || !settings;
  const pet = director?.pet_id ?? "pikachu";
  function save(patch: Partial<ipc.StageSettings>) {
    // Keep focused controls usable during I/O. useAction owns one writer, which
    // drains later edits without ever replacing unrelated tray or wheel changes.
    queued.current = { ...queued.current, ...patch };
    setEdits((before) => ({ ...before, ...patch }));
    void run(async () => {
      try {
        while (queued.current) {
          const changes = queued.current;
          queued.current = null;
          required(await ipc.saveStage(changes));
        }
      } finally {
        queued.current = null;
        setEdits({});
      }
    }, true);
  }
  function slider(key: Slider, label: string, min: number, max: number) {
    function commit(value: number) {
      if (pendingSlider.current !== key) return;
      pendingSlider.current = null;
      setPreview({});
      if (value !== (edits[key] ?? settings?.stage[key])) save({ [key]: value });
    }
    return (
      <label className="stage-slider">
        <span>{label}</span>
        <output>{stage[key]}%</output>
        <input
          type="range"
          aria-label={label}
          min={min}
          max={max}
          step={5}
          disabled={unavailable}
          value={stage[key]}
          aria-valuetext={stage[key] + "%"}
          onChange={(e) => {
            pendingSlider.current = key;
            setPreview({ [key]: e.target.valueAsNumber });
          }}
          onPointerUp={(e) => commit(e.currentTarget.valueAsNumber)}
          onPointerCancel={() => {
            pendingSlider.current = null;
            setPreview({});
          }}
          onKeyUp={(e) => commit(e.currentTarget.valueAsNumber)}
          onBlur={(e) => commit(e.currentTarget.valueAsNumber)}
        />
      </label>
    );
  }
  return (
    <section className="desktop-settings">
      <div className="spread">
        <h2>桌面伙伴</h2>
        <div className="actions">
          <button
            disabled={unavailable || (stage.scale_percent === 100 && stage.opacity_percent === 100)}
            onClick={() => save({ scale_percent: 100, opacity_percent: 100 })}
          >
            还原外观
          </button>
          <button
            disabled={unavailable || saving || director?.auto_hidden_for_dnd}
            onClick={() =>
              void recover(async () => {
                await ipc.changeWindow("recover_stage");
                announce({ text: "已将桌宠移回主屏右下角，并恢复点击互动。" });
              }, true)
            }
          >
            找回桌宠
          </button>
        </div>
      </div>
      <div className="desktop-layout">
        <div className="desktop-preview" data-pet={pet} aria-hidden="true">
          <span>外观预览</span>
          <div style={{ opacity: stage.opacity_percent / 100 }}>
            <PetAvatar pet={pet} size={Math.round(stage.scale_percent * 0.68)} />
          </div>
        </div>
        <div className="desktop-sliders">
          {slider("scale_percent", "桌宠大小", 75, 150)}
          {slider("opacity_percent", "不透明度", 25, 100)}
        </div>
      </div>
      <div className="stage-switches">
        {toggles.map(([key, label]) => (
          <label key={key} className="switch-row">
            <span>{label}</span>
            <input
              type="checkbox"
              role="switch"
              aria-label={label}
              checked={stage[key]}
              disabled={unavailable}
              onChange={(e) => save({ [key]: e.target.checked })}
            />
          </label>
        ))}
      </div>
      <small className="stage-guide" role="status">
        {stage.click_through
          ? "点击将直接传给桌面。可从托盘关闭穿透，或点「找回桌宠」恢复互动。"
          : director?.auto_hidden_for_dnd
            ? "专注或锁屏期间暂时隐藏，结束后自动恢复。"
            : stage.lock_position
              ? "已锁定拖动，仍可点击互动。按住 Ctrl 滚动滚轮可调整大小。"
              : "拖动后自动记住位置。鼠标放在桌宠上，按住 Ctrl 滚动滚轮可调整大小。"}
      </small>
    </section>
  );
}
