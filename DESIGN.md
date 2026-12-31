---
version: alpha
name: DesktopPokemonPet — Sunlit Poké-Bento Studio
description: Windows 11 consumer-friendly 3D Pokémon desktop companion Control Center and Spotlight chat design system.
colors:
  ground: "#F2F4F8"
  rail: "#FAFBFD"
  surface: "#FFFFFF"
  surface-subtle: "#F6F8FB"
  ink: "#1C222D"
  ink-secondary: "#586374"
  border-hairline: "rgba(28, 34, 45, 0.08)"
  accent-primary: "#1E2430"
  accent-coral: "#E65C32"
  accent-coral-text: "#C2411B"
  habitat-pikachu: "#FFF6CC"
  halo-pikachu: "#FFE56B"
  habitat-gengar: "#F1ECFF"
  halo-gengar: "#B8A1F8"
  habitat-maple: "#FFF2E3"
  halo-maple: "#F7BC78"
  status-ready: "#15803D"
  status-warn: "#B45309"
  status-danger: "#C82828"
typography:
  sans:
    fontFamily: '"Segoe UI Variable", "Microsoft YaHei UI", "PingFang SC", system-ui, sans-serif'
  mono:
    fontFamily: '"Cascadia Mono", Consolas, monospace'
  title:
    fontSize: 22px
    lineHeight: 28px
    fontWeight: 650
  heading:
    fontSize: 16px
    lineHeight: 22px
    fontWeight: 600
  body:
    fontSize: 14px
    lineHeight: 21px
    fontWeight: 400
  caption:
    fontSize: 12px
    lineHeight: 16px
    fontWeight: 500
rounded:
  tile: 20px
  control: 12px
  pill: 999px
spacing:
  unit: 4px
  tile-padding: 18px
  grid-gap: 16px
  rail-width: 68px
---

## Overview

DesktopPokemonPet presents a calm, tactile **Sunlit Poké-Bento Studio** interface tailored for Windows 11. Everyday users interact with an uncluttered companion studio and floating Spotlight chat bar, while advanced diagnostics, SQL/audit timelines, Skills/MCP trust controls, and the 3D QA Lab remain fully intact inside an opt-in developer mode under Settings.

## Colors

- Use cool porcelain-mist `ground` behind matte white `surface` Bento tiles so the UI stays crisp without drifting into cream or beige tones.
- Reserve `accent-primary` for primary buttons, active rail selection, and user chat bubbles.
- Use `accent-coral` strictly for active daily-care toggle switches and subtle highlights; use `accent-coral-text` whenever coral appears as readable text on light backgrounds to guarantee WCAG AA contrast (`>= 4.5:1`).
- Apply `habitat-*` and `halo-*` tints exclusively to the active companion's 3D showcase floor halo and Spotlight reply tint (`pikachu`, `gengar`, or `maple`).
- Reserve `status-ready`, `status-warn`, and `status-danger` strictly for real operational states.

## Typography

- Use `sans` for all headings, labels, navigation, and chat copy.
- Reserve `mono` exclusively for developer-mode SQL queries, SHA-256 digests, and JSON schemas.
- Apply `font-variant-numeric: tabular-nums` to all dynamic metrics, intervals, confidence percentages, energy, and bond readings.
- Apply `text-wrap: balance` on headings and `text-wrap: pretty` on short explanatory prose.

## Layout

- Keep the Control Center anchored by the native Windows 11 window frame (`— □ ×`); never render fake macOS window buttons or duplicate caption bars.
- Left navigation is a slim floating icon rail (`rail-width`) with four everyday destinations (`伙伴`, `提醒`, `AI 与语音`, `记忆与性格`) plus a bottom gear entry (`设置`). Collapse into a compact top/bottom bar below narrow breakpoints without introducing horizontal scroll.
- Home (`伙伴`) is an asymmetric two-column Bento grid: a tall rotatable 3D companion showcase on the left paired with companion status and daily care toggles on the right. Do not place AI status or Spotlight launch tiles on Home; both live inside `设置`.
- Spotlight is a titleless floating capsule (`600px` max width) that grows smoothly with conversation content and collapses cleanly on `Esc` or blur.

## Elevation & Depth

- Declare elevation once on Bento tiles using soft layered shadows (`0 1px 2px oklch(0 0 0 / 0.04), 0 8px 24px oklch(0 0 0 / 0.05)`) rather than combining thick outlines with wide shadows.
- Use faint `border-hairline` only as structural dividers between list rows or inside inputs.

## Shapes

- Maintain concentric radii: outer Bento tiles and the Spotlight popover use `tile` (`20px`) with `tile-padding` (`18px`) or `12px`, pairing naturally with `control` (`12px`) inner buttons/inputs and `pill` (`999px`) switches and badges.

## Components

- **Brand & Navigation Icons**: Top-left brand mark is a detailed colored Pokéball (`PokeballBrandMark`). The first rail icon (`伙伴`) is a distinct monochrome geometric Pokéball (`PokeballNavIcon`, `currentColor`, filled sunlit highlight when active inside `accent-primary`). Never duplicate the colored brand mark inside the rail.
- **Spotlight Companion Icons**: Reply bubbles render the detailed colored round avatar matching the active pet (`PetAvatar`). The left edge of the Spotlight input bar renders a distinct minimalist monochrome pet silhouette/ear crest (`PetCrestIcon`) that subtly shifts to the pet accent color on input focus.
- **Rotatable 3D Showcase & Scalable Pet Picker**: Home hosts an interactive 360° rotatable Three.js showcase (`PetShowcase3D`) with a `更换伙伴 ›` button opening a searchable, scrollable Pokedex Picker Dialog capable of scaling to dozens of companions and `.glb` packs. Dispose resources and call `forceContextLoss()` immediately whenever inactive or hidden.
- **Controls & Motion**: Use spring-eased GPU-composited transitions (`cubic-bezier(0.22, 1, 0.36, 1)`, `180ms–240ms`) with explicit `transition-property` (never `transition: all`). Support `scale(0.96)` button press feedback, sliding segmented controls, spring pill switches, `grid-template-rows: 0fr -> 1fr` accordions, micro-slide page transitions, Spotlight bubble enter transitions, and real-time voice bars. Respect `prefers-reduced-motion` and emit zero idle GPU animations when hidden.

## Do's and Don'ts

- Do keep everyday screens free of raw internal keys (`auth_mode`, `billing_source`, `soul_sha256`, `system_inferred`, `tos_compliance_note`).
- Do preserve every safety gate in plain Chinese: L2 approval prompt, separate `L1-OptIn` lock-screen dialog, `allow_paid_fallback = false` default, write-only credentials, and exact `"DELETE"` factory wipe with independent `delete_pets` and `delete_skills` switches.
- Don't ship nested card-in-card clutter, eyebrow kickers, numbered section prefixes, or `transition: all`.
- Don't render fake macOS traffic lights or leave WebGL contexts alive when the showcase, QA Lab, or Dashboard window is hidden.
