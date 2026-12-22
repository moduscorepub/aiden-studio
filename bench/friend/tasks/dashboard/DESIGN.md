# Overview dashboard

One static screen filling a 1280×800 window. `reference.png` shows it; this file gives every text, size and color. Sizes are logical pixels; boxes are outer sizes (their 1px borders included). Text is Geist; each text style below gives size / line height and weight. Nothing scrolls, nothing is interactive.

## Palette

| Name | Hex | Used for |
| --- | --- | --- |
| ink | `#171717` | primary text, logo tile, button |
| ink-2 | `#666666` | secondary text |
| ink-3 | `#8F8F8F` | tertiary text, column headers |
| line | `#EAEAEA` | 1px borders and dividers |
| plate | `#EDEDED` | selected nav item, meter tracks |
| wash | `#FAFAFA` | sidebar, table header |
| white | `#FFFFFF` | window and cards |
| blue | `#0070F3` | |
| purple | `#7928CA` | |
| amber | `#F5A623` | |
| green | `#29A383` | |
| red | `#E5484D` | |

## Layout

The window is white. A sidebar takes the left 240px; the main area takes the remaining 1040px.

### Sidebar (x 0–240, full height)

Fill wash, a 1px line on its right edge, 16px padding.

- **Workspace**, at the top, 36 tall: a 28×28 ink tile with 8px corners holding a white `A` (14/20, 600), centered; 10px right of it two lines: `Acme Inc` (14/20, 600, ink) over `Pro plan` (12/16, 400, ink-3). The tile is centered vertically on the two lines.
- **Navigation**, 20px below: six items, each 32 tall with 2px between them, text 10px from the item's left edge, 6px corners: `Overview`, `Deployments`, `Analytics`, `Logs`, `Storage`, `Settings` (14/20). `Overview` is selected: plate fill, ink text, weight 500. The others: ink-2, weight 400, no fill.
- **Projects**, 24px below the last item: the label `Projects` (12/16, 500, ink-3, 10px from the left edge), then 8px below it three rows 32 tall, each with an 8×8 dot 10px from the left edge and its name 10px right of the dot (14/20, ink-2): `web` (blue dot), `api` (purple dot), `docs` (amber dot).
- **Account**, at the bottom: a 1px line across the sidebar's inner width, 16px below it a 36-tall row: a 32×32 circle filled `#EBEBEB` holding `MK` (12/16, 600, ink), then 10px right two lines: `Mira Kowalski` (13/20, 500, ink) over `mira@acme.dev` (12/16, ink-3). The row ends 16px above the window's bottom.

### Main area (x 240–1280)

32px padding on all sides, so content spans x 272–1248 (976 wide) and y 32–768. From top to bottom, 24px apart:

**Header** (56 tall). Left: `Overview` (24/32, 600, ink) over `Production traffic for the last 7 days` (14/20, ink-2), 4px apart. Right, centered vertically on the header, 12px apart:

- a search field 240×36: white fill, 1px line border, 8px corners, the placeholder `Search projects…` (14/20, ink-3) 12px from its left edge;
- a button 36 tall: ink fill, 8px corners, 16px horizontal padding, `New Project` (14/20, 500, white).

**Stats** (138 tall): four cards in a row, each 232×138, 16px apart. Card: white fill, 1px line border, 12px corners, 20px padding. Inside, top to bottom: the label (13/18, ink-2); 8px below, the value (28/36, 600, ink); 12px below, a pill 22 tall with 11px corners, 8px horizontal padding and its text (12/16, 500).

| Label | Value | Pill | Pill colors |
| --- | --- | --- | --- |
| `Requests` | `1.28M` | `+12.4%` | green: fill `#E9F8EE`, text `#1A7F37` |
| `Error rate` | `0.42%` | `-0.08%` | green |
| `P95 latency` | `184 ms` | `+6 ms` | red: fill `#FDECEC`, text `#CD2B31` |
| `Bandwidth` | `3.6 TB` | `+4.1%` | green |

**Bottom row**: two cards filling the rest of the height (494 tall, ending at y 768), 16px apart: *Recent deployments* (640 wide) on the left, *Usage* (320 wide) on the right. Both: white fill, 1px line border, 12px corners.

#### Recent deployments card

- Header, 64 tall, 20px horizontal padding: `Recent deployments` (16/24, 600, ink) on the left, `View all` (13/20, ink-2) on the right, both centered vertically.
- Column header row, 36 tall, wash fill, 1px lines above and below it, labels (12/16, 500, ink-3) centered vertically.
- Five rows, 64 tall, a 1px line between consecutive rows (none after the last).

Columns, 20px in from the card's inner edges: *Project* 240 wide, *Status* 130, *Branch* 148, *Age* 80 (right-aligned to the inner edge). Column header labels: `Project`, `Status`, `Branch`, `Age`.

Cell styles: *Project* is the project name (14/20, 500, ink) over its commit message (12/16, ink-3), 2px apart; *Status* is an 8×8 dot then 8px later the status (14/20, ink); *Branch* (13/20, ink-2); *Age* (13/20, ink-3). Every cell is centered vertically in its row.

| Project | Commit message | Status (dot) | Branch | Age |
| --- | --- | --- | --- | --- |
| `web` | `Bump edge runtime to 4.2` | `Ready` (green) | `main` | `2m ago` |
| `api` | `Add per-key rate limits` | `Building` (amber) | `feat/rate-limits` | `9m ago` |
| `docs` | `Document webhooks v2` | `Ready` (green) | `main` | `1h ago` |
| `web` | `Fix hydration mismatch on /pricing` | `Error` (red) | `fix/hydration` | `3h ago` |
| `api` | `Cache JWKS for 10 minutes` | `Ready` (green) | `main` | `5h ago` |

#### Usage card

20px padding. Top to bottom:

- Header, 24 tall: `Usage` (16/24, 600, ink) on the left, `Dec 1 – Dec 18` (13/20, ink-3) on the right.
- 20px below, three meters 20px apart. A meter is a line with its label (13/20, ink) on the left and its amount (13/20, ink-2) on the right, then 8px below a bar 6 tall spanning the card's inner width: a plate track with 3px corners, filled from the left to the given share in the given color with 3px corners.

| Label | Amount | Share | Fill |
| --- | --- | --- | --- |
| `Edge requests` | `1.28M / 2M` | 64% | blue |
| `Function duration` | `412 / 1,000 GB-h` | 41% | purple |
| `Image optimizations` | `4,710 / 5,000` | 94% | red |

- 20px below the last bar, a 1px line across the inner width; 20px below it `Spend management` (14/20, 500, ink) on the left and a switch on the right, centered vertically on that line: a 36×20 blue track with 10px corners and a white 16×16 circle inset 2px from its right end (on). 4px below the text line: `Alerts at 80% of limits` (12/16, ink-3).
