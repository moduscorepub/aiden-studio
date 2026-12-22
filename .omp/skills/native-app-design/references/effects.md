# Signature effects — Apple's named animations and what each needs from our engine

Look an effect up here before building one of Apple's signature motions: a popup budding from glass, blur-replace, glass merging, glows, text resolving, symbol effects. Each entry gives Apple's name, its exact look, and whether CSS + kit can build it **today** or it needs an **engine primitive** (P1–P9, §3). Timings marked [measured] were stepped frame by frame from Apple's renderers on macOS 27. Ways to make motion feel right (springs, asymmetry, restraint) are in `touches.md`.

Use `framework-catalog.md` for the version-scoped API/private-mechanism inventory and platform restrictions. Treat this guide's frame-stepped measurements as observations of the sampled renderer/context, not universal timings; community implementations and proposed engine primitives are adaptations, not recovered Apple internals.

Contents: 1 Where the lists live · 2 Catalogue · 3 Engine primitives · 4 The four macOS 26 effects, as plans

## 1. Where the lists live

- **Apple's catalogue is SwiftUI's API surface.** Most signature motions are named, parameterized effects: [`Transition`](https://developer.apple.com/documentation/swiftui/transition) (`.blurReplace`, `.push`, …), [`contentTransition`](https://developer.apple.com/documentation/swiftui/contenttransition) (`.numericText`, `.interpolate`), [SF Symbols effects](https://developer.apple.com/documentation/symbols) (bounce, pulse, variableColor, replace, wiggle, breathe, rotate, drawOn/Off), [Liquid Glass](https://developer.apple.com/documentation/swiftui/glasseffectcontainer) (`GlassEffectContainer`, `glassEffectID`, `glassEffectTransition(.matchedGeometry | .materialize)`), and shaders ([`layerEffect`](https://developer.apple.com/documentation/swiftui/view/layereffect(_:maxsampleoffset:isenabled:)), [`TextRenderer`](https://developer.apple.com/documentation/swiftui/textrenderer), `MeshGradient`). Apple's [Creating visual effects with SwiftUI](https://developer.apple.com/documentation/swiftui/creating-visual-effects-with-swiftui) sample ships the ripple and the text-appear code.
- **System-only (no API):** the Apple Intelligence glow, the Siri orb, Dock genie and scale, Mission Control, notification banners.
- **Community catalogues with source:** [Pow](https://github.com/EmergeTools/Pow) (18 transitions and 13 change effects, pure math on progress), [Inferno](https://github.com/twostraws/Inferno) (Metal transitions and generators), [Vortex](https://github.com/twostraws/Vortex) (particles), [LiquidGlassKit](https://github.com/DnV1eX/LiquidGlassKit) (glass merge by smooth-min, lens thumbs, squash and stretch), [Aurora](https://github.com/tornikegomareli/Aurora) (the most faithful Intelligence glow), [kube.io Liquid Glass](https://kube.io/blog/liquid-glass-css-svg) (SDF → Snell → displacement map; Aiden's `glass()` lens is computed in its kernel instead), [motion-primitives](https://github.com/ibelick/motion-primitives) / [Torph](https://github.com/lochie/torph) / [NumberFlow](https://github.com/barvian/number-flow) (text).

## 2. Catalogue

### Transitions

- **Blur-replace** (`.blurReplace(.downUp | .upUp)`): in from opacity 0, scale .90 and blur ~6.5px; out to scale .90 (`downUp`) or ~1.10 (`upUp`). All three ride one curve, and the blur radius is fixed regardless of size [measured]. **Today:** two stacked layers with `opacity`, `transform` and `filter: blur()` (touches §8).
- **Push** (`.push(from:)`): moves in one full size from an edge while fading, and leaves toward the opposite edge. Use it for sequential steps (next file, next card). **Today.**
- **Pop** (`.opacity.combined(with: .scale)`): Apple's bare `.scale` starts at 1e-5. Ours starts at .9–.97 (touches §6). **Today.**
- **Matched geometry / zoom** (`matchedGeometryEffect`; on supported non-Mac platforms, `matchedTransitionSource` + `.navigationTransition(.zoom)`): shared geometry supports source-linked motion; native macOS declares matched geometry/source registration but marks the `.zoom` navigation transition unavailable. The source/destination cross-fade is a choreography choice, not implied by source registration alone. **Today:** `flip_spring` / `reveal_spring`. Under a non-uniform scale, correct the radii per axis (`r/sx`, `r/sy`) and counter-scale the children; `reveal_spring`'s `clip-path` avoids both.
- **Presentations out of controls** (iOS/macOS 26 menus, popovers and sheets): start at the control's rect and radius and pop open. **Today:** `reveal_spring` from the control's rect. The *glass bridge* between the control and the surface needs **P1**.

### Content transitions & symbol effects

All of these work **today** with stacked SVG icons, `@keyframes`, spring frames and `stroke-dashoffset` (our icons are stroked SVG), unless noted otherwise.

- **Numeric text** (`.numericText(value:)`): only changed digits roll, in the direction of the change, sliding out with a slight shrink and blur. **Today:** per-digit DOM columns with a `mask-image` edge fade (touches §8). **P4** makes it cheap at scale.
- **Interpolate** (`.interpolate`): the same string morphs weight, color and size. **Today:** `font-weight`, `color` and `font-size` all interpolate.
- **Replace** (`.replace` / magic) [measured], 0.47s in two near-sequential halves: the old glyph shrinks to ~.66 (`downUp`) or grows to ~1.19 (`upUp`) while fading out by .27s; the new one grows .55 → .85 at .33s → 1 at .40s. `offUp` shows only the new half (.23s). Magic keeps the shared enclosure and draws only the changed part on or off.
- **Appear / Disappear:** appear .23s (scale .84 → 1 with a fade); disappear .17s (→ .83).
- **Bounce:** .67s, peak 1.28 at .20s, undershoot .93 at .40s, rest by .6s. `.down` dips to .76, then overshoots 1.11.
- **Wiggle:** .93s damped, peaks at .13/.33/.53/.67s, ±3.3pt (≈5% of the glyph) or ±8°.
- **Pulse** 2.0s (opacity 1 → .30 → 1, cosine); **breathe** 3.0s (scale 1 → 1.2); **rotate** 1.97s per turn (a ~.4s ramp up, then a long ease-out); **variable color** 2.0s iterative / 2.33s cumulative, with inactive layers at ~.3.
- **Draw on/off:** .6–1.3s, a dash along each path from its guide points. Our icons are single-layer, so "by layer" needs multi-path icons.

### Glass

- **Materialize** (`glassEffectTransition(.materialize)`): the lensing and blur ramp in instead of the surface fading. **Today:** ramp `backdrop-filter: glass(regular 0%)` (or `none`) → `glass()`; face, lens and light form together.
- **Merge, bud, absorb** (`GlassEffectContainer(spacing:)` + `glassEffectID` + `.matchedGeometry`): nearby glass shapes blend into one. A new shape within `spacing` grows out of its neighbour, and a removed one is re-absorbed. This is the Siri answer card, the suggestion chips sucked into the bar, and menus popping out of buttons. **Today:** P1 (smooth-union SDF) plus `glass()` refracting through the union; the workplane droplet is glass while it grows and solid once settled.
- **Union at rest** (`glassEffectUnion`): several items render as one capsule. **Needs P1** (hard union, `k = 0`).
- **Interactive** (`Glass.interactive()`): scale, bounce and a shimmer, with light starting from the press point. **Today:** spring scale plus a radial highlight at `--px/--py` (touches §3). The ripple variant **needs P6**.
- **Lens on a moving thumb:** **today**, at any size: slider and switch thumbs lift into `glass(clear)` while held.
- **Scroll edge effect** (soft/hard): a progressive blur plus a fade under floating bars. **Today (approximate):** a few stacked `backdrop-filter: blur()` bands with `mask-image` gradients. A true variable blur **needs P7**.
- **Background extension** (`backgroundExtensionEffect`): content mirrored and blurred under a floating sidebar. **Needs P5** (mirror-sample). Low priority.

### Shaders & color fields

- **Ripple** (WWDC24 sample): with `d = |p − o|` and `t′ = max(0, t − d/speed)`, `r = A·sin(f·t′)·e^(−decay·t′)`; sample at `p + r·normalize(p − o)` and brighten `rgb += .3·r/A`. A 12, f 15, decay 8, speed 1200pt/s, 3s, paired with a .95 snappy press and a bouncy release. **Needs P6.**
- **Intelligence edge glow** (system; [rebuild](https://github.com/jacobamobin/AppleIntelligenceGlowEffect)): 4 stacked rings 6/9/11/15px wide, blurred 0/4/12/15px, with 6 stops (`#BC82F3 #F5B9EA #8D9FFF #FF6778 #FFBA71 #C686FF`) whose positions are re-randomized every .5s and eased over 1s. **Needs P3b** (a ring whose gradient runs along the perimeter, with a phase). **Today (approximate):** masked rings carrying wide linear gradients that slide `background-position`.
- **Color field inside glass** ([Aurora](https://github.com/tornikegomareli/Aurora/blob/main/Sources/Aurora/AuroraGlow.metal)): about 11 color anchors on Lissajous paths `0.5 + .42·(sin(t·fx + φx), cos(t·fy + φy))` with f .17–.43, mixed in by `smoothstep` over a reach of `.55·max(w,h)`, fbm noise for flicker, and a burst on trigger: `1 + boost·e^(−t·decay)·cos(2π·1.3t)`. **Needs P3**, masked by the glass SDF (**P1**). **Today (approximate):** an oversized blurred gradient sliding `background-position` (touches §7), or a kit `Painter` drawing a few moving radial-gradient prims.
- **Mesh gradient** (`MeshGradient`): a grid of colored vertices; animate it by moving the points (WWDC24 moves the center of a 3×3). **Needs P3** (vertex-colored mesh variant).
- **Siri orb** ([Orb](https://github.com/metasidd/Orb)): additive (`plusLighter`) layers of rotating soft crescents, glows and particles clipped to a circle. **Needs P7** (additive blend) and **P8**.

### Text

- **Text resolve** (WWDC24 `TextRenderer` "appear"): 0.9s total, 0.4s per glyph, staggered by `max(remaining/(n+1), (total − elem)/n)`. Each glyph runs `opacity = easeIn(1.4p)`, `blur = lineHeight/16 · easeIn(1 − p)`, and y on `snappy(d .35, extraBounce .4)` from −descent → 0, with subpixel quantization off. Non-emphasized runs simply fade over .2s. **Today:** per line (a layer with blur) or per word/glyph as spans. Per glyph at scale **needs P4**.
- **Text morph** ([Torph](https://github.com/lochie/torph)): an LCS diff of old vs new text; shared characters FLIP to their new spots, new ones scale .95 → 1 with a fade, removed ones fade out. 400ms expo-out (`cubic-bezier(.19,1,.22,1)`) or a spring (k 280, c 18, m .3). **Today:** spans + `flip`. **P4** at scale.
- **Odometer** ([NumberFlow](https://github.com/barvian/number-flow)): each digit is a 0–9 column offset by the shortest wrap-around; transform 900ms on a spring, opacity 450ms; edge masks .25em; the container width is FLIPped with counter-scaled content. **Today.**
- **Shimmer:** `background-clip: text` with a sliding band (touches §9). **Today.**

### Physics & change effects (Pow)

- **Jump** (ζ 1/3, k 100), **glow** (ζ .75, k 15), **spin** (ζ .5, k 7): **today** with `Spring` / `spring_frames_from`.
- **Shake / wiggle via a second-order follow filter** (f 3, ζ .85, r −.2): **kit addition** (a small filter beside `fling.rs`), no engine work.
- **Squash and stretch from acceleration** (`scale(1+s, 1−s)`, |s| ≤ .15 on desktop): **kit addition.**
- **Poof** (`NSAnimationEffect.poof`, dragging off the Dock): **needs P5 + P8**, or a sprite sheet stepped with `steps()`.
- **Genie** (Dock minimize): **needs P5** plus a mesh-warp filter.
- **Confetti / sparks** (Vortex): **needs P8**. Allowed at most once per app (touches §5).
- **Dot-ring spinner** (Siri thinking): **today**, as N tinted dots with one `steps()` rotation (touches §9) or staggered opacity like variable color.

## 3. Engine primitives

What the effects above need, in priority order. The integration points come from the renderer itself: shapes are analytic SDFs in one instanced uber-shader (`lib/gfx/src/shaders/prim.wgsl`), whole-layer effects are `fmode` passes (`lib/gfx/src/shaders/filter.wgsl`), and the vocabulary is `gfx::Filter` / prim `kind` (`lib/gfx/src/scene.rs`, `gpu_types.rs`). There is no per-element custom WGSL. A kit `Painter` (`Document::set_painter`, `PaintCx { scene, now, request_frame }`, `lib/ui/src/paint/mod.rs`) can already draw time-based content made of existing prims, which covers many stopgaps.

- **P1 — Smooth-union SDF shapes.** A new prim `kind` that folds N rounded rects (≥ 8, each with rect, radii and optional squircle exponent) with quadratic smooth-min, `h = clamp(.5 + .5(b − a)/k, 0, 1); d = mix(b, a, h) − k·h(1 − h)`, reusing `rrect_sd` (`common.wgsl`). The shapes join while the gap `g < k/2`, with the bulge peaking at `k/4`: a bud dragged away thins and snaps off by itself, and animating `k → 0` forces an early pinch. Driven by kit springs (spawn the child as an `h/2` circle inside the parent's edge, spring it to its target rect, keep `k ≈` the container's spacing). Plain smooth-union inflates shapes where they overlap; Apple's glass doesn't, so blend so the overlap doesn't swell. Integration: `gpu_types.rs` `kind` + `shade_*` in `fs_prim` + `Scene`/`Cmd` + `plan.rs` emission. **Unlocks:** budding, absorption, presentations out of controls, glass unions, Dynamic-Island-style morphs.
- **P2 — Liquid glass (landed as `glass()`).** One GPU kernel (`lib/gfx/src/glass.rs`, `shaders/glass.wgsl`) draws the face, the lens and the light from the element's shape (rect or P1 union), so morphing glass refracts at any size with no displacement map. **Unlocks:** lens on swelling thumbs (held slider/switch thumbs lift into `glass(clear)`) and on budding surfaces.
- **P3 — Color field.** A procedural fill prim with a time uniform: (a) moving anchors with smoothstep falloff (Aurora), (b) a vertex-colored mesh (MeshGradient), and (P3b) a ring painted by perimeter arc length + phase, reusing `border_perimeter` (`prim.wgsl`). Anchors go through the data buffer (`push_data` in `plan.rs`); masked by P1. **Unlocks:** the Intelligence glow, living color inside hero glass, edge glows, mesh backgrounds.
- **P4 — Per-glyph attributes.** Add alpha, dy, scale (and optionally a per-glyph blur level) to `GlyphInstance` + `Prim`, honored in the glyph cases of `fs_prim`, with a `Ui` API to animate a text node's glyphs; bake in `paint/text.rs`. **Unlocks:** text resolve, text morph, numeric roll without one DOM node per glyph.
- **P5 — Subtree snapshot.** Render a node's subtree to an `ImageId` (`Renderer::render_to_texture` exists; only whole-viewport capture is exposed today via `ui/src/effect.rs`), keep it after the node is removed, and composite it through a small library of transition filters (the `Effect::Filter` two-layer composite, which Aiden's power-off uses, is the template). **Unlocks:** poof, genie, Inferno-style transitions, exit snapshots for morphs, background extension.
- **P6 — Ripple filter.** `Filter::Ripple { center, t, amplitude, frequency, decay, speed }` as an `fmode` beside `DISPLACE` (which already carries the parent ↔ local matrices), with `filter_margin = amplitude`. **Unlocks:** press ripples on glass, Apple's ripple sample.
- **P7 — Filter and blend gaps.** An alpha color-matrix (the goo threshold `α′ = 18α − 7` over a group blur animated 0 → 12 → 0, the fallback merge for arbitrary content); paint `hue-rotate`/`contrast` through the existing `MATRIX` path (they parse but are dropped in `paint/convert.rs`); map `mix-blend-mode: plus-lighter` onto the existing `BlendMode::Plus`; a mask-driven variable blur. **Unlocks:** goo merges of images and glyphs, additive glows and orbs, true scroll-edge blur.
- **P8 — Particles.** The prim pipeline is already instanced, so this is a kit emitter (a `Painter` drawing N prims per frame: life, velocity, gravity, color over life, seeded RNG for deterministic goldens), plus additive blend from P7. **Unlocks:** poof dust, sparks, confetti, orb particles.
- **P9 — Kit physics.** A second-order follow filter (shake, wiggle, trailing highlights), acceleration-driven squash, FLIP radius correction (`r/sx`, `r/sy`) and counter-scaled children, and `spring_animate` callbacks at the perceptual duration as well as at settle. No engine work.

## 4. The four macOS 26 effects, as plans

- **Popup budding out of a bar:** P1 shape + kit springs (+ P2 for refraction). Content arrives on its own clock with blur-replace (today). Until P1 exists: `xp::droplet` from a ~16px rect on the parent's edge, with the content resolving in.
- **Content blur-and-swap:** today (blur-replace). P4 only for per-glyph versions.
- **Submit choreography:** chips absorbed into the bar (`flip` toward the bar + P1 neck), mic → dot ring (today), answer card budding (P1), answer text resolving (today per line, P4 per glyph). The order and timings are in touches §1 and §5.
- **Color field inside glass:** P3 masked by P1 under the glass rim. Today's stand-in is the sliding blurred gradient wash plus a radial flare from the control (touches §7).

Sources: [SwiftUI Transition](https://developer.apple.com/documentation/swiftui/transition) · [BlurReplaceTransition](https://developer.apple.com/documentation/swiftui/blurreplacetransition) · [Symbols framework](https://developer.apple.com/documentation/symbols) · [GlassEffectContainer](https://developer.apple.com/documentation/swiftui/glasseffectcontainer) · [GlassEffectTransition](https://developer.apple.com/documentation/swiftui/glasseffecttransition) · [WWDC24 10151 Create custom visual effects](https://developer.apple.com/videos/play/wwdc2024/10151/) · [WWDC25 323](https://developer.apple.com/videos/play/wwdc2025/323/) · [Inigo Quilez, smooth minimum](https://iquilezles.org/articles/smin) · [CSS-Tricks, gooey effect](https://css-tricks.com/gooey-effect/) · the community repos linked in §1.
