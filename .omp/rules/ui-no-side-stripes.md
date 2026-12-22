---
description: Ban colored side stripes on rounded boxes, cards, notices, and selected rows
condition:
  - 'inset\s+-?[2-4]px\s+0\s+0'
  - 'border-(left|right):\s*[2-4]px\s+solid'
scope: "tool:edit(*.css), tool:write(*.css), tool:edit(*.tsx), tool:write(*.tsx)"
---

Do not put colored leading or trailing edge bars (`box-shadow: inset 2px 0 0 ...`, `border-left: 2px solid ...`, edge `::before`/`<i>` strips) on any rounded box, card, callout, notification, popover, form field, or selected list row.

## Allowed exceptions ONLY

- Square, full-bleed code/diff/stacktrace/merge gutters (`border-radius: 0`, e.g., `.sf-ln.mk`, `.sf-dg`, `.sf-st-ln`)
- Markdown blockquotes (`blockquote`)
- `transparent` layout placeholders

## What to do instead

- **Error / status tone on rounded rows or fields:** Use a soft semantic wash (`background: var(--bad-tint)` + `color: var(--bad-ink)` or a leading status icon/dot), never a left-edge stripe.
- **Selected rows:** Use a neutral selection plate (`background: var(--row-cur)` / `var(--sel-bg)`), never an accent bar or accent wash.
- Run `bun run lint:stripes` after CSS edits.
