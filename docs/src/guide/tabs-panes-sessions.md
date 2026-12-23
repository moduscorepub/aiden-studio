# Tabs, Panes and Sessions

A Aiden window holds **sessions**; a session holds **tabs**; a tab holds
**blocks** (panes) laid out in splits. A block is a shell, an agent chat, a
file, a browser page or another kind of [block](blocks.md).

## Tabs

| Action | Shortcut |
| --- | --- |
| **New tab** | ⌘T (Ctrl+Shift+T) |
| **New window** | ⌘N (Ctrl+Shift+N) |
| **Close tab** | ⌥⌘W (Ctrl+Shift+Q) |
| **Reopen closed tab** | ⌥⇧⌘T (Ctrl+Alt+Shift+U) |
| **Next tab**, **Previous tab** | ⇧⌘] ⇧⌘[ (Ctrl+Shift+→ Ctrl+Shift+←) |
| Tab 1 to 9 | ⌘1…⌘9 (Ctrl+Shift+1…9, or Alt+1…9) |
| **Show previous tab** | ⌃⇧Tab (Ctrl+Shift+Tab) |
| **Rename tab…** | ⇧⌘R (Ctrl+Alt+Shift+T) |

Settings › General › Tabs and splits sets what new tabs and splits start
(a shell, an agent, or **Ask every time**) and whether new tabs start in the
current directory or in your start folder. Splits always start in the
directory of the block they split.

With **Ask every time**, a new tab or split opens a block chooser where the
block will stand: the terminal, the agent, the browser, note, database,
notebook, board, canvas, task manager, screen and git blocks, Companion, and the
blocks your plugins add. Click one, or type to filter and press ↵ (1–9 open
the numbered ones, ↑↓ move); the block opens in the chooser's place, in the
same directory. Esc clears the filter, then closes the chooser. Its note links
to Settings › General.

### Side tabs

Tabs run along the top or down the side: Settings › Appearance › Interface
style › Tabs, or **Toggle tab orientation** ⇧⌘S (Ctrl+Shift+\\). Side tabs
list every session's tabs in the sidebar, under Run, Team and the other Studio
pages. With **Fold the sidebar** on, it keeps its icons and widens while the
pointer rests on them; **Fold or open the sidebar** ⌘B (Ctrl+Alt+Shift+\\)
switches between the two. The same section has **Resizable sidebar**,
**Scroll over side tabs to switch tabs**, **Number side tabs
across sessions** and **Show agent activity in tabs**: while an agent works
or waits on you, its tab says under its name what the agent reports doing
(its OSC 7501 status message). Side tabs and the Rail layout show it.

**Peek at tabs** ⌃⌥↓ (Ctrl+Alt+↓) and **Mission Control** ⌃⌥↑ (Ctrl+Alt+↑)
show your tabs at a glance. On a Mac trackpad, Settings › Terminal ›
Scrolling › Three-finger swipes does the same by swiping down.

## Splits

| Action | Shortcut |
| --- | --- |
| **Split right** | ⌘D (Ctrl+Shift+Enter) |
| **Split down** | ⇧⌘D (Ctrl+Shift+O) |
| **Close block** | ⌘W (Ctrl+Shift+W) |
| **Next block**, **Previous block** | ⌘] ⌘[ (Ctrl+Shift+] Ctrl+Shift+[) |
| Focus the block in a direction | ⌥⌘ and an arrow (Ctrl+Alt+Shift and an arrow) |
| Move a divider | ⌃⌘ and an arrow (Alt+Shift and an arrow) |
| Move the block | ⌥⇧⌘ and an arrow (Ctrl+Alt+Shift+Home/End/PgUp/PgDn) |
| **Zoom block** | ⇧⌘↩ (Ctrl+Shift+R) |
| **Broadcast input** | ⌃⌘B (Ctrl+Alt+Shift+B) |
| **Even out splits** | ⌃⌘= (Alt+Shift+=) |

**Broadcast input** sends what you type or paste in one terminal to every
visible terminal in the tab. Look for the broadcast icon on each terminal
before you type. Agent chats and other blocks don’t receive the input.
Run the command again or switch tabs to stop broadcasting.

Blocks that place themselves (a new agent, a page or file opened beside,
a parked pane brought back, a block dropped onto a tab or moved there
with **Move pane to tab…**) fill the tab in rows: a tab wider than tall
splits left to right first, then blocks go side by side while each keeps
about 800px of width, with a row across the whole tab below, up to three
blocks across and two rows down; a row a block joins shares its width
evenly. Past that, or in a tab too small for it, the block takes a third
row, or else halves the largest block. **Split right** and **Split down**
always split the focused block.

**Move pane to tab…**, **Move pane to session…** and **Move pane to
window…** move a block elsewhere. **Park pane** ⌃⇧↓ (Ctrl+Shift+↓) puts a
block aside without ending it; **Parked panes** ⌃⇧↑ (Ctrl+Shift+↑) brings
it back. **Picture in picture** ⌃⌘P (Ctrl+Alt+Shift+P) floats a block over
the others.

A block also drags by the grip on its top edge: onto another block to
split, swap or float there, onto a tab, the New tab button or the pile of
parked panes. Hold it over another tab for a moment and that tab opens
under it, so you can drop it where you want it there.

Parked panes wait as a pile of cards on the window's bottom edge. **Parked
panes** deals them out in columns by what they need from you: needs you,
done, failed, working, idle. Selection starts in the leftmost occupied column. A card shows where its agent's plan stands,
what it is doing or waiting on, its recent tool calls and how full its
context is; a shell's shows its command. Beneath each agent's summary,
its two most changed folders show lines added and removed, with a count
of any other folders it edited. The selected card, or one the pointer
rests on, shows its pane updating as it prints. ↓↑ step through the cards and →← through the columns; ⏎ brings
the selected one back beside the focused block, ⌫ closes its pane and Esc
puts the cards away.

Settings › Appearance › Panes sets when blocks show a header and whether
unfocused ones dim.

## Sessions

A session is a set of tabs with a name, like a tmux session.
**Switch session…** ⌃⌘K (Ctrl+Shift+Space) lists them; **New session**,
**Rename session…** and **Close session** do what they say. **Lock session**
keeps a session from being closed.

With **New tabs start in** set to **Current directory**, an empty session
remembers its last directory for new tabs until you close the window.

The palette (⌘K) finds panes in the current session. **Find pane in all
sessions…** ⌃⌥⌘K (Ctrl+Alt+Shift+Space), or the palette's Panes tab, finds
them in every session: each pane is listed under its session's name, and ⏎
switches to that session and focuses the pane.

Settings › Sessions › This window › Clicking another session's tab sets
whether clicking a tab of another session in the side tabs switches to it
at once.

## The session daemon

Your programs run in Aiden's session daemon, not in the window. Closing a
window or quitting Aiden leaves them running, and the next window brings the
sessions back with their screens and scrollback. Closing a block, tab or
session is what ends its programs; Settings › Sessions › Closing › Confirm
before closing sets when Aiden asks first.

Settings › Sessions › Daemon shows whether the daemon runs. There:

- **Start at login** starts the daemon when you log in, with no window, and
  brings back the sessions it kept.
- **Show in the menu bar** (macOS) or **Show in the system tray** (Windows
  and Linux) shows what is working and what needs you while the daemon
  runs. Stop Sessions is in its menu.

**Restart session daemon** restarts the daemon as the build you run now. **Restart Aiden** and the
`aiden restart` command start Aiden again, as installed now.

A window's sessions stay in the daemon while no window shows them.
At launch or restart, Aiden reopens up to eight windows automatically. If
more than eight would open, only the first opens. To bring back another
window, pick it under **Reopen Window** in the menu bar or tray menu, or run
`aiden reopen KEY` (`aiden reopen ""` for the first window; `aiden reopen`
alone opens every such window). Its tabs and programs come back as they
were; a key the daemon keeps nothing for gets the list of keys it has.

To reach these sessions from another computer or a phone, see [Remote Hosts
and Phones](remote.md). To script them from a shell, the `aiden` command has
`ls`, `new`, `split`, `run`, `send` and more; `aiden COMMAND --help` prints how to use each.
