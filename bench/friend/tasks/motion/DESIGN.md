# Deploy progress

One animated screen filling a 1280×800 window: a card that shows a deployment running for two seconds and finishing. The `reference-<ms>ms.png` images show it at those times. This file gives every text, size, color and timing. Sizes are logical pixels; boxes are outer sizes (their borders included). Text is Geist; each text style gives size / line height and weight. Nothing is interactive.

**Time** `t` is in milliseconds from the first frame the window shows. Everything below runs once from `t = 0` without input, except the spinner, which turns until it is replaced.

## Palette

| Name | Hex |
| --- | --- |
| ink | `#171717` |
| ink-2 | `#666666` |
| line | `#EAEAEA` |
| plate | `#EDEDED` |
| ring | `#D4D4D4` |
| blue | `#0070F3` |
| green | `#29A383` |
| white | `#FFFFFF` |

## Layout

The window is white. A card 520×272 is centered in it (x 380–900, y 264–536): white fill, 1px line border, 16px corners, 32px padding. Inside, top to bottom:

- **Header**, 28 tall. On the left the status mark (20×20, described under Motion), then 12px right of it the title (18/28, 600, ink). On the right the counter (14/20, 500, ink-2), right-aligned. All centered vertically.
- 20px below: the **bar**, 6 tall across the card's inner width (456): a plate track with 3px corners, and over it the fill, from the left, with 3px corners.
- 24px below: four **step rows**, each 32 tall: a 16×16 circle, then 12px right of it the step's text (14/20, 400, ink), centered vertically. Texts: `Cloning repository`, `Installing dependencies`, `Building`, `Deploying to edge`.

## Motion

| What | Timing |
| --- | --- |
| Spinner | Until `t = 2000` the status mark is a spinner: a 20×20 ring drawn with a 2px stroke, line colored, except its top quarter (the 90° centered on 12 o'clock), which is ink. It turns clockwise at one full turn per 800 ms, linearly, starting upright at `t = 0`: rotated `360° × t / 800`. |
| Done mark | From `t = 2000` the spinner is gone and the status mark is a solid green 20×20 circle. |
| Title | `Deploying web` until `t = 2000`, then `Deployed web`. |
| Progress | `p = min(t / 2000, 1)`, linear. The fill's width is `p × 456`. The counter reads `p × 100` rounded to the nearest whole number (halves up), followed by `%`: `0%` … `100%`. |
| Fill color | Blue until `t = 2000`, then fades linearly to green over 300 ms (each sRGB channel interpolated), green from `t = 2300`. |
| Row entrance | Row `i` (0 to 3, top to bottom) enters from `t = 150 × i` over 300 ms: its opacity goes from 0 to 1 and it rises from 8px below its place to its place, both eased with `cubic-bezier(0, 0, 0.58, 1)` (CSS `ease-out`). Before its start it is invisible. |
| Row done | Row `i`'s circle is an empty ring (2px stroke, ring colored) until `t = 500 × (i + 1)`, then a solid green circle. |

So at `t = 1100`: all rows are in, the first two circles are green, the bar is 55% filled and reads `55%`, and the spinner has turned 495° (135° past upright).
