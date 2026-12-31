import { useState, useRef } from "react";
import { petLabels, pets, type PetId, type PetPackManifest } from "../../engine3d/types";
import * as ipc from "../../ipc";
import { Icon, PetAvatar } from "../shared/icons";
import { useRead, useDashboard, useAction } from "./session";

export function PetPickerDialog({
  pet,
  choose,
}: {
  pet: PetId;
  choose: (id: PetId, pack?: PetPackManifest) => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [query, search] = useState("");
  const [open, setOpen] = useState(false);
  const packs = useRead(ipc.petPacksList, "", open);
  const { platform, director, message } = useDashboard();
  const { run, busy } = useAction();
  const matches = (name: string) => name.toLowerCase().includes(query.trim().toLowerCase());
  const visiblePets = pets.filter((id) => id !== "maple");
  const builtins = visiblePets.filter((id) => matches(id + petLabels[id]));
  const available = packs.data?.available.filter(
    (m) => m.render_mode === "glb" && matches(m.display_name + m.pack_id + ".glb"),
  );
  function select(id: PetId, pack?: PetPackManifest) {
    function done() {
      choose(id, pack);
      dialog.current?.close();
    }
    if (platform === null || pack || id === pet) done();
    else
      void run(async () => {
        await ipc.behaviorEvent({ switch_pet: id });
        done();
      });
  }
  return (
    <>
      <button
        className="picker-open"
        onClick={() => {
          search("");
          setOpen(true);
          dialog.current?.showModal();
        }}
      >
        更换伙伴
        <Icon name="next" size={16} />
      </button>
      <dialog className="picker" aria-label="伙伴图鉴" ref={dialog} onClose={() => setOpen(false)}>
        <div className="spread">
          <h2>伙伴图鉴</h2>
          <button onClick={() => dialog.current?.close()}>关闭</button>
        </div>
        <input
          type="search"
          autoFocus
          placeholder="搜索伙伴或外观包"
          aria-label="搜索伙伴"
          value={query}
          onChange={(e) => search(e.target.value)}
        />
        <div
          className="picker-body"
          data-expanded={(packs.data?.available.length ?? 0) + visiblePets.length > 4}
        >
          {builtins.length > 0 && (
            <div className="picker-grid picker-builtins">
              {builtins.map((id) => (
                <button
                  key={id}
                  disabled={busy || (!director && platform !== null)}
                  aria-pressed={pet === id}
                  onClick={() => select(id)}
                >
                  <PetAvatar pet={id} size={60} />
                  {petLabels[id]}
                </button>
              ))}
            </div>
          )}
          {!!available?.length && (
            <>
              <h3 className="picker-heading">外观包（仅预览）</h3>
              <div className="picker-grid picker-packs">
                {available.map((pack) => (
                  <button disabled={busy} key={"pack:" + pack.pack_id} onClick={() => select(pet, pack)}>
                    {pack.display_name}
                    <small>.glb · {pack.pack_version} · 仅预览</small>
                  </button>
                ))}
              </div>
            </>
          )}
          {!available?.length && !builtins.length && <p>没有匹配的伙伴</p>}
        </div>
        {message?.error && <p role="alert">{message.text}</p>}
        {packs.error && <p role="alert">{packs.error}</p>}
        {platform === null && <p>预览模式仅切换此页的模型。</p>}
      </dialog>
    </>
  );
}
