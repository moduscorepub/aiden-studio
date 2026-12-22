# ui-bench: GPUI

The six ui-bench cases (`../SPEC.md`) built with [GPUI](https://crates.io/crates/gpui), Zed's Rust UI framework. Each `bench.css` rule is mirrored with GPUI builder calls in `src/main.rs`. Data and checksums come from `../shared/data.rs`.

## Build and run

```sh
cd bench/perf/gpui
./unthrottle.sh
CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
DISPLAY=:93 target/release/ui-bench-gpui --case list --frames 60
```

`./unthrottle.sh` writes the patched GPUI crates into `target/patched/`, which `Cargo.toml`'s `[patch.crates-io]` points at (see [Unthrottled frames](#unthrottled-frames)). Every cargo command needs them, so run it first. It does nothing when they are up to date.

This package has its own `[workspace]`, `Cargo.lock` and `target/`. Its release profile is `opt-level = 3`, `lto = "thin"`, `codegen-units = 16`, which matches the root workspace. Profiles in Cargo config files outrank manifest profiles. On a machine whose `~/.cargo/config.toml` sets `[profile.release] lto = false` or `[build] incremental = true`, plain `cargo build --release` therefore drops thin LTO. The environment variables above take precedence over config files and restore the manifest profile.

macOS:

```sh
cd bench/perf/gpui
./unthrottle.sh
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer \
  CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
target/release/ui-bench-gpui --case list --frames 60
```

GPUI's Apple backend (`gpui_platform_apple`) precompiles its Metal shaders into a metallib at build time with `xcrun metal` / `xcrun metallib`, as a normal Zed build does, so launch includes no shader compilation. Command Line Tools have no Metal compiler; `DEVELOPER_DIR` points `xcrun` at Xcode, whose Metal toolchain (`xcodebuild -downloadComponent MetalToolchain`) must be installed. The `runtime_shaders` feature is not used. Without `DEVELOPER_DIR` (when `xcode-select -p` is Command Line Tools) the build fails in that script.

The build uses the repo's pinned nightly (`rust-toolchain.toml` at the root); GPUI 0.3.0 needs nothing newer. On Linux it needs the X11/xkbcommon/Vulkan development packages that GPUI's Linux backend uses. On xeon these were already installed, so nothing was added.

## Versions

| Crate | Version |
| --- | --- |
| `gpui` | 0.3.0 from crates.io (published 2026-12-09, latest), checksum `92c89216…c311035c` |
| `gpui_platform` | 0.3.0, `default-features = false`; Linux: feature `x11` only (no Wayland); macOS: feature `font-kit` (CoreText text; without it GPUI draws no text) |
| `gpui_platform_linux`, `gpui_renderer_wgpu` | 0.3.0 (Linux) |
| `gpui_platform_macos`, `gpui_platform_apple` | 0.3.0 (macOS: AppKit, Metal, CoreText via `font-kit`) |
| `wgpu` | 31.0.1 (Vulkan; Linux only) |
| `cosmic-text` / `swash` | 0.19.0 / 0.2.11 (shaping / rasterization; Linux only) |
| `taffy` | 0.16.1 (layout) |

All versions are pinned by `Cargo.lock`.

## How it runs

- **Platform.** `gpui_platform::application()` uses the X11 backend and renders through wgpu on Vulkan. Without a GPU driver (Xvfb), Vulkan runs on Mesa's software rasterizer.
- **Scale 1.** `main` sets `GPUI_X11_SCALE_FACTOR=1` before the platform starts. The X11 client reads this variable when it initializes, so the harness passes no environment.
- **Window.** The window is 1280×800 at (0, 0), titled `ui-bench gpui <case>`, with `is_resizable: false` and server-side decorations (no client chrome).
- **Inactive-window throttle off.** The window sets `inactive_frame_interval: None`. GPUI caps windows without focus at 30 fps. The X11 backend never takes focus itself, and Xvfb runs no window manager to give it focus, so without this setting every case would be capped at 30 fps. A focused window on a desktop never hits that cap, so turning it off removes a headless artifact without adding any speed-up. The thermal and low-power throttles keep their defaults.
- **Fonts.** The app registers Geist through `cx.text_system().add_fonts` and sets the family to `"Geist"` on `.app` (see "Fonts" below).
- **`ready`.** Printed at the end of the root view's first `render`: the element tree is built, and layout, paint and present have not happened yet. `checksum` is FNV-1a over the strings the view actually holds, in document order. Paragraph runs are hashed separately, as the harness's `texts()` lists them. `nodes` counts the divs the case builds; `text` paragraphs count as one node each.
- **`first_frame`: submitted for presentation.** GPUI draws the window once inside `open_window` but does not present that draw. The first platform frame request then runs `on_next_frame` callbacks, then presents (`Window::present` → wgpu `queue.present`). The first `render` registers an `on_next_frame` callback, and that callback spawns a foreground task. The task can only run after the frame request has returned, which means after the first frame was handed to the swapchain. The task prints `first_frame`. GPUI has no public hook after present, so this is the latest point the app can observe.
- **Frame callback.** The frame callback is `cx.on_next_frame`, the primitive that `Window::request_animation_frame` is built on. Each callback does three things:
  - schedules the next callback,
  - applies frame `k` from `data.rs`,
  - calls `cx.notify()`.

  GPUI runs next-frame callbacks at the start of a frame request and then draws and presents. Frame `k` is therefore drawn in the same frame whose callback applied it. Frame 0 is applied in the first callback after `first_frame`. `done` is printed in callback N, so the N intervals are the gaps between callbacks 0…N.
- **`startup`.** `done` is printed by a GPUI executor timer `--idle-ms` after `first_frame`.
- **SIGTERM.** GPUI installs no signal handlers, so SIGTERM takes the default action and the process ends at once. Measured: 15–55 ms from `kill` to reaped.
- **`--shot`: unsupported.** The app exits with code 3. GPUI's only capture API, `Window::render_to_image`, exists only with the `test-support` feature and is implemented only by the test platform, not by the X11 window.
- **`--unthrottled`.** `main` sets `GPUI_UNTHROTTLED=1` before the platform starts. Our patch to GPUI then requests each frame as soon as the previous one was presented and presents without waiting for vblank. See [Unthrottled frames](#unthrottled-frames).

## Per-case mapping

The views are built from GPUI `div()`s. As in CSS, display is block unless a rule says flex, and sizes are border-box (GPUI's model; `bench.css` sets `* { box-sizing: border-box }`).

| Case | Implementation |
| --- | --- |
| `startup` | One view with the page as nested divs. The `.nav.active`, `.toggle.on` and `.up`/`.down` modifiers are applied with `.when(…)`. |
| `list` | One `div().id("list").overflow_y_scroll().track_scroll(&ScrollHandle)` holding all 10,000 `.row` divs, with no virtualization. Each frame calls `ScrollHandle::set_offset(0, -listScroll(k))` and notifies, and GPUI rebuilds and lays out the whole tree, as it does for any notified view. |
| `list-idiomatic` | `uniform_list` over the 10,000 rows, built by `cx.processor`. Only visible rows are built each frame. Each frame sets the offset on its `UniformListScrollHandle` (`base_handle.set_offset`). |
| `text` | `.doc-scroll` (block, overflow hidden) wraps a block `.doc` whose `w` is `textWidth(k)`. Each paragraph is one `StyledText` with `with_highlights` ranges: `.bold` is weight 700, `.italic` is `FontStyle::Italic`, `.code` sets background and color. Headings and paragraphs are block divs with the CSS margins. Taffy's block layout collapses adjacent margins as CSS does: the 12 px paragraph margin and the 16 px heading margin give a 16 px gap. This was verified on screen. |
| `grid` | 41 flex rows of 16 cells (`.cell` has `w 78`, `px 8`, `text_right`), with `font_features(tnum)` on `.grid`. Each frame applies `Grid::step` and rewrites only the touched cells' strings and directions, then notifies. GPUI re-renders the view, as it normally does after `cx.notify()`. `final` is recomputed from the app's own state. |
| `anim` | 1,000 `absolute()` cards positioned with `left`/`top` and `opacity` from `animPose(i, k)`, since GPUI has no transforms on divs. |

**Idioms.** The app uses `uniform_list` (only in `list-idiomatic`, as the SPEC allows) and `SharedString` for every string, so a rebuild clones a reference count rather than the text. I tried cached views (`AnyView::cached`) and dropped them: GPUI reuses a cached subtree only when its bounds, content mask and text style are unchanged. Scrolling, reflowing, moving cards, and updating 160 cells spread over nearly every grid row (each row is untouched in a frame with probability ≈ 1.7%) change those keys every frame, so no case would ever hit the cache.

## Style mirroring and known differences

All sizes, paddings, gaps, radii, colors, font sizes, weights and line heights from `bench.css` are set exactly. The places where GPUI cannot reproduce Chromium's pixels exactly:

- **Font weights 600 and 700 use static instances (`fonts/`).** GPUI on Linux (cosmic-text text system in `gpui_renderer_wgpu`) treats a variable font as a single face at its default `wght` (400). It matches faces by their stored weight, and its rasterizer sets no variation coordinates. With only `GeistVariable.ttf`, every semibold and bold run would render at 400. The app therefore registers the two variable fonts the SPEC names, plus `Geist-SemiBold.ttf` and `Geist-Bold.ttf`. These are cut from `GeistVariable.ttf` at `wght=600` and `wght=700` with fontTools 4.67.0 (`fonts/make-instances.sh`), so the outlines match what a variable-font renderer draws at those weights. Geist is under the OFL with no reserved font name; the license is in `fonts/Geist-OFL.txt`. Italic is only used at weight 400, which is the italic variable font's default.
- **Group opacity.** CSS `opacity` composites the whole card (background, shadow, label) as a group. GPUI's `opacity` multiplies each primitive's alpha. Where the label overlaps the card background, GPUI's result is slightly different: the faded background shows through the faded text.
- **Box shadow.** `0 2px 8px rgba(0,0,0,.35)` becomes `BoxShadow { offset (0, 2), blur_radius 8, color hsla(0,0,0,.35) }`. GPUI's analytic blurred rounded rectangle is not Chromium's Gaussian blur. GPUI's own Tailwind helpers map CSS blur radii 1:1 in the same way.
- **Inline code background.** GPUI paints a highlight's background over the full line height (20 px). CSS paints an inline span's background over its content area (font ascent plus descent, slightly less).
- **Text rendering.** Glyphs are shaped by cosmic-text and rasterized by swash, with hinting and subpixel AA, versus Skia in Chromium. Line breaking and ellipsis (`truncate()` = `overflow_hidden` + `whitespace_nowrap` + `text_ellipsis`) are GPUI's own.
- **Sub-pixel positions.** Cards sit at fractional `left`/`top`, which GPUI paints at fractional positions. Chromium composites `translate` layers instead.
- **Scrollbars.** GPUI's scrolling divs and `uniform_list` draw no scrollbar, which matches `scrollbar-width: none`.

## macOS

- **Platform.** `gpui_platform::application()` uses the macOS backend: AppKit windows, Metal rendering with precompiled shaders, CoreText shaping and rasterization (`font-kit`), and frames from the view's `CADisplayLink` at the display's refresh. That is macOS 14 and later; older systems use a shared `CVDisplayLink`.
- **Activation.** `main` calls `cx.activate(true)` (`activateIgnoringOtherApps`) before opening the window, so the app launched from a terminal is frontmost. `inactive_frame_interval: None` stays, so the inactive-window cap can never apply.
- **Scale and window.** No scale override (`GPUI_X11_SCALE_FACTOR` is set on Linux only): the window opens at (0, 0) on the main display and takes its scale. The bounds are the content rect; AppKit keeps the window below the menu bar. `first_frame` reports `window.scale_factor()` and `window.viewport_size()`.
- **`first_frame`.** The same mechanism as on X11: printed by a task spawned from the first `on_next_frame` callback, after that frame request presented.
- **Fonts.** The app registers the same four files with CoreText's text system. GPUI has no capture path, so the macOS glyphs (and whether CoreText would have rendered 600/700 from the variable font alone) have not been compared with the other apps.
- **`--shot`.** Unsupported as on Linux (exit 3).
- **`--unthrottled`.** Supported, see [Unthrottled frames](#unthrottled-frames).
- **Frame drops.** Even light cases (`text`, `grid`, `anim`) miss some refreshes on the M4 Max at 165 Hz: callback gaps alternate ~6 ms and ~12 ms, giving 120–150 fps over 60 frames. `list` (63,000 divs rebuilt per frame) runs at ~10–14 fps.

## Unthrottled frames

GPUI has no public setting, environment variable or window option that turns off its frame pacing. On X11 it requests frames from its own timer at the display mode's refresh rate and presents with wgpu's `Fifo` mode. On macOS a `CADisplayLink` requests frames, and `CAMetalLayer` hands out its three drawables at the refresh rate. To make `--unthrottled` work, ui-bench patches GPUI. The patch is ours, not upstream's.

`unthrottle.patch` changes three of GPUI 0.3.0's crates. `unthrottle.sh` takes their crates.io sources, checks them against their crates.io checksums (listed in the script; `Cargo.lock` recorded them before the patch), applies the patch and writes the result to `target/patched/`. `Cargo.toml`'s `[patch.crates-io]` builds GPUI with these copies. Every change takes effect only when `GPUI_UNTHROTTLED=1` is set; without it, the patched crates behave exactly like crates.io's. The bench app sets the variable for itself when it is given `--unthrottled`.

- **`gpui_platform_linux` (X11).** The window's refresh timer requests the next frame immediately, not at the next refresh, while the window keeps drawing. A refresh that draws nothing falls back to the normal interval, so an idle window does not spin. The window records whether it drew since the timer last asked.
- **`gpui_renderer_wgpu`.** The surface is configured with present mode `Immediate`, or `Mailbox` if `Immediate` is unavailable, instead of `Fifo`. It prints the chosen mode to stderr (`present mode Some(Immediate)` on xeon's RTX 5070). The renderer's frame latency of 2 still applies, so the CPU waits for the GPU once two frames are queued.
- **`gpui_platform_apple` (macOS).**
  - **Frame requests.** The `CADisplayLink` stays paused. Each frame is requested from a block on the main dispatch queue. That block queues the next one as soon as the frame returns, for as long as GPUI keeps the link running (it pauses the link after a tick that neither drew nor asked for another frame). Each tick runs in its own autorelease pool, because the main run loop never goes idle to drain its own.
  - **Presentation.** A composited `CAMetalLayer` hands out drawables only at the refresh rate, whether or not `displaySyncEnabled` is set. Each frame is therefore rendered in full into an offscreen texture of the drawable's size and format. When the previously presented drawable is on screen, the newest frame is copied into a drawable and presented. Like a mailbox swap chain, the window shows the newest finished frame at each refresh, and the last frame drawn always reaches the screen. This needs `framebufferOnly = NO` on the layer. `displaySyncEnabled` is also set to `NO`. At most three frames are in flight on the GPU, as with the layer's three drawables.
  - **Cost.** The extra copy is one 1280×800 BGRA blit per displayed frame. Frames that are never displayed are still rendered.
  - **Scope.** Only the macOS 14+ `CADisplayLink` path is patched. The older `CVDisplayLink` path (in `gpui_platform_macos`) still paces frames.

Each crate's `Cargo.toml` also gets an empty `[workspace]` table: `gpui_platform_apple`'s build script runs `cargo metadata`, which would otherwise attach the copy to the repo's root workspace.

To change the patch, edit pristine copies of the crates and regenerate it with `git diff --no-index --src-prefix= --dst-prefix= <pristine> <edited> > unthrottle.patch` (paths are `<crate>-<version>/...`).

## Measurement caveats

- **Xvfb only: 62.5 Hz pacing.** Xvfb reports its RandR mode with a dot clock of 0. GPUI's X11 backend then falls back to a fixed 16 ms refresh timer (62.5 Hz) instead of the mode's rate, so on Xvfb vsync-bound GPUI cases report 62.5 fps where a 60 Hz framework reports 60. On a real display with a proper mode, GPUI paces at that mode's rate.
- **Xvfb only: software Vulkan.** Under Xvfb, Mesa has no DRI3 (it warns on stderr). Each present then copies the frame into the X server, and that copy (`_copy_from_iter` in the kernel) dominated `grid` and `anim` profiles. This cost belongs to the software stack, not to GPUI.
- **`list`.** GPUI is immediate-mode: a notified view rebuilds, lays out, prepaints and paints every element, including off-screen ones. A profile of `list` is dominated by GPUI element and text-line work across all ~63,000 divs (`paint_lines`, `request_layout`, `prepaint`, taffy). This cost is inherent to running GPUI without virtualization, which `list` requires.
