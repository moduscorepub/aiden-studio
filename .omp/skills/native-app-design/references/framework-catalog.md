# Effects catalog — animations and small interaction details

Use this inventory to discover mechanisms before choosing a Aiden recipe. It catalogs the named effect families and relevant control-detail surfaces recovered from **macOS 27.0 build 26A428**, the local MacOSX SDK, and SwiftUI/SwiftUICore/Symbols/DesignLibrary binaries. The Symbols family/variant list is exhaustive for the inspected interface; the rest groups systematically inspected API/export families rather than claiming every private branch or Apple-app choreography. Custom animations and shaders make the set of possible effects open-ended.

**Evidence:** **API** = declared surface/inline defaults, not demonstrated visuals; **Runtime** = executed object/layer/layout probe, not necessarily a visible animation; **Binary** = recovered default/logic; **Symbol** = name/signature only, with implied visual purpose **[INFERENCE]**. **Recorded** and **House/community** are separate at the end. Private presence in a Mac binary does not imply public or native-Mac support. Use the platform notes; neither API availability nor a dormant filter parameter guarantees perceptible output. Nothing here adds that capability to Aiden's renderer.

Read touches for house choreography and verified spring equations, appearance for color/material contexts, and layout-type for metrics. Do not copy private APIs into shipping code or turn native filter inputs into CSS pixel values.

Contents: Timing: acceleration, elasticity, and retargeting · Scheduling, composition, completion, and custom animated values · Choreography: phase sequences, keyframe tracks, and clocks · Structural entry/exit: fades, displacement, scale, blur · Shared geometry and navigation (native Mac versus other platforms) · SF Symbol effects — every family and modifier in Symbols · Text, numbers and content changes · Visual building blocks · Scroll, edges and momentum · Hover, pointer, focus and direct manipulation · Feedback and accessibility adaptations · Public glass/material surface · Private glass transitions, matching and geometry · Flex interaction and pointer/press state · Private glass recipe vocabulary · Native material primitives and observed filter configuration · Public control microdetails · Private control details (DesignLibrary unless qualified) · App choreography versus framework vocabulary

## Sources and scope

**C**, **U**, **S** mean the arm64e macOS `.swiftinterface` for **SwiftUICore**, **SwiftUI**, **Symbols**, respectively, under `$SDK/System/Library/Frameworks/NAME.framework/Modules/NAME.swiftmodule/`, where `xcrun --show-sdk-path` gives `$SDK`. C has 27,574 physical lines, U 34,178, S 637. Coordinates such as C:20439 refer to this SDK snapshot, not a stable API locator; retain symbol names when rechecking another SDK.

**CE**, **UE**, **DE** mean the complete demangled `dyld_info -exports` listings of SwiftUICore, SwiftUI and DesignLibrary on this build (52,205 / 21,136 / 2,303 lines including headers). Full files were consumed, not a truncated grep preview. **GR** is the executed glass-object reflection probe; **CR** is the executed SwiftUI control/layout/filter probe in a non-key, unshown DarkAqua window at backing scale 1. **B1/B2** are loaded default-getter disassembly plus field-offset/constant-pool reads; **B3** adds translation-kick and pulse/bridge getter mappings. Those evidence labels describe the research method, not distributed SDK files.

Image UUIDs: SwiftUICore `641D6FF5-405D-3C0B-9F98-2D8524FC484B`; SwiftUI `D3349306-583A-30D3-AFC7-A64E41430375`; Symbols `47648921-ACD3-3391-9CD7-439F935A548E`; DesignLibrary `4DCA3BC0-8A31-3E48-A3E1-AF7F6D4C57B6`. Loaded addresses in binary evidence are boot/slide-specific; resolve named getters again after reboot. No active-window animation, physical haptic delivery or complete shader reconstruction is claimed.

Availability shorthand in the motion tables (minimum versions):

- **A**: macOS 10.15 / iOS 13 / tvOS 13 / watchOS 6.
- **B**: macOS 11 / iOS 14 / tvOS 14 / watchOS 7.
- **C12**: macOS 12 / iOS 15 / tvOS 15 / watchOS 8.
- **D13**: macOS 13 / iOS 16 / tvOS 16 / watchOS 9.
- **E14**: macOS 14 / iOS 17 / tvOS 17 / watchOS 10.
- **F15**: macOS 15 / iOS 18 / tvOS 18 / watchOS 11 / visionOS 2.
- **G26** / **H27**: all five platforms version 26 / 27.
- **E14+V1**: E14 plus explicit visionOS 1 declaration.
Older C declarations commonly use `*` rather than an explicit visionOS version; shorthand preserves their explicit availability rather than inventing a visionOS introduction. `@_originallyDefinedIn` records module migration, **not** API introduction. In particular some familiar animation factories/macros are back-deployed to A in this interface even though commonly associated with much newer SDK releases.


## Timing: acceleration, elasticity, and retargeting

| Evidence | API vocabulary and meaningful knobs | Availability; source |
|---|---|---|
| API | `Animation.default`: system default animation selection; declaration alone does not expose its curve/duration. | A; C1625–1632 |
| API | `Animation.easeInOut`, `easeIn`, `easeOut`, `linear`: constant/accelerating/decelerating timing; each has a property form and `duration:` factory. `timingCurve(p1x,p1y,p2x,p2y,duration: 0.35)` supplies cubic Bézier controls. | A; C18870–18893 |
| API | `UnitCurve.bezier(startControlPoint:endControlPoint:)`; `linear`, `easeIn`, `easeOut`, `easeInOut`, `circularEaseIn`, `circularEaseOut`, `circularEaseInOut`; `value(at:)`, `velocity(at:)`, `inverse`. `easeInEaseOut` is a deprecated spelling, not an additional effect. `Animation.timingCurve(UnitCurve,duration:)` adapts these curves. | E14; C3543–3594 |
| API | `Animation.spring(duration: 0.5,bounce: 0,blendDuration: 0)` and `.spring`; alternative `spring(response: 0.5,dampingFraction: 0.825,blendDuration: 0)` parametrization. Elastic response with a blend-duration knob. Do not equate the two overloads' literal defaults. | A as declared here; C16783–16798 |
| API | `Animation.interactiveSpring` and `interactiveSpring(response: 0.15,dampingFraction: 0.86,blendDuration: 0.25)`; alternative `interactiveSpring(duration: 0.15,extraBounce: 0,blendDuration: 0.25)`, whose inline implementation uses `bounce: 0.15 + extraBounce`. | A as declared here; C16783–16807 |
| API | `Animation.smooth`, `snappy`, `bouncy`, each with `duration: 0.5,extraBounce: 0` factory. Inline implementations use base bounce 0 / 0.15 / 0.3, respectively. | A as declared here; C16783–16825 |
| API | `Animation.interpolatingSpring(mass: 1,stiffness:,damping:,initialVelocity: 0)`; `interpolatingSpring(duration: 0.5,bounce: 0,initialVelocity: 0)` and property form. Explicit initial-velocity spring interpolation. | A as declared here; C13685–13703 |
| API | `Spring` physical model: `init(duration: 0.5,bounce: 0)`; `init(response:dampingRatio:)`; `init(mass: 1,stiffness:damping:allowOverDamping: false)`; `init(settlingDuration:dampingRatio:epsilon: 0.001)`. Readable `duration`, `bounce`, `response`, `dampingRatio`, `mass`, `stiffness`, `damping`, `settlingDuration`. | E14; C3785–3858 |
| API | `Spring.smooth`, `.snappy`, `.bouncy`, property and `duration: 0.5,extraBounce: 0` factories; same inline bounce bases 0 / 0.15 / 0.3. `Animation.spring(Spring,blendDuration: 0)` and `interpolatingSpring(Spring,initialVelocity: 0)` use an explicit model. | E14; C3876–3909 |
| API | `Spring.value`, `velocity`, `force`, `settlingDuration`: vector `target:` forms with initial velocity; animatable `fromValue:toValue:` forms. `update(value:velocity:target:deltaTime:)` advances a vector state. Useful for sampled physics or a changed target; this interface exposes no separate public `retarget(...)` API. | E14; C3850–3874 |
| API | `CustomAnimation.animate(value:time:context:) -> V?`, `velocity(...) -> V?`, `shouldMerge(previous:value:time:context:) -> Bool`; default implementations for the latter two. `Animation(customAnimation)` type-erases it; `Animation.base`, `animate`, `velocity`, `shouldMerge` expose the corresponding model operations. These are the explicit custom interpolation/velocity/retarget-merge hooks, not another preset curve. | E14; C19840–19859, 24673–24700 |
| API | `AnimationContext.state`, `isLogicallyComplete`, `environment`, `withState`; keyed `AnimationState` storage and `AnimationStateKey.defaultValue` support per-animation state/custom completion. | E14; C17425–17460, 20106–20134 |

## Scheduling, composition, completion, and custom animated values

| Evidence | API vocabulary and meaningful knobs | Availability; source |
|---|---|---|
| API | `Animation.delay(_:)`, `speed(_:)`, `repeatCount(_:autoreverses: true)`, `repeatForever(autoreverses: true)` compose temporal transforms and repeated motion. | A; C14799–14806, 2173–2179, 20474–20482 |
| API | `Animation.logicallyComplete(after:)`; `AnimationCompletionCriteria.logicallyComplete` versus `.removed`; `withAnimation(_:completionCriteria:body:completion:)` defaults to `.default` and `.logicallyComplete`; `Transaction.addAnimationCompletion(criteria:_:)`. Separate logical completion from animation removal; no measured finish time implied. | E14; C10404–10411, 12973–13000 |
| API | `withAnimation(_ animation: Animation? = .default,_ body:)`; `withTransaction(Transaction,body)` and writable-key-path/value variant. `Binding.animation(_:)` and `.transaction(_:)` carry policies with mutations. | A; C22299–22304, 7596–7607, 14459–14466 |
| API | `View.animation(_:value:)` scopes animation to an Equatable change. `View.animation(_:body:)` and `transaction(_:body:)` scope it to a content subtree; `View.transaction(_:)`, `transaction(value:_:)` transform policy. `ViewModifier.animation(_:)` / `.transaction(_:)` do likewise in modifiers. | `animation(_:value:)`, ordinary transaction and modifier forms A; content-body and value-transaction forms E14; C16911–16920, 22414–22471 |
| API | Legacy `View.animation(_:)` is deprecated at macOS 12 / iOS/tvOS 15 / watchOS 8 (visionOS 1); use explicit/value-scoped animation. Equatable `View.animation(_:)` overload is separately C12. | C22428–22440, 16922–16933 |
| API | `Transaction(animation:)`, `.animation`, `.disablesAnimations`, `.isContinuous`; `.tracksVelocity` supports tracked movement. | First four A; tracksVelocity E14; C17461–17476, 10209–10219, 24945–24955 |
| API | `Animatable.animatableData`, `VectorArithmetic` (`scale`, `scaled`, `magnitudeSquared`, `interpolate(towards:amount:)`, `interpolated(towards:amount:)`), `AnimatablePair`, `EmptyAnimatableData`; custom values/properties participate in interpolation. `GeometryEffect.effectValue(size:)` supplies an animatable projection. | A; C18949–19002, 11274–11303, 17517–17560, 4575–4582 |
| API | `@Animatable`, `@AnimatableIgnored` synthesize/opt out of animated data. `AnimatableValues<each Value>` packs multiple vector components. `AnimatableModifier` remains declared with future-deprecation metadata recommending `Animatable` directly; it is not a new visual effect. | Macros A+explicit V1 in this SDK; packed values G26; modifier A+V1, deprecation marker 100000; C19892–19899, 7272–7315; U20625–20636 |

## Choreography: phase sequences, keyframe tracks, and clocks

All keyframe and phase entries below are **E14**. These are authoring mechanisms, not claims that standard controls use a particular track.

| Evidence | API vocabulary and meaningful knobs | Source |
|---|---|---|
| API | `PhaseAnimator` / `View.phaseAnimator`: sequence of Equatable phases, either continuous sequence or Equatable `trigger:` variant; `animation(Phase) -> Animation?` defaults to `.default` per phase. | C18148–18188 |
| API | `KeyframeAnimator` / `View.keyframeAnimator`: `initialValue`, content closure, keyframes closure; Equatable `trigger:` or `repeating: true` variant. | C2872–2909 |
| API | `KeyframeTrack`: whole-root track or `WritableKeyPath<Root,Value>` track. `Keyframes` / `KeyframeTrackContent` protocols and `KeyframesBuilder` / `KeyframeTrackContentBuilder` compose tracks/segments, partial blocks, branch alternatives, arrays, and empty blocks. Multiple property tracks let one choreography control separate properties. | C2182–2205, 4263–4313, 6898–6915, 17995–18012, 18316–18353 |
| API | `CubicKeyframe(to,duration:,startVelocity: nil,endVelocity: nil)`: cubic segment with optional boundary velocities. | C18032–18054 |
| API | `SpringKeyframe(to,duration: nil,spring: Spring(),startVelocity: nil)`: spring segment with optional duration/starting velocity. | C18057–18079 |
| API | `LinearKeyframe(to,duration:,timingCurve: .linear)`: duration/curve segment. | C18082–18104 |
| API | `MoveKeyframe(to)`: immediate value change; no duration parameter. | C18107–18129 |
| API | `KeyframeTimeline(initialValue:content:)`, `.duration`, `.value(time:)`, `.value(progress:)`: evaluate authored tracks independently of an animator view. | C18243–18271 |

Clock APIs are **C12**, not fixed-frame-rate promises:
- **API** `TimelineView(schedule,content:)`, context `date`, `cadence` (`live`, `seconds`, `minutes`); current initializer uses `TimelineViewDefaultContext`, while the dependent generic-context initializer is deprecated with a compilation-performance diagnostic. U29443–29505.
- **API** `TimelineSchedule.entries(from:mode:)`, `TimelineScheduleMode.normal` / `.lowFrequency`; `PeriodicTimelineSchedule` / `.periodic(from:by:)`, `EveryMinuteTimelineSchedule` / `.everyMinute`, `ExplicitTimelineSchedule` / `.explicit(dates)`. C2534–2639.
- **API** `AnimationTimelineSchedule` / `.animation`, `.animation(minimumInterval: nil,paused: false)`; minimum interval and pause control the animation-oriented schedule. U11229–11250.

## Structural entry/exit: fades, displacement, scale, blur

All ordinary `AnyTransition` forms below are **A**, except `push` is **D13**. All named `Transition` protocol counterparts are **E14**. The paired forms are one perceptual family, not two different native effects.

| Evidence | Family and API variants | Source |
|---|---|---|
| API | No effect: `AnyTransition.identity`; `Transition.identity` / `IdentityTransition()`. | C20595–20642 |
| API | Fade: `AnyTransition.opacity`; `.opacity` / `OpacityTransition()`. | C5143–5159, 5190–5217 |
| API | Translation by vector: `AnyTransition.offset(CGSize)` or `.offset(x: 0,y: 0)`; corresponding `Transition.offset` forms / `OffsetTransition(CGSize)` with mutable `offset`. | C981–1027 |
| API | Entry/exit from edge: `AnyTransition.move(edge:)`; `.move(edge:)` / `MoveTransition(edge:)` with mutable `edge`. | C4343–4385 |
| API | Sliding entry/exit: `AnyTransition.slide`; `.slide` / `SlideTransition()`. | C10778–10820 |
| API | Push replacement: `AnyTransition.push(from:)`; `.push(from:)` / `PushTransition(edge:)`. | C14322–14364 |
| API | Scale entry/exit: `AnyTransition.scale` / `.scale(scale:anchor: .center)`; `Transition.scale` / `.scale(_:anchor: .center)` / `ScaleTransition(_:anchor:)`. The typed `.scale` inline factory uses `1e-5`; do not generalize that constant to every overload. | C24273–24329 |
| API | Blur replacement: `.blurReplace`, `.blurReplace(.downUp)` / `.blurReplace(.upUp)` with a positional configuration argument; `BlurReplaceTransition(configuration:)`; `Configuration.downUp` / `.upUp`. E14 only; no separately declared `AnyTransition.blurReplace` factory in the inspected interface. | C23543–23595 |
| API | Different insertion/removal: `AnyTransition.asymmetric(insertion:removal:)`; `AsymmetricTransition(insertion:removal:)` with mutable pair. | C5469–5512 |
| API | Combine simultaneous mechanisms: `AnyTransition.combined(with:)`, `Transition.combined(with:)`; attach timing via each type's `.animation(Animation?)`. | C20391–20406, 20417–20434 |
| API | Custom legacy effect: `AnyTransition.modifier(active:identity:)`; custom typed `Transition.body(content:phase:)`, `.apply(content:phase:)`, `TransitionProperties(hasMotion: true)`. `TransitionPhase.willAppear`, `.identity`, `.didDisappear`, `.isIdentity`, `.value` supply the phase vocabulary; the declaration does not reveal numerical phase values. | C880–887, 20516–20594 |
| API | Application/erasure: `View.transition(AnyTransition)` A; generic `View.transition(T: Transition)` and `AnyTransition(T)` E14. Symbol-backed structural transitions are covered below. | C20248–20268, 25195–25208 |

## Shared geometry and navigation (native Mac versus other platforms)

| Evidence | API and purpose | Availability; source |
|---|---|---|
| API | `@Namespace` / `Namespace.ID`; `matchedGeometryEffect(id:in:properties: .frame,anchor: .center,isSource: true)` links geometry across identities. `MatchedGeometryProperties.position`, `.size`, `.frame` select matched components. | B; C2425–2452, 3615–3646 |
| API | `NavigationTransition`, `View.navigationTransition(_:)`, `AutomaticNavigationTransition` / `.automatic`: platform-selected navigation transition. Availability does not establish a custom Mac zoom. | F15; U11338–11368 |
| API | `AnyNavigationTransition(_:)`: erase a navigation-transition type. | H27 including native macOS; U11400–11412 |
| API | `ZoomNavigationTransition` / `.zoom(sourceID:in:)`: source-linked navigation zoom. **Unavailable on macOS**; iOS/tvOS 18, watchOS 11, visionOS 2. | U11370–11387 |
| API | `CrossFadeNavigationTransition` / `.crossFade`: navigation crossfade. **Unavailable on macOS**; iOS/tvOS/watchOS/visionOS 27. | U11388–11399 |
| API | `View.matchedTransitionSource(id:in:)`, plus `configuration:` closure. `MatchedTransitionSourceConfiguration` / `EmptyMatchedTransitionSourceConfiguration`; `.shadow(color: linear-black opacity 0.33,radius:,x: 0,y: 0)`, `.clipShape(RoundedRectangle)`, `.background(Color)` configure source appearance. Arbitrary Shape clipping and arbitrary ShapeStyle backgrounds are explicitly unavailable overloads. Source registration is declared on Mac even though zoom destination style is not. | F15; U19532–19566 |
| API | `ToolbarContent.matchedTransitionSource(id:in:)` and `CustomizableToolbarContent` equivalent. **iOS 26 only**; macOS/tvOS/watchOS/visionOS unavailable. | U20574–20591 |
| API | `Animation.systemOverlayAppearance`, `.systemOverlayDisappearance`, `.systemOverlayDelayedDisappearance`, `.systemOverlayDisappearanceDelay`: system-overlay timing vocabulary, **visionOS 26 only**, macOS/iOS/tvOS/watchOS unavailable. | C8547–8565 |

## SF Symbol effects — every family and modifier in Symbols

The S interface has **13 top-level effect structs plus nested `ReplaceSymbolEffect.MagicReplace`**; all have a macOS implementation-facing API declaration. This is complete for this interface, not a guarantee that every symbol has every layer/animation capability. No additional 27-only Symbols effect family occurs here.

Modes: **D** = `DiscreteSymbolEffect`, triggered by an Equatable value; **I** = `IndefiniteSymbolEffect`, controlled by active state (not necessarily a looping motion); **T** = `TransitionSymbolEffect`, structural appearance/removal; **C** = `ContentTransitionSymbolEffect`, replacement. These are actual declared conformances, not guessed from names. Mode evidence is S551–637; per-family introduction exceptions are shown.

| Evidence | Effect family / entry point | ALL effect-specific public variants/modifiers (excluding hash/configuration plumbing) | Modes; availability; source |
|---|---|---|---|
| API | `PulseSymbolEffect` / `.pulse`: pulsing emphasis | `.byLayer`, `.wholeSymbol` | D/I; E14+V1; S22–48, 584–586, 623–625 |
| API | `BounceSymbolEffect` / `.bounce`: bouncing emphasis | `.up`, `.down`, `.byLayer`, `.wholeSymbol` | D E14+V1; **I added F15**; S49–81, 608–610, 620–622 |
| API | `VariableColorSymbolEffect` / `.variableColor`: evolving layer/color emphasis | `.reversing`, `.nonReversing`, `.cumulative`, `.iterative`, `.hideInactiveLayers`, `.dimInactiveLayers` | D/I; E14+V1; S82–120, 587–589, 626–628 |
| API | `ScaleSymbolEffect` / `.scale`: active-state scale | `.up`, `.down`, `.byLayer`, `.wholeSymbol` | I only; E14+V1; S121–153, 590–592 |
| API | `AppearSymbolEffect` / `.appear`: reveal | `.up`, `.down`, `.byLayer`, `.wholeSymbol` | I/T; E14+V1; S154–186, 554–556, 593–595 |
| API | `DisappearSymbolEffect` / `.disappear`: removal | `.up`, `.down`, `.byLayer`, `.wholeSymbol` | I/T; E14+V1; S187–219, 557–559, 596–598 |
| API | `ReplaceSymbolEffect` / `.replace`: old/new symbol replacement | `.downUp`, `.upUp`, `.offUp`, `.byLayer`, `.wholeSymbol` | C only; E14+V1; S220–255, 572–574 |
| API | `ReplaceSymbolEffect.MagicReplace`, obtained by `.magic(fallback: ReplaceSymbolEffect)`: specialized replacement with chosen fallback | `ReplaceSymbolEffect.downUp`, `.upUp`, `.offUp` static conveniences also appear here; no separate layer/direction modifier declared on `MagicReplace` itself | C only; F15; S395–421, 578–580 |
| API | `AutomaticSymbolEffect` / `.automatic`: system-selected appearance/replacement | No effect-specific modifiers | T/C; E14+V1; S256–276, 560–562, 575–577 |
| API | `WiggleSymbolEffect` / `.wiggle`: oscillating directional emphasis | `.clockwise`, `.counterClockwise`, `.left`, `.right`, `.up`, `.down`, `.forward`, `.backward`, `.custom(angle: Double)`, `.byLayer`, `.wholeSymbol`. SwiftUI additionally accepts `.custom(angle: Angle)` and passes `.degrees` to Double form. | D/I; F15; S277–328, 599–601, 629–631; C16742–16752 |
| API | `RotateSymbolEffect` / `.rotate`: rotational emphasis | `.clockwise`, `.counterClockwise`, `.byLayer`, `.wholeSymbol` | D/I; F15; S329–361, 602–604, 632–634 |
| API | `BreatheSymbolEffect` / `.breathe`: breathing emphasis | `.pulse`, `.plain`, `.byLayer`, `.wholeSymbol` | D/I; F15; S362–394, 605–607, 635–637 |
| API | `DrawOnSymbolEffect` / `.drawOn`: drawn reveal | `.byLayer`, `.wholeSymbol`, `.individually` | I/T, **not D**; G26; S422–451, 563–565, 611–613 |
| API | `DrawOffSymbolEffect` / `.drawOff`: drawn removal | `.byLayer`, `.wholeSymbol`, `.individually`, `.reversed`, `.nonReversed` | I/T, **not D**; G26; S452–487, 566–568, 614–616 |

### Symbol scheduling and SwiftUI application

| Evidence | API and controls | Availability; source |
|---|---|---|
| API | `SymbolEffectOptions.default`; `.speed(Double)` and `.nonRepeating`, each both static and instance form. These declarations do not disclose the default numeric speed/repeat count. | E14+V1; S488–534 |
| API | `SymbolEffectOptions.repeat(Int?)`, `.repeating`, static and instance forms. Metadata points to `RepeatBehavior.periodic` / `.periodic(_:delay:)` with future-deprecation version 100000; do not incorrectly label them already unavailable. | E14+V1; S495–520 |
| API | `SymbolEffectOptions.RepeatBehavior.periodic`, `.periodic(count: Int? = nil,delay: Double? = nil)` (the count is an unlabeled argument), `.continuous`; `.repeat(RepeatBehavior)` static and instance forms. Distinguishes periodic replay including optional delay from continuous repetition. | F15; S535–550 |
| API | `View.symbolEffect(effect,options: .default,isActive: true)` requires I; `View.symbolEffect(effect,options: .default,value: Equatable)` requires D. Choose using the conformance matrix, not family familiarity. | E14+V1; C16505–16523 |
| API | `Transition.symbolEffect(effect,options: .default)` / `.symbolEffect` returning `SymbolEffectTransition`; property form forwards `.automatic`; requires T. | E14+V1; C16665–16724 |
| API | `ContentTransition.symbolEffect(effect,options: .default)` / `.symbolEffect`; property form forwards `.automatic`; requires C. This is specifically symbol replacement, not the general text-content-transition catalog. | E14+V1; C16728–16740 |
| API | `View.symbolEffectsRemoved(Bool = true)` removes symbol effects from the affected view hierarchy. | E14 (visionOS not explicitly versioned in this annotation); U3313–3319 |
| API | `SymbolEffect` exposes opaque `SymbolEffectConfiguration`; marker protocols `DiscreteSymbolEffect`, `IndefiniteSymbolEffect`, `TransitionSymbolEffect`, `ContentTransitionSymbolEffect` establish valid application paths. Configuration/hashability/Sendable plumbing does not encode recoverable public amplitude, per-layer timing, or trajectories. | E14+V1; S10–21, 551–637 |


## Text, numbers and content changes

| Thing | Names / controls | Evidence |
|---|---|---|
| Keep, fade or interpolate changed content | `ContentTransition.identity`, `.opacity`, `.interpolate` | API, macOS; C:20433–20473 |
| Numeric change transitions | `.numericText(countsDown:)`, `.numericText(value:)`; explicit direction or a value for comparison | API, macOS; C:20439–20445 |
| Symbol replacement inside persistent content | `ContentTransition.symbolEffect(_:options:)` | API, macOS; C:16727–16740; symbol variants in the symbol section |
| Draw/animate text below whole-view granularity | `TextRenderer: Animatable`, `draw(layout:in:)`, sizing and display padding; `Text.Layout` | API, macOS; C:15802–15850. Capability, not a built-in Siri text-reveal preset |
| Drawing-group treatment of transitioning content | `contentTransitionAddsDrawingGroup` | API, macOS; C:20464–20473 |
| Private numeric timing/geometry knobs | `NumericTextConfiguration`: direction, axis, delay, scale, blur/relativeBlur, relativeOffset, reversed, maximum-duration multiple | Symbol; C binary `ContentTransition.NumericTextConfiguration` |
| Packed numeric defaults | `_delay=18`, `_scale=51`, `_blur=32`, `_offset=19`; getter decoding yields ~.15, .3984375, .25 relative blur, .59375 offset; max-duration multiple 1.25 | Runtime + Binary. Coefficients only: no inferred em/px/time units, digit trajectories or spring |
| Private content matching choices | `NamedTransition.Name`: text, numericText, default, opacity, identity, diff, fadeIfDifferent; effect types include opacity, scale, blur/relativeBlur, translation and matchMove | Symbol; C binary `ContentTransition`. Names do not identify which path a particular view selects |
| Stable changing-number width | `Font.monospacedDigit()`, `Text.monospacedDigit()`, view modifier | API, macOS; C:15271,16338,21644. Independent of numeric animation |
| Fit-before-truncate and truncation edge | `allowsTightening`, `truncationMode`; head/middle/tail | API, macOS; C:10862–10913. Not proof of a fixed tracking amount |
| Selectable text and input suggestions | `textSelection`, macOS `textInputSuggestions`, `textInputCompletion`; selection affinity | API; U:2393,9990–9995,18535,26422. No caret-blink timing exposed here |
| Loading/privacy/invalidated presentation | `RedactionReasons.placeholder`, `.privacy`, `.invalidated`; `redacted`, `unredacted`, `privacySensitive`, `invalidatableContent` | API, macOS; C:3453,7724–7752; U:2924. Redaction is not evidence of a stock shimmer animation |

## Visual building blocks

| Thing | Names / controls | Evidence |
|---|---|---|
| Position, scale, rotation and perspective | `offset`, `scaleEffect`, `rotationEffect`, `rotation3DEffect`, `transformEffect` | API, macOS; C:972–1040,1909–1919,4975–4989,8189–8201,24260–24340 |
| Fade and defocus | `opacity`, `blur(radius:opaque:)` | API, macOS; C:4546–4557,5130–5140 |
| Color grading | `brightness`, `contrast`, `saturation`, `grayscale`, `hueRotation`, `colorMultiply`, `colorInvert`, `luminanceToAlpha` | API, macOS; C:3482,4624,4833,5431,12636,21210,22233,25105. API names are not CSS equivalence claims |
| Clipping, masks and compositing | `clipShape`, `mask`, `blendMode` | API, macOS; C:3168,5729,22379 |
| Geometry-aware effects | `visualEffect` receives `EmptyVisualEffect` and `GeometryProxy`; `VisualEffect` is animatable | API, macOS; C:20649–20673. Compose geometry-dependent effects without inventing a named native preset |
| Custom pixel color, sampling distortion and layer effects | `colorEffect`, `distortionEffect`, `layerEffect` with `Shader`, sample bounds and enable flags | API, macOS; C:2516–2520,8804–8808. Building blocks for custom effects, not proof Apple uses a particular ripple/glow shader |
| Background extension | `backgroundExtensionEffect`; private `CABackgroundExtensionView(layer:blurUnitInsets:blurRadius:)` | API, macOS + Symbol; U:15831–15835; D binary `CABackgroundExtensionView` |

## Scroll, edges and momentum

| Thing | Names / controls | Evidence |
|---|---|---|
| Viewport-driven transitions | `scrollTransition`: interactive, animated or identity; separate top-leading/bottom-trailing configurations | API, macOS; U:7674–7699 |
| Transition thresholds | visible, visible(fraction), hidden, centered; interpolate thresholds and inset by distance | API, macOS; U:7705–7725 |
| Scroll entry/center/exit phases | `ScrollTransitionPhase.topLeading`, `.identity`, `.bottomTrailing`, `value`, `isIdentity` | API, macOS; U:7731–7758 |
| Initialized scroll-transition defaults | Animated configuration stored visibility threshold .5; interactive and identity stored 1.0. Phase values were −1 / 0 / +1 for topLeading / identity / bottomTrailing | Runtime object probe on this build; no visibility-trigger timing or pixels measured |
| Track touch versus coast versus programmatic movement | `ScrollPhase.idle`, `.tracking`, `.interacting`, `.decelerating`, `.animating`; phase/geometry callbacks, optional velocity | API, macOS; C:669–678; U:17951–17978 |
| Trigger only when meaningfully visible | `onScrollVisibilityChange`, `onScrollTargetVisibilityChange`; threshold defaults .5 | API, macOS; U:6304–6307 |
| Edge treatment | `ScrollEdgeEffectStyle.automatic`, `.hard`, `.soft`; per-edge style/hiding | API, macOS; U:15907–15930. No universal pixel radius or transition duration is specified |
| Overscroll policy | `ScrollBounceBehavior.automatic`, `.always`, `.basedOnSize`; per-axis choice | API, macOS; U:16049–16062 |
| Snap to pages or views | `PagingScrollTargetBehavior`, `ViewAlignedScrollTargetBehavior`; limits automatic/always/alwaysByFew/alwaysByOne/never, optional anchor | API, macOS; U:6044–6179. Platform implementation may interpret limits differently |
| Custom destination selection | `ScrollTargetBehavior`, original target, velocity, content/container size and axes | API, macOS; U:1610–1703 |
| Preserve the useful part of content while resizing | `defaultScrollAnchor(_:for:)` roles `initialOffset`, `sizeChanges`, `alignment`; bound `ScrollPosition` or IDs | API, macOS; U:15707–15730,29351–29356 |
| Indicators and discovery | automatic/visible/hidden/never; flash on appearance or trigger | API, macOS; U:15866–15903,15981–15984 |
| Keyboard dismissal while scrolling | automatic/immediately/interactively/never | API declaration includes macOS; U:16012–16028. Actual keyboard/platform behavior not exercised |
| Scroll clipping, disabled interaction and margins | `scrollClipDisabled`, `scrollDisabled`, `contentMargins`; content and indicator placements | API, macOS; U:5394–5400,15989–16006 |
| Private deceleration choices | `ScrollDecelerationRate.automatic`, `.standard`, `.fast`; `scrollDeceleration(_:axes:)`; position updates preserving velocity | Symbol; U binary `ScrollDecelerationRate`, C binary `Transaction.scrollPositionUpdatePreservesVelocity`. No numerical deceleration constants recovered |
| Private scroll-pocket styles | `ScrollPocket.Styling`: glass, text, graphic, palette, soft, watch, reducedTransparency | Symbol; D binary `ScrollPocket.Styling`. Not a public style menu |
| Private pocket/replay/fill tracks | Separate masks, gradients, blur radius/alpha/scale, saturation/white-point adjustments, replay alpha and blend mode | Symbol; D binary `ScrollPocket.{Mask,Gradient,Blur,Adjustments,Config,Styling}` |
| Private pocket environmental inputs | Active state, reduced transparency, display scale, layout bounds, alignment, bar/palette/system-item lengths, floating/graphical-floating elements, live/static replay | Symbol; D binary `ScrollPocket.Input`. Branch inputs exist; exact branch outcomes are unmeasured |
| Non-Mac scroll inputs | watch hand-gesture shortcut; visionOS look/axes | API, explicitly unavailable on macOS; U:15934–15973 |

## Hover, pointer, focus and direct manipulation

| Thing | Names / controls | Evidence |
|---|---|---|
| Mouse enter/leave and continuous position | `onHover`, `onContinuousHover`; `HoverPhase.active(location)` / ended | API, macOS; U:5603–5610,8244 |
| Pointer role, resize direction and hotspot | default; horizontal/vertical text; rectangle selection; grab idle/active; link; zoom in/out; column/row/frame resize; custom image/hotspot; visibility | API, macOS; U:3269,28190–28258 |
| Focus appearance and intent | `focusable(interactions:)` with activate/edit/automatic; `focusEffectDisabled`; focus scope, section, default preference and priority | API, macOS; U:5592,16113,23388–23390,29368–29404 |
| Press-and-hold repeat | `ButtonRepeatBehavior.automatic`, `.enabled`, `.disabled` | API, macOS; U:28790–28808. Repeat timings not recovered |
| Spring-loaded destinations | `SpringLoadingBehavior.automatic`, `.enabled`, `.disabled`; view/tab modifiers | API, macOS; U:6950–6967,9114. This is spring-loaded interaction, not the `Spring` animation equation |
| Drag recognition and hand-off data | `DragGesture`: minimum distance, start/current location, translation, velocity, predicted endpoint/translation, input kinds | API, macOS; U:4611–4698. Default recognition distance 10 is not Aiden's 3px drag-ghost policy |
| Drag projection relationship | Inline getter `velocity = 4 × (predictedEndLocation − location)` | SDK implementation, U:4619–4624. Equivalent endpoint delta is velocity/4; not UIScrollView's ~velocity/2 projection or evidence about the velocity estimator |
| Press duration and travel tolerance | `LongPressGesture`: .5s minimum and maximum distance 10 defaults; pressing-state callback | API, macOS; U:22890–22962 |
| Anchored pinch and rotation | `MagnifyGesture` (minimum delta .01), `RotateGesture` (1°); start anchor/location and velocity | API, macOS; U:6671–6703,12563–12595 |
| Drag/drop operation boundaries | `DragConfiguration` separates within/outside-app operations; `DropConfiguration`; drag/drop sessions | API, macOS; U:15069–15116,19938–20028,32514. Does not prove cancellation trajectories |
| Multi-item drag/drop preview formation | `dragPreviewsFormation`, `dropPreviewsFormation`: default, none, pile, list, stack | API, macOS26-only; U:25521–25559. Preview grouping, not a recovered animation curve |
| Detents, resize-versus-scroll and dismissibility | `presentationDetents` medium/large/fraction/height/custom; drag indicator and corner radius; content interaction automatic/resizes/scrolls; background interaction automatic/enabled/enabled(upThrough:)/disabled; `interactiveDismissDisabled` | API declarations include macOS; U:28576–28702,30556. UI manifestation remains platform-dependent |
| Stock hover effects outside native macOS | automatic/highlight/lift and `CustomHoverEffect`; customizable background/overlay content and phase animation | API, iOS/tvOS/visionOS variants, **unavailable on macOS**; C:2208–2325,6010–6110; U custom-hover extensions |
| Shared gaze/hover activation outside macOS | `HoverEffectGroup` activates/follows/ignores/preserves group; group scope and phase overrides | API, **visionOS-only**; C:20299–20370. Not evidence Mac toolbars automatically share a hover plate |
| Private hover machinery | `GlowHoverEffect`, `SystemHoverEffect`, `CustomHoverEffectPhase.active/inactive`, background/overlay hover wrappers | Symbol; C/U binaries. Present in a Mac cache does not mean publicly supported native Mac behavior |

## Feedback and accessibility adaptations

| Thing | Names / controls | Evidence |
|---|---|---|
| Outcome feedback | `SensoryFeedback.success`, warning, error | API, macOS declaration; U:889–893. Hardware delivery not measured |
| Progress and alignment feedback | selection, increase/decrease, start/stop, alignment, levelChange, pathComplete | API, macOS declaration; U:893–901 |
| Impact vocabulary | weight light/medium/heavy; flexibility rigid/solid/soft; intensity | API, macOS declaration; U:902–916 |
| Boundary and toggle selection feedback | selection(maximum/minimum/on/off) | API, macOS26+ declaration; U:920–929 |
| Control-specific press and release | press(button/buttonIconOnly/slider/toggle/tab); release(slider) | API, macOS26+ declaration; U:922–949. Not a promise of sound/haptics on every device |
| Trigger/condition routing | `sensoryFeedback` on equatable changes, conditional feedback or a chosen optional feedback value | API, macOS; U:2686–2695 |
| Reduce movement separately from transparency | `accessibilityReduceMotion`, `accessibilityReduceTransparency` | API, macOS; C:23459–23471. Signal existence does not establish one automatic replacement animation |
| Prefer cross-fades | `accessibilityPrefersCrossFadeTransitions` | API, macOS26.4+; C:23472–23476 |
| Preserve state without color | `accessibilityDifferentiateWithoutColor`, `accessibilityShowBorders`, invert-colors and contrast environment | API, macOS; C:23452–23512 |
| Flashing and animated-image preferences | `accessibilityDimFlashingLights`, `accessibilityPlayAnimatedImages` | API, macOS; C:23519–23523 |


**Runtime feedback metadata:** constructed `selection(.maximum/.minimum)` values encoded `sliderSlidToMaximumValue` / `sliderSlidToMinimumValue`; `.on/.off` encoded `toggleSetToOn` / `toggleSetToOff`. `press(.button/.buttonIconOnly/.toggle/.tab)` encoded `buttonWithBackgroundTouchDown` / `circularButtonTouchDown` / `toggleTouchDown` / `tabViewItemTouchDown`; slider release encoded `sliderTouchUp`. These distinguish intent at the value level; the probe requested no sound or haptic delivery.

## Public glass/material surface

| Evidence / access / platform | Mechanism and meaningful variants | Provenance |
|---|---|---|
| API / public / macOS 26+, iOS/tvOS/watchOS 26+; visionOS unavailable | `Glass.regular`, `.clear`, `.identity`; `.tint(Color?)`, `.interactive(Bool = true)`; `View.glassEffect(_:in:)` defaults to regular and `DefaultGlassEffectShape`. | C:3061–3084,7243–7259 |
| API / public / same glass platforms | `GlassEffectContainer(spacing: CGFloat? = nil, content:)`; `glassEffectID(_:in:)`; `glassEffectUnion(id:namespace:)`; `GlassEffectTransition.matchedGeometry`, `.materialize`, `.identity`; `glassEffectTransition(_:)`. Identity/matching/grouping are explicit APIs, not a guaranteed animation duration. | C:3496–3512,11520–11530,12641–12644,22408–22411 |
| Runtime / public object backed by private types / macOS | Default shape reflects a continuous `Capsule`. Default container spacing becomes `GlassContainer.Configuration.smoothness = 8.0`, function `default`; explicit spacing 40 becomes 40. `interactive()` adds `_Glass.Options.supportsFlexInteraction`, raw bit 1; false leaves default storage empty. Regular/clear/identity map to corresponding private roles, tint creates tint storage. | GR:3–98,121–233 |
| Runtime / macOS object state | Matched geometry reflects `groupID=nil`, `maxDistance=nil`; materialize content effect is `automatic`; identity is its own kind. These are initialized configurations, not films of morphing. | GR:100–119 |
| API / public / glass platforms | `GlassButtonStyle` / `.buttonStyle(.glass)` and `GlassProminentButtonStyle` / `.glassProminent`; `.glass(Glass)`; explicit `GlassButtonStyle.init(_:)` marked 26.1+. | U:1468–1489,4455–4473 |
| Runtime / macOS object state | Default `GlassButtonStyle` stores `glass=nil`; explicit `.clear` stores a clear Glass. Do not equate nil with a proven fixed recipe. | GR:235–256 |
| API / public / native macOS 12+ | `Material.ultraThin`, `.thin`, `.regular`, `.thick`, `.ultraThick`, `.bar`; `backgroundMaterial`; `MaterialActiveAppearance` (macOS 15+) automatic/active/inactive/matchWindow, with inactive macOS-only. Bar is unavailable tvOS/watchOS. | C:7981–8089 |

## Private glass transitions, matching and geometry

All Symbol entries here are private/local exports, not supported SDK APIs. Names describe recoverable configuration surfaces, not observed visual recipes.

| Evidence | Exact family / knobs | Provenance |
|---|---|---|
| Symbol | `_GlassEffectTransition.materialize(contentEffect:)`, `ContentEffect.automatic/disabled`; `matchedGeometry(properties:anchor:)`, `matchedGeometry(groupID:maxDistance:)`, `matchedGeometry(groupID:)`, `.identity`. Exported public-spelled `GlassEffectTransition.matchedGeometry(properties:anchor:)` also exists but is not in this public interface. | CE:27542–27547,29823–29840 |
| Symbol | `GlassEffectCollector.addEffect(glass:content:shape:modifier:transition:for:notify:)`, enabled overload, `removeEffect`, `updateEffect`, `Effect.updateSize`; `GlassEffectHost`; `DeferredGlassEffectModifier` / `IsGlassEffectDeferred`. | CE:12873–12876,25786–25829,27620,35599 |
| Symbol | `Transaction.glassAppearanceSettings(fallback:in:)`, `glassTransitionSettings`, `glassScalePulseSettings`, `glassTranslationKickSettings`, `glassBridgeLayerSettings`; `glassContainerSettingsOverride`; `useDefaultGlassContainerAnimation`, `shouldUseGlassAnimation`, `allowGlassContainerMatchingGroups`. | CE:3823–3856 |
| Symbol | `GlassContainer.SettingsOverride` optional transition/appearance/scalePulse/translationKick/bridgeLayer; `Variant.search/toolbar`; `VariantContext.variant/isInteractive`; `override(context:)`. `AppearanceSettings.reduceMotion(_:)` exists as an export; its transformation was not recovered. | CE:10011–10082 |
| Symbol | `_ShapeSet` shapes/elements/smoothness/smoothnessFunction; `SmoothnessFunction.default/gaussianRadius`; `Element` shape/id/tags/modifier/operation/options; `Operation.union/subtraction`; `Filter.mask/value`; `fill(_:)`; `PathSet(elements:smoothness:smoothnessFunction:)`. Shape tags also index `GlassEffectContainerTintConfiguration.Element(tags:color:)` with HDR color. | CE:40252–40269,47247–47267,50579–50683 |
| Symbol | Bridge implementation feature names `EnableGlassEffectBridgeLayers`, `EnableGlassEffectGaussianBridgeLayers`; macOS interaction gates `FlexiGlassMacOSFeature`, `FlexiGlassMacOSPointerFeature`. No enabled/default values claimed. | CE:28874–28895,37062–37122,40217–40246 |

### Recovered private initialized defaults

These values are **Binary**, not measured UI timings. Spring pairs are exact arguments to `Spring.init(duration:bounce:)`; duration is not a wall-clock settling-time promise. Geometry parameters are native numeric values, not CSS pixel equivalents. Source: B1/B2 plus B3 mapping getters to storage offsets.

| Evidence | Setting | Recovered initialized values and exact symbol provenance |
|---|---|---|
| Binary | `GlassContainer.AppearanceSettings.materialize` | `scale=1.2`, `maxPointScale=(16,16)`, `blurRadius=10`; B1 `static ...AppearanceSettings.materialize.getter`, scale/point/blur getter offsets 0/8/24; B2 pool at `0x230871ad0–0x230871ae8`. |
| Binary | `GlassContainer.AppearanceSettings.match` | `scale=0.2`, `maxPointScale=(16,16)`, `blurRadius=10`; B1 `static ...AppearanceSettings.match.getter` with same getters, B2 pool `0x230871ad0–0x230871af8`. |
| Binary | `GlassContainer.TransitionSettings.default` | Spring `(0.5,0.3)`; `delayFactor=0.4`, `minDelay=0.1`, `maxDelay=0.2`. B1 default getter; B2 named getter offsets 0x20/0x28/0x30 and pool. |
| Binary | `GlassContainer.ScalePulseSettings.default` | `maxScale=(1.2,1.2)`, `maxPointScale=(16,16)`; `scaleUpSpring=(0.35,0.6)`, `scaleDownHeightSpring=(0.5,0.5)`, `scaleDownWidthSpring=(0.5,0.6)`, `transitionBlurSpring=(0.5,0.3)`; height delay `0.135`, width delay `0.17`, transition blur radius `10`. B1 default getter, B2 scalar getters; B3 named spring getters map offsets 0x20/0x40/0x68/0x98. |
| Binary | `GlassContainer.TranslationKickSettings.default` | `offsetSpring=(0.3,0)`, `offsetDelay=0.06`; `returnSpring=(0.6,0.2)`, `returnDelay=0.18`; `kickFactor=6`. B3 `static SwiftUI.GlassContainer.TranslationKickSettings.default.getter` at loaded `0x22fbd3a10`, named getters map spring/offsetDelay/returnSpring/returnDelay/kickFactor to 0/0x20/0x28/0x48/0x50. Immediate `0x3faeb851eb851eb8` = 0.06; B2 pool `0x230871b10` = .18 and `0x230871b18` = 6. |
| Binary | `GlassContainer.BridgeLayerSettings.default` | `majorDownSpring=(0.5,0)`, major delay `0`; `minorDownSpring=(0.3,0)`, minor delay `.1`; `smoothnessFactor=1`; `smoothnessSpring=(0.5,0)`, return delay `.1`, `smoothnessReturnSpring=(0.3,0)`. B1 default getter; B3 named getters map these to 0/0x20/0x28/0x48/0x50/0x58/0x78/0x80. |

No recovered consumer establishes that every glass control uses these defaults unchanged, nor when a bridge, kick or pulse is selected.

## Flex interaction and pointer/press state

| Evidence / scope | Exact private mechanism | Provenance |
|---|---|---|
| Symbol / shared binary, mouse and touch contexts | `FlexInteraction.Configuration(behaviors:variant:activation:sources:)`; `Behaviors.flex/lift/all`; `Activation.automatic/uponInteraction/alwaysActive/inactive`; `Sources.interaction/movement/all`. | CE:12539–12568,12592–12599,12744–12751 |
| Symbol / per-variant tuning, not uniform macOS constants | `FlexInteraction.Variant.automatic/ultraSmall/small/large/liquidLens/loupe/menu/windowControl`; `Settings.init(_:size:)`; separate `.cursor` and `.touch`; `ResolvedContext(size:idiom:input:)`; `resolvedParameterSet(for:)`. | CE:12609–12628,12714–12743 |
| Symbol / parameter names only | `Settings.ParameterSet`: `associatedDimension`, `liftScalePoints`; `movementMinScale`, `movementMaxScale`, `movementScalePoints`, `movementNormalizationFactor`; `scaleDistanceThreshold`; `scaleSpringDamping`, `scaleSpringResponse`, `scaleSpringTrackingDamping`, `scaleSpringTrackingResponse`; `interactionPulseDriftRatio`, `interactionPulseScalePointsX/Y`, `interactionPulseNormalizationFactor`; `bigGlowOpacity`, `littleGlowOpacity`, `littleGlowDissipationDistance`. None of their values recovered here. | CE:12638–12707 |
| Symbol / pointer/press state transport | `PlatformFlexInteractionGestureState` isActive/startLocation/currentLocation/translation/eventMask; `EventMask.mouse/touch`. `PlatformGlassInteractionState` scale/translation/isActive and animatableData. `PlatformGlassInteractionContext` fromGlass/toGlass/glass/cornerRadii/environment/proxy. | CE:37255–37271,38236–38256,39772–39804 |
| Symbol / interaction hooks | `PlatformGlassInteractionProxy.beginHidingGlass/endHidingGlass/updateState/updateGestureState`; `View.flexInteraction(configuration:viewFrame:isEnabled:action:)`, state form, `flexInteractionGesture(state:)`, `onGlassInteractionStateChange`. `PlatformGlassInteractionDefinition` separate appKit/uiKit resolver entry points. | CE:37246–37250,39586–39609,43906–43911,44181–44182,44265–44266 |
| Symbol / material state distinct from gesture state | `_Glass.InteractionState.idle/rollover/pressed/deeplyPressed/disabled`; `_Glass.interactive(_:variant:sources:)`, `interaction(_:)`; public-spelled but non-SDK `Glass.flexible(_:)`. | CE:45010,46166–46171,46386–46396 |

## Private glass recipe vocabulary

All rows **Symbol**, private exports in this macOS build. Cross-platform/app-name variants are not proof those apps use that exact path.

| Group | Exact names / knobs | Provenance |
|---|---|---|
| Recipe roles | `_Glass`: regular, clear, identity, vibrantIdentity, vibrantFill, control, slider, menu, dock, sidebar, widgets, appIcons, avplayer, camera, facetime, keyboard, monogram, loupe, text, siri, siriSnippet, controlCenter, notificationCenter, cartouchePopover, focusBorder; `explicit(Material)`, `mix(with:by:)`, `subvariant(_:)`. | CE:46109–46869; role cases concentrated 46716–46741 |
| Shape/context | `_Glass.surfaceSize` automatic/small/medium/large; `minimumDimension`; `smoothness(_:function:)` default/gaussianRadius; `coplanar(abuttedEdge:)`; focusOffset, controlTint, tintColor, colorScheme. | CE:46112–46122,46161–46174,46412–46415,46515–46519,46832,46860–46863 |
| Foreground/content | `_Glass.ContentEffect.none/clip/lense` (literal spelling); `contentEffect`, `contentHidden`, `excludeContent`, `excludingForeground`, `excludingPlatter`, `excludingShadow`; `VibrantFill(black:white:saturation:normalFill:blurRadius:)`. | CE:46132–46151,46175–46202,46269,46377,46410,46530 |
| Refraction/displacement/tint flags | `_Glass.VariantOptions`: `disableEdgeBleed`, `disableOuterRefraction`, `excludeControlLensing`, `excludeControlDisplacement`, `excludePlatterEffects`, `excludeForegroundEffects`, `excludeShadow`, `excludeContent`, `contentHidden`, `reduceShadowRadius`, `sharpTinting`, `boostWhitePoint`, `displayAngle`, `intelligence`, `meshed`. Method `excludeControlDisplacememt(_:)` has this literal export spelling. | CE:46205–46258,46533–46541 |
| Adaptation/accessibility flags | `_Glass.VariantOptions`: `forceScrim`, `forceSubdued`, `forceActiveAppearance`, `forceIncreasedContrast`, `forceReducedTransparency`, `forceColorResolution`, `externalLuminance`, `adaptive`, `adaptiveAnimations`, `adaptivePreserveLuminance`, `identity`. `_Glass.adaptive(_:)`, `adaptive(animatable:)`, `adaptive(colorScheme:)`; `adaptiveLuminance(fixed:/initial:)`, `fixedBackgroundColor` SDR/HDR; `adaptiveHysteresisRange`, `HysteresisRange.default/disabled/custom(light:dark:)/custom(_:)`. | CE:46205–46282,46512–46514,46531–46540,46825–46827 |
| Frost/performance | `_Glass.Frost.none/reduced/automatic`, `.frost`; `Diffusion.automatic/increased/amount`; optimization disabled/lossless/lossy; environment glassFrost/glassDiffusion/glassBackgroundContent. `_Glass.BackgroundContent` unspecified/translucent/dimmed/uniform(Color)/thinFilm. | CE:18850,18910,19134,46416–46503,46567–46582,46845–46852 |
| Siri waveform | `_Glass.SiriWaveOptions` anchorPoint/opacity/personality/audioPowerLevel/audioMeters; personality attending/thinking/responding/unresolved; meters normalizedPowerAmplitudes + stopFrequenciesHz, configuration windowSize + recommended; DesignLibrary `_InternalSiriWaveOptions` adds circle/oval, colorScheme, `thinkingV2(Bool?)`. These are waveform configuration names, not recovered Siri timing or shader equations. | CE:46291–46361; DE:1568–1654 |
| Material-provider composition | `DesignLibrary.GlassMaterialProvider.Configuration` mirrors many roles and adds `focusPlatter`, `carplayUltra`, `abuttedSidebar`, `bubbles`, `inspector`; customFill/customGlow(radius:), tag-scoped tint, platterOpacity, siriWave. Provider `Size` automatic/minimum/medium/maximum/dynamic(CGSize); resolvedParameters(in:metrics:), `ParameterValues.keys/value(forKey:)`, bool/angle/color/scalar/vector; tuningEntities/tuningDefault(for:)/tuningCheck(data:for:). | DE:871–1155,1277–1313 |
| Material-provider selection | GlassMaterialProvider Version v1/v2; Features default/v1/v2/v2Icons/layerNames/onlyLayers/excludingLayers; stateful resolution and animatable resolved data. `AppKitPlatformGlassDefinition.resolvedGlass` and `UIKitPlatformGlassDefinition.resolvedGlass` both exported. `RegularGlassMaterialProvider` contentLensing/appliesDisplayAngle and dynamic size; `ClearGlassMaterialProvider` appliesDisplayAngle; `GlassEdgeMaterialProvider` width/angleOffset; optimized regular provider scale. TVThin/TVUltraThin/TVRegular/TVThick/TVFocus/TVGlass providers are TV-named cross-platform symbols, not observed macOS materials. | DE:1427–1518,1520–1562,1674–1746,1803–1854,1866–1898,1940–1943 |
| Backdrop resolution policy | `GlassMaterialProvider.BackdropScalePerceptualEstimator` blurRadius/blurFillRadius/faceFillOpacity/blurFillOpacity/epsilon/buckets → chosenScale/capped/visibleAlias/leak/sigmaFloor; `BackdropScaleResolutionEstimator` pixelLength/maxTexelToBlurRatio/recipeBuckets → neededTexel/texelAtChosenScale/visibility/chosenScale/capped. Names expose adaptive downsampling inputs, not recovered thresholds. | DE:1157–1271 |

## Native material primitives and observed filter configuration

| Evidence / access | Exact component family and knobs | Provenance |
|---|---|---|
| Symbol / private | `Material.Layer` color/backdrop/chameleon/glass/sdf, opacity/blendMode; Glass lightAngle/strength/thickness/filters; Backdrop scale/color/hdrColor/filters; Chameleon fallbackColor/filters. | CE:47865–47892,48038–48063,48487–48493 |
| Symbol / private | `Material.Layer.Filter`: caFilter, brightness, saturation, colorCurves RGBA, colorMatrix + isPremultiplied, averageColor, gaussianBlur(radius:isOpaque:isDithered:), variableBlur with layer-index/image mask, luminanceCurve, displacementMap, chromaticAberrationMap, glassBackground(margin:maskLayerIndex:), edrGainMultiply(amount,scale,isAdaptive,allowsGroup). | CE:47893–48028 |
| Symbol / private | `Material.Layer.SDFLayer`: innerStroke/outerStroke/stroke, color, shadow(inset:color:radius:offset:knockout:inverted:), HDR `_v2` forms; mask, gradient(colors:distances:interpolations:), outputSDF(inset:range:), customFill; groups content/backdrop/backdropLayer/scaledBackdrop/compositing/passThrough. | CE:48172–48190,48380–48482 |
| Symbol / private | SDF `glassHighlight` / `glassHighlight_v2`: color/HDR, height/angle/appliesDisplayAngle/curvature/spread/amount/inset; `glassDisplacement`: inset/height/curvature/angle/maskInset; `GlassKeyFillHighlight`: separate key/fill angles/colors/amounts/heights/spreads, diffuse amount/height/spread scales, inset/curvature/display angle. `GradientContour`: start/end colors, radius/angle, gradientOffset, shadowGradientStart/End, shadowAlpha/shadowEffectOffset. | CE:48175–48184,48218–48379 |
| Symbol / private | SDF GroupLayer shapeFilter/gain/maxColorComponent/blend/opacity, backdrop-aware color matrix; Options preservesHue/allowsHitTesting/hitTestsAsOpaque/ignoresHitTesting/disallowsHitTesting. BackdropLayer updateRate/captureOnly/inverseMeshed/tracksLuminance/allowsWindowServerAware/scale. SDF options `_mergeElements`, `_ovalizeRoundedRectGradients`, ovalizationAmount. | CE:48068–48170,48181–48209 |
| Runtime / private filter objects / offscreen native macOS | `CABackdropLayer` + `glassBackground` inside `SwiftUI.SDFLayer`, `CASDFLayer`, `CASDFElementLayer`, `SDFPortalLayer`; content uses `vibrantColorMatrix` with inputBackdropAware=1, clamp=1. Separate SDF overlay opacity=0 with vibrancy clamp=1.2. | CR:47–145,160–258 |
| Runtime / same context | Button 58×24 vs plain glass 105×48: inner refraction amount −12/−24 and height 6/12; outer amount/height 0; refraction opacity 0 and distances −1,0; main blur radius 5, blur opacities .4,.4,1,1 (slot4 nil), distances 0,0,0,0. These two samples show size-dependent inputs, not a universal formula. | CR:57–76,170–189 |
| Runtime / same context | Face opacity1; color-matrix white1.125, black.08, saturation1.3; maxLuma/maxLumaSDR .6. Fill RGBA approximately (.00938275,.00938275,.00938275,.037531). `inputMaxHeadroom=1.2`, clamp1.308311, preserveHue0; SDR holding tone enabled0/white1, SDR gradient distances1,1, SDR shadow opacity0. | CR:77–83,122–130,190–196,235–243 |
| Runtime / same context | Bleed amount/height8.4 (button) /16.8 (plain glass), blur0, distances1,0, opacity0, darkenBlend0; bleed matrix white.5/black.125/saturation1. Shadow offset(0,8), amount/height/opacity/radius/blur/distanceOffset0, fill black alpha.3. Ring-shadow offset8/stroke4/blur5/opacity0/mask1. Values with opacity0 must not be described as visible bleed/shadows. | CR:84–112,197–225 |
| Runtime / same context | Key/fill highlight height1, angle π/2, spread2π/3 (including SDR), amount.5, effectOffset−1, colorBias−.1875; blur-fill radius8, lightenOpacity0, darkenOpacity.9, normalOpacity.537531; shadow vibrancy contribution0. Queried aberration amount/height/offset/angle were nil, **not evidence of active chromatic aberration**. | CR:113–134,226–247 |
| Runtime / ordinary material, same context | Separate `.regularMaterial` sample had `colorSaturate.inputAmount=2`, `gaussianBlur.inputRadius=60`, normalizeEdges1, dither1 and `CAChameleonLayer.opacity=.05`. It did not use the glassBackground radius5 path. | CR:146–159 |

All CR filter observations: `visible=false`, `key=false`, `backingScaleFactor=1`, Dark Aqua. No screenshot, pointer drag, active-window comparison, or appearance transition was performed by this slice. A filter input is not a perceptually equivalent CSS property.

## Public control microdetails

| Evidence / scope | Useful declared knobs | Provenance |
|---|---|---|
| API / macOS 26+, iOS/watchOS/visionOS 26+; tvOS unavailable | `Slider` value/in bounds/neutralValue/enabledBounds, current/minimum/maximum value labels, `ticks` builder and `SliderTick(value,label:)`; stepped overload `step` plus optional per-value tick; onEditingChanged. `sliderThumbVisibility(Visibility)`. This is discrete-value/tick configuration, not evidence of a particular magnetic detent threshold or haptic. | U:563–567,30421–30443,30476–30481 |
| API / macOS 14+ | `buttonRepeatBehavior(.automatic/.enabled/.disabled)` and environment. No public timing numbers declared here. | U:28790–28811 |
| API / macOS 12+, some variants 14+ | `buttonBorderShape` automatic/roundedRectangle/capsule/circle/custom roundedRectangle radius; also Shape conformance. | U:19683–19717 |
| API / macOS | `menuIndicator(Visibility)`; `menuOrder` automatic/fixed (priority explicitly unavailable macOS); `menuActionDismissBehavior` automatic/enabled (disabled explicitly unavailable macOS). Do not advertise persistent native menus via `.disabled` from this SDK. | U:5333–5353,18045–18063,26448–26459 |
| API / macOS | Menu styles automatic/button/borderedButton/borderlessButton; older showsMenuIndicator initializer deprecated in favor of menuIndicator. `SwitchToggleStyle` native macOS declaration. | U:3732–3771,4118–4155,11464–11489,20546–20571,22017–22064,31451–31478 |

## Private control details (DesignLibrary unless qualified)

All Symbol, private, available in the local Mac binary. DesignLibrary explicitly models idioms mac/pad/phone/tv/watch/carPlay/spatial/touchBar/universal; no claim all controls run the same path on all platforms. Exact initializer labels distinguish real knobs from inferred feel.

| Family | Meaningful states, variants and parameters | Provenance |
|---|---|---|
| Shared interaction | `InteractionState.idle/rollover/pressed/deeplyPressed/disabled`; `ControlStateValue.off/on/mixed`, `isEffectivelyOn`; `ControlTrackingEvents.began/entered/inside/exited/outside/endedInside/endedOutside/repeated/cancelled`. This is richer than a single Boolean pressed flag; deeplyPressed is not proof of force-click hardware semantics. | DE:577–583,651–665,842–861 |
| Control context | `ControlContext.scrollView/groupedForm/bar/glass/menuItem`; `GlassGroupContext.isFirstItemInGroup/isLastItemInGroup/isExclusiveInGroup/inGlassSidebar`; environment componentStyles keyed by `StylePlacement.knob/minTrack/maxTrack`; controlDisallowsGlassBacking, wantsPreSolariumMetrics, glassMaterialForeground. | DE:461–472,556–560,667–679,2193–2243 |
| Buttons | `Button(interactionState:isSelected:role:tintProminence:content:)`; roles default/destructive/primaryAction; styles automatic/glass/clearGlass/avPlayerGlass; tint prominence none/standard/increased; border shapes automatic/roundedRectangle/capsule/circular; `showsBorderOnlyOnRollover`; `ButtonForegroundStyle` includes same state plus isSelected; disclosure(isDisclosed:), help, arrows; `VerticalButtonSizingBehavior.automatic/system/fitted`; toolbar labels iconOnly/titleOnly/titleAndIcon leading/trailing. | DE:23–51,632–640,769–775,835–837,1780–1796,1877–1881,1968–1976 |
| Popup/menu buttons | `PopUpButton(interactionState:pullsDown:hidesIndicator:currentIndex:hiddenIndices:labels:)`; `showsBorderOnlyOnRollover`, `indicatorIdleBehavior`: buttonBorder/indicatorBorder/hidden. UE `MenuStyleConfiguration.primaryAction` and `onPresentationChanged` getters. No menu-open timing recovered. | DE:68–71,1925–1931; UE:10820–10824 |
| Slider geometry | `Slider(normalizedValue:normalizedNeutralValue:interactionState:isVertical:useSquareKnob:tickMarks:knobModifier:)`; bound overload axis/allowsTickMarkValuesOnly/gesturesEnabled/gestureAction. `Slider.TickMark(normalizedPosition:)`; SliderKnob(interactionState:knobSize:), SliderTrack(normalizedValue:normalizedNeutralValue:interactionState:isVertical:), SliderTickMarks(interactionState:knobWidth:tickMarks:). `SliderKnobVisibility.automatic/visible/hidden`; literal exported method `knobVisibilitiy`. | DE:38,92,569,784–788,1988–2019 |
| Slider customization | `CustomizableSlider(value:neutralValue:tickMarks:allowsTickMarkValuesOnly:axis:trackModifier:knobModifier:action:)`; `ColorSlider` gradient or leading/trailing colors, currentColor, position, showCheckerboardThroughKnob, gesturesEnabled, tracking action. | DE:59–60,736–737 |
| SwiftUI slider internals | `SliderStyle` / AutomaticSliderStyle / CapsuleSliderStyle / CustomizableTrackSliderStyle with trackModifier; `SliderStyleConfiguration` neutralValue/enabledBounds/skipDistance/discreteValueCount/marks/ticks/value/onEditingChanged; `SliderTintProminence.automatic/none/primary`, forceBridgedSliders/forceUnbridgedSliders. Not present in this public SDK interface. | UE:1255–1265,7395,8783,9268–9272,12375–12431,14702–14704,17489,18319,18490,18544 |
| Switch | `Switch` isOn or ControlStateValue, interactionState, optional onImage/offImage, custom knob closures taking Bool or (AnyView,Bool); `preferredContentSize(for: DesignIdiom)`; `tapSeed:Int8`. Tap seed existence is not a recovered pulse algorithm. | DE:2029–2051 |
| Segmented control | `SegmentedControl(interactionState:morphology:distribution:trackingMode:trackingPoint:selectionViewModifier:content:)`; morphology automatic/navigation/content, `glassLensingEffectEnabled`, `usesGlassLensingEffect`; distribution fit/fill/fillEqually/fillProportionally; tracking selectOne/selectAny/momentary/momentaryAccelerator. | DE:604,741–761,1760–1769 |
| Segment microdetails | Separate visualBounds and interactionBounds; `segmentState(isSelected:interactionState:)`, `segmentFixedWidth`, `segmentFocusState`, `segmentHasMenuIndicator`, segmentToolbarLabelMetrics; foreground style depends on morphology/state/selection; segmentedControlFallbackStyleEffect separates control and segment interaction state. UE tabsSegmentedControlStyle and _texturedSegmentedControlStyle. | DE:1900–1920,2258–2280; UE:18904,19084 |
| Stepper/repeat | `Stepper` independent increment/decrement states, value/min/max/increment/valueWraps, autorepeat, bordered, gesturesEnabled, gestureAction; canIncrement/canDecrement/isIncrementing; `AutorepeatBehavior.never/interval(Double,Double)` (unlabeled pair, do not guess order). SwiftUI environment `buttonRepeatTiming` private export exists; no repeat interval values recovered. | DE:2070–2097; UE:6277 |
| Window controls | `WindowControl(variant:interactionState:titlebarRevealAmount:flexTranslation:)`; variants close(Bool), minimize, expand, closeHUD, fullscreen enter/exit, screenSharing/screenRecording host/recipient. Boolean on close is unlabeled; do not invent its meaning. | DE:455–457,798–827 |
| Other small controls | `Dial(angle:interactionState:gesturesEnabled:gestureAction:)`; Checkbox/RadioButton on/off/mixed, state and label relative position above/below/leading/trailing; ColorWell selectedColor/isActive with separate well/button interaction states; Badge tintProminence; ProgressIndicator determinate(Double)/indeterminate × linear/circular; GroupBox contentInsets/backgroundVisibility. | DE:78,593–596,693–716,1955–1961,2101–2118 |
| Text-field shell | SearchField interactionState/content/leadingAccessory/trailingAccessory; TextField interactionState/isEmpty/disclosureButtonInteractionState; TextFieldDisclosureButton; searchFieldDisallowsGlass, searchFieldIsInScrollView, searchFieldAccessoryViewsNeedPadding. See “Text, numbers and content changes” for text rendering. | DE:85,1717,2126–2128,2227–2231,2255 |

### Native control runtime observations

| Evidence | Observation, not universal metrics | Provenance |
|---|---|---|
| Runtime / offscreen macOS | SwiftUI switch fitting/intrinsic size 54×24 for each requested mini/small/regular/large/extraLarge; observed bridge `SwiftUI.PlatformSwitch` → `AppKit._NSCoreHostingView<AppKitSwitch>`. This host measurement is not the painted knob's dimensions. | CR:1–28 |
| Runtime / same harness | Fixed-width160 slider fitting heights 12/14/16/20/20; glass and bordered button fitting sizes matched at (39×13),(47×20),(55×24),(59×28),(67×36) across the five sizes. Label/harness-specific, not a guarantee every glass/bordered button matches. | CR:1–21 |
| Runtime / same offscreen tree | Regular slider layer 272×16 with 6-high track, fill136 at sampled value, RenderBox drawing layer; focus-ring helper views for slider and button. No drag or active press sampled. | CR:28–46 |


## App choreography versus framework vocabulary

These are useful things to look for, but generic framework symbols do not establish their app-specific timing or implementation:

- **Recorded, macOS26 Siri/Control Center:** breathing caret; consequence-preview placeholder dissolve; suggestion absorption; action glyph → working ring; result-card budding/neck/pinch-off; content resolving from blur; anchored material pour; colour wash/bleed; quick blur-first dismissal; module-to-detail lift/morph; hover-revealed slider handle. See touches §1; the recording was not revalidated here.
- **House/community recipes:** press .97/.95, held knob 18→22, springy pill squash/stretch, clipped duplicate labels, shared sliding hover plate, neighbour-light echo, changed-digit roll, per-word glow, working shimmer/chase, skeleton shimmer, source-return/destination-send ghosts, undo flash, rejected-drop spring-back, busy-indicator delay/minimum visibility, quiet success check, one-time attention wiggle, hold-to-confirm fill, tooltip warm start and frequency/reduced-motion budgets. See touches §§3–10 and recipes.
- **Not established by this inventory:** Apple's exact Siri/Control Center application state machines, complete shader optics, universal hover/press/morph durations, knob geometry across styles, or actual delivery of every sensory effect. Do not promote a private name or one captured configuration into those claims.

## Rechecking the inventory

For the same installed build, `xcrun dyld_info -uuid IMAGE` identifies an image and `xcrun dyld_info -exports IMAGE | xcrun swift-demangle` produces the named export listing. The cached framework path is sufficient; extracting the full dyld cache is unnecessary. Use `lldb` on a small local SwiftUI process for loaded named getters/constant pools, and `dump(...)`/`Mirror` for initialized public values. Read surrounding SDK availability before treating a symbol as a native-Mac API. Compiler conformance/hash/accessor boilerplate and duplicate conditional declarations are not additional effects.

Public entry points: [Animation](https://developer.apple.com/documentation/swiftui/animation), [Transition](https://developer.apple.com/documentation/swiftui/transition), [Symbols](https://developer.apple.com/documentation/symbols), [ContentTransition](https://developer.apple.com/documentation/swiftui/contenttransition), [Glass](https://developer.apple.com/documentation/swiftui/glass), [ScrollTransitionConfiguration](https://developer.apple.com/documentation/swiftui/scrolltransitionconfiguration), [SensoryFeedback](https://developer.apple.com/documentation/swiftui/sensoryfeedback). Private names above are research evidence, not supported API contracts.
