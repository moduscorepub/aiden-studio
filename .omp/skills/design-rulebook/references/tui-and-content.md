# TUI, CLI & Rendered Content Craft (`omp`, `pi`, Diffs, Trees)

## 1. Two-Tier Tool Renderer Taxonomy

- **Rich multi-line body tools** (`bash`, `edit`, `write`, `ask`, `todo`, `task`, `github`, `inspect_image`): full-width framed block with muted border (`#454b58` dark / `#d0d7de` light — never raw SGR `DIM` or stark `#fff`).
- **Lightweight search/read/mutation tools** (`grep`, `find`, `ls`, `read`, `ast-grep`, `retain`, `recall`, `delete`, `move`, `job`): **zero border, zero box, zero background** — clean inline one-liner + clean/bulleted list. Never wrap these in cards ("everything yolo card is boring").
- **Session dividers** (`compact`, `handoff`, `shake`, `context-reset`): compact centered horizontal rule (`──── <icon> label ────`), never a card.
- **Zero-match / empty tools:** Render header-only with a muted/gray icon (`CircleStop`) and **no chevron or empty second line**. Never emit empty body containers when content lines == 0.
- **Collapsed tool summary:** Maximum 1 line showing the highest-signal items inline; suppress `+1` collapse stubs (render the 1 item directly).
- **In-place lifecycle (`mergeCallAndResult = true`):** `renderCall` and `renderResult` must share one persistent structure so blocks never teleport into a card mid-stream or duplicate headers on completion. Displace repeated `poll` calls in place instead of spamming scrollback.

## 2. TUI Color, Dimming & Contrast

- **No green success background fills:** Never paint `toolSuccessBg` green boxes or green outlines on completed `bash`, `todo`, or `lsp` cards. Completed cards take neutral background + muted border; `accent` only while actively running; semantic red tint strictly for errors. (Exception: user chat prompts keep `userMessageBg`.)
- **Hue-preserving dimming:** Dim colored/syntax text by scaling truecolor luminance/alpha — never by overwriting its hue with monochrome gray. Never emit bare `\x1b[39m`/`\x1b[0m` inside an outer dim/inverse span without re-opening outer SGR attributes.
- **Preserve background SGR across truncation & wraps:** `truncateToWidth` must preserve container background when emitting `…`; CLI/TUI line wrappers must re-emit active ANSI color codes on every wrapped line.
- **Rich semantic foregrounds in content:** Keep `tui.colorfulMarkdown: true` and colorized icons/tags in `@` pickers and atom chips — avoid flat all-gray pickers/headings while keeping body prose clean default foreground.
- **Never apply `codeBlock` dimming to ASCII/Mermaid diagrams.** Render Mermaid/ASCII boxes at full body foreground (`white labels, muted borders, accent arrowheads`).
- **OKLCH session/accent derivation:** Balance warm/orange gamut cusps when hashing session accent colors so dark themes don't collapse to orange/mustard.

## 3. Icons, Glyphs, Spinners & Typography

- **Resolve every glyph through the theme table (`nerd` → `unicode` → `ascii`):** Never guess Nerd Font codepoints from memory (look up via `findnerd` and store `\uXXXX`), never hardcode raw Unicode arrows/emojis in TUI chrome, and never pair Nerd Font + Unicode glyphs for opposite binary states (mismatched cell widths).
- **Contextual per-tool icons — kill `✓` and `•` spam:** Assign distinct semantic icons per tool/command/mention. On grouped `Read` trees, omit success checkmarks completely — show `✗` on error only. (Exceptions kept: `` on `read`, `•` white/accent on `task` progress, `\ue70f` Windows logo for Context Window.)
- **Spinners & shimmers:** Default request/stall spinner to `orbit` (or light middle-centered braille — never dense full-cell braille fallback). Reserve text shimmer strictly for active status/task/job labels; never animate box borders on `bash`/`eval`, and always tear down shimmers on async completion or when out of live viewport.
- **Placeholder & keycap spacing:** Render composer placeholder hints dim+italic with 1-cell cursor padding (never sitting under the cursor cell). Put a space between adjacent Nerd Font keycap icons (`󰘶 󰌒`).
- **Italics exception:** Use `dim + italic` for interactive TUI thinking/placeholders, **never** inside SnapCompact OCR bitmap renders (where italics hurt legibility).

## 4. Structured Content: JSON, Grep, Diffs & Trees

- **Never dump raw JSON:** Use `renderJsonTreeLines` in `A+color` mode (no blanket `📄` node icons, `[N]`/`{N}` count badges on containers, values colored by type, auto-fold arrays >10 items into recursive chunks). Render JSON Schemas as syntax-highlighted TS types.
- **Unified per-file grep/search blocks:** One scrollable block per file with internal gutter `…` gaps (drop `…` between adjacent lines); no noisy full-row match highlights.
- **Shared diff emphasis & clean gutters:** Honor Inline/Split preference; restrict word-diff emphasis to genuinely related lines (never indentation); strip redundant `+`/space padding from compact line previews (`1:a1`).
- **Tree hygiene:** Use real tree primitives (`renderTreeList`), sanitize `\n` → ` ↵ ` inside tree labels, never repeat `├─` on wrapped continuation lines, pack `todo_write` phases with zero blank lines between phases, cap remaining todo stages at 4, and render notes cleanly at the bottom rather than interrupting the tree.
- **Thoughts & run continuity:** Absorb leading thoughts and mid-run notices into their following tool group rather than interleaving `thought → action → thought → action`.
- **Inline atoms:** Render pasted image/attachment tokens as concise colored `<icon> #N` atoms (no `attachment://1` leaks, no resolution clutter, no regex-colorizing raw user text).

## 5. Layout, Overlays, Alignment & Ergonomics

- **Hug content & lock heights:** Pre-compute stable panel heights for multi-question `ask` and tabbed `/settings` (clamped to ~70% TUI, updating only on resize) so switching tabs/questions never jumps. Pin tab/footer bars to the bottom edge. Crop `snapcompact` to used text rows.
- **Aligned columns & locked splitters:** Never join variable-width tabular columns with `·`; compute column widths across visible rows, reserve fixed leading icon columns, right-align variable metadata/icons, lock splitters across tabs, and align `/perf` bar tracks to a shared scale.
- **Clean scrollback & breathing room:** Mark transient full-height overlays (`ask`, reports, settings) as `coveringChrome`/alt-buffer so closing them never leaves blank scrollback bands. Keep viewport slack strictly *below* the editor. Keep `Working…` directly above the editor, and a 1-line airgap above the idle status bar.
- **Zero-friction keyboard ergonomics:** `Enter` == `Space` in `ask` (radio picks & advances; multi toggles in place); `←`/`→` for buttons & pagination; global type-to-search; files ranked first in `@`; filter model roles by actual capability (no image/web models in text roles); never reset list cursor on item toggle; safe `Esc` back-out; keep `ModelPicker` opening instant; collapse farthest tab labels to icons on narrow widths so tabs stay 1 row.
- **Preset fidelity:** Keep classic `pi` status/composer as a sharp filled box (never rounded borders); keep `claudecode`/`band` borderless without powerline arrows or segment fills.
- **CLI polish:** Style CLI help into brand-colored sections (never monochrome plain walls), flush/silence background loggers inside fullscreen TUIs, and avoid grotesque multi-char ASCII borders like `(──────────────────)`.
