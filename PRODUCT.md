# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Primary users are everyday Windows 11 desktop users (knowledge workers, developers, and Pokémon fans) who want a friendly, low-friction 3D desktop companion for daily break coaching and quick natural-language AI chat without confronting developer jargon or raw diagnostic tables. Secondary audience is power users and developers who opt into an explicit "高级 / 开发者" mode to inspect read-only SQL/audit timelines, manage Skills/MCP trust, use the 3D QA Lab, or run native system diagnostics.

## Product Purpose

Deliver a local-first 3D Pokémon desktop companion (Pikachu, Gengar, plus bonus Maple) on Windows 11 that stays calm and lightweight in daily office work, encourages hydration, posture, and eye-care breaks honestly without invasive surveillance, and provides effortless AI chat and reminder setup through a floating Spotlight bar and an approachable desktop control center. Success means an everyday user can switch companions, toggle reminders, configure an AI API key, and converse via Spotlight cleanly without encountering raw internal field names (`auth_mode`, `billing_source`, `soul_sha256`, `system_inferred`, etc.), while every `[V1-Must]` capability and security guarantee remains intact behind progressive disclosure.

## Positioning

A local-first, zero-external-model-dependency procedural 3D Pokémon companion backed by a pure-Rust verified Agent Runtime, honest presence estimation (`Unknown` + confidence, never equating input silence with verified rest), strict local security boundaries (DPAPI secrets, `allow_paid_fallback = false`, L2 approvals, emergency rollback), and zero-token autonomous behavior—presented as an approachable consumer desktop companion rather than an engineering console.

## Operating Context

Windows 11 desktop (primarily bright office/daylight usage, 100%–150% DPI scaling), running as a thin Tauri v2 WebView2 host over 11 pure-Rust domain crates. Two UI surfaces are in scope for full redesign:
- **Control Center (`main` window)**: Default `1160×780` (min `340×400`). Native Windows 11 frame (`— □ ×`, zero fake macOS traffic lights). Slim floating left icon rail with 4 everyday sections (`伙伴`, `提醒`, `AI 与语音`, `记忆与性格`) plus bottom gear entry (`设置`, which houses AI Assistant status, Spotlight `Alt+Space` launch, emergency recovery, backup/data migration, and the default-OFF `高级 / 开发者模式` toggle unlocking SQL/audit timeline, Skills/MCP trust, 3D QA Lab, and native diagnostics/wipe). Home (`伙伴`) opens directly onto a tall rotatable 3D companion showcase (scalable `更换伙伴 ›` Pokedex picker dialog for dozens of Pokémon + `.glb` packs) paired with live companion status (emotion, honest presence, energy, bond, stage visibility) and quick daily reminder toggles—no AI/Spotlight shortcut tiles and no metric tables on Home. AI setup behaves like a consumer AI client (pick provider, enter key, choose model, test connection), tucking pricing, internal protocol keys, CLI templates, routing, and rate limits into collapsible advanced options.
- **Spotlight (`spotlight` window)**: `Alt+Space` / double-click pet floating bar (`600px` wide, titleless ceramic capsule, auto-hides on blur/`Esc`) retaining recent conversation bubbles (with colored pet avatar matching active pet) and 3 quick prompt suggestions, using a distinct minimalist monochrome pet crest silhouette in the input bar, hiding raw verification class identifiers and technical metadata behind optional expansion while keeping Hold-to-Speak PTT, TTS read-aloud, and clear human-readable L2 approval cards.

## Capabilities and Constraints

- Preserve 100% of existing `[V1-Must]` backend and typed IPC capabilities (`src/ipc/index.ts`); reorganize visibility and UX via progressive disclosure without deleting functionality.
- Non-negotiable security and privacy invariants: explicit L2 approval prompt for sensitive actions, separate `L1-OptIn` lock-screen confirmation dialog, exact `"DELETE"` confirmation with independent `delete_pets` and `delete_skills` switches for factory wipe, write-only credential fields (`has_secret` status only, zero plaintext echo), `allow_paid_fallback = false` default, and explicit `NotConfigured` / `Disabled` states for unimplemented `[V1-Optional]` / `[Future]` features.
- Engineering constraints: zero new Cargo crates or npm packages (`Cargo.lock` and `package-lock.json` untouched), stay on React + plain CSS variables (no second styling framework), preserve `visiblePolling` hidden/occluded zero-polling invariant (0% hidden GPU 3D target), preserve lazy mount + `forceContextLoss()` unmount of embedded 3D QA Lab, and keep standalone routes (`?window=pet-stage`, `?window=spotlight`, `?window=preview3d`, `?window=vfx-overlay`) working intact.

## Brand Commitments

- Name: `DesktopPokemonPet` (Chinese UI display name: `桌宠伙伴` / `DesktopPokemonPet`)
- Built-in companions: 皮卡丘 (`pikachu`), 耿鬼 (`gengar`), 枫糖 (`maple`, procedural-only bonus pet without `soul.md`)
- Existing mark: `src/mark.svg`
- Pinned aesthetic & motion direction (user-confirmed): Windows 11 native **Sunlit Poké-Bento Studio** (`win11-bento.png` + all 7 user revisions: colored Pokéball brand mark, distinct monochrome Pokéball nav icon, rotatable 3D Home showcase with scalable Pokedex picker, companion status & care beside the model, AI & Spotlight tiles moved into Settings, colored pet avatar on Spotlight replies distinct from monochrome pet crest in the input bar; native Windows 11 `— □ ×` chrome, zero fake macOS traffic lights, fluid GPU-composited spring animations).
- Voice & copy: Warm, concise, honest Chinese UI copy. Never fabricate verification certainty (input silence cannot prove rest) and never surface raw English internal keys or debug enums in everyday user screens.

## Evidence on Hand

- Authoritative specifications: `docs/00`–`docs/08`
- Live typed IPC and backend implementation: `src/ipc/index.ts`, `crates/pet-agent/src/workspace/`, `src-tauri/src/{director_host,workspace_host}.rs`
- Real Windows 11 user validation: configuring an API provider and chatting through Spotlight succeeded end-to-end on Windows 11 (`DesktopPokemonPet-windows` Artifact `18310260424`).
- Existing 3D rigs and QA Lab: `src/engine3d/`, `src/windows/preview3d/Preview.tsx`.
- Incumbent developer-console UI (`src/windows/dashboard/*`, `src/windows/spotlight/*`) serves strictly as functional inventory and visual anti-reference.

## Product Principles

1. **日常极简，高级按需**：日常界面聚焦伙伴、提醒、对话与简洁配置；审计、SQL、哈希、协议内部参数与原生探针统一收进显式「高级 / 开发者」模式或折叠高级选项。
2. **人话优先，状态诚实**：用清晰自然的中文传达状态、风险与建议，不暴露内部字段名与技术枚举，同时诚实告知不确定性。
3. **轻触即达，不扰工作**：Spotlight 轻量紧凑、保留近期对话与快捷建议、失焦即收起；主控面板让高频操作在两次点击内完成。
4. **安全红线绝不隐形**：简化视觉绝不弱化安全确认——敏感操作审批、锁屏独立授权、付费降级保护与彻底清除确认必须清晰可懂。
