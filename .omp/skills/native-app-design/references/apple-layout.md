# Apple layout and composition

How Apple composes a surface: where things go, how far apart they are, and how each kind of window or modal grows. `apple-craft.md` explains why Apple surfaces look expensive (light, shadow, material, type); this file covers the other half, why they look *composed*. `apple-practices.md` distils Apple's practice (§3 layout, §10 presentation, §17 runtime numbers, §18 Aiden's departures); this file collects the geometry behind them, surface by surface, with the sources reconciled. `layout-type.md` maps the control, row and type metrics to Geist. The house rules that use all this are SKILL §5 "Modal composition"; the reasons ours look generic are apple-craft §13.

Everything here is **Apple evidence**, not Aiden policy. Where a line says what Aiden does, it says "Aiden" or "house".

**Tags.** Every Apple number carries one.
- **[Runtime]**: macOS 27.2.1 (26B131), measured in-process on 2026-11-29. Frames, `intrinsicContentSize`, CALayer geometry and private getters of AppKit and SwiftUI views in alpha-0, never-key windows. These are model values, not pixels. Controls render their inactive look, so colors are inactive colors; geometry does not depend on it. SwiftUI text weights come from width matching and are marked [INFERENCE] where ambiguous.
- **[Kit mac › path]** / **[Kit iOS › path]**: Apple Design Resources, *macOS 27 UI Kit 27.0.3* (2026-10-28) and *iOS 27 UI Kit 27.1.3* (2026-10-26), Sketch layer JSON. Stack paddings and gaps are authored values. A kit is a drawing: it shows intent, not what AppKit computes.
- **[HIG]**: the current Human Interface Guidelines, fetched 2026-11-29. **[Apple doc]**: current developer documentation.
- **[HIG archive Key p.N]**: the Aqua HIG 2004–2015 via web.archive.org; keys in Sources. Archived "pixels" are 1× points.
- **[WWDC yy id @m:ss]**: a session, timestamped to the start of a ≥20 s transcript chunk.
- **[Community key]**: outside measurement or analysis; never Apple's recipe.
- **(practices §N)**: already catalogued in `apple-practices.md`, with its own tag there.

macOS points equal CSS px at 1×, and Geist 13px matches SF 13pt (layout-type), so the numbers carry over 1:1.

**When sources disagree**, this file picks by: **macOS 27 runtime > Design Resources kit > current HIG > HIG archive > community**, and says so. §0 lists every conflict.

Contents: 0 Where the sources disagree · 1 Principles · 2 The spacing ladder · 3 Alert · 4 Sheet and dialog · 5 Forms · 6 Settings window · 7 Popover · 8 Panel · 9 Menu · 10 Lists and rows · 11 Window chrome · 12 Controls · 13 iOS and iPadOS · 14 Growth at a glance · Gaps · Sources

## 0. Where the sources disagree

| Quantity | Runtime 27.2.1 | Kit 27 | HIG / archive | Community | Pick |
|---|---|---|---|---|---|
| Alert width | 260; accessory + 32 when wider than 228 [Runtime] | 260 [Kit mac › Alerts] | not stated [HIG archive A04 p.212] | — | 260 |
| Alert wide layout | none in this sweep [Runtime]; but 520 wide with the icon left for a long message + Save / Cancel / Don't Save (practices §17, same build) | none | icon left of text, 24 sides [HIG archive A04 p.212] | old layout returns for some text/button combinations [Community c-macscripter] | 260 by default; the 520 layout is a legacy path, not a target |
| Alert icon | 64, always above the text, hidden in sheet alerts [Runtime] | no icon [Kit mac › Alerts] | 64 at left [HIG archive A04 p.212] | can't be hidden on 26 [Community c-macscripter] | above the text, none in sheet alerts |
| Alert text alignment | centered only when message and informative are one line each with no extras; otherwise left [Runtime] | left [Kit mac › Alerts] | "bolder and left-aligned" (practices §1, WWDC25 356 @2:39) | natural on 26 [Community c-macscripter] | runtime: center only the compact case |
| Alert text → buttons | 16 [Runtime] | 14 [Kit mac › Alerts/Light/Side by Side] | 10 [HIG archive A04 p.212] | — | 16 |
| Alert informative size | 13 regular [Runtime] | Regular 13/16 [Kit mac] | 11 small [HIG archive A11W] | — | 13 |
| Informative text required | — | — | optional "only if it adds value" (practices §10) vs "do not leave out" [HIG archive A11W] | — | optional |
| Gap between push buttons | 8 (alert row, sheet bar) [Runtime] | 8 [Kit mac › Dialogs › Buttons] | ≥12 [HIG archive A11C] | — | 8 |
| Label → control (form) | 8 (`.columns`) [Runtime]; system spacing 6 (practices §17) | 8 [Kit mac › Dialogs › Form row] | 8 regular [HIG archive A11C] | 6 [Community c-guzman] | 8 |
| Stacked form rows (24 pt controls) | 8 gap, 32 pitch [Runtime] | 12 gap, 36 pitch [Kit mac › Save Dialog › Stack] | text fields ≥10 [HIG archive A11C] | — | 8 |
| Dialog / sheet margin | 20 (grouped-form sheet bar, form inset) and 16 (bare SwiftUI `.padding()`) [Runtime] | 20 [Kit mac › Save Dialog] | 20 sides and bottom, 14 top [HIG archive A04 p.207] | 12 above the button row [Community c-guzman] | 20 on every side |
| Sheet / dialog radius | sheet 16 [Runtime] | window-modal dialog 26 [Kit mac › Dialogs] | — | — | 16 for a sheet; 26 belongs to alerts and free-standing dialog windows |
| Dialog button widths | equalized (one sample, [INFERENCE]); no minimum ("OK" 43) [Runtime] | all three 76 [Kit mac › Save Dialog › Buttons] | similar controls one width [HIG archive A08L] | OK = Cancel width [Community c-guzman] | the trailing pair shares one width |
| Push-button side padding | half the height: 8 / 10 / 12 / 14 / 18 [Runtime] | 7 / 10 / 16 / 16 / 16 [Kit mac › Buttons] | — | — | runtime |
| Push-button label weight | `systemFont` regular 13 [Runtime] | Medium 13 [Kit mac › Buttons] | — | — | regular is the API value; the kit draws Medium |
| Text field heights | 19 / 22 / 24 / 24 / 24 [Runtime] | 16 / 20 / 24 / 28 / 36 [Kit mac › Text Fields] | 22 / 19 / 15 then [HIG archive A11C] | — | runtime |
| Grouped row height | ≈37 (36 + 1 separator) for 16 pt content [Runtime] | 40 for 16 pt content, 48 for 24 pt controls [Kit mac › Forms] | — | 36.5 [Community c-droppy] | 37; 48 for a bordered 24 pt control (no runtime sample) |
| Grouped card radius | 12 continuous [Runtime] | 12 [Kit mac › Forms] | — | 11 circular [Community c-droppy] | 12 |
| Grouped row dividers | between rows only [Runtime] | bottom border on every row, the last included [Kit mac › Forms] | — | — | between rows |
| Grouped section gap | 30 from a footer or card to the next header [Runtime] | — | — | — | 30 (layout-type §6 said ~9: superseded) |
| Popover arrow | 27.5 × 13 (`anchorSize`) [Runtime] | 46 × 10.5 [Kit mac › Popovers] | — | — | runtime, tentative |
| Popover radius | 20, tentative (SDF element mid-transform) [Runtime] | 20 [Kit mac › Popovers] | — | — | 20 |
| Window radius | 16 for every titled style, utility panels included [Runtime] | 16; utility panel 15; Forms example window 26 [Kit mac › Windows, › Forms] | — | per-style 26/20/16/15 on 26.x (apple-evidence §2.2) | 16 |
| Expanded toolbar | 68 = 32 + 36 [Runtime] | 77 = 33 + 44 [Kit mac › Windows] | — | — | 68 |
| Titled bar, no toolbar | 32 [Runtime] | 33 [Kit mac › Windows] | — | — | 32 |
| iOS alert | — | 300 wide, radius 34, text 22 in [Kit iOS › Alerts] | — | 320 wide, text 30 in, iOS 26 (practices §16) | kit |
| iOS sheet grabber | — | 60 × 4 at y 5 [Kit iOS › Toolbars › Top - Sheet] | — | 60 × 4 [Community], 36 × 5 [Community] (practices §16) | 60 × 4 |
| iOS medium-detent sheet radius | — | 34, inset 8 [Kit iOS › Sheets] | nests in the display's curve [WWDC25 323 @6:12] | display radii 47–62 (practices §16) | kit draws 34; the WWDC statement asks for concentric |

---

## 1. Principles

### 1.1 Center equalization
- **Balance the visual weight left and right in a window or pane; that is not centering the text.** "Center equalization simply means that the visual weight is balanced on the right and left side of the content area. It does not mean center justification." [HIG archive A08L "A Simple Preferences Window"] · [HIG archive A04 p.204]
- **The right column may hold more; the left column's labels balance it.** [HIG archive A08L]
- **Center a tab view in its window, and balance controls inside each group box** so the farthest control on each side sits the same distance from the box edge. [HIG archive A08L "A Tabbed Window"]
- **Equalize what you can't center: a column of labels and a column of controls is one block, centered as a block.** SwiftUI's `.columns` form lays labels out "trailing aligned … next to a leading aligned column of values" [Apple doc FormStyle.columns]; the critique of the grouped form proposes the same centering for wide windows [Community c-tsai].
- **Center mathematically when it makes sense; offset subtly when it doesn't.** (practices §1, WWDC25 356)

### 1.2 Alignment edges
A composed surface has few edges, and every element sits on one of them.
- **Right-align stacked labels, left-align the controls 8 after them.** [HIG archive A08L] · [Runtime] (`.columns`, label → control 8) · [Kit mac › Dialogs › Save Dialog › Stack] (92 pt right-aligned labels, 8, controls)
- **The kit's Save dialog shares one x for its title and its controls:** the 92 pt icon column equals the 92 pt label column, so the header text and every control start at x 100. [Kit mac › Dialogs › Save Dialog - Collapsed] (derived from two layer paths)
- **NSAlert lines everything up on two edges:** text at 22 from each side, buttons, accessory and suppression checkbox at 16. The checkbox's alignment rect lines up with the text column (x 22). [Runtime]
- **A list in a dialog:** left-align the list with the text above it; left-align the leftmost button with the list; right-align the rightmost button with the list. With an icon, only Help sits under the icon. [HIG archive A11L "A Dialog with a List View"]
- **Baseline-align a label with its control,** and an introductory label with its first checkbox or radio. [HIG archive A11C]
- **Give similar controls one width, even across groups;** a stack of pop-ups takes the widest item's width. [HIG archive A08L] · [HIG archive A11C]
- **Indent a dependent control under its parent's text, not its box.** [HIG archive A08L] · [Community c-guzman]
- **In the grouped form, labels are leading and controls trailing on the same row,** and toggles become trailing mini switches "for consistent layout and alignment". [Apple doc FormStyle.grouped] · [WWDC22 10052 @13:36–15:01]

### 1.3 Grouping by distance
- **Space grows with the strength of the break:** 8 inside a group, 12 at a separator, about 24–28 between groups separated by white space alone, 20 at the window edge. [HIG archive A04 p.206–223]
- **The current runtime keeps the same shape at the section level:** grouped-form header → card 10, card → footer 10, footer → next header 30. [Runtime]
- **The button row stands apart from the content:** at least 16 above it (18 in the 2004 example) against 8 between controls [HIG archive A04 p.206]; 16 in NSAlert and 20 in the kit's Save dialog [Runtime] · [Kit mac › Save Dialog].
- **White space, separators and boxes are all valid groupers; boxes cost the most room. Don't nest boxes.** [HIG archive A08L "Grouping Controls"] · [HIG archive A11C "Group Boxes"] (practices §11 Boxes)
- **Hierarchy comes from layout and grouping, not decoration.** (practices §0, WWDC25 356 @8:38) · "elements for decoration or without concrete purpose" made features harder to find [WWDC25 359 @9:40].

### 1.4 Consistency over exact values
- **"People tend to ignore symmetry and balance, but notice inconsistency."** Margins of 18 instead of 20 go unnoticed; a left margin wider than the right does not. An inconsistency reads as meaningful. [HIG archive A08L intro]
- **Keep equal what should be equal:** space above and below a separator, the side and bottom margins, the gap between like controls. [HIG archive A08L Figure 16-4]
- **Apple's numbers are not a grid.** The "8 px grid" sentence in the 2019 iOS HIG is about raster artwork [HIG archive A19I]; the archive uses 2, 6, 10, 14 and 18, and current values include 13, 22, 36.5 and 34.33 [Runtime] · (practices §16).
- **One modal family shares its numbers.** Every NSAlert, sheet alert and `confirmationDialog` uses the same 20 / 22 / 16 / 10 / 16 chain [Runtime]; every grouped form uses 20 / 10 / 37 / 30, in a sheet, a settings tab or a split view [Runtime].

### 1.5 Reading order
- **Top to bottom, leading to trailing; the most important first.** (practices §3)
- **The button row is read last and answers the content:** the action button at the bottom-right confirms the message, Cancel to its left, a third dismissal button left of Cancel, buttons that change the dialog itself at the bottom-left. [HIG archive A04 p.140] · [HIG archive A15D "Dismissing Dialogs"] · [Apple doc ToolbarItemPlacement.confirmationAction, .cancellationAction, .destructiveAction]
- **Stacked buttons read top-down from the preferred action; Cancel is always last.** [Runtime] · [Kit mac › Alerts/Light/Stacked]
- **Each screen answers: where am I, what can I do, where can I go.** Name the screen at the top, not the brand. [WWDC25 359 @1:52–2:54]
- **Put the first field's insertion point in place and pre-fill defaults,** so people verify instead of type. [HIG archive A11W "Dialog Appearance and Behavior"]

### 1.6 Sizes commit
- **Regular controls by default; small and mini only where space is at a premium, never mixed in one pane.** [HIG archive A08L] · [HIG archive A04 p.214]
- **Inspectors and popovers may keep the compact (pre-Tahoe) metrics.** [WWDC25 310 @12:26–13:07] · [WWDC25 323 @15:01]
- **Each modal kind has one button size:** alerts large (28 pt capsules), sheets and dialogs regular (24 pt rounded rects). [Runtime] · [Kit mac › Alerts, › Dialogs]
- **X-Large only for the one action the app exists for.** [WWDC25 310 @11:44]

## 2. The spacing ladder

What each step is used for **now** (runtime and kit first), with the archive where it adds a use.

| pt | Current use | Source | Archive use |
|---|---|---|---|
| 2 | title → subtitle in a grouped row; radio items in a row block | [Kit mac › Forms › Row › Leading] | stepper → field; separator label inset [HIG archive A11C] |
| 4 | stacked radio/checkbox block padding; pop-up internal gap | [Kit mac › Forms › Radio button group], [Kit mac › Pop-up Buttons] | heading → controls in a compact pane [HIG archive A04 p.223] |
| 5 | checkbox box → its text (SwiftUI) | [Runtime] | mini label → control [HIG archive A11C] |
| 6 | stacked alert buttons; dialog title → message; checkbox/radio image → title (AppKit regular) | [Runtime], [Kit mac › Save Dialog › Center] | radio buttons stacked [HIG archive A11C] |
| **8** | between buttons in a row (alert, sheet, dialog); label → control; between toolbar items; trailing toolbar item to the window edge | [Runtime], [Kit mac › Dialogs › Buttons], [Kit mac › Windows] | between stacked controls; label colon → control [HIG archive A08L] |
| **10** | message → informative text in alerts; grouped-card content inset; header → card; card → footer; inset list top | [Runtime] | text fields and pop-ups stacked [HIG archive A11C] |
| 12 | help button from the alert's top and right; kit Save-dialog row gap | [Runtime], [Kit mac › Save Dialog › Stack] | around separators; between push buttons [HIG archive A04 p.207] |
| 13 | popover content band; sidebar list top inset and section gap | [Runtime] | — |
| 14 | kit alert text block → buttons | [Kit mac › Alerts] | title bar → first control [HIG archive A04 p.206] |
| **16** | alert icon → message; every alert block (accessory, checkbox, buttons) after the text; alert buttons from the sides and bottom; SwiftUI default `.padding()`; inset-list text inset | [Runtime] | group-box padding; alert icon → text; last group → buttons [HIG archive A04 p.206–212] |
| **20** | sheet, dialog and form margins; alert top; dialog section gap; grouped page inset; inset-list section gap; sheet button bar right and bottom | [Runtime], [Kit mac › Save Dialog] | window sides and bottom [HIG archive A04 p.206] |
| 22 | alert text inset (16 + 6 on macOS, 14 + 8 on iOS) | [Runtime], [Kit mac › Alerts], [Kit iOS › Alerts] | — |
| 24 | — | — | dangerous button from safe buttons; groups of buttons; alert sides [HIG archive A04 p.140, p.212–213] |
| **30** | grouped-form section end (footer or card) → next header | [Runtime] | 28 between white-space groups [HIG archive A04 p.223] |

Read across it:
- **Three steps do most of the work: 8 inside, 16–20 around, 30 between sections.** [Runtime]
- **Smaller controls take smaller steps:** regular 12/8, small 10/6, mini 8/5. [HIG archive A11C]
- **Spacing is per pair in SwiftUI,** the larger of the two neighbors' preferences, and larger on the Mac than on iOS. [WWDC22 10056 @14:30–15:35] · [WWDC20 10056 @3:44]

## 3. Alert (macOS)

`NSAlert`, SwiftUI `.alert` and the macOS `confirmationDialog` are one surface: an `_NSAlertPanel` with `NSGlassContentFrameView`. A three-action `confirmationDialog` on macOS is an alert, not an action sheet. [Runtime]

**Parts, top to bottom:** app icon (window-modal only) · message (title) · informative text · accessory view · suppression checkbox · buttons. The help button sits outside the flow, in the top-right corner. There is no title bar and no close button. [Runtime] · [HIG archive A15Afig] ("No title")

| Part | Value | Source |
|---|---|---|
| Width | **260**; accessory width + 32 when the accessory is wider than 228 | [Runtime] · [Kit mac › Alerts/Light/Side by Side] |
| Corner radius | **26** | [Runtime] `_cornerRadius` · [Kit mac › Alerts/·/Light/Background] |
| Top margin | 20, to the icon or (sheet alert) to the message | [Runtime] · [Kit mac] pad t 20 |
| Icon | 64 × 64 app icon, centered (x 98) or at x 20, always above the text; 16 below it; hidden in sheet alerts | [Runtime] |
| Text column | 22 from each edge, wraps at 216 | [Runtime] · [Kit mac › Title and Description] (16 pad + 6) |
| Message | 13 bold, 16 line | [Runtime] · [Kit mac] Bold 13/16 |
| Message → informative | **10** | [Runtime] · [Kit mac] |
| Informative | 13 regular, 16 line, `controlTextColor` | [Runtime] · [Kit mac] Regular 13/16 |
| Each later block (accessory, checkbox, buttons) | preceded by **16** | [Runtime] (kit: 14 text → buttons) |
| Accessory (AppKit) | its own width, centered; at 16 from the sides once ≥ 228 | [Runtime] |
| Accessory (SwiftUI `TextField`) | 28 from each side, 24 tall | [Runtime] |
| Suppression checkbox | x 22 (the text column), 16 tall, 13 regular | [Runtime] |
| Help button | 28 circle, 12 from the top and right edges | [Runtime] |
| Buttons | large push, **28** tall capsules (radius 14); stack 228 wide at **16** from the sides; **16** to the bottom | [Runtime] · [Kit mac › Buttons] |
| Button fills | Cancel black 7%; preferred accent rgb(0,135,255); destructive: red label rgb(244,46,49) on a red layer at 23% | [Kit mac › Alerts/·/Light/Buttons] |
| Button labels | 13; Medium in the kit | [Runtime] · [Kit mac] |
| Shell | glass; drop shadow 0/18/46 black 25% light, 0/18/48 45% dark; window-modal overlay rgb(170) 60% light, rgb(22) 62% dark | [Kit mac › Alerts] |
| Height | 176 message only; 202 with one informative line and two buttons; +16 per text line; +34 per stacked button | [Runtime] |

**Button row.**
- **Row:** exactly two buttons, both intrinsic widths ≤ 110 ((228 − 8) / 2): two 110-wide buttons, gap **8**, Cancel leading, the preferred action trailing. 109 stays in the row; 114 stacks. [Runtime] · [Kit mac › Alerts/Light/Side by Side › Buttons]
- **Stack:** otherwise, and always for three or more: every button 228 wide, gap **6**, the preferred action on top and **Cancel last**, whatever order the code added them. [Runtime] · [Kit mac › Alerts/Light/Stacked] (Preferred, Destructive, Cancel)
- **Keys:** the first button gets Return unless it `hasDestructiveAction`, which gets no key at all; "Cancel" gets Esc; "Don't Save" gets "d". [Runtime] · practices §17 (⌘D)
- **Up to three buttons.** (practices §10) Four to six still stack at +34 each. [Runtime]
- **Archive:** the action button bottom-right and usually default; when the safe default is Cancel, Cancel must not sit in the action position. [HIG archive A04 p.212] · [HIG archive A08L]

**Alignment.**
- **Centered only in the compact case:** one line of message, at most one line of informative text, and no accessory, checkbox or help. Then the icon is centered and the paragraph style is center. Anything more moves the icon to x 20 and the text to natural (left) alignment. [Runtime]
- **The kit draws every alert left-aligned and without an icon.** [Kit mac › Alerts]

**Sheet alerts** (SwiftUI `.alert` and `confirmationDialog` attached to a window): the same chain without the icon. `_NSAlertImageView` exists but is hidden, so the message starts 20 from the top: 260 × 122 for message + informative + a two-button row. [Runtime]

**How it grows.**
- **Long text:** +16 per line, and the layout turns left-aligned with the icon at x 20; the width stays 260. [Runtime] Keep the message to two lines. (practices §10)
- **Long button titles:** a title over 110 pt stacks both buttons at full width. [Runtime]
- **Many buttons:** three or more stack. [Runtime]
- **Wide content:** only an accessory wider than 228 widens the alert. [Runtime]
- **Legacy layout:** some long-message, three-button cases still produce a 520-wide alert with the icon at x 20, text 408 wide at x 92, right-aligned buttons (≈91 minimum, gap 8, 16 in) and Don't Save at the leading side. (practices §17) · [Community c-macscripter]

**Archived Aqua alert (history):** icon 64 at 24 from the left, text 16 right of it, message top 15 below the title area, informative 8 below, buttons 10 below that, 20 from the bottom and 24 from the right, 12 apart; informative text 11 pt. [HIG archive A04 p.212]

## 4. Sheet and dialog (macOS)

A sheet is a modal card attached to its parent window, with no title of its own [HIG archive A11W "Sheets"]; macOS 26 draws it as a rounded card over the dimmed parent (practices §10). "Lay out sheets as you would any other dialog." [HIG archive A11W]

**Parts, top to bottom:** optional title and message (headline + body text, in the content, not in a bar) · content groups · button row. No close button: Cancel and Esc dismiss. [Runtime] · [Kit mac › Dialogs] · [HIG archive A11W]

### 4.1 Specs

| Part | SwiftUI sheet, plain content [Runtime] | SwiftUI sheet, grouped form + toolbar actions [Runtime] | Save dialog [Kit mac › Dialogs/Save Dialog Light › Save Dialog - Collapsed] | Aqua dialog [HIG archive A04 p.206–207] |
|---|---|---|---|---|
| Width | hugs fixed content (200…640 seen); 470 for flexible content | 470 | 390 | — |
| Radius | 16 | 16 | 26 | — |
| Margins | 16 (`.padding()`) | form 20; button bar 20 right and bottom | 20 all sides | 20 sides and bottom; 14 top |
| Title | headline, 13 bold | — (form headers) | Bold 14, left | none (sheets) |
| Title → message | stack spacing as declared | — | 6 | — |
| Message | body 13 | — | Medium 11/14, tracking −0.15 | — |
| Section gap | as declared | 30 between form sections | 20 (header → form → buttons) | 12 around separators; ≥16 before the buttons (18 used) |
| Form rows | — | grouped rows, §5.2 | label 92 right-aligned, 8, control 230 × 24; rows 12 apart | 8 between controls; label → control 8 |
| Button-row divider | none | 1 pt, black 10% light / white 10% dark, full width | none | none |
| Buttons | regular 24, radius 6; 16 right and bottom | regular 24, radius 6; 20 right and bottom; tops 21 below the divider; bar 65 | regular 24, radius 6 | regular; ≥12 apart |
| Button gap | 8 | 8 | 8 | ≥12 |
| Button widths | content ("OK" 43) | 66 / 66, equalized [INFERENCE] | all 76 | consistent widths |
| Shell | — | — | white; shadow 0/36/100 black 40% + 0/0/1 black 80% hairline; dark: rgb(29) + 1 px inside white 20% | — |

The kit's Save dialog is a window-modal panel centered on the screen, not a sheet; the kit has no sheet artboard. [Kit mac › Dialogs] Its header row is a 92 × 69 icon column, 8, then a 230-wide text column, so the title starts at x 100, the same x as the form's controls. [Kit mac › Save Dialog - Collapsed › Center]

### 4.1b Vertical chains, top to bottom (pt)

| Surface | Chain | Source |
|---|---|---|
| Alert, window-modal, compact | 20 · icon 64 · 16 · message 16 · 10 · informative 16 · 16 · buttons 28 · 16 | [Runtime] |
| Alert, sheet | 20 · message 16 · 10 · informative 16 · 16 · buttons 28 · 16 | [Runtime] |
| Alert, sheet, with a text field | 20 · message · 10 · informative · 16 · field 24 · 16 · buttons 28 · 16 | [Runtime] |
| Alert, with suppression checkbox | … informative · 16 · checkbox 16 · 16 · buttons · 16 | [Runtime] |
| Kit alert | 20 · title 16 · 10 · message · 14 · buttons 28 · 16 | [Kit mac › Alerts] |
| Plain SwiftUI sheet | 16 · headline 16 · 12 (declared) · body · 12 · buttons 24 · 16 | [Runtime] |
| Grouped-form sheet | 20 · header 16 · 10 · card · 10 · footer · 30 · header · 10 · card · 20 · divider 1 · 20 · buttons 24 · 20 | [Runtime] |
| Kit Save dialog | 20 · header row (title Bold 14 · 6 · message) · 20 · form rows 24, 12 apart · 20 · buttons 24 · 20 | [Kit mac › Save Dialog - Collapsed] |
| Aqua dialog | 14 · controls 8 apart, 12 around separators · 18 · buttons · 20 | [HIG archive A04 p.206–207] |

Two things the chains share: **the space under the last button equals the space to the side of it** (16 in alerts, 20 in sheets and dialogs), and **the gap before the buttons is the largest gap inside the surface** (16 against 10 in alerts, 20 against 8–12 in dialogs). [Runtime] · [Kit mac]

### 4.2 Button row
- **Bottom-trailing, in reading order:** Cancel, then the confirmation action trailing-most and accent-filled. [Apple doc ToolbarItemPlacement.confirmationAction, .cancellationAction] · [Runtime] · [Kit mac › Save Dialog › Buttons]
- **A destructive action sits at the leading edge** "with a special appearance to caution against accidental use". [Apple doc ToolbarItemPlacement.destructiveAction] · [Kit mac › Save Dialog › Buttons] (Delete, Over-glass Bordered Destructive, leading)
- **The archive's version:** a third dismissal button that can lose data ("Don't Save") sits ≥ 24 from the safe pair; buttons that change the dialog itself (Reset, Show Details, a PDF menu) sit bottom-left, aligned with the dialog text or 12 right of Help; groups of buttons ≥ 24 apart. [HIG archive A04 p.140, p.213] · [HIG archive A15D] · [HIG archive A15Dfig]
- **Help:** bottom-left in the archive [HIG archive A04 p.207]; "lower corner, opposite to the dismissal buttons" now (practices §9).
- **Default button:** usually the rightmost, or Cancel; none when the likely action is dangerous or Return is needed inside the dialog's fields. Esc and ⌘. cancel. [HIG archive A11W] · [HIG archive A15D]
- **Concentric with the sheet's corners** when a button sits in the corner: "share the same corner center". [WWDC25 323 @17:09–17:33]
- **A divider appears only over content that scrolls:** the grouped-form sheet (a scroll view) has a 1 pt divider above its 65 pt bar; the plain sheet and the kit dialog have none. [Runtime] · [Kit mac › Save Dialog]
- **No keyboard shortcuts on dialog buttons beyond Return and Esc,** unless a button is used very often. [HIG archive A11W "Dismissing Dialogs"]

### 4.3 How it grows
- **Size:** a sheet hugs fixed content and defaults to 470 for flexible content; there is no minimum width. [Runtime] Present at a reasonable default and resize only when the content benefits. (practices §10)
- **More detail:** a disclosure triangle or button expands the dialog; don't show everything all the time. [HIG archive A11W "Expanding Dialogs"] · [HIG archive A15D]
- **Resizable dialogs:** columns grow and new ones appear; everything else keeps its size and stays anchored left, center or right. [HIG archive A04 p.139]
- **Long flows become windows,** not taller sheets. (practices §10)
- **Narrow widths:** an equal-width button row that no longer fits becomes an equal-width vertical stack (`ViewThatFits`). [WWDC22 10056 @20:18–21:24] Make the row as wide as the widest button's ideal width, not the container's. [WWDC22 10056 @9:33–10:37]
- **Wider than the parent:** the parent window moves away from the screen edge and moves back on dismissal. [HIG archive A11W "Sheet Behavior"]

### 4.4 Placement
- **A sheet attaches to its parent window** and blocks only that window. (practices §10) The probe could not read on-screen positions (its guards moved windows off-screen).
- **A new non-document window is "visually centered":** the gap below it to the Dock about twice the gap above it to the menu bar. [HIG archive A13W "Positioning Windows"]
- **A SwiftUI window with no position appears centered.** [WWDC24 10148 @6:51]

## 5. Forms

### 5.1 Columns (the Aqua form, SwiftUI `.columns`)
"A non-scrolling form style with a trailing aligned column of labels next to a leading aligned column of values." [Apple doc FormStyle.columns]

| Part | Value | Source |
|---|---|---|
| Label column | as wide as the longest label; labels trailing-aligned | [Runtime] · [HIG archive A08L] |
| Label → control | **8** | [Runtime] · [Kit mac › Save Dialog › Form row] · [HIG archive A11C] |
| Controls | fill to the trailing padding; 24 tall text fields (bezel radius 6) | [Runtime] |
| Row pitch | 32 (24 + 8) for text fields and pop-ups; 22.5 for radios | [Runtime] |
| Checkbox | box 16, text 5 after it | [Runtime] |
| Radio group | vertical; the label aligns with the first radio | [Runtime] · [HIG archive A11C] |
| Headers, footers | on the control column, 13 regular; no card, no separators | [Runtime] |
| Section spacing | none in the one sample (footer → next header 0) | [Runtime] |
| Save-dialog variant | label column 92 = icon column, so the title text shares the control column | [Kit mac › Save Dialog] |

Rules from the archive: right-align the colons; baseline-align each label with its control; keep similar controls one width; indent a dependent control under its parent's label; center-equalize the pair of columns. [HIG archive A08L] · [HIG archive A11C] First-baseline-align every element of a row, and give taller controls extra room when stacked among checkboxes. [Community c-guzman]

### 5.2 Grouped (System Settings, SwiftUI `.grouped`)
"Rows in a grouped rows form have leading aligned labels and trailing aligned controls within visually grouped sections." [Apple doc FormStyle.grouped] Designed for control-heavy settings; its controls are lighter and show their backing on rollover. [WWDC22 10052 @13:36–15:01]

| Part | Value | Source |
|---|---|---|
| Page inset | **20** from the window, sheet or split-view detail edge, and 20 below a toolbar | [Runtime] · [Kit mac › Forms] pad 20 |
| Section header | 13 semibold [INFERENCE: bold within 1.2 pt], 20 from the top, **10** above its card | [Runtime] |
| Card | radius **12** continuous; fill black 3% light, white 5% dark; no border | [Runtime] · [Kit mac › Forms › Form] |
| Content inset in the card | **10** both sides | [Runtime] · [Kit mac] pad l/r 10 |
| Row, one line | ≈ **37**: 10 + 16 + 10 + a 1 pt separator | [Runtime] |
| Row, kit | 40 for 16 pt content; 48 for 24 pt controls; 56 for a 32 pt icon or title + subtitle | [Kit mac › Forms › Row] |
| Separators | 1 pt, black 5%, inset 10 at both ends, between rows | [Runtime] |
| Subtitle in a row | Medium 11/14, 2 below the title | [Kit mac › Forms › Row › Leading › Text] |
| Footer | 11 regular, **10** below the card | [Runtime] |
| Section end → next header | **30** | [Runtime] |
| Trailing controls | mini switch 36 × 16; borderless text fields, value right-aligned; pop-up as value + 20 pt chevron button; radios horizontal, 16 apart; slider on the right half | [Runtime] |
| Trailing controls, kit | Regular 24: push button, pop-up 120, combo 120, text field 120, stepper 84; mini switch 36 × 16 | [Kit mac › Forms › Row › Trailing] |
| Leading icons | 24 icon + 8; 32 icon + 8; 20 pt symbol + 10 | [Kit mac › Forms › Window 2] |

**Critique:** at wide widths the grouped form leaves "too much space between the title and value" and reads "like a block of text"; the style is opt-in. [Community c-tsai]

### 5.3 How forms grow
- **Long labels:** the columns form widens its label column to the longest label [Runtime]; leave localized headings room and allow a second line as a last resort [Community c-zenn].
- **Long values:** grouped rows let text wrap and rows grow; stack horizontal neighbors vertically at large text sizes. (practices §3)
- **Narrow widths:** iOS and narrow panes stack the label over the control; the grouped form keeps label and control on one row and gives the value the trailing half. [Runtime] (slider on the right half) · (practices §3)
- **More fields:** group into sections before adding scroll; a modal form that needs many sections becomes a window. (practices §10)

## 6. Settings window

Two styles coexist since Ventura: app settings windows with toolbar panes, and System Settings' sidebar + grouped form. (practices §14) · [HIG archive A04 p.204–207]

| Part | Toolbar panes [Runtime] | TabView [Runtime] | System Settings style [Runtime] | Aqua preferences [HIG archive A04 p.204–211] |
|---|---|---|---|---|
| Top | 88 = 32 title bar + 56 toolbar row | 32 title bar | 52 unified bar; title 15 semibold | title bar + optional toolbar |
| Pane switcher | icon + label platters 48 tall, centered as a group | segmented tabs 24 tall, centered, straddling the content's top edge | sidebar, rows 32, headers 19, cells 16 in | toolbar icons; tabs 12 below the title bar |
| Content | — | grouped form 20 in (+ 3 tab inset) | grouped form 20 from the sidebar and the right edge, 20 below the bar | two center-equalized columns; labels right-aligned with colons; controls 8 after |
| Title | centered, 13 headline | — | the current pane | the current pane |
| Window | not resizable; radius 16 | — | radius 16 | not resizable; no minimize or zoom |

Other rules:
- **The window takes the current pane's size** and resizes on switch, animated. (practices §14) · [Community c-zenn]
- **The settings toolbar is never customizable.** [HIG archive A11W "Preferences Windows"]
- **Every pane item has an icon and a label;** "General" first, "Advanced" last. [Community c-zenn]
- **Description text under its item: 11 pt secondary, aligned with the control's title.** [Community c-zenn] · [Community c-guzman]
- **Use checkboxes and radios in app settings, switches in the grouped form.** [Community c-zenn] · [WWDC22 10052 @14:30] (practices §12 Toggles)
- **Help:** bottom-left in the archive, bottom-right per the community, either corner per the HIG. (practices §9) · [Community c-zenn]

**How it grows:** more panes → toolbar panes truncate into a text menu, so labels are required [Community c-zenn]; a long pane scrolls in the grouped style [Runtime] (`HostingScrollView`); a tab view with too many tabs becomes a pop-up over the box [HIG archive A04 p.225].

## 7. Popover

| Part | Value | Source |
|---|---|---|
| Content inset | the content sits **13** inside the popover window on all four sides; the 13-tall arrow is drawn in that band | [Runtime] |
| SwiftUI default padding | 16 inside the content | [Runtime] |
| Arrow | 27.5 × 13 (`anchorSize`); the kit draws 46 × 10.5 centered, or a 39 × 30.5 shape merged into the corner 11 from the edge | [Runtime] · [Kit mac › Popovers/Light/North-Center, North-Leading] |
| Radius | 20 | [Kit mac › Popovers › Body] · [Runtime] (tentative) |
| Material | the alert's glass; vibrant appearance | [Kit mac › Popovers] · [Runtime] |
| Defaults | appearance inherited, animates, `.applicationDefined`, `contentSize` 0 × 0 | (practices §17) |
| Text | 13, [INFERENCE] medium or vibrant-rendered | [Runtime] |

- **Just big enough for its content while still pointing at its source.** [HIG archive A13W "Popovers"]
- **No close button;** it closes when no longer needed, and saves its edits either way. [HIG archive A13W]
- **Never nest popovers.** [HIG archive A13W]
- **Dense popovers may keep the compact control metrics.** [WWDC25 310 @12:47]
- **It may resize while open** (a minimal and an expanded view), animated so it reads as the same popover. [HIG archive A13W]
- **On iPhone, a popover becomes a sheet in compact width.** (practices §10)

**How it grows:** it changes size in place, anchored at its arrow [HIG archive A13W]; past what fits beside its source, the content belongs in a sheet or a panel (practices §10).

## 8. Panel (utility window, HUD, inspector)

| Part | Value | Source |
|---|---|---|
| Utility title bar | 24; traffic lights 10 × 10 at (8, 8), 7 apart; title centered, 11 regular | [Runtime] |
| HUD | 24, close button only | [Runtime] |
| Utility toolbar with tabs (kit) | 56: pad 7/7/5/7, gap 4; Medium 11 title; tab bar 220 × 28 | [Kit mac › Titlebars and Toolbars/Light/Panel/Toolbar with Tabs] |
| Radius | 16 (the kit draws 15) | [Runtime] · [Kit mac › Windows] |
| Small-control margins (2004) | top 8–10, sides 10, bottom 12; groups 12 apart; bold label → first control 8 | [HIG archive A04 p.217] |
| Small-control margins (2008) | sides and bottom 20 (10 with group boxes), top 14 | [HIG archive A08L "Layout Example for Small Controls"] |
| Mini controls | sides 10, bottom 12, groups ≥ 8 (2004); 20 / 12 / 8, top 10 (2008) | [HIG archive A04 p.219] · [HIG archive A08L] |

- **Section a compact panel with bold headings instead of boxes or separators.** [HIG archive A08L]
- **An inspector is edge-to-edge glass beside the content;** the sidebar is a floating pane. [WWDC25 310 @4:23]
- **A panel may be untitled but still needs a drag region; minimize is never offered.** [HIG archive A11W "Panels"]
- **HUD panels: white controls, gray accents, small text, standard Aqua layout.** [HIG archive A11W]

## 9. Menu

| Part | macOS Regular | Source |
|---|---|---|
| Container | radius 12; pad t 6, r 16, b 5, l 16 (the highlight runs 11 past the item, so it stops 5 from the edge) | [Kit mac › Menus/Light/Examples/Regular › Menu] |
| Item | 24 tall (Small 22, Mini 19); Medium 13, tracking −0.2 | [Kit mac › Menus/Light/Regular] · (practices §17) 24 pt rows in 5 pt padding |
| Item layout | symbol 11 at x 0, text at x 19 (31 with a checkmark column); shortcut right-aligned; submenu chevron 8 after the text | [Kit mac] |
| Highlight | radius 8; hover fill rgb(0,105,248); open submenu black 7% | [Kit mac › Items/2 - Hover] |
| Separator | **11** tall: 5, a 1 px line at black 7%, 5 | [Kit mac › Separator] · (practices §17) |
| Section header | 24 tall, Bold 13 | [Kit mac › Header] · (practices §17) |
| Width | about 32 around the title; a checkmark column adds 14; images hidden by default | (practices §17) |
| Material | glass r 20; shadow 0/4/24 black 30% + 0.5 spread black 20% | [Kit mac › Menus/Light/Examples/Regular] |

## 10. Lists and rows

### 10.1 macOS lists and tables

| Style | Top inset | Section header | Row | Between sections | Text x (icon x) | Source |
|---|---|---|---|---|---|---|
| SwiftUI `List` automatic = `.inset` | 10 | 28 | 24 (24.5 with a Label) | 20 | 16 (icon 18.5, text 38) | [Runtime] |
| `.sidebar` | 13 | 19 | 32 | 13 | 16 (icon 22, text 46) | [Runtime] |
| `.plain` | 0 | 28 | 24 | 0 | 8 | [Runtime] |
| `.bordered` | 0 | 28 | 24 | 20 | 7 | [Runtime] |
| NSTableView inset | 10 | group row 28 after a 20 gap | 24 | 20 | 16 | [Runtime] |
| NSTableView sourceList | 10 | 19 after a 13 gap, 11 pt | 24 / 32 / 40 (small / medium / large) | 13 | 16; group cell 8 | [Runtime] |

Inset-list section headers are 11 semibold [Runtime] (M4). Cell font follows rowSizeStyle: 11 / 13 / 15. [Runtime]

**Sidebar, kit:** 256 wide, pad l/r 14; rows 40 / 32 / 24; headers Bold 13 (Large) or Bold 11; icon slot 24 / 20 / 16 + 4; selection black 11%, radius 8, 4 past the row. [Kit mac › Sidebars]

### 10.2 A list inside a dialog
Left-align the list with the text above it and with the leftmost button; right-align the rightmost button with it; 20 side margins. Square add/remove buttons abut the list's bottom edge, or sit 12 below a detached list, never in the window frame and never labeled. [HIG archive A11L] · [HIG archive A11C] · (practices §9)

### 10.3 How lists grow
Lists suit a few items and long text, collections suit many images [WWDC25 359 @10:01–10:44]; let single-line rows grow to several lines (practices §3); truncate paths in the middle and show the full text in an expansion tooltip (practices §12).

## 11. Window chrome

| Style | Top bar | Traffic lights | Title | Toolbar items | Source |
|---|---|---|---|---|---|
| Titled, no toolbar | **32** (kit 33) | 14 at (9, 9), 9 apart | 13 headline, leading at x 82 | — | [Runtime] · [Kit mac › Windows/Light/Default + Title] |
| Unified | **52** | (19, 19) (kit 18, 19) | 15 semibold | 36 platters, 8 from the top; trailing item 8 from the edge | [Runtime] · [Kit mac › Unified Toolbar + Title] |
| Unified compact | **40** | (12, 13) (kit 13, 13) | 15 semibold | 24 tall | [Runtime] · [Kit mac › Unified Compact] |
| Expanded | **68** = 32 + 36 (kit 77 = 33 + 44) | (9, 9) | 13, in the title bar | 28 tall at y 32 | [Runtime] · [Kit mac › Expanded Toolbar] |
| Preference | **88** = 32 + 56 | (9, 9) | centered, 13 | 48 platters + 14 label | [Runtime] |
| Utility panel | **24** | 10 at (8, 8), 7 apart | centered, 11 | — | [Runtime] |

- **Radius 16 for every titled window, toolbar or not,** in both appearances; sheets and open/save panels 16, alerts 26, borderless 0. [Runtime] (apple-evidence §2.2 records 26.x's per-style table)
- **Toolbar item gap:** 8 (unified), 12 (compact); group buttons in one glass capsule. [Kit mac › Windows] · [WWDC25 310 @1:34–2:16]
- **Content under a full-size toolbar** starts 20 below the bar in a grouped form; table content 10. [Runtime]
- **Sidebar with a window:** left pane 256, glass, pad 8 for a floating sidebar. [Kit mac › Windows]
- **Bottom bars (archive):** 32 for regular controls, 22 small; controls 3 below the top, deliberately above center. [HIG archive A08L "Positioning Text and Controls in a Bottom Bar"]

## 12. Controls (macOS)

| Size | Push button height | Radius | Side padding | Text field | Checkbox / radio | Switch | Source |
|---|---|---|---|---|---|---|---|
| mini | 16 | 4 | 8 | 19 (r 4) | 12 | 36 × 16 | [Runtime] |
| small | 20 | 5 | 10 | 22 (r 5) | 14 | 44 × 20 | [Runtime] |
| regular | **24** | **6** | **12** | **24** (r 6) | **16** | 54 × 24 | [Runtime] |
| large | **28** | **14** (capsule) | 14 | 24 (r 7) | 18 | 64 × 28 | [Runtime] |
| extraLarge | **36** | **18** (capsule) | 18 | 24 (r 9) | 18 | 80 × 36 | [Runtime] |

- **Side padding is half the height at every size;** there is no minimum width beyond it ("OK" regular is 43). [Runtime] The kit draws 16 for regular and up. [Kit mac › Buttons]
- **Mini through regular are rounded rectangles; large and up are capsules.** [Runtime] · [WWDC25 356 @4:19]
- **Label font:** 9 / 11 / 13 / 13 / 13 by size [Runtime]; the kit draws Medium [Kit mac › Buttons].
- **Checkbox and radio image → title:** 4 / 4 / 6 / 6 / 6 in AppKit, 5 in SwiftUI. [Runtime]
- **Pop-up:** regular 24 tall, title 12 in, the chevron about 10 from the trailing edge; width = longest item + ≈48. [Runtime]
- **Segmented:** AppKit segments fit their content with the button padding; SwiftUI splits equal widths. [Runtime]
- **Toggles: label → switch 8; label → pop-up 8.** [Runtime]
- **Help button:** a circle at the control's height (24 regular, 28 large). [Runtime]

## 13. iOS and iPadOS

What changes for Aiden's phone shell.

### 13.1 Alert and action sheet
| Part | Alert | Action sheet | Source |
|---|---|---|---|
| Width | 300 (on a 402 screen: 51 each side) | 260 | [Kit iOS › Alerts], [Kit iOS › Action Sheets] |
| Radius / padding | 34 / 14 | 34 / 14 | [Kit iOS] |
| Text block | pad 8 l/r/t, 24 below; title → message 10; so text sits 22 from the edge | as the alert, message 15 | [Kit iOS › Title and Message] |
| Title | Semibold 17/22, **left** | — | [Kit iOS] |
| Message | Regular 17/22, left | Regular 15 | [Kit iOS] |
| Buttons in a row | 132 × 48 capsules, gap 8 | — | [Kit iOS › Buttons] |
| Stacked buttons | 272 × 48, gap 12; Primary, Destructive, Secondary | 232 × 48, gap 10; the destructive action first | [Kit iOS] |
| Primary | accent fill, Semibold 17 | — | [Kit iOS › 1 Primary] |
| Cancel / secondary | gray rgb(118,118,128) 12%, Medium 17; destructive is the gray with a red label | — | [Kit iOS › 2 Secondary, 3 Destructive] |
| Input field | 272 × 52 capsule; the buttons then sit 19 below | — | [Kit iOS › Input Field x 1] |
| Placement | centered horizontally, slightly above center (y 372 of 874) | anchored to its source, rising from the bottom toolbar; not full width | [Kit iOS › Examples] |
| Overlay | rgb(40,40,58) 23% | — | [Kit iOS › Alerts/Light/Overlay] |

The community's iOS 26 measurement (320 wide, text 30 in) is older and ranks below the kit. (practices §16)

### 13.2 Sheets
| Variant | Geometry | Source |
|---|---|---|
| iPhone, medium detent | 386 × 451, inset 8 from the sides and bottom, radius 34 on all corners, glass | [Kit iOS › Sheets/Light/iPhone/Medium Detent] |
| iPhone, large detent | full width, top at y 62, radius 38 on the top corners only, opaque white | [Kit iOS › Sheets/Light/iPhone/Large Detent] · (practices §16) top corners 38 |
| iPad | 936 × 770 on 1210 × 834 (137 / 32 margins), radius 32 | [Kit iOS › Sheets/Light/iPad] |
| Scrim | black 20% (iPhone), 16% (iPad) | [Kit iOS › Sheets/·/Overlay] |
| Header | 70 tall: grabber 60 × 4 (radius 2) at y 5; close button 44 at (16, 16); primary 44 at the right 16; title Semibold 17/22 centered | [Kit iOS › Toolbars/Light/iPhone/Top - Sheet/Title] |
| iPad header | 54 tall, 44 buttons inset 10 | [Kit iOS › Sheets/Light/iPad › Toolbar Top] |

- **Partial-height sheets inset from the screen on glass; "at smaller heights, the bottom edges pull in, nesting in the curved edges of the display". At full height the sheet turns opaque and meets the screen edge.** [WWDC25 323 @6:12–6:35]
- **Sheets, menus, alerts and popovers morph out of the button that presents them.** [WWDC25 323 @6:56–7:41]
- **Cancel and Done sit in the sheet's top bar,** not at the bottom. (practices §10, §16)
- **Give partial sheets a grabber.** (practices §16)

### 13.3 Lists and grouped rows
| Part | Value | Source |
|---|---|---|
| Screen inset | 16 from the sides | [Kit iOS › Examples/Lists/Light/Grouped] · (practices §16) |
| Section card | radius 26, white on rgb(241,241,246) | [Kit iOS › Section] · (practices §16) |
| Row | 52 (68 with a subtitle; 70.67 measured on iOS 26); pad h 16; Regular 17/22 | [Kit iOS › Lists/Light/Rows] · (practices §16) |
| Separator | 1 px black 12%, from the text's leading edge to the trailing edge | [Kit iOS › Rows/Default › Stack] |
| Header | 42 (Semibold 17); prominent 45 (Semibold 20); extra prominent 48 (Bold 22) | [Kit iOS › Lists/Light/Header] |
| Footer | 30: pad t 8, b 6, Regular 13/16 | [Kit iOS › Lists/Light/Footer] |
| Sections | header, card and footer touch; the next section starts 20 below | [Kit iOS › Examples/Lists/Light/Grouped › Section] |
| Text field row | 52, Medium 17, bottom border | [Kit iOS › Text Fields] |
| Button sizes | 28 / 34 / 50 capsules (Small / Medium / Large); 44 pt hit regions | [Kit iOS › Buttons] · (practices §16) |
| Menu | 250 wide, radius 32, pad 10; items 42 (60 with a subtitle); separator 21 | [Kit iOS › Menus/Light/iPhone] |

## 14. Growth at a glance

| Surface | Long text | Many buttons | Narrow width | Source |
|---|---|---|---|---|
| Alert (macOS) | +16 per line; turns left-aligned; width stays 260 | 3+ stack at 228, gap 6, Cancel last; a title over 110 stacks two | does not narrow; an accessory over 228 widens it | [Runtime] |
| Alert (iOS) | text wraps in a 256 column (300 less 22 a side) | stack at 272, gap 12 | fixed 300 | [Kit iOS › Alerts] |
| Sheet / dialog | the sheet grows to fixed content; flexible content stays 470 and scrolls; long flows become windows | Cancel + confirm trailing, destructive leading; a row that no longer fits stacks at equal widths | hugs content, no minimum; the parent moves when the sheet is wider | [Runtime] · [Apple doc ToolbarItemPlacement] · [WWDC22 10056 @20:18] · (practices §10) |
| Columns form | the label column widens to the longest label | — | — (non-scrolling style) | [Runtime] · [Apple doc FormStyle.columns] |
| Grouped form | rows grow; a subtitle adds a 14 pt line 2 below | one push button per row, trailing | values take the trailing half | [Runtime] · [Kit mac › Forms] |
| Settings window | the window takes the pane's size; grouped panes scroll | — | toolbar panes truncate into a text menu | (practices §14) · [Community c-zenn] |
| Popover | resizes in place, anchored at the arrow | — | becomes a sheet in compact width (iOS) | [HIG archive A13W] · (practices §10) |
| Menu | about 32 pt around the longest title | a section header adds 24, a separator 11 | — | (practices §17) |
| List | rows grow to several lines; paths truncate in the middle | — | — | (practices §3, §12) |
| iOS sheet | medium → large detent; opaque at full height | Cancel / Done in the top bar | full width from the large detent | [Kit iOS › Sheets] · [WWDC25 323 @6:12] |

## Gaps

- **Sheet placement and on-screen positions on macOS 27.** The probe's window guards moved every sheet; where a sheet sits over its parent, and whether an alert sheet sits under the toolbar, is not measured.
- **Active-state color.** Every runtime number came from inactive, never-key windows: default-button accent fills, focus rings and key-window colors are unmeasured. Geometry does not depend on them.
- **Final pixels.** Text frames are drawing-layer bounds; SwiftUI weights come from width matching (section headers 13 semibold vs bold, popover and sidebar text 13 medium are inferences).
- **Popover visible inset.** The 13 pt band holds the arrow on one side; whether the glass body fills the band on the other three, and so how far text sits from the visible edge, is unresolved. The 20 pt radius is tentative.
- **Alert row threshold** sits between intrinsic widths 109 and 114; (228 − 8) / 2 = 110 fits but was not pinned. The trigger for the legacy 520-wide alert is unknown.
- **Sheet button equalization** rests on one sample (66 / 66).
- **Grouped rows holding bordered 24 pt controls** have only the kit's 48; no runtime sample.
- **Columns-form section spacing** rests on one sample with a footer and no gap.
- **The kit has no macOS sheet, settings window, table or list artboards;** sheet and settings geometry here is runtime only.
- **NSSavePanel / NSOpenPanel content** is served out of process; only the 16 pt radius and the 32 pt title bar are known.
- **iOS / iPadOS runtime:** nothing was probed on a device or simulator; iOS numbers are the 27 kit and the iOS 26 community measurements in practices §16.
- **Archived 2008–2018 figures** are missing from the Wayback Machine; the dimensioned figures are the 2004 PDF's.
- **Current HIG** publishes no macOS margins, gaps or widths for any of these surfaces.

## Sources

**Runtime.** macOS 27.2.1 (26B131), Swift 6.4.2, in-process on an `.accessory` app that never activated: unshown `NSAlert.layout()`, alpha-0 windows walked for view frames and CALayers, SwiftUI presentations read from `window.sheets`, private zero-argument getters for radii and bar heights, and text weights matched by width. Apple-silicon Mac, 1× and 2× displays.

**Design Resources.** [developer.apple.com/design/resources](https://developer.apple.com/design/resources/): *Apple macOS 27 UI Kit* 27.0.3, [Sketch share](https://sketch.com/s/57153a31-3379-4737-8ac6-dbfd6525f052) (2026-10-28); *Apple iOS 27 UI Kit* 27.1.3, [Sketch share](https://www.sketch.com/s/04c24d8b-38fb-4afb-8836-36617e022f02) (2026-10-26). Layer paths are quoted after `›`.

**Archived HIG** (web.archive.org):

| Key | Document | Snapshot |
|---|---|---|
| A04 | [Apple Human Interface Guidelines PDF, 2004-08-31](http://web.archive.org/web/20040927192332/http://developer.apple.com:80/documentation/userexperience/conceptual/osxhiguidelines/OSXHIGuidelines.pdf): ch. 9 Dialogs, ch. 10 Controls, ch. 11 Layout Examples | 2004-09-27 |
| A08L | [Layout Guidelines, 2008-06-09](http://web.archive.org/web/20090819232707/http://developer.apple.com:80/documentation/UserExperience/Conceptual/AppleHIGuidelines/XHIGLayout/XHIGLayout.html) | 2009-08-19 |
| A11L | [Layout Guidelines, 2011-05-31](http://web.archive.org/web/20110624122557/http://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/AppleHIGuidelines/XHIGLayout/XHIGLayout.html) | 2011-06-24 |
| A11W | [Windows, 2009-08-20](http://web.archive.org/web/20110605140142/http://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/AppleHIGuidelines/XHIGWindows/XHIGWindows.html) | 2011-06-05 |
| A11C | [Controls, 2011-05-31](http://web.archive.org/web/20110629220713/http://developer.apple.com:80/library/mac/documentation/UserExperience/Conceptual/AppleHIGuidelines/XHIGControls/XHIGControls.html) | 2011-06-29 |
| A13W | [OS X HIG Windows, 2013-10-22](http://web.archive.org/web/20140815012123/https://developer.apple.com/library/mac/documentation/userexperience/conceptual/applehiguidelines/Windows/Windows.html) | 2014-08-15 |
| A15D | [OS X HIG Dialogs, 2015-04-08](http://web.archive.org/web/20160320052216/https://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/OSXHIGuidelines/WindowDialogs.html) | 2016-03-20 |
| A15A / A15Afig | [OS X HIG Alerts](http://web.archive.org/web/20160912171545/https://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/OSXHIGuidelines/WindowAlerts.html), [figure](http://web.archive.org/web/20160321233914/https://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/OSXHIGuidelines/Art/alert_example_2x.png) | 2016 |
| A15Dfig | [dialog buttons with help figure](http://web.archive.org/web/20160306160816/https://developer.apple.com/library/mac/documentation/UserExperience/Conceptual/OSXHIGuidelines/Art/dialog_buttons_with_help_2x.png) | 2016-03-06 |
| A19I | [iOS HIG Image Size and Resolution](http://web.archive.org/web/20190413224818/https://developer.apple.com/design/human-interface-guidelines/ios/icons-and-images/image-size-and-resolution/) | 2019-04-13 |

**Apple docs.** [ToolbarItemPlacement.confirmationAction](https://developer.apple.com/documentation/swiftui/toolbaritemplacement/confirmationaction) · [.cancellationAction](https://developer.apple.com/documentation/swiftui/toolbaritemplacement/cancellationaction) · [.destructiveAction](https://developer.apple.com/documentation/swiftui/toolbaritemplacement/destructiveaction) · [FormStyle.grouped](https://developer.apple.com/documentation/swiftui/formstyle/grouped) · [FormStyle.columns](https://developer.apple.com/documentation/swiftui/formstyle/columns) · [HIG](https://developer.apple.com/design/human-interface-guidelines) (fetched 2026-11-29).

**WWDC.** [WWDC25 359 Design foundations from idea to interface](https://developer.apple.com/videos/play/wwdc2025/359/) · [WWDC25 310 Build an AppKit app with the new design](https://developer.apple.com/videos/play/wwdc2025/310/) · [WWDC25 323 Build a SwiftUI app with the new design](https://developer.apple.com/videos/play/wwdc2025/323/) · [WWDC25 356 Get to know the new design system](https://developer.apple.com/videos/play/wwdc2025/356/) · [WWDC22 10052 What's new in SwiftUI](https://developer.apple.com/videos/play/wwdc2022/10052/) · [WWDC22 10056 Compose custom layouts with SwiftUI](https://developer.apple.com/videos/play/wwdc2022/10056/) · [WWDC20 10056 Optimize the interface of your Mac Catalyst app](https://developer.apple.com/videos/play/wwdc2020/10056/) · [WWDC24 10148 Tailor macOS windows with SwiftUI](https://developer.apple.com/videos/play/wwdc2024/10148/)

**Community.** c-droppy: [DroppyKit settings layout metrics](https://getdroppy.app/docs/droppykit/api/droppy-settings-layout-metrics) · c-zenn: [usagimaru, macOS Settings Window Guidelines](https://zenn.dev/usagimaru/articles/b2a328775124ef?locale=en) · c-guzman: [Mario Guzman, Layout Guidelines](https://marioaguzman.github.io/design/layoutguidelines/) · c-tsai: [Michael Tsai, Centering the macOS Ventura Form Layout](https://mjtsai.com/blog/2023/06/01/centering-the-macos-ventura-form-layout/) · c-macscripter: [NSAlert new and old](https://www.macscripter.net/t/nsalert-new-and-old/77183) · c-indiestack: [Hacking NSAlert Button Appearance](https://indiestack.com/2022/02/hacking-nsalert-button-appearance/)
