# Web, Editorial, Charts & Diagrams Craft

## 1. Geometry, Radii & Anti-AI-Slop

- **Surface-appropriate geometry:**
  - **Aiden / product web (`packages/ui`, `aiden.rbc.com`):** `01 Geist Glass` inverted-L shell, `Geist literal` corner radii (`0–8px`), `Soft 4px` badges/chips, white-alpha borders with subtle top highlight on hover.
  - **Editorial, personal sites, audit/dev dashboards (`can.ac`, `wedding`, `rippled`):** Sharp architectural `rounded-none` (`0–4px` max), `1px` hairlines, open-grid dividers, custom sharp square scrollbars (`::-webkit-scrollbar`). Never mix bubbly `rounded-2xl`/`rounded-3xl` confirmation modals or cards into sharp architectural pages.
- **Kill AI-slop landing chrome:**
  - Never emit vanity stat walls (`40+ providers | 32 tools | 100k+ rust core`), circular CTAs (`read the source ↗` inside a GitHub README), `captured · autoplays · muted · loops` video captions, duplicate navbar rows in heroes, editorial cosplay (`§ 01` where unwarranted), palette-name footers, or invented bio filler padding grid gaps. Leave honest negative space / natural grid holes instead.
  - Never ship `bg-noise`, repeated radial corner blooms, gradient-clipped `H1` titles (keep `H1` solid high-contrast ink), muddy olive-yellow dark tokens (`#3c3728` / `#febc38`), or dingy eggshell light mode (use crisp paper luminance `~0.94`).
  - Never stamp a single liked hero motif (`moon`, `dither limb`, `aurora`) onto every secondary card — reserve hero signatures for hero/empty focal moments.
- **Frame-0 generative canvases:** Never display `"Starting renderer..."` toasts over WebGPU/canvas heroes. Paint frame 0 synchronously on CPU/blocking JS and hand off invisibly when WebGPU boots.
- **No "AI voice" copy:** Cut hype fluff (`"highly-competitive alternative"`), moralizing disclaimers, and sarcasm mocking minimalism.

## 2. Typography, Tables, Code & Media

- **Technical prose measure:** Don't clamp technical blogs below `850px` on desktop — size reading columns to `~880–1080px` with aligned rules and captions, cap breakout blocks before any TOC rail (`tocLeft - 32px`), and avoid orphaned 2-letter tail words or ellipsis-truncated titles.
- **Brand fonts everywhere:** Never let `ui-monospace` or system fallbacks leak into Mermaid diagrams, OG images, or SVG charts. Load exact project webfonts (`Geist`, Nerd-Font-patched `Berkeley Mono`, `Poppins` + `Roboto 300` at airy `1.85` leading where established) before measuring text.
- **Tables & code blocks:**
  - Never apply `display: block` directly to `<table>` (breaks layout) — wrap overflowing tables in a scroll container.
  - Keep narrative table annotations always visible inline (`.isa-table` style), never hidden behind hover popups.
  - Set `user-select: none` on code line numbers; keep colorful syntax highlighting (e.g., GitHub Light on paper, never washed-out monochrome); style `<mark>` and `::selection` intentionally (never raw browser yellow).
  - Never default to `language="text"`; place language labels in the code header bar, not floating chips overlapping lines.
- **Icons, logos & favicons:** Never mix `icon-only` and `TEXT ↗` links in one nav cluster. Never put white opaque boxes behind logos on dark tables or pre-crop social icons into circles. Verify favicons at true `16×16px` on both dark and light browser tabs.
- **Vector plates over blurry rasters:** Don't downsample 1280px OG rasters into ~200px grid thumbnails or naive-crop adjacent titles — emit crisp dedicated vector SVG plates. Match photo framing to natural orientation (`contain` for portrait, `cover` for landscape).

## 3. Responsive, Mobile & Interactive Polish

- **Mobile breakpoints (`375–430px`) are mandatory:**
  - Always include `html { -webkit-text-size-adjust: 100%; text-size-adjust: 100%; }` so mobile Safari doesn't inflate code snippets.
  - Never duplicate top-bar links inside a hamburger drawer, ship empty full-screen drawers, stretch compact icon controls to 100% width, or emit horizontal scrollbars (`"SCROLLBAR IS NOT GOOD DESIGN"`).
  - Unify container max-widths and border offsets across sibling routes so navigation never causes horizontal layout shifts.
  - Never embed transform-scaled 16:9 slide decks inside articles — build native responsive components that stack top-to-bottom on mobile.
- **Purposeful micro-interactions (`TraceFlow` bar):**
  - Never ship static/dead charts or slow laggy hover slides. Wire shared crisp hover/hit-test/tween primitives across all data-viz components.
  - 3D hover cards follow physical clearance (Z-lift out of the plane *before* rotating from angle → 0, Hearthstone-style) so cards never clip into neighbors.
  - Never use `AnimatePresence` crossfades on continuous timelapses (causes flashing).
  - Prefilled/authenticated user identity fields render as static typography, not fake editable `<input>` boxes.

## 4. Data Visualization & Diagram Craft

- **Honest valence encoding:** Map visual luminance/saturation directly to metric value (never array index). Highlight the single thesis winner/takeaway in accent color; **dim failures, noise, and tainted runs (`~0.3` alpha)** instead of making them shine with bright markers.
- **One vibrant accent + muted neutrals:** Avoid rainbow category soup; lead with the strongest single metric/delta; drop AI disclaimer footers and filler prose on posters/charts.
- **Legibility & hygiene:**
  - Minimum `12px` text in all SVG diagrams and sketches; keep `font-family` intact through SVG sanitizers; preserve drawn hand-sketch AABB hierarchy.
  - Orient timelines chronologically left-to-right; keep chart numbers horizontal (never 90° vertical rotated headers); extrapolate or flag partial trailing time buckets; format durations cleanly (`2m 40.2s`, never `2:40.2min`).
  - Never place white text directly over bright dither patterns or slap black translucent boxes behind hero copy over busy photos (compose imagery with genuine dark negative space).
  - Auto-flip Mermaid orientation (`LR ↔ TD`) when aspect ratio fits tighter; route clean curves instead of straight arrows crossing labels; connect semantic regions rather than dummy `"not in tree"` arrows.
  - Compose multi-card social shares into 2–3 balanced ~1.2–1.9:1 landscape grid sheets rather than tall vertical scrolls or 10 loose cards.
