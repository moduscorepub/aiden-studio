---
name: design-rulebook
description: >-
  Cross-stack design language, taste invariants, banned anti-patterns, explicit carve-outs, and
  visual workflow distilled from the user's real design critiques across native desktop/mobile apps
  (Aiden, Aiden, Reel, Kraken), TUI/CLI surfaces (omp, pi), web apps/landing pages, and data
  visualizations. Use whenever designing, building, restyling, polishing, or reviewing any UI,
  component, CSS stylesheet, TUI renderer, modal/popover/menu, icon set, theme, mobile view,
  chart, diagram, or web page.
---

# Design Rulebook

**Core law:** Taste is restraint — the ability to look at a working UI and delete 20% of it. Aim for **Apple / Geist / Aperture Science craft**: quiet, crisp, native-feeling, legible in both themes, with hierarchy built from typography, neutral surface steps, hairlines, and purposeful motion rather than borders, glows, or boxes.

Read the domain reference matching your surface before authoring new UI:
- **Native desktop & mobile (Aiden, Aiden, Kraken, widgets):** `references/native-and-mobile.md`
- **TUI, CLI & rendered tool output (`omp`, `pi`, diffs, trees):** `references/tui-and-content.md`
- **Web apps, landing pages, charts & diagrams:** `references/web-and-dataviz.md`

---

## 1. The 12 Hard Bans (Never Ship)

1. **No words in bubbles.** Never wrap text actions (`Edit`, `Stage`, `Cancel`, `Undo`, `Commit`), language names (`Python`/`JS`), or status notices in filled/ringed capsules (`border-radius: 999px`). Text controls are flat chips (`4px` dense / `6px` regular / `8px` phone; `0–4px` sharp on web infra/editorial). Shapes belong strictly to icon-only buttons or compact data chips.
2. **No side stripes on rounded boxes.** Never put `border-left` / `border-right` (`2–4px solid`) or `box-shadow: inset 2px 0 0` accent/status bars on any rounded element (`border-radius > 0`), card, callout, notice, or selected list row. Signal state via leading icon/dot, neutral selection plate, or subtle surface wash.
3. **No pixel-nudge alignment hacks.** Never write `top: ±1..2px`, `margin-top: ±1..3px`, `padding-top: 1..2px`, `vertical-align: ±1px`, `translateY(±1..2px)`, or `height == line-height` to fake centering. Use `text-box: trim-both cap alphabetic`, `align-content: center`, and `align-items: baseline` on grouped inline metrics.
4. **Icons first — no verbose labels or useless tooltips.** Default secondary actions, toggles, tool types, and narrow-header controls to monochrome vector icons (Lucide / Nerd Font via `findnerd`, never raw Unicode emojis or guessed codepoints). Fold related action variants into a single split button (`Approve ⌄`, `Commit ⌄`). **Attach hover tooltips ONLY to unnamed icon buttons** (and truncation popups only when text actually overflows) — never to labeled buttons, tabs, or file rows.
5. **Zero redundancy & dead chrome.** State every datum once. Never repeat titles, paths, icons, or states across adjacent layers. Never emit `Cancel | Select` or `Close | Use` footers on keyboard-dismissible popovers, `↑↓ · Enter · Esc` legends, boxed `<kbd>` pills inside buttons, `+1` collapse stubs (show the 1 item), summary count banners above short lists, or `Save` buttons on auto-saving drafts. Collapse empty/done chrome with `display: none` (never `visibility: hidden` holding dead gaps).
6. **One surface per container (no card-in-card / "everything yolo card").** Never nest bordered cards inside bordered cards, stack multiple borders around terminal/code content, or put `outline` buttons inside table rows (use `ghost`). Divide inside a single container with `1px` hairlines (`--l1`). Desktop picker search inputs are flat bottom-hairline rows, not boxed wells.
7. **No 2006 Aero or AI-slop materials.** Never use Tailwind slate-blue darks (`#1e293b`, `#334155`, `#090a10`), opposing corner radial gradients, dark-mode colored bloom halos, vertical button gradients, glossy plastic rims, `bg-noise`, vanity stat walls, sparkle/wand AI clichés, or opaque milky fake glass. Never put glass on active typing/reading surfaces (focused composer, welcome card, inline editor). Never wash selection rows with accent color or put focus rings on notification/feed cards (use neutral plates).
8. **No monospace in UI chrome.** Sans (`Geist`) for everything a person reads — labels, titles, notices, dialogs, paths, branches, SHAs, counts (`tabular-nums`), keycaps, model/host names. Reserve monospace strictly for code, terminal grids, shell/python modes, diffs, and raw program output.
9. **No generic dimmed modals stealing focus.** Don't summon centered dimmed modals for contextual or blocking prompts (`/btw`, `ask`, secret/paste/approval, quick logging) or trap live monitoring inside separate "Agent Hub" pages. Prefer inline cards, anchored popovers, Spotlight-style bars, or composer-morphing prompts (iOS-27 style).
10. **No raw dumps or leaked internals.** Never render raw `JSON.stringify`, raw JSON Schema, raw XML, `language="text"` fallbacks, `attachment://1`, or raw session IDs (`sess-...`) to users. Always provide semantic renderers (type-colored iconless JSON trees, highlighted TS types, dimmed `Untitled …` fallbacks).
11. **No teleporting, snapping, or laggy motion.** Gate positional transitions behind post-placement `.moored` so overlays never fly from `(0,0)`. Match every animated open with a fast exit (`~½` duration). Keep utility pickers (`ModelPicker`) instant and keyboard arrow steps zero-lag. Use asymmetric hover delays (`0.4s` enter / `0.5s` leave grace, instant on `:focus-visible`) on hover-revealed row footers. Never collapse streaming blocks mid-stream or stream images at a different size than settled output. Never write `prefers-reduced-motion` / `prefers-reduced-transparency` dead branches in Aiden/Aiden native apps.
12. **No destructive shortcuts.** Never mutate user-visible UI just to appease a failing test. Never prune unimplemented settings when told they don't work yet — wire them. Never drag full engine chrome (infinite white canvas, `cwd`, model pickers) into focused/ephemeral views. Never stamp a liked hero motif onto every card.

---

## 2. Explicit "Keep This" Carve-Outs (Do NOT Over-Purge)

Preserve these explicitly approved patterns:

- **Kept pills & shapes:** omp composer's round outlined selector pills (model, effort, thinking, mode, agent); desktop palette scope pills; icon-only shaped buttons; phone search box & circular pill search; `5px`-radius color-keyed `1px` hairline composer chips (no resting fill); concise text labels on primary CTAs (`Commit`, `Refine plan`, `Save and quit`).
- **Kept straight bars:** Square full-bleed code/diff/stacktrace/merge gutters (`.sf-ln.mk`, `.sf-dg`, `.sf-st-ln`) and blockquotes; heavy `▎` severity rail with default-foreground body on TUI advisor notes.
- **Kept TUI cards & airgaps:** Heavy tools stay framed (`bash`, `edit`, `task`, `ask`; `resolve` keeps its subtle tinted background); user chat messages keep the full-width `userMessageBg` band; 1-line airgap above framed tool blocks and idle status bar; padding preserved on tool blocks, user messages, and inputs even in `tui.tight`.
- **Kept signature motion & accents:** Animated top focus glow/stripe (`≤15%` bloom, travels as plain line, drains as one piece); liquid tab glide & `-aiden-bridge` dock joins; `Spindle` acceleration-colored working spinner (monochrome at rest); thinking starburst `✶`; custom effort ring → flickering fireball at `max`; Companion-only edge glow; quiet aurora under the `736px` empty composer; active text shimmer on TUI task/job labels; ordered stacked per-block icons in tabs (never 1 icon + count); two-stage lifted GitKraken graph trail bands.
- **Kept quirky/brand icons:** Windows logo `\ue70f` for Context Window; `` for `read` and `•` for `task` progress; outer ring around user avatar; Apple color emojis allowed strictly in social/Twitter data-viz categories (stripped from titles).
- **Kept web/editorial anchors:** `01 Geist Glass` + `Geist literal` + `Soft 4px` badges on Aiden web; Swiss `03` white paper + GitHub Light colorful syntax on `can.ac`; `.isa-table` with always-visible inline row annotations; `aiden.rbc.com` WebGPU eclipse (`41deg`) with frame-0 blocking JS draw; `TraceFlow` hover micro-interactions + filled dither.

---

## 3. Workflow Discipline (Diverge → Converge → Verify)

- **Separate Diverge from Converge.** For non-trivial new UI or redesigns, present **3–6 structurally distinct inline SVG mockups** (not timid CSS color tweaks) before writing code. Once a direction is picked, propagate tokens **virally** across the host view AND every owned picker, popover, modal, and sibling sub-view.
- **Delete poisonous legacy examples.** When replacing a bad pattern (e.g., bordered rename popover with key hints, side-stripe example plugin), remove or rewrite the old template/example in the same change so future agents stop cloning it.
- **Verify the real rendered pixels.** Never yield UI work without inspecting rendered output in **both light and dark themes**, at desktop and compact/mobile (`390×844`) widths, checking alignment, contrast, truncation, and zero overlap.
- **Preserve design freedom.** Treat these rules as hard guardrails against known slop and regressions, not rigid layout boilerplate — rethink information architecture first (*"should this modal/hub even exist?"*).
