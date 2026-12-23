# The Terminal

A shell block is a terminal running your shell. Settings › General › Shell
› Shell sets which shell; empty runs your login shell.

## Shell integration

Aiden hands its [shell integration](../guides/shell.md) to zsh, bash, fish,
nushell and PowerShell as it starts them, after your own startup files. It
tells Aiden where each prompt and command begins and ends, how a command
ended, the directory and the title. Command lenses, prompt jumps, folding,
the native prompt and the busy state of a block all come from it.

With Settings › Terminal › Prompt › Native prompt on, Aiden draws the
shell's prompt line itself. **Prompt style…** and **Prompt segments…** set
how it looks.

## Command lenses

Aiden shows the output of commands it recognizes, such as git, ls, cargo and
docker, as native views: tables, trees and badges. The raw output stays one
click away. Settings › Terminal › Programs › Native command output turns
this off, and Settings › Lenses turns each built-in lens on or off.
Plugins can add lenses of their own ([Command
Lenses](../guides/lenses.md)).

In the same section:

- **Fold output longer than**: a command's long output folds to its first
  and last lines once it finishes. **Fold or unfold long output** toggles
  it.
- **Native completion**: Tab completions show in a native popover; the
  shell still decides what completes.
- **Native program surfaces**: programs that speak the Aiden Surface
  Protocol, such as omp, draw native views.

## Scrollback and find

| Action | Shortcut |
| --- | --- |
| **Find in scrollback** | ⌘F (Ctrl+Shift+F) |
| Older and newer match | ⌘G ⇧⌘G (F3 Shift+F3) |
| Search the project for the query | ⌘F again (Ctrl+Shift+F again) |
| **Jump to previous prompt**, **Jump to next prompt** | ⌘↑ ⌘↓ (Ctrl+Shift+Z Ctrl+Shift+X) |
| **Scroll up a page**, **Scroll down a page** | ⌘PgUp ⌘PgDn (Ctrl+Shift+PgUp Ctrl+Shift+PgDn) |
| **Scroll to top**, **Scroll to bottom** | ⌘Home ⌘End (Ctrl+Shift+Home Ctrl+Shift+End) |
| **Clear screen and scrollback** | ⇧⌘K (Ctrl+Shift+K) |
| **Open scrollback in editor** | none on a Mac (Ctrl+Shift+H) |

Settings › Terminal › Scrolling › Scrollback sets how many lines each
terminal keeps. The same section sets smooth scrolling, the scrollbar and
scroll speed. **Restart shell** starts the block's shell again.

## Links

Links in terminal output open with a click, or with ⌘-click (Ctrl-click)
only: Settings › General › Links › Open links with. ⌘-click always opens
one. **Open web links in** picks Aiden (a browser block) or your default
browser; ⌥ (Alt) with the click opens the other. File links always open in
Aiden.

Programs can also print links whose text hides the address (OSC 8):
Settings › Terminal › Security › Program links sets whether they open, ask
first, or are ignored.

Hold ⌘ (Ctrl) over an LEI, an intent or a Jira key such as `RBC-4821` to see
what it stands for. ⌘-click keeps the card open, so you can pin it to Run for
the agent.

## Clipboard

Copy and paste with ⌘C ⌘V (Ctrl+Shift+C Ctrl+Shift+V, or Ctrl+Insert
Shift+Insert). **Paste selection** (Ctrl+Shift+S on a PC) pastes the text
last selected.

- Settings › General › Selection › Copy on select puts every finished
  selection on the clipboard. On Linux, **Middle-click paste** is there too.
- Settings › Terminal › Security › Programs copy to the clipboard sets
  whether vim, tmux and programs over ssh may copy (OSC 52). Programs never
  read the clipboard: they get only what you paste, which a program that
  turns on mode 5522 reads as a paste event (`aiden docs protocol/input`).
- Settings › Terminal › Pasting asks before risky pastes (control codes, or
  line breaks into a program that would run each line) and large ones, and
  quotes URLs pasted at the shell prompt.

## Keyboard

On a Mac, Settings › Keyboard › Modifiers › Option as Alt sets which Option
keys send Alt to programs; the others type your layout's characters. Auto
uses both on U.S. layouts and neither on others.

⌘← and ⌘→ move to the start and end of the line, and ⌘⌫ deletes to the
start, as in Terminal, in shells and other programs that read those keys.

**Insert path…** ⌥⌘P (Ctrl+Shift+/) types a path you pick.

### Secure Keyboard Entry

On macOS, while the focused block waits for a password (`sudo`, `ssh`),
other apps can't read what you type, and a lock shows in the block's
corner. Settings › Keyboard › Secure Keyboard Entry has **At password
prompts**, **Always** and **Show a lock**.

## Notifications

Programs' alerts (OSC 9, 99 and 777) show as toasts and in the
Notification Center: **Show needs-attention inbox** ⇧⌘I (Ctrl+Shift+I).
A program waiting on you, and a command that failed, stay as cards at the
window's top right until resolved; see [When an agent needs
you](agents.md#when-an-agent-needs-you).
Settings › Terminal › Security › Program notifications turns them off.
A program that reports its status (OSC 7501), such as omp, says when it
waits on you or finished that way instead, and its alerts don't show.

## tmux

tmux runs in a block like any program, and Aiden draws its status line as
its own. See [tmux in Aiden](../guides/tmux.md).
