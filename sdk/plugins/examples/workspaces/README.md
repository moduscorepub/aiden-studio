# workspaces

Opens the tabs a project describes in `.aiden/workspace.json` at its root.
`.aiden/workspace.json` in this folder is a sample:

```json
{
  "name": "webapp",
  "tabs": [
    { "name": "code", "split": "right", "panes": [
      { "command": "nvim ." },
      { "split": "down", "panes": [
        { "cwd": "web", "command": "npm run dev" },
        { "cwd": "api", "command": "cargo watch -x run" }
      ] }
    ] },
    { "name": "shell", "panes": [{}, { "block": "longrun.slow" }] },
    { "name": "infra", "cwd": "infra" }
  ]
}
```

- **Open workspace** (palette, `cmd+alt+shift+o`; `ctrl+alt+shift+o` off
  macOS) finds the nearest `.aiden/workspace.json` at or above the focused
  pane's directory and opens its tabs.
- **Edit workspace file** opens that file beside the focused pane.
- **At launch**, `AIDEN_WORKSPACE` (an absolute path to the root or to its
  `workspace.json`) in Aiden's environment opens that workspace; tabs a
  restored session already has are adopted instead of opened twice.
- **New Tab** from a pane inside an opened workspace starts at the
  workspace root; elsewhere it behaves as usual.
- **Status segment**: panes inside an opened workspace show its name in the
  widget bar's Plugin segments widget.

The plugin is window-only: it needs no daemon side and nothing on remote
hosts.

## Install

```sh
aiden plugin install github.rbc.com/aiden/aiden-studio/sdk/plugins/examples/workspaces
```

or, to load a clone in place and reload on every save:

```sh
git clone --depth 1 --filter=blob:none --sparse https://github.rbc.com/aiden/aiden-studio
git -C aiden sparse-checkout set sdk
aiden plugin link aiden/sdk/plugins/examples/workspaces
```

To try the sample, open a shell in this folder and run **Open workspace**:
the tabs' directories that don't exist start at your home directory.

Walkthrough: <https://aiden-docs.rbc.com/examples/workspaces.html>.
