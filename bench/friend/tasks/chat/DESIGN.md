# Team chat

One static screen of a team chat app filling a 1280×800 window. `reference.png` shows it; this file gives every text, size and color. Sizes are logical pixels; boxes are outer sizes (their 1px borders included). Text is Geist; each text style below gives size / line height and weight (400 when not given). In the main area a "1px line" is in line and a "1px border" in border unless given. Nothing scrolls, nothing is interactive, and nothing has a hover or focus state.

## Palette

| Name | Hex | Used for |
| --- | --- | --- |
| night | `#2D1030` | top bar, workspace rail |
| plum | `#3D1640` | channel sidebar |
| plum-line | `#5B2E5E` | sidebar border and divider |
| plum-field | `#4F2A52` | search field, add-workspace tile |
| plum-ink | `#D5C7D6` | sidebar text |
| plum-ink-3 | `#A895AA` | sidebar section labels, `you`, away dot |
| ink | `#1D1C1D` | message text |
| ink-2 | `#616061` | times, secondary text |
| ink-3 | `#8D8C8D` | placeholder |
| line | `#E8E8E8` | dividers in the main area |
| border | `#DDDDDD` | pills, cards |
| wash | `#F4F4F4` | reaction, plus button |
| blue | `#1264A3` | selected channel, mention, links |
| blue-wash | `#E8F5FA` | mention plate, your reaction |
| sky | `#1D9BD1` | your reaction's border |
| red | `#E01E5A` | badges, new-messages line, file tile |
| green | `#2BAC76` | online dot, reaction |
| amber | `#ECB22E` | workspace tile, reaction |
| send | `#007A5A` | send button |

People, with their initials and avatar color: Priya Raman `PR` `#0B7A75`, Tomás Ortega `TO` `#C2410C`, Lena Fischer `LF` `#9D174D`, Mira Kowalski `MK` `#1D4ED8`. An avatar is a rounded square in that color with the initials centered in white, weight 700.

A presence dot is a 10×10 circle in the color of the surface behind the avatar, centered on the avatar's bottom-right corner, holding a 6×6 circle at its center: green when online, plum-ink-3 when away.

## Layout

A top bar spans the window's width (y 0–44). Below it, left to right: the workspace rail (x 0–64), the channel sidebar (x 64–324) and the main area (x 324–1280, white).

### Top bar (y 0–44)

Fill night.

- A search field 560×28 centered horizontally (x 360–920, y 8–36): plum-field fill, 6px corners, no border, the placeholder `Search Northwind` (13/20, plum-ink) 12px from its left edge, centered vertically.
- Your avatar at the right, 28×28 with 6px corners (x 1240–1268, y 8–36), `MK` (11/16), with an online presence dot (night ring).

### Workspace rail (x 0–64, y 44–800)

Fill night. Three 36×36 tiles with 8px corners, 14px from the rail's left edge, 12px apart, the first 12px below the top bar (y 56, 104, 152):

1. white, `N` (16/20, 700, plum);
2. amber, `D` (16/20, 700, night);
3. plum-field, `+` (20/24, 400, plum-ink).

### Channel sidebar (x 64–324, y 44–800)

Fill plum, a 1px plum-line on its right edge (x 323).

**Header**, 52 tall (y 44–96) with a 1px plum-line along its bottom: `Northwind` (18/24, 700, white) 16px from the left, centered vertically; at the right a white 28×28 tile with 6px corners holding `+` (18/20, 600, plum), its right edge 16px from the sidebar's border (x 279–307), centered vertically.

**Rows.** Everything below is a row 28 tall spanning x 72–315 (8px in from the sidebar's left edge and from its border), with its content centered vertically and starting 12px from the row's left edge (x 84). Row text is 14/20 plum-ink unless given. The first row starts 8px below the header (y 104). A row's badge is a red pill 18 tall with 9px corners and 6px horizontal padding holding its count (12/16, 700, white), its right edge 8px from the row's right edge.

1. `Threads`
2. `Mentions & reactions`, badge `2`
3. `Drafts & sent`
4. 16px gap, then the section label `Channels` (13/20, 500, plum-ink-3)
5. Five channels, each a `#` and its name: the `#` at x 84, the name 16px after it (x 100), both in the row's text style: `general`; `design-system`, selected: blue fill with 6px corners, white text; `engineering`, unread: white, weight 700; `launches`; `random`.
6. 16px gap, then the section label `Direct messages`
7. Four people, each a 20×20 avatar with 4px corners (initials 9/12) and a presence dot (plum ring), then 8px right of the avatar the name: `Priya Raman` (online); `Tomás Ortega` (away); `Lena Fischer` (online), unread: white, weight 700, badge `1`; `Mira Kowalski` (online) followed 6px later by `you` (13/20, plum-ink-3).

So the rows sit at y 104, 132 and 160; `Channels` at 204; the channels at 232, 260, 288, 316 and 344; `Direct messages` at 388; the people at 416, 444, 472 and 500.

### Main area (x 324–1280, y 44–800)

Content is inset 20px from the main area's left and right edges (x 344–1260).

**Channel header**, 52 tall (y 44–96) with a 1px line along its bottom. Left: `# design-system` (18/24, 700, ink), centered vertically. Right, its right edge at x 1260, centered vertically: the members button, 32 tall with a 1px border and 8px corners, 4px left and 10px right padding, holding

- three overlapping 24×24 avatar tiles with 6px corners and no initials (Priya, Tomás, Lena from left to right), each 18px right of the previous and drawn over it, each with a 2px white border (inside the 24);
- 6px after them, `24` (13/20, 600, ink-2).

**Tabs**, 36 tall (y 96–132) with a 1px line along their bottom: `Messages`, `Files`, `Pins` (13/20), 24px apart starting at x 344, centered vertically. `Messages` is selected: 600, ink, with a 2px ink bar along the row's bottom edge (over the line) spanning its text. The others: 500, ink-2.

**Messages**, from 16px below the tabs, top to bottom:

- *Day divider*, 24 tall (y 148–172): a 1px line across the content width through its middle, and centered on it a white pill 24 tall with a 1px border, 12px corners and 12px horizontal padding holding `Today` (12/16, 600, ink).
- *Messages.* A message has a 36×36 avatar with 8px corners (initials 14/20) at x 344, and 8px right of it (x 388) a column 872 wide: the name line, 22 tall, the name (15/22, 700, ink) followed 8px later by the time (12/16, ink-2), the two sharing a baseline; then the text (15/22, ink), wrapping within the column. The avatar's top is the name line's top. The first message starts 8px below the day divider; each next one 16px below the end of the previous.

1. **Priya Raman**, `10:02 AM`: `Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off.` It wraps to two lines. 6px below, two reactions 6px apart. A reaction is a pill 24 tall with 12px corners and a 1px border, 6px left and 8px right padding: a 14×14 circle (it stands for an emoji), then 4px later the count (12/16, 600).
   - yours: blue-wash fill, sky border, amber circle, `3` in blue;
   - `2`: wash fill and border, green circle, count in ink.
2. **Tomás Ortega**, `10:14 AM`: `Ported the button and input specs to the new tokens. @Priya Raman can you check the focus states before Thursday?` on one line. `@Priya Raman` is a mention: weight 500, blue, on a blue-wash plate 20 tall with 4px corners and 2px horizontal padding, its text on the line's baseline. 4px below the text, a thread row 28 tall, centered vertically: Priya's and Lena's avatars, 20×20 with 4px corners (initials 9/12), 4px apart; 8px after them `3 replies` (13/20, 700, blue); 8px later `Last reply 12 minutes ago` (13/20, ink-2).
3. *New messages divider*, 16px below, 16 tall: `New` (12/16, 700, red) at the right end of the content width, and a 1px red line through the row's middle from x 344 to 8px before `New`.
4. **Lena Fischer**, `10:31 AM`, 16px below the divider: `Uploaded the component audit for the dashboard:`. 6px below, a file card 360×60: white, 1px border, 8px corners, 12px horizontal padding; a red 36×36 tile with 6px corners holding `PDF` (10/12, 700, white), and 12px right of it `dashboard-audit.pdf` (14/20, 600, ink) over `PDF · 2.4 MB` (12/16, ink-2), centered vertically.
5. Lena again, 4px below the card, as a continuation: no avatar, name or time, the text in the same column (x 388): `Biggest gaps are empty states and the table density toggle.`
6. **Mira Kowalski**, `10:40 AM`: `Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here.`

So the avatars' tops are at y 180, 292, 416 and 568, the divider is at y 384–400, and the file card at y 466–526.

**Composer**, a box 916×96 at x 344–1260, y 684–780 (20px above the window's bottom): white, a 1px `#BBBABB` border, 8px corners.

- The placeholder `Message #design-system` (14/20, ink-3), 12px from the box's left and top edges.
- A toolbar row 28 tall, its bottom 8px above the box's bottom edge, centered vertically:
  - from 12px inside the box's left edge, 12px apart: a 24×24 wash circle holding `+` (16/20, 500, ink-2); `Aa` (13/20, 600, ink-2); `@` (14/20, 500, ink-2);
  - at the right, 8px from the box's right edge, a send button 28 tall with 6px corners and 12px horizontal padding: send fill, `Send` (13/20, 600, white).
