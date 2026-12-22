# Layout & type — Apple's desktop metrics, mapped to Geist

The detail behind SKILL.md §1 and §3. Values marked [measured] were read from AppKit on macOS 27; "≤15" means the compact (pre-Tahoe) metrics. **Geist at 13px matches SF at 13pt** (width, x-height and cap height all within ~1%), so Apple's pt tables map 1:1 to our px.

Contents: 1 Type scale · 2 Tracking & leading · 3 Numbers, identifiers & code · 4 Truncation & wrapping · 5 Capitalization · 6 Spacing · 7 Controls & rows · 8 Chrome, splits, settings · 9 Radii · 10 Icons & text · 11 Density · 12 Known gaps

## 1. Type scale

| Apple style | Size/line | Weight (emphasized) | Ours |
|---|---|---|---|
| Large Title | 26/32 | Regular (Bold) | doc titles 26–27 |
| Title 1 / 2 / 3 | 22/26 · 17/22 · 15/20 | Regular (Bold / Bold / Semibold) | titles 15–17 at 550 |
| Headline | 13/16 | **Bold** (Heavy) | row titles at 550 |
| Body | 13/16 | Regular (Semibold) | chrome labels `--fs-chrome` 13/16 |
| Callout / Subheadline | 12/15 · 11/14 | Regular (Semibold) | meta `--fs-meta` 12/16; `--fs-cap` 11 (keycaps, tiny badges) |
| Footnote / Captions | 10/13 | Regular / Medium | 10 = the floor |

- Native menus, menu bar, tooltips, sheets and alerts are 13; palettes and tooltips are 11. Our 14px body is ~8% bigger than the native UI around it. **13px for chrome labels** (`--fs-chrome`/`--lh-chrome` 13/16: rows, menus, buttons, status, sheets); **14px for copy** (`--fs-copy` 14/20: docs, transcripts, commit bodies). [measured] No half-px sizes: 11, 12, 13, 14, never 11.5 or 12.5.
- **Emphasis is a weight step, not a size step:** Headline and Body are both 13; only weight separates them. Inside a row, go from 400 to 550 at the same px. +1px breaks row baselines. ([WWDC20 10175](https://developer.apple.com/videos/play/wwdc2020/10175/))
- **Floor 10px, after zoom.** Aiden's `--tn-zoom` at font 11 turns 11px caps into ~9.3px; clamp role sizes so nothing renders below 10. ([HIG Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility))

## 2. Tracking & leading

- **Tracking depends on size:** SF goes positive below 12pt (+.012em at 10, +.006 at 11), is 0 at 12, then negative from 13 (−.006em at 13, −.011 at 14, −.026 at 17). Geist has no optical-size axis and no tracking table, so set it per role: 11–12px meta 0 to +.005em (never negative); 13–14px about −.003em; 15–20px titles −.014 to −.02em; 24px+ −.028 to −.04em (Vercel's own Geist CSS: 0 for 12–16px labels, −.02em for 14–20 headings, −.04em at 24+). ([HIG Typography](https://developer.apple.com/design/human-interface-guidelines/typography), [Geist](https://vercel.com/geist/typography))
- **Declare tracking on each text role, not on `body`:** `em` letter-spacing resolves where it is declared and inherits as px.
- **Leading:** Apple's styles are tight (13/16, 12/15, 11/14, 15/20, 17/22), and the tight/loose variants are exactly −2/+2. Single-line labels use 16px boxes at 13px and 20px at 14px. Two-line rows use the tight pairs (13/14 + 11/13). The 1.45–1.5 ratio is for reading copy only; on a flex row label it inflates the row. Line heights sit on a 4px grid (16/20/24/32…).
- **Line length:** cap copy blocks at ~66ch (~600px at 14px) even inside a wide panel (prefs row hints 60ch, section footnotes 66ch, empty-state text 40ch). A chat transcript is the exception and reads on a wide measure: omp's Reader 880px at 14px (~95–100 characters; Wide 1000px, Full the pane's) with the composer 144px inside it (736px), Spine a 920px column with 760px prose (Wide 1240/1080px, Full uncapped).

## 3. Numbers, identifiers & code

- **Geist digits are proportional by default** ("0" is 663 units, "1" is 384). Put `font-variant-numeric: tabular-nums` on every number that updates, sits in a column, or is right-aligned: nav counts, badges, `+12 −3`, the status bar, timers, progress. Numbers inside prose stay proportional.
- **Identifiers are interface text, so they're sans:** SHAs, IDs, paths, branches, hosts, model names, sizes and times read in Geist like the rest of the row, as SF Pro carries them in Apple's own apps. Hierarchy comes from the gray tier and weight (`--t3` meta, a 550 leaf), never from switching face. Where a value must be retyped exactly (a token, a code to enter elsewhere), give it a copy button; a slashed zero is not the fix (the engine wires no `font-feature-settings`; only `tabular-nums`).
- **Mono marks code, nothing else:** terminal output, code and hex, diff code lines, inline `code` and fenced blocks, SQL/notebook source, raw program output. An inline code span inside a sans row aligns on the baseline (`align-items: baseline`), one px smaller than the sans beside it (Ioskeley Mono Term 13 sits ~.55px off Geist 14 with equal line boxes, visible at 2×).

## 4. Truncation & wrapping

- **Truncate paths, file names, branches and refs in the middle;** the distinctive part is the end (`…/view/place.rs`, `feature/…-v2`). Cut at separators first and keep the leaf: `-aiden-ellipsis-at: path` (whole `/` or `\` segments go, the leaf stays) or `middle` (both ends kept: commands, branch names, IDs), with `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`. Tail truncation (`end`, the default) is for prose (commit subjects, titles); bidi lines and line-clamp's last line always cut at the end. The full value always goes in `title`. Apple: "an ellipsis in the middle preserves the beginning and end". ([HIG Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables))
- **Tighten before truncating** (Apple's `allowsDefaultTighteningForTruncation`): a single-line label may tighten down to ~−.02em before it ellipsizes. Never apply this to mono.
- **Wrapping:** use `text-wrap: balance` on short headlines (empty states, dialog and toast titles, callouts) and `line-clamp: 2` for message previews; balance also evens paragraphs broken inside a long token (`overflow-wrap: anywhere`, fingerprints). Fields that grow with their text use `field-sizing: content` (inputs as wide as their text, textareas as tall as their lines at the real width, empty = placeholder size, clamped by min/max; kit `TextArea::min_rows/max_rows`, `rows(n)` fixed). Underlines skip descenders (`text-decoration-skip-ink: auto`, the default). The engine ignores `text-wrap: pretty` and `text-box-trim`.

## 5. Capitalization & ellipses

- Sentence case stays the rule in our DOM; the current HIG allows it when used consistently. **Native menus are the exception:** items in the menu bar and context menus built through `aiden_window` menus use Title Case ("Copy Path", "Reveal in Finder"), because they sit beside system items such as "Enter Full Screen".
- A command that asks for more input before acting ends in "…" (U+2026): "Rename…", "Settings…", "New Branch…".
- In a menu group, either every item has an icon or none does. Column headings take no trailing colon.

## 6. Spacing

- **8 / 12 / 20:** 8px between related controls, ≥12px around a separator, 20px to the container edge, 16–20px before the action row. AppKit still encodes this (standard spacing 8, edge 20, `NSStackView` 8, grid 6). [measured] Dense chrome keeps our 10–14px paddings and 2–8px gaps; forms, dialogs and settings breathe on 8/12/20.
- **Forms:** either a two-column form (labels right-aligned on a shared axis, controls left-aligned 8px after) or grouped inset sections (System Settings: ~37–38px rows with hairlines inset 10 at both ends, label leading, control trailing, a 13px semibold header 10 above each card and **30px from a card or its footnote to the next header** [measured, macOS 27.2.1; apple-layout §5.2]). Dependent options indent under their parent's leading edge. A group label shares its baseline with the first control.

## 7. Controls & rows

| Control (pt) [measured] | mini | small | regular | large | x-large |
|---|---|---|---|---|---|
| Push / pop-up / segmented / search | 16 (≤15: 13) | 20 (16) | **24** (20) | 28 | **36** |
| Text field | 19 | 22 | 24 | 24 | — |
| Checkbox / radio row | 12 | 14 | 16 | 18 | — |
| Font | 9 | 11 | 13 | 13 | 13 |

Keep the table's AppKit context when quoting it. A separate macOS 27.0 (26A428) `NSHostingView` fitting-size probe of `Button("Hello")` with `.glass` and `.bordered` measured heights **13/20/24/28/36**; its mini value differs from the AppKit table. Control/style/context matters, and a fitting rectangle is not a knob size or hit target.

- **Mapping:** `--ctl-h-sm` 24 (radius 6) = a regular form control and bar buttons; `--ctl-h` 28 (radius 6; house policy: no capsules on text controls) = large (toolbar); `--ctl-h-lg` 32 (capsule) = the one hero action per view. Inspectors, sheets and popovers use the compact tier (20–22px controls), as Apple does with `prefersCompactControlSizeMetrics`. Shape follows height: a rounded rect up to 24px tall, a capsule from 28px up. ([WWDC25 310](https://developer.apple.com/videos/play/wwdc2025/310/))
- **Rows:** sidebars come in small, medium and large sizes: 24/28/32 (HIG, 11/13/15pt text, 16/20/24 icons), now 24/32/40 in AppKit. Table rows are 24 with 28px column headers. Outline indent is 13. Menu items are 24 with 5px vertical menu padding and ~11px separators: ours are `--menu-row` 24 and `--menu-pad` 5, shortcuts a plain `--t3` glyph string (`Kbds::plain()`). Our nav rows (30–32) and 24px trees already sit on these.
- **Hit targets:** 28×28 is the default and 20×20 the minimum. Hover actions inside rows need a ≥20px box even when the glyph is 12–14px.

## 8. Chrome, splits, settings

- The title bar is 32 (28 before Tahoe). Toolbars are 52 unified, 40 compact, 68 expanded. Traffic lights are 14px with a 23px pitch; in a 52px unified bar the first one sits 19px from the edge, vertically centered. [measured]
- Toolbar symbols are 13pt at large scale, an ~18px box. Our 15px icons read a step smaller than native; 16 is closer.
- **Splits:** sidebar minimum 144; content minimum 200; the default inspector is 270 wide (min = max); thin dividers are 1px. Docked sheets default to ~270–320px with a ~240px minimum. Every hidden pane has a toolbar button, a menu command and a shortcut. Nothing critical lives only at the bottom edge of a window (the status bar holds redundant facts only).
- **Settings windows:** no minimize or zoom; the title is the current pane; reopen on the last pane.

## 9. Radii

- Apple has three shapes: **fixed**, **capsule** (height/2) and **concentric** (parent radius − padding, with a fallback radius when the element stands alone). ([WWDC25 356](https://developer.apple.com/videos/play/wwdc2025/356/))
- **Nested radii derive from the window.** macOS 27 window corners are 16 (Sequoia 10): `--win-r: 16px`, and anything inset takes outer − inset (Aiden `--tn-card-r: calc(var(--win-r) - var(--tn-inset))`). A 16px panel 8px inside a 16px window corner is rounder than its container and pinches the gutter.
- **Corners are continuous** (`corner-shape: continuous`, set by theme-geist on every element), matching Apple's; capsules stay capsules. Set `round` only where a circle must stay circular.
- **Glass bars:** a 46–48px bar at radius 14 holding 26–28px buttons at ~10px inset wants inner radius ~4. Otherwise make the bar a capsule with capsule buttons, which is Tahoe's answer.
- Dense surfaces don't copy Tahoe's large radii; corners limit what fits in them.

## 10. Icons & text

- **Geist's cap-height center is exactly the center of its content area,** so `align-items:center` on a line box equal to the text's line-height aligns an icon to cap height with no nudge. Lowercase-only labels look ~1px low next to an icon; Apple doesn't correct this, and neither do we.
- **Size by scale:** ~1.1× the font size for icons in rows (Apple's medium: 14 at 13pt) and ~1.35× for toolbar icons (large: 18 at 13pt). Stroke weight follows text weight: 1.45 next to 400–500 text, ~1.6–1.7 next to 550 titles.

## 11. Density

- Tahoe made macOS ~20% less dense: regular controls went 20→24, medium sidebar rows 28→32, the title bar 28→32. Apple itself keeps compact metrics for "complex inspectors and popovers", and critics (Hockenberry, Heer, Heger) call out lost density and tiny menu icons.
- **Two tiers:** chrome and navigation are Tahoe-like (28–32px rows, 24–28px controls, 13–14px text). Inspectors, trees, the git block, tables and popovers are compact (22–24px rows, 20–22px controls, 11–12px text, 12–14px icons). Mac density is limited by legibility (the 10px floor), not by fingers.

## 12. Known gaps

- The engine has no `font-feature-settings`, `text-wrap: pretty` or `text-box-trim`; don't write them expecting an effect.

Sources: [HIG Typography](https://developer.apple.com/design/human-interface-guidelines/typography) · [WWDC20 10175 The details of UI typography](https://developer.apple.com/videos/play/wwdc2020/10175/) · [WWDC25 310 Build an AppKit app with the new design](https://developer.apple.com/videos/play/wwdc2025/310/) · [WWDC25 356 Get to know the new design system](https://developer.apple.com/videos/play/wwdc2025/356/) · [HIG Layout](https://developer.apple.com/design/human-interface-guidelines/layout) · [HIG Split views](https://developer.apple.com/design/human-interface-guidelines/split-views) · [HIG Menus](https://developer.apple.com/design/human-interface-guidelines/menus) · [Apple HIG 2004 (Aqua spacing)](http://cui.unige.ch/isi/cours/interfaces/presentations04/Documents/OSXHIGuidelines.pdf) · [Vercel Geist typography](https://vercel.com/geist/typography) · [Michael Tsai, One size does not fit all](https://mjtsai.com/blog/2025/09/05/one-size-does-not-fit-all/).
