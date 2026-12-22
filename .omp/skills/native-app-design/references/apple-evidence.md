# Apple evidence — primary sources and runtime probes behind apple-craft.md

The evidence file behind `apple-craft.md` (which synthesizes it). Scope: findings from Apple primary sources (HIG pages, WWDC25 sessions 219, 356, 310, 323, WWDC20 10175, API docs), new runtime probes, and a few community reverse-engineering write-ups. Quotes are kept short, and the rest is paraphrased. This file does not repeat what the repo already holds in `framework-catalog.md` (glass layer/filter inputs), `appearance.md` (NSVisualEffectView alphas, label/fill alphas, accent hexes), `layout-type.md` (type table, control-height table, sidebar rows, chrome metrics) or `effects.md`. Where a point overlaps, it is cross-referenced rather than restated.

**Probe environment** (every [Runtime measurement] below): macOS 27.2.1 (build 26B131), arm64. The probes are small Swift executables compiled with the Command Line Tools MacOSX SDK and run unbundled. Their windows report `_hasSolariumAppearance == true`, so they get the Liquid Glass appearance.

Source keys used below:
- **219** = [WWDC25 219 "Meet Liquid Glass"](https://developer.apple.com/videos/play/wwdc2025/219/)
- **356** = [WWDC25 356 "Get to know the new design system"](https://developer.apple.com/videos/play/wwdc2025/356/)
- **310** = [WWDC25 310 "Build an AppKit app with the new design"](https://developer.apple.com/videos/play/wwdc2025/310/)
- **323** = [WWDC25 323 "Build a SwiftUI app with the new design"](https://developer.apple.com/videos/play/wwdc2025/323/)
- **10175** = [WWDC20 10175 "The details of UI typography"](https://developer.apple.com/videos/play/wwdc2020/10175/)
- HIG pages: [Materials](https://developer.apple.com/design/human-interface-guidelines/materials), [Color](https://developer.apple.com/design/human-interface-guidelines/color), [Typography](https://developer.apple.com/design/human-interface-guidelines/typography), [Layout](https://developer.apple.com/design/human-interface-guidelines/layout), [SF Symbols](https://developer.apple.com/design/human-interface-guidelines/sf-symbols), [Motion](https://developer.apple.com/design/human-interface-guidelines/motion), [Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode), [App icons](https://developer.apple.com/design/human-interface-guidelines/app-icons)

Timestamps (mm:ss) come from Apple's transcript markup on each video page.

---

## 1. Liquid Glass anatomy

### 1.1 What it is: lensing, not scattering
- [Apple doc/video] 219 @0:43: Liquid Glass is described as "a new digital meta-material that dynamically bends and shapes light."
- [Apple doc/video] 219 @1:55–2:35: Apple says the primary way the material defines itself is "Lensing." @2:29 contrasts it with older materials: "Where as previous materials scattered light, this new set of materials dynamically bends, shapes, and concentrates light in real time." The warping of the backdrop is what separates the layers. Blur is not the main cue.
- [Apple doc/video] HIG Materials: the regular variant "blurs and adjusts the luminosity of background content to maintain legibility." Blur is still part of the material, but the WWDC framing makes it secondary to lensing.
- [Apple doc/video] 219 @2:55–3:00: glass objects don't fade in or out. They "materialize in and out" by gradually changing the amount of light bending and lensing.
- [Apple doc/video] 310 @20:11–20:30 and 323 @19:58–20:26: the material "samples content from an area larger than itself", and "glass can't directly sample other glass". This is why grouped elements must share a container (see §1.9).

### 1.2 Layers and the highlight
- [Apple doc/video] 219 @6:19–6:27: the material is "composed of a number of layers that work together." Unlike earlier materials with a fixed light or dark appearance, "each layer continuously adapts based on what's behind it."
- [Apple doc/video] 219 @10:39–11:30: the talk calls the first layer "the highlights layer". Light sources in a virtual environment produce highlights that "respond to geometry." During some interactions (lock/unlock is the example) "these lights move in space," and light travels around the edge, tracing the silhouette. On iPhone the lighting can also follow device motion. No Mac equivalent of device motion is described.
- [Apple doc/video] 219 @12:05: when touched, the material "illuminates from within". The glow starts under the finger, spreads through the element, and reaches nearby glass elements.
- [Apple doc/video] 323 @19:31: with `.interactive()`, glass reacts "by scaling, bouncing, and shimmering". 323 presents this as an iOS feature for custom controls.
- [Apple doc/video] 219 @3:38: on interaction, glass is "instantly flexing and energizing with light," with a "gel-like flexibility."
- [Apple doc/video] 219 @4:00–4:30: some elements "lift up into Liquid Glass temporarily" during interaction, for example a slider knob. The resting state stays quiet, and you can see the value through the lens. HIG Materials gives the same exception for content-layer controls: sliders and toggles "take on a Liquid Glass appearance" while active.
- [Apple doc/video] 219 @12:37: when a Mac or iPad window loses focus, the glass "shifts its appearance and visually recedes". [Runtime measurement] The non-key glass hierarchy is already in `framework-catalog.md`.

### 1.3 Adaptive shadows
- [Apple doc/video] 219 @6:35: "As text scrolls underneath, shadows become more prominent to create additional separation."
- [Apple doc/video] 219 @11:44–12:00: the element "increases the opacity of its shadow when it is over text", and lowers it over "a solid light background."
- [Apple doc/video] 219 @8:19: on large elements such as sidebars, light from nearby colorful content "reflects, scatters, and bleeds into the shadow as well". The shadow is tinted by its surroundings, not neutral black.
- Gap: Apple publishes no opacity, blur or offset numbers for glass shadows (see §5).

### 1.4 Size changes the material
- [Apple doc/video] 219 @7:02–7:19: when glass grows (for example a toolbar button morphing into a menu), it is made to look like "a thicker, more substantial material". It gets "deeper, richer shadows," "more pronounced lensing and refraction," and "a softer scattering of light."
- [Apple doc/video] HIG Color: Liquid Glass "appears more opaque in larger elements like sidebars", both for legibility over busy backgrounds and to hold richer content.
- [Apple doc/video] 219 @7:58–8:19: on large elements such as sidebars, the surface takes on the app's ambient environment ("Light from colorful content nearby can subtly spill onto its surface").
- [Apple doc/video] 356 @7:53: when a sheet is dragged up and gains focus, the glass "subtly recedes, becoming more opaque and gently growing in size."

### 1.5 Light/dark flipping depends on element size
- [Apple doc/video] 219 @15:09–15:41: small elements such as navigation bars and tab bars "flip from light to dark based on the background." Bigger elements such as menus and sidebars adapt, but "they don't flip from light to dark". Their "surface area is too big and transitions like these would be distracting."
- [Apple doc/video] 219 @15:41: symbols and glyphs on the glass flip with it, mirroring its behavior "to maximize contrast". All content on the Regular variant gets this automatically.
- [Apple doc/video] HIG Color: on small elements, symbols and text use a monochrome scheme by default. They get darker over light content and lighter over dark content.
- [Apple doc/video] 310 @2:12–2:58: AppKit toolbar glass switches light/dark "if the scrolled content is especially bright or dark". The change reaches the toolbar's content through `NSAppearance`, so existing Dark Mode work carries over.
- [Apple doc/video] 219 @6:40: "The amount of tint and the dynamic range shift" so buttons stay legible while as much content as possible shows through.
- Gap: no luminance threshold or hysteresis for the flip is published.

### 1.6 Regular vs Clear
- [Apple doc/video] 219 @13:44–14:19: there are two variants, and they "should never be mixed". Regular "works in any size, over any content and anything can be placed on top of it." Clear "does not have adaptive behaviors" and is "permanently more transparent."
- [Apple doc/video] 219 @14:19–14:33: Clear needs a dimming layer under it for legibility. For small elements, localized dimming is allowed.
- [Apple doc/video] 219 @14:50–15:05: use Clear only when all three conditions hold:
  1. it sits over media-rich content;
  2. the content layer tolerates a dimming layer;
  3. the content on top is "bold and bright."
- [Apple doc/video] HIG Materials gives the only number: over bright content, "consider adding a dark dimming layer of 35% opacity". No dimming is needed over dark content or over AVKit controls, which bring their own.
- [Apple doc/video] HIG Materials: use Regular when there is "a significant amount of text, such as alerts, sidebars, or popovers."
- [Apple doc/video] API: `NSGlassEffectView.Style` has `.regular` ("Standard glass effect style") and `.clear` ([doc](https://developer.apple.com/documentation/appkit/nsglasseffectview/style-swift.enum)). SwiftUI `glassEffect(_:in:)` defaults to `.regular` inside a `Capsule` ([doc](https://developer.apple.com/documentation/swiftui/view/glasseffect(_:in:))).
- [Runtime measurement] `NSGlassEffectView()` defaults: `cornerRadius` 8.0, `style` .regular (raw value 0), `tintColor` nil. `NSGlassEffectContainerView().spacing` defaults to 0.0.

### 1.7 Tinting rules
- [Apple doc/video] 219 @16:11–16:48: tinting is presented as a new mechanism. "Selecting a color generates a range of tones that are mapped to content brightness underneath the tinted element." Like real colored glass, the tint shifts hue, brightness and saturation with what's behind it, "without deviating too much from the intended color."
- [Apple doc/video] 219 @16:48–17:07: a solid-fill button "is completely opaque and breaks the visual character of Liquid Glass". With built-in tinting the same button looks transparent and grounded.
- [Apple doc/video] 219 @17:07–17:45: "Tinting should only be used to bring emphasis to primary elements and actions." "Avoid tinting all your elements." If you want color in the app, "do it in the content layer instead."
- [Apple doc/video] HIG Color: "Apply color sparingly to the Liquid Glass material". To emphasize a primary action, "apply color to the background rather than to symbols or text". The system puts the accent color behind prominent buttons such as Done. "Refrain from adding color to the background of multiple controls."
- [Apple doc/video] HIG Color: by default, Liquid Glass "has no inherent color, and instead takes on colors from the content directly behind it."
- [Apple doc/video] 323 @18:36–19:04: SwiftUI gives glass content "a vibrant text color that adapts". A `.tint` on glass is also vibrant, and should be used "to convey meaning and not just for visual effect."
- [Apple doc/video] 310 @3:18–3:36 and @14:19–15:52 (AppKit tint controls):
  - `NSToolbarItem.style = .prominent` tints the glass with the accent color.
  - `backgroundTintColor` sets a specific tint color.
  - The `.glass` bezel style honors `bezelColor`.
  - `tintProminence` has four values: `automatic`, `none`, `secondary` (subdued tint, used for destructive buttons), `primary`. The default button (Return) gets primary automatically.
  - On sliders, `tintProminence` controls whether the track fills, and `neutralValue` sets where the fill is anchored.
- [Apple doc/video] 310 @2:58–3:18: non-interactive toolbar items, such as titles and status text, should not sit on glass ("it almost looks like a button"). Remove the glass with `isBordered = false`.

### 1.8 Content layer vs functional layer
- [Apple doc/video] HIG Materials: Liquid Glass "forms a distinct functional layer for controls and navigation elements … that floats above the content layer." "Don't use Liquid Glass in the content layer." "Use Liquid Glass effects sparingly." "Limit these effects to the most important functional elements in your app."
- [Apple doc/video] 219 @12:55–13:28: glass is "best reserved for the navigation layer". A table view stays in the content layer. "Always avoid glass on glass."
- [Apple doc/video] 219 @13:28–13:44: for elements on top of glass, "use fills, transparency, and vibrancy" so they read as a thin overlay that belongs to the material.
- [Apple doc/video] 219 @17:45–18:06: in steady states, such as first launch, "avoid intersections between content and Liquid Glass". Reposition or scale the content instead.
- [Apple doc/video] 356 @7:03: for custom controls, "apply the material directly to the control, not its inner views."
- [Apple doc/video] 356 @8:38–8:57: remove custom bar backgrounds and borders. "Instead of relying on decoration, hierarchy should be expressed through layout and grouping."
- [Apple doc/video] 356 @7:25–7:53: modality is still a dimming layer under a sheet. For parallel tasks, the glass separation alone is enough.
- [Apple doc/video] 310 @18:21: put content inside `NSGlassEffectView.contentView`, not beside it as a sibling, so AppKit can apply its legibility treatments.

### 1.9 Grouping, merging, morphing
- [Apple doc/video] 310 @1:52–2:12: AppKit puts multiple toolbar buttons "together on one piece of glass". Segmented controls, pop-ups and search each get their own glass. Grouping follows the type of control view and can be overridden with `NSToolbarItemGroup` and spacers.
- [Apple doc/video] 356 @9:41: "be sure to not group symbols with text" because the group reads as one button. Text buttons get their own containers.
- [Apple doc/video] 356 @9:41–10:05: the primary action (Done) sits alone and tinted. On macOS it is "a prominent text button."
- [Apple doc/video] 310 @19:30–20:11: `NSGlassEffectContainerView` renders its children as one effect. Shapes "meld together based on their proximity and the value of the spacing property." The group shares one adaptive appearance, and there is "one sampling pass for the entire group" (also a performance gain).
- [Apple doc/video] SwiftUI `GlassEffectContainer` doc: "As shapes near one another, their paths start to blend into one another. The higher the spacing, the sooner blending begins." ([doc](https://developer.apple.com/documentation/swiftui/glasseffectcontainer))
- [Apple doc/video] 219 @4:34–5:11: as the app changes state, glass "dynamically morphs between the controls", keeping "a singular floating plane". A menu "simply pops open" from its button.
- [Apple doc/video] 323 @7:05–7:35 and 356 @6:48–7:03: sheets, menus, alerts, popovers and dialogs "morph out of" their source button. An action sheet now "springs from the action itself."
- [Apple doc/video] `glassEffectID` plus a namespace drives morphs between glass elements in SwiftUI (323 @20:26–20:54).

### 1.10 Scroll edge effects
- [Apple doc/video] 219 @8:57–9:33: as content scrolls under glass, the soft effect "gently dissolves the content into the background". When dark content scrolls under and the glass turns dark, the effect switches to "a subtle dimming instead."
- [Apple doc/video] 219 @9:33–10:08: the hard style is "applied uniformly across the height of the toolbar and the pinned accessory view" (for example column headers).
- [Apple doc/video] 356 @11:13–11:35: scroll edge effects replace "hard dividers with subtle blur". They "are not decorative" and "don't block or darken like overlays". They "shouldn't be used where there aren't any floating UI elements."
- [Apple doc/video] 356 @11:35–12:22 sets the rules:
  - Soft is the default.
  - "Hard is mostly used on macOS": "a stronger, more opaque boundary" for interactive text, controls without backgrounds, and pinned table headers.
  - Don't mix or stack the two styles. Use one effect per view.
  - In split views, each pane can have its own effect, but keep them the same height.
- [Apple doc/video] 310 @9:40–10:50: in AppKit, soft "progressively fades and blurs" the content, and hard "uses a more opaque backing". `NSScrollView` sizes and shapes the effect to whatever floats above it: toolbar items, titlebar accessories, and the new split-item accessories (`NSSplitViewItemAccessoryViewController`).
- [Apple doc/video] HIG Layout: don't put a solid or semi-opaque color under controls. "use a scroll edge effect to visually elevate controls above content."

### 1.11 Sidebars, inspectors, background extension
- [Apple doc/video] 310 @4:01–4:46: sidebars are "a pane of glass that floats above the window's content". Inspectors use "edge-to-edge glass that sits alongside the content." Remove legacy sidebar `NSVisualEffectView`s, because they block the glass.
- [Apple doc/video] 310 @5:27–6:55: `automaticallyAdjustsSafeAreaInsets` lets content run under the sidebar. `NSBackgroundExtensionView` (SwiftUI `backgroundExtensionEffect()`) fills the hidden area with a mirrored, blurred copy of the content instead of covering the content.
- [Apple doc/video] HIG Layout describes the same thing as an effect that will "flip and blur the image."

### 1.12 Accessibility modifiers
- [Apple doc/video] 219 @18:22–18:38:
  - Reduce Transparency makes the glass "frostier".
  - Increase Contrast makes elements "predominantly black or white" and adds "a contrasting border".
  - Reduce Motion "decreases the intensity of some effects and disables any elastic properties."

---

## 2. Geometry

### 2.1 Concentricity and the three shape types
- [Apple doc/video] 356 @3:10–3:56: there is "a quiet geometry … driven by concentricity". Radii and margins align "around a shared center." The three shape types:
  - Fixed: "fixed shapes have a constant corner radius."
  - Capsule: "a radius that's half the height of the container."
  - Concentric: "calculate their radius by subtracting padding from the parent's."
- [Apple doc/video] 356 @3:34: views are "mathematically centered when it makes sense — and subtly offset when it doesn't". Optical correction is allowed.
- [Apple doc/video] 356 @5:04–5:48: "keep an eye out for corners that feel too pinched — or flared". Nested containers, such as artwork in a card, should be concentric. Near window edges on iPad and Mac, "use a concentric shape that aligns with the window edge." On phones, use a capsule with extra margin instead.
- [Apple doc/video] 356 @6:06: "use a concentric shape with a fallback radius". The fallback applies when the component stands alone.
- [Apple doc/video] API: `ConcentricRectangle` and `Edge.Corner.Style.concentric(minimum:)`: "the corner's radius shares a center point with the container shape's corner radius, with an optional minimum radius." In SwiftUI, `.rect(corner: .containerConcentric)` (323 @17:17–17:42, [doc](https://developer.apple.com/documentation/swiftui/concentricrectangle)).
- [Apple doc/video] 310 @6:55–7:37: windows "now have a softer, more generous corner radius, which varies based on the style of window." Toolbar windows get a larger radius that wraps concentrically around the glass toolbar elements. Titlebar-only windows keep a smaller one. `NSView.LayoutRegion` provides corner-avoiding layout guides.

### 2.2 Window corner radii: measured and community values
- [Binary/private, via Community] [mansarip/mac-window-corners](https://github.com/mansarip/mac-window-corners/blob/main/macos-tahoe-window-corner-radius.md) reconstructs `-[NSThemeFrame _getCachedWindowCornerRadius]` on macOS 26.6.2 (25G83). Under the Solarium appearance it picks from a hard-coded table:

  | Window type | Radius (pt) |
  |---|---|
  | utility | 15 |
  | sheet / alert | 26 |
  | visible toolbar, unified or expanded style | 26 |
  | unifiedCompact toolbar | 20 |
  | titled, no toolbar | 16 |
  | untitled | 0 |

  User-defaults overrides are `NSConvolutionOverride1` and `NSConvolutionOverride2`. [Community] [lapcatsoftware 2026-03](https://lapcatsoftware.com/articles/2026/3/1.html) also reports that Tahoe radii are not uniform.
- [Runtime measurement] On macOS 27.2.1, private `-[NSWindow _cornerRadius]` returned 16.0 for every titled window probed: no toolbar, unified, unifiedCompact, expanded and preference toolbars (toolbar visible with one item), a utility `NSPanel`, and a HUD panel. Borderless returned 0. Method: a probe app with `.regular` activation policy read the value 1 s after `makeKeyAndOrderFront`.
  - [INFERENCE] macOS 27 appears to have dropped 26.x's per-style table in favor of a uniform 16 pt. `layout-type.md` §9 already says "macOS 27 window corners are 16".
  - Not probed: sheets and alerts.

### 2.3 Control sizes and shapes (Tahoe)
- [Apple doc/video] 356 @4:19–4:39 and 310 @13:17: on macOS, mini, small and medium controls "continue using rounded rectangles". Large and the new extra-large "round out into a capsule shape."
- [Apple doc/video] 356 @4:19: capsules in "dense desktop environments … are best used for standout actions."
- [Apple doc/video] 310 @12:18: mini/small/medium are "now slightly taller". `prefersCompactControlSizeMetrics` (inherited down the view tree) restores the pre-Tahoe sizes. Don't hard-code control heights.
- [Apple doc/video] 310 @13:38–13:59: `borderShape` overrides the shape of buttons, pop-ups and segmented controls (for example, capsule controls inside a capsule callout bar, for concentricity).
- [Runtime measurement] `NSButton` (push) `fittingSize` heights by control size:

  | Size | mini | small | regular | large | extraLarge |
  |---|---|---|---|---|---|
  | Height (pt) | 16 | 20 | 24 | 28 | 36 |

  `NSPopUpButton` and `NSSegmentedControl` heights are identical. `NSTextField` is 19/22/24/24. `NSSwitch` scales with control size at 2.25:1: 36×16, 44×20, 54×24, 64×28, 80×36 (apple-practices §17; an earlier read of 54×24 at every size measured before `controlSize` took effect). `NSFont.systemFontSize(for:)` is 9/11/13/13 (and 13 for extraLarge). This matches `layout-type.md` §7.
  - A `prefersCompactControlSizeMetrics` probe on an unattached view returned *larger* fitting sizes. The probe is unreliable and was discarded.
- [Runtime measurement] `NSButton.borderShape` defaults to `.automatic` (raw value 0), and `tintProminence` to `.automatic` (0).

### 2.4 Continuous corners
- [Apple doc/video] SwiftUI `RoundedCornerStyle.continuous` is documented as "Continuous curvature rounded rect corners" ([doc](https://developer.apple.com/documentation/swiftui/roundedcornerstyle/continuous)). `CALayer.cornerCurve` / `CALayerCornerCurve.continuous` exist with no prose description ([doc](https://developer.apple.com/documentation/quartzcore/calayercornercurve)).
- [Apple doc/video] HIG App icons: the system masks icons "to produce rounded corners that precisely match the curvature of other rounded interface elements throughout the system and the bezel of the physical device."
- [Runtime measurement] A `CALayer` default has `cornerCurve` = `circular`, so continuous must be opted into. Method: rendered a 1000×1000 layer with `cornerRadius` r into an 8-bit alpha bitmap and scanned it.
  - The continuous corner passes through the same 45° point as a circular one: diagonal inset 29 px at r=100, 58 vs 59 px at r=200. The circle predicts r(1−1/√2) = 29.3 px.
  - It starts leaving the straight edge further out. The last pixel with alpha < 255 on the edge row sits at 1.45 r for continuous (r=200) and exactly 1.00 r for circular.
  - The tail of the curve is sub-pixel, so 1.45 is a lower bound on the true tangent point.
- [Community] [Liam Rosenfeld, "My Quest for the Apple Icon Shape"](https://liamrosenfeld.com/posts/apple_icon_quest) reverse-engineered the iOS `UIBezierPath(roundedRect:)` continuous corner from path dumps.
  - Each point depends only on r. The straight edge ends at **1.528665 r** from the corner.
  - Each corner is three cubic segments: two easing transitions joined by a circular-ish middle. One intermediate on-curve point sits at (0.63149 r, 0.07491 r). The full constant set is in the article.
  - This agrees with the ≥1.45 r runtime bound above.
- [Community] [Figma, "Desperately seeking squircles" (2018)](https://www.figma.com/blog/desperately-seeking-squircles):
  - Rounded squares have discontinuous curvature, and squircles have continuous curvature.
  - Superellipse n≈5 looks close to iOS 7+ but isn't exact.
  - "the iOS corner only uses three" Bézier curves per corner.
  - Figma's model ramps curvature up and down around a circular arc, with a smoothing parameter ξ ∈ [0,1].
- [Community] [Figma Help](https://help.figma.com/hc/en-us/articles/360050986854-Adjust-corner-radius-and-smoothing): the "iOS" button sets corner smoothing "to 60%, the default for iOS." This is Figma's approximation, not an Apple constant.

### 2.5 Spacing and margins
- [Apple doc/video] HIG Layout: group related items with "negative space, container shapes, or separator lines". Align elements and use indentation for hierarchy. Respect system safe areas, margins and layout guides. Extend full-screen backgrounds under sidebars, toolbars and tab bars.
- [Apple doc/video] 310 @8:15: `NSView.LayoutRegion` exposes the safe area and the standard-margins area, each with optional horizontal or vertical corner adaptation.
- Gap: the current HIG Layout page gives no numeric macOS margins. The 8/12/20 values and AppKit standard spacing are already measured in `layout-type.md` §6.

---

## 3. Typography

### 3.1 Optical sizes and the `opsz` axis
- [Apple doc/video] 10175 @1:47: "We designed SF Text for small sizes below 20 points and SF Display for 20 points and above." The two optical sizes differ in letter spacing and detail (@2:00).
- [Apple doc/video] 10175 @6:20–7:10: with variable fonts, a single font adapts "without you having to switch between Text and Display."
- [Apple doc/video] HIG Typography: the system fonts "support dynamic optical sizes, which merge discrete optical sizes (like Text and Display) and weights into a single, continuous design". Discrete Text/Display cuts are only needed in tools without variable-font support.
- [Runtime measurement] The system font (`.SFNS`) exposes four variation axes:

  | Axis | Range | Default | Notes |
  |---|---|---|---|
  | Width `wdth` | 30–150 | 100 | |
  | Optical Size `opsz` | **17–96** | 28 | |
  | `GRAD` | 400–1000 | 400 | hidden |
  | Weight `wght` | 1–1000 | 400 | |

- [Runtime measurement] `CTFontCopyVariation` on `NSFont.systemFont(ofSize:)`:
  - opsz is **17** for every size from 9 to 17 pt (so all macOS UI text uses the smallest optical master).
  - Above 17, opsz equals the point size (19→19, 20→20, 22→22, 24→24, 34→34).
  - The old 20 pt Text/Display switch is now a continuum starting at 17.
- [Apple doc/video] HIG: "In a running app, the system font dynamically adjusts tracking at every point size". Tracking only needs manual adjustment in mockups.
- [Apple doc/video] 10175 @9:55–10:16 defines tracking as compensating the designed side bearings by size. @11:59: a font "can actually contain multiple tracking tables", including tight tables used by `allowsDefaultTighteningForTruncation`.

### 3.2 Tracking table (HIG, SF Pro), 9–34 pt
- [Apple doc/video] HIG Typography lists separate macOS and iOS tables for SF Pro. They are **identical**: a diff of the tables found only the points column swapped at 52/53 pt. Units are 1/1000 em, with points in parentheses.

  | pt | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 | 17 | 18 |
  |---|---|---|---|---|---|---|---|---|---|---|
  | em/1000 | +19 | +12 | +6 | 0 | −6 | −11 | −16 | −20 | −26 | −25 |
  | pt | +.17 | +.12 | +.06 | 0 | −.08 | −.15 | −.23 | −.31 | −.43 | −.44 |

  | pt | 19 | 20 | 21 | 22 | 23 | 24 | 25 | 26 | 28 | 30 | 32 | 34 |
  |---|---|---|---|---|---|---|---|---|---|---|---|---|
  | em/1000 | −24 | −23 | −18 | −12 | −4 | +3 | +6 | +8 | +14 | +14 | +13 | +12 |
  | pt | −.45 | −.45 | −.36 | −.26 | −.10 | +.07 | +.15 | +.22 | +.38 | +.40 | +.41 | +.40 |

  - Tracking is most negative around 17–20 pt and turns **positive again from 24 pt**. This reflects the Display optical design's tighter spacing, which is baked into the glyphs.
  - At ≥80 pt tracking is 0.
- [Apple doc/video] The same HIG page has a New York table: +20 at 9, 0 at 15, −10 at 20, −14 at 34.
- [Runtime measurement] The runtime matches the HIG table. Method: CoreText width of 20 "n" glyphs per em at fixed opsz 17, compared with 12 pt:

  | Size | 9 | 11 | 13 | 15 | 17 |
  |---|---|---|---|---|---|
  | Measured (em/1000) | +18.6 | +5.9 | −5.9 | −15.6 | −25.4 |
  | HIG (em/1000) | +19 | +6 | −6 | −16 | −26 |

  - So the trak table is applied by default.
  - Setting `kCTTrackingAttributeName: 0` did not change the width (0 = system default tracking).

### 3.3 Sizes, styles, weight, leading
- [Apple doc/video] HIG Typography: macOS default text size is **13 pt** and the minimum is **10 pt**. iOS is 17/11.
- [Apple doc/video] HIG macOS built-in text styles (size/line height, weight, emphasized weight):

  | Style | Size/line (pt) | Weight | Emphasized |
  |---|---|---|---|
  | Large Title | 26/32 | Regular | Bold |
  | Title 1 | 22/26 | Regular | Bold |
  | Title 2 | 17/22 | Regular | Bold |
  | Title 3 | 15/20 | Regular | Semibold |
  | Headline | 13/16 | **Bold** | Heavy |
  | Body | 13/16 | Regular | Semibold |
  | Callout | 12/15 | Regular | Semibold |
  | Subheadline | 11/14 | Regular | Semibold |
  | Footnote | 10/13 | Regular | Semibold |
  | Caption 1 | 10/13 | Regular | Medium |
  | Caption 2 | 10/13 | Medium | Semibold |

  macOS has no Dynamic Type. (`layout-type.md` §1 holds the same table.)
- [Runtime measurement] `NSFont.preferredFont(forTextStyle:)` returns exactly these sizes and weights. `NSLayoutManager.defaultLineHeight` gives 32/26/22/20/16/16/15/14/13/13/13, matching the HIG line heights. Font metrics:
  - Ascender/descender at 13 pt: 12.568 / −2.742, with leading 0.689.
  - Large Title (26 pt) ascender: 25.137.
- [Runtime measurement] AppKit dynamic font variants:

  | Variant | Font | Size (pt) |
  |---|---|---|
  | `menuFont` | `.AppleSystemUIFont` | 13 |
  | `menuBarFont` | `.AppleSystemUIFont` | 13 |
  | `messageFont` | `.AppleSystemUIFont` | 13 |
  | `titleBarFont` | `.AppleSystemUIFaceHeadline` | 13 (a bold face) |
  | `toolTipsFont` | `.AppleSystemUIFont` | 11 |
  | `paletteFont` | `.AppleSystemUIFont` | 11 |
  | `controlContentFont` | `.AppleSystemUIFont` | 12 |
  | `labelFont` | `.AppleSystemUIFont` | 10 |
  | `userFixedPitchFont` | Menlo-Regular | 11 |

  Also `systemFontSize` 13, `smallSystemFontSize` 11, `labelFontSize` 10.
- [Apple doc/video] HIG: "avoid light font weights". Prefer Regular, Medium, Semibold or Bold, and avoid Ultralight, Thin and Light, especially at small sizes.
- [Apple doc/video] 356 @2:45: typography in the new system is "now bolder and left-aligned" in alerts and onboarding.
- [Apple doc/video] 10175 @19:02: "tight leading decreases the line height by two points, while loose leading increases the line spacing by two points" (iOS and macOS).

### 3.4 Mono vs proportional in Apple's apps
- [Apple doc/video] HIG lists `userFixedPitchFont` as "Monospaced document text". SF Mono is part of the SF family.
- [Runtime measurement] Terminal's bundled `Initial Settings/Basic.terminal` sets the default profile font to **`SFMonoTerminal-Regular` at 11.0 pt**. The Terminal binary also references "SF Mono" and "SF Mono Terminal".
- [Binary/private] Selectors found with `strings` in system app binaries on 27.2.1:

  | App | Font selectors referenced |
  |---|---|
  | Activity Monitor | `monospacedDigitSystemFontOfSize:weight:` (ivars `_regularMonospacedDigitFont`, `_smallMonospacedDigitFont`), also `monospacedSystemFontOfSize:weight:` |
  | Finder | `_monospacedDigitsCellViewFont` |
  | Disk Utility | both selectors |
  | Console | `monospacedSystemFontOfSize:weight:` only |
  | System Information | `monospacedSystemFontOfSize:weight:` only |

  - [INFERENCE] Numeric columns in Activity Monitor, Finder and Disk Utility use SF Pro with tabular digits, not SF Mono. Console and System Information use the monospaced system font (SF Mono) in some views, presumably log text and raw values. Which views use which was not observed.
- [Runtime measurement] `NSFont.monospacedDigitSystemFont(ofSize:13, weight:.regular)` is `.SFNS-Regular` plus a feature setting of type 6 (kNumberSpacing), selector 0 (monospaced numbers). It is the same face with tabular figures. `monospacedSystemFont` returns `.AppleSystemUIFontMonospaced-Regular` (SF Mono).
- [Apple doc/video] `monospacedDigit()` "Modifies the fonts of all child views to use fixed-width digits, if possible, while leaving other characters proportionally spaced" ([doc](https://developer.apple.com/documentation/swiftui/view/monospaceddigit())).
- Gap: Xcode isn't installed (Command Line Tools only), so the Xcode editor font, the commit-ID font, and the Finder path bar/Get Info faces were not observed.

---

## 4. Color and vibrancy

- [Apple doc/video] HIG Materials (iOS): labels have vibrancy levels `label`, `secondaryLabel`, `tertiaryLabel` and `quaternaryLabel`. Fills have `fill`, `secondaryFill` and `tertiaryFill`. Separators have one level. The level name gives relative contrast, with the default highest. "avoid using quaternary on top of the thin and ultraThin materials."
- [Apple doc/video] HIG Materials (macOS): the system offers "vibrant versions of all" system colors. "Choose when to allow vibrancy in custom views". There are two blending modes, behind-window and within-window.
- [Apple doc/video] HIG Materials: "Help ensure legibility by using vibrant colors on top of materials." Pick materials by semantic use, not by "the apparent color it imparts".
- [Apple doc/video] HIG Color (macOS) defines, for example:
  - `labelColor`: "The text of a label containing primary content."
  - `quaternaryLabelColor`: "watermark text".
  - `highlightColor`: "The virtual light source onscreen."
  - Don't repurpose semantics, for example by using separator as text color.
- [Runtime measurement] Label and fill alphas per mode are already in `appearance.md` §1.
- [Apple doc/video] How text on glass gets its color:
  - Small glass is monochrome and flips with luminance (§1.5).
  - SwiftUI applies "a vibrant text color that adapts" (323 @18:36).
  - Toolbar flips propagate through `NSAppearance` (310 @2:36).
  - [Runtime measurement] `vibrantColorMatrix` filters in the glass hierarchy are already in `appearance.md` §5 and `framework-catalog.md`.
- [Apple doc/video] Accent usage: put color on the *background* of the single primary action. In colorful apps, prefer monochrome toolbars, or an accent "with sufficient visual differentiation". In mostly monochrome apps, the brand color works well as the accent (HIG Color).
- [Apple doc/video] 356 @2:18–2:45: system colors were "adjusted in subtle but meaningful ways across Light, Dark and Increased Contrast" to suit Liquid Glass and "improving hue differentiation". The June 9 2025 HIG change log records "Updated system color values".
- [Apple doc/video] HIG Dark Mode (macOS): with the graphite accent, window backgrounds "pick up color from the current desktop picture" (desktop tinting). "Include some transparency in custom component backgrounds" so they participate.

---

## 5. Shadows and depth

- [Apple doc/video] The only Apple guidance on glass shadows is behavioral:
  - more opaque over text, less over light solid backgrounds (219 @11:44);
  - deeper and richer on larger glass (219 @7:02);
  - tinted by nearby color on sidebars (219 @8:19).
- [Apple doc/video] HIG Dark Mode: there are two background sets, "base and elevated". "The base colors are dimmer … the elevated colors are brighter", and elevation switches automatically for popovers and sheets. `appearance.md` §2 holds the measured macOS semantic hexes.
- [Apple doc/video] `NSShadow` doc: positive offsets extend "down and to the right from the user's perspective". The offset is in user space and unaffected by the CTM. Blur radius 0 means no blur.
- [Runtime measurement] Defaults:
  - `NSShadow()`: `shadowOffset` (0,0), `shadowBlurRadius` 0, `shadowColor` black at alpha **0.333** (1/3).
  - `CALayer`: `shadowOpacity` 0, `shadowOffset` (0,−3), `shadowRadius` 3.
- [Apple doc/video] HIG App icons: don't bake in "specular highlights, drop shadows between layers, beveled edges, blurs, glows". The system applies these dynamically to icon layers.
- Gap: no Apple-published numbers for window, menu, popover or glass shadow geometry. The window shadow comes from WindowServer (private), and no runtime read of it was attempted.

---

## 6. SF Symbols

- [Apple doc/video] HIG SF Symbols: "Each of the nine symbol weights — from ultralight to black — corresponds to a weight of the San Francisco system font", for "precise weight matching between symbols and adjacent text."
- [Apple doc/video] There are three scales (small, medium (the default), large), "defined relative to the cap height of the San Francisco system font." A scale "lets you adjust a symbol's emphasis compared to adjacent text, without disrupting the weight matching with text that uses the same point size."
- [Apple doc/video] Rendering modes:
  - Monochrome: one color.
  - Hierarchical: one color with per-layer opacity.
  - Palette: one color per layer. With two colors for a three-level symbol, the secondary and tertiary layers share a color.
  - Multicolor: intrinsic colors that carry meaning, for example the leaf is green and `trash.slash` is red.
  - Use system colors so symbols adapt "to accessibility accommodations and appearance modes like vibrancy and Dark Mode."
- [Apple doc/video] "Use variable color to communicate change — don't use it to communicate depth". Hierarchical mode is for depth.
- [Apple doc/video] The outline variant "works well in toolbars, lists, and other places where you display a symbol alongside text". The outline style resembles text.
- [Apple doc/video] Custom symbols can use negative side margins "to aid optical horizontal alignment" (for example, badged folders).
- [Apple doc/video] 356 @15:19–16:10:
  - Bars and menus now rely more on symbols.
  - In menus, use a symbol once to introduce a group of related actions and "let text do the rest".
  - The HIG Icons page lists preferred glyphs for common actions.
- [Apple doc/video] 310 @16:54–17:13: macOS menus now show icons that form "a single column that's easy to scan".
- Gap: the HIG does not spell out baseline/cap-height alignment math beyond "scales relative to cap height". `layout-type.md` §10 holds repo measurements.

---

## 7. Motion

- [Runtime measurement / SDK] SwiftUICore `.swiftinterface` (CLT SDK on 27.2.1) gives the preset implementations:

  | Preset | Duration (s) | Bounce |
  |---|---|---|
  | `Spring.smooth` | 0.5 | `extraBounce` (default 0) |
  | `Spring.snappy` | 0.5 | `0.15 + extraBounce` |
  | `Spring.bouncy` | 0.5 | `0.3 + extraBounce` |

  - `Spring(duration:bounce:)` defaults to 0.5 / 0.0, and `Animation.spring(duration:bounce:blendDuration:)` to 0.5 / 0.0 / 0.
  - `interactiveSpring` defaults to response 0.15, dampingFraction 0.86, blendDuration 0.25.
- [Apple doc/video] `Animation.default` is a spring with response **0.55**, dampingFraction **1.0** and blendDuration 0. It is critically damped with no overshoot ([doc](https://developer.apple.com/documentation/swiftui/animation/default)). Before iOS 17 / macOS 14 it was `easeInOut`.
- [Apple doc/video] Doc wording for the presets: smooth is "no bounce", snappy is a "small amount of bounce that feels more snappy", and bouncy is a "higher amount of bounce".
- [Apple doc/video] Glass motion as Apple describes it (no numbers):
  - materializes by modulating lensing (219 @3:00);
  - flexes and energizes with light on touch, gel-like (219 @3:38);
  - morphs between control sets on one floating plane (219 @4:34);
  - menus "pop open" in place (219 @5:11);
  - presentations morph out of their source (323 @7:05);
  - interactive glass scales, bounces and shimmers (323 @19:31);
  - Reduce Motion removes the elasticity (219 @18:38).
- [Apple doc/video] HIG Motion:
  - "Aim for brevity and precision in feedback animations."
  - "generally avoid adding motion to UI interactions that occur frequently."
  - "Let people cancel motion."
  - The Sept 9 2025 change log entry is "Added guidance for Liquid Glass".
- Gap: no published durations or spring parameters for the glass morph or materialize effects. `framework-catalog.md` holds the private initialized defaults.

---

## 8. Community reverse-engineering of the optics (none of this is Apple's recipe)

### 8.1 kube.io: "Liquid Glass in the Browser: Refraction with CSS and SVG" (2025-10-04)
[Community] [kube.io](https://kube.io/blog/liquid-glass-css-svg/)
- **Model.** Light comes in along the view direction. The glass has a flat top and a curved "bezel" band of width *w* at the edge. Snell's law with n₁=1 (air) and n₂=1.5 (glass) bends each ray at the bezel surface, and the ray's horizontal offset after traveling the glass thickness is the displacement.
- **Surface height functions.** *x* runs from 0 at the outer edge to 1 at the inner end of the bezel.
  - Convex circle: y = √(1−(1−x)²).
  - Convex squircle: y = ⁴√(1−(1−x)⁴). The author says this is the one Apple favors: the transition from flat to curved is softer, and the bezel looks optically thinner.
  - Concave: the complement of convex.
  - "Lip": a smootherstep mix of convex and concave, giving a raised rim with a dip in the middle.
- **Normals.** Take the numeric derivative of the height (central difference, δ=0.001) and rotate it −90°: n = (−dy/dx, 1).
- **Which profiles keep samples inside.** Convex profiles keep displaced samples inside the shape. Concave profiles push samples outside, which would require sampling beyond the element. The author says Apple seems to use convex profiles everywhere except the Switch.
- **Displacement field.**
  - Displacement magnitude depends only on distance from the border, so it is computed once along one radius and swept around the shape along the border normal.
  - Vectors are normalized by the maximum displacement and encoded into the R (x) and G (y) channels, with 128 meaning zero. That map drives `<feDisplacementMap scale=maxDisplacementPx>`.
  - The filter is applied through `backdrop-filter: url(#filter)`, which only Chrome supports.
- **Specular.** The author describes it as "a simple rim light effect", with intensity depending on the angle between the surface normal and a fixed light direction (demo default −60°). It is composited over the refraction with `feBlend`.
- **Demo parameters per component (author's tuning):**

  | Component | Specular opacity | Specular saturation | Refraction | Blur | Bezel |
  |---|---|---|---|---|---|
  | Search box | 0.20 | 4 | 0.70 | 1.0 | |
  | Switch | 0.50 | 6 | | 0.2 | lip |
  | Slider | 0.40 | | | | convex |

  The magnifier uses two displacement maps: the edge plus a stronger zoom.

### 8.2 Imad Rahmoune: "How Apple's Liquid Glass (probably) works"
[Community] [imadrahmoune.com/liquid-glass](https://imadrahmoune.com/liquid-glass/). The author has no Apple device, so this is an approximation.
- The shape is a rounded-rect SDF.
- The fake 3D normal combines the screen-space SDF gradient (x, y) with a z component based on how close the pixel is to the edge.
- Refraction uses Snell's law with IOR 1.52 for glass. Fresnel is mentioned, but reflection and refraction are mixed by an arbitrary factor.
- Shapes merge with Inigo Quilez's smooth-minimum.
- Chromatic aberration comes from offset R and B sample coordinates.

### 8.3 AmirHossein Aghajari: "Liquid Glass: The iOS Effect, Explained" (2025-11-24)
[Community] [aghajari.com](https://aghajari.com/publications/liquid-glass)
- The pipeline:
  1. background sample;
  2. rounded-rect SDF mask;
  3. lens distortion;
  4. edge-only chromatic aberration (RGB split near steep edges);
  5. distance-aware Gaussian blur.
- The lens distortion is `distortion = 1 − √(1 − d²)`, a quarter-circle profile, with d the normalized distance from the center toward the edge. The offset is zero at the center and grows toward the edge.
- Blur radius is full strength at the center and half strength at the edge.

### 8.4 What these models share, and where they part from Apple's description
- [INFERENCE]
  - All three put displacement in an edge band and leave the interior nearly undistorted.
  - All three use a convex height profile.
  - All three treat the specular as a rim term that depends on a fixed light direction.
  - Chromatic dispersion is the community's addition. Apple's sessions never mention it.
- None of them models Apple's described adaptive layers:
  - the luminance-driven tint and dynamic-range shift;
  - shadow opacity that tracks the content beneath;
  - thicker material with softer scattering at larger sizes;
  - the light/dark flip.
- Apple's private glass inputs are in `framework-catalog.md`. Treat these community models as visual approximations only.

---

## Gaps

1. **Glass numbers.** Apple publishes no numbers for:
   - lens/bezel width or refractive index;
   - blur radius, specular intensity or light direction;
   - shadow opacity/blur and its over-text vs over-light range;
   - the luminance threshold or hysteresis of the light/dark flip;
   - the size at which glass starts behaving as "large";
   - morph/materialize timing.

   The only numeric Apple guidance found is the 35% dimming layer for Clear glass over bright content.
2. **Shadows.** No Apple or measured geometry for macOS 26/27 window, menu, popover or sheet shadows (WindowServer is private), and no measured glass shadow ramp.
3. **Window radii on 27.x.** The probe measured a uniform 16 pt, but sheets and alerts were not probed. The 26.x table (26/20/16/15) comes from community disassembly of 26.6.2. Whether 27 deliberately made the radius uniform is unconfirmed.
4. **Continuous corner.** Apple documents only "continuous curvature". The 1.528665 r extent and the 3-Bézier structure are community reverse-engineering of iOS `UIBezierPath`. The 27.2.1 runtime check is antialiasing-limited (≥1.45 r) and confirms only the matching 45° apex and the longer tangent run. The macOS `CALayer` continuous path constants were not extracted.
5. **Mono usage.** Not observed: Xcode editor/commit-ID fonts (Xcode not installed), the Finder path bar and Get Info faces, and Console/System Information views beyond binary selector references. App binaries show tabular-digit SF Pro in Activity Monitor, Finder and Disk Utility, and SF Mono in Terminal's default profile, but which views use which face is an inference.
6. **Compact metrics.** The `prefersCompactControlSizeMetrics` probe gave implausible results (unattached view) and was discarded. The heights are unmeasured here.
7. **SF Symbols alignment.** Beyond "scales relative to cap height" and negative side margins, Apple gives no published vertical-alignment offsets for symbols next to text.
8. **Video-only details.** The highlight movement (lights travelling around the silhouette) and the "illuminates from within" glow are described in 219 but not specified. No Mac input equivalent (pointer/hover) is described for the light movement.
