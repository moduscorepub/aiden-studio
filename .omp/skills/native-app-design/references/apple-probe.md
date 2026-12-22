# Apple glass/material runtime probe — macOS 27.2.1 (26B131)

Extends the existing **CR** probe (`framework-catalog.md` §Native material primitives: unshown, non-key DarkAqua window at scale 1). This pass adds LightAqua, the 2× backing scale, `.clear`, `NSGlassEffectView`, menu/popover `NSVisualEffectView`, a size sweep, and key-state attempts. The raw 10.8 MB layer dump and probe sources (Swift + ObjC helper) were throwaway and are not in the repo; rerun the method in §1 to regenerate them.

**Read every number here as a CoreAnimation *model-layer input*.** These are filter and layer values that SwiftUI/AppKit hand to the render server, not final pixels, not CSS units, and not a published Apple recipe. Every filter/effect/property name below is private (`CAFilter`, `CABackdropLayer`, `CASDF*`). "Not visible" means a gating opacity or alpha is 0 in the model, so the input cannot contribute as configured.

## 1. Method

- **OS / toolchain** [Runtime measurement]: `sw_vers` → macOS 27.2.1, BuildVersion 26B131. `xcrun swift --version` → Apple Swift 6.4.2 (swiftlang-6.4.2.1.9 clang-2100.4.1.1), target arm64-apple-macosx27.2.0. Built with `swiftc -O` plus an ObjC helper (`@try`-guarded KVC, NSKeyedArchiver decoding of `CAFilterInputs`).
- **Screens** [Runtime measurement]: LG ULTRAGEAR+ at the origin, scale 1, `maximumPotentialExtendedDynamicRangeColorComponentValue` 6.04, current EDR 2.18. Studio Display, scale 2, potential/current EDR 2.0/2.0. Reduce Transparency off, Increase Contrast off.
- **Windows** [Runtime measurement]: one borderless `NSWindow` subclass per sample, created with `screen:`. `NSAppearance(named: .aqua/.darkAqua)` is set on both the window and the content view; `effectiveAppearance` was checked per sample and matched. SwiftUI surfaces sit in an `NSHostingView` content view; AppKit surfaces are subviews. App activation policy `.accessory`; the app was never activated.
  - **Main run `shownAlpha0` (scale 2):** `alphaValue = 0`, `ignoresMouseEvents`, `orderFrontRegardless()` on the Studio Display. `backingScaleFactor` = **2.0** and `contentsScale` = 2 on every layer. `isVisible` = true; occlusion-visible = false; nothing reaches the screen.
  - **`unshown@1`:** never ordered in, created on the LG screen. `backingScaleFactor` = **1.0**, matching CR's setup.
  - **Control `unshown@2`:** never ordered in, created on the Studio Display (scale 2). Glass inputs are identical to `shownAlpha0`; the only difference is one extra `SwiftUI.KeyViewProxy` backing layer in the shown run. Ordering the window in does not change the glass recipe.
- **Key state** [Runtime measurement]:
  - **`makeKey`:** `makeKey()` on the non-activated app gave `isKeyWindow == false`. A real key window needs app activation, which would steal the user's focus, so it was **not done**.
  - **`spoofKey`:** in-process overrides `NSWindow.isKeyWindow`/`isMainWindow` → true and `NSApplication.isActive` → true, with did-become-key/main/active notifications posted. This is **not** WindowServer key state.
  - **SwiftUI environment:** `.environment(\.controlActiveState, .inactive)` in `nonkey`, `.key` in `makeKey`/`spoofKey`.
- **Capture sequence:** `layoutSubtreeIfNeeded` → `displayIfNeeded` → `CATransaction.flush()` → about 0.5 s of runloop (two passes). Then a recursive walk of `contentView.layer`, including each layer's `mask`.
- **Recorded per layer:** class, name, delegate class, frame, bounds, transform, hidden, opacity, cornerRadius, cornerCurve, maskedCorners, masksToBounds, contentsScale, border, background, shadow (opacity/radius/offset/color/path), compositingFilter, filters, backgroundFilters, sublayer count. Also these private CALayer properties: `contentsMultiplyColor`, `gain`, `rim*`, `cornerRadii`, `punchoutShadow`, `contentsEDRStrength`, `toneMapMode`, and others.
  - **Class-specific properties:** every property declared below `CALayer` (for example `CABackdropLayer.scale`, `CASDFLayer.effect`), read through `class_copyPropertyList` plus guarded KVC, recursing into `CASDF*Effect` objects.
  - **Filters:** for each `CAFilter`, its type, name, enabled flag and *every* input key. Keys come from `-inputKeys` united with the keys recovered from the archived `CAFilterInputs` dictionary. Values the archive shows as *never set* are written `null`. The archive held no inputs beyond the declared ones.
- **Not done (hard limits):** no screenshot, ScreenCaptureKit, accessibility or osascript, and no TCC prompt. Final pixels were never observed.
- **Surfaces:**
  - SwiftUI: `.glassEffect(.regular, in:)`, `.glassEffect(.clear, in:)`, `.regular.tint(.blue)` (red as a control), `.regular.interactive()`, `Button{}.buttonStyle(.glass)` and `.glassProminent` (`.buttonBorderShape(.capsule / .roundedRectangle(radius:16))`, frame forced), and an intrinsic `Button("Glass").buttonStyle(.glass)`.
  - AppKit: `NSGlassEffectView` `.regular`, `.clear` and `.regular` + `tintColor = .systemBlue`.
  - `NSVisualEffectView` `.menu`/`.popover` in three states: `followsWindowActiveState`, forced `.active`, and `.menu` with `.withinWindow`.
  - Each glass view contains a "Glass" label (SwiftUI `Text` / `NSTextField`).
- **Sizes:**
  - Core: capsule 220×34, capsule 300×46, rounded rect 300×200 with r16 (continuous).
  - Sweep (`.regular`/`.clear`, both appearances): 300×24, ×60, ×80, ×100, ×120, ×160 capsules; a 60×200 vertical capsule; rects 300×100, 300×140, 400×300 (r16) and 600×400 (r24).

## 2. Layer architecture (every glass surface)

The same tree appears for SwiftUI `.glassEffect`, `.buttonStyle(.glass/.glassProminent)` and **`NSGlassEffectView`**. `NSGlassEffectView` embeds an internal `_NSCoreHostingView<…RootView>` that builds the same SwiftUI SDF tree. [Runtime measurement, 26B131, scale 2, all samples]

```
SwiftUI.SDFLayer (frame = glass size)
├─ content CALayer → CGDrawingLayer (label; CATintedImage contents) + filter vibrantColorMatrix(inputBackdropAware=1)
├─ CALayer
│  ├─ CABackdropLayer "@0"  filters=[glassBackground]  scale .5|.25  marginWidth 1/scale  windowServerAware=1
│  │   groupName "SwiftUI:<n>"  groupNamespace owningContext  lumaUpdateRate .25  tracksLuma 0  allowsFilteredLuma 1
│  │   └─ CASDFLayer "@0" effect=CASDFOutputEffect(min −10000, max 1+1/scale)  smoothness 8  gaussianRadius 0
│  │       └─ CASDFElementLayer  cornerRadius = shape radius, cornerCurve=continuous, mode=bounds, operation=union
│  ├─ SDFPortalLayer "@1" (portals the content above the glass; hidesSourceLayer=1)
│  └─ CASDFLayer "@2" effect=CASDFKeyFillHighlightEffect  opacity 0   ← NOT VISIBLE
```

- **Shape** [Runtime measurement]: no layer in any glass sample has a non-zero `cornerRadius` except the `CASDFElementLayer`, and every one of those is `cornerCurve = continuous`. The shape is an SDF feeding `glassBackground` (`inputSourceSublayerName = "@0"`), not a CALayer mask.
- **Shading layers** [Runtime measurement]: **no CALayer border, shadow, or painted background** exists in any glass sample.
  - **Lone exception:** `NSGlassEffectView` adds a white (1,1,1,1) rounded CALayer carrying a `vibrantColorMatrix` whose alpha row is all zeros. Its output alpha is 0, so it is not visible [INFERENCE from the matrix].
  - **So:** rim, highlight, refraction, bleed and shadow live as inputs on the single `glassBackground` filter.
- **Equivalence** [Runtime measurement]: at the same size and appearance, the `glassBackground` inputs are identical across SwiftUI `.glassEffect(.regular)`, `.regular.interactive()` at rest, `.regular.tint(...)`, `.buttonStyle(.glass)`, `.glassProminent` and `NSGlassEffectView(style: .regular)`. Likewise `.clear` = `NSGlassEffectView(style: .clear)`.
  - `NSGlassEffectView` private state: `_variant` 1 (regular) / 2 (clear), `_adaptiveAppearance` 2, `_vibrantBlendingStyleForSubtree` 2, `_scrollPocketElementStyle` 1, `_contentLensing` 0, `_useReducedShadowRadius` 0.
  - `_adaptationDebugDescription`: `"colorScheme=dark … adaptiveAppearance=on contentColorScheme=dark"`.
- **CAFilter types present in this QuartzCore** [Binary/private, `+[CAFilter filterTypes]`]: includes `glassBackground`, `glassForeground`, `vibrantColorMatrix`, `vibrantColorMatrixSourceOver`, `sdrNormalize`, `chromaticAberration(Map)`, `displacementMap`, `variableBlur`, `edrGainMultiply`. Only `glassBackground`, `vibrantColorMatrix(SourceOver)`, `sdrNormalize`, `gaussianBlur` and `colorSaturate` were instantiated in these samples. `glassForeground` never was.

## 3. Comparison table — `glassBackground` inputs, scale 2, non-key

The **Regular** row group covers SwiftUI `.regular` / `.interactive()` / `.tint()` / `.glass` and `.glassProminent` buttons / `NSGlassEffectView.regular`, which are identical per §2. The **Clear** group covers SwiftUI `.clear` / `NSGlassEffectView.clear`. [Runtime measurement, 26B131, `shownAlpha0`, backing scale 2, Studio Display, all non-key; full per-surface matrix in `summaries.shown_scale2`]

### Regular glass

| input (private) | L 220×34 | L 300×46 | L 300×200 r16 | D 220×34 | D 300×46 | D 300×200 r16 |
|---|---|---|---|---|---|---|
| `inputBlurRadius` | 5 | 5 | 5 | 5 | 5 | 5 |
| `inputBlurOpacity0/1` (2,3 = 1; distances 0) | .4/.4 | .4/.4 | .8/.8 | .4/.4 | .4/.4 | .8/.8 |
| backdrop `scale` (capture downsample) | .5 | .5 | .25 | .5 | .5 | .25 |
| `FaceColorMatrix` White / Black / Saturation | .96 / .40 / 1.2 | same | same | 1.125 / .08 / 1.3 | same | same |
| `FaceColorMatrixFillColor` (ext-sRGB) | white α .22252 | same | same | rgb .00938 α .03753 | same | same |
| `FaceColorMatrixMaxLuma` / `…SDR` | 1 / .94 | 1 / .94 | 1 / .94 | .6 / .6 | .6 / .6 | **.35 / .35** |
| `FaceOpacity` | 1 | 1 | 1 | 1 | 1 | 1 |
| `BlurFill` radius / Lighten / Darken / Normal opacity | 8 / .9 / 0 / .5375 | same | same | 8 / 0 / .9 / .5375 | same | same |
| `inputClamp` (preserveHue 0) | 1 | 1 | 1 | 1.3083 | 1.3083 | 1.3083 |
| `KeyFillHighlight` Amount / Angle / Spread(+SDR) / ColorBias | .5 / π/2 / 2π/3 / −.1875 | same | same | same | same | same |
| `KeyFillHighlight` Height / EffectOffset (pt) | .5 / −.5 (= 1 px) | same | same | same | same | same |
| `InnerRefraction` Amount / Height | −17 / 8.5 | −23 / 11.5 | −60 / 20 | −17 / 8.5 | −23 / 11.5 | −60 / 20 |
| `OuterRefraction` Amount / Height | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| `RefractionOpacity`; distances | 0; −1, 0 | same | same | same | same | same |
| `Bleed` Amount = Height | 11.9 | 16.1 | 70 | 11.9 | 16.1 | 70 |
| `BleedOpacity` (blur 0, distances 1,0) | **0 — not visible** | 0 | 0 | 0 | 0 | 0 |
| `BleedColorMatrix` W / B / Sat / DarkenBlend | 1 / .9 / 1.2 / true | same | same | .5 / .125 / 1 / false | same | same |
| `Shadow` Amount / Height / Radius / Blur | 0 / 0 / 0 / 0 | same | same | same | same | same |
| `ShadowOpacity`; offset; fill | **0 — not visible**; (0,8); black α .3 | same | same | same | same | same |
| `RingShadow` Offset / Stroke / Blur / Mask | 8 / 4 / 5 / 1 | same | same | same | same | same |
| `RingShadowOpacity`, `SDRShadowOpacity` | **0, 0 — not visible** | same | same | same | same | same |
| `ShadowVibrancyContribution` | 0 | 0 | 0 | 0 | 0 | 0 |
| SDF shape radius / curve | 17 / continuous | 23 / continuous | 16 / continuous | 17 | 23 | 16 |
| `@2` KeyFillHighlight SDF overlay opacity | **0 — not visible** | 0 | 0 | 0 | 0 | 0 |

### Clear glass

| input (private) | L 220×34 | L 300×46 | L 300×200 r16 | D 220×34 | D 300×46 | D 300×200 r16 |
|---|---|---|---|---|---|---|
| `inputBlurRadius` | 5 | 5 | **10** | 5 | 5 | **10** |
| `inputBlurOpacity0/1` | 1/1 | 1/1 | 1/1 | 1/1 | 1/1 | 1/1 |
| backdrop `scale` | .5 | .5 | .5 | .5 | .5 | .5 |
| `FaceColorMatrix` W / B / Sat | .95 / .20 / 1 | same | same | .80 / .05 / 1 | same | same |
| `FaceColorMatrixFillColor` | white α .10 | same | same | white α .05 | same | same |
| `MaxLuma` / `SDR` | 1 / 1 | same | same | 1 / 1 | same | same |
| `BlurFill` L / D / Normal | 0 / 0 / .07506 | same | same | same | same | same |
| `inputClamp` | 1 | 1 | 1 | 1 | 1 | 1 |
| `KeyFillHighlight` Amount / Spread / ColorBias | .4 / 1.309 (75°) / −.25 | same | same | same | same | same |
| `InnerRefraction` Amount / Height | −22.1 / 12.24 | −29.9 / 16.56 | −60 / 20 | −22.1 / 12.24 | −29.9 / 16.56 | −60 / 20 |
| `Bleed` Amount = Height | 0 | 0 | 0 | 0 | 0 | 0 |
| `BleedColorMatrix` W / B / Sat / Darken | 1 / .75 / 1.2 / true | same | same | same | same | same |
| `Shadow` Amount / Height | 21.25 / 13.6 | 28.75 / 18.4 | 75 / 80 | same as L | same | same |
| `ShadowOpacity`; fill; ColorMatrixSat | **0 — not visible**; black α .1; 1.2 | same | same | same | same | same |
| `RingShadow` Offset / Stroke / Blur / Mask | 0 / 0 / 0 / 0 | same | same | same | same | same |

Unchanged across every glass sample: KeyFillHighlight angle π/2 and height/offset = 1 px, OuterRefraction 0, RefractionOpacity 0, `inputFaceOpacity` 1, `SDRHoldingToneEnabled` 0 (white 1), `SDRGradientDistance0/1` 1/1, and `inputMaxHeadroom` 9999 on the Studio Display. The `Aberration*` inputs were **never set**: they are absent from the archived inputs, not merely unreadable. That is evidence *against* active chromatic aberration in this state.

## 4. What scales with size

Size sweep: [Runtime measurement, 26B131, scale 2, `summaries.size_sweep_scale2`]. The controlling variable is the **short side s = min(w, h)**: the 60×200 vertical capsule equals the 300×60 capsule on every input. Corner radius does not matter: 300×100 with r16 equals the 300×100 capsule (r50). The fitted formulas below reproduce every measured point but are [INFERENCE] beyond the sampled range (s = 24…400).

| input | Regular | Clear |
|---|---|---|
| InnerRefraction **Amount** | −s/2, floored at **−60** (reached at s = 120) | −0.65·s, floored at −60 (s ≈ 92) |
| InnerRefraction **Height** | s/4, capped at **20** (s = 80) | 0.36·s, capped at 20 (s ≈ 56) |
| Bleed Amount = Height (opacity 0) | 0.35·s, **uncapped** (s=400 → 140) | 0 |
| BlurOpacity0/1 | 0.4 + 0.4·clamp((s − 64)/96, 0, 1): s ≤ 64 → .4, 80 → .4667, 100 → .55, 120 → .6333, 140 → .7167, ≥ 160 → .8 | 1 |
| BlurRadius | 5 constant | 5 + 5·clamp((s − 48)/72, 0, 1): s ≤ 46 → 5, 60 → 5.833, 80 → 7.222, 100 → 8.611, ≥ 120 → 10 |
| Dark MaxLuma (= SDR) | 0.6 − 0.25·clamp((s − 64)/40, 0, 1): ≤ 60 → .6, 80 → .5, 100 → .375, ≥ 120 → .35. Light constant 1 / .94 | 1 |
| Shadow Amount / Height (opacity 0) | 0 / 0 | 0.625·s capped at 75 / 0.4·s uncapped |
| Backdrop capture `scale` | .5 up to s = 120; .25 at s ≥ 160. At s = 140: .25 in **light**, .5 in **dark** | .5 at every size |
| KFH overlay (`@2`, opacity 0) key/fill spread | 1.396 rad (80°) for capsules, π/2 for 300×200 | same |

- **Size-independent** [Runtime measurement]: KeyFillHighlight amount, angle, spread (inside `glassBackground`) and color bias; face color matrix and fill color; blur-fill opacities; clamp; ring-shadow geometry.
- **CR cross-check** [Runtime measurement, `unshown@1`]: CR's 105×48 plain glass (−24/12, bleed 16.8) and its 58×24 button (−12/6, bleed 8.4) fit the same s-laws. The intrinsic glass button here is 58×24 pt at scale 1 (57.5×24 at scale 2), r6 continuous, with −12/6 and bleed 8.4.

## 5. What scales with backing scale or with the display

Comparing `shownAlpha0` (Studio Display, 2×) with `unshown@1` (LG, 1×), same surfaces. [Runtime measurement, 26B131]

| value | 2× | 1× | reading |
|---|---|---|---|
| `KeyFillHighlightHeight` | 0.5 | 1 | exactly **1 device pixel** (1/scale pt) |
| `KeyFillHighlightEffectOffset` | −0.5 | −1 | −1 px |
| `CABackdropLayer.marginWidth` | 0.5 | 1 | 1 px |
| `CASDFOutputEffect.maximum` | 1.5 | 2 | 1 + 1/scale (AA band) |
| tint/prominent `@1` SDF `effectOffset` | −0.5 | −1 | −1 px |
| `inputMaxHeadroom` | 9999 | 1.2 | differs by **display**: Studio Display (EDR 2.0) vs LG (potential 6.04). Scale and display are confounded |
| `@2`/`@3` overlay `vibrantColorMatrix.inputClamp` | 1 | 1.2 | same confound |

Every other input (refraction, bleed, blur, matrices, opacities) is in points and identical at 1× and 2×.

## 6. Light vs dark (same surface/size)

[Runtime measurement, 26B131, scale 2]

- **Regular, light:** brightening face matrix (W .96, B .40, Sat 1.2) with white fill α .2225. Blur fill on a *lighten* path (.9). Bleed matrix W1/B.9/Sat1.2 with darken blend. MaxLuma 1 (SDR .94). Clamp 1.
- **Regular, dark:** face W 1.125, B .08, Sat 1.3 with a near-black fill (.00938) α .0375. Blur fill on a *darken* path (.9). Bleed matrix W.5/B.125/Sat1. Luminance ceiling **MaxLuma .6 for small glass, .35 for large**. Clamp 1.3083.
- **Clear:** light W .95/B .20, fill white α .10; dark W .80/B .05, fill white α .05. No saturation boost in either (Sat 1). Bleed matrix and shadow fill are identical across appearances.
- **Label vibrancy** (`vibrantColorMatrix`, `inputBackdropAware` = 1, 5×4 row-major):
  - Glass label: light `[I | −1]`, dark `[I | +0.95]`.
  - Inactive `.glass`/`.glassProminent` button label: light `[I | −0.3]`, dark `[I | +0.2]`.
  - `.glassProminent` with `controlActiveState = .key`: `[0.3125·I | +0.9375]` in both appearances (clamp unset).
  - `NSTextField` inside `NSGlassEffectView`: `vibrantColorMatrixSourceOver` with the same ±1 / +0.95 matrices.
  - [INFERENCE] With backdrop-aware vibrancy, light labels resolve to near-black and dark labels to about 0.95 white derived from the backdrop. Inactive buttons get a weaker offset (dimmed label).

## 7. Key / active state

[Runtime measurement, 26B131]

- **Glass material:** `glassBackground` inputs are **identical** in non-key, `makeKey` (still not key) and `spoofKey`, for every glass surface. SwiftUI `controlActiveState` did not change any glass input either.
- **What does change with `controlActiveState`:** the label matrix of `.glass` buttons (inactive offsets above), and **`.glassProminent`**. Inactive prominent has *no* tint layers; with `.key` it gains the tint structure from §8 and the `0.3125·I + 0.9375` label.
- **`NSVisualEffectView` `followsWindowActiveState`:** rendered *inactive* in every mode, `spoofKey` included. AppKit reads key state from somewhere the overrides do not reach. The active branch was obtained only with `state = .active` (§9).
- **Not established:** real WindowServer key-window glass. It requires app activation (focus theft), which was not done.

## 8. Tint

[Runtime measurement, 26B131]

- **Structure added by `.glassEffect(.regular.tint(.blue))`, `NSGlassEffectView.tintColor = .systemBlue`, and key-state `.glassProminent`:**
  - An `@1` group containing a `CASDFLayer` with `CASDFGradientEffect`: colors white α1, white α1, white α0 at distances [−1, 0, 10]; interpolations linear then cubic-bezier (0.60938, 0.00663; 0.47124, 0.99115); premultiplied.
  - On that layer, a `vibrantColorMatrix` with `inputBackdropAware` = 1 and clamp 1.2. Matrix = saturation 0.7 (Rec.709 weights) with bias **−0.1 light / +0.1 dark**.
  - A `CASDFFillEffect` white layer with `compositingFilter = destIn`.
- **The tint color does not appear anywhere in the model tree.** Blue and red tints produce byte-identical trees. No chromatic `CGColor`, color-matrix bias, `contentsMultiplyColor` or filter input appears; archived filter inputs were checked too. This holds for non-key and spoofed-key windows alike.
  - [INFERENCE] In this inactive-app context the tint resolves to a desaturated (0.7) ±0.1 luminance shift — the macOS "inactive window ⇒ un-accented" behavior — or the chroma is applied outside the CA model.
  - The real-key chromatic recipe is a gap.

## 9. NSVisualEffectView `.menu` / `.popover` (classic material)

[Runtime measurement, 26B131, scale 2; identical at all three sizes] Consistent with `appearance.md` §5 (that note measured at scale 1). New details: backdrop scale, tone colors, chameleon opacity.

| | menu .active L | popover .active L | menu .active D | popover .active D |
|---|---|---|---|---|
| backdrop filters (in order) | `sdrNormalize` → `gaussianBlur(inputRadius 30, normalizeEdges 1, quality default)` → `colorSaturate` | same | same (`hardEdges` 0) | same |
| `colorSaturate.inputAmount` | 2.1 | 2.0 | 2.2 | 2.0 |
| backdrop `scale` / group | .125 / `NSCGSWindowBehindWindowCaptureBackdropGroup`, windowServerAware | same | same | same |
| `fill` layer bg | (.9646, .9648, .9646) α **.72** | same rgb α **.60** | .1569 α **.70** | .1569 α **.60** |
| `tone` layer bg / compositingFilter | .93 gray / `darkenBlendMode` | .945 / darken | .125 / `lightenBlendMode` | .11 / lighten |
| `CAChameleonLayer` | "Chameleon" opacity .05 | .05 | "desktop tint" opacity .05, bg (.708, .443, .684) α 0 | same |

- **Inactive** (`followsWindowActiveState` in a non-key window, including `.withinWindow`): **no backdrop**. Opaque fill .9412 (light) / .1569 (dark); chameleon .05 (light) / .10 (dark).
- **Corners and stroke:** cornerRadius 0 and `_materialCornerRadius` 0 unless set. No border or shadow layers.

## 10. Decision-relevant takeaways

All [Runtime measurement] unless marked.

1. **One filter carries everything.** Liquid Glass on macOS is one `CABackdropLayer` with a `glassBackground` filter, plus an SDF shape and backdrop-aware label vibrancy. No CALayer borders, shadows or gradients draw the rim.
2. **Thin specular line.** The highlight inputs are a *1-device-pixel* key/fill highlight: height = 1 px, offset −1 px, angle π/2, amount .5 (regular) / .4 (clear), spread 120° / 75°.
3. **Refraction scales with the short side up to a cap.** Regular −s/2, at most −60; clear −0.65·s; height ≤ 20. Small capsules refract proportionally; large panels do not refract more. Caveat: `RefractionOpacity` is 0, so whether refraction contributes visibly in this state is unproven.
4. **Blur is small; tonal mapping does the work.** Glass blur radius is only 5 (clear grows to 10 at s ≥ 120) on a backdrop captured at .5 (≤ .25 for big regular glass). Classic menus use blur 30 at .125 capture plus saturation 2.0–2.2.
5. **Dark glass caps luminance.** MaxLuma .6 for controls, .35 for panels, with saturation 1.3 and a near-transparent black fill (α .0375). Light glass instead lifts toward white (fill α .2225, Black .40). Clear glass is far lighter on tone (fill α .10 / .05, Sat 1).
6. **No visible shadow in this context.** Drop shadow, ring shadow and SDR shadow are configured (offset (0,8), black .3, ring 8/4/5) but all opacities are 0; bleed opacity is 0; the KFH SDF overlay opacity is 0.
7. **Shape conventions.** Corners are always `continuous`; capsules have radius h/2. A macOS `.glass` button at its default size is a 24-pt-tall rounded rect with r6. `.buttonBorderShape(.roundedRectangle(radius: 16))` still produced r6 on a 300×200 glass button, while `.capsule` was honored.

## Gaps

- **Final pixels and visibility.** No screen capture was allowed. Whether inputs at opacity 0 (shadows, bleed, refraction opacity, KFH overlay) are animated in or enabled on hover/press/key, and how `glassBackground` combines its inputs, was not observed.
- **Real key / active window.** Requires app activation (focus theft) and was not performed. `spoofKey` changed nothing in the glass, and AppKit `NSVisualEffectView` ignored it.
- **Tint chroma.** `Glass.tint` / `NSGlassEffectView.tintColor` / `.glassProminent` accent never reached the CA model in this context (§8).
- **Scale vs display.** The `inputMaxHeadroom` 9999 vs 1.2 split and the overlay clamp 1 vs 1.2 split are confounded: no scale-1 screen with EDR 2.0, or scale-2 screen with EDR 6, was available.
- **Interaction states.** No hover/press/drag was performed, so `_interactionState`, flex/lift and pressed glass values are unmeasured. `.interactive()` at rest equals `.regular`.
- **Containers and adaptive state.** `GlassEffectContainer` merging and bridge layers, scroll-edge effects and toolbar/sidebar variants were not probed. Adaptive light/dark flips driven by backdrop luminance are unmeasured: backdrops were transparent, alpha-0 windows (`tracksLuma` 0), so no luma adaptation could happen.
- **Accessibility variants.** Reduce Transparency, Increase Contrast and Reduce Motion were not toggled (system settings; both read false).
- **Unread properties.** `NSViewCornerConfiguration` and `cornerRadii` were recorded only as opaque descriptions. `_path` on `NSGlassEffectView` threw `NSUnknownKeyException`.
- **Fitted formulas.** The §4 laws come from 13 sizes; thresholds between samples (for example the backdrop `scale` switch between s = 120 and 160) are not pinned exactly.
