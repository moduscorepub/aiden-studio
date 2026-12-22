# Recipes — copy-ready CSS in the house style

Use these house recipes with the shipping sheets (`lib/kit/styles`, `crates/app/styles`, `crates/reel/styles/reel.css`, `app/aiden/styles`). Native effect grammar and copy-ready gallery declarations live in `engine-fx.md` and `lib/window/examples/effects/effects.css`. Prefer CSS extensions over custom painters. Use tokens; a literal product color carries both themes as `light-dark(light, dark)`, a semantic hue is worn through its role tokens (`--accent-tint`, `--accent-border`, `--accent-ring`, `--accent-fill`, `--accent-ink`), never an ad-hoc alpha.

Treat these as Aiden recipes, not recovered Apple constants. In particular, the `glass()` kernel (tuned against device-measured iOS rest lenses and tone curves), chromatic fringes and press timings approximate a look; native Liquid Glass uses a distinct `glassBackground` pipeline whose private input values are not CSS-equivalent lengths. Read appearance §5 and touches §2/§6 for versioned evidence and limits.

Contents: Rim · Glass popover · Small adaptive glass · Shaped glass · Liquid glass bar · Contrast and cursors · Panel · Nav row · Selection row · Machine strings that truncate · Content-sized fields · Scroll-edge shadow · Chip / tier badge · Buttons · Segmented · Chip track · Field · Keycap · Sliding segmented plate · Diff line · Floating action bar · Toast · Skeleton shimmer · Empty-state ring · Arrival animations · Resize grip · Sidebar shapes

## Rim (edge catches light, solid surfaces only)
For *solid* raised surfaces (the panel, lifted cards); glass lights its own rim, so never put `-aiden-rim` on glass. One property, painted above the element's children in the band just inside the border edge, following border-radius and corner shape; the image is laid out over the border box, so a vertical gradient lights the top, the sides and the bottom. Not hit-testable; gradients only (no `url()`).
```css
.float{-aiden-rim:var(--rim)}                 /* -aiden-rim-width: hairline (1 device px) is the default */
/* theme.css: white .95 at the top → .30 by 140px → .55 at the bottom; dark .04 → .025 → .03 (+8…9 L over a dark face) */
--rim:linear-gradient(180deg,light-dark(rgb(255 255 255/95%),rgb(255 255 255/4%)),
  light-dark(rgb(255 255 255/30%),rgb(255 255 255/2.5%)) 140px,light-dark(rgb(255 255 255/55%),rgb(255 255 255/3%)));
```
A raised surface's rim is white all the way round (apple-craft §2): the dark line belongs outside, in the shadow ladder, and an ink line inside it makes a 2px border. No masked `::after` rims, no `inset 0 1px 0` highlights.

## Glass popover (menus, palette, dialogs, ghosts)

See `references/glass.md` for where glass goes, variant selection, dynamic rules, and banned patterns.
```css
.float{border-radius:12px;background:var(--pop-fill);backdrop-filter:var(--pop-filter);   /* transparent + glass(); no rim, the kernel lights its edge */
  box-shadow:var(--pop-shadow);-aiden-backdrop-sense:auto;
  transition:box-shadow .2s var(--ease);
  &:-aiden-backdrop-busy{box-shadow:var(--pop-shadow-busy)}         /* deeper over text and busy backdrops */
  &.arrive:not(.closing){animation:popIn .22s var(--out)}   /* exits must win over more specific arrivals */
  &.closing{/* kit's :root .closing: opacity → 0 + blur(2px) over --leave-pop while the material ramps down */}}
@keyframes popIn{from{backdrop-filter:glass(regular 0%);transform:scale(.97) translateY(-3px)}}  /* material forms at opacity 1 */
/* theme.css: the ladder — edge outside, contact, near, soft drop; no inset, the glass carries the light */
--pop-edge:light-dark(rgb(0 0 0/17%),rgb(0 0 0/60%));
--pop-shadow:0 0 0 .5px var(--pop-edge),0 1px 2px light-dark(rgb(0 0 0/1.5%),rgb(0 0 0/35%)),   /* light layers small: they share the edge's pixel row */
  0 3px 8px light-dark(rgb(0 0 0/2.5%),rgb(0 0 0/30%)),0 8px 21px -7px light-dark(rgb(0 0 0/9%),rgb(0 0 0/55%));   /* bottom −23%, gone by ~14pt */
```
Modals take the same steps one size up (`--modal-fill`/`--modal-filter`/`--modal-shadow`: `0 1px 3px` 1%, `0 4px 10px` 2%, `0 10px 24px -8px` at 11%; bottom −24%, gone by ~18pt); `-busy` twins multiply the alphas (contact included) by ~1.6 and the blur by 1.25. Static cards take `--card-shadow`, anything dragged or moving `--lift-shadow`. `glass()` follows the element's `color-scheme` and frosts more as it grows (64→160px short side doubles the frost), so menus and sheets need no separate recipe; Aiden's filters are `glass(regular, var(--glass-tint))`. Text-heavy small glass takes `glass(frosted)`; controls over media take `glass(clear)`. Never glass inside glass: bars pinned in a glass sheet frost with a plain `blur()` (`--ov-frost`) or a mask fade. No accent in the tint or the shadow; no colored bloom; no `0 0 0 1px var(--l2|--l3)` ring; no `opacity < 1` at rest. `bun tools/css/shadows.ts` (in `bun run lint`) flags spread < −⅓ blur, tinted or non-black shadows (except `--live`) and those rings; `/* shadow-lint: allow <why> */` documents an exception.

## Small adaptive glass (pills, chips over content)
```css
.pill{background:var(--pop-fill);backdrop-filter:var(--pop-filter);   /* small glass stays clear by size alone */
  -aiden-backdrop-sense:auto;color:var(--t1);
  &:-aiden-backdrop-dark{color-scheme:dark;color:white}               /* flips with the backdrop (the glass follows color-scheme); hysteresis built in */
  .ico{color:color-mix(in oklab,var(--backdrop-color),currentColor 75%)}}   /* vibrant-ish ink: a little of what's behind */
```
`:-aiden-backdrop-dark` (mean luminance < .40 on, > .50 off), `:-aiden-backdrop-busy` (std-dev > .12 on, < .08 off) and the inherited `--backdrop-color` are measured from what the backdrop-filter sees, 1–2 frames late, deterministic in `shot`, never on WebGPU. The sensing element becomes its own layer. Menus, sidebars and sheets don't flip; only small glass does. Vibrancy applies only to ink directly on glass; ink on a ≥50% opaque fill (or any gradient/image background) keeps its color.

## Shaped glass (a `-aiden-shape` union: pills that merge with bubbles)
`box-shadow` can't follow a union, so the parent of its layers casts it. The union shapes the glass itself: `glass()` lenses and lights along `-aiden-shape`, so the body needs no rim layer. The contact line is an outset stroke (crisp, unlike a blurred drop-shadow):
```css
.bar{filter:drop-shadow(0 1px 2px light-dark(rgb(0 0 0/8%),rgb(0 0 0/40%))) drop-shadow(0 6px 14px light-dark(rgb(0 0 0/12%),rgb(0 0 0/45%)))}
.bar .body{background:var(--pop-fill);backdrop-filter:var(--pop-filter)}   /* -aiden-shape: shape-union(...) */
.bar .edge{-aiden-shape-stroke:.5px outside;background:var(--pop-edge);pointer-events:none}  /* outside the union, necks included */
```
Icons on it are ink (`--t2`, `--t1` on hover); only the active item's ring wears a hue; the active label is a copy clipped to the moving fill (`motion::clip_frame`/`clip_glide`).

## Liquid glass bar (one hero per screen)
Hero glass is the same `glass()` material; what makes it a hero is shape and choreography:
```css
.glass.hero {
  backdrop-filter: glass(regular);                 /* lens band 0.6 × corner radius, bead at top/bottom */
  -aiden-shape: shape-union(...);                /* a joined bud/merge: the glass lenses along the union */
  transition: backdrop-filter .32s var(--out);     /* forms from glass(regular 0%) / none */
}
```
`engine-fx.md` gives the complete grammar, including living `color-field` and snapshot capture/removal. Keep separate content timing; ordinary box reveals can still use kit motion helpers.

Every glass surface needs a contrast variant. Kit routes Increase Contrast and supplies shared fallbacks; add product-specific treatment when overriding its materials. The apps do not honor Reduce Transparency: write no opaque variants. Fallback pattern:
```css
@media (prefers-contrast: more) {
  .glass { background: var(--bg-6); backdrop-filter: none; border: 1px solid var(--t2); }
}
```

## Contrast and cursors

- Use `--t3` for metadata; `--t3` is decorative only.
- White text/glyphs go on `--accent-fill`, `--ok-fill`, `--bad-fill`, `--live-fill` or `--ink-pen-fill`. Keep plain status tokens for text/tints.
- Use `color:var(--grad-ink)` on `background:var(--grad)`. Kit's gradient ink is dark `#05070b`; Aiden derives it per theme and uses a neutral `--tn-grad-face` with a gradient rim when no single ink is safe across the gradient. Preserve the terminal palette.
- Use the arrow for buttons, app navigation and file-open items, including anchor-shaped app actions; use the pointer for true URL links. Retain resize/text cursors where they describe the interaction.

## Panel
```css
#panel{position:fixed;top:var(--top);left:var(--side);right:8px;bottom:8px;border-radius:var(--r-panel);background:var(--bg-3);overflow:hidden;
  box-shadow:0 1px 2px rgb(0 0 0/4%),0 30px 80px -24px light-dark(rgb(0 0 0/16%),rgb(0 0 0/90%));-aiden-rim:var(--rim);transition:left .5s var(--out)}
```

## Nav row (and its active card)
```css
.nav-row{height:32px;display:flex;align-items:center;gap:10px;padding:0 8px 0 10px;border-radius:8px;color:var(--t2);font-size:14px;white-space:nowrap;transition:background-color .15s var(--ease),color .15s var(--ease),transform .3s var(--out)}
.nav-row:hover{background:var(--fill-2);color:var(--t1);transition:background-color 0s,color 0s,transform .3s var(--out)}   /* lands with the pointer, eases out behind it */
.nav-row:active{background:var(--fill-3)}                                                                                  /* a row tints on press, never dips */
.nav-row.on{background:var(--sel-bg);color:var(--t1);box-shadow:var(--sel-shadow)}   /* lifted card in both themes, never an accent-tinted row */
.nav-row .meta{margin-left:auto;font-size:var(--fs-meta);font-variant-numeric:tabular-nums;color:var(--t4)}
```

## Selection row (menus, listbox, completion, pickers, trees, graph rows)
One inset rounded neutral plate everywhere. Never an accent tint, never a leading bar (`inset 2px 0 0 var(--accent)`, an accent `::before` strip, an accent `border-left`), never an accent ring except the keyboard's `--row-focus`. Full-bleed rows (tables, grids, diff lines) keep their geometry and take the neutral fill.
```css
.row{height:var(--menu-row);margin:0 var(--menu-pad);border-radius:var(--row-r);
  &:hover{background:var(--fill-2)} &:active{background:var(--row-press)}
  &.cur{background:var(--fill-3)} :focus-within>&.cur{background:var(--row-cur)}   /* neutral: a step brighter while the list has focus */
  &.cur:focus-visible,&.kb{box-shadow:var(--row-focus)}}                               /* inset 0 0 0 1px accent 50% */
```
Menu separators are 11px; shortcuts are `Kbds::plain()` (`.kbds.plain`, one `--t3` glyph string). A content row that is chosen (a model, a theme, a branch) adds a check glyph, never an accent fill and never an accent bar: no content row carries the accent for being selected. Status tones go on the row's icon/dot/chip, not as a row tint or bar. `--row-cur`/`--fill-3`/`--row-press` are neutral gray steps in every theme (theme-geist `theme.css`, Aiden `themes.css`).

## Machine strings that truncate
```css
.path{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;-aiden-ellipsis-at:path}   /* src/…/view/app.rs: whole segments go, the leaf stays */
.cmd,.branch{white-space:nowrap;overflow:hidden;text-overflow:ellipsis;-aiden-ellipsis-at:middle}
```
Full value in `title`. Bidi lines and line-clamp's last line still cut at the end.

## Content-sized fields
```css
.composer textarea{field-sizing:content;min-height:40px;max-height:240px}   /* as tall as its lines at the real width */
.inline-name input{field-sizing:content;min-width:4ch}                     /* as wide as its text (+1px caret); empty = placeholder */
```
Kit: `TextArea::min_rows(n).max_rows(m)` grows via field-sizing; `TextArea::rows(n)` is fixed.

## Scroll-edge shadow
```css
.pane{timeline-scope:--body}
.pane .scroller{scroll-timeline-name:--body;scroll-timeline-axis:block}
.pane .bar{animation:edge linear both;animation-timeline:--body;animation-range:0 24px}
@keyframes edge{from{box-shadow:0 1px 0 transparent}to{box-shadow:0 1px 0 var(--l1),0 4px 12px -4px rgb(0 0 0/8%)}}
```
Set the timeline longhands after any `animation` shorthand (it doesn't reset them); no `view()` timelines, no `animationend`; `motion-at` doesn't seek them. For a list edge without a timeline: `Listbox::fade_edges()` / `.kit-scroll-fade` (18px mask).

## Chip / tier badge (tone via one color var)
```css
.tier-focus{--tc:var(--ink-pen)} .tier-review{--tc:var(--accent)} .tier-ezpz{--tc:var(--t2)}
.tb{height:18px;padding:0 6px;border-radius:999px;display:inline-flex;align-items:center;gap:5px;font:500 11px/1 var(--sans);
  color:var(--tc);background:rgb(from var(--tc) r g b/10%);box-shadow:inset 0 0 0 1px rgb(from var(--tc) r g b/22%)}
```

## Buttons (flat chips, tinted by role; one solid primary)
No capsules, rings, drop shadows, gradients or inner highlights on any text control. Kit: `.btn`, `.btn.tint`/`.on`, `.btn.bad`, `.btn.accent`, `.btn.accent.bad`, `.btn.quiet`.
```css
.btn{height:var(--ctl-h);padding:0 12px;border-radius:var(--ctl-r);color:var(--t1);background:var(--fill-2);box-shadow:none;
  &:hover{background:var(--fill-3)} &:active{background:var(--fill-4)}
  &.sm{height:var(--ctl-h-sm);border-radius:var(--ctl-r-sm)}
  &.tint,&.on{color:var(--accent-ink);background:var(--accent-tint)}            /* constructive: Stage, Apply, Add */
  &.bad{color:var(--bad-ink);background:var(--bad-tint)}                       /* destructive: Discard, Delete, Kill */
  &.accent{color:#fff;background:var(--accent-fill);
    &:hover{background:color-mix(in oklab,var(--accent-fill),light-dark(black,white) 12%)}}  /* one per view */
  &.accent.bad{background:var(--bad-fill)}}
html.tn-phone .btn{height:32px;border-radius:var(--ctl-r-touch);font-size:14px}               /* keep a ≥44px tap area with margin */
```

## Segmented (outlined group with dividers)
Kit `.seg.mode-seg` / `.pf-seg` already are this: app segmented controls inherit, never re-skin.
```css
.seg{display:flex;border-radius:var(--ctl-r);box-shadow:inset 0 0 0 1px var(--l2);background:none;overflow:hidden}
.seg.sm{border-radius:var(--ctl-r-sm)} html.tn-phone .seg{border-radius:var(--ctl-r-touch)}
.seg button{flex:1;padding:0 12px;color:var(--t3);background:none;border-radius:0;
  &+button{box-shadow:inset 1px 0 0 var(--l2)} &:hover{color:var(--t2)}
  &.on{color:var(--t1);background:var(--fill-2)}}                                                  /* flat plate: no radius inside, no shadow */
```

## Chip track (chips used as controls: filter, scope, page rows)
```css
.track{display:flex;gap:2px;padding:2px;border-radius:6px;background:var(--fill-2)}
.track>button{flex:1;padding:0 10px;border-radius:4px;color:var(--t2);background:none;
  &.on{color:var(--t1);background:var(--fill-3)}}
html.tn-phone .track{border-radius:8px} html.tn-phone .track>button{border-radius:6px}
```

## Field (a well)
Kit `.fld`, for standalone fields (forms, the phone file search). The search heading a palette, picker or list is a flat line instead: glyph, bare input, a hairline under the head.
```css
.fld{border-radius:var(--ctl-r);background:var(--bg-1);box-shadow:inset 0 0 0 1px var(--l1);
  &.sm{border-radius:var(--ctl-r-sm)}
  &:focus-within{box-shadow:inset 0 0 0 1px var(--accent-ring)}}               /* no halo */
html.tn-phone .fld{border-radius:var(--ctl-r-touch)}
```

## Keycap (flat)
```css
.kbd{display:inline-flex;align-items:center;justify-content:center;min-width:18px;height:18px;padding:0 5px;border-radius:4px;font:500 var(--fs-cap)/1 var(--sans);color:var(--t2);background:var(--fill-2);box-shadow:none}
```
Inside buttons the keys are no caps (a box in a box): bare glyphs set tight in the button's own ink, `.btn .kbds{gap:1px;margin-left:4px} .btn .kbd{min-width:0;height:auto;padding:0;background:none;box-shadow:none;font:500 12px/1 var(--sans);color:inherit;opacity:.7}`; the tooltip still draws them as caps (16px). Menus and dense rows take no caps at all: `Kbds::plain()` renders one `--t3` glyph string (`⇧⌘C`). Surface buttons (`.sf-button`) do the same.

## Sliding segmented plate (optional motion)
```css
.seg{position:relative}
.seg button{position:relative;z-index:1}
.seg .mthumb{position:absolute;top:0;bottom:0;left:0;border-radius:0;background:var(--fill-2);box-shadow:none;transition:transform 500ms spring(500ms,.15)}   /* the flat plate slides; never raised */
```

Hand-built `.pf-seg` groups get the same `.mode-seg` plate from `aiden_kit::slide_thumb(ui, seg)`.

## Diff line
```css
.dl{display:flex;white-space:pre;font:12px/20px var(--mono)}
.dl .gut{width:44px;flex:none;text-align:right;padding-right:12px;color:var(--t4);font-size:11px;user-select:none}
.dl.add{background:var(--ok-tint)} .dl.add .gut{box-shadow:inset 2px 0 0 var(--ok-ring)}
.dl.del{background:var(--bad-tint)} .dl.del .gut{box-shadow:inset 2px 0 0 var(--bad-ring)}
```
Empty side of a split pair: diagonal hatch `repeating-linear-gradient(135deg,var(--l1) 0 1px,transparent 1px 7px)`.

## Floating action bar (bottom of a surface)
```css
.foot{position:absolute;left:0;right:0;bottom:0;padding:26px 16px 14px;background:linear-gradient(180deg,transparent,var(--bg-6) 42%);z-index:3}
.bar{display:flex;align-items:center;gap:8px;height:46px;padding:0 7px 0 14px;border-radius:14px;background:var(--pop-fill);
  backdrop-filter:var(--pop-filter);box-shadow:var(--pop-shadow);animation:barIn .5s var(--out)}
@keyframes barIn{from{backdrop-filter:glass(regular 0%);transform:translateY(12px)}}   /* materialize, don't fade glass */
```

## Toast
Kit `aiden_kit::toast(ui, text, sub)`: bottom-center, 40px, radius 12, glass, check icon `--ok`, `--t3` sub-line, fades after 2.2s. Errors: same shell, `--bad` warn icon, `--bad-ink` title, stay ~5s; no colored ring. Toasts rise 12px above an open `[aria-modal=true]` sheet (hosts may set `--toast-bottom`) and leave through `motion::leave`. In a window ≤600px wide (a phone) the title stands over the sub-line, both wrapping, the sub-line in the body face (`--t2`).

## Skeleton shimmer
```css
.sk{height:10px;border-radius:5px;background:linear-gradient(90deg,var(--l1) 0,var(--l2) 40%,var(--l1) 80%);background-size:300% 100%;animation:sk 1.6s var(--ease) infinite}
@keyframes sk{from{background-position:100% 0}to{background-position:-100% 0}}
```

## Empty-state glyph
```css
.ring{display:grid;place-items:center;width:32px;height:32px;color:var(--t3)}   /* a bare glyph: no ring, no pulse, no glow */
```

## Arrival animations
```css
@keyframes rise{from{opacity:0;transform:translateY(6px)}to{opacity:1;transform:none}}
.item{animation:rise .2s var(--out) both;animation-delay:calc(var(--i) * 30ms)}
@keyframes segIn{from{opacity:0;transform:translateX(-4px)}}      /* breadcrumbs */
@keyframes inspIn{from{opacity:0;transform:translateX(14px)}}     /* docked sheets */
```
Exits are kit's: transients close through `motion::leave` with `--leave-pop` 120ms / `--leave-modal` 140ms / `--leave-sheet` 180ms and the shared `:root .closing` (opacity → 0, `blur(2px)`, material ramping down). Symbol/label swaps use `motion::replace` (old out 90ms, new in snappy, never both); moving panes `motion::glide`; meters and fills a clip-path reveal on a spring, never `width`. Arrivals on selectors more specific than `.closing` need `:not(.closing)`. Reduce Motion is engine-level (travel dropped, fades capped at 150ms); no per-sheet overrides.

## Resize grip (sheets, drawers)
A 7px invisible hit strip on the edge; on hover/drag a 1px `var(--accent-ring)` line; `set_pointer_capture` on press; persist the size on release; double-click resets.
```css
.grip{position:absolute;top:0;bottom:0;left:-3px;width:7px;cursor:col-resize}
.grip:hover,.grip.dragging{background:linear-gradient(90deg,transparent 3px,var(--accent-ring) 3px 4px,transparent 4px)}
```

## Sidebar shapes
Which shape when: SKILL.md §1 Sidebar shapes. All ship in kit; the snippets are the load-bearing rules.

### Docked tree (`Tree`, `TreePane`, `kit/styles/tree.css`)
```rust
// html.side-docked drops #sidebar and sets --side to the 8px gutter; the pane goes first in #panel.
let root = ui.root();
ui.add_class(root, "side-docked");
let tree = Tree::default().label("Repository").selected("changes")
	.items(vec![
		TreeItem::new("changes", "Changes").icon(Icon::Diff).badge("3"),
		TreeItem::section("branches", "Branches").meta("2").spaced().children(vec![
			TreeItem::new("main", "main").icon(Icon::Check).meta("↑0 ↓0").current(true),
		]),
		TreeItem::section("remotes", "Remotes"), // empty: dims, chevron shut
	])
	.on_select(|app: &mut App, id| app.show(id))
	.on_activate(|app: &mut App, id| app.checkout(id))
	.on_toggle(|app: &mut App, id, open| app.remember_open(id, open));
let pane = Component::mount(TreePane::default().placeholder("Filter").tree(tree), ui, panel);
// later, on state change: pane.tree.set_items(ui, &items) — reconciles by id, keeps folds + selection.
```
```css
.tree-row{height:24px;gap:7px;padding:0 10px 0 calc(10px + var(--d) * 14px);font-size:var(--fs-meta);color:var(--t2)}
.tree-row.on{background:var(--fill-3);border-radius:var(--row-r);color:var(--t1)}  /* the selection plate; --row-cur while the tree has focus */
.tree-kids{display:grid;grid-template-rows:1fr;transition:grid-template-rows .3s var(--out)}      /* fold */
.tree-node.shut>.tree-kids{grid-template-rows:0fr}
.tree-kids>div::before{content:"";position:absolute;top:0;bottom:0;left:calc(15px + var(--d) * 14px);width:1px;background:var(--l2)} /* guide at the parent's chevron */
.tree-pane{width:232px;background:var(--bg-2);box-shadow:inset -1px 0 0 var(--l2)}
```
Virtualized: `flatten(&items, &|i| open.contains(&i.id))`, pool `div`s absolutely positioned at `i * TREE_ROW`, `row.sync(ui, node)` paints content, `--d`, `.shut` and the guides as per-row background lines.

### Floating card (`html.side-float`, `app/styles/side.css`)
Root class only; the sidebar's markup stays the list's (`.side-filter`, `NavGroup`/`NavRow`, `.side-foot`).
```css
html.side-float{--side:252px}  html.side-float.side-collapsed{--side:0px}
html.side-float #sidebar{left:8px;bottom:8px;width:236px;padding:8px 8px 12px;gap:6px;border-radius:var(--r-panel);background:var(--bg-3);
  box-shadow:0 1px 2px rgb(0 0 0/4%),0 30px 80px -24px light-dark(rgb(0 0 0/16%),rgb(0 0 0/90%));-aiden-rim:var(--rim)}
html.side-float #sidebar .nav-row.on{background:var(--fill-3);box-shadow:none}             /* gray selection */
html.side-float .nav-head .chev{order:-1;margin-left:-2px;opacity:1;color:var(--t4)}     /* carets first, always */
```
Empty kinds fold into one row (any sidebar): `<button class="nav-fold" title="Remotes, stashes, …"><i:chev/><span class="lbl">Remotes, stashes, worktrees…</span><span class="n">0</span></button>` — 26px, 12px `--t4`, caret turned −90°, tabular count right.
