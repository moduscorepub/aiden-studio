# Scripts

Aiden can be driven by scripts: plain-text files of commands that open panes,
type into shells, click, press keys, put features into a given state and take
screenshots. The same commands go to a running window one at a time over its
control endpoint. Aiden's own screenshots and regression scenarios
(`app/aiden/goldens/*.txt`) are scripts.

```text
# A split with git status beside a listing.
size 1280 800
ready
split right
run "git status"
expect "On branch"
focus left
run "ls"
shot split-status
```

## Running scripts

| Command | Does |
| --- | --- |
| `aiden shot [SCENARIO...] [--out DIR] [--size WxH[@S]] [--scale S] [--theme light\|dark\|both] [--flat] [--prelude FILE]` | Runs scenarios offscreen and writes a PNG plus its layout JSON for every `shot` command, into `DIR/<scenario>/` (default `target/shots/aiden`). `SCENARIO` is a `.txt` file, a directory of them or the name of a Aiden golden. `--prelude FILE` plays the scenario in `FILE` at the start of each one. |
| `aiden serve [--control EP] [--out DIR]` | A headless window on a control endpoint, until `quit`. |
| `aiden --control EP [ARGS]` | An ordinary window that also listens on a control endpoint. |
| `aiden ctl [--control EP] COMMAND...` | Sends one command to `serve` or a window and prints its JSON reply. In a Aiden pane, without `--control`: to the window showing the pane. |
| `aiden ctl [--control EP] --file SCENARIO` | Sends a script's commands one by one, each after the last one's reply. |

`EP` is a Unix-domain socket path or a TCP port on 127.0.0.1 (`0`: any free
port); `serve` defaults to `/tmp/aiden.sock` (on Windows, `aiden.sock` in the
temporary directory), and so does `ctl` outside a Aiden pane. `aiden help dev`
prints the same summary with every command family. Every reply is one JSON line:
`{"ok":true,…}` or `{"ok":false,"error":"…"}`.

Headless runs (`shot`, `serve`) are deterministic: default settings that are
never saved, pinned clocks, no restored sessions, no plugins unless
`plugins fixtures` loads Aiden's test plugins, and a synthetic test pattern
instead of the real screen.

## Syntax

- One command per line. `#` starts a comment; blank lines are skipped.
- Arguments are separated by spaces. Double-quoted strings may contain spaces
  and the escapes `\"`, `\\`, `\n` and `\t`.
- Script selectors (`click`, `a11y`, `webview`, …) are one argument: quote those with
  spaces.
- `ctl` joins its words into one command line, so put text the script parser
  needs quoted inside shell quotes: `aiden ctl expect '"On branch"'`.

## Timing

Each command settles before the next runs: animations finish, or the command
waits for the work it started (a shell prompt, a git read, a database query).
Waits that depend on real work give up after 20 seconds and fail the script.
In a headless run (`aiden shot`, `serve`) time stands still while a command
waits for real work, so however long the work takes, the same script gives
the same shots; a recording films such waits at their real pace instead.
`wait MS` advances time by hand; `freeze-anims` and `motion-at MS` stop it to
capture motion mid-flight.

A command Aiden cannot run on this platform is skipped with a warning. Some
commands stop the rest of a script without failing it when a precondition
doesn't hold.

## Fixtures

Commands that open fixtures (`file fixture`, `sqlite fixture`, `board
fixture`, `{fixtures}` in `run`, …) read them from Aiden's source tree:
`app/aiden/goldens/fixtures` in a developer build. A shipped Aiden needs
`AIDEN_FIXTURE_ROOT` set to a checkout's `app/aiden` for them; commands
that take your own paths work without it.

## State

`aiden ctl state` prints Aiden's state as JSON: panes, tabs, sessions, settings
and one entry per kind of block (`file_blocks`, `git_blocks`,
`sqlite_blocks`, `companion`, …). Scripts use it to check what a command did; each
page below names the part it fills.

## Command families

A script mixes three kinds of command: the harness's input and capture
commands, which every Aiden app shares; control commands, which only a
control endpoint answers; and Aiden's own commands, grouped by the part of Aiden
they drive.

| Family | Commands | Page |
| --- | --- | --- |
| Harness | `size`, `wait`, `move`, `down`, `up`, `click`, `dblclick`, `hover`, `key`, `type`, `wheel`, `swipe`, `touch`, `drop`, `shot`, `record`, `freeze-anims`, `motion-at`, `appearance`, `menu`, `a11y`, `dialog`, `webview`, `spelling`, … | [Harness Commands](harness.md) |
| Control | `dump`, `tree`, `pick`, `state`, `stats`, `layers`, `a11y`, `menus`, `system`, `css`, `perf`, `trace`, `resize`, `quit`, `webcall`, `webreports` | [Control Commands](control.md) |
| Terminal and panes | `ready`, `git-read`, `link-read`, `run`, `expect`, `expect-gone`, `expect-cursor`, `finished`, `exited`, `completing`, `split`, `close`, `zoom`, `equalize`, `focus`, `resize`, `tab`, `rename`, `palette`, `find`, `context`, `font`, `ui-font-size`, `font-family`, `font-weight`, `adjust-cell-height`, `adjust-cell-width`, `font-thicken`, `padding`, `ui-font`, `code-font`, `program-icon`, `decorations`, `layout`, `theme`, `themes`, `scroll`, `copy`, `alert`, `inbox`, `peek`, `power-off`, `feed`, `surface-play`, `plugins` | [Terminal and Panes](terminal.md) |
| Tabs and navigation | `tabs`, `filter`, `widgets`, `pane-headers`, `style`, `interface-style`, `picker`, `goto`, `insert-path`, `running`, `drag-pane`, `move-pane`, `tidy`, `previous-tab`, `cross-session-click` | [Tabs and Navigation](navigation.md) |
| Sessions and blocks | `session`, `sessions`, `block`, `agent-command`, `new-blocks`, `confirm-close`, `agents` | [Sessions and Blocks](sessions.md) |
| Remote hosts | `remote` | [Remote Hosts](remote.md) |
| Preferences | `prefs` | [Preferences](prefs.md) |
| Browser blocks | `browser` | [Browser Blocks](browser.md) |
| Pictures in picture | `pip` | [Pictures in Picture](pip.md) |
| Files pane | `files` | [Files Pane](files.md) |
| File blocks | `file` | [File Blocks](file.md) |
| Task manager | `procs` | [Task Manager](procs.md) |
| Screen blocks | `screen` | [Screen Blocks](screen.md) |
| Git blocks | `git` | [Git Blocks](git.md) |
| SQLite blocks | `sqlite` | [SQLite Blocks](sqlite.md) |
| Notebook blocks | `notebook` | [Notebook Blocks](notebook.md) |
| Board blocks | `board` | [Board Blocks](board.md) |
| Canvas blocks | `canvas` | [Canvas Blocks](canvas.md) |
| Workplanes | `workplane` | [Workplanes](workplane.md) |
| Profile blocks | `profile` | [Profile Blocks](profile.md) |
| Account, updates and cloud | `account`, `update`, `kickoff` | [Account, Updates and Kickoff](status.md) |
| Companion | `companion` | [Companion](companion.md) |

Git, notebook, Companion and kickoff commands run on desktop builds only.

## See also

- [Debugging](../guides/debugging.md#driving-a-window-from-a-script): testing a
  plugin from a script.
- [Command Line](../reference/cli.md): `aiden plugin` commands.
