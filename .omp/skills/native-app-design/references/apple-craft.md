# How Apple makes it look expensive

Why a Aiden surface can have every part an Apple surface has — glass, a pill, round buttons, a blur — and still look cheap beside it, and what to do about it. This file explains the mechanisms and maps each one to our engine. The evidence behind it lives in `apple-evidence.md` (cited as **E§n**), `apple-probe.md` (**P§n**, the light/dark glass inputs of macOS 27.2.1 at 2×, every surface and an 11-size sweep), `framework-catalog.md` (**FC**), `appearance.md` and `layout-type.md`.

Tags: **[Apple]** HIG or WWDC wording (session numbers: 219 *Meet Liquid Glass*, 356 *Get to know the new design system*, 310 *Build an AppKit app with the new design*, 323 *Build a SwiftUI app with the new design*, 284 *Build a UIKit app with the new design*, 337 *What's new in SF Symbols 7*, 361 *Create icons with Icon Composer*, 10156 *Explore SwiftUI animation*, 110340 *Design an effective chart*, 110342 *Design app experiences with charts*). **[Runtime]** read from macOS 27 at runtime. **[Private]** private inputs or binary defaults: they show how Apple builds it, not values to copy. **[Measured]** pixel measurement of a macOS 26 Spotlight screenshot at 2× (pt = px/2, luminance L = Rec. 709). **[Community]** outside reverse engineering. Unmarked text is Aiden policy.

Contents: 0 The answer · 1 The model: light, not lines · 2 Anatomy of a floating surface · 3 Edges · 4 Shadows · 5 Material and color · 6 Typography · 7 Geometry · 8 Icons and color discipline · 9 Motion · 10 Case study: Aiden's popups · 11 Checklist · 12 Engine status · 13 Layout and composition · 14 Charts

## 0. The answer

Ranked by how much of the "expensive" read each carries:

1. **Edges are made of light.** A dark contact line outside, a bright line inside, top and bottom. Never a colored stroke, never two dark lines (§3).
2. **Everything that floats casts a real shadow:** black, soft, wide, pushed down, darkest at the contact line (§4).
3. **The material has no color of its own.** It borrows color from what's behind it and processes it until no shapes survive. Brand color never goes into glass (§5).
4. **Color means something or it isn't there.** Monochrome symbols, gray tiers, one tinted primary action (§8).
5. **One proportional family, sized optically.** SF Pro carries every string, numbers and paths included, with size-specific tracking; hierarchy comes from weight and gray tier, not from switching faces (§6).
6. **Geometry is derived, not chosen.** Radii are concentric with their containers, shapes become capsules as they grow, and corners are continuous curves (§7).
7. **Sizes commit.** A hero control is big (Spotlight's field is 46 pt tall), dense chrome is compact, and the two never blur into a medium everything (§7).

## 1. The model: light, not lines

[Apple] Liquid Glass is "a new digital meta-material that dynamically bends and shapes light" (219 @0:43). "Where as previous materials scattered light, this new set of materials dynamically bends, shapes, and concentrates light in real time" (219 @2:29). It is "composed of a number of layers that work together", and "each layer continuously adapts based on what's behind it" (219 @6:19). Its highlights come from light sources in a virtual environment and "respond to geometry" (219 @10:39).

Read that as a rendering model and every rule in this file follows from it. A floating surface is a physical slab of glass lit from above, sitting in front of the page:

- Where the slab **occludes** the world, the world gets darker: a contact line hugging the edge and a shadow below. That's the only dark that belongs at an edge, and it is outside.
- Where the slab's **edge catches** the light, it is brighter than its face: a thin highlight inside the silhouette, strongest where the light hits (top) and where light refracted through the slab exits (bottom).
- Its **face** is what passes through it: the backdrop, bent, blurred and lifted. It has no paint of its own and no hue but the backdrop's.
- **Nothing is drawn that light wouldn't produce.** No outline, no colored border, no tinted rim, no glow.

A designer adding "a nice accent-colored rim" or "a subtle border so it reads" is drawing a line light wouldn't draw. That is the single most common reason our surfaces look like stickers.

## 2. Anatomy of a floating surface (bottom to top)

[Runtime] **One filter draws all of it.** Every Liquid Glass surface on macOS — SwiftUI `.glassEffect`, `.glass` buttons, `NSGlassEffectView` — is one `CABackdropLayer` with a private `glassBackground` filter, an SDF shape with continuous corners, and backdrop-aware label vibrancy. There is no CALayer border, shadow or gradient anywhere; rim, highlight, refraction, bleed and shadow are inputs of that one filter, and identical across the APIs at the same size (P§2). The rows below are those inputs.

| # | Layer | What Apple does | What it buys | Aiden today |
|---|---|---|---|---|
| 1 | **Shadow** | Adaptive: "increases the opacity of its shadow when it is over text", lighter over a solid light background (219 @11:44); "deeper, richer shadows" on larger glass (219 @7:02); on sidebars nearby color "bleeds into the shadow" (219 @8:19). [Private] a shadow layer with offset (0, 8) and a black fill at .3 exists in the glass hierarchy (FC). [Measured] §4. | Lift; separation from what's under it | `--pop-shadow` / `--modal-shadow` ladder; `filter: drop-shadow()` for shapes. Adaptive: `-aiden-backdrop-sense: auto` + `:-aiden-backdrop-busy` → `--pop-shadow-busy` (×1.6 alpha, ×1.25 blur) (§12) |
| 2 | **Backdrop sample** | Samples "an area larger than itself"; "glass can't directly sample other glass", so neighbours share one container and one sampling pass (310 @19:30, 323 @19:58) | Edge refraction has pixels to bend; groups adapt as one | `backdrop-filter`; one `-aiden-shape` union per liquid group |
| 3 | **Scatter (blur)** | Liquid Glass: secondary to lensing; [Runtime] blur radius 5 on a backdrop captured at half resolution (quarter for large regular panels), blur opacity .4 on small glass rising to .8 from s = 64 to 160 (P§3–4). Classic materials: [Runtime] Gaussian 30 then saturation 1.9–2.4, fills .48–.84 (appearance §5); `.regularMaterial` Gaussian 60, saturation 2 | Backdrop becomes color, not shapes | `glass()` face: a wide blur (σ 15.5px) plus a share of sharp detail; the frost doubles as the short side grows from 64 to 160px, so pills stay clear and menus/sheets frost |
| 4 | **Lens (refraction)** | The defining cue: "Lensing" (219 @1:55). Displacement lives in an edge band and scales with the **short side s**, not the corner radius: [Runtime] inner refraction amount −s/2 (floor −60), band height s/4 (cap 20) — a 34 pt pill gets −17 / 8.5 pt, a 200 pt panel −60 / 20 (P§4). Its opacity input was 0 in the probed inactive state, so how much shows when active is unmeasured. [Community] a convex squircle profile y = ⁴√(1−(1−x)⁴) (E§8.1). Objects "materialize" by ramping lensing, not opacity (219 @2:55) | The edge reads as thickness; the backdrop visibly bends | `glass()` lens on every rounded float: inward, over a band 0.6 × the corner radius (not the short side), the outer third one ring smeared to the rim, matched to device-measured iOS rest lenses; materializes by ramping `glass(… 0%)` (§12) |
| 5 | **Edge bleed** | [Runtime] bleed band 0.35·s, uncapped; opacity 0 in the probed state (P§4) | Color from outside creeps under the edge | None |
| 6 | **Face** | [Runtime] a face color matrix maps the blurred backdrop's black and white points, then a thin fill: **light** black → .40, white → .96, saturation 1.2, white fill α .22; **dark** black → .08, white → 1.125, saturation 1.3, near-black fill α .04, luminance capped at .6 on controls and .35 on panels (P§3, §6). Clear glass: light .20/.95, fill white .10; dark .05/.80, fill white .05; no saturation boost. HIG: "no inherent color… takes on colors from the content directly behind it" (E§1.7). Larger glass "appears more opaque" (HIG Color) | The milky, bright face is the processed backdrop, not white paint | `glass()` face is processed backdrop too: one-sided detail (dark detail fades under light glass, light under dark), tone and tint per measured iOS curves, no paint (`--pop-fill` is transparent); `glass(clear)` / `regular` / `frosted` and an optional tint (Aiden's `--glass-tint`) |
| 7 | **Highlight** | "The highlights layer"; lights "move in space" during some interactions and trace the silhouette (219 @10:39). [Runtime] key/fill highlight **exactly one device pixel** high (0.5 pt at 2×, 1 pt at 1×), angle π/2 (from the top), spread 120°, amount .5 (clear: 75°, .4), size-independent (P§3, §5). [Measured] a 1 px line about +4 L above the face, at the top and the bottom (§3) | The edge catches light: the slab has thickness | The `glass()` kernel's bead of light just inside the top and bottom edges, along the shape; solid raised surfaces keep `-aiden-rim: var(--rim)` |
| 8 | **Edge line** | [Private] SDF inner/outer strokes are part of the vocabulary (FC). [Measured] a neutral ring ~1 pt wide, 17–25% darker than what's next to it, on every element (§3) | The silhouette is crisp at any backdrop | `0 0 0 .5px var(--pop-edge)`; `-aiden-shape-stroke: .5px outside` on shapes |
| 9 | **Content** | Vibrant: "a vibrant text color that adapts" (323 @18:36); on small glass symbols and text are monochrome and flip with the glass (219 @15:41). [Runtime] the label's `vibrantColorMatrix` is backdrop-aware: identity with bias −1 in light (near black) and +.95 in dark (near white derived from the backdrop); inactive buttons get a weaker ±.2–.3 (P§6) | Labels belong to the material at any backdrop | `--t1…--t3` grays; small glass flips ink under `:-aiden-backdrop-dark` and may mix `--backdrop-color` into it; no per-pixel vibrant matrix (§12) |

**The insight in row 6.** Apple's glass face is mostly processed backdrop: 22% white paint in light, 4% black in dark. Everything you perceive as the "white" of a Spotlight field is the backdrop, blurred a little (radius 5, not 30), bent at the edge, with its black point lifted to 40% gray and its white point near white, saturation up 20%, under a thin white veil. That's why it looks like glass over any wallpaper and never like a white sticker. Aiden's `glass()` follows that model: the face is processed backdrop, not paint. Text-heavy small surfaces take `glass(frosted)` (the HIG asks for Regular glass "when there's a significant amount of text, such as alerts, sidebars, or popovers"); painting the face reads as white plastic.

## 3. Edges

### 3.1 What Apple's edge is made of

[Measured] A vertical cut through the Spotlight field (macOS 26, 2× pixels; L on a 0–255 scale), top to bottom:

| Where | px from the edge | L | Read |
|---|---|---|---|
| Wallpaper, far | −24 | 211 | |
| Shadow halo above | −8 … −2 | 205–207 | −3%: the shadow is pushed down, little shows above |
| **Contact line** | −2 … 0 | **170** | −17% vs the halo; ~1 pt wide, neutral gray |
| Transition | +1 | 226 | |
| **Top highlight** | +2 | **245** | +4 above the face; 1 px |
| Face | +3 … | 241 | flat to ±0.4 across the whole height: no gradient |
| **Bottom highlight** | −2 | **245** (field), **248** (circle) | the bottom catches light too, as bright or brighter |
| **Contact line** | 0 … +2 | **157–167** | −20…−25% |
| Shadow tail | +3 / +8 / +13 / +18 / +30 | 187 / 194 / 203 / 208 / 215 | back to the wallpaper over ~15 pt |

Horizontally the same structure holds: the field's left end has the contact line (175) then a highlight (246) then the face; the 8.5 pt gap between neighbours is ~9% darker than open wallpaper because two shadows overlap in it.

### 3.2 Rules

- **Dark outside, light inside.** The contact line is outside the silhouette; the highlight is inside. Swap them and the object turns into a hole.
- **A highlight is lighter than the face it lies on.** On near-white glass that means white at a high alpha; an accent- or ink-colored "highlight" on near-white is *darker* than the face and reads as an outline. [Measured on Aiden before the fix: the rim pixel was (216,195,255) on a (246,248,254) face — a purple line, not light.]
- **Light at the top and the bottom.** The bottom highlight is as bright as the top one. A gradient rim that fades to nothing (or to ink) at the bottom loses half the edge.
- **The contact line is strong and neutral.** ~1 pt at 17–25% below its surroundings. It's the core of the shadow, not a border: no hue, and it never sits next to a second dark line (an inner ink rim plus an outer hairline is a 2 px border).
- **Color on an edge means state.** A focus ring, the active scope's ring. Never decoration. Ours: a field's focus ring and the active scope's ring; a focused Aiden pane is marked by the `--grad` focus light along its top in every layout (a crisp line over an inward bloom, running a little way down the side where a top corner is round), never by a ring around its card (SKILL §1).

### 3.3 In our engine

Every float: `0 0 0 .5px var(--pop-edge)` (black 17% light / 60% dark) outside, first step of the ladder; inside, the `glass()` kernel's own bead just inside the top and bottom edges (no `-aiden-rim` on glass). Solid raised surfaces (the panel, lifted cards) take `-aiden-rim: var(--rim)` — one device pixel painted above the children, white .95 at the top to .3 by 140 px and .55 at the bottom (dark .04 → .025 → .03), following `corner-shape: continuous` (recipes §Rim). Shapes: `-aiden-shape-stroke: .5px outside` in `--pop-edge` for a crisp contact line beyond the union; the glass lights along the union itself. [Measured on our scope bar with the older blurred `drop-shadow(0 0 .5px)` edge: top highlight +4 over the face, bottom highlight +2, contact line −15% at the bottom but only −3…−4% at the top, ~4× fainter than Apple's.] The outset stroke and the 20% `--pop-edge` exist to close that gap; re-measure against the profile, not by eye.

## 4. Shadows

### 4.1 What Apple's shadow is

[Measured] Under the Spotlight field and its circles: barely anything above (−3% over ~4 pt), −14…−18% right under the contact line, decaying to the wallpaper over ~15 pt. That profile is a black shadow offset ~3–4 pt down with a ~12–16 pt blur at ~20–25% alpha, plus a tight contact core. [Apple] Shadow opacity rises over text and falls over plain light backgrounds (219 @11:44); larger glass casts "deeper, richer" shadows (219 @7:02); a sidebar's shadow takes color bleeding from nearby content (219 @8:19). [Runtime] `NSShadow()` defaults to black at 1/3 alpha. Apple publishes no shadow geometry for glass, menus, popovers or windows (E§5).

### 4.2 Rules

- **Layered:** contact (tight, dark, at the edge) + near (a few pt) + drop (wide, soft). One big blurry shadow looks like a smudge; one tight one looks like a border.
- **Pushed down, still reaching the sides.** A large negative spread hides the drop under the box and leaves the sides bare (Aiden's old `0 24px 56px -20px`). Keep spread ≥ −⅓ of the blur.
- **Black at low alpha, both modes.** Never tinted by the accent, never a glow. In the dark the shadow mostly disappears on near-black; separation comes from lightness and a faint inner white line instead (appearance §3).
- **Bigger surface, deeper shadow;** over text, stronger. Two levels by class are enough (resting / over content).
- **Shapes cast with `drop-shadow()`.** `box-shadow` follows the border box, so a `-aiden-shape` union casts from its parent's `filter`. A drop-shadow also darkens what's beneath a translucent shape: the face grays by roughly (1 − fill alpha) × shadow alpha. Keep shaped glass ≥ ~90% or let the face be processed backdrop instead of paint (§12). Over text and busy backdrops the float switches to its `-busy` shadow (sensing, §12).

### 4.3 In our engine

One ladder (theme-geist `theme.css`, re-derived in Aiden's `themes.css`): `--pop-shadow` = `0 0 0 .5px var(--pop-edge)` (17% light) · `0 1px 2px` 1.5% · `0 3px 8px` 2.5% · `0 8px 21px -7px` 9%; `--modal-shadow` = `0 1px 3px` 1% · `0 4px 10px` 2% · `0 10px 24px -8px` 11%; dark keeps 35/30/55% and 40/35/60%; no inset (the rim carries the light). The light contact and near layers are small because the 0.5 px edge and the layers under it land on one pixel row: at 3%/7% with an 18px/30px drop the bottom contact measured −37…−42% and the tail ~32pt. These values measure top −18%, bottom −23…−24% with −3…−5% just under, gone by ~14pt (menus) and ~18pt (modals) — Apple's −20…−25% and ~15pt. `-busy` twins (alphas ×~1.6, blur ×1.25) under `:-aiden-backdrop-busy`. `--card-shadow` for static cards, `--lift-shadow` for anything dragged or moving. `bun tools/css/shadows.ts` (in `bun run lint`) fails spread < −⅓ blur, tinted or non-black shadows (except `--live`) and `0 0 0 1px var(--l2|--l3)` rings on floats; `/* shadow-lint: allow <why> */` documents an exception (the thinking level's heat glow, `omp-pickers.css`). The scope bar: outset stroke edge + `drop-shadow(0 1px 2px 8%) drop-shadow(0 6px 14px 12%)`. [Measured on our bar: −15% under the edge, −9% at +3 px, −7% at +7 px, −3% at +37 px — close to Apple's profile, with a slightly longer, lighter tail.]

## 5. Material and color

- **No inherent color.** [Apple] Liquid Glass "has no inherent color, and instead takes on colors from the content directly behind it" (HIG Color). So our glass is the theme's popover color at an alpha, never mixed with the accent. Aiden mixed 4% of the accent into every popup; on a purple theme that's a lavender cast on everything, and it makes the glass look like tinted plastic.
- **Blur long enough that no shapes survive.** Classic materials blur 30 and saturate ~2 [Runtime]. At 14 px our popups showed recognizable blobs of what was under them: dirty, not glassy. Ours is now 30 px with `saturate(180–190%)`.
- **Tint is for the one primary action.** [Apple] "Tinting should only be used to bring emphasis to primary elements and actions… Avoid tinting all your elements" (219 @17:07); put the color "on the background rather than to symbols or text" (HIG Color); tint "generates a range of tones that are mapped to content brightness underneath" (219 @16:11). A solid accent fill on glass "breaks the visual character" (219 @16:48): tinted glass is a tone over the blur (`var(--accent-ring)`), never `var(--accent)`.
- **Size changes the material.** [Apple] Larger glass gets "a thicker, more substantial material": deeper shadows, "more pronounced lensing and refraction", "a softer scattering of light" (219 @7:02), and "appears more opaque" (HIG Color). Small elements (bars, pills) flip light/dark with the backdrop; menus and sidebars never flip, their area is "too big and transitions like these would be distracting" (219 @15:09).
- **Regular vs Clear never mix.** [Apple] Clear is "permanently more transparent", has no adaptive behavior, needs a dimming layer (HIG: 35% over bright content) and is only for media-rich content with bold, bright controls on top (219 @13:44–15:05). Our popups are Regular.
- **Glass is a layer, not a style.** [Apple] Glass forms "a distinct functional layer for controls and navigation… Don't use Liquid Glass in the content layer"; "always avoid glass on glass"; on top of glass "use fills, transparency, and vibrancy" (HIG Materials, 219 @12:55–13:44). Non-interactive things (titles, status text) don't sit on glass, because "it almost looks like a button" (310 @2:58).
- **Group by kind, not by row.** [Apple] In a bar, symbol buttons share one glass background, while text buttons, Done/Close and the prominent action each get their own, and a fixed space splits groups (284 @7:28). A word and a symbol on one shared background read as two controls glued together.
- **Hierarchy through layout, not decoration.** [Apple] "Instead of relying on decoration, hierarchy should be expressed through layout and grouping" (356 @8:38). Remove custom bar backgrounds and borders.

## 6. Typography

- **One family, sized optically.** [Runtime] The system font has a continuous optical-size axis 17–96: every size up to 17 pt uses opsz 17, larger sizes track their point size (E§3.1). The old Text/Display switch at 20 pt is now a continuum. Ours is Geist on every platform, macOS included, never `system-ui`/SF: the house face is a choice of look (apple-practices §18).
- **Size-specific tracking, applied by default.** [Apple, Runtime] SF Pro's tracking (1/1000 em), identical on macOS and iOS, measured live within 1/1000 em:

  | pt | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 20 | 22 | 24 | 28 |
  |---|---|---|---|---|---|---|---|---|---|---|---|---|---|
  | em/1000 | +19 | +12 | +6 | 0 | −6 | −11 | −16 | −20 | −26 | −23 | −12 | +3 | +14 |

  The return to positive from 24 pt reflects SF's Display drawings, which are already tight. **Geist has neither an optical-size axis nor a tracking table**, so we set tracking per role (layout-type §2): meta 11–12 px 0 to +.005em, 13–14 px −.003em, titles 15–20 px −.014 to −.02em, 24 px+ −.028 to −.04em (Geist's large sizes are not pre-tightened like SF Display).
- **Machine strings are SF Pro.** [Runtime/Private] Activity Monitor, Finder and Disk Utility reference `monospacedDigitSystemFont` — SF Pro with tabular digits, the same face; SF Mono appears as Terminal's default profile (SF Mono Terminal 11 pt) and in log/raw views (Console, System Information) (E§3.4). So: **sans for everything a person reads, `tabular-nums` where numbers align, monospace for code and terminal output only** (SKILL §3). A monospace face in chrome reads as a debug view, widens every row and fights the sans beside it.
- **Hierarchy by weight and gray tier.** [Apple] Headline and Body are both 13/16; only weight separates them (Bold vs Regular). Labels step through alpha tiers of one ink (primary .85, secondary .5, tertiary .26 light; appearance §1). "Avoid light font weights" (HIG). Our roles: 13 px labels, 550 for emphasis at the same size, `--t1…--t3`.
- **Tight leading for UI.** [Apple] 13/16, 12/15, 11/14, 15/20, 17/22; tight and loose variants are exactly −2/+2 pt (10175 @19:02). 1.45–1.5 only for reading copy.

## 7. Geometry

- **Three shapes.** [Apple] Fixed (constant radius), capsule (half the height), concentric (parent radius minus padding, with a fallback radius when the element stands alone) (356 @3:10, @6:06). "Keep an eye out for corners that feel too pinched — or flared" (356 @5:04).
- **Shape follows size.** [Apple] On macOS mini/small/medium controls stay rounded rectangles; large and extra-large "round out into a capsule shape", best "for standout actions" in dense layouts (356 @4:19). [Runtime] push/pop-up/segmented heights 16/20/24/28/36 pt.
- **Windows.** [Runtime] `_cornerRadius` is 16 pt for every titled window style on 27.2.1 (26.x used a per-style table: 26/20/16/15) (E§2.2). Anything inset in a window corner takes window radius − inset.
- **Continuous corners.** [Runtime] A continuous corner passes through the same 45° point as a circular one but starts leaving the straight edge at ≥ 1.45 r instead of 1 r; [Community] the iOS curve leaves at 1.528665 r, three Béziers per corner; a superellipse with n ≈ 5 is close but not exact (E§2.4). Circular arcs meet the straight edge with a curvature jump you see as a "kink" on large radii; continuous corners don't. Ours are continuous too: theme-geist sets `corner-shape: continuous` on every element (1.528665·r, exponent ≈3.26, 45° point on the circle; capsules stay capsules); `-aiden-shape` `round-rect(… / r / n)` takes an explicit exponent.
- **Committed sizes.** [Measured] Spotlight's field is 46 pt tall, its circles 43 pt, 8.5 pt apart (~20% of a diameter), symbols ~42% of the circle. Our scope bar is 34 px with 6 px gaps (18%): the ratios match, the scale doesn't, so 1 px edges and 15 px icons read thin. Hero controls get hero sizes; dense chrome stays compact (layout-type §11).

## 8. Icons and color discipline

- **Symbols match text.** [Apple] Each of the nine SF Symbols weights "corresponds to a weight of the San Francisco system font"; three scales are "defined relative to the cap height"; the outline variant "works well… alongside text" (HIG SF Symbols). Ours: stroke 1.45 next to 400–500 text, 1.6–1.7 next to 550; ~1.1× the font size in rows (layout-type §10).
- **Monochrome by default.** [Apple] On small glass "symbols and text use a monochrome scheme" (HIG Color); multicolor is for intrinsic meaning (a green leaf, a red trash-slash). In menus, a symbol introduces a group and "text does the rest" (356 @15:19).
- **Symbols move along their meaning.** [Apple] Draw On/Off traces a symbol the way the thing itself goes: wind left to right, an arrowhead riding its shaft, symmetric shapes out from the center. Staggered by layer is the default, the whole symbol at once is more immediate, one part after another the most deliberate (337 @2:12). Gradients are for large symbols where depth deserves attention (337 @6:50). Our draw grammar: effects.md.
- **Icons are flat shapes under a shared material.** [Apple] An app icon is 1–4 groups of flat, opaque shapes layered by depth and color; blur, shadow, specular and translucency come from the material on top, never baked into the art (361 @4:51, @5:52, @8:28). Specular makes thin detail look pillowy, so it comes off there (361 @10:35). Dark and mono versions are retuned, not inverted: in mono the most recognizable element turns white (361 @11:09, @11:41). The same split applies to Aiden's pane tiles (`tools/icons/tiles.ts`).
- **Count the hues.** Spotlight's bar has zero hues. Aiden's had six in 500 px (one per scope icon, plus the accent ring, rim and selection). Idle icons are ink (`--t2`, `--t1` on hover); a hue appears only when it says something (the active scope's ring, a status dot, a diff sign). Two deliberate exceptions: omp's thinking level heats through a hue per level with texture and glow (touches §9), and a Aiden tab shows one icon per block, each in its own state, rather than one symbol introducing the title (SKILL §1).

## 9. Motion

[Runtime] SwiftUI's springs: smooth, snappy and bouncy all last 0.5 s with bounce 0, .15 and .3; `Animation.default` is response .55, damping 1 (E§7). [Apple] Glass "materializes" by ramping lensing instead of fading (219 @2:55), presentations "morph out of" their source (323 @7:05), interactive glass scales, bounces and shimmers (323 @19:31), and Reduce Motion "disables any elastic properties" (219 @18:38). Frequent interactions get little or no motion (HIG Motion). Our rules: SKILL §6, `touches.md`, `effects.md`; Aiden's pane rearrangements run shorter than SwiftUI's .5 s presets (split and close 180 ms, move 250 ms, zoom 310 ms, critically damped).

- **What the hand does is livelier than what the app does.** [Apple] A tap gets a lively spring; the same change made programmatically gets a subdued one (10156 @26:53). touches §2 keeps programmatic moves on the smooth spring.
- **One thing moves; the rest follow calmly.** [Apple] The scale bounces while the shadow rides a smooth spring (10156 @22:39).
- **Animate the quantity the motion follows.** [Apple] Interpolating positions draws straight lines; animating a radial layout's angle keeps things on the arc (10156 @8:57).
- **Ease into rest, never stop dead.** [Apple] Motion that has to stop settles into a resting state; an instant stop reads as a fault (HIG Always On).

## 10. Case study: Aiden's popups

What made the `@` picker and its scope bar look cheap next to Spotlight, measured before and after the neutral ladder (themes.css, omp-pickers.css, input.css):

| | Aiden before | Aiden after | Apple (measured / documented) |
|---|---|---|---|
| Top rim | accent at 32%: (216,195,255) on a (246,248,254) face — darker than the face | white .95 | +4 L highlight, top and bottom |
| Rim down the sides | faded to ink 6% → a 2 px gray border with the outer hairline | fades to white .3, white .5 at the bottom | light inside, dark outside |
| Scope bar shadow | none (a shape can't take `box-shadow`) | 3 stacked `drop-shadow()`s | −14…−18% under the edge, gone by ~15 pt |
| Sheet shadow at the sides | ~4% over 10 px (spread −20 px hid it) | contact + near + drop, spread ≥ −⅓ blur | visible all round, strongest below |
| Glass color | popover color + 4% accent (lavender cast) | popover color only | "no inherent color" |
| Blur | 14 px: shapes ghost through | 30 px, saturate 180–190% | classic 30 + saturate ~2; Liquid Glass: lens-first |
| Scope icons | six hues | ink, hue only on the active ring | monochrome |
| Machine strings | monospace | Geist, tabular figures | SF Pro, tabular digits |

Since then: every float and the scope bar wear `glass()` (processed-backdrop face, edge lens, its own light), the shape's contact line is an outset stroke, shadows adapt over busy backdrops. Still open: re-measure the top contact line (§3.3) and the bar is 34 px against Spotlight's 46 pt (§7).

## 11. Checklist for anything that floats

1. Zoom to 400% on the edge at 2×. Is there a dark neutral line outside and a lighter line inside, top *and* bottom? Is any edge pixel colored? Is there a second dark line inside the first?
2. Is every "highlight" lighter than the face under it? (On near-white glass, only white is.)
3. Does the shadow show at the sides and below? Is it black? Is the gap between neighbours a little darker than open background?
4. Cover the backdrop with something busy. Do you see its shapes through the glass? (Blur more.) Does the glass carry a hue the backdrop doesn't have? (Take it out.)
5. Count hues in the surface. Every one must mean something.
6. Is every string sans? Do aligned numbers use `tabular-nums`? Is mono only on code and terminal output?
7. Do radii nest (inner = outer − padding)? Are text controls flat chips at 4–6px (8 on the phone), never capsules?
8. Is the hero element hero-sized, and is the dense part compact?
9. Shoot both themes over a plain page and over a busy, colorful backdrop (`aiden serve` + a `css patch` that paints the pane; the "glass" world command alone shows no desktop).
10. Is it a modal? Run the composition checklist in §13.4 as well: a surface can pass every line above and still look like a template.

## 12. Engine status

Landed (use them):

- **Continuous corners on boxes.** `corner-shape: round | squircle | continuous | superellipse(K)`; theme-geist sets `continuous` everywhere, so do nothing; set `round` only where a circle must stay circular. Bridges, native-view layers and the island morph still use the round-equivalent circle (≤ 0.023·r off).
- **A crisp contact line on shapes.** `-aiden-shape-stroke: .5px outside` in `--pop-edge` on an element with the union's shape and `pointer-events: none`.
- **Liquid glass material.** `backdrop-filter: glass([clear|regular|frosted] [formed %] [, tint])` on every float via `--pop-filter`/`--modal-filter`: a processed-backdrop face (wide blur + one-sided detail, measured iOS tone/tint curves), an inward edge lens (band 0.6 × corner radius, device-measured iOS rest lens), and per-glass light (a bead just inside the top and bottom edges). Follows `color-scheme`, thickens with size, shaped by `-aiden-shape`.
- **Rim above content.** `-aiden-rim: var(--rim)` (hairline) on solid raised surfaces; replaces masked `::after` rims and `inset 0 1px 0` highlights. Never on glass.
- **Adaptive shadow.** `-aiden-backdrop-sense: auto` on the float; `:-aiden-backdrop-busy` (luminance std-dev > .12 on, < .08 off) switches to `--pop-shadow-busy`/`--modal-shadow-busy`. Not on WebGPU.
- **Materialize by ramping material.** `filter`/`backdrop-filter` lists interpolate with identity fill-in (`glass` formed 0%, color-matrix identity), so glass arrives as `glass(regular 0%)` or `none` → `var(--pop-filter)` at opacity 1, as Apple ramps lensing (219 @2:55).
- **Vibrant content, partly.** `:-aiden-backdrop-dark` (mean luminance < .40 on, > .50 off) flips small-glass ink as Apple's small glass does; `--backdrop-color` (opaque mean color, inherited) lets ink or a veil take the backdrop's hue. Vibrancy applies only to ink directly on glass; ink on a ≥50% opaque fill (or any gradient/image background) keeps its color. Still missing: a per-pixel vibrant color matrix on text and symbols.

Still open, ranked by visual payoff:

1. **Per-pixel vibrancy** (above): sensing gives one mean color and two switches per element, not a matrix applied to the glyphs.
2. **Edge bleed** (§2 row 5): nothing yet.

## 13. Layout and composition

Depth makes a surface look expensive; composition makes it look designed. An Apple alert and a Aiden alert can share glass, rim and shadow and still read differently from across the room, because Apple's has one rhythm and ours has three boxes' paddings. The evidence is `apple-layout.md` (tags there: **[Runtime]** macOS 27.2.1, **[Kit]** Apple Design Resources macOS 27 UI Kit, **[HIG archive]**); the house rules are SKILL §5 "Modal composition".

### 13.1 The answer

Ranked by how much of the "composed" read each carries:

1. **One chain of gaps per kind, fixed.** [Runtime] Every NSAlert, sheet alert and macOS `confirmationDialog` runs 20 · title · 10 · message · 16 · buttons · 16; every grouped form runs 20 · header · 10 · card · 10 · footer · 30 (apple-layout §3, §5.2). Ours has no chain: the confirm dialog's text-to-button distance is the body's bottom padding plus the footer's margin plus its padding, retuned per app (measured on Aiden's git dialogs, 2026-11-29). Gaps that come from summing boxes are never the same twice, and the eye reads that as unplanned.
2. **No header band, no footer rule.** [Runtime] [Kit] Apple's title is the first line of the content, and the button row sits 20 below the content with no line over it unless content scrolls under it (the grouped-form sheet's 1 pt divider, apple-layout §4.2). Ours stacks three bars: a 62–65 px head (tile · title · ×), a body, and a full-width hairline over a 51 px footer. Three bars in a card is the web-modal template; it is what "generic" looks like.
3. **Few alignment edges.** [Runtime] The alert has two: text at 22, controls at 16. [Kit] The Save dialog has two: the 20 inset, and x 100, where its title *and* its controls start because the icon column equals the label column. Ours starts the title at x 66 behind a tile at 20, while labels and fields start at 20 with each label stacked over its field, so the head and the body share no edge and every row reads as its own block.
4. **One button size per kind, sized as a set.** [Runtime] Alerts: 28 pt buttons that fill the width (ours flat chips at radius 6, house policy over Apple's capsules), side by side when both fit, stacked otherwise. Dialogs: 24 pt rounded rects at 13 pt, 8 apart, the trailing pair at one width. Ours: 32 px capsules always stacked with a bare-text Cancel (a button and a link, not a pair), and 26 px buttons at 12 px with Cancel 59 wide beside a 76–84 px primary carrying a keycap chip.
5. **The surface is sized by its content and its kind.** [Runtime] Alerts 260, flexible sheets 470, a sheet otherwise hugs its content. Ours: 280, 440, 510, 560, 640, 980, 1120, three of them app overrides of the kit's own sizes.
6. **Nothing decorative at the top.** [Runtime] A sheet alert hides its icon; Apple's sheets have none. Our alert opens on a 52 px accent-gradient tile, the loudest and only colored thing in it, which breaks "color means something" (§8); the form dialog's neutral 34 px tile is the SaaS header pattern.
7. **Corners follow the shell's kind.** [Runtime] Alerts 26, sheets and windows 16, form cards 12, controls 6 (8 on the phone), never capsule. Ours are 14, 16 and 32 by copy, and the alert's 32 at a 12 px bottom inset isn't concentric with its 16 px-radius buttons (32 − 12 ≠ 16).

### 13.2 Why ours drifted

One builder, four copies. `Dialog::open` (`lib/kit/src/components/dialog.rs`) always mounts `mdl-head` (tile · titles · ×) + `mdl-body` + `mdl-foot` (with `border-top`), and `kit/styles/dialog.css` gives each its own padding. Aiden's `git-dialog.css` then re-pads `.dlg-body` and `.dlg-foot`, re-sizes `.btn.sm` to 26, re-radiuses the card to 14 and re-places it at 14vh. The palette (`.cmdk`), pickers (`.pk-sheet`/`.pk-bar`) and prefs (`.pf`) repeat the head/body/bar split in their own sheets with their own numbers: radius 14 vs 16, bars 46–51, buttons 24–30, side insets 12–20. Each copy is reasonable; together they are four rhythms.

### 13.3 In our engine

| Apple | Ours today | Fix (token or component) |
|---|---|---|
| Alert 260, radius 26, chain 20 · 10 · 16 · 16 [Runtime] | 280, radius 32, padding 24/16/12, tile + 14 gap, body gap 6, footer 20 | `.mdl-alert` 260, radius `calc(16px + var(--ctl-h) / 2)`, 20 / 22 / 16 / 16, no tile |
| Two alert buttons side by side when both fit, else stacked; Cancel a filled capsule [Runtime] [Kit] | always stacked `column-reverse`, Cancel bare text | `.btn` at `--ctl-h`; row when both fit half the width; `--fill-2` Cancel |
| Destructive button has no Return [Runtime] | the destructive primary keeps focus and ⏎ | `Dialog::danger` drops the default; focus starts on Cancel |
| Title in the content, 20 from the top [Runtime] [Kit] | `.mdl-head` band, 16/12/12/20, tile, × | title block inside the 20 padding; no tile, no × |
| Button row 20 below the content, no rule [Kit] | `.mdl-foot` `border-top` + 12 padding + Aiden's 16 margin | 20 gap; the hairline only while the body scrolls (scroll-driven, SKILL §6) |
| Regular 24 buttons, 13 pt, 8 apart, equal trailing pair [Runtime] [Kit] | `.btn.sm` 24 (kit) / 26 (Aiden) at 12 px, gap 6, unequal | `.btn.sm` (`--ctl-h-sm`) at `--fs-chrome`, 12 px padding, gap 8, one width for Cancel + primary |
| Labels right-aligned, controls 8 after, 24 pt fields at a 32 pitch [Runtime] | 12 px labels over 28 px fields, 12 apart | `.fm-row` with `--fm-lbl`; fields at `--ctl-h-sm`; rows 8 apart |
| Sheet radius 16 [Runtime] | 14 (Aiden), 16 (kit), 14 (pickers) | `--r-panel` everywhere |
| Grouped sections 30 apart, headers 10 above the card [Runtime] | `.pf-sec` 28 margin, `.pf-sec-t` 12/500 `--t3` 8 above | 30 and 10; headers `--fs-chrome`/550 `--t1` |

### 13.4 Checklist for modals

1. **Which kind is it?** Alert, alert with a field, form dialog, settings, picker, popover, phone sheet (SKILL §5). A destructive confirm is an alert.
2. **Read the chain off the layout JSON** (`shot` writes it). Does every gap match the kind's chain? Is the gap before the buttons the largest one inside the surface, and equal to the inset beside and below the buttons?
3. **Count leading x's.** Two at most: the inset and, in a columns form, the control column. Does the title start on one of them?
4. **Any hairline under the title, or over a button row with nothing scrolled under it?** Take it out.
5. **Any × beside a Cancel button?** Take it out.
6. **Buttons:** one size per modal; the trailing pair one width; the primary trailing (top of a stack), Cancel last; a destructive primary not the default; labels that name the result.
7. **Grow it:** add an error line, a long title, a long button label, a third button, and shoot at a 360 px-wide scope. Does the dialog keep its top edge, the alert switch to a stack, the form stack its labels?
8. **Radii:** alerts concentric with their buttons, every other modal shell `--r-panel`, cards `--r-card`.
9. **Nothing colored at rest but the primary** (and `--bad` ink on a destructive one).

## 14. Charts

[Apple] Charts pull the eye, so a view charts only its most important information (110342 @1:34). What makes Apple's look calm is how little each one carries for its size.

- **The title says the takeaway.** [Apple] "Total Sales: 1,234 Pancakes", Weather's "Light rain expected in 9 minutes": the meaning goes in a title or sentence, not in a small axis label (110340 @13:03, 110342 @3:40).
- **Size sets function.** [Apple] A small chart is a static preview with no grid, labels or interaction, one click from a larger one; an interactive chart spans the view's width (not its height) with axes, values and range controls (110342 @6:46).
- **About four gridlines at round steps.** [Apple] Two are too few, seven too many, a sparkline has none (110340 @10:58). Bars start at 0; a bounded domain (0–100%) gets a fixed axis, an open one a dynamic axis (110340 @8:53).
- **Marks chosen on messy data.** [Apple] Lines lie across gaps, points hide patterns in noise, bars show zeros cleanly and their area means the total (110340 @4:48).
- **Color enhances; it never carries alone.** [Apple] Saturation and lightness are balanced so no series looks primary unless it is, with hues distinct by name that survive dark mode (110340 @20:18). Ours: `--data-0…9` (SKILL §2).
- **A chart that grows keeps its identity.** [Apple] The larger version keeps the shape, values and state and adds detail rather than swapping; two charts differ visibly only as much as their data does (110342 @7:49, @10:59).
- **Scrubbing hits a column, not a mark.** [Apple] The hover or touch target is a padded full-height band, so the pointer never hunts for a dot (110340 @16:09).

Sources: E§1–8 (all primary links are there) · layout: `apple-layout.md` (its own source list) · [WWDC25 219](https://developer.apple.com/videos/play/wwdc2025/219/) · [WWDC25 356](https://developer.apple.com/videos/play/wwdc2025/356/) · [WWDC25 310](https://developer.apple.com/videos/play/wwdc2025/310/) · [WWDC25 323](https://developer.apple.com/videos/play/wwdc2025/323/) · [WWDC20 10175](https://developer.apple.com/videos/play/wwdc2020/10175/) · [HIG Materials](https://developer.apple.com/design/human-interface-guidelines/materials) · [HIG Color](https://developer.apple.com/design/human-interface-guidelines/color) · [HIG Typography](https://developer.apple.com/design/human-interface-guidelines/typography) · [HIG SF Symbols](https://developer.apple.com/design/human-interface-guidelines/sf-symbols) · [kube.io, Liquid Glass in the browser](https://kube.io/blog/liquid-glass-css-svg/) · [Liam Rosenfeld, the Apple icon shape](https://liamrosenfeld.com/posts/apple_icon_quest) · [WWDC25 284](https://developer.apple.com/videos/play/wwdc2025/284/) · [WWDC25 337](https://developer.apple.com/videos/play/wwdc2025/337/) · [WWDC25 361](https://developer.apple.com/videos/play/wwdc2025/361/) · [WWDC23 10156](https://developer.apple.com/videos/play/wwdc2023/10156/) · [WWDC22 110340](https://developer.apple.com/videos/play/wwdc2022/110340/) · [WWDC22 110342](https://developer.apple.com/videos/play/wwdc2022/110342/) · [HIG Always On](https://developer.apple.com/design/human-interface-guidelines/always-on)
