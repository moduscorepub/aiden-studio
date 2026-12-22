# Fixtures

- `tsp/*.json`: TSP surface conformance cases (`src/surface/tests.rs`).
- `screen-tss5.bin`, `history-tsh3.bin`: a 40×10 screen and its scrollback
  as the last hand-rolled snapshot formats (`TSS5`, `TSH3`) wrote them,
  read by `src/screen/snapshot_legacy.rs`. The screen has the alternate
  grid active over a cleared main grid, a saved cursor on each, scroll
  region rows 3–8, tab stops at columns 5, 13 and 30, G1 line drawing
  shifted in, pushed kitty keyboard flags, a native prompt bar, an inline
  surface, 400 styled, hyperlinked and marked lines (392 in the scrollback)
  and a finished command with exit status 3.
