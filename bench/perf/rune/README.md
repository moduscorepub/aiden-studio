# ui-bench: Rune

The six ui-bench cases (`../SPEC.md`) built with [Rune](https://github.com/anomalyco/rune), Anomaly's GPU-rendered Rust UI framework (MIT). Each `bench.css` rule is mirrored with Rune builder calls in `src/main.rs`. Data and checksums come from `../shared/data.rs`.

## Build and run

```sh
cd bench/perf/rune
CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
DISPLAY=:95 target/release/ui-bench-rune --case list --frames 60
target/release/ui-bench-rune --case text --shot /tmp/text.png    # no display needed
```

macOS (what `just ui-bench-build` runs there):

```sh
cd bench/perf/rune
./unthrottle.sh
CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release --config target/patched/config.toml
```

`./unthrottle.sh` vendors the pinned Rune sources into `target/patched/` and applies `unthrottle.patch` (see [Unthrottled frames](#unthrottled-frames)). The `--config` file builds Rune from that copy. On Linux neither is used: the build takes Rune's pristine pinned revision, unpatched.

This package has its own `[workspace]`, `Cargo.lock` and `target/`. Its release profile is `opt-level = 3`, `lto = "thin"`, `codegen-units = 16`, which matches the root workspace and GPUI's. As for GPUI, the environment variables override a `~/.cargo/config.toml` that sets release `lto` or `incremental` (xeon's does). On Linux Rune needs no patch, no vendored crate and no `[patch]` table. It builds with the repo's pinned nightly (Rune itself pins Rust 1.99.1). On macOS it needs no Xcode: Rune ships its Metal shaders precompiled.

On Linux, Rune loads `libxkbcommon.so.0` at runtime and renders through Vulkan. xeon already had both.

## Versions

| | |
| --- | --- |
| Rune | `dev` at [`fd7aa097b05b9a5860ba29aa591cffbfd06b4599`](https://github.com/anomalyco/rune/commit/fd7aa097b05b9a5860ba29aa591cffbfd06b4599) (2026-12-19, "perf(rune-gpu): inline submit lazy-init, batch, pace-cancel, and upload-slab scratch (#9979)"), pinned by `rev` in `Cargo.toml` and recorded in `Cargo.lock`. `bench.ts` reports it from `Cargo.lock`. |
| Features | `default-features = false` with `accessibility`, `headless`, `layer-effects`, `metal-backend`, `retained-paint`, `text-full`, `uber-shaders`, `virtual-list`, `x11` |
| Backend | Linux: Rune's wgpu-based Vulkan path, X11 windowing (`rune-window`). macOS: Rune's native Metal backend (`metal-backend`). |

All other crate versions are pinned by `Cargo.lock`.

**Why these features.** The list starts from the feature set of Rune's own benchmark (`examples/shelf-bench`): `accessibility`, `layer-effects`, `metal-backend`, `uber-shaders`, `virtual-list`, `x11`. It drops what these pages never use: text editing, the Wayland frame features and the bundled Inter fonts. `text-full` replaces what `embedded-fonts` used to pull in. It adds `headless` (for `--shot`) and `retained-paint`. Rune's default features include two renderer optimizations, `retained-paint` and `partial-damage`. Before choosing, the app was built with each combination and run unthrottled on xeon (2 runs × 240 frames after a warmup, fps):

| build | list | list-idiomatic | text | grid | anim |
| --- | ---: | ---: | ---: | ---: | ---: |
| neither | 13.6 | 224 | 252 | 365 | 77.8 |
| `retained-paint` (used) | 77.7 | 261 | 246 | 320 | 71.0 |
| `partial-damage` | 13.5 | 223 | 214 | 71.0 | 31.2 |
| both (Rune's default) | 69.6 | 258 | 215 | 68.8 | 30.2 |

`partial-damage` is slower in every case and up to 4.7× slower in `grid`. Most of that time goes to Rune's damage planner, which tries to match moved content against the last frame (`damage::scroll`, 55% of `anim`'s CPU time in a profile). The other apps redraw whole frames, so leaving it off loses no comparable optimization. `retained-paint` is 5.7× faster in `list` and costs 9–12% in `grid` and `anim`. It is kept: it is a default, and a single binary has to serve every case. Building with Rune's full default feature set and `RUNE_WHOLE_FRAMES=1` (the debug switch that bypasses partial damage) gave similar numbers to the build used, with a 59 MiB binary instead of 47 MiB. Without `cpu-boot` Rune cannot fall back to its CPU painter (see below).

## How it runs

- **Platform.** On Linux, `rune::App` opens an X11 window. The harness removes `WAYLAND_DISPLAY`. Rune renders on the GPU through Vulkan. With `RUNE_GPU_LOG=1` it prints the adapter it picked. On xeon:

  ```
  rune: GPU "NVIDIA GeForce RTX 5070" (wgpu; Vulkan, DiscreteGpu, 0000:52:00.0): lowest power
  rune: a surface draws with wgpu Vulkan on NVIDIA GeForce RTX 5070
  ```

  `nvidia-smi` lists the process as a `C+G` client (73 MiB of GPU memory in `anim`), and the harness finds the NVIDIA driver mapped in it. Rune's CPU painter (`CpuPainter`) is not compiled in. That painter is Rune's `cpu-boot` feature, which draws the first frame on the CPU (`CpuFirst`) and stands in when no GPU is found. The app also sets `App::cpu_first(CpuFirst::Off)`, so the build stays on the GPU if `cpu-boot` is ever enabled. Every frame, the first one included, is drawn on the GPU.
- **Scale 1.** `main` sets `WINIT_X11_SCALE_FACTOR=1` before the event loop starts. Rune's X11 backend reads it in place of Xft/RandR DPI.
- **Window.** The window is 1280×800 at (0, 0) (`WindowOptions { position, resizable: false }`), titled `ui-bench rune <case>`, with the native frame. On X11 Rune keeps the native frame and draws none of its own, so there is no client-side titlebar. xeon's Xorg runs no window manager, so the window has no decorations. `xwininfo` on xeon reports 1280×800 at (0, 0) in every case. Rune's own command-line flags are switched off (`App::args(vec![])`): the app reads only the SPEC's.
- **Fonts.** `AppSpec::fonts` registers the two Geist variable fonts the SPEC names, and `families` makes `"Geist"` the sans family. Rune renders weights 600 and 700 from the variable font's `wght` axis. Unlike GPUI, it needs no static instances.
- **`ready`.** Printed at the end of the first `view` call: the element tree is built, and layout, paint and present have not happened yet. `checksum` is FNV-1a over the strings the state holds, in document order. Paragraph runs are hashed separately, as the harness's `texts()` lists them. `nodes` counts the elements the case builds, Rune `text` nodes included (a GPUI div with a string child is one node; here it is two).
- **`first_frame`: submitted for presentation.** The first frame's `poll` queues `Tx::after_presented`. On X11 Rune runs that callback on the event-loop turn after the frame was presented (`Presented(None)`): the frame was handed to the swapchain, which is the latest point observable on X11. `scale`, `width` and `height` are the `Cx::env().scale` and `Cx::window_size()` the first commit laid out with.
- **Frame callback: `AppSpec::poll`.** Rune calls `poll` at the start of every frame, before the frame's commit, layout and paint, so a state applied there is drawn in the same frame. Each call applies frame `k` and asks for the next frame. `done` is printed in the call after frame N-1's.
  - Paced (default): `Tx::wake_after(Duration::ZERO)`, Rune's documented way for a `poll` to keep a window drawing at the display's rate.
  - `--unthrottled`: see [Unthrottled frames](#unthrottled-frames).

  Every applied state is drawn by a frame before the next is applied. A shared flag is set when `poll` changes something and cleared by `App::on_frame_encoded` once a frame (`Drawn`, or `Unchanged` when its pixels were already on screen) has come. A `poll` that runs while the flag is set holds its state and applies nothing. The app prints the count of held polls to stderr when it finishes. In paced runs it is 0. In unthrottled `text`, `grid` and `anim` it is about one per frame: see below.
- **`startup`.** After `first_frame`, `poll` asks for one wake `--idle-ms` later (`Tx::wake_after`) and prints `done` from the `poll` that wake runs. Nothing is drawn in between: Rune draws nothing at rest (measured idle CPU 0–0.7% of a core).
- **SIGTERM.** The app installs no handler. Rune installs one only in debug builds that save hot-reload dev state, so SIGTERM takes the default action. Measured: 56–65 ms from `kill` to reaped.
- **`--shot PATH`.** Rune's own offscreen path: `App::headless_runtime` builds the same state, `view` and fonts at 1280×800, scale 1. Two `Runtime::frame` calls let the first `poll` apply frame 0 (`startup`: nothing) and draw it. `Renderer::render_runtime_to_offscreen` renders on `Gpu::headless()`, which picked the RTX 5070 through Vulkan on xeon, and `write_png` writes the file. No display is needed.

## Per-case mapping

Every element is `col()` (flex column), `row()` or `el()` (flex row), or `text()`/`rich()`. As in `bench.css`, sizes are border-box, and every rule that is `flex: none` in CSS is Rune's default (`flex-shrink: 0`). `flex: 1; min-height: 0` is `.grow(1.).min_h(0.)`. `overflow: hidden` is `.clip_soft(0.)` (a clip with no feathering). Borders use `.border_sides(..).border_layout()`, so a 1 px border takes layout room as in CSS.

| Case | Implementation |
| --- | --- |
| `startup` | One `view` builds the page. `.nav.active` and `.toggle.on` are plain conditionals. |
| `list` | One vertical `.scroll(ScrollSpec)` viewport keyed `"list"` holding all 10,000 `.row` elements, built once. Each frame `poll` calls `Tx::scroll_to_y("list", listScroll(k))` and `Tx::live_only()`: the scroll changes no state the view reads, so `view` never runs again. Rune itself skips layout and text shaping of rows far outside the viewport ("eager scroll culling", rows with a fixed height in a plain scroll container) while keeping them in the tree with their exact geometry. That is Rune's own behaviour for an unvirtualized list; the app does nothing to enable it. |
| `list-idiomatic` | The same viewport holding one `growth` column with `El::virtual_rows_key_with` (10,000 rows, 56 px estimate, which is exact). Keys are the row index written without allocating, and `virtual_rows_version(0)` tells Rune they never change. Only rows near the viewport are built, and scrolling remounts rows without running `view`. |
| `text` | `.doc` is a column whose width is bound to a `Live<f32>` with `El::live_width`. Each frame sets it to `textWidth(k)`, and Rune re-runs layout and re-breaks every paragraph without running `view`. Each paragraph is one `rich` text with a `Span` per bold (weight 700), italic or code (colour and background) run. Near the turns of the width curve `textWidth` repeats a width for a frame or two; that state changes nothing, so Rune draws nothing new for it (an `Unchanged` frame when paced). |
| `grid` | 41 rows of 16 cells. Each cell is one `text` element (`w 78`, `px 8`, right-aligned, `'tnum' 1`) with three `Live` bindings: `live_text` (its string), `live_fill` (`.up`/`.down` background) and `live_text_color`. Each frame applies `Grid::step` and sets only the touched cells' bindings; `view` runs once. `final` is recomputed from the app's own state. |
| `anim` | 1,000 cards at `absolute(0, 0)`, each moved by `live_offset([x, y])` and faded by `live_opacity`, both `Live` values set every frame; `view` runs once. |

**Idioms.** `Live` bindings with `Tx::live_only()` are Rune's documented way to drive high-frequency values without rebuilding the view (`examples/live-values`), and `virtual_rows` is its virtualized list. Both are used where the SPEC allows idioms. No case runs `view` after the first frame. This is the analog of Electron writing `scrollTop`, a style or a text node directly. I tried `El::cache()` on the card body in `anim`, as an analog of `will-change` (rasterize each card once and composite the texture): it was slower (58–60 fps against 72 unthrottled) and was dropped.

## Unthrottled frames

On Linux, `--unthrottled` uses Rune's public API only. macOS also needs a patch to Rune, described [below](#macos-patch).

- **No vsync.** `App::vsync(false)` configures the swapchain with `PresentMode::AutoNoVsync`, which resolves to `Immediate`, then `Mailbox`, then `Fifo`, whichever the surface supports first.
- **Next frame at once.** With vsync off, `Tx::wake_after(ZERO)` from `poll` still waits: Rune snaps poll-driven frames to the display's refresh grid on Linux, falling back to 60 Hz, so that a `poll` that keeps asking never spins the loop. Unthrottled runs were capped at 60 fps until this was changed. So with `--unthrottled` the app asks for the next frame a different way. `App::on_frame_encoded`, which Rune calls on the UI thread after each frame was encoded, submitted and presented, calls `AppHandle::wake()`. That wakes the event loop at once and runs `poll`, which applies the next state, and the changed state makes Rune draw the next frame without waiting for a refresh. When an applied state changes nothing (`text` near its turns), `poll` wakes itself the same way, since no frame will come to do it.
- **Polls held.** For live-only changes Rune runs that wake's `poll` outside a frame, then runs `poll` again at the start of the frame the change asked for. The second call finds the state not yet shown and holds it (see "Frame callback" above). So unthrottled `text`, `grid` and `anim` report about one held poll per frame, and none skips a state.

On Linux nothing in Rune is changed. On xeon, unthrottled `list-idiomatic`, `text` and `grid` reach 250–290 fps where paced runs hold 60. Unthrottled `list` (72 fps) and `anim` (69 fps) are bound by CPU time per frame (see "Measurement caveats").

### macOS patch

On macOS the public knobs are not enough. Measured on the M4 Max at 165 Hz, unthrottled `list-idiomatic`, `text` and `grid` stayed at 159–165 fps using 33–45% of a core. Two things pace frames there:

- **Display-link gate.** Every frame of a macOS window waits for a slot from the window's `CADisplayLink`/`CVDisplayLink`, one per display tick. `vsync(false)` only turns off `CAMetalLayer.displaySyncEnabled`, which Rune's own docs note.
- **Drawable pool.** According to GPUI's README, a composited `CAMetalLayer` hands out drawables at the refresh rate whether or not `displaySyncEnabled` is set. This was not measured separately for Rune; the patch avoids that wait the same way GPUI's does.

Rune has no public setting for either. `unthrottle.patch` changes two vendored crates, and every change is inert unless `RUNE_UNTHROTTLED=1`. The app sets that variable for itself on macOS when given `--unthrottled`; on Linux it never does.

- **`rune-host`.**
  - `DisplayLink::new` makes no display link, so the frame gate admits a frame as soon as one is asked for.
  - A visible, non-idle window's follow-up frame is requested at once (`request_redraw`), as with vsync off on Linux, instead of on the 60 Hz timer Rune falls back to without a display link.
- **`rune-gpu` (native Metal backend).** When a surface is configured with a vsync-off present mode, it gets an offscreen texture of the drawable's size and format.
  - Each non-transactional frame renders into that texture instead of waiting for a drawable.
  - At present time, if the drawable presented last is already on screen, the frame is copied into a fresh drawable (`nextDrawable`, a blit, `presentDrawable` on the frame's own command buffer). Otherwise the frame stays unshown.
  - A presented handler shows the newest unshown frame once the previous drawable reaches the screen. The copy runs on a global dispatch queue, because Core Animation holds the drawable's lock during the handler. So the window shows the newest finished frame at each refresh, and the last frame drawn always reaches the screen.
  - The layer drops `framebufferOnly` so the copy can write drawables.
  - Rune's own in-flight limit (`try_pace_surface`, at most `max_in_flight` frames on the GPU) still bounds the CPU.
  - Transactional frames (the first frame, live resize) take Rune's normal drawable path.
  - The extra cost is one 1280×800 copy per displayed frame.

`unthrottle.sh` stages the patched crates without touching `Cargo.toml` or `Cargo.lock`:

1. It runs `cargo vendor --locked`, which copies the locked sources with their workspace manifests resolved.
2. It keeps the crates from the pinned Rune git source and applies the patch.
3. It empties the patched crates' file checksums.
4. It writes `target/patched/config.toml`, a Cargo source replacement for `git+https://github.com/anomalyco/rune?rev=<rev>`.

The lockfile keeps the pinned git source, so `bench.ts` reports the same revision. To change the patch, edit copies of the vendored crates and regenerate it with `diff -ruN` (paths `a/<crate>/…`, `b/<crate>/…`).

Measured on the M4 Max (1 run × 120 frames each, valid checksums):

| case | fps (cpu % of a core) |
| --- | --- |
| `grid` | 565 fps at 102% of a core |
| `text` | 379 fps at 95% |
| `list-idiomatic` | 420 fps at 97% |

Before the patch these three cases ran at 159–165 fps.

## Style mirroring and known differences

All sizes, paddings, gaps, radii, colours, font sizes, weights and line heights from `bench.css` are set exactly. Where Rune differs from Chromium:

- **`text` margins.** Rune lays out these pages as flexbox, which does not collapse margins. In CSS, `.doc-p`'s 12 px bottom margin and `.doc-h`'s 16 px top margin collapse to 16 px. Here headings after the first get a 4 px top margin, so every gap matches CSS. The first heading keeps 16 px below `.doc`'s 24 px padding, which CSS does not collapse either.
- **Inline code background.** Rune paints a span background as a slightly rounded box balanced on the cap height. CSS paints a square box over the font's ascent and descent.
- **Group opacity.** `live_opacity` on a card fades the card and its label as one isolated layer, as CSS `opacity` does. Rune draws these layers itself (`layer-effects`).
- **Box shadow.** `0 2px 8px rgba(0,0,0,.35)` becomes `.shadow(2., 8., …)`. Rune's shadow is an analytic Gaussian with blur = 2σ, the CSS convention.
- **Text rendering.** Parley shapes and wraps the text. On Linux, glyphs are drawn with Rune's default `FontSmoothing::WindfoilChromium`: coverage computed on the GPU from glyph outlines, with Skia's text gamma. Line breaking and ellipsis (`.truncate()`) are Rune's own.
- **Scrollbars.** Rune's default scrollbars overlay the content (`ScrollBars::WhenScrolling`). None shows in a screenshot of the live window taken mid-scroll on xeon, which matches `scrollbar-width: none`.

Frame-0 shots of five pages (`list-idiomatic` matches `list` byte for byte) were compared with AidenKit's on xeon. Placed side by side, no layout difference shows. Pixels differing by more than 16 levels: 1% (`startup`), 3% (`list`), 4% (`text`, `anim`), 10% (`grid`). The `grid` difference is mostly state: AidenKit's shot shows the grid before `gridStep(0)`, and this one after it, as Electron's does. Live-window screenshots taken during runs (`import -window root` on the bench display) show the same pages scrolling, reflowing, ticking and moving.

## macOS

- **Backend.** Rune's native Metal backend draws.
- **Window.** `WINIT_X11_SCALE_FACTOR` is set on Linux only, so on macOS the window opens at (0, 0) on the main display at that display's scale.
- **Paced runs.** These use the display link as usual.
- **`--unthrottled`.** This adds `RUNE_UNTHROTTLED=1` for the patched build (see [macOS patch](#macos-patch)). Without the patch it would stay at the refresh rate.
- **Testing.** Only short smoke runs were made on the Mac (the numbers above). The window's pixels during unthrottled runs were not inspected.

## Measurement caveats

- **First launch.** The very first Rune run on xeon (an earlier build with Rune's default features) took 819 ms to the first frame and idled at 186 MiB. Every later run of that build took 188–207 ms and idled at 104 MiB. The cache that was cold is most likely the NVIDIA driver's shader cache: on proprietary NVIDIA drivers Rune relies on the driver's disk cache instead of its own pipeline cache. The harness's warmup run absorbs this, as it does for the other apps.
- **`list`.** In a profile of unthrottled `list`, most of the CPU time goes to `retained-paint`'s bookkeeping over all 76,670 elements (`keep::shift::replay`, `keep_begin`), not to layout or text. Rune documents that its eager scroll culling skips layout and shaping for off-screen rows.
- **`anim`.** In a profile of unthrottled `anim`, Rune's paint build over the 1,000 cards takes about 37% of the CPU time, and encoding their 1,000 isolated opacity layers about 16%.
