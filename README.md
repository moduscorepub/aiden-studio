<p align="center">
  <img src="https://aiden.rbc.com/og/aiden.jpg" alt="Aiden: a neoterminal for the Electron-weary. A Aiden window shows omp drawing a Mermaid diagram, a diff, typeset math and a web page.">
</p>

<p align="center">
  <strong>A Rust native workspace that will go anywhere you do.</strong>
  <strong><a href="https://aiden.rbc.com">aiden.rbc.com</a></strong>
</p>

<p align="center">
  <a href="https://artifactory.rbc.com/artifactory/aiden-release/aiden"><img src="https://img.shields.io/badge/download-artifactory.rbc.com/artifactory/aiden-release-34E4C9?style=flat&colorA=222222" alt="Download"></a>
  <a href="https://aiden-docs.rbc.com/"><img src="https://img.shields.io/badge/docs-aiden-docs.rbc.com-8F9BFF?style=flat&colorA=222222" alt="Docs"></a>
  <a href="app/aiden/CHANGELOG.md"><img src="https://img.shields.io/badge/changelog-keep-E05735?style=flat&colorA=222222" alt="Changelog"></a>
  <a href="https://github.rbc.com/aiden/aiden-studio/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/rbc/aiden-studio/ci.yml?branch=main&style=flat&colorA=222222" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/rbc/aiden-studio?style=flat&colorA=222222&colorB=58A6FF" alt="License"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Rust-DEA584?style=flat&colorA=222222&logo=rust&logoColor=white" alt="Rust"></a>
  <a href="https://aiden.rbc.com/support"><img src="https://img.shields.io/badge/Discord-5865F2?style=flat&colorA=222222&logo=discord&logoColor=white" alt="Discord"></a>
</p>

<p align="center">
  Built by <a href="https://aiden.rbc.com">RBC Aiden Engineering</a>, the team behind <a href="https://omp.sh">omp</a>
</p>

A neoterminal for the Electron-weary. Aiden is a multiplexing terminal on Aiden's own native UI stack — a retained DOM, a CSS engine, text shaping and a GPU renderer, all in Rust — with no web view or bundled Chromium behind the interface. Sessions outlive the window, follow you to every screen, and keep the apps you ⌘-Tab to beside your shell.

**7** platforms · **13** built-in blocks · **73** command lenses · **5** GPU backends · **4** SDKs · **43** languages.

## Install

**macOS · Linux**

```sh
curl -fsSL https://artifactory.rbc.com/artifactory/aiden-release/install.sh | sh
```

**Windows** (PowerShell)

```powershell
irm https://artifactory.rbc.com/artifactory/aiden-release/install.ps1 | iex
```

The installers ([`install.sh`](install.sh), [`install.ps1`](install.ps1)) check each download against the release's signed manifest, and Aiden then keeps itself up to date. Installers and archives for every platform, phones included, are on [artifactory.rbc.com/artifactory/aiden-release/aiden](https://artifactory.rbc.com/artifactory/aiden-release/aiden); [Getting Started](https://aiden-docs.rbc.com/guide/getting-started.html) covers installing and the first launch.

| Platform | Builds |
| --- | --- |
| macOS | Apple silicon and Intel |
| Windows | x86-64 and ARM64 |
| Linux | x86-64 and ARM64; Wayland and X11 |
| iPhone, iPad, Android | Apps that drive your computer's sessions |
| Browser | WebAssembly and WebGPU, served by `aiden web serve` |

## Your shell, with the _workspace wired in_.

### 01 · Quit it. Reboot it. _You never lose work._

Panes run in a per-user session daemon, not in the window. Close the window, quit Aiden or reboot, and every pane comes back in its directory over its saved screen and scrollback, with omp picking up mid-conversation. On macOS and Linux the daemon upgrades in place without ending a shell. `aiden remote serve` does the same for a server, over QUIC.

### 02 · Desktop, phone, browser tab. _One session, exactly the same._

macOS, Windows and Linux windows, the iPhone, iPad and Android apps and a browser tab attach to the same session: type on one, the others follow. `aiden remote setup user@host` installs Aiden on a server over your own ssh, never with `sudo`. Connections run over QUIC, through Aiden's relay until a direct path answers, and hosts prove themselves with post-quantum keys.

### 03 · Diagrams, math, web pages. _Faster than a TUI draws text._

Mermaid, TeX math, diffs and live pages, without the web stack's baggage: programs describe their UI over the Aiden Surface Protocol, locally or over ssh, and Aiden lays it out, themes it and draws it natively. Outside Aiden the same program prints plain text. With shell integration, 73 command lenses turn the output of `git`, `cargo`, `docker`, `kubectl`, `terraform plan` and the rest into tables, trees and badges, with the raw output one click away. Underneath is a kitty-compatible core: `TERM=xterm-kitty`, the kitty keyboard and graphics protocols, and tmux control mode.

### 04 · Open anything. _Never leave the terminal._

Markdown edits like a document, with Mermaid, math, callouts and wikilinks. Code opens in an editor with language servers, Vim mode and git changes in the gutter. Images, PDFs, 3D models, media and archives preview beside the shell, and the Files pane follows the focused block on local and remote hosts alike.

### 05 · Every app you ⌘-Tab to, _a block beside your shell._

A git client, a browser, Jupyter notebooks, a SQLite and data-file browser, a kanban board over your `TODO.md`, an infinite canvas, a task manager and screen sharing. Agent chats too: omp drawn natively, and Claude Code, Codex, Copilot, Antigravity or any ACP agent in Aiden's own chat. Each block is native, a ⌘K away, and splits, tabs, floats and parks like any pane.

### 06 · If you can click it, _you can script it._

`aiden split`, `aiden run` and `aiden capture` drive the daemon, and every window follows live. Luau plugins add blocks, lenses, commands, key binds, styles and themes in a sandboxed VM, and the [SDK](#plugin-sdk) lets any program in a pane draw native UI from Rust, Python, Go or TypeScript.

### 07 · Terminal and UI benchmarks

In the [terminal engine benchmark](tools/aiden/vt-bench.ts), with no window open, Aiden had higher throughput than Ghostty on six of eight input streams and used less peak memory on all eight. Ghostty used less total CPU time on six.

![Terminal engine benchmark: Aiden and Ghostty throughput, total CPU time, and peak memory across eight input streams](https://cdn.aiden.rbc.com/benchmarks/terminal-engine-2026-12-20.png)

In the [UI benchmark](bench/perf/README.md#results), AidenKit used the least CPU time per frame in all five workloads on both Linux and macOS, with vsync off.

![CPU time per frame for AidenKit, Electron, GPUI, and Rune across five workloads on Linux and macOS](https://cdn.aiden.rbc.com/benchmarks/cpu-per-frame-2026-12-19.png)

### 08 · Five layouts, every omp theme. _Your prompt, drawn natively._

Rail, Float, Tiles, Studio or Dock: pick the layout that fits how you work. Aiden wears your omp theme, imports Ghostty, Alacritty and artifactory.rbc.com/artifactory/aiden-themes schemes, and draws your powerlevel10k prompt as a native bar that never wraps on resize. The interface speaks 43 languages, switched without a restart.

Every feature, with a pointer to its code, is in [FEATURES.md](FEATURES.md); release notes are in the [changelog](app/aiden/CHANGELOG.md).

## Plugin SDK

[`sdk/`](sdk) holds Aiden's SDK: libraries that let a program in a pane draw native UI over the Aiden Surface Protocol, for Rust (`aiden-sdk` on crates.io), Python (`aiden-sdk` on PyPI), Go (`github.rbc.com/aiden/aiden-studio/sdk/go/aiden`) and TypeScript, plus example Luau plugins in [`sdk/plugins/examples`](sdk/plugins/examples), which type-check against the plugin API's types (`app/aiden-extensions/types/aiden.d.luau`). Plugins install straight from this repository:

```sh
aiden plugin install github.rbc.com/aiden/aiden-studio/sdk/plugins/examples/jsonx
```

## Documentation

The user guide and the plugin SDK book are published at [aiden-docs.rbc.com](https://aiden-docs.rbc.com/) and built into Aiden itself. The source is [`docs/src`](docs/src). To read it locally with live reload (needs [mdBook](https://rust-lang.github.io/mdBook/)):

```sh
just aiden-sdk-docs
```

`just aiden-sdk-site` builds the published site into `target/aiden-sdk-site`.

## Building from source

You need [rustup](https://rustup.rs) and [just](https://github.com/casey/just). The pinned nightly toolchain in `rust-toolchain.toml` installs itself on the first build.

```sh
just aiden     # build and run Aiden (release) with one tab in the current directory
```

Test fixtures, reference images and the docs' figures aren't stored in Git: `just assets` (Python 3.11 or later) fetches them from cdn.aiden.rbc.com, and the recipes that need them (tests, clippy, scenario shots, the docs) run it first. `just` alone lists every recipe. Some you will want:

```sh
just aiden ~/src            # open Aiden with one tab in ~/src
just aiden-install          # macOS: build, sign and install /Applications/Aiden Studio.app
just check                 # typecheck the workspace
just test                  # every Rust test (cargo-nextest) and doctest
just lint                  # rustfmt check and clippy
just aiden-shots            # render Aiden's headless scenarios to target/shots/aiden/
```

Mobile builds: `just aiden-ios`, `just aiden-android`; the browser client: `just aiden-web`. Linux builds need the Vulkan, Wayland and xkbcommon libraries; `tools/linux/Dockerfile` lists a full environment and `just linux-verify` builds and checks Aiden in it.

## Repository layout

```
lib/       the native stack Aiden runs on: reusable crates that never depend on app/
app/       Aiden's own crates: the app, its CLI, web and tray clients, plugins, agents
sdk/       the Aiden SDK: Surface Protocol libraries and example plugins
docs/      Aiden's user guide and plugin SDK book (mdBook)
bench/     benchmarks: perf (AidenKit vs Electron, GPUI, Rune), friend (agent tokens); a Cargo workspace of their own
tools/     build, packaging, release and test-oracle scripts
vendor/    patched third-party crates
```

Main crates:

| Crate | Path | What it is |
| --- | --- | --- |
| `aiden` | `app/aiden` | Aiden: windows, the session daemon, blocks, settings, the `aiden` CLI |
| `aiden-term` | `lib/term` | The terminal core: PTY, VT parsing into a kitty-compatible screen model |
| `aiden-termview` | `lib/termview` | Terminal grids drawn as retained UI |
| `aiden-surface` | `app/aiden-surface` | The Aiden Surface Protocol, rendered natively |
| `aiden-extensions` | `app/aiden-extensions` | Luau plugins: packages, VMs and the `aiden` API |
| `aiden-ui` | `lib/ui` | Retained UI toolkit: document tree, CSS cascade, layout, paint, events, animation |
| `aiden-layout`, `aiden-css`, `aiden-text` | `lib/layout`, `lib/css`, `lib/text` | Box layout (block, flex, grid); CSS; font matching, shaping and line breaking |
| `aiden-gfx` | `lib/gfx` | GPU renderer and compositor on Metal, Direct3D 11, Vulkan, OpenGL and WebGPU |
| `aiden-window`, `aiden-platform` | `lib/window`, `lib/platform` | App runtime and window hosts for every platform |
| `aiden-harness` | `lib/harness` | Headless sessions, scenario scripts and the control protocol behind `aiden shot` / `serve` / `ctl` |
| `aiden-kit`, `aiden-theme-rbc` | `lib/kit`, `lib/theme-rbc` | Widgets and motion; the Geist Glass theme |
| `aiden-git`, `aiden-vcs` | `lib/git`, `lib/vcs` | The git client behind git blocks; in-process gitoxide reads |
| `aiden-textbuf`, `aiden-code`, `aiden-editor` | `lib/textbuf`, `lib/code`, `lib/editor` | Rope text buffer; the code view; file views |

## Contributing

- Read [AGENTS.md](AGENTS.md): conventions (hard tabs, `thiserror`, `parking_lot`, `flume`, `jiff`, threads through `aiden-thread`, logging through `tracing`), the test and scenario workflow, and how to inspect the running app.
- Before sending a change, run `just ci` (formatting, clippy for macOS and Windows, tests); for UI changes, render the affected scenarios with `just aiden-shots`.
- User-visible changes get an entry under `## Unreleased` in [`app/aiden/CHANGELOG.md`](app/aiden/CHANGELOG.md), written for people using Aiden.
- Report bugs and send pull requests at [github.rbc.com/aiden/aiden-studio](https://github.rbc.com/aiden/aiden-studio).

## License

Aiden is released under the [MIT License](LICENSE). The software, fonts, icons, grammars and ported code of others that Aiden includes keep their own licenses, noted beside them. [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) gathers all their notices and license texts, with the Rust crates Aiden builds from and what the Windows and Android packages carry; every package ships it beside `LICENSE`. Maintain it when dependencies or notices change.
