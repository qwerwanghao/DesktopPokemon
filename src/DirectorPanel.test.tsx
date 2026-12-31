import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { DirectorPanel } from "./DirectorPanel";
import type { DirectorSnapshot } from "./ipc";
import { pets, petLabels } from "./engine3d/types";

it.each(pets)("opens the current %s in QA without switching the workspace", (pet_id) => {
  const state: DirectorSnapshot = {
    pet_id,
    mode: "standard",
    lock_opt_in: false,
    presence: "Unknown",
    confidence: 0,
    sitting_ms: 0,
    manual_hidden: false,
    auto_hidden_for_dnd: false,
    active: null,
    behavior: { primary_emotion: "happy", energy: 1, bond_score: 1 },
    hotkey: { registered: false, error: null },
    recovery: { restored: 0, interrupted: 0, manual_review: 0, reverify: 0 },
    error: null,
  };
  const html = renderToStaticMarkup(<DirectorPanel state={state} connected />);
  expect(html).toContain(petLabels[pet_id] + "的心情");
  expect(html).toContain(`href="?window=preview3d&amp;pet=${pet_id}"`);
});
