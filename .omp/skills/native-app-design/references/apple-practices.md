# Apple's practices, distilled

What Apple's interfaces on **macOS, iOS and iPadOS** do that matters for ours: the choices behind how their apps look, move, read and feel, with the reasons and the numbers that define them. It is distilled from the whole HIG (173 pages), the WWDC design sessions, community measurements of iOS 26 and AppKit measured live, keeping only what changes a Aiden surface. Compliance, API walkthroughs, features our apps don't have and advice any designer already follows are left out. watchOS, tvOS, visionOS, CarPlay, games and technology integrations are out of scope.

How it relates to the other references: `apple-craft.md` explains *why* a surface looks expensive or cheap and maps it to our engine; `apple-layout.md` holds the layout evidence surface by surface; `apple-evidence.md` the primary-source evidence behind both; `layout-type.md`, `appearance.md`, `touches.md` and `effects.md` Aiden's measured tables and house recipes. Where one of them already says it, this file points there instead of repeating it. This is Apple's taste chapter by chapter, not Aiden policy: §0 sums it up, §18 lists where Aiden departs from it.

**Reading the bullets.** Each bullet is one practice: **the rule in bold**, then the reason and the numbers. A platform tag marks platform-specific rules: `[mac]`, `[iOS]`, `[iPad]`, `[iOS/iPad]`; untagged rules apply everywhere. Each subsection opens with a `Source:` line (HIG pages, fetched 2026-11-28; Liquid Glass revision of 2025-12). Facts from elsewhere carry their own tag: **[WWDC NNN @mm:ss]** (transcript timestamps can run up to ~25 s early), **[Runtime: macOS 27.x]** (measured live with AppKit), **[Community]** (outside measurement, with the iOS version), **[HIG archive]** (a web.archive.org snapshot of an older HIG page), **[API]** (Apple developer documentation). `#### Specs` tables hold the numbers; `#### Gaps` say what could not be established.

## Contents

- **0. The system behind the practices** — Apple's taste as 15 deciding rules: recede, respond, visible, context, proportion, floors
- **1. Interaction craft (WWDC)** — motion physics, gestures, teaching, principles, writing, navigation, menus, toolbars, pointer, symbols, glass, sound, haptics
- **2. Platforms and principles** — Restraint principles, per-platform density and reach, resize lessons, brand deferring to content.
- **3. Layout, spacing and typography** — Importance order, size classes, iPhone widths, legibility floors, Dynamic Type growth, iOS text styles.
- **4. Color, dark mode and materials** — Color by role, contrast variants, macOS roles, dark-mode traps, material thickness and vibrancy.
- **5. Icons, symbols and images** — symbol variants by container, icon consistency, optical centering, small-size drawing, app-icon layers
- **6. Motion** — gesture-matched, cancelable motion; glass as a transient state; Bounce versus Scale meaning
- **7. Input and interaction** — pointer effects and hit regions, Mac pointers, system gestures, touch on Mac, chords, focus
- **8. Accessibility, inclusion, writing** — redundant channels, spacing and size minimums, RTL mirroring rules, verb-first blame-free UI copy.
- **9. Buttons, menus and toolbars** — prominence by style, menu labels and grouping, menu bar structure, toolbar anatomy.
- **10. Windows and presentation** — choosing popover/sheet/window/alert, dismissal, alert wording, panels, scroll behavior.
- **11. Navigation and organization** — sidebars, splits, tabs, lists/outlines, disclosure, boxes, selectable labels, search placement and scope.
- **12. Controls and forms** — choosing over typing, field sizing and validation timing, segmented limits, sliders, toggle grammar.
- **13. Status and data display** — honest progress, unlabelled spinners, level fills, chart additions beyond apple-craft, web views.
- **14. Patterns** — interruption levels, modality, launch/restore, tips/tooltips, undo, drag-and-drop, settings, autosave, full screen.
- **15. System surfaces and AI** — notification and Live Activity taste, AI result presentation and control, media playback
- **16. iPhone and iPad metrics** — iOS 26 safe areas, display radii, floating bars, rows, sheets, alerts, keyboard heights
- **17. Measured AppKit metrics and timings** — macOS delays, drag thresholds, menus, control sizes, focus ring, alerts, system colors
- **18. Where Aiden departs from this** — a review list

## 0. The system behind the practices

Apple's taste, in one line: the interface gets out of the way. Content leads and chrome recedes, every touch answers on its first frame, nothing is hidden just to look clean, and each word, color, sound and motion earns its place. These rules decide the cases no page covers; how a surface looks (light-made edges, real shadow, colorless material, color only for meaning, derived geometry, symbols matched to text) is `apple-craft.md` §0.

- **The interface recedes; content leads.** Controls float in their own layer above content and never become content. Hierarchy comes from layout and grouping, not decoration: no custom bar backgrounds or borders, a scroll edge effect only where floating UI overlaps content, Mac chrome left neutral (§1, §3, §4, §10, [WWDC25 356](https://developer.apple.com/videos/play/wwdc2025/356/)).
- **Answer on the first frame; never make anyone wait.** A press shows on touch-down, motion never blocks input, and an animation people can act through is never "slow"; waiting for it is what makes it slow (§1).
- **The hand is in charge.** Track finger or pointer one-to-one, let every gesture be redirected mid-flight, hand release velocity to a spring and land throws where projected momentum points. Overshoot only after a gesture that carried momentum ([WWDC18 803](https://developer.apple.com/videos/play/wwdc2018/803/), §1, §6).
- **Space is a map.** Things leave along the path they came in, surfaces grow from the control that opened them and return to it, and a discrete animation moves the way the matching gesture would (§1, §6).
- **One primary action per view, ranked by style, not size.** One or two prominent buttons at most; options of equal standing share a size; the primary answers Return and is never destructive (§9).
- **Visible beats clean.** Essential features and key status stay on screen. Navigation is never hidden in a menu, hidden or disabled; unavailable menu items dim instead of vanishing; every hidden pane has several ways back (toolbar button + menu command + shortcut) (§1, §9, §11).
- **Gestures and shortcuts accelerate; they never replace.** Every action also has a visible route, standard gestures and chords keep their meaning, and anything that looks familiar behaves familiarly. On Mac every command lives in the menu bar, in the standard menus and order (App, File, Edit, Format, View, Window, Help) (§1, §7, §9).
- **The shape of the choice picks the control.** macOS: a checkbox for one setting, radio buttons for 2–5 exclusive choices, a pop-up beyond ~5, a switch only for emphasized or group settings. iOS: switches only in list rows, segmented controls ≤5 segments on iPhone, text or images but not both, and a pull-down needs ≥3 items. Keyboard focus goes to content (fields, lists), not to buttons (§7, §9, §12).
- **Keep people in context; undo beats confirmation.** Inline beats overlay; a popover only when its arrow says something; one modal at a time, used to switch modes, never for the look. Confirm a dismissal only when it loses input. Label undo with its result ("Undo Typing"), confirm only what can't be undone, and style as destructive only destruction people didn't explicitly choose (§1, §9, §10, §14).
- **Feedback in proportion to significance.** Routine results change quietly in place, alerts only for what people must know now, and sound and haptics only on the most significant moment, paired with a visible change. Silence is the default (§1, §14).
- **Teach through the interface, once.** Visible cues (clipped content, a grabber, a peeking neighbour) over explanation; explain only a gesture used everywhere, and only once; tips one at a time, at most about once a day (§1, §14).
- **Same app at every size.** Lay out by available width, never by device or orientation; only how much is visible changes (a tab bar becomes a sidebar), and resizing never permanently changes the layout (§1, §3, §11).
- **Floors are fixed numbers.** Targets: 44×44 pt default and 28×28 minimum on iOS/iPadOS, 28×28 and 20×20 on macOS, ~12 pt around bezeled controls and ~24 pt around unbezeled ones. Text: 13/10 pt default/minimum on macOS, 17/11 pt on iOS/iPadOS. Contrast: ≥4.5:1 up to 17 pt, ≥3:1 at 18 pt or bold. Nothing critical at a Mac window's bottom edge or in the home indicator's zone (§3, §8, §16).
- **Words are specific and short.** Buttons are verbs naming the outcome ("Keep Subscription", never Yes/No or Cancel/Confirm); more input takes an ellipsis ("Rename…"); errors are instructions next to the problem; status names the work ("Summarizing key themes from your notes"); never "we" (§1, §8, §9, §15).
- **Respect the system.** Follow light/dark, the accent color, Focus and interruption levels. On Mac, settings live in one place: the App menu item and ⌘, open a window titled after the current pane that reopens on the last pane, never a toolbar settings button. Never duplicate a system setting (§4, §14, §15).

## 1. Interaction craft (WWDC)

Apple's feel is physics in service of intent: input answers at once, motion is continuous and interruptible, and the system reads what the hand means instead of waiting for it to finish. Words, sound and teaching follow the same restraint. Spring presets, press timing and house recipes are in `touches.md`; this chapter keeps the reasons and the numbers behind them.

### Fluid motion and gesture
Source: [WWDC18 803 Designing Fluid Interfaces](https://developer.apple.com/videos/play/wwdc2018/803/) · [slides PDF](https://devstreaming-cdn.apple.com/videos/wwdc/2018/803lpnlacvg2jsndx/803/803_designing_fluid_interfaces.pdf) · [WWDC23 10158 Animate with springs](https://developer.apple.com/videos/play/wwdc2023/10158/) · [SwiftUI `Spring.init(duration:bounce:)`](https://developer.apple.com/documentation/swiftui/spring/init(duration:bounce:))

#### Response
- **Latency is the first thing people feel.** People are "really, really sensitive to latency"; lag adds mental burden and the tool stops feeling like an extension of you (the slides demo 10, 50, 100 and 200 ms). Look for it in taps and presses too, and for timers that creep in during design. [WWDC18 803 @5:33](https://developer.apple.com/videos/play/wwdc2018/803/) · [@6:23](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Let thought and gesture run in parallel.** A redirectable gesture is "way faster than thinking before doing": the iPhone X home gesture heads home, peeks at multitasking and changes course in one motion, where a non-redirectable one forces think → decide → gesture → release. Layer new gestures along the path of existing ones (page the Home Screen mid-swipe, use an app while it is still launching). [WWDC18 803 @6:49](https://developer.apple.com/videos/play/wwdc2018/803/) · [@8:32](https://developer.apple.com/videos/play/wwdc2018/803/) · [@8:57](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Read changes in motion from the motion, not from timers.** The multitasking pause is detected from the spike in finger acceleration ("the faster you stop, the faster we can detect it"); waiting for low velocity over time was too slow. [WWDC18 803 @10:37](https://developer.apple.com/videos/play/wwdc2018/803/) · [@11:02](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Things leave and return along symmetric paths.** A view that slides in from the right leaves to the right, which also says it can be dragged back that way. Sliding in from the right and dismissing downward "feels disconnected and confusing", unless the element is being sent somewhere. [WWDC18 803 @11:52](https://developer.apple.com/videos/play/wwdc2018/803/) · [@12:44](https://developer.apple.com/videos/play/wwdc2018/803/) · [@13:09](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Intermediate states grow toward the final state, in the gesture's direction.** Control Center modules grow "up and out towards your finger" as you press, then pop open. [WWDC18 803 @13:36](https://developer.apple.com/videos/play/wwdc2018/803/) · [@14:01](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Light input, amplified output.** Build an inertial profile from position, velocity, speed and force and extend it: a flick keeps scrolling, swipe-home needs little screen time. Taps deserve a satisfying response too; it signals the interface understood. [WWDC18 803 @14:26](https://developer.apple.com/videos/play/wwdc2018/803/) · [@15:17](https://developer.apple.com/videos/play/wwdc2018/803/) · [@16:36](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Rubber-band at boundaries; never stop dead.** Hard stops feel "harsh and disconcerting", and people can't tell a frozen phone from one at the edge of the content. When tracking passes from one object to another (the Dock, then the app), both move in smooth curves, with no moment where one hits a wall. [WWDC18 803 @17:01](https://developer.apple.com/videos/play/wwdc2018/803/) · [@17:27](https://developer.apple.com/videos/play/wwdc2018/803/) · [@17:53](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Smooth frames: "it's not just about framerate. It's what's in the frames."** Too much change between adjacent frames strobes; encode speed within each frame with motion blur or stretching (the launching icon stretches toward the app). Recipe: touches §2. [WWDC18 803 @18:44](https://developer.apple.com/videos/play/wwdc2018/803/) · [@19:59](https://developer.apple.com/videos/play/wwdc2018/803/)
- **End motion imperceptibly.** Scrolling coasts to a stop on constant friction ("predictable, and very easy to master") with no discernible stop moment, so content always feels ready to grab again: "You don't have to wait for anything to finish." [WWDC18 803 @28:45](https://developer.apple.com/videos/play/wwdc2018/803/) · [@29:11](https://developer.apple.com/videos/play/wwdc2018/803/) · [@29:36](https://developer.apple.com/videos/play/wwdc2018/803/)

#### Springs
- **Behavior, not animation.** Motion is a conversation between the person and the object: a spring pulls the current value toward a target and is always ready to retarget, so avoid the word "duration" for it. Conceptually heavier things get more mass (app cards) than light ones (photos). [WWDC18 803 @20:53](https://developer.apple.com/videos/play/wwdc2018/803/) · [@31:44](https://developer.apple.com/videos/play/wwdc2018/803/) · [@34:47](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Springs are the only animation that stays continuous from rest and from a velocity.** Keep position and velocity continuous; ease-in-out can't take an initial velocity, so a thrown object "jerks to a halt"; linear is for repeating spinners, never movement. An interrupted spring carries its current velocity toward the new target. [WWDC23 10158 @1:48](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@3:58](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@4:51](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@14:42](https://developer.apple.com/videos/play/wwdc2023/10158/)
- **Springs don't mean bounce.** Non-bouncy springs are used "all over iOS". Start at 100% damping: "A spring doesn't need to overshoot," and devices are tools. When unsure, bounce 0. [WWDC23 10158 @6:15](https://developer.apple.com/videos/play/wwdc2023/10158/) · [WWDC18 803 @36:03](https://developer.apple.com/videos/play/wwdc2018/803/) · [WWDC23 10158 @21:17](https://developer.apple.com/videos/play/wwdc2023/10158/)
- **Overshoot rewards momentum, and only momentum.** Without it, motion after a momentum gesture "can often feel broken or unsatisfying". Music opens Now Playing from a tap at 100% damping (a tap has no momentum) and swipe-to-dismiss uses 80%. [WWDC18 803 @36:28](https://developer.apple.com/videos/play/wwdc2018/803/) · [@37:22](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Three spring shapes.** Bounce > 0 overshoots, 0 is critically damped with a long tail, < 0 is flattened (overdamped) and models decaying velocity like a scroll view's. Choose the duration for pacing first, then the bounce for character; "Be cautious about using values higher than around 0.4". Keep spring values consistent with the app's character. Presets, conversion to stiffness and damping, and why nothing waits for the settling time: touches §2. [WWDC23 10158 @10:18](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@16:00](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@20:25](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@20:50](https://developer.apple.com/videos/play/wwdc2023/10158/) · [@21:45](https://developer.apple.com/videos/play/wwdc2023/10158/)
- **Bounce can be a functional hint.** The cover-sheet Flashlight bounces on a light tap, teaching that a firmer press turns it on. Make bounciness purposeful, balancing character with utility. [WWDC18 803 @37:48](https://developer.apple.com/videos/play/wwdc2018/803/) · [@48:01](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Behaviors are one family.** Flick scrolling and tap-status-bar-to-top use different behaviors but should feel the same; people learn one and pick up the others "because we learn through repetition". Behaviors extend beyond motion into light, color, sound and haptics. [WWDC18 803 @38:38](https://developer.apple.com/videos/play/wwdc2018/803/) · [@39:54](https://developer.apple.com/videos/play/wwdc2018/803/) · [@40:45](https://developer.apple.com/videos/play/wwdc2018/803/)

#### Throws
- **A throw lands where the motion points, not at the nearest spot.** The FaceTime PiP has four invisible corner endpoints; choosing the nearest by position alone forces a drag past halfway and ignores flicks. Project the momentum with scrolling's deceleration (reusing people's learned sense of how far content travels), send the object to the endpoint nearest the projection, never show the projection, and project scale and rotation too. [WWDC18 803 @41:35](https://developer.apple.com/videos/play/wwdc2018/803/) · [@44:35](https://developer.apple.com/videos/play/wwdc2018/803/) · [@47:11](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Projection formula (slides): `project(v, r) = (v / 1000) × r / (1 − r)`, where `r = UIScrollView.DecelerationRate.normal`; projected = value + project(velocity).** Its slide code comment: "distance travelled after decelerating to zero velocity at a constant rate", and is then used to retarget the spring. [WWDC18 803 @46:19](https://developer.apple.com/videos/play/wwdc2018/803/) · [slides](https://devstreaming-cdn.apple.com/videos/wwdc/2018/803lpnlacvg2jsndx/803/803_designing_fluid_interfaces.pdf)

#### Gestures
- **Highlight on touch-down, commit on touch-up, with an extra margin around the tap area.** Dragging out cancels and dragging back re-arms; the margin keeps a drifting touch from cancelling. Recipe: touches §3. [WWDC18 803 @50:07](https://developer.apple.com/videos/play/wwdc2018/803/) · [@50:32](https://developer.apple.com/videos/play/wwdc2018/803/) · [@50:57](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Start a swipe only after hysteresis: "usually 10 points in iOS."** That is also the moment to lock its direction (horizontal vs vertical). [iOS] [WWDC18 803 @51:49](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Keep the grab point and hand off the velocity.** Never snap the content's center to the finger; on release use the touch history, not the last position. Content stops tracking one-to-one only where it ends, and that break itself signals the end. [WWDC18 803 @52:15](https://developer.apple.com/videos/play/wwdc2018/803/) · [@52:40](https://developer.apple.com/videos/play/wwdc2018/803/) · [@53:05](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Feedback is continuous through the gesture.** The Flashlight button scales with touch pressure; recognizers that fire only at the end of a gesture can't do that, so build on continuous input that exposes position, velocity, pressure and touch size. [WWDC18 803 @53:30](https://developer.apple.com/videos/play/wwdc2018/803/) · [@54:22](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Avoid double-tap where you can: it delays every single tap.** In Photos, double-tap-to-zoom delays tap-to-show-chrome by "about half a second". Where meanings conflict (double tap = like in social apps, zoom in Photos and Maps), a visible button is the primary route and the gesture a shortcut. [WWDC18 803 @56:04](https://developer.apple.com/videos/play/wwdc2018/803/) · [@56:32](https://developer.apple.com/videos/play/wwdc2018/803/) · [WWDC21 10126 @14:26](https://developer.apple.com/videos/play/wwdc2021/10126/)

### Teaching and discoverability
Source: [WWDC18 803 Designing Fluid Interfaces](https://developer.apple.com/videos/play/wwdc2018/803/) · [WWDC21 10126 Discoverable design](https://developer.apple.com/videos/play/wwdc2021/10126/) · [WWDC23 10229 Make features discoverable with TipKit](https://developer.apple.com/videos/play/wwdc2023/10229/) · [WWDC18 801 The Qualities of Great Design](https://developer.apple.com/videos/play/wwdc2018/801/)

- **People should know what they can do, and how, before touching anything.** They skip onboarding tutorials and won't remember them, so the interface stands on its own; people remember what they discover themselves, and tooltips and pointing arrows mostly reassure the designer. [WWDC21 10126 @0:37](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@1:31](https://developer.apple.com/videos/play/wwdc2021/10126/) · [WWDC18 801 @28:24](https://developer.apple.com/videos/play/wwdc2018/801/)
- **Teach hidden gestures with portable cues.** Clip a scrolling list at its edge, show a page indicator for pages, a grabber for sliding panes, peeking neighbours for horizontal swipes; lift the grabbable part onto its own plane (the switch knob floats above its track). [WWDC18 803 @57:50](https://developer.apple.com/videos/play/wwdc2018/803/) · [@58:40](https://developer.apple.com/videos/play/wwdc2018/803/) · [WWDC21 10126 @16:10](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Make the discrete animation match the gesture, so one teaches the other.** Safari's close button slides the tab left, hinting you can swipe it; tapping back triggers a slide-down that hints swipe-down works. [WWDC18 803 @59:30](https://developer.apple.com/videos/play/wwdc2018/803/) · [WWDC21 10126 @15:44](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Explain a gesture only if it is used repeatedly in many places: once, up front, then reinforce it.** Never explain intermittently used gestures, because people won't remember. [WWDC18 803 @59:55](https://developer.apple.com/videos/play/wwdc2018/803/) · [@60:20](https://developer.apple.com/videos/play/wwdc2018/803/)
- **Don't hide features for minimalism.** "The most minimal user interfaces might not be usable or simple". Rank features by importance and frequency from the user's view: essential and frequent ones visible, rarely changed preferences one tap away. [WWDC21 10126 @3:12](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@5:21](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@7:07](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Label icons; even recognizable ones are vague.** A camera can mean photo, scan or QR. Use a text label when no clear symbol exists: a pencil or checkmark is ambiguous for Select or Edit. [WWDC21 10126 @10:06](https://developer.apple.com/videos/play/wwdc2021/10126/) · [WWDC25 356 @15:10](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Solve the blank page problem with example inputs.** Suggest what a search accepts (ingredients, places, friends). [WWDC21 10126 @10:57](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Teach in context, with state.** Camera's outline guides framing, the shutter stays disabled with an explanation until the framing is valid, and a haptic marks the moment: information when relevant, not upfront. [WWDC21 10126 @11:50](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Group by people's behavior and motivation, not raw attributes, in titled sections.** Ingredient categories don't scale; an unsorted wall of equal items overwhelms. [WWDC21 10126 @17:52](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@21:20](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Recommendations explain themselves and stay editable.** Disclose the implicit input ("Because you added avocado toast."), let feedback state its effect ("Suggest toast like this" / "less", where a heart or thumbs stays ambiguous), and put the edit inline, not behind "More Options". [WWDC21 10126 @22:37](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@25:13](https://developer.apple.com/videos/play/wwdc2021/10126/) · [@27:52](https://developer.apple.com/videos/play/wwdc2021/10126/)
- **Tips: actionable, earned, one at a time, then gone.** The title is a direct action phrase naming the feature, the message a memorable benefit; never promotions, error messages or anything needing no action. A popover tip points without changing the screen; an inline tip reflows so nothing is blocked. Show it only to people who'd benefit, after organic discovery (e.g. 3 visits in 5 days), never several at once, about one per 24 h, and retire it once the action is done or after a display cap (e.g. 5). [WWDC23 10229 @1:48](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@2:15](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@4:02](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@5:22](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@6:39](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@9:18](https://developer.apple.com/videos/play/wwdc2023/10229/) · [@11:01](https://developer.apple.com/videos/play/wwdc2023/10229/)

### Design principles
Source: [WWDC17 802 Essential Design Principles](https://developer.apple.com/videos/play/wwdc2017/802/) · [WWDC18 801 The Qualities of Great Design](https://developer.apple.com/videos/play/wwdc2018/801/) · [WWDC18 802 Intentional Design](https://developer.apple.com/videos/play/wwdc2018/802/)

- **Every screen answers the wayfinding questions.** "Where am I? Where can I go? What will I find when I get there? What's nearby? And how do I get out?" Wayfinding gets more specific the deeper people go, highlights the current location relative to others, and always offers a way back to somewhere familiar. [WWDC17 802 @8:36](https://developer.apple.com/videos/play/wwdc2017/802/) · [@9:28](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Four kinds of feedback: status, completion, warning, error.** Feedback must be "clear, immediate, and understandable." Repeat status where a mistake would be costly (Camera shows recording with a red dot, a running timecode and the record button's state); confirm every action, automatic ones especially, discreetly "but they're hard to ignore." [WWDC17 802 @12:26](https://developer.apple.com/videos/play/wwdc2017/802/) · [@13:17](https://developer.apple.com/videos/play/wwdc2017/802/) · [@16:18](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Infer what people meant instead of throwing an error.** Things 3 turns the nonexistent "June 31" into July 1, with no alert or warning. Validate inline, so people correct course before they hit an error later. [WWDC17 802 @17:09](https://developer.apple.com/videos/play/wwdc2017/802/) · [@17:34](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Surface key status at higher levels; don't remove it just to look cleaner.** Removing Mail's badges would cut clutter but force people to open each message. Weigh visibility against density: packed interfaces slow decisions, especially for new users. [WWDC17 802 @21:23](https://developer.apple.com/videos/play/wwdc2017/802/) · [@21:49](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Use the platform's glyph, not your cross-platform or web one.** Reusing another platform's share glyph for consistency is "a perfectly rational and reasonable thing to do, but it is not the right call." People's expectations come mostly from other apps on the platform. [iOS] [WWDC17 802 @24:23](https://developer.apple.com/videos/play/wwdc2017/802/) · [@25:14](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Don't make something look familiar but behave differently.** The "Morty faucet" looked normal but worked differently. Change an established mental model only for a proven, clear win, never "just for the sake of it". [WWDC17 802 @33:41](https://developer.apple.com/videos/play/wwdc2017/802/) · [@34:31](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Controls sit near, group with and take the shape of what they affect.** Proximity and grouping matter more as the interface grows, most on Mac; switch order mirrors the lights' layout; a dial for rotation, a horizontal slider for a horizontal property. A control that needs a label to explain its mapping is a telltale sign of a poor mapping, and the label is a poor fix. [WWDC17 802 @35:48](https://developer.apple.com/videos/play/wwdc2017/802/) · [@37:31](https://developer.apple.com/videos/play/wwdc2017/802/) · [@38:50](https://developer.apple.com/videos/play/wwdc2017/802/) · [@39:40](https://developer.apple.com/videos/play/wwdc2017/802/) · [@40:55](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Affordance needs only minimal cues.** Rounded corners can be enough to signal a button; a knob's subtle shadow says it moves independently of the track; Weather's content nudges up when tapped, hinting it scrolls. Whatever is interactive must look it. [WWDC17 802 @44:44](https://developer.apple.com/videos/play/wwdc2017/802/) · [@45:35](https://developer.apple.com/videos/play/wwdc2017/802/) · [@46:00](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Progressive disclosure, modeled on the print dialog.** Show only printer, copies and page range and keep the rest one click away. Surface the most useful 20%, but beware burying what people wanted; earlier choices can make later options irrelevant, so don't show those. [WWDC17 802 @47:41](https://developer.apple.com/videos/play/wwdc2017/802/) · [@48:58](https://developer.apple.com/videos/play/wwdc2017/802/) · [@50:14](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Reflectional symmetry for balance, translational symmetry for order.** Center key elements on a median line and counterbalance the rest (Weather, Camera, Clock, Phone); repeat like elements at an even cadence (Clock's city list). [WWDC17 802 @54:54](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Don't overdo any principle.** "Too much feedback is annoying. Too much visibility is distracting. Too much progressive disclosure can make work flows inefficient." [WWDC17 802 @57:29](https://developer.apple.com/videos/play/wwdc2017/802/)
- **Nothing random.** "If something is quality, it implies that there is nothing random about it." Uneven panel gaps read as poor craft; swipe animations track the gesture precisely. The goal is an interface that recedes: "You're not at all aware of an interface which has been well designed." [WWDC18 801 @8:14](https://developer.apple.com/videos/play/wwdc2018/801/) · [@9:31](https://developer.apple.com/videos/play/wwdc2018/801/) · [@26:43](https://developer.apple.com/videos/play/wwdc2018/801/) · [@49:45](https://developer.apple.com/videos/play/wwdc2018/801/)
- **Secondary surfaces set the whole app's quality.** A rushed Settings UI hurts how people feel about the whole app; intentions are felt. [WWDC18 801 @18:07](https://developer.apple.com/videos/play/wwdc2018/801/)
- **Simplify radically for the moment of use; remove choices that cause inertia.** iTranslate Converse is one big hold-to-talk button a stranger can use cold; Streaks starts a workout from one tap because "Each step… requires a choice." Drop a literal metaphor when its constraints add work, and keep its spirit. [WWDC18 802 @6:05](https://developer.apple.com/videos/play/wwdc2018/802/) · [@12:23](https://developer.apple.com/videos/play/wwdc2018/802/) · [@14:58](https://developer.apple.com/videos/play/wwdc2018/802/)
- **Personality only works on top of a solid app, and people can dial it down.** Carrot Weather's edgy voice works because key information stays readable and navigation simple, and a slider tones it down. [WWDC18 802 @26:31](https://developer.apple.com/videos/play/wwdc2018/802/) · [@26:56](https://developer.apple.com/videos/play/wwdc2018/802/)

### Writing
Source: [WWDC17 813 Writing Great Alerts](https://developer.apple.com/videos/play/wwdc2017/813/) · [WWDC22 10037 Writing for interfaces](https://developer.apple.com/videos/play/wwdc2022/10037/) · [WWDC24 10140 Add personality to your app through UX writing](https://developer.apple.com/videos/play/wwdc2024/10140/) · [WWDC25 404 Make a big impact with small writing changes](https://developer.apple.com/videos/play/wwdc2025/404/)

- **An alert has to pass "do people really need to know this, and do they need to know this now?"** Unless the answer is a resounding yes, don't interrupt. Alerts are not settings or multiple-choice questions, expose no error codes, and never fix a preventable problem: state the rule up front and disallow invalid input instead. [WWDC17 813 @2:02](https://developer.apple.com/videos/play/wwdc2017/813/) · [@2:54](https://developer.apple.com/videos/play/wwdc2017/813/) · [@3:45](https://developer.apple.com/videos/play/wwdc2017/813/) · [@4:11](https://developer.apple.com/videos/play/wwdc2017/813/)
- **An alert reads from its title and buttons alone.** The title states the point in one sentence; the message adds the cause only if needed; buttons name the outcome. "Cancel download?" with "Cancel / OK" is confusing; "Cancel Platinum Subscription?" with Cancel Subscription / Keep Subscription is clear. [WWDC17 813 @5:30](https://developer.apple.com/videos/play/wwdc2017/813/) · [@5:56](https://developer.apple.com/videos/play/wwdc2017/813/) · [@8:02](https://developer.apple.com/videos/play/wwdc2017/813/) · [WWDC22 10037 @13:51](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@15:12](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **If an action leads elsewhere, take people there.** Don't leave it to Back or the main screen: an error's primary button goes to the fix ("Add Payment Method"), the secondary is "Not Now". [WWDC17 813 @5:56](https://developer.apple.com/videos/play/wwdc2017/813/) · [WWDC22 10037 @15:38](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **Each screen has one purpose, at the top; headers and buttons stand on their own.** People don't read screen text in order. An oversized secondary button wrongly implies it's required; let imagery carry what it already says. [WWDC22 10037 @3:12](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@3:38](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@4:04](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@4:56](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **Anticipate the likely choice and the next question.** Clock's sheet puts "Change Next Alarm Only" first; Maps adds "8 minutes to Home … traffic is light"; a flow that isn't done says so ("Almost Ready … card activation may take a few minutes"). [WWDC22 10037 @7:11](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@7:40](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@10:17](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **Put instructions where the eye already is.** Panorama's text sits right below the arrow "because that's where you're looking." Mid-activity, one large clearly labeled button; detail once people stop. [WWDC22 10037 @11:36](https://developer.apple.com/videos/play/wwdc2022/10037/) · [@12:30](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **Voice is constant; tone follows the moment.** Apple's voice is clarity, simplicity, friendliness, helpfulness, dialed up or down, never fully off. When someone is blocked, turn helpfulness and clarity up and friendliness down: say exactly what to do "and then gets out of the way". For serious news be direct and give the data (120 BPM, 10 minutes, 9:59 AM). [WWDC24 10140 @1:28](https://developer.apple.com/videos/play/wwdc2024/10140/) · [@3:45](https://developer.apple.com/videos/play/wwdc2024/10140/) · [@15:05](https://developer.apple.com/videos/play/wwdc2024/10140/) · [@16:53](https://developer.apple.com/videos/play/wwdc2024/10140/)
- **Exclamation points only when the moment earns it; no interjections, apologies or minimizing.** "they can look silly when they're frequent"; "Uh oh"/"oops" sound unserious, "We're sorry" insincere, and "10 short minutes!" makes light of a problem. [WWDC22 10037 @9:51](https://developer.apple.com/videos/play/wwdc2022/10037/) · [WWDC25 404 @4:01](https://developer.apple.com/videos/play/wwdc2025/404/) · [@5:19](https://developer.apple.com/videos/play/wwdc2025/404/)
- **"your app doesn't have a minimum word count".** Cut filler adverbs and adjectives ("Simply enter your license plate number to quickly pay" → "Enter your license plate number to pay for parking"); keep a word only when it names behavior ("automatically" for a pet feeder); merge restated ideas into one ("Delivery delayed 10 minutes"). [WWDC25 404 @0:07](https://developer.apple.com/videos/play/wwdc2025/404/) · [@1:51](https://developer.apple.com/videos/play/wwdc2025/404/) · [@3:11](https://developer.apple.com/videos/play/wwdc2025/404/) · [@6:11](https://developer.apple.com/videos/play/wwdc2025/404/)
- **Lead with the why.** "To get reservation updates, enter your phone number." A headline instructs; its description adds new information (the why), not a restatement. [WWDC25 404 @7:02](https://developer.apple.com/videos/play/wwdc2025/404/) · [@14:24](https://developer.apple.com/videos/play/wwdc2025/404/)
- **One term, one button name, everywhere.** Keep a word list of terms to use and avoid ("alias", never user name or handle); the same action keeps the same label across a flow; a button reuses the verb of its sentence ("pair" → "Start Pairing"). [WWDC25 404 @9:12](https://developer.apple.com/videos/play/wwdc2025/404/) · [@11:23](https://developer.apple.com/videos/play/wwdc2025/404/) · [@13:58](https://developer.apple.com/videos/play/wwdc2025/404/) · [WWDC24 10140 @2:50](https://developer.apple.com/videos/play/wwdc2024/10140/)
- **Empty states say what's missing and how content will appear.** "No Saved Episodes … Save episodes you want to listen to later, and they'll show up here", not "Nothing strike your fancy?". [WWDC22 10037 @16:31](https://developer.apple.com/videos/play/wwdc2022/10037/)
- **Specific beats generic.** "Save your money" → "Customize your long-term investment strategy". Read it out loud: it should sound conversational, like talking to a friend. [WWDC24 10140 @11:06](https://developer.apple.com/videos/play/wwdc2024/10140/) · [WWDC22 10037 @22:47](https://developer.apple.com/videos/play/wwdc2022/10037/)

### Navigation and presentation
Source: [WWDC22 10001 Explore navigation design for iOS](https://developer.apple.com/videos/play/wwdc2022/10001/) · [WWDC19 808 What's New in iOS Design](https://developer.apple.com/videos/play/wwdc2019/808/) · [WWDC20 10206 Designed for iPad](https://developer.apple.com/videos/play/wwdc2020/10206/) · [WWDC25 208 Elevate the design of your iPad app](https://developer.apple.com/videos/play/wwdc2025/208/) · [WWDC22 10009 What's new in iPad app design](https://developer.apple.com/videos/play/wwdc2022/10009/) · [WWDC18 802 Intentional Design](https://developer.apple.com/videos/play/wwdc2018/802/)

- **Top-level sections say what the app does.** Don't name a tab "Home": it's "a copout" that avoids deciding and masks what the app does; a catch-all Home tab duplicating functionality confuses (duplicating content organized differently is fine). Balance functionality across tabs; don't overload the first. [iOS/iPad] [WWDC18 802 @32:06](https://developer.apple.com/videos/play/wwdc2018/802/) · [iOS] [WWDC22 10001 @3:04](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@8:21](https://developer.apple.com/videos/play/wwdc2022/10001/)
- **Never switch tabs for people; never hide the tab bar during push.** Tab-jumping from a view element is "jarring and disorienting"; a persistent bar preserves each tab's state. [iOS] [WWDC22 10001 @10:30](https://developer.apple.com/videos/play/wwdc2022/10001/)
- **A disclosure chevron always means push.** Push drills in (more specific content, fewer options), back shows the previous screen's title, and push direction flips for right-to-left. [iOS] [WWDC22 10001 @13:06](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@15:48](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@16:16](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@16:41](https://developer.apple.com/videos/play/wwdc2022/10001/)
- **"Modals are for switching modes."** Not for the animation or look: a child view continues a task (event details), a modal starts a distinct workflow (editing the event); frequently toggled or long-dwell flows push (Messages chats). [WWDC19 808 @22:23](https://developer.apple.com/videos/play/wwdc2019/808/) · [iOS] [WWDC22 10001 @17:08](https://developer.apple.com/videos/play/wwdc2022/10001/)
- **Modal bar: Cancel leading, a bold affirmative verb trailing, disabled until required input exists.** Confirm Cancel only if data was entered; use the close "X" only for modals without input, because with input it raises "what happens if I tap close?". [iOS] [WWDC22 10001 @21:03](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@21:53](https://developer.apple.com/videos/play/wwdc2022/10001/) · [@22:18](https://developer.apple.com/videos/play/wwdc2022/10001/)
- **Card sheets keep the task behind them in view.** The peek reminds people of the task they left. A swipe down anywhere dismisses (scrolled content first scrolls to the top); where swiping mustn't dismiss (vertical gestures, a mandatory decision) the card bounces back and can ask how to proceed; the buttons stay regardless. [iOS] [WWDC19 808 @19:23](https://developer.apple.com/videos/play/wwdc2019/808/) · [@19:48](https://developer.apple.com/videos/play/wwdc2019/808/) · [@20:41](https://developer.apple.com/videos/play/wwdc2019/808/) · [@21:07](https://developer.apple.com/videos/play/wwdc2019/808/)
- **Tab bar and sidebar are one navigation element at two widths.** Sparse tab bars become a sidebar on large displays, with the old tabs at its top; compact width keeps a tab bar with the same top-level items; let people switch, and when unsure start with a tab bar. [iPad] [WWDC20 10206 @15:46](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@21:59](https://developer.apple.com/videos/play/wwdc2020/10206/) · [WWDC25 208 @2:22](https://developer.apple.com/videos/play/wwdc2025/208/) · [@2:47](https://developer.apple.com/videos/play/wwdc2025/208/) · [WWDC25 219 @8:14](https://developer.apple.com/videos/play/wwdc2025/219/)
- **A sidebar is a jumping-off point, not the whole app.** If it needs lots of scrolling and expanding it no longer works; user collections nest under collapsible headers below the primary places, with an add button at the bottom of each, and two routes to the same content are "totally fine". Outlined glyphs in sidebars, filled in tab bars, and never both in one view. [iPad] [WWDC20 10206 @22:25](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@23:18](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@23:45](https://developer.apple.com/videos/play/wwdc2020/10206/) · [iOS/iPad] [WWDC20 10206 @24:37](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@25:29](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **Update part of the screen, not all of it.** "Avoid big full-screen transitions in favor of updating part of the screen at a time"; with navigation and content visible together, drop targets are already on screen when a drag starts. [iPad] [WWDC20 10206 @2:42](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@3:35](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **Keep people in context instead of overlaying.** Files renames inline so neighbouring names stay usable as reference: "wherever you have an overlay or you're blocking out part of the screen, see if you can keep people in context." A popover only when its arrow gives context (an event in its day, yes; a "Calendars" button, no); use modals even less on Mac. [iPad] [WWDC20 10206 @6:10](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@6:36](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@7:55](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **Show more while it stays readable.** Files' smaller icons show "almost 300% as many": "As long as your text is readable, you should see if you can show more on screen." [iPad] [WWDC20 10206 @4:54](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **Stay responsive while animating, and let gestures through dismissal.** Menus can be scrubbed in one gesture while still animating in; a tap outside a menu only dismisses it, but a scroll started outside dismisses it and scrolls the content in one gesture. Complaints of slow animations come from having to wait for them. [WWDC20 10206 @13:37](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@14:28](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@15:21](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **"Resizing an app should not permanently alter its layout. Be opportunistic about reverting back to the starting state."** Treat orientation and floating windows as width changes, and keep intentionally grouped content together as the layout adapts. [iPad] [WWDC25 208 @2:47](https://developer.apple.com/videos/play/wwdc2025/208/) · [@3:42](https://developer.apple.com/videos/play/wwdc2025/208/) · [WWDC25 356 @14:43](https://developer.apple.com/videos/play/wwdc2025/356/)
- **One document per window, each named for its document.** Replacing the one window's document clears prior context, and the window list is useless when names are generic. [iPad] [WWDC25 208 @7:16](https://developer.apple.com/videos/play/wwdc2025/208/) · [@7:45](https://developer.apple.com/videos/play/wwdc2025/208/)
- **Search placement states its scope.** Top-trailing in the bar only when it filters the current screen; app-wide search gets its own place (a search tab). Back/forward buttons only for hierarchies with frequent jumps, and only navigation sits leading of the title. [iPad] [WWDC22 10009 @8:36](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@9:27](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **Tab bar accessory views only for persistent features (playback), never a screen's own action like checkout.** [iOS] [WWDC25 356 @10:14](https://developer.apple.com/videos/play/wwdc2025/356/)

### Menus
Source: [WWDC20 10205 Design with iOS pickers, menus and actions](https://developer.apple.com/videos/play/wwdc2020/10205/) · [WWDC19 808 What's New in iOS Design](https://developer.apple.com/videos/play/wwdc2019/808/) · [WWDC19 809 Designing iPad Apps for Mac](https://developer.apple.com/videos/play/wwdc2019/809/) · [WWDC25 208 Elevate the design of your iPad app](https://developer.apple.com/videos/play/wwdc2025/208/) · [WWDC22 10009 What's new in iPad app design](https://developer.apple.com/videos/play/wwdc2022/10009/) · [WWDC25 356 Get to know the new design system](https://developer.apple.com/videos/play/wwdc2025/356/)

- **Menus open right next to the tap point: fast, light, no dimming, no Cancel item.** Tapping outside dismisses with no change, so the menu focuses "only on the actions to move forwards"; both press-drag-release and tap-then-tap work. Action sheets and popovers were heavier: dimming, oversized rows, finger travel across the screen. [iOS/iPad] [WWDC20 10205 @0:58](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@1:23](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@2:43](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@3:08](https://developer.apple.com/videos/play/wwdc2020/10205/)
- **Menus disambiguate, navigate and select.** Start from a clear action, then ask the specific question (Add → what to add); touch and hold Back to list previous pages; check marks on the selected item (a Sort button). [iOS/iPad] [WWDC20 10205 @3:58](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@4:48](https://developer.apple.com/videos/play/wwdc2020/10205/)
- **A More menu for secondary actions, but not for everything.** Hiding every action puts primary ones behind a tap and hides what the view can do (Messages keeps Compose prominent). Secondary options can sit on an alternate gesture: tap the tabs button to manage tabs, hold it for related actions. [iOS/iPad] [WWDC20 10205 @5:16](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@6:08](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@6:36](https://developer.apple.com/videos/play/wwdc2020/10205/)
- **Confirm destruction away from the control that started it.** Deleting from a menu asks in an action sheet at the bottom (a popover on iPad); the finger travel "serves as enough friction", while a confirm inside the menu makes accidental deletion "far too easy". [iOS/iPad] [WWDC20 10205 @7:27](https://developer.apple.com/videos/play/wwdc2020/10205/) · [@7:53](https://developer.apple.com/videos/play/wwdc2020/10205/)
- **Every object has a context menu with its most common actions, each also in the main UI.** Few options with succinct verb labels (often one word), most frequent first, related ones grouped by separators, submenus for length, glyphs to speed scanning, destructive ones in red; a preview of the affected item reminds people what the commands act on. [mac] [WWDC19 809 @22:21](https://developer.apple.com/videos/play/wwdc2019/809/) · [@23:12](https://developer.apple.com/videos/play/wwdc2019/809/) · [WWDC19 808 @24:05](https://developer.apple.com/videos/play/wwdc2019/808/) · [@24:58](https://developer.apple.com/videos/play/wwdc2019/808/) · [@25:23](https://developer.apple.com/videos/play/wwdc2019/808/) · [@26:14](https://developer.apple.com/videos/play/wwdc2019/808/)
- **Empty areas offer creation (new folder, paste); band and ⌘/⇧ multi-selection don't enter an editing mode but act through a context menu.** [iPad] [WWDC22 10009 @10:48](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@11:42](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **The menu bar is complete and stable.** Every action lives there, discoverable and shortcut-assignable; custom menus per key object or workflow (Mail: Mailbox and Message; Keynote: Arrange); never add or remove commands after launch and never hide items or whole menus by context. Dim them: disabled items teach where an action lives and that it's impossible now, and spatial memory survives. [mac] [WWDC19 809 @24:54](https://developer.apple.com/videos/play/wwdc2019/809/) · [@25:20](https://developer.apple.com/videos/play/wwdc2019/809/) · [@27:05](https://developer.apple.com/videos/play/wwdc2019/809/) · [WWDC25 208 @12:38](https://developer.apple.com/videos/play/wwdc2025/208/) · [@13:30](https://developer.apple.com/videos/play/wwdc2025/208/)
- **Order menu items by frequency, not alphabetically.** Group related actions into sections, move secondary ones into a submenu, give items symbols matching how they appear in the app and shortcuts for the common ones, and put the tabs and the sidebar toggle in the View menu. [WWDC25 208 @11:21](https://developer.apple.com/videos/play/wwdc2025/208/) · [@11:47](https://developer.apple.com/videos/play/wwdc2025/208/)
- **Symbols once per related group.** Several copy variants carry the symbol on the first item only and let the text differentiate. [WWDC25 356 @15:38](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Edit menus on any editable content, canvas objects included.** Never remove Cut, Copy, Paste; custom actions go beside the related system ones. [iPad] [WWDC22 10009 @6:27](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@6:53](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **Pop-up buttons change a value in place instead of pushing a list.** Only for well-defined option sets: a binary choice is a switch, and options that need their own controls don't belong in a menu (a "Custom" option can reveal them). [iPad] [WWDC22 10009 @13:57](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@14:23](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **A compact picker commits by tapping outside; there's no Done.** People can change the value as often as they like before closing. [iOS/iPad] [WWDC20 10205 @11:50](https://developer.apple.com/videos/play/wwdc2020/10205/)

### Toolbars, sidebars and tables
Source: [WWDC20 10104 Adopt the new look of macOS](https://developer.apple.com/videos/play/wwdc2020/10104/) · [WWDC19 809 Designing iPad Apps for Mac](https://developer.apple.com/videos/play/wwdc2019/809/) · [WWDC22 10009 What's new in iPad app design](https://developer.apple.com/videos/play/wwdc2022/10009/) · [WWDC20 10206 Designed for iPad](https://developer.apple.com/videos/play/wwdc2020/10206/) · [WWDC19 808 What's New in iOS Design](https://developer.apple.com/videos/play/wwdc2019/808/)

- **A toolbar has no material of its own; a shadow appears only when content scrolls under it.** It blends with the window; its controls are borderless until hover, while text fields keep a stroke to separate them from empty draggable space. [mac] [WWDC20 10104 @5:13](https://developer.apple.com/videos/play/wwdc2020/10104/) · [@8:23](https://developer.apple.com/videos/play/wwdc2020/10104/) · [@14:15](https://developer.apple.com/videos/play/wwdc2020/10104/) On iOS large-title bars start clear and fade in on scroll, except over tucked-under content or dense UIs where the delineation helps. [iOS] [WWDC19 808 @15:08](https://developer.apple.com/videos/play/wwdc2019/808/) · [@15:59](https://developer.apple.com/videos/play/wwdc2019/808/)
- **Toolbar contents don't change by area.** Disable an item only when nothing is selected to act on; area-specific actions don't belong there; a contextual action menu is selective, not a catchall. [mac] [WWDC19 809 @10:51](https://developer.apple.com/videos/play/wwdc2019/809/) · [@11:16](https://developer.apple.com/videos/play/wwdc2019/809/)
- **Toolbar items follow split-view sections.** Dividers run full height and items move with their pane on resize, which tells each control what it acts on. [mac] [WWDC20 10104 @12:20](https://developer.apple.com/videos/play/wwdc2020/10104/)
- **Back/forward sit at the title's leading edge and can't move; search collapses to a button in narrow windows and expands on click; secondary info (an unread count) is a window subtitle.** [mac] [WWDC20 10104 @9:44](https://developer.apple.com/videos/play/wwdc2020/10104/) · [@10:10](https://developer.apple.com/videos/play/wwdc2020/10104/) · [@10:35](https://developer.apple.com/videos/play/wwdc2020/10104/)
- **Three toolbar sections, collapsing from the middle.** Leading: navigation, title, document menu. Center: the common workflows, the only customizable part, never overpacked. Trailing: inspectors, must-haves and overflow. On shrink the center overflows first, groups collapse to one button (+), and at the smallest only leading and trailing remain. [iPad] [WWDC22 10009 @1:42](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@2:08](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@2:33](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@3:00](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@3:25](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@3:50](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **The title's document menu holds whole-document actions:** Duplicate, Rename, Move, Export, Print; sending content out goes in Share, content edits in toolbar and edit menus. [iPad] [WWDC22 10009 @4:41](https://developer.apple.com/videos/play/wwdc2022/10009/)
- **Sidebars show places and collections, not content, and stay translucent.** No solid colors, images or patterns: the translucency disappears when the window goes inactive, which tells people which window has key focus. Use the system selection color and vibrant template images. [mac] [WWDC19 809 @8:44](https://developer.apple.com/videos/play/wwdc2019/809/) · [@9:10](https://developer.apple.com/videos/play/wwdc2019/809/) · [@9:35](https://developer.apple.com/videos/play/wwdc2019/809/)
- **Sidebar icon tint follows meaning.** Accent by default; monochrome to de-emphasize secondary groups; a preferred color yields to a custom accent (teal folders clash with red); a fixed color only when color is intrinsic (the VIP yellow star). [mac] [WWDC20 10104 @3:55](https://developer.apple.com/videos/play/wwdc2020/10104/)
- **Mac UI stays neutral.** Don't colorize content areas or bar backgrounds: many windows side by side would feel fragmented, and UI shouldn't compete with content. Respect the user's highlight color. [mac] [WWDC19 809 @15:34](https://developer.apple.com/videos/play/wwdc2019/809/) · [@16:25](https://developer.apple.com/videos/play/wwdc2019/809/)
- **The standard large control size for a single call to action, not a custom button.** [mac] [WWDC20 10104 @18:13](https://developer.apple.com/videos/play/wwdc2020/10104/)
- **Wide windows get readable margins, columns and split views, never a blown-up iPhone layout.** [mac] [WWDC19 809 @12:34](https://developer.apple.com/videos/play/wwdc2019/809/)
- **Multi-column tables show more about a list; they are not a spreadsheet.** Show only the most important columns and swap via sort; in compact width, secondary columns become a second line in each row. [iPad] [WWDC22 10009 @15:45](https://developer.apple.com/videos/play/wwdc2022/10009/) · [@16:37](https://developer.apple.com/videos/play/wwdc2022/10009/) Inset tables pad cells horizontally and the top and bottom rows vertically, with slightly taller rows and wider column spacing. [mac] [WWDC20 10104 @20:26](https://developer.apple.com/videos/play/wwdc2020/10104/)
- **On Mac, everything drags and drops, and no action is gesture-only.** "We expect just about everything on Mac to be draggable and droppable"; pull-to-refresh becomes a menu item, context menu or toolbar button. Grip-zone placement has no benefit, and window bottoms get dragged offscreen or under the Dock, so controls flow top-down from a toolbar. [mac] [WWDC19 809 @1:50](https://developer.apple.com/videos/play/wwdc2019/809/) · [@4:26](https://developer.apple.com/videos/play/wwdc2019/809/) · [@4:51](https://developer.apple.com/videos/play/wwdc2019/809/) · [@10:01](https://developer.apple.com/videos/play/wwdc2019/809/)
- **Modifiers extend clicks.** In Safari ⌘-tap opens a new tab, ⌥-tap downloads, ⌃-tap shows options; ⌥-drag copies and ⇧-tap selects a group. Add shortcuts for all common actions; when on the fence, add it. [iPad] [WWDC20 10206 @10:33](https://developer.apple.com/videos/play/wwdc2020/10206/) · [@12:16](https://developer.apple.com/videos/play/wwdc2020/10206/)
- **Hover reveals information without changing selection** (Stocks' chart rollover). [mac] [WWDC19 809 @19:24](https://developer.apple.com/videos/play/wwdc2019/809/)

### Pointer and keyboard focus
Source: [WWDC20 10640 Design for the iPadOS pointer](https://developer.apple.com/videos/play/wwdc2020/10640/) · [WWDC25 208 Elevate the design of your iPad app](https://developer.apple.com/videos/play/wwdc2025/208/) · [WWDC21 10260 Focus on iPad keyboard navigation](https://developer.apple.com/videos/play/wwdc2021/10260/)

- **Pointer precision matches the interface's precision, per axis.** Over text the iPad pointer becomes a line-height beam snapped per line vertically and pixel-precise horizontally, so it never sits between lines; Calendar's day view snaps to 15-minute steps so drags start where expected, without divider lines or hover states. [iPad] [WWDC20 10640 @3:06](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@6:12](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@7:05](https://developer.apple.com/videos/play/wwdc2020/10640/)
- **Highlight controls; don't cover them.** The pointer moves behind the icon or label so its true color shows. iPadOS 26 replaced the morphing circle and its magnetism with a precise pointer tracking 1:1, and hover with a glass highlight platter that quickly catches up as the pointer crosses a group. [iPad] [WWDC20 10640 @4:22](https://developer.apple.com/videos/play/wwdc2020/10640/) · [WWDC25 208 @8:40](https://developer.apple.com/videos/play/wwdc2025/208/) · [@9:07](https://developer.apple.com/videos/play/wwdc2025/208/)
- **Hover response scales with the element.** Small controls without a background get a highlight behind them (the bar-button default, 37 pt tall for toolbar-sized buttons); medium elements with a background lift (scale, shadow, a specular light marking the true pointer position); large objects keep the pointer on top and scale, shadow or tint. Neighbours share one effect and one highlight size; a segmented control highlights unselected segments and lifts the selected one. Adjacent hit regions leave no gaps, or the pointer morphs back between targets. [iPad] [WWDC20 10640 @14:58](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@15:24](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@17:11](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@18:35](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@19:03](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@19:31](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@20:26](https://developer.apple.com/videos/play/wwdc2020/10640/)
- **Custom pointers are simple, solid and functional.** Solid fills or heavy strokes, since the pointer's color keeps changing; sized to balance the default 19 pt circle (a crosshair at 24 pt); the tool's working tip, not a tool glyph; centered anchors where possible (a target, not an eyedropper); never decorative, because people notice pointer changes and expect them to be useful. [iPad] [WWDC20 10640 @28:34](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@29:02](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@29:55](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@30:23](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@32:10](https://developer.apple.com/videos/play/wwdc2020/10640/)
- **Precision speeds up what exists; it adds no pointer-only features or density.** Character-level text selection at once, direct column-divider resize; click-and-drag starts drag-and-drop or drag-select instantly, with no press-and-hold; secondary click opens the context menu immediately. [iPad] [WWDC20 10640 @33:30](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@34:47](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@37:05](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@39:45](https://developer.apple.com/videos/play/wwdc2020/10640/)
- **Hover is intent.** Reveal hidden bars when the pointer moves over them and auto-hidden controls on movement (Books toolbars, media playback); hide the pointer itself after a short delay. [iPad] [WWDC20 10640 @10:11](https://developer.apple.com/videos/play/wwdc2020/10640/) · [@36:36](https://developer.apple.com/videos/play/wwdc2020/10640/)
- **Tab moves between significant areas, arrows within one; only text input, lists and collections take focus.** Buttons, segmented controls and switches are left to Full Keyboard Access. Tab order follows reading order, layout and visibility; returning to a group focuses the item last focused there. [iPad] [WWDC21 10260 @0:09](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@1:27](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@11:28](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@14:29](https://developer.apple.com/videos/play/wwdc2021/10260/)
- **The focus halo outlines the content's shape, above the image and below badges.** A cell gets a halo only around fully opaque content like an image; otherwise the focused cell takes a tint-color background with contrast-adjusted foreground. [iPad] [WWDC21 10260 @4:57](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@6:13](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@6:38](https://developer.apple.com/videos/play/wwdc2021/10260/)
- **Selection follows focus in sidebars, except where selecting is disruptive** (pushing in the same column, presenting an alert). Never grab focus programmatically in response to focus updates. [iPad] [WWDC21 10260 @8:21](https://developer.apple.com/videos/play/wwdc2021/10260/) · [@18:26](https://developer.apple.com/videos/play/wwdc2021/10260/)

### Type and text size
Source: [WWDC20 10175 The details of UI typography](https://developer.apple.com/videos/play/wwdc2020/10175/) · [WWDC24 10074 Get started with Dynamic Type](https://developer.apple.com/videos/play/wwdc2024/10074/) · [WWDC17 812 Size Classes and Core Components](https://developer.apple.com/videos/play/wwdc2017/812/)

Optical sizes, size-specific tracking, tight and loose leading and weight-based hierarchy are in `layout-type.md` §1–2 and `apple-craft.md` §6.
- **Smaller type needs more space between letters, sturdier thin strokes and open gaps.** Variable SF Pro moves from Text to Display between 17 and 28 pt; Geist has no optical-size axis, so size-specific tracking carries that job. [WWDC20 10175 @3:58](https://developer.apple.com/videos/play/wwdc2020/10175/) · [@11:20](https://developer.apple.com/videos/play/wwdc2020/10175/)
- **Two to three text styles per screen.** [iOS] [WWDC17 812 @4:11](https://developer.apple.com/videos/play/wwdc2017/812/)
- **Line length follows text size.** Readability margins cap line length on large screens, narrower for smaller text and longer for larger. [iOS/iPad] [WWDC17 812 @2:29](https://developer.apple.com/videos/play/wwdc2017/812/) · [WWDC17 812 @2:54](https://developer.apple.com/videos/play/wwdc2017/812/)
- **Spacing and padding grow with the text instead of staying fixed.** [iOS/iPad] [WWDC20 10175 @27:44](https://developer.apple.com/videos/play/wwdc2020/10175/)
- **At accessibility sizes, rows become columns and only essential content scales.** Contacts' poster options move from a horizontal to a vertical stack; content may run past the screen as long as all of it can be read by scrolling; Settings icons keep their size while labels grow, and text wraps under an image that doesn't scale. [WWDC24 10074 @1:53](https://developer.apple.com/videos/play/wwdc2024/10074/) · [@6:16](https://developer.apple.com/videos/play/wwdc2024/10074/) · [@8:57](https://developer.apple.com/videos/play/wwdc2024/10074/) · [@9:23](https://developer.apple.com/videos/play/wwdc2024/10074/)
- **Persistent bars don't grow with text size.** A tab bar under 10% of screen height would take almost a quarter of it; touch and hold shows the item enlarged instead (the Large Content Viewer). [iOS/iPad] [WWDC24 10074 @12:10](https://developer.apple.com/videos/play/wwdc2024/10074/)

### Symbols in motion
Source: [WWDC23 10258 Animate symbols in your app](https://developer.apple.com/videos/play/wwdc2023/10258/) · [WWDC23 10197 What's new in SF Symbols 5](https://developer.apple.com/videos/play/wwdc2023/10197/)

Effect vocabulary (pulse, breathe, replace directions) and symbols drawn along their meaning are in `touches.md` §4 and §9 and `apple-craft.md` §8.
- **Bounce says an action happened; Scale says focus or selection.** Bounce is a fast, elastic one-shot (sun.max bounces when the brightness slider hits its maximum). Scale is stateful: a scaled-up symbol persists while hovered and moves with focus, and scaling down and back reads as a press. [WWDC23 10197 @5:16](https://developer.apple.com/videos/play/wwdc2023/10197/) · [@6:34](https://developer.apple.com/videos/play/wwdc2023/10197/) · [@7:30](https://developer.apple.com/videos/play/wwdc2023/10197/) · [@7:56](https://developer.apple.com/videos/play/wwdc2023/10197/)
- **Ongoing effects play on the meaningful layer and end with the activity.** Pulse just the screen in the screen-sharing symbol; Variable Color Cumulative suits "enabling a wireless connection", Iterative "searching for available networks"; stop an indefinite effect once connected instead of letting it play forever. [WWDC23 10197 @8:21](https://developer.apple.com/videos/play/wwdc2023/10197/) · [@10:05](https://developer.apple.com/videos/play/wwdc2023/10197/) · [WWDC23 10258 @6:25](https://developer.apple.com/videos/play/wwdc2023/10258/)
- **A replaced symbol shows the next available action.** Play becomes pause; selecting text swaps undo/redo/paste for cut/copy. [WWDC23 10197 @12:15](https://developer.apple.com/videos/play/wwdc2023/10197/)
- **Hide in place or leave the layout, on purpose.** An indefinite Disappear keeps the symbol's space; a transition removes the view and the surroundings reflow. Disappear also signals that something was deleted or removed. [WWDC23 10258 @10:33](https://developer.apple.com/videos/play/wwdc2023/10258/) · [WWDC23 10197 @4:48](https://developer.apple.com/videos/play/wwdc2023/10197/)
- **Animate By Layer by default, Whole Symbol when the parts move as one.** Without erase layers, custom symbols "lose depth and liveliness when in motion". [WWDC23 10197 @2:35](https://developer.apple.com/videos/play/wwdc2023/10197/) · [@14:24](https://developer.apple.com/videos/play/wwdc2023/10197/)
- **Function over flourish:** "always aim to prioritize functionality and keep your intended goal in mind". [WWDC23 10197 @13:09](https://developer.apple.com/videos/play/wwdc2023/10197/)

### The new design system and Liquid Glass
Source: [WWDC25 356 Get to know the new design system](https://developer.apple.com/videos/play/wwdc2025/356/) · [WWDC25 219 Meet Liquid Glass](https://developer.apple.com/videos/play/wwdc2025/219/) · [WWDC19 808 What's New in iOS Design](https://developer.apple.com/videos/play/wwdc2019/808/)

Glass as a layer, tinting the one primary action, Regular vs Clear, size changing the material, grouping bar items by kind, the three shape types and shape by control size, hierarchy through layout, materializing, scroll edge effects and growing from the source are in `apple-craft.md` §5, §7 and §12 and `touches.md` §6–7.
- **Typography is bolder and left-aligned in key moments like alerts and onboarding.** This improves readability. [WWDC25 356 @2:45](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Center views mathematically when it makes sense, and offset them subtly when it doesn't.** This preserves optical balance. [WWDC25 356 @3:10](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Fix corners that feel "too pinched or flared", especially in nested containers like artwork in a card.** Near a phone's screen edge use a capsule with extra margin [iOS]; on iPad and Mac a concentric shape aligned to the window edge [iPad] [mac]. [WWDC25 356 @5:19](https://developer.apple.com/videos/play/wwdc2025/356/) · [@5:44](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Dim behind glass only for tasks that interrupt.** A modal task gets glass plus a dimming layer for centered attention; a parallel task gets glass alone. A sheet dragged up into deeper engagement recedes: more opaque and slightly larger. [WWDC25 356 @7:29](https://developer.apple.com/videos/play/wwdc2025/356/) · [@7:58](https://developer.apple.com/videos/play/wwdc2025/356/)
- **One scroll edge effect per view, at consistent heights across split panes.** Never mix or stack soft and hard. [iPad] [mac] [WWDC25 356 @11:32](https://developer.apple.com/videos/play/wwdc2025/356/) · [@11:59](https://developer.apple.com/videos/play/wwdc2025/356/)
- **In steady states (e.g. first launch), avoid content intersecting glass.** Reposition or scale the content instead. [WWDC25 219 @17:40](https://developer.apple.com/videos/play/wwdc2025/219/)
- **Small glass (nav and tab bars) flips light/dark with the background; large glass (menus, sidebars) never flips.** Flipping a large surface would distract. [WWDC25 219 @14:54](https://developer.apple.com/videos/play/wwdc2025/219/)
- **One anatomy and the same symbols on every platform.** A macOS pop-up menu and an iOS context menu share a selection indicator, icon, label and accessory; tab bars, segmented controls and sidebars signal selection and state the same way. [WWDC25 356 @15:10](https://developer.apple.com/videos/play/wwdc2025/356/) · [@16:28](https://developer.apple.com/videos/play/wwdc2025/356/)
- **Dark Mode is "the lights as having been dimmed", not inverted.** Table rows stay lighter than their background in both modes. In the dark, depth shows by lightness, base behind and elevated in front (modals, Slide Over, both Split View apps), because drop shadows work poorly there. [iOS/iPad] [WWDC19 808 @6:10](https://developer.apple.com/videos/play/wwdc2019/808/) · [@9:35](https://developer.apple.com/videos/play/wwdc2019/808/) · [@10:26](https://developer.apple.com/videos/play/wwdc2019/808/)
- **Opaque grays where translucency would overlap.** Overlapping translucent grid lines create optical illusions, and overlapping translucent elements look "disabled or broken"; elsewhere semi-transparent fills and separators contrast against varying backgrounds. [WWDC19 808 @6:37](https://developer.apple.com/videos/play/wwdc2019/808/) · [@7:02](https://developer.apple.com/videos/play/wwdc2019/808/)

### Buttons, sound and haptics
Source: [WWDC18 804 The Life of a Button](https://developer.apple.com/videos/play/wwdc2018/804/) · [WWDC19 810 Designing Audio-Haptic Experiences](https://developer.apple.com/videos/play/wwdc2019/810/) · [WWDC17 803 Designing Sound](https://developer.apple.com/videos/play/wwdc2017/803/)

Press, hover and release timing are in `touches.md` §3; haptic pairing rules in `SKILL.md` §7.
- **Feedback in three phases: before, during and after the press.** Before: perceived affordance, which glass alone doesn't give. During: feedforward that shows what is happening and hints at what will. After: feedback for the button and for the result, connected so people see what happened. Previewing the result on touch can be too much (toast starting to appear on press was tried and rejected). [WWDC18 804 @6:56](https://developer.apple.com/videos/play/wwdc2018/804/) · [@7:46](https://developer.apple.com/videos/play/wwdc2018/804/) · [@12:08](https://developer.apple.com/videos/play/wwdc2018/804/) · [@14:47](https://developer.apple.com/videos/play/wwdc2018/804/) · [@16:29](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Label in people's terms, not the internal model's.** "Make Toast", not "request toast"; an icon is unclear on first use in an unfamiliar context. [WWDC18 804 @9:05](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Don't swap a button in place for its opposite when the two look alike.** "Stop toasting" replacing "Make toast" was unclear; give stop its own control. [WWDC18 804 @18:37](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Causality, harmony, utility.** "For feedback to be useful, it must be obvious what caused it"; "things should feel the way they look, the way they sound"; add sound and haptics only where they "provide clear value". [WWDC19 810 @5:06](https://developer.apple.com/videos/play/wwdc2019/810/) · [@5:58](https://developer.apple.com/videos/play/wwdc2019/810/) · [@9:23](https://developer.apple.com/videos/play/wwdc2019/810/) · [@15:23](https://developer.apple.com/videos/play/wwdc2019/810/)
- **Synchronize exactly: "that's where the magic happens."** Any latency between visual and other feedback is "clearly broken"; shifts as small as 10 ms make a difference. [WWDC19 810 @11:05](https://developer.apple.com/videos/play/wwdc2019/810/) · [WWDC17 803 @30:28](https://developer.apple.com/videos/play/wwdc2017/803/)
- **Feedback only on the most significant interaction.** List the candidate spots and keep only those that communicate something important; more "will overwhelm people, and it will diminish the value of what's really important". [WWDC19 810 @16:39](https://developer.apple.com/videos/play/wwdc2019/810/) · [@17:04](https://developer.apple.com/videos/play/wwdc2019/810/)
- **Scale feedback to size, energy and velocity.** Sound amplitude and haptic intensity follow impact velocity; a large object sounds and feels different from a tiny dot; higher pitch reads as small, lower as large. Low sharpness feels "round or soft", high sharpness "precise, mechanical, and crisp". [WWDC19 810 @10:39](https://developer.apple.com/videos/play/wwdc2019/810/) · [@12:22](https://developer.apple.com/videos/play/wwdc2019/810/) · [@18:20](https://developer.apple.com/videos/play/wwdc2019/810/) · [WWDC18 804 @31:11](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Transients for impacts, continuous haptics for what lasts; simpler beats mimicry.** A transient feels like "an impact, or a strike, or a tap"; pair it with a sharp-attack sound, and a smooth sound with a continuous haptic that ramps up and down. Two simple taps beat a haptic copy of Apple Pay's waveform. [WWDC19 810 @3:49](https://developer.apple.com/videos/play/wwdc2019/810/) · [@8:33](https://developer.apple.com/videos/play/wwdc2019/810/) · [@19:37](https://developer.apple.com/videos/play/wwdc2019/810/)
- **The first of back-to-back taps goes unfelt ("ghost haptics").** People report four taps as three, so an important pattern leads with a primer tap. When two cues barely differ in audio, make them differ in the haptic (double the strikes on one side). [WWDC19 810 @20:55](https://developer.apple.com/videos/play/wwdc2019/810/) · [@21:52](https://developer.apple.com/videos/play/wwdc2019/810/) · [@23:11](https://developer.apple.com/videos/play/wwdc2019/810/)
- **Sound changes how a haptic feels.** The same tap feels sharp beside a sharp sound and "less sharp and less precise" beside a softer one. [WWDC17 803 @24:27](https://developer.apple.com/videos/play/wwdc2017/803/)
- **"Silence is golden".** UI sounds are only "a very subtle layer", much quieter than notification sounds, and people can turn them off; "we don't want every app to sound like a game." Silence is often the right choice in software. [WWDC17 803 @26:10](https://developer.apple.com/videos/play/wwdc2017/803/) · [@27:53](https://developer.apple.com/videos/play/wwdc2017/803/) · [@29:11](https://developer.apple.com/videos/play/wwdc2017/803/) · [WWDC18 804 @22:58](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Don't loop sound through waits; spend it on completion.** No continuous or periodic timer sound during a process; a clean, simple notification when it's done. [WWDC18 804 @28:12](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Sound length follows frequency of use.** A button pressed many times in a row gets a very short, subtle sound; a button sound clicks twice, on press and on lift-off ("much more satisfying"). [WWDC18 804 @26:26](https://developer.apple.com/videos/play/wwdc2018/804/) · [@32:05](https://developer.apple.com/videos/play/wwdc2018/804/)
- **Transition sounds have direction.** Shape the envelope like an object passing by, with two distinct sounds so people know whether they moved forward or backward. [WWDC17 803 @24:53](https://developer.apple.com/videos/play/wwdc2017/803/)
- **A notification sound says who is calling without being literal, and stays short.** A generic "look at me" sound forces people to the screen; Dark Sky's rain alert isn't a raindrop but "has this liquid quality"; music ducks for the sound's whole duration. Live with it for about a week: "If after a week you still like the sound, it's probably a pretty good one." [WWDC17 803 @6:41](https://developer.apple.com/videos/play/wwdc2017/803/) · [@7:56](https://developer.apple.com/videos/play/wwdc2017/803/) · [@19:09](https://developer.apple.com/videos/play/wwdc2017/803/) · [@29:37](https://developer.apple.com/videos/play/wwdc2017/803/)
- **Clean the file.** Trim leading silence and fade out instead of truncating; a truncated ending "sounds very unnatural." [WWDC17 803 @31:19](https://developer.apple.com/videos/play/wwdc2017/803/)
- **An app's sounds "family well together"; they are "the voice of our app."** [WWDC18 804 @29:29](https://developer.apple.com/videos/play/wwdc2018/804/)

## 2. Platforms and principles

Apple's taste here is restraint in service of the task: get people straight to their work, let them leave any flow and undo any step, and let the app and its brand step back behind the content. Each platform is treated as its own place: the Mac is dense, windowed and keyboard-driven; the iPhone shows few controls within reach of the thumb; the iPad puts content first.

### Design principles
Source: [Design principles](https://developer.apple.com/design/human-interface-guidelines/design-principles)

- **Stay out of the way.** Get people directly to the task or content; the best designs are unobtrusive and present when needed.
- **Give people the freedom to explore.** Don't lock people into flows or modes; when a guided flow is necessary, make it easy to skip or escape.
- **Help people recover from mistakes.** Make actions reversible and previous states reachable; "Recovering from the unexpected shouldn't cost people their time or work." Our undo feedback: touches §5.
- **"Simplicity isn't minimalism."** Keep important things close and let the rest fall away; every element earns its place, and every label uses exactly the words it needs.
- **Preserve a person's context.** Keep content and controls in consistent, predictable positions across platforms and configurations; use natural animations to ease transitions. Once a behavior or appearance is established for an element, apply it everywhere.
- **Approach every platform with intention.** Give each supported platform the same level of care so the software feels at home everywhere.
- **Don't mistake delight for decoration.** Choose the emotion the experience should inspire (fitness energizes, meditation calms) and create defining moments, "from a button press to an error message", but never let delight get in the way of the core task.

### Designing for macOS
Source: [Designing for macOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-macos)

- **Leverage large displays to show more content in fewer nested levels with less modality.** Keep a comfortable density that doesn't make people strain. [mac]
- **Use the menu bar to give access to all commands, and handle keyboard shortcuts** so keyboard-only work styles are supported. [mac]
- **Interactions span minutes to hours; many apps open at once.** Expect smooth transitions between active and inactive states when switching apps (ours: touches §7, inactive window). [mac]
- **Touch on a Mac is for "brief, intentional interactions rather than sustained work."** Use larger tap targets and controls that expand on touch, but keep control size and density the same so the UI stays optimized for keyboard and pointer. [mac]
- **Allow personalization.** Customizable toolbars, window configurations showing the views people use most, and choice of colors and fonts. [mac]

### Designing for iOS and iPadOS
Sources: [Designing for iOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ios) · [Designing for iPadOS](https://developer.apple.com/design/human-interface-guidelines/designing-for-ipados)

- **Limit onscreen controls; make secondary details and actions discoverable with minimal interaction.** Helps people concentrate on primary tasks and content. [iOS]
- **Accommodate how people hold the device.** Controls in the middle or bottom of the display are easier to reach, so support swipe-to-go-back and swipe actions in list rows. [iOS]
- **Set size and density from viewing distance and input mode.** iPhone is held "no more than a foot or two" away; iPad within about 3 feet, held, on a surface or on a stand, with touch, keyboard and pointer often combined. [iOS] [iPad]
- **On iPad, use the large display to elevate content, minimizing modal interfaces and full-screen transitions.** Place controls where they're easy to reach but not in the way. [iPad]

### Lessons from iPhone Duo that carry to any resizable layout
Source: [Designing for iPhone Duo](https://developer.apple.com/design/human-interface-guidelines/designing-for-iphone-duo)

- **"Don't reinvent your app when it resizes."** Keep the same controls and content reachable, move only what's necessary and favor small adjustments over rearrangement; keep relative control positions so people don't relearn where actions live. [iOS]
- **Locate controls near the content they affect.** Controls for a non-trailing pane stay with that pane (Mail's list controls stay above the leading pane). [iOS]
- **Reserve the ellipsis symbol for overflow** and give other menus a distinct symbol; give each symbol-only toolbar item a title too, used in overflow menus and expanded forms. [iOS]

### Branding
Source: [Branding](https://developer.apple.com/design/human-interface-guidelines/branding)

- **Ensure branding always defers to content.** Don't spend screen space on elements that only display a brand asset; resist displaying your logo throughout the app unless essential for context, since people seldom need reminding which app they're in. Avoid using a launch screen as a branding opportunity: it disappears too quickly.
- **Apply your app's accent color judiciously.** Too broad dilutes it; minimize it on controls and use it for primary actions or status (unread badges, selected tab icon); to express brand color, move it into the content layer where it scrolls beneath Liquid Glass controls and gets picked up dynamically.
- **Express your brand with familiar components.** If you customize appearance, preserve platform-appropriate sizing, placement and behavior.
- **Apple's custom-font split is custom for headlines/subheadings, system font for body and captions** (system fonts are optimized for small sizes), and any custom font must stay legible at all sizes. We set Geist everywhere on purpose (§18).

## 3. Layout, spacing and typography

Apple lays out by importance and available space, never by device: the most important thing goes top-leading, related things align and group, and a resize changes how much shows, never what the app can do. Type keeps a few sizes and expresses hierarchy through weight. When text grows, rows grow with it rather than truncate.

The geometry behind these rules (margins, gaps, alignment edges, the spacing ladder, and per-surface anatomy for alerts, sheets, forms, settings, popovers, panels, menus, rows, window chrome and controls, with runtime, kit and archive reconciled) is in `apple-layout.md` §1–2 and §5–12. Our type scale, tracking and leading are in `layout-type.md` §1–2 and apple-craft §6.

### Layout
Source: [Layout](https://developer.apple.com/design/human-interface-guidelines/layout)

- **Order content by relative importance.** People read top-to-bottom, leading-to-trailing, so put the most important items near the top and leading side; prefer standard components that adapt to right-to-left reading order.
- **Align to make things scannable, indent to subordinate, group to relate.** Aligned items read as related; indented items read as subordinate to the item they follow; groups form from negative space, container shapes or separator lines. Progressive disclosure (disclosure triangles, menus, nested views) keeps the first view clean.
- **Differentiate controls from content.** Use the Liquid Glass material for controls; instead of a solid or semi-opaque background under controls, use a scroll edge effect to elevate them above content (ours: touches §7).
- **Extend full-screen background content under sidebars, toolbars and tab bars** to fill the entire screen or window. If sidebars or inspectors would cover important parts of a full-bleed image, use a background extension effect: it flips and blurs the image beneath adjacent components.
- **Avoid placing controls or critical information at the bottom of a window.** People often drag windows so the bottom edge sits below the screen. Avoid content behind the camera housing at the top edge too. [mac]
- **Respect the safe area** (the region not covered by hardware such as the Dynamic Island, or by bars) and keep content and controls inside it. [iOS/iPad]
- **When necessary, scale background artwork in response to display changes.** Never change the artwork's aspect ratio; scale it to fill completely, and expect very wide/short or tall/narrow windows to need artwork beyond the usual visible area.

### Adaptability and size classes
Source: [Layout](https://developer.apple.com/design/human-interface-guidelines/layout)

- **Determine layout based on size classes, not device type or orientation.** Horizontal compact (narrow) / regular (wide) and vertical compact (short) / regular (tall) describe available space; orientation and idiom don't. Consider every combination: a layout built only for iPhone landscape wastes vertical space in a regular-height iPad window. [iOS/iPad]
- **Keep functionality the same as size classes change; keep layout changes recognizable and familiar to the platform.** You may change *how much* is visible — e.g. switch a tab bar to a sidebar or surface overflow-menu items in larger spaces. [iOS/iPad]
- **Be prepared for text-size changes.** Stack horizontally adjacent views vertically, let rows and containers grow so text isn't cropped or overlapping, and let single-line rows grow to multiple lines. Test the largest and smallest layouts first.

#### Specs

Full-screen portrait widths, from the removed HIG "Specifications" section [HIG archive 2025-12](https://web.archive.org/web/20251201140322/https://developer.apple.com/tutorials/data/design/human-interface-guidelines/layout.json). Every iPhone is compact width in portrait; in landscape only the Max, Plus, Air, 11 and XR models turn regular width (all landscape iPhones are compact height). Every iPad is regular/regular. [iOS/iPad]

| Class | Portrait (pt) |
|---|---|
| iPhone SE 4-inch (smallest) | 320x568 |
| iPhone SE 4.7-inch, 6–8 / X, XS, 11 Pro, 12–13 mini | 375x667 · 375x812 |
| iPhone 12–14, 16e / 14 Pro–16 / 16 Pro, 17, 17 Pro | 390x844 · 393x852 · 402x874 |
| iPhone 11, XR, XS Max, 11 Pro Max | 414x896 |
| iPhone Air / 15–16 Plus, 14–15 Pro Max / 16–17 Pro Max | 420x912 · 430x932 · 440x956 |
| iPad mini 8.3-inch → iPad Pro 12.9-inch | 744x1133 → 1024x1366 |

### Typography
Source: [Typography](https://developer.apple.com/design/human-interface-guidelines/typography)

- **Use font sizes that most people can read easily,** and with a thin custom weight go larger than recommended. In general avoid Ultralight, Thin and Light, especially at small sizes (apple-craft §6).
- **Minimize the number of typefaces, even in a highly customized interface.** Hierarchy comes from weight, size and color, and must survive a text-size change.
- **Prioritize important content when responding to text-size changes.** Not every word must grow: tab titles in a tabbed window needn't scale.
- **A text style = weight + point size + leading.** Bold adds a hierarchy level; loose leading suits wide columns and long passages, tight leading height-constrained areas like list rows — but "If you need to display three or more lines of text, avoid tight leading."
- **Tracking runs per size,** applied automatically at every point size (table and our Geist values: apple-craft §6, layout-type §2). macOS text styles are fixed sizes with no Dynamic Type (table: layout-type §1). [mac]

#### Specs

| Platform | Default size | Minimum size |
|---|---|---|
| iOS, iPadOS | 17 pt | 11 pt |
| macOS | 13 pt | 10 pt |

### Dynamic Type (iOS, iPadOS)
Source: [Typography](https://developer.apple.com/design/human-interface-guidelines/typography)

- **Keep text truncation to a minimum as font size increases.** Show as much useful text at the largest accessibility size as at the largest standard size; don't truncate in scrollable regions unless a separate view shows the rest. [iOS/iPad]
- **Consider adjusting your layout at large font sizes.** In constrained widths, stack text above secondary items (glyphs, timestamps); reduce column count for multicolumn text; keep primary elements toward the top even at very large sizes. [iOS/iPad]
- **Increase the size of meaningful interface icons as font size increases.** [iOS/iPad]
- **Custom fonts match system behavior for Dynamic Type and Bold Text.** [iOS/iPad]

#### Specs — iOS/iPadOS text styles at the default (Large) size (size/leading pt)

The phone-shell counterpart of layout-type §1. At AX5 Body reaches 53/62 and Caption 2 40/48: growth is steepest for body text.

| Style (weight → emphasized) | Large* |
|---|---|
| Large Title (Regular→Bold) | 34/41 |
| Title 1 (Regular→Bold) | 28/34 |
| Title 2 (Regular→Bold) | 22/28 |
| Title 3 (Regular→Semibold) | 20/25 |
| Headline (Semibold→Semibold) | 17/22 |
| Body (Regular→Semibold) | 17/22 |
| Callout (Regular→Semibold) | 16/21 |
| Subhead (Regular→Semibold) | 15/20 |
| Footnote (Regular→Semibold) | 13/18 |
| Caption 1 (Regular→Semibold) | 12/16 |
| Caption 2 (Regular→Semibold) | 11/13 |

#### Gaps
- The current HIG has no iPhone/iPad device tables; the specs above come from the Dec 2025 archive and list nothing newer than iPhone 17 / iPhone Air. The HIG has no Mac screen spec table; nothing unsourced was added.

## 4. Color, dark mode and materials

Apple picks color by role, never by value, and gives each color one meaning. Every color is drawn three times: light, dark and increased contrast. Glass takes its color from what's behind it, and color on controls is rationed to the one action or status that needs it. Dark mode is its own palette, not an inversion of light. The glass recipe itself is in apple-craft §5, our dark-mode rules in SKILL §8 and the measured values in appearance.md.

### Color
Source: [HIG Color](https://developer.apple.com/design/human-interface-guidelines/color)

- **Avoid using the same color to mean different things.** If the brand color marks borderless buttons as interactive, don't use the same or a similar color on noninteractive text. And never let color alone differentiate objects, indicate interactivity or carry essential information: add a text label or a glyph shape.
- **Make sure all your app's colors work well in light, dark, and increased contrast contexts.** For a custom color, supply light and dark variants plus an increased contrast option for each that makes a *significantly* larger difference. "Even if your app ships in a single appearance mode, provide both light and dark colors to support Liquid Glass adaptivity."
- **Tune for real lighting.** In bright surroundings colors look darker and more muted; in dark ones they look brighter and more saturated.
- **Consider how artwork and translucency affect nearby colors.** Change nearby colors when the artwork changes; for example, Maps uses a light scheme for the map and a dark scheme for satellite. Colors also look different behind or on a translucent element such as a toolbar.
- **Dynamic system colors are defined by purpose, not appearance; avoid redefining their meanings.** Don't use the separator color for text or the secondary label color as a background, and don't hard-code published values, which "may fluctuate from release to release".
- **Map background tiers to hierarchy:** primary for the overall view, secondary for groups within it, tertiary for groups within secondary elements. iOS keeps two sets, *system* and *grouped* (grouped table views). [iOS/iPad]
- **On macOS the user's accent wins.** An app accent tints buttons, selection highlights and sidebar icons only while General > Accent color is *multicolor*; any other setting replaces it. The exception is a sidebar icon with a fixed color you specify: it carries meaning, so the system never overrides it. [mac]
- **The macOS roles worth having an equivalent for:** selected vs *unemphasized* selected content and text backgrounds (selection in a non-key window goes gray), alternating content backgrounds for rows, find highlight, keyboard focus indicator, under-page background behind a document, and separator (between sections) vs grid (table gridlines). [mac]
- **No fixed offset reproduces the palette.** Increased-contrast shifts differ by hue (blue −7.46 L\*, red −6.94, orange −20.23, yellow −34.84) [Runtime]; each of the twelve system colors is tuned four times (light, dark, and increased contrast of each). Values: appearance.md §"Resolve semantic pairs", §17.
- **Color management:** apply color profiles (sRGB is accurate on most displays); P3 gives richer color, authored as Display P3 at 16 bits per channel in PNG, but similar P3 colors merge and P3 gradients clip on sRGB, so test both profiles.

### Color on Liquid Glass
Source: [HIG Color](https://developer.apple.com/design/human-interface-guidelines/color)

No inherent color, small glass flipping light/dark, large glass more opaque, tint on the background of the one primary action: apple-craft §5.

- **Avoid using similar colors in control labels if your app has a colorful background.** Over colorful or rich content, prefer monochrome toolbars and tab bars, or an accent with enough differentiation. In apps whose content is mostly monochrome, the brand color makes a good accent.
- **Be aware of where color sits in the content layer.** Colorful content can scroll under controls now and then, but the resting state (for example, the top of a scroll view) must stay clearly legible.

### Dark Mode
Source: [HIG Dark Mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode)

- **Avoid offering an app-specific appearance setting.** It makes people adjust two settings, and they may think the app is broken when it ignores the system choice. In rare cases, use only a dark appearance, such as immersive media viewing where the UI should recede.
- **Dark colors aren't inversions of light ones.** Dark Mode uses dimmer backgrounds and brighter foregrounds; many colors invert but some don't.
- **In Dark Mode, Increase Contrast can actually *reduce* the contrast between dark text and a dark background.** Test both modes with Increase Contrast and Reduce Transparency on, separately and together. Contrast floors (4.5:1, 7:1 for custom colors on small text) and dimmed white-ground images: SKILL §8.
- **Design separate light and dark interface icons if necessary.** A full moon may need a dark outline on light backgrounds and none on dark; an oil drop may need a slight border on dark.
- **Dark Mode uses *base* and *elevated* backgrounds.** Base is dimmer and recedes; elevated is brighter and advances. The system switches to elevated for popovers, sheets and multitasking, so custom backgrounds hide these cues. [iOS/iPad]
- **Transparency in custom component backgrounds only in a neutral state.** Never on colored states, or the color would shift as the window moves or the wallpaper changes (ours: SKILL §8, "Neutral = alpha, colored = solid"). [mac]

### Materials
Source: [HIG Materials](https://developer.apple.com/design/human-interface-guidelines/materials)

Glass as a functional layer kept out of content, used sparingly, Regular vs Clear and the 35% dim: apple-craft §5.

- **Content-layer controls take on glass only while activated.** Sliders and toggles in the content layer become glass for their transient interactive moment.
- **Regular glass for anything text-heavy.** It blurs and adjusts luminosity; use it where the background may hurt legibility or the component holds a lot of text (alerts, sidebars, popovers).
- **Choose materials and effects by semantic meaning and recommended use, not by the color they appear to give.** Thicker (more opaque) materials give better contrast for text and fine features; thinner (more translucent) ones keep the background visible as context. iOS has four: ultraThin, thin, regular (default), thick. [iOS/iPad]
- **Vibrancy levels are tied to materials.** Labels have four levels and fills three, from most contrast (default) to least; separators have one. Avoid quaternary labels on thin and ultraThin, where their contrast is too low. [iOS/iPad]
- **macOS blends *behind window* (the desktop shows through) or *within window* (the window's own content).** Choose the mode that suits the design. [mac]

## 5. Icons, symbols and images

Apple's icons are quiet template shapes that match the text beside them and let their container choose how they look: outline next to text, fill when selected, slash when unavailable. Every icon in a set shares one size, stroke and perspective, and each is centered by eye, not by its bounding box. App icons are a few flat, layered shapes; the system supplies the light.

### SF Symbols
Source: [HIG SF Symbols](https://developer.apple.com/design/human-interface-guidelines/sf-symbols)

- **Weight follows the adjacent text, and emphasis comes from scale.** The nine weights, the cap-height scales and monochrome-by-default are in apple-craft §8. Changing the scale (small, medium, large) changes emphasis without breaking the weight match at the same point size.
- **The container picks the variant.** Outline suits toolbars, lists and anywhere a symbol sits next to text. Fill adds emphasis and marks selection (iOS tab bars, swipe actions, accent-colored selection). Slash means unavailable, and an enclosure (circle, square) makes a symbol legible at small sizes. The iOS tab bar prefers fill and the toolbar takes outline, so you usually don't specify one. Provide a selected-state version only if necessary, because toolbars, tab bars and buttons render the selected state themselves.
- **Depth is Hierarchical; change is variable color.** Hierarchical is one color with opacity varied by layer level. Variable color lights layers as a value crosses thresholds between 0 and 100% (`speaker.wave.3` lights its waves as volume rises, while the speaker body opts out). Use variable color to communicate change, not depth.
- **Confirm the rendering mode in every context.** Size and background contrast affect legibility, and another mode may read better than the symbol's preferred one.
- **Custom symbols copy the system's drawing, not just its shapes.** Start from a similar symbol's template and match its detail, optical weight, alignment, position and perspective. Assign negative side margins where a badge widens a symbol, so it still aligns optically. Draw whole shapes with offset paths marked as *erase* layers instead of cutouts (as `person.2.fill` does), so the layers survive animation. Leave enclosures and badges out of the symbol and add them from the component library.

### Interface icons
Source: [HIG Icons](https://developer.apple.com/design/human-interface-guidelines/icons)

- **Interface icons are black and clear; the system colors the black.** Make them highly simplified, with familiar metaphors tied directly to the action or content.
- **Keep every interface icon consistent in size, level of detail, stroke thickness (weight) and perspective, whether custom or system.** Adjust dimensions for visual weight, and match the weight of adjacent text unless one of them is meant to stand out.
- **Center optically and build the correction into the asset.** Asymmetric icons look off when centered geometrically; for example, a download arrow is bottom-heavy and looks low. Add the adjustment to the asset's padding so that centering the asset geometrically centers the icon optically. The adjustments are tiny but have a big impact.
- **Small sizes need their own drawing.** Use simple shapes and a small palette that stay recognizable down to 16×16 px. Small versions take fewer, thicker, grid-aligned lines, and at 16×16 the lines go entirely ([HIG Icons](https://developer.apple.com/design/human-interface-guidelines/icons), document icons). [mac]

#### Specs: standard icons (SF Symbol names)
Where rows share an icon, the HIG table merges the cells with rowspans. The names below are resolved from the DocC JSON `extendedData` rowspans and image identifiers (for example `icons-symbols-meaning-done-save`). Rows trimmed to actions our apps have.

| Group | Action → symbol |
|---|---|
| Editing | Cut `scissors` · Copy `document.on.document` · Paste `document.on.clipboard` · Done / Save `checkmark` · Cancel / Close `xmark` · Delete `trash` · Undo `arrow.uturn.backward` · Redo `arrow.uturn.forward` · Compose `square.and.pencil` · Duplicate `plus.square.on.square` · Rename `pencil` · Move to / Folder `folder` · Attach `paperclip` · Add `plus` · More `ellipsis` |
| Search | Search `magnifyingglass` · Find / Find and Replace / Find Next / Find Previous / Use Selection for Find `text.page.badge.magnifyingglass` (one shared icon) · Filter `line.3.horizontal.decrease` |
| Sharing | Share / Export `square.and.arrow.up` · Print `printer` |
| Layer ordering | Bring to Front `square.3.layers.3d.top.filled` · Send to Back `square.3.layers.3d.bottom.filled` · Bring Forward `square.2.layers.3d.top.filled` · Send Backward `square.2.layers.3d.bottom.filled` |

### Images
Source: [HIG Images](https://developer.apple.com/design/human-interface-guidelines/images)

- **Design at the lowest resolution and scale up.** Put vector control points on whole values at 1x so they stay on the pixel grid at 2x and 3x. macOS runs at @1x and @2x, iPadOS at @2x and iOS at @2x and @3x.

### App icons
Source: [HIG App icons](https://developer.apple.com/design/human-interface-guidelines/app-icons)

Layering, unbaked effects and retuned dark and mono versions are in apple-craft §8.

- **One core idea, few shapes.** Use a minimal number of shapes on a simple solid or gradient background; the canvas doesn't need to be full. Prefer filled, overlapping shapes, with transparency for depth. Prefer illustration to photos, and never replicate UI components or screenshots. Avoid very thin lines and sharp corners, which degrade at small sizes. Text only when essential: a mnemonic letter is fine, but avoid "Watch", "Play", "New" and the like.
- **Give the system clean input.** Foreground layers need clearly defined edges, because soft or feathered edges spoil the system highlights and shadows. Produce square, unmasked layers, because pre-masked ones break the specular highlights and leave jagged edges. The system applies glass only to large, simple shapes, never to text or thin lines.
- **Appearances are one icon in four lights.** Default, dark, clear and tinted keep the same features; don't swap elements between variants. Dark is more subdued, and clear and tinted even more so. Base the dark icon on the light one with complementary colors and no excessive brightness. Colored backgrounds give dark icons the most contrast.
- **Keep the icon the same across platforms** so people don't mistake it for several apps.

#### Specs
| Platform | Layout | After masking | Layout size | Style | Appearances |
|---|---|---|---|---|---|
| iOS, iPadOS, macOS | Square | Rounded rectangle | 1024×1024 px | Layered | Default, dark, clear light, clear dark, tinted light, tinted dark |

- **The system scales down from the 1024 master** for Settings, notifications and other places. The mask is a rounded rectangle concentric with the system UI and device bezel, so keep primary content centered.

## 6. Motion

Apple's motion is brief, purposeful, tied to the gesture and always interruptible, and it never carries information alone. Its symbol effects form a small vocabulary in which each motion means one thing. The house rules (SKILL §6, touches §2 and §10, apple-craft §9) already cover frequency budgets, interruption and loops; what follows is what they don't say.

### Motion principles
Source: [HIG Motion](https://developer.apple.com/design/human-interface-guidelines/motion)

- **Feedback follows the gesture that caused it.** A view that slides down from the top shouldn't be dismissed by sliding it sideways. Brief feedback tied precisely to the action conveys more than prominent animation.
- **Make motion optional.** Never make it the only way to communicate; pair it with haptics and audio (static markers: touches §10).
- **Let people cancel motion.** Don't make them wait for an animation to finish, especially one they see repeatedly (house mechanics: SKILL §6, interruptible by construction).
- **System glass reacts to the input.** Liquid Glass responds to direct touch with more emphasis and is more subdued with a trackpad.

### Liquid Glass motion
Source: [HIG Materials](https://developer.apple.com/design/human-interface-guidelines/materials), [HIG Motion](https://developer.apple.com/design/human-interface-guidelines/motion)

- **Glass is a state, not a skin.** Content-layer controls with transient parts (sliders, toggles) take on Liquid Glass only while activated, then return to their content appearance (house recipe: touches §4).
- **Small glass bars change between light and dark as content scrolls beneath them,** and their symbols and labels invert with them.
- **Glass materialize and morph timings aren't in the HIG.** For the framework's initialized defaults, see apple-evidence.md §1 and framework-catalog.md.

### Symbol animations
Source: [HIG SF Symbols](https://developer.apple.com/design/human-interface-guidelines/sf-symbols)

Pulse, breathe, variable color and rotate for work in progress are in touches §9. The replace directions are in touches §4, and Draw On and Off in apple-craft §8.

- **Bounce is an event; Scale is a state.** Bounce is a brief elastic scale that returns to rest and plays once: use it when an action occurred or needs to happen. Scale grows or shrinks the symbol and *persists* until you change or remove it: use it to mark a selected item or acknowledge a choice. Wiggle highlights a change or a call to action people might miss.
- **Each motion carries a meaning, so combinations must not contradict.** Apply effects judiciously: there's no technical limit, but too many overwhelm the interface. Used well, they present complex feedback in little space.

## 7. Input and interaction

Apple's input taste is that every way in reaches the same result. Touch, pointer and keyboard do the same thing for the same action, and a held modifier means the same thing in each. The system owns its gestures and chords, and the app never redefines them. Pointer feedback shows what the element is and never draws attention to itself. Touch on a Mac adds bigger targets, never a different layout.

### Pointer
Source: [Pointing devices](https://developer.apple.com/design/human-interface-guidelines/pointing-devices)

- **One result per action, whatever the input.** An Option-drag that duplicates gives the same result with touch or with the pointer. Gestures like "Swipe between pages" behave the same for document pages, webpages and images.
- **Distinguish pointer from finger only where precision pays.** A scrubber can let the pointer click a precise seek point while dragging still works with both. [iPad]
- **The pointer reveals what auto-hides.** Hovering over Safari's minimized toolbar reveals it, and it minimizes again when the pointer leaves; full-screen video controls work the same way.
- **A click-drag in empty space grows into a selection rectangle** in custom views that hold many items. [iPad]
- **Match the content effect to the element.** [iPad]
  - **Highlight** for a group of controls inside a Liquid Glass container: a glass shape forms between the pointer and the control, with subtle movement.
  - **Lift** for a standalone glass control or a small element with an opaque background: it scales up, gains a shadow below and a soft specular highlight on top.
  - **Hover** for large elements, with custom scale, tint and shadow.
- **Scale only what can grow without crowding its neighbors.** Table rows can't. Tightly spaced elements get tint without scale or shadow. Never use shadow without scale, because an unscaled element doesn't read as closer. [iPad]
- **Pad hit regions: about 12 pt around elements with a bezel, about 24 pt around the visible edges of elements without one.** Too small a region demands precision; too large makes the pointer feel stuck. Abutting toolbar regions: touches §3. [iPad]
- **Custom pointers say what will happen, and nothing else.** A shape people don't understand instantly wastes their time. Show useful readouts beside the pointer (X/Y values over a graph, Keynote's width and height while resizing an image), but never instructional text: make the interface itself clear. An accessory can morph to signal a change of state, for example `plus` to `circle.slash` when adding becomes unavailable. [iPad]

#### macOS pointers [mac]
The arrow is for buttons and navigation, and the pointing hand only for links (touches §3).

| Pointer | Meaning |
|---|---|
| Horizontal I-beam | Text selection or insertion in a horizontal layout. |
| Open hand / Closed hand | Dragging to reposition content is possible / in progress. |
| Cross | Precise rectangular selection is possible (e.g. Preview). |
| Resize left right / up down | Drag a vertical or horizontal divider either way. |
| Resize left, right, up or down only | The divider or frame edge is at its min or max and can move only that way. |
| Drag copy | Dropping duplicates instead of moving. Appears while Option is pressed during a drag. |
| Operation not allowed | The dragged item can't be dropped here. |
| Context menu | A context menu is available. Generally shown only while Control is pressed. |
| Zoom in / Zoom out | Magnify or shrink a canvas or object. |

#### System gestures [mac]
- **Avoid redefining systemwide trackpad gestures.** People can customize Dock and Mission Control gestures and expect them to work everywhere. The system owns swipe between full-screen apps, Mission Control (three- or four-finger swipe up), App Exposé (swipe down with three or four fingers), Notification Center (swipe from the trackpad edge), lookup (force click or three-finger tap), the app list and Show Desktop (thumb-and-three-finger pinch and spread). Apps get secondary click for context menus, smart zoom, swipe between pages, pinch zoom and rotate (house bindings: SKILL §7, Gestures & touch).
- **On iOS and iPadOS the system also owns** three-finger swipe for undo and redo, three-finger pinch for copy and paste, shake for undo, and, on iPadOS, four-finger swipe between apps. [iOS/iPad]

### Gestures
Source: [Gestures](https://developer.apple.com/design/human-interface-guidelines/gestures)

- **Never give a familiar gesture an action unique to your app, and never invent a gesture for a standard action.** Shortcut gestures supplement standard ones and never replace them: keep the Back button even when an edge swipe also goes back.
- **Show when a gesture isn't available.** Otherwise the app looks frozen: show that a locked object can't be dragged.
- **A custom gesture has to explain itself.** Reserve custom gestures for frequent, specialized tasks. If simple words and graphics can't describe one, it's too hard.

#### Touch on a Mac [mac]
- **Touch is secondary, so the layout doesn't change for it.** Keyboard and pointer stay primary, and people switch often, so element sizes and positions stay the same. Make tap targets bigger, not the controls themselves, because touches land slightly outside a control's visual bounds.
- **Dense controls expand under the finger.** A small control shows a temporary touch-sized variant when tapped, keeps it while held and for a short time after lift. Standard steppers, sliders and dials do this.
- **Touch has no hover, so hover-revealed controls get a tap path, for essentials only.** Skip tooltips and anything touch already reaches another way, and never pin hidden controls visible just for touch. A tap on the control's general location reveals only the controls relevant to the current content, keeps the current selection (the control may act on it), and hides them again when the person is done or after a few seconds unused. Also put essential hidden controls in a short context menu.
- **Tabs and sidebars have their own rules.** In a tabbed window, a tap anywhere in the window reveals the selected tab's close button until a pointing device is used again; closing a tab by touch shows the button on the newly selected tab. In a sidebar, a tap on a header or row does what a click does and reveals only that item's controls. A tap on a hidden control's area reveals it without activating it, and the next tap activates it.
- **Drag on a touch display is touch and hold, then drag,** because a one-finger slide scrolls. Double tap opens an item.
- **Phone layouts don't port to the Mac as they are.** Buttons at the side and bottom edges sit there for reachability, which doesn't apply on a Mac, so they move up into a top-down flow and the toolbar. Every command appears in the menu bar, and every object has a context menu. An inspector sits beside the content instead of a popover. ([Mac Catalyst](https://developer.apple.com/design/human-interface-guidelines/mac-catalyst)) [mac]

### Keyboards
Source: [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards)

- **Respect standard shortcuts.** Redefine one only if its action makes no sense in your app: an app without text editing can use ⌘I for Get Info instead of Italic, and Aiden's ⌘T for a new tab (Fonts in the HIG) is the same case. For a frequent unique action, create a new shortcut instead.
- **Never extend an existing shortcut with a modifier for an unrelated command.** ⇧⌘Z is redo and nothing else.
- **Custom shortcuts are only for the most frequent app-specific commands.** Too many make the app seem hard to learn.
- **Modifiers mean things during direct manipulation.** ⌘-drag moves items as a group. Shift during a drag-resize keeps the aspect ratio. Holding an arrow key moves the selection by the smallest app-defined unit until the key is released.

#### Specs: standard chords a terminal must respect or reuse
System-owned (never bind):

| Chord | Action |
|---|---|
| ⌘Space · ⌥⌘Space · ⌃⌘Space | Spotlight · Spotlight results window · Special Characters |
| ⌃Space · ⌃⌥Space | Previous input source · next input source |
| ⌘Tab · ⇧⌘Tab | Next / previous app by recent use |
| ⌘\` · ⇧⌘\` | Next / previous window of the frontmost app |
| ⌘H · ⌥⌘H · ⌘M · ⌥⌘M | Hide app · hide others · minimize window · minimize all |
| ⌥⌘Esc | Force Quit |
| ⇧⌘3 · ⇧⌘4 (add ⌃ for the Clipboard) | Capture screen · capture selection |
| ⌃F1–⌃F7 · ⌘F5 | Keyboard-access focus (menu bar F2, Dock F3, window F4, toolbar F5, panel F6) · VoiceOver |
| ⌥⌘D · ⌃⌘D | Show or hide the Dock · definition of the selected word |
| ⌥⌘8 · ⌥⌘= · ⌥⌘− · ⌃⌥⌘8 · ⌃⌥⌘, · ⌃⌥⌘. | Screen zoom on, in, out · invert colors · contrast down, up |
| ⌘←/→ (input-source context) | Switch to the Roman-script / system-script layout |

App-standard (reuse with the same meaning):

| Chord | Action |
|---|---|
| Esc · ⌘. | Cancel the current action or operation |
| ⌘, · ⌘? | Settings window · Help menu |
| ⌘N · ⌘O · ⌘S · ⇧⌘S · ⌘P | New · Open · Save · Duplicate or Save As · Print |
| ⌘W · ⇧⌘W · ⌥⌘W · ⌘Q | Close window · close file and its windows · close all · quit |
| ⌘Z · ⇧⌘Z | Undo · redo |
| ⌘X · ⌘C · ⌘V · ⌥⇧⌘V | Cut · copy · paste · paste and match style |
| ⌘A · ⇧⌘A | Select all · deselect all |
| ⌘F · ⌥⌘F · ⌘G · ⇧⌘G · ⌘E · ⌘J | Find · jump to the search field · next · previous · use selection for find · scroll to selection |
| ⌘I · ⌥⌘I · ⌥⌘T | Info window · inspector · show or hide the toolbar |
| ⌃⌘F | Enter full screen |
| ⇧⌘= · ⌘− | Increase / decrease the size of the selection |
| ⇧←/→ · ⌥⇧←/→ · ⇧⌘←/→ | Extend selection by character · word · line |
| ⇧↑/↓ · ⌥⇧↑/↓ · ⇧⌘↑/↓ | Extend selection by line (keeping the horizontal position) · paragraph · document |
| ⇧Tab · ⌃Tab · ⌃⇧Tab | Previous control · next / previous group of controls or table |

#### Writing and choosing chords
| Modifier | Symbol | Recommended usage |
|---|---|---|
| Command | ⌘ | Prefer it as the main modifier in custom shortcuts. |
| Shift | ⇧ | Prefer it as a secondary modifier that complements a related shortcut. |
| Option | ⌥ | Use sparingly, for less-common commands or power features. |
| Control | ⌃ | Avoid. The system uses it for many features (focus movement, screenshots). |

- **List modifier keys in the correct order: Control, Option, Shift, Command.** (⌃⌥⇧⌘)
- **Name the character, not the keys that type it.** Write Command-Question mark, not Shift-Command-Slash (compare Hide Status Bar = Command-Slash).
- **Add modifiers other than ⌘ only to letters.** Some layouts need modifiers to type certain characters (French Option-5 = "{"). The system adapts shortcuts to the connected keyboard and mirrors them in RTL layouts.

### Virtual keyboards [iOS/iPad]
Source: [Virtual keyboards](https://developer.apple.com/design/human-interface-guidelines/virtual-keyboards)

- **Virtual keyboards don't support keyboard shortcuts,** so anything a chord does needs a visible path on the phone.
- **The keyboard fits the content.** Choose the type (URL, email address, number pad, ASCII capable…); setting a semantic content type also improves autocorrection. Relabel the Return key when that clarifies the action (a search Return key when the field starts a search).
- **Controls above the keyboard belong to the current task** (Numbers' calculation controls). If the app uses Liquid Glass, put the accessory container on glass too. Keep important UI visible while the keyboard is up, and use standard padding.
- **A custom input view must make sense in context,** or people wonder why they can't get the system keyboard back. It plays the standard keyboard click as people type (`playInputClick()`, which respects Settings › Sounds).

### Focus and selection
Source: [Focus and selection](https://developer.apple.com/design/human-interface-guidelines/focus-and-selection)

- **Focus selects, unless selecting would shift context.** Focusing an item usually also selects it, except when that would open a new view.
- **Never move focus on people's behalf.** People lose track of where they are. The exception is directional navigation (arrow keys): when the focused item disappears, move focus to a nearby item; otherwise just hide the indicator.
- **Only content takes focus.** Full Keyboard Access already reaches every control, so support focus for list items, text fields and search fields, not buttons, sliders or toggles, and don't build your own keyboard navigation for controls. [mac][iPad]
- **A ring for fields, a highlight for lists.** A ring suits a text or search field, or an item that fills its cell (a photo); whole-row highlights are easier to scan. A focused AppKit list shows white text on the accent; an unfocused selection shows standard text on gray. Aiden departs: selection is always the neutral plate, a step stronger while the list has focus, never the accent and never a leading bar (house recipe: SKILL §5, Selection; §18). A ring follows the item's shape and stays unclipped, with badges kept above it. [mac][iPad]
- **Tab moves between groups, arrows move within one.** Tab and ⇧Tab move between focus groups (sidebar, grid, list) and arrow keys move directionally inside a group. Tab follows reading order, leading to trailing and then top to bottom; to go down a vertical stack before moving sideways, make the stack one group. Each group's primary item takes focus when the group does. [iPad]

## 8. Accessibility, inclusion, writing

Apple's taste here is plain: information never rides on one channel (color, sound, a gesture, a timer), and every word tells people what happens next without blaming or addressing "the user". Mirror for RTL only what expresses direction. House rules on contrast, labels and Reduce Motion are in SKILL §6–8 and touches §11.

### Accessibility
Source: [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility)

- **Support larger text sizes.** "Ideally, give people the option to enlarge text by at least 200 percent", through custom UI or Dynamic Type. Thin custom weights need to go larger than the recommended sizes.
- **Strive to meet minimum color contrast standards.** Text up to 17 pt needs 4.5:1; 18 pt and larger, or bold at any size, needs 3:1 (WCAG AA, as Accessibility Inspector checks). Check both light and dark, and provide a higher-contrast scheme under Increase Contrast when the defaults fall short. House floor: SKILL §8.
- **Convey information with more than color alone.** Red-green and blue-orange pairings are especially hard. Add shapes or icons, and consider letting people customize color schemes such as chart colors. Likewise back every audio cue with a visual one (and a haptic), especially when content is off screen.
- **Treat spacing between controls as being as important as size.** Use about 12 pt of padding around bezeled elements and about 24 pt around the visible edges of unbezeled ones.
- **Offer alternatives to gestures.** For example, add a button alongside swipe-to-dismiss. Avoid custom multifinger gestures for repeated actions.
- **Let people navigate and interact using the keyboard alone.** Don't override system or accessibility shortcuts.
- **Minimize use of time-boxed interface elements.** Prefer dismissing views with an explicit action over auto-dismiss timers; don't autoplay media without discoverable start/stop controls.

#### Specs
| Platform | Default text | Minimum text | Default control | Minimum control |
|---|---|---|---|---|
| iOS, iPadOS | 17 pt | 11 pt | 44×44 pt | 28×28 pt |
| macOS | 13 pt | 10 pt | 28×28 pt | 20×20 pt |

### VoiceOver
Source: [VoiceOver](https://developer.apple.com/design/human-interface-guidelines/voiceover)

- **The title is the first thing announced, so give each page a unique, succinct one,** and add accurate section headings. Labels describe what an element does and stay current as content changes; decorative images are hidden, and an image is grouped with its caption. (Our DOM is the tree: SKILL §7.)

### Inclusion
Source: [Inclusion](https://developer.apple.com/design/human-interface-guidelines/inclusion)

- **Pay attention to how you refer to people.** Use *you*/*your*, not "the user" or "the player". Reserve *we*/*our* for the software or company.
- **Avoid specialized or technical terms without defining them.** Plain language also reads and translates better. Replace colloquial expressions, some of which have exclusionary origins (*grandfathered in*).
- **Consider carefully before including humor.** It's subjective, hard to translate, and wears thin with repetition.
- **Avoid unnecessary references to gender.** "Subscribers can post recipes…" instead of "his or her". Depict generic people with nongendered images (SF Symbols `person`/`figure`).

### Right to left
Source: [Right to left](https://developer.apple.com/design/human-interface-guidelines/right-to-left)

- **Flip what shows order or progress; preserve what points at a real direction.** Sliders, progress bars, back/next and ordered image rows flip (a back button points right in RTL); "to the right" always points right. Icons of text or reading direction and of forward/backward motion flip (speaker waves come from the right in RTL).
- **Don't flip logos or universal signs and marks** (e.g. the checkmark), photos, or icons of real-world objects (clocks, right-handed tools). In a complex icon keep design-language parts fixed (SF Symbols uses the same backslash for negation in both directions) and a handed tool's orientation.
- **Don't reverse the order of numerals within a number.** "541", phone numbers and card numbers keep their digit order; a counting sequence reverses its order but never flips the numerals.
- **Align a paragraph by its language, not the current context.** Paragraph = three or more lines; one- and two-line blocks follow the context's direction. All items in a list share one alignment, including items in another script.
- **Visually balance adjacent Latin and RTL scripts when necessary.** Next to all-caps Latin text, increase the Arabic or Hebrew font size by about 2 pt (those scripts have no uppercase).

### Writing
Source: [Writing](https://developer.apple.com/design/human-interface-guidelines/writing)

- **Be action oriented.** Use active voice and label buttons and links with verbs. "Send" beats "Let's do it!"; for links, "Learn more about UX Writing" beats "Click here" (this matters for screen readers).
- **Give clear guidance and use consistent language through multistep processes.** Start with "Get Started", then use "Continue" or "Next" (or labels that hint at the next step) consistently, and end with "Done".
- **Use possessive pronouns sparingly.** "Favorites", not "Your Favorites". Avoid *we* entirely: "Unable to load content", not "We're having trouble loading this content."
- **Pick one capitalization per element type,** title case reading formal, sentence case casual. Ours: layout-type §5.
- **Write for how people use each device.** Say "tap" on iPhone and iPad, "click" on Mac.
- **Provide clear next steps on any blank screen.** Guide people to an action, with a button or link if possible. Empty states are temporary, so never put crucial information in them.
- **Write clear error messages.** Show them as close to the problem as possible, don't blame, and say how to fix it ("Choose a password with at least 8 characters" beats "That password is too short"). Skip "oops!" and "uh-oh". If many people hit the error, redesign the interaction.
- **Keep settings labels clear and simple.** If a label isn't enough, explain what the setting does when on; people infer the off state. Link directly to a setting instead of describing where it is.
- **Show hints in text fields.** Label every field and use placeholders for format ("name@example.com"). Show errors beside the field as instructions: "Use only letters for your name", not "Don't use numbers or symbols" or "Invalid name".

## 9. Buttons, menus and toolbars

Apple ranks commands by style and position, never by size: one tinted action per view, everything else quiet, and every command reachable from the menu bar in a fixed, predictable order. Menus read as short verb phrases, grouped by meaning, with state shown in the label. Press, hover and keyboard rules are in touches and SKILL §7.

### Buttons
Source: [Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons)

- **Make buttons easy for people to use.** Leave enough space around a button so it reads as separate from nearby components, and give it a hit region of **at least 44×44 pt** for any input (finger, pointer, remote). A custom button without a press state "can feel unresponsive".
- **Keep it to one or two prominent buttons per view**; more raises cognitive load. The system tints a prominent button with the accent color.
- **Use style, not size, to mark the preferred choice among several options.** Buttons of the same size read as one coherent set; mixing sizes side by side looks confusing.
- **Avoid giving button labels a color similar to the content layer behind them.** Over bright, colorful content, keep the default monochromatic label.
- **Write a tooltip as a brief phrase that explains what the button does.** [mac]
- **Don't assign the primary role to a destructive button, even when it's the most likely choice.** People sometimes press a prominent button without reading it. Return and the destructive exception: touches §5.
- **Show an activity indicator inside a button when its action doesn't complete instantly.** You can switch to an alternative label while it spins ("Checkout" → "Checking out…"). The system shows the indicator beside the label and hides the button's image. [iOS/iPad]
- **Append a trailing ellipsis to a push button's title when it opens another window, view or app.** The ellipsis signals that more input follows, e.g. Safari's AutoFill "Edit…" buttons. [mac]
- **The square button acts on a view,** e.g. adding or removing table rows. It holds symbols, never text, sits within or beneath its view, never in the window frame (toolbar or status bar), and needs no label to introduce it: its tie to the view makes its purpose clear. [mac]
- **Include no more than one help button per window,** in a view, never in a toolbar or status bar, with no text introducing it. Open the help topic for the current context when possible. Position it as in the table below. [mac]
- **Leave about 10 px of padding between an image button's image and its edges.** The edges define the clickable area even when they aren't visible. A label goes below the button. [mac]

#### Specs
| Item | Value |
|---|---|
| Minimum hit region | 44×44 pt |
| Prominent buttons per view | 1–2 |
| Image-button padding | ~10 px from image to button edge [mac] |
| Help buttons | ≤1 per window [mac] |

| View style | Help button location [mac] |
|---|---|
| Dialog with dismissal buttons (OK/Cancel) | Lower corner opposite the dismissal buttons, vertically aligned with them |
| Dialog without dismissal buttons | Lower-left or lower-right corner |
| Settings window or pane | Lower-left or lower-right corner |

### Pop-up and pull-down buttons
Source: [Pop-up buttons](https://developer.apple.com/design/human-interface-guidelines/pop-up-buttons) · [Pull-down buttons](https://developer.apple.com/design/human-interface-guidelines/pull-down-buttons)

- **A pop-up button presents a flat list of mutually exclusive options; a pull-down button holds commands directly related to its action** (Add → which item; Sort → which attribute). Use a pull-down for actions, multiple selection or submenus.
- **Let people predict a pop-up's options without opening the menu,** through an introductory label or a button label that describes the effect, and provide a useful default selection.
- **In a popover or modal view, consider a pop-up button instead of a disclosure indicator for a list item's options.** People pick without navigating to a detail view. [iPad]
- **List at least three items in a pull-down,** so opening the menu feels worthwhile; for one or two, use buttons or toggles. **Don't put all of a view's actions in one pull-down button**: primary actions must stay discoverable.
- **A More pull-down saves space but hurts discoverability,** because the ellipsis icon doesn't predict the contents. Fill it only with what doesn't need prominent placement. [iOS/iPad]

### Menus (general)
Source: [Menus](https://developer.apple.com/design/human-interface-guidelines/menus)

- **Label action items with a verb or verb phrase, without articles.** "View Settings", not "View the Settings". Native menus use title case (layout-type §5).
- **Show when a menu item is unavailable** by dimming it. **If every item is unavailable, the menu itself stays openable** so people can learn what it contains (submenus too).
- **Append an ellipsis (…) when the action needs more information before it can complete,** typically entered in another view.
- **Use menu item icons sparingly and with purpose,** and treat every item in a group the same way: icons on all of them or none. Good candidates: the most common actions, file-system locations, devices, visual concepts (rotate, flip), user content. If no icon clearly fits, use none.
- **List important or frequently used items first,** and group logically related items with separators. **Keep logically related commands in one group even when their importance differs,** e.g. Paste and Match Style stays with Copy/Cut/Paste.
- **Consider a submenu when a term appears in more than two items of a group:** "Sort by" → Date, Score, Time. Limit submenus to one level and about five items; use a submenu rather than indenting items.
- **Let a toggled item's label show its state:** Show Map ↔ Hide Map. Add a verb if the label is ambiguous ("Turn HDR On", not "HDR On/Off"). Use a checkmark for an attribute in effect, and offer one item that clears several (Plain).
- **Long menus are fine for user-defined or dynamic content** (History, Bookmarks); otherwise split them.

### Context and edit menus
Source: [Context menus](https://developer.apple.com/design/human-interface-guidelines/context-menus) · [Edit menus](https://developer.apple.com/design/human-interface-guidelines/edit-menus)

- **Context menus are for the commands people most likely need right now, not advanced or rarely used ones.** Mail's message menu has reply and move, not mailbox management. Consistency, hiding, order, groups and previews: touches §3 and SKILL §7.
- **Hide unavailable context-menu items; don't dim them.** The macOS exception: Cut, Copy and Paste may appear dimmed.
- **Offer either a context menu or an edit menu for an item, never both.** [iOS/iPad]
- **Consider a context menu on empty space for creating a new object,** e.g. a new folder in Files. [iPad]
- **Where sensible, let people select and copy noneditable text** such as captions and statuses. Content text, yes; control labels, no.
- **Edit commands run without confirmation, because undo backs them.** Don't build other controls that duplicate edit-menu commands. Delete equals the Delete key; Cut copies to the pasteboard first.

### The menu bar
Source: [The menu bar](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar) · [Dock menus](https://developer.apple.com/design/human-interface-guidelines/dock-menus)

- **Menu order: *AppName* (short name), File, Edit, Format, View, app-specific menus, Window, Help.** The structure is the promise: people find a command by knowing which menu owns that kind of thing.
- **Always show the same set of items.** If an item can't act right now, disable it; don't hide it. **Support the standard keyboard shortcuts for the standard items you include.**
- **Provide app-specific menus for custom commands,** even ones available elsewhere, and even advanced ones: this aids discovery, allows shortcuts and supports Full Keyboard Access. Mirror the app's hierarchy (Mail: Mailbox, Message, Format), most general first. Prefer short, one-word menu titles.
- **View customizes how windows look; Window navigates and manages them.** The Window menu has no appearance or close commands (Close belongs in File). Provide both menus even with a few items (View: Enter/Exit Full Screen; Window: Minimize and Zoom). Zoom never means full screen.
- **Make each show/hide title reflect the current state** (Show Toolbar when hidden, Hide Toolbar when shown).
- **Name the target in Undo and Redo:** "Undo Paste and Match Style", "Undo Typing". Call removal without the Clipboard **Delete**, never Erase or Clear.
- **About comes first, alone in its group, with a short name of ≤16 characters** and no version number. Settings… holds app-level settings only; document settings go in File.
- **List open windows alphabetically in the Window menu,** with no panels or modal views. Recent documents show names people recognize, no paths, most recent first.
- **A dynamic menu item (revealed by holding a modifier) needs only a single modifier and is never the only way to do a task.** Use them mainly in menu bar menus, not in context or Dock menus.
- **Dock menus hold high-value items:** open or recent windows, and actions useful when the app isn't frontmost (Mail: Get New Mail, New Message), each also available elsewhere. [mac]
- **A menu bar extra shows a menu, not a popover, unless the functionality is too complex for a menu.** Its symbol uses black and clear shapes so the system can tint it; **the menu bar is 24 pt tall.** Let people decide whether it appears, and expose the same functionality elsewhere. [mac]

### Toolbars
Source: [Toolbars](https://developer.apple.com/design/human-interface-guidelines/toolbars)

- **A toolbar holds three kinds of content: the view title; navigation (back/forward, search); and actions.** A tab bar is only for moving between app areas.
- **Decide which items move to overflow as the window narrows.** The system adds the overflow menu on macOS/iPadOS; never add one yourself, and avoid layouts that overflow by default.
- **Reduce toolbar backgrounds and tinted controls.** Let the content layer color the bar and separate them with a scroll edge effect (apple-craft §5, touches §7).
- **Anatomy: leading, center, trailing.** Leading holds back and sidebar toggle, then the title, then an optional document menu; leading items aren't customizable. Center holds common controls and collapses into overflow as the window shrinks. **Trailing holds important items, inspector buttons, search, the More menu and the primary action, and stays visible at every window size.**
- **Use the `.prominent` style for one key action such as Done or Submit, on the trailing side.**
- **Aim for at most three groups,** grouped by function and frequency, with navigation and critical actions (Done, Close, Save) in their own visually distinct sections. Text and symbol buttons get separate groups (apple-craft §5).
- **Use the standard Back and Close buttons with their standard symbols, never text labels reading "Back" or "Close".** Prefer recognizable symbols to text, except for actions like Edit that symbols don't represent well.
- **Prefer system symbols without borders** (no outlined-circle variants). The group already provides a container. **Toolbar items have no bezel** on macOS. [mac]
- **Give each window a useful title under 15 characters, never the app name,** or leave it empty if it would be redundant.
- **Consider hiding toolbars temporarily for distraction-free use,** with a reliable way to bring them back.
- **Use a large title that shrinks to a standard title on scroll** and returns at the top. [iOS]
- **Make every toolbar item available as a menu bar command.** Not every menu command needs a toolbar item. [mac]

## 10. Windows and presentation

Apple keeps interruption proportional: a popover for a glance, a sheet for a scoped task, a window for anything long, an alert only for what can't be undone. One modal at a time, always an obvious way out, and the words on alert buttons name the result. Measured composition for each of these surfaces (the NSAlert chain and button-row rules, sheet and dialog margins, popover insets, panels, iOS alerts and sheets, and how each grows) is in `apple-layout.md` §3–4, §7–8 and §13–14.

### Modality
Source: [Modality](https://developer.apple.com/design/human-interface-guidelines/modality)

- **Present content modally only when there's a clear benefit,** such as focus, and keep the task short. **Don't build a modal experience that feels like an app within your app:** if it needs subviews, give a single path through them, and avoid buttons that could be mistaken for the dismiss button.
- **Always give an obvious way to dismiss.** On iOS/iPadOS that's a top-toolbar button or swipe down; on macOS it's a button in the main content view. Confirm before closing if user content could be lost.
- **Dismiss one modal view before presenting another.** An alert can appear on top of everything, but **never show more than one alert at once.**

### Windows
Source: [Windows](https://developer.apple.com/design/human-interface-guidelines/windows)

- **A primary window holds the app's navigation and content; an auxiliary window holds one task,** with no navigation to other areas and a close button for when the task is done.
- **Choose the right moment to open a new window,** e.g. Mail's Compose. Don't open new windows by default; offer "open in new window" via a context menu or the File menu.
- **Don't create custom window UI.** No custom frames or controls, and no imitation of the system's; an imperfect match feels broken. Call them "window" in user-facing text.
- **Only one window is key, and the state shows.** The key window has colored close/minimize/zoom buttons; others have gray ones, and inactive windows have no vibrancy and look subdued and farther away. Ours: touches §7. [mac]
- **Don't put critical information or actions in a bottom bar,** because people often move windows so the bottom edge is hidden. Use it only for a little info about the window or selection (Finder's status bar: item count, selected count, free space). For more, use an inspector. [mac]

### Sheets
Source: [Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets)

- **A sheet is for a scoped task closely tied to the current context,** e.g. attaching a file or choosing a save location.
- **Cancel dismisses without saving, Done dismisses after finishing, Back goes to the previous step and never dismisses.** Always pair Done with Cancel (or Back): Done alone implies the only way out is to finish. Never show all three together.
- **For complex or long flows, use a new window or full screen instead of a sheet** (a full-screen modal on iOS/iPadOS). A modal form that outgrows a few sections is a window.
- **Show only one sheet at a time.** If a sheet leads to another, close the first, then present the second.
- **Use a panel instead of a sheet for repeated input-and-observe loops,** e.g. find and replace. [mac]
- **In a single-view sheet, put Cancel on the leading edge of the top toolbar and Done on the trailing edge.** [iOS/iPad]
- **Resizable sheets rest at detents:** *large* (full height) and *medium* (about half). On iPhone, the medium detent suits progressive disclosure (the share sheet); skip it when full height matters (Messages and Mail compose). Include a grabber; support swipe-down to dismiss, confirming unsaved changes with an action sheet. [iOS/iPad]
- **A Mac sheet is a rounded card floating over a dimmed parent window,** which blocks only that parent; people can use other windows without dismissing it. [mac]
- **Present a sheet at a reasonable default size.** People don't expect to resize sheets, but supporting resizing helps when content benefits from expanding. [mac]

### Alerts and action sheets
Source: [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts) · [Action sheets](https://developer.apple.com/design/human-interface-guidelines/action-sheets)

- **Don't use an alert just to inform.** Show the information in context instead (Mail's offline indicator). Don't alert for common, undoable actions, even destructive ones like deleting an email.
- **Never show an alert at app launch.** For startup problems such as no network, show cached or placeholder data with a nonintrusive label.
- **An alert has a title, optional informative text and up to three buttons.**
- **Write a title that says what happened, where and why,** not "Error" or "Error 329347 occurred", and **no longer than two lines**. A full-sentence title uses sentence case with ending punctuation; a fragment uses title case with no punctuation.
- **Add informative text only if it adds value.** Don't explain the buttons; if you must, say *choose* and use the exact button title. Be direct and neutral, never accusatory or downplaying severity.
- **Use one- or two-word button titles that describe the result.** "OK" only in purely informational alerts, and never "Yes"/"No": in a confirmation use the specific verb ("Erase", "Convert", "Delete"). Always title the cancelling button "Cancel".
- **Default trailing (top of a stack), Cancel leading (bottom); destructive style only for destruction people didn't deliberately choose.** Detail: touches §5, SKILL §5.
- **To make people read the alert rather than hit Return, make no button the default.** A single-button alert whose button is the default uses "Done", not "Cancel".
- **Use the caution symbol sparingly,** only for unexpected data loss, never for tasks whose purpose is to overwrite or remove. [mac]
- **Use an action sheet, not an alert, for choices related to an action people started.** Alerts are unexpected and report problems; action sheets offer related options (Mail: discard, save, keep editing). Title on one line, destructive buttons at the top, Cancel at the bottom, and never scroll. [iOS/iPad]

### Popovers
Source: [Popovers](https://developer.apple.com/design/human-interface-guidelines/popovers)

- **Use a popover for a small amount of information or functionality,** a few related tasks. More than fits beside its source belongs in a sheet or a panel.
- **Point the arrow as directly as possible at the element that opened it.** Don't cover that element or content people need while using it.
- **A popover closes on a click outside or on a selection; add Close/Cancel/Done only for clarity.** With multiple selections, keep it open until dismissed.
- **Always save work when a nonmodal popover closes automatically.** Discard only on an explicit Cancel.
- **Show one popover at a time, never a cascade, and nothing on top except an alert.** One click or tap both closes the open popover and opens another, especially across bar buttons.
- **Size it to fit its content and animate size changes,** so it doesn't look like one popover replaced another. Never use a popover to warn, and don't say "popover" in help text ("Select the Show button").
- **On iPhone, a popover becomes a sheet in compact width.** [iOS/iPad]
- **Consider letting people detach a popover into a panel,** changing its appearance as little as possible. [mac]

### Panels
Source: [Panels](https://developer.apple.com/design/human-interface-guidelines/panels)

- **A panel floats above windows with supplementary controls for the active window or selection,** and looks less prominent than a main window. An inspector, which updates with the selection, is a panel; an Info window, which keeps its contents, is a regular window. [mac]
- **Prefer simple adjustment controls such as sliders and steppers** over text entry or select-then-act controls. Give the panel a brief noun title in title case ("Fonts", "Inspector"), never the word "panel": menus say "Show Inspector". [mac]
- **Show all open panels when the app activates and hide them when it's inactive;** keep them out of the Window menu's window list, and offer no minimize button. [mac]
- **Prefer standard panels to HUDs.** A HUD (dark, translucent) is for media apps or when a standard panel would hide essential content; keep it small, with small amounts of high-contrast color. [mac]

### Scroll views and page controls
Source: [Scroll views](https://developer.apple.com/design/human-interface-guidelines/scroll-views) · [Page controls](https://developer.apple.com/design/human-interface-guidelines/page-controls)

- **Make it obvious that content scrolls,** e.g. show partial content at the edge. Custom scrolling keeps the elastic behavior.
- **Never nest scroll views with the same orientation.** Horizontal inside vertical, or the reverse, is fine.
- **Page-by-page scrolling subtracts an overlap unit** (a line of text, a row of glyphs) from the view's height or width to keep context.
- **Scroll automatically only as much as needed:** to reveal a new selection or search hit, or back to the insertion point when typing resumes. If part of the selection is visible, don't scroll it all into view.
- **Use a scroll edge effect only behind floating interface elements.** It's not decorative and doesn't block or darken like an overlay. One per view; in split views each pane can have its own, at the same height. Recipe: touches §7.
- **A page control is for an ordered, flat list of pages, and more than about 10 dots are hard to count.** Don't color the dots, and don't animate page transitions while scrubbing. [iOS/iPad]

## 11. Navigation and organization

Apple's navigation stays still so content can move: navigation controls only navigate, top-level destinations never vanish or dim, and the selection stays lit along the path to what's shown. Text goes in lists, images in grids; hierarchy deeper than two levels leaves the sidebar for another pane.

### Sidebars and split views
Sources: [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars) · [Split views](https://developer.apple.com/design/human-interface-guidelines/split-views)

- **In general, show no more than two levels of hierarchy in a sidebar.** Deeper data → split view with a content list between sidebar and detail. Title each group with a succinct label; fold a lot of content behind disclosure controls.
- **Persistently highlight the current selection in each pane that leads to the detail view.** Clarifies relationships, keeps people oriented.
- **Extend visually rich content beneath the sidebar.** In iOS, iPadOS and macOS sidebars float above content in the Liquid Glass layer; let content scroll horizontally under it or apply a *background extension effect*, which mirrors adjacent content so it seems to stretch under the sidebar.
- **"Avoid hiding the sidebar by default"** so it stays discoverable; consider collapsing it automatically as the window shrinks (Mail) and letting people choose which areas it shows and in what order. Show/hide affordances: layout-type §8. [mac]
- **Avoid putting critical information or actions at the bottom of a sidebar.** People often move windows so the bottom edge is offscreen. [mac]
- **Set minimum and maximum pane sizes so the divider stays visible;** a too-small pane makes the divider seem to vanish. "Prefer the thin divider style"; a thicker one only when both sides show table rows with strong linear elements. Sizes: layout-type §8. [mac]

### Tabs
Sources: [Tab bars](https://developer.apple.com/design/human-interface-guidelines/tab-bars) · [Tab views](https://developer.apple.com/design/human-interface-guidelines/tab-views)

- **Use a tab bar to support navigation, not to provide actions.** Controls acting on the current view go in a toolbar.
- **"Don't disable or hide tab bar buttons, even when their content is unavailable."** Toggling availability makes the UI feel unstable; if a section is empty, explain why. Keep the bar visible across sections; only a temporary, self-contained modal may cover it.
- **Avoid overflow tabs.** A More tab hides destinations people then fail to notice; keep the default set to five or fewer for continuity between compact and regular sizes. [iPad]
- **Label every tab, single words whenever possible; "Prefer filled symbols or icons."**
- **Reserve the badge for critical information** (red oval, white number or "!") so it keeps its impact.
- **Avoid applying a similar color to tab labels and content-layer backgrounds.** Over colorful content, prefer a monochromatic tab bar or a clearly differentiated accent.
- **The tab bar floats above content at the bottom on a Liquid Glass background; with an accessory (Music MiniPlayer) it may minimize on scroll-down and move the accessory inline,** returning on a tab tap or scroll to top. [iOS]
- **A tab view holds closely related, mutually exclusive panes whose controls affect only their own pane.** Noun labels; inset it with window-body margin on all sides; tabs take one click and show every choice where a pop-up takes two and hides them; "Avoid providing more than six tabs in a tab view." [mac]

### Lists, tables and outlines
Sources: [Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables) · [Outline views](https://developer.apple.com/design/human-interface-guidelines/outline-views) · [Column views](https://developer.apple.com/design/human-interface-guidelines/column-views) · [Collections](https://developer.apple.com/design/human-interface-guidelines/collections)

- **Selection feedback follows what the row does.** Navigation tables persistently highlight the selected row to show the path; option lists highlight briefly then add a checkmark. Text in lists, images in collections: apple-layout §10.
- **Keep item text succinct; for long content list titles only and reveal content in a detail view.** Clipped machine strings truncate in the middle (layout-type §4).
- **Click a column heading to sort, click again to reverse; let people resize columns.** Headings are nouns, title case, no trailing colon; in an outline, sorting the primary column sorts at each hierarchy level (Finder). [mac]
- **Consider alternating row colors in a multicolumn table.** Helps track values across wide rows. [mac]
- **Use an outline view, not a table, for hierarchical data, and expose hierarchy in the first column only.** Other columns show attributes (size, date). [mac]
- **Clicking a disclosure triangle expands only that container; Option-click expands all its descendants. Retain people's expansion choices** and restore them next time. [mac]
- **Single-click an editable cell edits it; double-click may differ** (rename vs open a file). People like reordering even where they can't add or remove. [mac]
- **Use a column view for deep hierarchies people traverse back and forth without sorting:** the root in the first column, and a selected leaf shows information about itself (Finder: preview, dates, type, size). [mac]
- **Drill in with a disclosure indicator; an info button only reveals more about a row and never navigates.** Don't put an index on rows with trailing controls: people hit one aiming for the other. [iOS/iPad]
- **In a collection, pad items so hover and focus effects stay visible without overlapping; animate insert, delete and reorder; never change the layout while people interact unless they asked.**

### Disclosure, boxes and labels
Sources: [Disclosure controls](https://developer.apple.com/design/human-interface-guidelines/disclosure-controls) · [Boxes](https://developer.apple.com/design/human-interface-guidelines/boxes) · [Labels](https://developer.apple.com/design/human-interface-guidelines/labels)

- **Hide details until they're relevant.** Most-used controls at the top, always visible; advanced functionality hidden by default. A disclosure triangle points inward from the leading edge when collapsed, down when expanded, the view resizing to fit, with a label naming what it discloses ("Advanced Options").
- **A disclosure button (down when hidden, up when visible) expands options tied to one control, sits beside it, and "Use no more than one disclosure button in a single view."** Save sheet's expander.
- **Keep a box relatively small compared with its containing view.** Near window size it stops communicating separation and crowds content.
- **Use padding and alignment, not nested boxes, for subgroups.** Nested borders feel busy and constrained. A box title is a brief phrase, sentence case, no ending punctuation — except in a settings pane, where you append a colon.
- **Four label tiers carry relative importance:** primary; secondary for subheadings and supplemental text; tertiary for an unavailable item or behavior; quaternary for watermark text.
- **Make useful label text selectable.** Error messages, locations, IP addresses, serial numbers — let people copy them.

### Path controls and status bars
Sources: [Path controls](https://developer.apple.com/design/human-interface-guidelines/path-controls) · [Status bars](https://developer.apple.com/design/human-interface-guidelines/status-bars)

- **Use a path control in the window body, not the window frame.** Not for toolbars or status bars; Finder's path bar is at the bottom of the window body. Middle names hide when the path is too long. [mac]
- **The iOS status bar is transparent: blur content under it with a scroll edge effect,** hide it only temporarily for full-screen media, and bring it back with a simple gesture (single tap in Photos). [iOS/iPad]

### Search
Sources: [Search fields](https://developer.apple.com/design/human-interface-guidelines/search-fields) · [Searching](https://developer.apple.com/design/human-interface-guidelines/searching) · [Token fields](https://developer.apple.com/design/human-interface-guidelines/token-fields)

- **If possible, start searching immediately as people type.** Continuously refined results feel responsive; most relevant first.
- **Always show what's being searched:** a placeholder naming the content, a scope bar, or a title (Mail always names the mailbox searched).
- **Default to a broader scope and let people refine,** broad → narrow with a scope bar, or with tokens; pair tokens with suggestions, since people don't know which tokens exist.
- **Suggest recent searches before typing and predictions while typing;** if you show history, provide a way to clear it.
- **Aim to make all content searchable through a single location;** distinct sections may add a local search that filters the current view (Music library).
- **On iPad and Mac, place search by what it searches:** trailing side of the toolbar to search across columns or filter the detail (Mail, Notes, Freeform); top of the sidebar when it filters the sidebar; a sidebar or tab item for a dedicated discovery area, focused on arrival. [iPad/mac]
- **"Place search at the bottom if there's room";** at the top only when bottom content must not be covered. An inline field sits above its list and may pin to the top toolbar on scroll. [iOS]
- **A token field turns text into selectable, draggable tokens with a context menu;** a comma converts by default (consider Return too), and a delay before suggestions keeps them from distracting while typing. [mac]

#### Gaps
- The current HIG Lists and tables page contains no guidance on swipe actions, iOS edit-mode controls (delete/reorder affordances) or section header metrics; none of the assigned pages cover them.

## 12. Controls and forms

Apple would rather you choose than type, sizes and validates a field to what goes in it, and gives each control one job: a segmented control selects or acts, never both, and a toggle's form follows the platform and the place it sits.

### Entering data and text fields
Sources: [Entering data](https://developer.apple.com/design/human-interface-guidelines/entering-data) · [Text fields](https://developer.apple.com/design/human-interface-guidelines/text-fields)

- **When possible, offer choices instead of requiring text entry.** Pickers and menus beat typing even with a keyboard; don't ask for what settings or a permission can supply; accept paste and drop; prefill reasonable defaults.
- **Pair the placeholder with a separate label.** The placeholder ("username@company.com") vanishes on typing.
- **Match the field's size to the anticipated quantity of text.** Size signals how much to enter. Stack fields vertically, evenly spaced, with consistent widths per group (first/last name one width, address/city another).
- **Validate fields when it makes sense, at the right time.** Email: when people move to another field; user name or password creation: *before* they leave the field. Enable Next/Continue only once required data is entered.
- **Use a number formatter for numeric data;** never assume presentation, it varies by locale. "Never prepopulate a password field"; a secure field shows each character as a small filled circle.
- **Adjust line breaks to the field's needs, and consider an expansion tooltip to show the full clipped/truncated text.** Default clips; alternatives wrap at character or word, or truncate with an ellipsis at beginning, middle or end. The tooltip appears when the pointer rests on the field. [mac]
- **Show the right keyboard type and a Clear button at the trailing end;** the leading end shows purpose, the trailing end extra features. [iOS/iPad]

### Combo boxes and pickers
Sources: [Combo boxes](https://developer.apple.com/design/human-interface-guidelines/combo-boxes) · [Pickers](https://developer.apple.com/design/human-interface-guidelines/pickers)

- **A combo box = text field + pull-down button; custom entries are not added to the list.** Populate it with a meaningful default (not necessarily the first item) and keep list items no wider than the field. [mac]
- **Fit the chooser to the list:** short → pull-down button (a picker is too heavy); medium-to-long → picker, logically ordered; very large → list or table.
- **Avoid switching views to show a picker.** Show it in context, below or near the field, typically in a popover.
- **Consider less granularity for minutes:** any interval that divides 60, e.g. 0, 15, 30, 45.

### Segmented controls
Source: [Segmented controls](https://developer.apple.com/design/human-interface-guidelines/segmented-controls)

- **Keep control types consistent within one control.** No actions in a selection control, no selection state in an action control; macOS also has multiple-choice (Keynote font attributes) and momentary segments (Mail Reply/Reply All/Forward).
- **Limit the number of segments.** "No more than about five to seven segments in a wide interface and no more than about five segments on iPhone."
- **Equal widths, content of similar size, text or images — not a mix.** Noun labels need no introductory text; icon segments get a tooltip each where the app has tooltips.
- **On Mac, switch the main view with a tab view; segmented controls switch views in toolbars and inspector panes.** Separate app sections → tab bar. [mac]

### Sliders and steppers
Sources: [Sliders](https://developer.apple.com/design/human-interface-guidelines/sliders) · [Steppers](https://developer.apple.com/design/human-interface-guidelines/steppers)

- **Use familiar directions:** min leading, max trailing; vertical min at the bottom. Supplement a wide range with a text field and stepper for exact values.
- **Linear for fixed ends (opacity 0–100%), circular for repeating values** (rotation 0–360°; 4 spins = 1440°). [mac]
- **Consider live feedback as the value changes.** Dock Size slider rescales icons live. [mac]
- **Label tick marks usually only at min and max** (periodic labels for nonlinear scales), with a tooltip showing the thumb's value on hover. [mac]
- **A stepper shows no value itself: it sits beside the field it changes;** Shift-click for 10× the increment on large ranges. [mac]

### Toggles
Source: [Toggles](https://developer.apple.com/design/human-interface-guidelines/toggles)

- **Make state differences obvious without color alone:** add or remove fill, show or hide the background shape, change an inner detail (checkmark, dot).
- **"Use the switch toggle style only in a list row."** Outside a list, a button that toggles (Phone's filter button gains a blue highlight), with no explanatory label. [iOS/iPad]
- **Mac grammar** (touches §4): a checkbox for a single on/off setting and for hierarchies, indented under a parent that shows mixed when its children differ; radio buttons for two to five exclusive options, a pop-up beyond about five; a switch only to emphasize a setting or turn a group on/off — checkboxes and radios in app settings, switches in the grouped form, mini for subordinate rows. Don't replace an existing checkbox with a switch; none of them go in toolbars or status bars. [mac]
- **Space horizontal radio buttons at the width of the longest label.** [mac]

### Color wells
Source: [Color wells](https://developer.apple.com/design/human-interface-guidelines/color-wells)

- **On click a color well highlights to confirm it's active, opens the picker, then shows the chosen color;** wells accept drags from each other and from the picker. [mac]

## 13. Status and data display

Apple keeps status honest and out of the way: progress that is accurate and always moving, a spinner only beside work people started, levels in whole units. Chart taste lives in apple-craft §14; this chapter adds only what that leaves out.

### Progress indicators
Source: [Progress indicators](https://developer.apple.com/design/human-interface-guidelines/progress-indicators)

Keep it moving, go determinate once the total is known, never morph a spinner into a bar, name the work: touches §9.

- **When possible, use a determinate progress indicator.** Lets people decide to wait, do something else, retry later or abandon.
- **Be as accurate as possible; even out the pace.** "Showing 90 percent completion in five seconds and the last 10 percent in 5 minutes" feels stalled or deceptive. If a process stalls, explain the problem and what to do.
- **Display progress in a consistent location.** Within and across apps and platforms.
- **When feasible, let people halt processing.** Cancel if interrupting is harmless; Pause beside it if stopping loses work (a partial download); say so when halting has a cost.
- **Prefer a spinner for background operations or constrained space, and avoid labelling it.** Server fetches, inside a text field, next to a button; people initiated the process, so a label is redundant. [mac]
- **Pull-to-refresh supplements automatic updates, never replaces them;** its title, if any, gives useful information (Podcasts' last-update time), never how to refresh. [iOS/iPad]

### Gauges and level indicators
Source: [Gauges](https://developer.apple.com/design/human-interface-guidelines/gauges)

- **Discrete capacity segments fill completely — never partially — one per unit;** for large ranges use the continuous style, since segments become too small. [mac]
- **Change the whole fill color at significant levels** (very low, very high, past middle), or use a gradient that carries meaning (red → blue for hot → cold).
- **Write succinct labels for the current value and both endpoints.**

### Charts
Sources: [Charts](https://developer.apple.com/design/human-interface-guidelines/charts) · [Charting data](https://developer.apple.com/design/human-interface-guidelines/charting-data)

Title, size, gridlines, marks, color and continuity: apple-craft §14.

- **Not all data needs a chart.** If you aren't conveying information about it, use a scrollable, searchable, sortable list or table.
- **Never require interaction to reveal critical information.** Interaction adds detail (Stocks' period, a dragged vertical indicator); animate mark and axis changes so people notice them.
- **Align a chart with surrounding elements.** Align leading edges; consider moving the Y axis to the trailing side so tick labels don't protrude; anchor orphan labels to a grid line with a tick.
- **In compact environments, maximize plot-area width.** Shorten vertical-axis labels; move units to the title; put long axis labels inside the plot when unobscuring.
- **Add visual separation between contiguous color areas.** Separators between stacked bar segments.
- **Write values, not impressions:** actual values instead of "rapidly" or "almost"; "June 6" not "6/6"; "60 minutes" not "60m"; name the series, not its color.

### Text and web views
Sources: [Text views](https://developer.apple.com/design/human-interface-guidelines/text-views) · [Web views](https://developer.apple.com/design/human-interface-guidelines/web-views)

- **Make useful text selectable** (§11 Labels).
- **Avoid using a web view to build a web browser.** Brief in-context web access is fine; replicating Safari is "unnecessary and discouraged." When people will visit several pages, provide back and forward.

## 14. Patterns

Apple interrupts in proportion to importance, never makes people wait or commit before they've seen value, makes everything reversible and saved without asking, and reaches for the system's mechanism (Edit menu undo, ⌘, settings, system full screen) before a custom one.

### Feedback and modality
Sources: [Feedback](https://developer.apple.com/design/human-interface-guidelines/feedback) · [Modality](https://developer.apple.com/design/human-interface-guidelines/modality)

Confirming in proportion (motion in place, toasts for invisible effects): SKILL §5, touches §5.

- **Match the significance of information to how it's delivered.** Status works best passive (viewable when wanted) and near the items it describes (Mail's last-update time and unread count in the mailbox toolbar); a possible-data-loss warning must interrupt.
- **Warn only about data loss that's unexpected and irreversible.** Don't warn when loss is the expected result — Finder doesn't confirm every Move to Trash.
- **Show people when a command can't be carried out and help them understand why.** Maps explains it can't route to and from the same location.
- **Present content modally only when there's a clear benefit; keep it simple, short, and never "an app within your app."** If it needs subviews, give a single path and no buttons that could be mistaken for the dismiss button; title it with the task.
- **Always give an obvious way to dismiss, and confirm before closing when content could be lost** — for gesture and button dismissal alike, with a save option.
- **Let people dismiss a modal view before presenting another.** An alert may appear above everything, including other modals, but never show more than one alert at a time.

### Loading and launching
Sources: [Loading](https://developer.apple.com/design/human-interface-guidelines/loading) · [Launching](https://developer.apple.com/design/human-interface-guidelines/launching)

- **"The best content-loading experience finishes before people become aware of it."** Show something as soon as possible — a blank wait reads as a bug — and keep other actions available while content loads. Skeleton recipe: SKILL §5.
- **Launch instantly.** People "sometimes … don't want to wait more than a couple of seconds"; launch ends when the first screen is ready, and onboarding comes after.
- **Restore the previous state when your app restarts,** to granular detail: scroll position, windows in the same state and location people left them.
- **Downplay the launch experience.** Not "an opportunity for artistic expression": no splash, About-like screen or logo; a launch screen, where required, is nearly identical to the first screen (just the color if that's all it shows first, current appearance) with no text. [iOS/iPad]

### Onboarding and help
Sources: [Onboarding](https://developer.apple.com/design/human-interface-guidelines/onboarding) · [Offering help](https://developer.apple.com/design/human-interface-guidelines/offering-help)

- **Design onboarding that's "fast, fun, and optional,"** and only if people can't understand the app by using it. Teach through interactivity; prefer context-specific tips near the UI they refer to over one flow; postpone setup behind reasonable defaults; a skipped tutorial never returns on its own but stays findable.
- **Tips are for simple features** — more than three actions is "probably too complicated for a tip." One or two sentences of direct action language, nothing promotional; show them only to people who don't already use the feature, at a set frequency (e.g. once every 24 hours).
- **A tooltip explains the action the control initiates, ideally starting with a verb** ("Restore default settings"): only the control pointed at, without repeating its name, "at most 60–75 characters", sentence case, different text for different states. Needing a lot of text signals the UI should be simpler. Mechanics: SKILL §7. [mac]
- **Match the input device's words** — don't say "click" on iPhone or "tap" on Mac — and don't spend help on standard components.

### Undo and redo
Source: [Undo and redo](https://developer.apple.com/design/human-interface-guidelines/undo-and-redo)

Naming the action and scrolling to what was restored: touches §5.

- **Let people undo multiple times,** back to a logical step such as opening or saving the document; coalesce incremental adjustments to one property into one step.
- **Provide undo and redo buttons only when necessary.** People use the Edit menu (Undo and Redo at its top, ⌘Z / ⇧⌘Z) or shake; buttons use the standard symbols in a toolbar. Don't redefine three-finger swipe or shake. [iOS/iPad]

### Drag and drop
Source: [Drag and drop](https://developer.apple.com/design/human-interface-guidelines/drag-and-drop)

Failed drops and selection after a drop: touches §6; the HTML5 API: SKILL §10.

- **Same container moves; a different container copies; between apps always copies.** Option at drop time forces copy (released before the drop, it reverts to move). Before changing a default, prefer the behavior "least likely to result in frustration or data loss"; offer menu commands as an alternative.
- **Display a drag image as soon as the selection moves about 3 points,** translucent so destinations show through, kept until the drop. Change it only to predict the result; several items flock together with a count badge (updated when the destination accepts only some) and ungroup on drop; avoid constant, radical changes.
- **Show a destination cue only while hovering over it, and only if it can accept** (insertion point or container highlight; otherwise nothing or "not allowed"); with several candidates, identify one at a time. Auto-scroll a scrolling destination; stop once the drag leaves it.
- **Let people select and drag in a single motion, and drag from an inactive window without activating it or disturbing its background selection.** [mac]
- **Consider spring loading:** holding a drag over a button or segment activates it (Calendar's day/week/month/year segments; force click on a Magic Trackpad).
- **Offer representations from highest to lowest fidelity; on drop take the richest you accept and only the relevant part** (Mail keeps a dropped contact's name and email). Dropped text keeps its style where both sides support it, else takes the destination's.
- **Give feedback when a drop needs time** (a placeholder at the drop location) **or starts a task.** Prefer making a drop undoable; confirm only an irreversible one (Finder's write-only folder).

### Searching
Source: [Searching](https://developer.apple.com/design/human-interface-guidelines/searching)

- Scope, suggestions, one search location and placement: §11 Search. **If search is important, give it a primary position** (Notes: bottom toolbar; a dedicated Search tab).

### Settings
Source: [Settings](https://developer.apple.com/design/human-interface-guidelines/settings)

- **Minimize the number of settings; defaults are the experience for most people.** Don't ask for what you can detect (Dark Mode, accessories); don't duplicate systemwide settings — a duplicate implies the system one doesn't apply, or that yours affects other apps.
- **Prefer task-specific options in the screens they affect** (show/hide parts of the view, reorder, filter); in Settings they're disconnected from context and their results hidden.
- **Include a Settings item in the App menu (⌘,); avoid settings buttons in a window's toolbar.** Document-level options go in the File menu. [mac]
- **The settings window has a noncustomizable, always-visible toolbar of panes that always marks the active one;** minimize and maximize dimmed; it sizes itself to the current pane, takes the pane's name as its title ("*App Name* Settings" for one pane) and reopens on the last pane viewed. [mac]

### Documents and files
Source: [File management](https://developer.apple.com/design/human-interface-guidelines/file-management)

- **Help people be confident their work is always preserved unless they cancel or delete it.** Avoid explicit save; autosave periodically and on close or app switch.
- **With autosave off, mark unsaved changes with a dot on the close button and beside the name in the Window menu; with autosave on, no dot.** "Edited" may follow the title, removed as soon as a save happens. [mac]
- **A custom file browser respects people's understanding of the file system:** open on the most relevant place but let people browse everywhere; hide extensions by default but let people show them, in every open/save interface.
- **Make a custom open interface convenient:** open recent, filters, multi-select, and the button retitled to the task ("Insert"); new documents are "Untitled" until named, saved to a logical default location. [mac]

### Full screen and multitasking
Sources: [Going full screen](https://developer.apple.com/design/human-interface-guidelines/going-full-screen) · [Multitasking](https://developer.apple.com/design/human-interface-guidelines/multitasking)

- **In full screen, adjust proportions subtly without changing which items appear, and don't programmatically resize the window.** Temporarily hide toolbars, revealed by the pointer at the top of the screen; keep essential controls reachable.
- **Let people choose when to enter and exit:** Enter Full Screen button, View menu or ⌃⌘F, never a custom menu of window modes; never exit automatically. Use the system full screen, which accommodates the camera housing. [mac]
- **Notify on completion of important or time-sensitive tasks people left, not routine ones;** finish user-initiated tasks in the background, and pause what needs attention when people switch away, resuming as if they never left.

### Notifications and accounts
Sources: [Managing notifications](https://developer.apple.com/design/human-interface-guidelines/managing-notifications) · [Managing accounts](https://developer.apple.com/design/human-interface-guidelines/managing-accounts)

- **Build trust by accurately representing urgency.** Time Sensitive only for what's happening now or within an hour, never marketing; offer in-app notification settings.
- **Delay sign-in as long as possible, and always name the method** — "Sign In with Face ID", not "Sign In" — mentioning only methods available in context.

#### Specs
| Interruption level | Meaning | Overrides scheduled delivery | Breaks through Focus |
|---|---|---|---|
| Passive | View at leisure | No | No |
| Active (default) | Good to know on arrival | No | No |
| Time Sensitive | Needs immediate attention | Yes | Yes |

### Haptics
Source: [Playing haptics](https://developer.apple.com/design/human-interface-guidelines/playing-haptics)

Meaning, consistency and the Aiden mapping: touches §3, §11; SKILL §7.

- **Match haptic intensity and sharpness to the accompanying animation; prefer short haptics for discrete events.** "The best haptics go unnoticed but are missed when off."
- **On a Force Touch trackpad, play alignment when a dragged item snaps into alignment or reaches a scrubber's start, end, min or max; level change when crossing discrete pressure levels.** [mac]

## 15. System surfaces and AI

Outside its own windows Apple's taste is restraint and honesty: one notification per event, urgency that matches reality, glanceable content that opens on the right place, and nothing that fakes a system mark. With AI the person stays in charge: output is labelled as AI, sits next to its undo and retry, and is explained in human terms, never in scores.

### Notifications
Source: [Notifications](https://developer.apple.com/design/human-interface-guidelines/notifications) · [Managing notifications](https://developer.apple.com/design/human-interface-guidelines/managing-notifications)

- **One concise notification per event, even when nobody responds.** Repeats fill Notification Center and lead people to turn off all your notifications. Don't tell people to go and do a task in the app (they forget it once the banner goes); offer an action instead. Errors are alerts, not notifications.
- **When the app is frontmost, the system shows nothing: put the news in the view.** Make it discoverable but not invasive, e.g. bump a badge or insert the data where it belongs (Mail just adds the message to the unread list).
- **Title: a short headline, title case, no ending punctuation; no app name or icon.** Use the event, subject or headline. If all you have is a generic title ("New Document"), leave it out and let the system show the app name; the system already draws a large app icon at the leading edge.
- **Body: complete sentences in sentence case, never truncated by you.** The system truncates when needed. Keep sensitive content out, and write a generic placeholder for hidden previews ("New comment", "Reminder", "Shipment"), since the system otherwise shows only the icon and *Notification*.
- **Up to four actions, each a short title-case label naming the result.** Pick common, time-saving tasks (Calendar's Snooze); no app name; never an action that merely opens the app (tapping does that); prefer nondestructive ones, and give destructive ones enough context. Each action carries a simple symbol on the trailing side of its title.
- **A badge counts unread notifications and nothing else.** Never weather, dates, prices or scores. Update it as soon as the notifications are read, never make it the only channel for essential information, and never draw a fake badge: people who turned badges off get them anyway.
- **Urgency must be honest.** Four interruption levels: *Passive* (read at leisure), *Active* (the default: worth knowing on arrival), *Time Sensitive* (affects the person now: happening now or within an hour; it breaks through Focus and scheduled delivery, and the system re-asks people periodically whether to keep allowing it), *Critical* (health and safety, entitlement only). Never raise urgency for low-priority information, and never use Time Sensitive for marketing.

### Live Activities
Source: [Live Activities](https://developer.apple.com/design/human-interface-guidelines/live-activities)

- **A Live Activity is for a task with a defined beginning and end, at most eight hours.** It shows what people need at a glance, and a tap opens the app at the related detail. No ads or promotions. It starts on iPhone/iPad and also appears on Lock Screen, in the Dynamic Island, in StandBy, and in a paired Mac's menu bar (compact, minimal and expanded, at iOS dimensions). [iOS/iPad]
- **Four presentations, each a step of one design.** *Compact* (one activity, two elements either side of the TrueDepth camera): the most important information only (two logos and the score), the two sides reading as one piece with consistent color and type, as narrow as possible and snug against the camera, both linking to the same screen. *Minimal* (several activities, up to three, circular or oval): show updated information, not just a logo (Timer shows the remaining time). *Expanded* (touch and hold): keep the relative placement of the compact elements so it grows predictably, and wrap content tightly around the camera. *Lock Screen*: a banner similar to expanded, not a copy of a notification layout. [iOS]
- **The Dynamic Island is always black and opaque.** Only the Lock Screen presentation may take a custom background, used sparingly and verified in Dark Mode and on Always-On. On the Island use bold colors for text and objects, tint the key line that outlines it in dark to match your content, and never add UI in your app that points at the Island. [iOS]
- **Large, heavier text: medium weight or more; small text sparingly.** A logo mark goes without a container, never the full app icon.
- **Fit limited-width presentations in a 28 pt circle.** Use an abbreviation or graphic instead of text; if leading and trailing don't both make sense, ship leading only. [iOS]
- **Concentric margins, nothing drawn to the Island's edge.** Keep even margins between rounded shapes and the edge, with content snug inside a margin concentric to the outer corner. Separate a block with an inset container shape or a thick line. On the Lock Screen use the standard **14 pt** margin so the activity aligns with notifications.
- **Height follows content.** On the Lock Screen and in expanded, shrink when there is little to show and grow as information arrives (rideshare: short while locating a driver, taller with the ETA and driver).
- **Animations last at most two seconds and carry information.** Use the content-replace or numeric transitions (a score ticking, a timer fading at zero); move elements to their new positions instead of removing and re-adding them; avoid overlaps by animating out and back in; in a list animate only the moving item and fade the others. Nothing animates on reduced-luminance Always-On.
- **One simple control at most.** Offer only essential actions people trigger once or pause/resume; a single interactive element avoids mis-taps.
- **Update only on new content; alert only for essential updates.** An alert lights the screen, plays the sound and shows expanded; never also send a push notification for the same update. Track several events with one activity that rotates through them. End it the moment the task ends: the Dynamic Island removes it at once, the Lock Screen and Mac menu bar keep it up to **four hours**, and **15–30 minutes** is usually enough (rideshare: 30 min for the summary and tip). Starts must be expected (after an order, a ride request), with an off switch in the matching app view.

#### Specs (pt)
| iPhone screen (portrait) | Compact (each side) | Minimal (width range × h) | Expanded (w × h range) | Lock Screen (w × h range) | Limited width |
|---|---|---|---|---|---|
| 430×932 | 62.33×36.67 | 36.67–45×36.67 | 408×84–160 | 408×84–160 | 28×28 |
| 393×852 | 52.33×36.67 | 36.67–45×36.67 | 371×84–160 | 371×84–160 | 28×28 |

iPad Lock Screen: 500×84–160 on the 1366×1024 iPad, 425×84–160 on the others. macOS: use the iOS dimensions.

Widgets, Control Center controls and App Shortcuts are left out: Aiden ships none.

### Generative AI
Source: [Generative AI](https://developer.apple.com/design/human-interface-guidelines/generative-ai)

- **Keep people in control and say where AI is used.** Let people dismiss new content and revert or retry transformations. "Clearly identify when and where you use AI." "Never trick someone into thinking they're interacting with or viewing content authored by a human."
- **Put Edit, Undo, Retry or Adjust next to the generated content, and acknowledge corrections.** Signal clearly when an adjustment took effect.
- **Never automate the destructive or the hard to undo.** Deleting photos, purchases: get permission first and confirm significant actions. Say plainly that output may contain errors, and keep AI away from places where a hallucination could harm.
- **Set expectations up front.** Curated starter suggestions for open prompts, diverse example inputs, and the limitations stated with their reasons.
- **When a result is blocked or poor, coach the request.** Say what happened (Image Playground: "Unable to use that description") and offer example requests.
- **Design for slow output.** Give a loading experience or generate in the background; status copy names the work (touches §8). On failure, say what happened in plain language and give a clear next step.
- **Offer meaningfully different alternatives** when one answer may not fit, and a non-AI path when the feature is unavailable or declined (regular emoji beside Genmoji).
- **Feedback is voluntary and out of the way.** A quick thumbs-up/down in a clear, non-interrupting place, with detailed feedback for complex issues.

### Machine learning: presenting results
Source: [Machine learning](https://developer.apple.com/design/human-interface-guidelines/machine-learning)

- **Proactive results get less tolerance than requested ones.** Critical features need more accuracy than complementary ones (Face ID vs. QuickType). Set a confidence floor and don't show low-confidence results, especially proactive suggestions; Photos shows matches when confident and asks for confirmation when not.
- **Feedback labels state their consequence.** "Suggest less pop music", "Mute politics for a week", not a vague "dislike". An icon may help a label, never replace it. Act on explicit feedback immediately, everywhere, and persist it.
- **Update at the cadence of the mental model.** Typing suggestions change instantly; recommendations shouldn't churn continuously. Moving a button changes usage, so implicit signals shift with the UI.
- **Offer few, diverse options, most likely first.** Fit them on one screen without scrolling, rank by confidence or context and consider preselecting the first, and mark differences with brief descriptions (Maps: no-toll, scenic, highway).
- **Corrections use the controls the automation used.** Photos shows its auto-crop controls so people refine or undo; show the corrected result at once, persist it, and let people correct the correction. Prefer guided correction (alternatives to pick) over freeform. If doing it by hand is easier, people abandon the feature, and corrections never excuse low-quality results.
- **Translate confidence into reasons, or imply it by ranking.** "Because you listen to pop music", not "97% match"; if you must show it, use categories ("high chance"); show numbers only where people expect statistics (weather, sports, polls). Prefer actionable phrasing ("Consider waiting for a better price").
- **Attribution is factual and pitched right.** "Because you've read nonfiction", never "Because you love nonfiction"; neither so specific it feels watched nor so general it feels impersonal; no jargon.
- **Show how to get good results instead of an empty one.** Placeholder text that suggests input (Photos search: "Photos, People, Places…"), live guidance (Memoji: more light, move closer), alternatives instead of no results, and the reason when results are poor.

### Playing audio and video
Source: [Playing audio](https://developer.apple.com/design/human-interface-guidelines/playing-audio) · [Playing video](https://developer.apple.com/design/human-interface-guidelines/playing-video)

- **Silent mode plays only explicitly initiated audio.** Media, alarms and A/V messaging play; keyboard clicks, effects and soundtracks are silenced. Adjust relative mix levels, never the system volume; pause the moment headphones disconnect. On the Mac, notification sounds mix with other audio. [iOS/iPad]
- **Show video at its original aspect ratio, never with baked-in letterbox or pillarbox.** Padding in the frame shrinks the video in both modes and breaks edge-to-edge contexts like Picture in Picture. A custom player must mirror the system player's behavior; Space plays and pauses on every device with a keyboard.
- **Avoid loading screens.** If loading exceeds **two seconds**, show black with a centered spinner and minimal content, and start playback as soon as possible. Resume from the previous position without asking.

#### Gaps
- The Notifications HIG has no guidance on notification **grouping/threading** (thread identifiers, summary text); only Focus and scheduled-delivery summaries are covered. Not established from the HIG.

## 16. iPhone and iPad metrics

The numbers behind the phone shell's feel. On iOS 26 bars float as glass capsules off the edges, the content runs under them to the screen's foot, and every inner corner nests in the display's curve. Most figures are community measurements, tagged with the iOS version they were read on; read safe areas, margins and keyboard frames at runtime, never hard-code them.

### Screens and safe areas
Source: [Use Your Loaf: iPhone 17 Screen Sizes](https://useyourloaf.com/blog/iphone-17-screen-sizes) · [Use Your Loaf: iPhone 16 Screen Sizes](https://useyourloaf.com/blog/iphone-16-screen-sizes) · [Modaal: Screen sizes, safe areas and corner radii](https://docs.modaal.dev/articles/screen-design-constraints) · [HIG Layout](https://developer.apple.com/design/human-interface-guidelines/layout)

- **Lay out against the safe area; let backgrounds run to the edges.** Text, controls and tap targets stay inside the part not covered by hardware or bars. [HIG Layout](https://developer.apple.com/design/human-interface-guidelines/layout) · [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **Inside a display corner, radius = screen radius − margin.** Display radii: 62 pt (iPhone 17, Air, 17 Pro Max), 55 pt (iPhone 16), 47.33 pt (16e), square (SE); 30 pt on iPad Pro, 25 pt on iPad (A16), 21.5 pt on iPad mini. [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **The status bar is 54 pt on every Dynamic Island iPhone, inside a larger 59, 62 or 68 pt top safe area.** Use 54 only to redraw a status bar in a mockup; on notch iPhones the two are equal. [iOS] [Community](https://mylarpwallet.com/guides/iphone-status-bar-dimensions) iOS 27 · [Community](https://useyourloaf.com/blog/iphone-17-screen-sizes) iOS 26
- **The home indicator owns the bottom.** The bottom inset is 34 pt in portrait on every Face ID iPhone, and the indicator has "its own 21pt tall 'box' that no other fixed elements can be shown in". iPads reserve 32 pt at the top and 20 at the bottom. [iOS] [Community](https://www.learnui.design/blog/ios-design-guidelines-templates.html) iOS 26
- **Design at the narrowest width first.** A layout that works at 390 pt "will almost certainly work" at 440 pt, not the reverse. [iOS] [Community](https://www.learnui.design/blog/ios-design-guidelines-templates.html) iOS 26

#### Specs
[Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0, [Community](https://useyourloaf.com/blog/iphone-17-screen-sizes) iOS 26.

| Device | Points | Status bar | Insets portrait (T/B) | Insets landscape (T/B/L/R) |
|---|---|---|---|---|
| iPhone SE (3rd gen) | 375×667 | 20 | 20 / 0 | 0/0/0/0 |
| iPhone 16 | 393×852 | 54 | 59 / 34 | 0/20/59/59 |
| iPhone 17, 17 Pro | 402×874 | 54 | 62 / 34 | 20/20/62/62 (Use Your Loaf) · 0/20/62/62 (Modaal) |
| iPhone 17 Pro Max | 440×956 | 54 | 62 / 34 | as above |
| iPhone Air | 420×912 | 54 | 68 / 34 | 20/29/68/68 (Use Your Loaf) · 0/20/68/68 (Modaal) |
| iPad (mini, A16, Pro) | 744×1133 to 1032×1376 | — | 32 / 20 | 32/20/0/0 |

The landscape top inset conflicts between the two sources (20 vs 0); read it at runtime.

### Bars
Source: [Modaal: System bars](https://docs.modaal.dev/articles/screen-design-constraints) · [Simon Dziak: The 15 points under my iPhone tab bar](https://simondziak.com/writing/ios-tab-bar-measured) · [shayann07/liquidglass reference measurements](https://github.com/shayann07/liquidglass/blob/main/docs/research/reference-measurements.md) · [Learn UI](https://www.learnui.design/blog/ios-design-guidelines-templates.html)

- **Inline navigation bar: 54 pt (44 before iOS 26).** Its top sits at the top safe-area inset. The large-title bar is 106 pt (54 + a 52 pt title row) with the title 34 pt bold, 16 pt in, collapsing to 54 once content has scrolled 52 pt. [iOS/iPad] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **Bar buttons are 44 pt glass circles, 16 pt from the side edge, top-aligned with the bar; items on one side share one 44 pt capsule.** [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **The tab bar is a centered 62 pt capsule 21 pt above the window bottom, on every iPhone.** It hugs its tabs (274 pt with three) and narrows them before coming closer than 21 pt to a side. Content scrolling under it needs 83 pt (21 + 62) of bottom clearance; the capsule sits 13 pt inside the 34 pt home-indicator inset. Measure the drawn pill, not the view: the 68 pt `UITabBar` view draws its glass 15 pt above itself, and the pill's top was 83.0 pt above the screen bottom. In landscape it is a 44 pt capsule 20 pt above the bottom. Tab labels are 11 pt. [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0 · [Community](https://simondziak.com/writing/ios-tab-bar-measured) iOS 26.4/27.0
- **The held tab bar grows a lens.** Device capture of the Phone app: a true capsule 62.9–64.3 pt tall; the resting selection one tab wide and 56 pt tall (0.89 of the bar), a flat inset rather than glass; the held lens 73 pt tall (1.135×), about one item + 16 pt wide, 4.3 pt proud above and below, formed within 2 frames (≤66 ms) of touch-down and subsiding over 330–460 ms. [iOS] [Community](https://github.com/shayann07/liquidglass/blob/main/docs/research/reference-measurements.md) iOS 26 device
- **Bottom toolbar: glass capsules 48 pt tall, 28 pt from the sides and 28 pt above the bottom.** [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0

### Margins, lists and controls
Source: [Modaal](https://docs.modaal.dev/articles/screen-design-constraints) · [UIView.readableContentGuide](https://developer.apple.com/documentation/uikit/uiview/readablecontentguide) · [Learn UI](https://www.learnui.design/blog/ios-design-guidelines-templates.html) · [HIG Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons) · [HIG Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility)

- **Content sits 16 pt from the edges on iPhone; 20 pt in windows 669 pt wide and wider.** [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **Single columns of text go in the readable width, which tracks text size.** Measured on an iPad in landscape: 672 pt wide (~87 characters per line) at the default size, 896 pt at the largest standard size. [iPad] [Apple docs](https://developer.apple.com/documentation/uikit/uiview/readablecontentguide) · [Community](https://useyourloaf.com/blog/readable-content-guides) iOS 9
- **List rows: 52 pt for one line, 70.67 pt with a subtitle, text 16 pt in; inset-grouped sections 16 pt from the sides with a 26 pt radius.** Primary text 17 pt regular, secondary 15 pt. [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0 · [Community](https://www.learnui.design/blog/ios-design-guidelines-templates.html) iOS 26
- **Search field: 44 pt tall, 16 pt from the sides.** [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0
- **Hit regions are 44×44 pt by default, 28×28 pt at minimum.** Space controls about 12 pt apart around bezeled elements and about 24 pt around the visible edges of unbezeled ones. [iOS/iPad] [HIG Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons) · [HIG Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility)
- **Bordered buttons are capsules 34.33 pt tall (`.regular`) and 50.33 pt (`.large`).** [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0

### Sheets and alerts
Source: [HIG Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets) · [UISheetPresentationController.Detent.medium()](https://developer.apple.com/documentation/uikit/uisheetpresentationcontroller/detent/medium()) · [Modaal](https://docs.modaal.dev/articles/screen-design-constraints) · [seunghan91 component specs](https://raw.githubusercontent.com/seunghan91/ios27-design-system/main/skills/ios27-design/references/components.md)

- **The medium detent is "approximately half the height of the screen" and is inactive in compact height.** Sheets always support the full-height detent; medium alone stops the sheet expanding. [Apple docs](https://developer.apple.com/documentation/uikit/uisheetpresentationcontroller/detent/medium()) · [HIG Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets)
- **Give resizable sheets a grabber.** People drag it to resize or tap it to cycle detents. [HIG Sheets](https://developer.apple.com/design/human-interface-guidelines/sheets)
- **Measured sheet: top corners 38 pt at the large detent, grabber 60×4 pt.** A Figma-kit extraction instead gives a 36×5 pt grabber 8 pt from the top and a 34 pt (iPhone) / 38 pt (iPad) top radius; unverified. [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0 · [Community](https://raw.githubusercontent.com/seunghan91/ios27-design-system/main/skills/ios27-design/references/components.md)
- **Measured alert: 320 pt wide, radius 34 pt, text inset 30 pt from the sides.** The older alert was 270 pt wide with a 14 pt radius. [iOS] [Community](https://docs.modaal.dev/articles/screen-design-constraints) iOS 26.5/27.0

### Keyboard
Source: [marybnq keyboard height gist](https://gist.github.com/marybnq/f716d7ab9598bad8035d7399f2f8a226) · [The Apple Wiki: iOS Keyboard](https://theapplewiki.com/wiki/Dev:IOS_Keyboard)

- **Never hard-code keyboard height.** It varies by device class and with the predictive/accessory bar, and on notch phones it includes the bottom safe area. Values below (pt, without / with the bar) stop at iOS 14-era devices. [iOS] [Community](https://gist.github.com/marybnq/f716d7ab9598bad8035d7399f2f8a226) iOS 14 era

| iPhone class | Portrait | Landscape |
|---|---|---|
| 4.7″ (SE, 6–8) | 216 / 260 | 162 / 200 |
| 5.8″ X-class (X, XS, 11 Pro, 12 mini) | 291 / 336 | 171 / 209 |
| 6.1–6.5″ (XR, XS Max, 11, 11 Pro Max) | 301 / 346 | 171 / 209 |

#### Gaps
- **Keyboard:** heights on iOS 26 or on any Dynamic Island iPhone.
- **Sheets:** grabber size (60×4 measured vs 36×5 in the kit extraction), medium-detent height in points and its radius.
- **iPad:** iOS 26 layout margins, readable width, and the frame of the iPadOS 26 top tab bar.
- **Controls:** whether the iOS 26 toggle is still 51×31, and the segmented control and slider sizes.
- **Landscape top inset:** 20 pt (Use Your Loaf, iOS 26) vs 0 (Modaal, iOS 26.5/27.0).

## 17. Measured AppKit metrics and timings

AppKit's real defaults, read live, not from documentation: the timings and sizes that make a Mac app feel native. Controls size to their title with about half their height as padding, 24 pt rows and 8 pt gaps run through everything, the ring and caret are flat accent marks, and every delay is long enough to forgive (1.5 s tooltip, 5 pt before a drag).

Environment: macOS 27.2.1 (build 26B131), arm64, `swiftc -O` probes in never-shown windows, user defaults only read. This Mac's overrides (`NSWindowResizeTime`=0.001, `KeyRepeat`=2, `InitialKeyRepeat`=15, Dark) are noted where they apply.

### Interaction timings
Source: runtime probe; HIG context: [Pointing devices](https://developer.apple.com/design/human-interface-guidelines/pointing-devices), [Keyboards](https://developer.apple.com/design/human-interface-guidelines/keyboards), [Motion](https://developer.apple.com/design/human-interface-guidelines/motion)
- **Double-click is 0.5 s, and it and key repeat are user settings: query them.** `NSEvent.doubleClickInterval` = 0.5 s. Key repeat is in 1/60 s ticks: this user's 15 / 2 give a 0.25 s delay and a 0.0333 s interval. [Runtime: macOS 27.2.1] [mac]
- **Tooltips appear after 1.5 s of hover, then instantly while one was recently shown.** The body is the 11 pt system font with a 6×2 pt content margin, 18 pt below the pointer. [Runtime: macOS 27.2.1] [mac]
- **Autorepeat controls wait 0.2 s, then fire every 25 ms; the stepper is slower at 0.5 s / 0.1 s, so values don't race.** Base, slider and scroller cells share the fast rate. [Runtime: macOS 27.2.1] [mac]
- **Spring-loaded targets open after 0.5 s of hovering during a drag.** [Runtime: macOS 27.2.1] [mac]
- **Explicit AppKit animations default to 0.25 s; implicit animation is off.** [Runtime: macOS 27.2.1] [mac]
- **Window frame animations scale sub-linearly with distance and cap at 0.35 s.** With the factory `NSWindowResizeTime` 0.2 (seconds per 150 px): +30 px 0.063 s, +150 0.221 s, +300 0.335 s, +1000 0.35 s; a diagonal change takes the time of its larger axis. [Runtime: macOS 27.2.1] [mac]
- **Gestures commit late, pans early.** Magnify starts at 0.3 and rotate at 20°; pan hysteresis is 1 pt for the mouse and 10 pt for touch. [Runtime: macOS 27.2.1] [mac]
- **A drag begins after 5 pt on either axis, tested per axis, not by distance.** 4.99 pt did not start one and 5 did; (4.5, 4.5) did not. Table rows start a vertical drag sooner, after >3 pt. [Runtime: macOS 27.2.1] [mac]

### Scrolling
Source: runtime probe; HIG context: [Scroll views](https://developer.apple.com/design/human-interface-guidelines/scroll-views)
- **Overlay scrollers by default; budget 17 pt beside a legacy one.** Legacy scrollers are 17 pt at regular and up (13 at small and mini); overlay small and mini are 15. [Runtime: macOS 27.2.1] [mac]
- **A line scroll and the page overlap are both 10 pt.** Paging keeps 10 pt of the previous page visible. [Runtime: macOS 27.2.1] [mac]
- **Elastic on both axes, locked to the predominant axis.** Scroll views adjust their insets for titlebars and toolbars automatically; scrollers don't autohide. [Runtime: macOS 27.2.1] [mac]

### Menus
Source: runtime probe; HIG context: [Menus](https://developer.apple.com/design/human-interface-guidelines/menus), [Context menus](https://developer.apple.com/design/human-interface-guidelines/context-menus), [The menu bar](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar)
- **Menu rows are 24 pt, inside 5 pt of padding above and below.** `NSMenu.size` is 34 for 1 item, 130 for 5, 250 for 10. A smaller menu font keeps the 24 pt rows and only narrows the width. [Runtime: macOS 27.2.1] [mac]
- **Separators are 11 pt; section headers are a full 24 pt row.** [Runtime: macOS 27.2.1] [mac]
- **macOS 27 hides menu item images unless the item opts in.** An image under the automatic setting adds no width; a visible one adds a 21 pt column. [Runtime: macOS 27.2.1] [mac]
- **Width is the title plus about 32 pt of chrome, grown by columns only when used.** A checkmark adds 14 (only once an item has a state); key equivalents take a ~46 pt column, +14 per extra modifier glyph (⌘X 46, ⌥⇧⌘X 74); a submenu arrow adds 31, a badge 52, each indentation level 12. `minimumWidth` is 0. [Runtime: macOS 27.2.1] [mac]
- **Menu and menu bar text are 13 pt; the status bar is 22 pt thick.** [Runtime: macOS 27.2.1] [mac]

### Buttons
Source: runtime probe; HIG context: [Buttons](https://developer.apple.com/design/human-interface-guidelines/buttons), [Disclosure controls](https://developer.apple.com/design/human-interface-guidelines/disclosure-controls), [Toggles](https://developer.apple.com/design/human-interface-guidelines/toggles)
- **Push buttons size to their title with about half the control height as padding per side, and no minimum width.** Padding: mini ≈8.4, small ≈10, regular ≈12.3, large ≈14.3, extraLarge ≈18.3. A title-less push button is 34 wide at regular, so "OK" fits in 43 pt; a minimum width is a layout decision (NSAlert applies its own). [Runtime: macOS 27.2.1] [mac]
- **Push, glass, automatic and accessory-bar buttons share one set of metrics.** Exception: flexible push and glass are 13 tall at mini. [Runtime: macOS 27.2.1] [mac]
- **Toolbar (textured) buttons stop growing at regular: 38×23 with a title, 26×23 image-only.** Alignment insets 1 top, 1 left, 2 bottom, 1 right. [Runtime: macOS 27.2.1] [mac]
- **Checkboxes and radios are 12/14/16/18/18 squares, the title ~6 pt after the box at regular and large and ~4 at small and mini.** [Runtime: macOS 27.2.1] [mac]
- **Round controls take the control height; the disclosure triangle and badge button don't.** The help button and push-disclosure square are 16/20/24/28/36; the disclosure triangle stays 13×13 and the badge (inline) button 28×18 at every size. [Runtime: macOS 27.2.1] [mac]
- **Sizes are identical in Light and Dark.** [Runtime: macOS 27.2.1] [mac]
- **Pop-up and pull-down buttons add an arrow area of 16/20/24/28/34 pt to the push width.** Pop-up "A" is 39/48/57/65/79 against push "A" at 23/28/33/37/45. [Runtime: macOS 27.2.1] [mac]
- **Each segment is as wide as a push button with that label, and every segment style measures the same.** One "X" segment equals push "X"; widths add per segment. [Runtime: macOS 27.2.1] [mac]

#### Specs
Fitting size w×h (pt). Titles use the 9/11/13/13/13 system font.

| Button | mini | small | regular | large | extraLarge |
|---|---|---|---|---|---|
| push "OK" | 30×16 | 36×20 | 43×24 | 47×28 | 55×36 |
| push "Cancel" | 47×16 | 56×20 | 66×24 | 70×28 | 78×36 |
| push (no title) | 26×16 | 30×20 | 34×24 | 38×28 | 46×36 |
| push, SF Symbol only | 26×16 | 31×20 | 39×24 | 43×28 | 51×36 |
| toolbar "Tag" (insets 1,1,2,1) | 28×16 | 33×19 | 38×23 | 38×23 | 38×23 |
| toolbar, image only | 18×16 | 22×19 | 26×23 | 26×23 | 26×23 |
| checkbox / radio "Tag" | 32×12 | 37×14 | 44×16 | 46×18 | 46×18 |

### Switches, sliders, steppers, progress, fields
Source: runtime probe; HIG context: [Sliders](https://developer.apple.com/design/human-interface-guidelines/sliders), [Steppers](https://developer.apple.com/design/human-interface-guidelines/steppers), [Toggles](https://developer.apple.com/design/human-interface-guidelines/toggles), [Progress indicators](https://developer.apple.com/design/human-interface-guidelines/progress-indicators), [Text fields](https://developer.apple.com/design/human-interface-guidelines/text-fields), [Color wells](https://developer.apple.com/design/human-interface-guidelines/color-wells)
- **Switches scale with control size, at a 2.25:1 aspect.** They are 36×16, 44×20, 54×24, 64×28 and 80×36. This corrects the "54×24 at every size" note in apple-evidence.md §2.3: setting `controlSize` before measuring changes the size. [Runtime: macOS 27.2.1] [mac]
- **Slider tracks are 4 pt at mini and small and 6 pt from regular up; knobs are horizontal capsules.** The large and extraLarge knob overhangs its 20 pt frame by 2 pt. With tick marks (2×2 pt dots), small sliders' knobs turn into narrow pointers (8×16, 10×18); from regular up the knob is unchanged. [Runtime: macOS 27.2.1] [mac]
- **Bar progress is 12 pt (mini, small) or 20 pt tall; spinners are 10, 16 or 32 pt, and stay 32 above regular.** [Runtime: macOS 27.2.1] [mac]
- **Search fields and combo boxes follow button heights; text fields cap at 24.** Search and combo are 16/20/24/28/36; text, secure and rounded-bezel fields 20/22/24/24/24; the token field 19/22/24/24/24. [Runtime: macOS 27.2.1] [mac]
- **Labels carry 2 pt horizontal alignment insets,** so a label's frame is 4 pt wider than its text. Label heights are 11/14/16. [Runtime: macOS 27.2.1] [mac]
- **Color wells are 2:1 at the control height (3:1 expanded).** 48×24 at regular, 72×24 expanded. [Runtime: macOS 27.2.1] [mac]

#### Specs
| Control | mini | small | regular | large | extraLarge |
|---|---|---|---|---|---|
| Switch | 36×16 | 44×20 | 54×24 | 64×28 | 80×36 |
| Slider knob, no ticks | 16×12 | 18×14 | 20×16 | 24×20 | 24×20 |
| Slider track | 4 | 4 | 6 | 6 | 6 |
| Stepper | 13×16 | 17×20 | 20×24 | 23×28 | 30×36 |
| Progress bar height | 12 | 12 | 20 | 20 | 20 |
| Spinner | 10 | 16 | 32 | 32 | 32 |

### Tables and outlines
Source: runtime probe; HIG context: [Lists and tables](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables), [Outline views](https://developer.apple.com/design/human-interface-guidelines/outline-views), [Sidebars](https://developer.apple.com/design/human-interface-guidelines/sidebars)
- **Rows are 24 pt whatever the row-size style; only source lists switch to 24/32/40, and the default resolves to 32.** Row metrics per style are in apple-layout §10.1. [Runtime: macOS 27.2.1] [mac]
- **Intercell spacing is 17×0 and the header 28 tall; no grid lines and no alternating rows by default.** Outline indentation is 13 pt per level, 12 in a source list. [Runtime: macOS 27.2.1] [mac]
- **Group rows are 28 pt in tables and 19 pt in source lists, with extra space above later groups:** 13 pt in source lists, 20 pt in automatic or inset outlines. [Runtime: macOS 27.2.1] [mac]
- **The source-list selection is an accent-colored pill inset 10 pt on each side.** It spans the full 24 pt row with a corner radius of ≈8 pt (7.7 measured at 4×, ±0.9), `#0070F5` in Light and `#007AFF` in Dark. [Runtime: macOS 27.2.1] [mac] Aiden does not copy the color: its source-list selection is the neutral plate (SKILL §5, Selection).

### Layout, spacing and regions
Source: runtime probe; HIG context: [Layout](https://developer.apple.com/design/human-interface-guidelines/layout), [Split views](https://developer.apple.com/design/human-interface-guidelines/split-views)
- **System spacing is 8 pt between controls at every size, but 6 pt from a label to its text field.** The label → field gap is 6 horizontally (8 vertically). The window edge margin is 20; `NSStackView` spacing 8, `NSGridView` 6 (layout-type §6). [Runtime: macOS 27.2.1] [mac]
- **Window corners push content in by their 16 pt radius.** The margins region is 20 at the sides and bottom (10 at the top of a titled window); corner adaptation makes the adapted edge 36, and the safe area 16. [Runtime: macOS 27.2.1] [mac]
- **With full-size content, the safe area starts under the 32 pt titlebar and clears the traffic lights.** Horizontal adaptation gives left 78 and right 16; margins add 10 below the titlebar (top 42). [Runtime: macOS 27.2.1] [mac]
- **The titlebar is 32 pt for standard windows, 24 for utility panels and 19 for HUD panels.** [Runtime: macOS 27.2.1] [mac]
- **Split dividers: thin 1, thick 9, pane splitter 10; `NSSplitViewController` defaults to thin.** [Runtime: macOS 27.2.1] [mac]
- **On resize the content pane gives first.** Holding priorities: sidebar 260, inspector 261, content 250; the sidebar minimum is 144 and the inspector is fixed at 270 (layout-type §8). [Runtime: macOS 27.2.1] [mac]

### Focus ring and caret
Source: runtime probe; HIG context: [Focus and selection](https://developer.apple.com/design/human-interface-guidelines/focus-and-selection), [Accessibility](https://developer.apple.com/design/human-interface-guidelines/accessibility)
- **The keyboard focus ring sits 3 pt outside the shape with a 0.5 pt overlap inside.** It is a flat band at 50% alpha with no feathering, following the shape's corners; the interior stays clear. [Runtime: macOS 27.2.1] [mac]
- **The ring color is `keyboardFocusIndicatorColor`.** Light `#0067F4` and Dark `#1AA9FF`, both at α 0.498. The ring geometry is the same in both appearances. [Runtime: macOS 27.2.1] [mac]
- **The text caret is a 2 pt-wide bar with 1.1 pt corner radius, drawn in `textInsertionPointColor` (#007AFF).** It is as tall as the line (2×17 for a 17 pt line). [Runtime: macOS 27.2.1] [mac]

### Alerts and popovers
Source: runtime probe; HIG context: [Alerts](https://developer.apple.com/design/human-interface-guidelines/alerts), [Popovers](https://developer.apple.com/design/human-interface-guidelines/popovers)
A later sweep on the same build (`apple-layout.md` §3) found the 260 pt layout for every message, button and accessory combination it tried, with the icon always above the text; the 520 pt layout below is the legacy path some long-message, three-button alerts still take.
- **Short alerts use a compact 260 pt-wide centered layout.** The 64 pt icon is centered at the top, and text runs 220 wide at x 20. The window is 176 tall for the message alone and 202 with informative text. [Runtime: macOS 27.2.1] [mac]
- **In compact alerts, two buttons split the width.** Each is 110×28 with an 8 pt gap and 16 pt insets. Three or more buttons stack vertically at full width (228×28, 6 pt gap). A single button is 228 wide. [Runtime: macOS 27.2.1] [mac]
- **Long alerts switch to a 520 pt-wide layout with the icon on the left.** The icon is 64 pt at x 20, text is 408 wide at x 92, and buttons are right-aligned 16 pt from the edge with 8 pt gaps. "Don't Save" moves to the leading side at x 88. The switch was triggered here by a long message with three buttons [INFERENCE: text length decides]. [Runtime: macOS 27.2.1] [mac]
- **Alert buttons are large size (28 pt), with a ≈91 pt minimum width in the wide layout.** "Save" measured 91, "Cancel" 96 and "Don't Save" 120 [INFERENCE: minimum from "Save"]. The first button gets Return, Cancel gets Esc, and Don't Save gets ⌘D (`keyEquivalent` "d"). [Runtime: macOS 27.2.1] [mac]
- **The alert message is bold 13 pt, and informative text and buttons are regular 13 pt.** [Runtime: macOS 27.2.1] [mac]
- **Popovers inherit their appearance, animate by default and are application-defined.** `appearance` is nil, `animates` true, `behavior` `.applicationDefined`, `contentSize` 0×0 and `hasFullSizeContent` false. [Runtime: macOS 27.2.1] [mac]

#### Specs
| Alert | Window (w×h) | Icon | Buttons |
|---|---|---|---|
| "Delete?" + OK/Cancel | 260×176 | 64 at top center | 2 × 110×28, gap 8, inset 16 |
| + informative line | 260×202 | 〃 | 〃 |
| one button | 260×176 | 〃 | 228×28 |
| four buttons | 260×278 | 〃 | stacked 228×28, gap 6 |
| long message + Save/Cancel/Don't Save | 520×222 | 64 at left (x 20) | Save 91, Cancel 96 (right, gap 8, inset 16); Don't Save 120 at x 88 |

### System colors (macOS)
Source: runtime probe; HIG context: [Color](https://developer.apple.com/design/human-interface-guidelines/color), [Dark mode](https://developer.apple.com/design/human-interface-guidelines/dark-mode)
- **System hues are lighter and more saturated in Dark.** Resolve them at draw time and never cache one appearance's value. [Runtime: macOS 27.2.1] [mac]
- **`controlAccentColor` (`#007AFF`) is not `systemBlue` (`#0088FF`) in macOS 27.** Use the accent for selection and emphasis, and systemBlue only as a hue. macOS has only `systemGray`; grays 2–6 are iOS-only. [Runtime: macOS 27.2.1] [mac]
- **Label and fill tiers are one ink at falling alpha;** values in appearance.md §1. [Runtime: macOS 27.2.1] [mac]
- **The emphasized selection is `#0064E1` in Light and `#0059D1` in Dark; unemphasized is `#DCDCDC` / `#464646`.** [Runtime: macOS 27.2.1] [mac]

#### Specs
Rounded sRGB, Multicolor accent.

| Color | Light (Aqua) | Dark (DarkAqua) |
|---|---|---|
| systemRed | #FF383C | #FF4245 |
| systemOrange | #FF8D28 | #FF9230 |
| systemYellow | #FFCC00 | #FFD600 |
| systemGreen | #34C759 | #30D158 |
| systemBlue | #0088FF | #0091FF |
| systemPurple | #CB30E0 | #DB34F2 |
| systemPink | #FF2D55 | #FF375F |
| systemGray | #8E8E93 | #98989D |
| separatorColor | #000000 α0.100 | #FFFFFF α0.120 |
| selectedTextBackgroundColor | #B3D7FF | #3F638B |
| windowBackgroundColor | #FFFFFF | #1E1E1E |
| underPageBackgroundColor | #F6F6F6 | #282828 |
| alternatingContentBackgroundColors | #FFFFFF, #F4F5F5 | #1E1E1E, #FFFFFF α0.047 |
| linkColor | #0068DA | #419CFF |
| findHighlightColor | #FFFF00 | #FFFF00 |

#### Gaps
- **Text-caret blink timing** and the **menu item selection flash** need a shown, key window, which the probe forbids.
- **Selection shape for inset, full-width and plain tables** didn't render in an unshown window; only source lists drew.
- **Popover arrow size and sheet default widths** need a presented window.
- **High-contrast colors** need the Increase Contrast setting turned on; resolving the high-contrast appearances by name returned the standard values.

## 18. Where Aiden departs from this

A review list, not a ruling: each item names an Apple practice from this file, where Aiden's current convention (SKILL.md, kit, Aiden) differs, and what to weigh. Some departures are deliberate (a terminal is not a document app); decide each one explicitly and record the decision in SKILL.md.

| Apple practice | Aiden today | Weigh |
|---|---|---|
| Menu items and buttons use title-style capitalization (§9 Menus, Buttons) | Kit menus, palette commands and buttons are sentence case ("Split right", "Move pane to tab…"); only native menu-bar items are Title Case (SKILL §3) | The HIG lets an app pick a style if it's consistent (§8 Writing), but asks for title case in menus specifically. Our context menus sit beside native ones on macOS |
| Context menus hide unavailable items; the menu bar dims them (§9) | Kit `Menu` supports dimmed rows (`MenuItem::disabled`) in any menu, context menus included | Audit context menus for dimmed rows; hide them instead (Cut/Copy/Paste excepted on macOS) |
| A context menu has about three groups at most; icons for all items of a group or none, used sparingly (§9) | Aiden's pane menu has four groups with an icon on every row | Trim groups; consider icons only on the groups that need scanning |
| Tooltips explain the action, start with a verb, don't repeat the control's name, ≤60–75 characters, sentence case, no period (§14 Offering help) | Tooltips are `"Label  ⌘B"`: the control's name plus its shortcut (SKILL §7) | The name-only form repeats the label for labeled controls; for icon-only buttons it is the label. Keep the keycap; write a verb phrase where the name alone doesn't explain |
| macOS: checkbox for a single setting, switch only for emphasized or group settings (§12 Toggles) | Settings toggles are iOS-style switches (SKILL §5) | Our settings follow System Settings' grouped-form look, where the HIG allows mini switches in single rows; checkboxes elsewhere |
| Settings open from the App menu and ⌘, in a settings window titled after its pane, never from a toolbar button (§14 Settings) | Aiden's settings are a sheet over the panel; the studio layout puts a Preferences gear beside the tab filter (SKILL §1) | The sheet is a deliberate design; the toolbar gear is the clearer departure |
| Avoid controls or critical information at the bottom of a window [mac] (§3 Layout) | The dock layout puts the tab bar, command field and bell at the window's foot (SKILL §1, dock.css) | The dock layout is opt-in; keep every dock command reachable from the menu bar and palette |
| Keyboard focus only for content (fields, list items); Full Keyboard Access reaches buttons (§7 Focus) | `:focus-visible` rings on any focusable control after keyboard use (SKILL §5) | Consistent with web-style navigation; check that list rows use a row highlight, not a ring |
| Sidebar icons follow the system accent color [mac] (§11 Sidebars) | Nav-row icons are ink (`--t3`/`--t2`), the active row a lifted card | Deliberate monochrome; revisit if sidebars should read as native source lists |
| Spinners never become bars; background-work spinners go unlabelled [mac] (§13 Progress) | Busy state shows in place with a label ("Committing…") (SKILL §5) | In-place labels are for foreground actions people started; keep background work unlabelled |
| Hierarchy by weight at the same size; avoid light weights (§3) | Weights 400/500/550, emphasis 400→550 at the same size (SKILL §3) | Aligned |
| Sans for all interface text; SF Mono only for code and terminal content (§3, apple-evidence §3.4) | Geist for all interface text, Ioskeley Mono Term for code and terminal content only (SKILL §3) | Aligned on roles; the face is the next row |
| Prefer the system font; SF Pro is the system font on macOS; use a custom font sparingly (§3 Typography — system fonts, §15 Widgets) | Geist on every platform, macOS included, never `system-ui`/SF (SKILL §3) | Deliberate: Geist is the house face, chosen for its look. Geist 13px matches SF 13pt in width, x-height and cap height (layout-type), so AppKit's sizes carry over; tracking is set per role, since Geist has no tracking table |
| Use readability margins to limit line length; the measure scales with text size (§1 WWDC17 812) | Copy blocks cap at ~66ch; omp's chat reads on an 880px measure at 14px (Reader; Wide 1000px, Full the pane's), its composer 736px, Spine 760px prose in a 920px column (SKILL §3, layout-type §2) | Deliberate for the chat transcript, ~95–100 characters a line `~`; keep the cap on other reading copy |
| Support Reduce Motion and Reduce Transparency (§0 Accessibility and adaptivity, §8 Accessibility) | Aiden, Reel and aiden-app honor neither: no reduced-motion paths and no opaque variants; the engine keeps both capabilities for other hosts, and Increase Contrast is routed (SKILL §6, §8) | Deliberate; motion must still never be the only channel (touches §10) |
| Avoid adding motion to frequent interactions; SwiftUI's springs last .5 s (§6 Motion principles; apple-craft §9) | Aiden's pane rearrangements animate: split and close 180 ms, move 250 ms, zoom 310 ms, each critically damped and 97% there by then; a shrinking pane's grid rewraps frame by frame; only the tab carousel keeps .42 s (SKILL §6, touches §2) | Deliberate: the motion shows where panes went, kept short enough that no key waits on it and free of overshoot or a landing snap |
| Keyboard focus: a ring for a text or search field, a highlight in a list (§7 Focus and selection) | A Aiden pane's focus is the `--grad` focus light along its top in every layout, filling in from the side focus came from while the old one drains (.26 s); cards wear no accent ring (SKILL §1, §6) | Deliberate: the practice covers fields and list items, not panes; the travelling light tells where focus landed, keyboard moves included |
| Apply color sparingly on glass, reserving it for status and primary actions (§4 Liquid Glass color, Color: best practices) | omp's thinking level heats through a hue per level with a flowing texture, a breathing glow from high and a flicker at max; the composer's effort ring keeps omp's level colors (touches §9) | Deliberate exception to color-for-meaning-only and the no-colored-glow rule; the shadow lint's `allow` marks the glow. Keep it to the level control |
| In menus a symbol introduces a group and text does the rest; icons for all items of a group or none (§9 Menus) | A Aiden tab shows one icon per block, in order, the focused one beside the title and each in its own state; working ones pulse as a wave into the title (SKILL §1) | Deliberate: the ordered stack shows a split tab's blocks and their states at a glance; never one icon and a count |
| An alert's corner radius is 26 pt with buttons 16 pt in [Runtime] (apple-layout §3) | `.mdl-alert` radius is 16 + `--ctl-h` / 2 = 30, concentric with its 28px capsules (SKILL §5 Modal composition) | Deliberate: the house nesting rule (inner = outer − inset) and Apple's own concentricity guidance for buttons in a sheet's corners (WWDC25 323 @17:09) over the measured 26; revisit if 30 reads soft beside native alerts |
| Alert message 13 pt bold; Save-dialog title 14 pt bold (apple-layout §3, §4) | Modal titles `.mdl-t` 15/550 (SKILL §3 titles 15–17 at 550) | Deliberate: the house title step (15–17 at 550, no weight above 550) holds in every modal; size and weight together carry what Apple does with weight alone |
| Compact alerts center their text under a centered icon [Runtime] (apple-layout §3) | Alerts are always left-aligned and have no icon (SKILL §5) | Aligned with the iconless sheet alert and the kit, which draws every alert left; nothing is left to center on |
| No keyboard shortcuts on dialog buttons beyond Return and Esc [HIG archive] (apple-layout §4.2) | The form dialog's primary carries its `⌘⏎` keycap (SKILL §5, §7) | Deliberate: keys are visible in this house; alerts show none |
| A sheet attaches to its parent; a free window sits visually centered (apple-layout §4.4) | Scope-modal dialogs hang from one top offset (14% of the scope, at least 48px); alerts sit a third down (SKILL §5) | Deliberate: a dialog keeps its top edge as it grows (SKILL §6) |
| Popovers have a 20 pt radius [Kit] (apple-layout §7) | Popovers take `--r-panel` 16; menus `--r-card` 12 (SKILL §5) | One shell radius for sheets, windows and popovers instead of a new token; revisit if popovers read too square beside native ones |
| Grouped-form rows inset their text 10 pt in a flat 3% card with no border (apple-layout §5.2) | Prefs rows inset 16 in a `--bg-4` with a 1px `--l2` ring (SKILL §5 Preferences) | Deliberate: house cards are lifted, and our rows carry a help line that wants the wider inset; section rhythm (10 / 30) and 13px headers follow Apple |
| iOS medium-detent sheets: radius 34, inset 8; grabber 60 × 4 [Kit] (apple-layout §13.2) | `--ph-sheet-r` 47 (the screen's corner less the 8px inset), grabber 36 × 5 (SKILL §1 Phone shell) | Deliberate: concentric with the display, as WWDC25 323 @6:12 describes; check the grabber against the kit's 60 × 4 |
| iOS alerts: 300 wide, radius 34, padding 14 [Kit] (apple-layout §13.1) | The phone alert takes 300 and 14 with radius 38, concentric with its 48px capsules (SKILL §5) | As the macOS alert: concentric over the drawn value |
| iOS: switches only in list rows; 44×44 pt targets; floating 62 pt tab bar, 54 pt navigation bar on iOS 26 (§12, §16) | Aiden's phone shell: 52 px top bar, a drawer instead of a tab bar, the chat composer as a pill over the home indicator (SKILL §1 Phone shell) | Compare the top bar against 54 pt; check the composer pill against the home indicator's zone (§16 Status bar and home indicator) |

Sources: [Apple Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines) (distilled from all 173 pages, read 2026-11-28 through developer.apple.com's DocC JSON) · WWDC sessions linked per bullet in §1 · Apple developer documentation linked per bullet · community measurements linked per bullet in §16 · AppKit measured live on macOS 27.2.1 (26B131), §17 · evidence and engine mapping: `apple-evidence.md`, `apple-craft.md`.
