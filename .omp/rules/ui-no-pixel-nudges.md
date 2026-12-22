---
description: Ban pixel-nudge CSS alignment hacks; use optical CSS text-box trimming and baseline alignment
condition:
  - '(margin-top|margin-bottom|vertical-align):\s*-?[12]px\b'
  - 'translateY\(\s*-?[12]px\s*\)'
  - '(^|[\s;{])top:\s*-[12]px\b'
scope: "tool:edit(*.css), tool:write(*.css)"
---

Do not use 1–2px CSS nudges (`top: ±1..2px`, `margin-top: ±1..3px`, `padding-top: 1..2px`, `vertical-align: ±1px`, `translateY(±1..2px)`, or `height == line-height`) to fake optical centering of text, icons, dots, or pills.

## What to do instead

- Put `text-box: trim-both cap alphabetic` on the text's own block/span element (not a flex container directly, not `display: inline`), then center icons/dots with `align-items: center`.
- Use `align-content: center` on fixed-height blocks whose own text must center vertically.
- Group multi-part inline metrics (`81% 7d 1h21m`) in a single `inline-flex` with `align-items: baseline`.
- If a glyph or box still sits 1px off, fix the icon SVG viewBox optical center or the text/layout engine (`lib/ui` / `lib/text`), never patch the stylesheet.
- Genuine geometric offsets (superscripts, corner-pinned status dots, checkbox marks, scrollbar track insets) are unaffected.
