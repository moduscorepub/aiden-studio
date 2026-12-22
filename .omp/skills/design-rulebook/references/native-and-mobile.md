# Native Desktop & Mobile Craft (Aiden, Aiden, Kraken, Widgets)

## 1. Neutral Dark Palette, Color Grammar & Contrast

- **Neutral dark baseline:** Default neutral dark surfaces to charcoal/near-black (`#08080a` / `#09090b` / `#141618` / `#070707–#181818`), never Tailwind slate/indigo blues (`#1e293b`, `#334155`, `#090a10`).
- **Chrome stays in the background's hue family:** Popovers, cards, borders, and faint text derive from the active theme's background OKLCH hue with lightness steps only (`chroma <= 0.03` for faint text). Never mix accent color into neutral backgrounds.
- **Token grammar (`theme-geist` / `tools/css/color-lint.ts`):**
  - Opaque surface ladder: `--bg-1` (sunken field) → `--bg-2` (page) → `--bg-3` (pane) → `--bg-4` (card) → `--bg-5` (raised) → `--bg-6` (opaque float).
  - Translucent ink washes: `--fill-1` (3%) → `--fill-2` (6%, resting controls/hover) → `--fill-3` (10%, hover control/idle selection) → `--fill-4` (15%, press). Never use `--fill-*` as a line or `--l1..l4` as a background fill.
  - Semantic hue roles (`H` ∈ `accent`, `ok`, `warn`, `bad`, `live`): `--H`, `--H-ink` (≥4.5:1), `--H-fill` (under white ink), `--H-tint`, `--H-tint-strong`, `--H-border`, `--H-ring`. Never write ad-hoc `rgb(from var(--bad) ...)` or raw hex literals outside theme sheets.
- **Audit contrast outside the terminal:** Users spend most of their time outside raw terminal cells. Verify ≥4.5:1 text / ≥3:1 UI mark contrast across omp chats, tool cards, palettes, settings, editors, and parked cards via **lightness-only** OKLCH adjustments so canonical themes (`gruvbox`, `dracula`, `tokyo-night`, `one-dark`, etc.) preserve their exact upstream hues.
- **Appearance is orthogonal to theme name:** Store independent `theme_dark` and `theme_light` choices with human display names — no `light-`/`dark-` prefix hacks or raw lowercase IDs.
- **Status semantics:** `done = green` (absent/cleared in persistent idle chrome), `attention/error = red`, `idle = dim`, `working = crisp shimmer/pulse` (never muddy orange/yellow). Never clear a finished/failed card's attention signal merely because the pane gained focus.

## 2. Apple 4-Part Edge Stack & Liquid Glass

UI with "all the parts of Apple design" still looks cheap when its edge stack or glass placement is wrong:
1. **Outer dark contact hairline** (`--pop-edge`, 0.5px black at 17% light / 60% dark).
2. **Inner specular light bead** (drawn by `glass()` on glass; `-aiden-rim: var(--rim)` on solid raised surfaces — never stack `-aiden-rim` onto glass).
3. **Layered black drop shadow** (`--pop-shadow` / `--modal-shadow`; tail fading by ~10–18pt; spread ≥ −⅓ blur; never tinted or white glow; `tools/css/shadows.ts`).
4. **Low-lightness translucent backdrop face** (`oklch L=0.20 / 70%` tint, `--glass-frost: 50%`; never opaque milky `oklch 0.33` / `94–98%` slabs).

**Glass placement boundaries:**
- **Floating chrome only:** Menus, popovers, palettes, pickers, toasts, tooltips, folded composers, media HUDs.
- **Never on active typing/reading surfaces:** Open/focused chat composer (`--composer-face` painted face over blur), welcome cards, inline AI edits, content cards, and full-height sheets stay solid/painted.
- **Notification Center (`2026-12-15`):** Subtle, highly transparent pure-blur panel backdrop (no refraction); stage `Needs you` stacks remain unbacked floating cards.
- **Seamless scroll edges:** Mask and blur the scrolling content layer directly (`Docked::mask`) rather than stacking a translucent rectangle over the transcript (which causes visible dark-mode bands).
- **No bleed-through:** Overlays must install a hover/click barrier underneath so underlying rows never highlight through open menus.

## 3. Layout, Typography, Scaling & Controls

- **Prose > Composer:** Keep Reader transcript wider than composer (`880px > 736px` Standard; `1000 > 856` Wide). Keep Markdown tables inside the prose column.
- **File editor smoothness (Zed benchmark):** Decouple code editor leading (`1.5` / `~20px` at `13px`) and font smoothing from tight terminal cell rows; soften ordinary-identifier syntax saturation.
- **Real typography:** Ship genuine `Geist-Italic` (never synthetic CSS shear), use curly `“…”` quotes, enforce `DESIGN_FONT == 13` compile-time parity, and apply `zoom: var(--tn-zoom, 1)` to **all** in-pane/over-pane menus and popovers.
- **Platform-authentic keycaps:** On macOS always render macOS glyphs (`⇧⌘V`) even when `swap_ctrl_cmd` is active; unify PC/Linux shortcuts in one `|`-divided cap with OS SVGs (no `+` chains). Inside `.btn`, render shortcuts as bare muted glyphs (70% ink) or tooltips, never boxed `.kbd` pills.
- **Optical icon parity:** Scale full-bleed square SVGs to `0.84em` (`0.78` ink slot) so they visually match Nerd Font glyphs. Never place two circular marks adjacent or concentric (`[logo] Model [effort]`, no chevron).
- **Implicit field rows:** Naming/renaming (tabs, sessions, hosts, secrets) is a menu's bare first row (icon + borderless input + italic default placeholder + muted trailing action hint) with offers below — no titled box, ring, or key legend.
- **Popovers & pickers:** Size model switcher to `~2/3` composer width, snug `30px` rows, **fixed height across tab/provider switches**; cover composer if <5 rows fit above/below; put `flow: "up"` group headers at the bottom (bar-side); never let a popover resize a compact host window (cap at 2–3 rows in compact panes).
- **Scrollbars:** Never nest two vertical scrollbars; never solve tab overflow with a vertical scrollbar. Float corner-aware scrollbars (`kit::rail`) ending **3–5px above the composer** (WhatsApp-style). Auto-fold floating jump pills (`↓ Latest`) to a small circle at rest.
- **Selection & focus:** Neutral plates (`--row-cur` / `--row-cur-idle`) everywhere; sidebar nav active row = lifted card (`--sel-bg` / `--sel-shadow`). **No focus rings on notification/feed cards** (`--plat-hl` neutral tint only). Exclude both `input` and `textarea` from generic `:focus-visible` rings so styled fields never double-ring.
- **Desktop ergonomics:** `user-select: none; cursor: default;` on chrome (`user-select: text` opt-in on content); live drag-resizing with quiet hover-only splitter grips and resize cursors; real OS macOS traffic lights (never custom HTML dots); respect shell PTY line editing (`zsh`/`fish`/`atuin`) under Aiden's native header.

## 4. Motion, Hover & Streaming

- **Anchored & physical:** Gate follow-transitions behind post-placement `.moored` so overlays never spawn at `(0,0)`. Ensure `PanePace` `SETTLE_MS >= max(FOLD_MS, HANDOFF_MS) + 50ms` before background FPS capping.
- **Asymmetric hover delays:** Chat/row hover footers use `0.4s` enter intent delay + `0.5s` leave grace (instant on `:focus-visible`), eliminating sweep spam and premature dismissal.
- **Guard `[hidden]`:** Any rule setting `display: flex|grid` on a toggleable element must qualify `:not([hidden])`.
- **Streaming continuity:** Stream edits, thoughts, and images at their settled geometry; never collapse mid-stream. Defer thought-step collapse `0.8s` after completion with `0.26s` easing.
- **Agent trays & progressive disclosure:** Show dots while main agent works, cards on yield or `wait` (kept open across 5s polling boundaries), expandable on-demand via `←←` or click. Auto-fold unfocused composers and tray widgets. Stack `Working` notification cards by default.

## 5. Mobile / Phone First-Class Craft

- **Keep Terminal + Reader identity** — never invent huge literal circle buttons, scaled-up desktop pills, or rounded gray group cards inside sheets.
- **Continuous inset-to-solid glass sheets:** Open menus/choosers at `Medium` (auto-fitted to content when shorter) floating `8px` inset (`20px` corners) with flat hairline-divided rows (no inner cards); morph smoothly to full-width solid (`12px` top corners) at `Large` for browsers/forms/editors.
- **Fullscreen navigation for complex views:** Files, Git, and Peek open as fullscreen sheets with one universal Back gesture (never half-sized undismissible popovers).
- **1-column stacking:** Stack multi-column tables, env notes, and image galleries to 1 column on phone; preserve subagent identity on folded pills.
- **Touch physics & keyboard:** `>=44pt` hit targets; press-in (`-aiden-hold`) centered on the element's *visible viewport rect*; never auto-focus mobile keyboards or show terminal softkeys in chat; highlight urgent tabs directly at the top of the drawer (no separate `"Needs you"` section).
