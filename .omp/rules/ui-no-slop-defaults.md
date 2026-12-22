---
description: Ban Tailwind slate-blue darks, bg-noise, capsule text buttons, and unwanted reduced-motion/transparency dead branches
condition:
  - '\bbg-noise\b'
  - '#1e293b|#334155|#0f172a'
  - 'prefers-reduced-motion'
  - 'prefers-reduced-transparency'
scope: "tool:edit(*.css), tool:write(*.css), tool:edit(*.tsx), tool:write(*.tsx)"
---

Avoid recurring AI-slop defaults and dead media-query branches:

- **No Tailwind slate/navy darks (`#0f172a`, `#1e293b`, `#334155`):** Default neutral dark surfaces to charcoal/near-black (`#08080a` / `#09090b` / `#141618` / `#070707–#181818`), keeping chrome in the theme's background OKLCH hue with lightness lift only (`chroma <= 0.03`).
- **No `bg-noise` or corner radial blooms:** Paint clean flat/satin surfaces or real `glass()` on floating chrome; never layer noisy grain overlays or opposing corner radial gradients.
- **No `prefers-reduced-motion` / `prefers-reduced-transparency` in Aiden/Aiden native apps:** Aiden, Reel, and aiden-app explicitly dropped Reduce Motion and Reduce Transparency support; draw full blurred glass and motion directly (only Increase Contrast `(prefers-contrast: more)` is routed).
- **No words in bubbles:** Never give text-labeled action buttons or notices `border-radius: 999px` / `rounded-full` — use flat chips (`4px`/`6px`/`8px`, or `0–4px` on sharp web/editorial views).

See `skill://design-rulebook` for the complete cross-stack design rulebook and approved exceptions.
