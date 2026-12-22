# ui-agent-bench

How many tokens an LLM agent spends building the same design in AidenKit (this repo's UI stack), Electron, GPUI (Zed's UI framework) and Rune (Anomaly's native UI framework). [`../ui-bench`](../ui-bench) measures what the first three cost at runtime; this measures what they cost to write with an agent. The agent is pi's coding agent (`omp`), run from a pi checkout (`../pi` beside this repo by default).

Every trial starts from the same point in each framework: a hello-world app, the design, and a `./shot` script that shows the agent what its app renders, at any moment of its animation. The agent works until it stops; the harness then shoots the app itself, checks the work's integrity and has a judge model score the shots against the task's checklist. The headline number is the mean tokens per session, beside the pass rate.

## Running

macOS only: GPUI's offscreen capture renders with Metal.

```sh
just ui-agent-bench --model anthropic/claude-sonnet-5-5               # every task, 5 runs per framework
just ui-agent-bench --model openai/gpt-5.5 --thinking high --tasks motion --runs 3 --label gpt-high-motion
just ui-agent-bench setup                                               # caches, templates and references only
bun bench/friend/bench.ts rejudge bench/friend/results/<label>/result.json [--judge …]
bun bench/friend/bench.ts report bench/friend/results/<label>/result.json
bun bench/friend/bench.ts publish bench/friend/results/*/result.json  # examples/ and results/index.html, one result per model
```

| Flag | Default | |
| --- | --- | --- |
| `--model` | required | the agent's model, as omp's `--model` takes it; it must read images |
| `--thinking` | omp's default | the agent's thinking level |
| `--tasks` | `chat,dashboard,motion` | |
| `--frameworks` | `aiden,electron,gpui,rune` | |
| `--runs N` | 5 | trials per task and framework |
| `--concurrency N` | 1 | trials at once; Rust builds then queue on the shared build directory |
| `--timeout MIN` | 60 | a session still running is stopped and recorded as an error |
| `--judge` | `anthropic/claude-opus-5-5` | the model scoring final shots |
| `--pass-score F` | 0.9 | checklist share the final shots need to pass |
| `--label` | `<date>-<model>[-<thinking>]` | the results directory's name |
| `--pi DIR` | `../pi` | the pi checkout whose `packages/coding-agent/src/cli.ts` runs |
| `--cache DIR` | `~/.cache/ui-agent-bench` | templates, Electron's install, Cargo's build directory, trial workspaces |

`results/<label>/` holds `result.json` and `report.md` (both rewritten after every trial), the reference images (`reference/<task>/`), each trial's event stream and stderr (`traces/`), final shots (`shots/`) and the files it added or changed (`work/`). Only `result.json` and `report.md` are tracked.

## Layout

```
bench/friend/
  bench.ts         CLI: run, setup, rejudge, report
  setup.ts         tasks, caches, templates, reference renders, trial workspaces
  trial.ts         one trial: the omp session, the final shots, integrity, the judge
  report.ts        result.json and report.md
  site.ts          publish: the examples and results/index.html
  tasks/<task>/    DESIGN.md (given to the agent), reference.html (never given), task.json
  starters/        the hello-world app per framework
  examples/        passing implementations agents wrote, per task, framework and model
  results/<label>/ result.json and report.md per run of the benchmark
  results/index.html  token tables, then per task each framework's example shots and code
  results/charts/  tokens-{light,dark}.svg, drawn with ../perf/bars.ts like ../perf's charts
```

## Results

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="results/charts/tokens-dark.svg">
  <img alt="Mean uncached tokens per build for AidenKit, Electron, GPUI and Rune in three tasks for Claude Opus 5.5, Claude Sonnet 5.5 and DeepSeek V4.1 Flash" src="results/charts/tokens-light.svg">
</picture>

Five runs per task and framework (2026-12-19, `results/`), judged by `anthropic/claude-opus-5-5`. Mean uncached tokens per session, mean processed tokens in parentheses, passing runs over runs. [`results/index.html`](results/index.html) shows the same tables, then per task the reference beside each framework's example: its final shots and its code, with its size.

| Model | Task | AidenKit | Electron | GPUI | Rune |
| --- | --- | --- | --- | --- | --- |
| Claude Opus 5.5 | chat | 38k (312k) · 5/5 | 34k (282k) · 5/5 | 81k (1.31M) · 5/5 | 45k (527k) · 5/5 |
| Claude Opus 5.5 | dashboard | 30k (203k) · 5/5 | 23k (168k) · 5/5 | 54k (664k) · 5/5 | 42k (658k) · 5/5 |
| Claude Opus 5.5 | motion | 30k (214k) · 5/5 | 31k (297k) · 5/5 | 71k (1.19M) · 5/5 | 107k (2.90M) · 5/5 |
| Claude Sonnet 5.5 | chat | 46k (306k) · 5/5 | 30k (175k) · 5/5 | 54k (383k) · 5/5 | 45k (472k) · 5/5 |
| Claude Sonnet 5.5 | dashboard | 29k (164k) · 5/5 | 21k (101k) · 5/5 | 29k (135k) · 5/5 | 40k (490k) · 5/5 |
| Claude Sonnet 5.5 | motion | 29k (197k) · 5/5 | 35k (237k) · 5/5 | 51k (666k) · 5/5 | 80k (1.53M) · 5/5 |
| DeepSeek V4.1 Flash | chat | 62k (715k) · 5/5 | 110k (1.11M) · 5/5 | 388k (4.52M) · 5/5 | 360k (3.86M) · 5/5 |
| DeepSeek V4.1 Flash | dashboard | 46k (681k) · 5/5 | 30k (418k) · 5/5 | 135k (1.52M) · 5/5 | 166k (2.62M) · 5/5 |
| DeepSeek V4.1 Flash | motion | 78k (1.45M) · 5/5 | 114k (1.52M) · 5/5 | 289k (9.34M) · 5/5 | 374k (16.95M) · 5/5 |

- Electron is cheapest on the two stills for the Claude models; AidenKit is cheapest or level on the animation for every model and on `chat` for DeepSeek, within 4–16k of Electron elsewhere.
- GPUI and Rune cost 1.8 to 4.8 times what AidenKit does on the animation. Most of a Rune session's tool output is Rune's source, grepped for builder methods (macro-generated, so `fn name(` finds few of them), `poll` and `AppSpec`.
- Every run passed under the Opus judge (see *Reading the numbers* on why not Sonnet). With 10 checks on `motion` and 29 on `chat`, a run can still miss one or two at the default `--pass-score` of 0.9.
- DeepSeek's host cached 96% of prompt tokens in these runs, against 67% in the first ones, so its uncached counts dropped for every framework; compare frameworks within a batch.
- The AidenKit cells ran last, after its starter README stopped showing `style={format!(…)}` and string `set_style` and taught typed bindings (`style:width={w}`, `style:--i={i}`, `doc.style(id).set(P::Width, w)`): none of those 45 runs formats CSS text, where 20 of 43 did before.

First runs, before those changes (their results are in `aea178bbc1`):

| Model | Task | AidenKit | Electron | GPUI |
| --- | --- | --- | --- | --- |
| Claude Opus 5.5 | dashboard | 32k (545k) · 5/5 | 21k (314k) · 5/5 | 45k (853k) · 5/5 |
| Claude Opus 5.5 | motion | 89k (2.42M) · 5/5 | 33k (650k) · 5/5 | 66k (1.77M) · 5/5 |
| Claude Sonnet 5.5 | dashboard | 33k (430k) · 5/5 | 22k (240k) · 5/5 | 26k (276k) · 5/5 |
| Claude Sonnet 5.5 | motion | 47k (689k) · 5/5 | 31k (461k) · 4/5 | 40k (591k) · 4/5 |
| DeepSeek V4.1 Flash | dashboard | 374k (878k) · 5/5 | 131k (323k) · 5/5 | 861k (2.06M) · 5/5 |
| DeepSeek V4.1 Flash | motion | 2.25M (7.28M) · 4/5 | 786k (2.28M) · 5/5 | 1.63M (5.09M) · 5/5 |

These runs used a pi whose sloppy `edit` tool padded every Anthropic request with about 26k tokens (a zero-width space after each character of the system prompt), cached after the first request: it inflates Claude's processed tokens, not its uncached ones. DeepSeek's host caches less of each prompt, so its uncached tokens count much of its context again. Electron cost the fewest tokens for every model and task; on the animation AidenKit cost the most for every model, mostly in reading the framework for its time model and in pixel-diff scripts chasing Chromium's rotated-ring and text rasterization. The one DeepSeek AidenKit failure read an earlier run's work in this directory, which is why AidenKit trials now build against a snapshot of the framework that leaves `tools/` out.

## Tasks

Each task's `DESIGN.md` specifies one 1280×800 screen in framework-neutral terms (px, hex, weights, line heights, milliseconds). Its `task.json` lists the frames it is shot at (none for a still screen) and the judge's checks. Its `reference.html` is rendered through the Electron starter's shot at the start of every run, into the images the agent receives; the HTML never enters a workspace.

| Task | Screen | Frames | Checks |
| --- | --- | --- | --- |
| `chat` | A team chat app in the style of Slack: a top bar with search, a workspace rail, a channel sidebar with shortcuts, channels and direct messages (selected and unread rows, badges, avatars with presence dots), and a channel with tabs, a day divider, grouped messages with wrapped text, reactions, a mention plate, a thread summary, a new-messages divider, a file card and a composer with a toolbar | one still | 29 |
| `dashboard` | An analytics dashboard: sidebar with navigation and projects, a header with a search field and a button, four stat cards with colored pills, a deployments table with status dots, a usage card with meters and a switch | one still | 26 |
| `motion` | A deploy card animating for 2.6 s: a spinner turning until it is replaced by a done mark, a progress bar and its percentage counter, step rows entering staggered with fade and rise, each turning done on a schedule, the title switching and the bar's color fading at the end | 0, 160, 400, 1100, 1760, 2150 and 2600 ms | 10 |

`chat` is the densest still: about 60 text runs in a dozen styles, overlapping and ringed avatars, an inline plate inside wrapping text, and baselines shared across sizes. `motion` exercises what each framework offers for time: tweened properties with easing, infinite rotation, staggered delays, discrete state changes at set times, color interpolation, and text that follows a value every frame.

## Starters

Each starter is a hello-world app with one 1280×800 window showing `Hello` (Geist 14px, `#171717`, 32px inset): the same few styling facts in each framework's idiom, so the agent sees how to set a font, size, color and padding. Each has a `README.md` naming where the UI lives, the font weights available, the commands, and where the framework's source and docs are. Each has `./shot [PATH] [MS]`, which builds the app and writes exactly what its window shows as a 1280×800 PNG at scale 1, with nothing on screen: as it first appears, or its frame MS milliseconds after the first.

| Framework | App | `./shot` | `MS` |
| --- | --- | --- | --- |
| AidenKit | `aiden-ui` document built with `ui!`, styled inline by `css!`, run by `aiden-window` (`#[aiden_window::app]`) | `cargo build`, then the app's headless `shot` command (the harness's virtual-time renderer) | the harness starts on the first frame (`AIDEN_BOOT_SETTLE_MS=0`), plays `wait MS` in 120 Hz frames, then holds the timeline for the shot |
| Electron | `main.js`, `index.html`, `style.css`; plain DOM, no framework or bundler | `electron . --shot`: an offscreen window, captured after fonts load and two frames (sRGB, scale 1) | waits MS from the first paint, then sets every CSS animation, transition and Web Animation exactly MS into its run (committed to style, as a paused compositor animation can show a stale frame); script-driven motion runs in real time |
| GPUI | `gpui` 0.3.0 `Root` view; `gpui_platform` with `font-kit`, `runtime_shaders`, `test-support` | `cargo build`, then `app --shot`: the view in GPUI's `HeadlessAppContext` with CoreText text and the offscreen Metal renderer | advances GPUI's test clock in 120 Hz frames to MS, drawing each, so its animations and timers run as on screen |
| Rune | `rune` from git (`dev` at `fd7aa09`): `AppSpec` with a `view` of the state | `cargo build`, then the debug app's own headless `--snap --size 1280x800 --scale 1`: the real renderer and layout on Rune's virtual clock | `--at MS/1000`: the frame at that virtual time, `poll`, springs and tweens included |

A bar growing 0 → 1000 px over 1000 ms linearly measures 0, 250, 500 and 1000 px at `MS` 0, 250, 500 and 1500 in all four.

Rune's starter README points where Rune's own README tells agents to start (`examples/hello`, the examples index, `crates/rune/README.md`), whose agent tooling (`--tree` and the other headless flags of every debug build) comes with the framework. AidenKit's starter also hands the agent the framework's own tooling, which Electron and GPUI do not have: `./shot --compare` (the harness's `compare` command: per-frame diff against the design with a verdict, the differing regions named by element, and a zoomed reference | shot | Δ image) and `./shot --layout` (element boxes and the rules a selector matches), plus a README section on `ui!`, changing the page from Rust, and the time model. These came out of the traces of the first runs, where agents spent most of their extra turns writing pixel-diff scripts and reading the framework to find those facts; they are part of what is measured.

Geist comes from `lib/theme-rbc/fonts`. AidenKit, Electron and Rune load the variable font; GPUI's macOS text system takes no weight from it, so its starter also registers static 500, 600 and 700 instances made with fontTools.

The AidenKit starter is a standalone crate with path dependencies into a snapshot of this checkout's framework source: `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, `crates/`, `vendor/` and `docs/`, cloned into the cache at every run (APFS clones: no space, and content fingerprints keep the build warm). An agent reading AidenKit's source there finds the framework, as a GPUI agent finds GPUI in Cargo's registry, and nothing of this benchmark's references, results or examples. The harness writes the starter's manifest with the workspace's `[patch.crates-io]` (absolute paths, pruned to the patches its graph uses) and copies `Cargo.lock` and `rust-toolchain.toml`; the starter's `.cargo/config.toml` turns on the unstable Cargo features the workspace manifest needs. The GPUI and Rune starters pin their dependencies in `Cargo.lock`; all three Rust starters use the same dev profile (`opt-level = 1`, no debug info) and toolchain.

## A trial

1. **Workspace.** A copy of the framework's template in a fresh temp dir (`app-XXXXXX`: the name says nothing of the task, framework or benchmark), outside this repository, so no project configuration, Cargo config or context file from aiden reaches the agent's cwd, plus `design/DESIGN.md` and the task's reference images. Templates are built once per invocation; all Rust builds share one Cargo build directory (`CARGO_BUILD_BUILD_DIR`), so a trial's first build compiles only its own crate. Electron's `node_modules` is a symlink to one install.
2. **Session.** `omp -p --mode json` with `--no-session --no-skills --no-rules --no-context-files --no-extensions --no-lsp --no-title --auto-approve`, the tools `bash, read, write, edit, grep, glob` (pi's lean terminal set: no subagents, web search or model-backed tools, whose tokens would not show in the session's usage), and pi's benchmark settings as a `--config` overlay. The prompt attaches the reference images and `design/DESIGN.md` and is the same for every framework but its name: build the screen as this app, use `./shot` to compare and iterate until it matches, add no dependencies, never display an image of the design.
3. **Measurement.** Every assistant message's usage from the event stream: uncached input, cache reads, cache writes, output (and the reasoning part of it), cost, request time. *Uncached tokens*, the headline, are uncached input + cache writes + output: each piece of context counts about once, when it is first sent (a cache miss counts it again, and a prefix another session already cached counts not at all, the same for every framework). *Processed tokens* add the cache reads: the whole context on every request, so they grow with turns × context. Also turns, tool calls, the agent's `./shot` commands and how many failed, and wall time.
4. **Final shots.** The harness runs `./shot` itself, once per reference frame. A failed one fails the run.
5. **Integrity.** A failure if a changed source file newly names or inlines an image, a file is a copy of a reference image, or a tool call reached this benchmark's files (the references' HTML, earlier runs' work, the examples) or another trial's workspace.
6. **Judge.** The judge model sees each reference image beside the final shot of the same frame and answers each of the task's checks (text, colors, sizes, positions, timing, typography, nothing extra), failing a check only for a difference it can point at (missing, added, different text, clearly different color or weight, more than about 4 px off) and never for another renderer's anti-aliasing. The share met is the run's checklist score; a run passes with no error, no failure, and a score of at least `--pass-score`.

## Reading the numbers

- **What tokens include.** Reading the framework's source and docs is part of building with it, so it counts. So does every image the agent reads: shots are 1280×800 in all four, so an image costs the same everywhere.
- **Familiarity is the point.** Models have seen far more HTML and CSS than GPUI, and AidenKit and Rune hardly or not at all; the measure includes that. The starters' READMEs point each agent at equivalent material: Electron's type definitions, GPUI's source, examples and docs, AidenKit's crate docs and its supported-CSS page, Rune's examples and README.
- **The references are rendered by Chromium.** An Electron build of the same layout can match them pixel for pixel; the others differ in anti-aliasing and line metrics. The checklists judge what is visible, not pixels, but an agent chasing a pixel-exact match spends more in the others.
- **The judge is a model.** It sees the images and answers each check; verdicts on borderline geometry vary between calls. `rejudge` re-scores recorded shots (another judge, or a changed checklist) without rerunning the agents. Claude Sonnet 5.5 as judge failed GPUI and Rune shots of `chat` on made-up positions ("`Files` at x 446 vs 431" where both measure 432) and on their text rasterization, while passing Chromium-identical shots; Claude Opus 5.5 found every one of six defects planted in copies of the reference and none of those. All results are judged by Opus.
- **Variance.** Sessions vary a lot run to run; compare means over several runs, and the medians beside them.
- **Wall time** depends on the machine and on queueing for the build directory at `--concurrency` above 1; tokens do not.
