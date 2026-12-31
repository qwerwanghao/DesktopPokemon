import { useEffect, useState } from "react";
import { Synth, interactions } from "./synth";
import { skills, skillLabels, type Skill } from "../engine3d/skills";

const storageKey = "pet.sfx";
function readSettings() {
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey) ?? "null");
    if (
      typeof saved?.muted === "boolean" &&
      Number.isFinite(saved.volume) &&
      saved.volume >= 0 &&
      saved.volume <= 1
    )
      return { muted: saved.muted as boolean, volume: saved.volume as number };
  } catch {
    /* Embedded webviews may restrict storage. */
  }
  return { muted: false, volume: 0.38 };
}

export function useSound() {
  const [synth] = useState(() => new Synth());
  const [settings, setSettings] = useState(readSettings);
  useEffect(() => {
    const sync = () => setSettings(readSettings());
    window.addEventListener("storage", sync);
    return () => {
      window.removeEventListener("storage", sync);
      synth.dispose();
    };
  }, [synth]);
  useEffect(() => {
    synth.setMuted(settings.muted);
    synth.setVolume(settings.volume);
  }, [synth, settings]);
  function change(patch: Partial<typeof settings>) {
    const next = { ...settings, ...patch };
    setSettings(next);
    try {
      localStorage.setItem(storageKey, JSON.stringify(next));
    } catch {
      /* Keep local settings. */
    }
  }
  return { synth, ...settings, change };
}

export function SoundControls({
  audio,
  preview = false,
}: {
  audio: ReturnType<typeof useSound>;
  preview?: boolean;
}) {
  const { synth, muted, volume, change } = audio;
  return (
    <>
      <div className="sound-line">
        <label>
          <input type="checkbox" checked={muted} onChange={(e) => change({ muted: e.target.checked })} />
          静音
        </label>
        <label>
          音效
          <input
            aria-label="音效音量"
            type="range"
            min="0"
            max="1"
            step=".01"
            value={volume}
            disabled={muted}
            onChange={(e) => change({ volume: Number(e.target.value) })}
          />
          {Math.round(volume * 100)}%
        </label>
      </div>
      {preview && (
        <div className="picks dpi">
          {(Object.keys(interactions) as (keyof typeof interactions)[]).map((id) => (
            <button key={id} disabled={muted || !volume} onClick={() => void synth.play(id)}>
              试听{interactions[id]}
            </button>
          ))}
        </div>
      )}
    </>
  );
}
export function SkillSelect({ skill, change }: { skill: Skill; change: (id: Skill) => void }) {
  return (
    <label className="skill-select">
      技能
      <select aria-label="技能" value={skill} onChange={(e) => change(e.target.value as Skill)}>
        {skills.map((id) => (
          <option key={id} value={id}>
            {skillLabels[id]}
          </option>
        ))}
      </select>
    </label>
  );
}
