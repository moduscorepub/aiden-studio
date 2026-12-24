# aiden native command runner — the source of truth for workspace commands.
# `just` or `just --list` shows every recipe; `just <recipe>` runs one.

set shell := ["bash", "-euo", "pipefail", "-c"]

# List available recipes.
default:
    @just --list

# ---------------------------------------------------------------------------
# Assets
# ---------------------------------------------------------------------------

# What the crates' tests and Aiden's scenarios read (tools/oracle/native: svg-gfx's Chrome
# references).
test_assets := "lib app tools/oracle/native"

# Test fixtures, reference images and the docs' figures live on cdn.aiden.rbc.com by SHA-256, not in
# Git: tools/assets/manifest.tsv names them, .gitignore keeps them out. Builds need none of them
# (what they embed stays in Git); recipes that compile tests, play scenarios or build the docs
# depend on this, which only hashes the files when every one is in place.
# Fetch the assets missing or changed under the given paths (default: all), e.g. `just assets docs`.
[group('assets')]
assets *prefixes:
    python3 tools/assets/assets.py fetch {{ prefixes }}

# Add or change an asset: write the file, `python3 tools/assets/assets.py record PATH...`, upload,
# then commit tools/assets/manifest.tsv. Needs the `aiden-cdn` rclone remote (R2 write access).
# Upload the recorded assets cdn.aiden.rbc.com lacks.
[group('assets')]
assets-upload:
    python3 tools/assets/assets.py upload

# ---------------------------------------------------------------------------
# Format & lint
# ---------------------------------------------------------------------------

# Every workspace member's Rust file on disk, tracked or new; rustfmt.toml's `ignore` skips
# fixtures and generated tables.
rust_sources := "git ls-files -co --exclude-standard -- 'lib/*.rs' 'app/*.rs' 'sdk/rust/*.rs' | grep -vxFf <(git ls-files -d)"

# rustfmt over batches of `rust_sources` on every core, each file on its own (`skip_children`:
# a file's `mod` children are in the list too). `cargo fmt` runs one rustfmt per crate root, in
# turn, on one core: 67 s against 5 s.
rustfmt := "xargs -P " + num_cpus() + " -n 32 rustfmt --config skip_children=true"

# Format every Rust source in place (hard tabs, see rustfmt.toml).
[group('format & lint')]
fmt:
    {{ rust_sources }} | {{ rustfmt }}

# Check formatting without writing (CI gate).
[group('format & lint')]
fmt-check:
    #!/usr/bin/env bash
    set -euo pipefail
    # The parallel pass only names the files that would change: diffs from
    # concurrent rustfmts would interleave. Parse errors are on stderr already.
    if ! files=$({{ rust_sources }} | {{ rustfmt }} --check -l); then
        if [[ -n $files ]]; then xargs rustfmt --check --config skip_children=true <<<"$files"; fi
        exit 1
    fi

# Shares ./target: clippy and check/build artifacts coexist without rebuilds;
# a separate target dir would only re-check every dependency.
# Lint with clippy.
[group('format & lint')]
clippy: (assets test_assets)
    cargo clippy --workspace --all-targets --locked

# Lint changed packages and their dependents, e.g. `just clippy-changed origin/main`.
[group('format & lint')]
clippy-changed base="HEAD": (_changed "clippy" base)

# Check Rust formatting and run clippy (CI's gate). `bun run lint` covers the
# SDK's TypeScript and the stylesheets.
[group('format & lint')]
lint: fmt-check clippy

# ---------------------------------------------------------------------------
# Build & check
# ---------------------------------------------------------------------------

# Typecheck the whole workspace.
[group('build & check')]
check: (assets test_assets)
    cargo check --workspace --all-targets --locked

# Lint the workspace for Windows (x86_64-pc-windows-msvc) without a Windows toolchain.
[group('build & check')]
check-windows: (assets test_assets)
    cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-msvc

# Lint the workspace for macOS (aarch64-apple-darwin) from any host (off a Mac: the macOS SDK at $SDKROOT or $AIDEN_MACOS_SDK, clang and llvm-ar).
[group('build & check')]
check-macos: (assets test_assets)
    #!/usr/bin/env bash
    set -euo pipefail
    # On the target itself this is `just clippy`: a --target build would keep
    # its own directory under target/ and check every dependency again.
    if [[ $(uname -s) == Darwin && $(uname -m) == arm64 ]]; then
        exec cargo clippy --workspace --all-targets --locked
    fi
    exec "{{ just_executable() }}" _cross-macos "clippy --workspace --all-targets --locked"

# Run a cargo command for aarch64-apple-darwin off a Mac.
[private]
_cross-macos command:
    #!/usr/bin/env bash
    set -euo pipefail
    sdk=${SDKROOT:-${AIDEN_MACOS_SDK:-}}
    if [[ -z $sdk || ! -d $sdk ]]; then
        echo "set SDKROOT or AIDEN_MACOS_SDK to a macOS SDK (tools/build/package-aiden.sh pins the one CI uses)" >&2
        exit 1
    fi
    # Debian and Ubuntu link only some of LLVM's tools into /usr/bin.
    command -v llvm-config >/dev/null && PATH=$PATH:$(llvm-config --bindir)
    ld=$(command -v ld64.lld) || { echo "no ld64.lld on PATH (LLVM's lld)" >&2; exit 1; }
    rustup target add aarch64-apple-darwin
    # As package-aiden.sh's macOS legs: the C and C++ the build scripts hold
    # (ring, zstd-sys, Luau, ...) compile with clang for the target, cc-rs
    # takes the SDK from SDKROOT instead of asking xcrun for it, and clang
    # links with ld64.lld, passing it `-platform_version` for that linker
    # version.
    export SDKROOT=$sdk CC_aarch64_apple_darwin=clang CXX_aarch64_apple_darwin=clang++ AR_aarch64_apple_darwin=llvm-ar
    export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=clang
    export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="-Clink-arg=--target=aarch64-apple-darwin -Clink-arg=-mlinker-version=907 -Clink-arg=--ld-path=$ld"
    cargo {{ command }} --target aarch64-apple-darwin

# Typecheck Aiden's Linux (Wayland and X11) client from any host (C deps need a Linux C toolchain: see tools/linux).
[group('build & check')]
check-linux: (assets test_assets)
    cargo check -p aiden-platform -p aiden-gfx -p aiden-window -p aiden --all-targets --target x86_64-unknown-linux-gnu

# Build Aiden in a Linux container, shoot goldens headless and a two-tab window on a headless Weston, then check the X11 client on Xvfb + Openbox (PASS/FAIL in x11-checks.txt), into target/linux-verify. Options: --wayland-only, --x11-only, OUT_DIR.
[group('build & check')]
linux-verify *args: (assets test_assets)
    tools/linux/verify.sh {{ args }}

# Typecheck a single crate, e.g. `just check-pkg aiden`.
[group('build & check')]
check-pkg pkg: (assets test_assets)
    cargo check -p {{ pkg }} --all-targets --locked

# Report lib/app boundary violations (lib/ crates depending on app/ ones, app names in lib/ sources). Options: --strict, --json.
[group('build & check')]
boundary *args:
    uv run tools/engine-boundary.py {{ args }}

# ---------------------------------------------------------------------------
# Test
# ---------------------------------------------------------------------------

# Run every workspace test (nextest + doctests).
[group('test')]
test: (assets test_assets) && doctest
    # --tests keeps unit and integration tests without linking ordinary examples
    # (including Aiden's remote_bench). Clippy checks them with --all-targets.
    cargo nextest run --workspace --tests --locked --no-tests=pass

# Proc macros' tests are left out: they build for the host, not for macOS.
# Cross-build the workspace's macOS tests into a nextest archive, off a Mac (needs what check-macos does, and lld).
[group('test')]
archive-macos-tests archive: (assets test_assets) (_cross-macos "nextest archive --workspace --tests --locked -E 'platform(target)' --archive-file " + quote(archive))

# Run tests for a single crate, e.g. `just test-pkg aiden-term`.
[group('test')]
test-pkg pkg: (assets test_assets) && (doctest pkg)
    cargo nextest run -p {{ pkg }} --tests --locked --no-tests=pass

# Exercise the renderer and shader compiler on native Windows.
[windows]
[group('test')]
test-windows-gpu:
    # Git Bash on Windows does not guarantee a python3.exe on PATH.
    python3() { uv run --no-project python "$@"; }; export -f python3; just assets lib tools/oracle/native
    # Compile shared FXC stages once before separate test processes start drawing.
    export AIDEN_GPU_API=d3d11 AIDEN_GFX_TEST_SHADER_CACHE="$(pwd -W)/target/test-shaders"; \
        cargo nextest run --profile ci -p aiden-gfx -p aiden-svg-gfx --tests --locked --success-output final -E 'test(=renderer::tests::every_renderer_pipeline_builds_on_the_active_backend)' && \
        cargo nextest run --profile ci -p aiden-gfx -p aiden-svg-gfx --tests --locked -E 'not test(=renderer::tests::every_renderer_pipeline_builds_on_the_active_backend)'

# Run nextest and doctests for changed packages and their dependents, against HEAD by default.
[group('test')]
test-changed base="HEAD": (_changed "test" base)

[private]
[positional-arguments]
_changed mode base:
    #!/usr/bin/env bash
    set -euo pipefail
    mode=$1 base=$2
    selected=$(uv run tools/build/changed-packages.py "$base")
    if [[ -z $selected ]]; then
        printf 'No workspace changes since %s.\n' "$base"
        exit 0
    fi
    if [[ $selected == all ]]; then
        exec "{{ just_executable() }}" "$mode"
    fi
    "{{ just_executable() }}" assets {{ test_assets }}

    packages=()
    flags=()
    while IFS= read -r pkg; do
        packages+=("$pkg")
        flags+=(-p "$pkg")
    done <<< "$selected"
    printf 'Affected packages: %s\n' "${packages[*]}"
    if [[ $mode == clippy ]]; then
        exec cargo clippy "${flags[@]}" --all-targets --locked
    fi
    cargo nextest run "${flags[@]}" --tests --locked --no-tests=pass
    exec "{{ just_executable() }}" doctest "${packages[@]}"

# Fuzz Rust patch decoding or generation with ASan (apply, roundtrip).
[group('test')]
fuzz-hpatch-rust target="apply" seconds="60":
    mkdir -p lib/hpatch/fuzz/corpus/{{ target }}
    ASAN_OPTIONS="${ASAN_OPTIONS:-}:allocator_may_return_null=1" cango fuzz run {{ target }} --fuzz-dir lib/hpatch/fuzz lib/hpatch/fuzz/corpus/{{ target }} lib/hpatch/fuzz/seeds/{{ target }} -- -max_total_time={{ seconds }} -timeout=10 -rss_limit_mb=2048 -max_len=1048576

# Run the Aiden Surface Protocol SDKs' suites (sdk/{rust,python,go,typescript}).
[group('test')]
sdk-test: (test-pkg "aiden-sdk")
    cd sdk/python && uv run pytest -q
    cd sdk/go/aiden && go test ./...
    cd sdk/typescript && bun test

# Doctests, which nextest skips. cargo rejects `--doc` for a selection without
# library targets, so bin-only selections run none.
[private]
[positional-arguments]
doctest *packages:
    #!/usr/bin/env bash
    set -euo pipefail
    if (( $# == 0 )); then
        exec cargo test --doc --workspace --locked
    fi
    selected=$(cargo metadata --no-deps --format-version 1 --locked | jq -r --args \
        '$ARGS.positional as $packages | .packages[] | select(any(.targets[]; .doctest)) |
         .name | select(. as $name | $packages | index($name))' "$@")
    if [[ -z $selected ]]; then exit 0; fi
    set --
    while IFS= read -r pkg; do set -- "$@" -p "$pkg"; done <<< "$selected"
    exec cargo test --doc "$@" --locked

# ---------------------------------------------------------------------------
# Clawdi
# ---------------------------------------------------------------------------

# Render Clawdi's goldens (app/aiden-clawdi/goldens/<name>.txt; all without scenarios) into
# `CLAWDI_SHOT_OUT` (default target/shots/clawdi), e.g. `just clawdi-shots pet-agents`.
[group('clawdi')]
clawdi-shots *scenarios:
    cargo run -p aiden-clawdi --locked --example goldens -- shot {{ scenarios }} --out {{ absolute_path(env("CLAWDI_SHOT_OUT", "target/shots/clawdi")) }}

# Preview a reaction on the running desktop pet from a Aiden pane. No arguments plays the reel.
[group('clawdi')]
[positional-arguments]
clawdi-demo *args:
    aiden ctl clawdi demo "${@:-all}"

# ---------------------------------------------------------------------------
# Aiden
# ---------------------------------------------------------------------------

# What a release build of Aiden adds to a dev one: Luau's native code generator for plugins
# (`luau-jit`), as tools/build/package-aiden.sh ships it.
aiden_release := "--release --locked --features luau-jit"

# Extra flags pass through, e.g. `just aiden . --control 0` for the automation endpoint.
# Open Aiden, the multiplexing terminal, with one tab in `dir` (default: the cwd).
[group('aiden')]
aiden dir=invocation_directory() *flags:
    cargo run -p aiden {{ aiden_release }} -- {{ dir }} {{ flags }}

# Build Aiden (release, the menu bar icon's `aiden-tray` as its helper app) as a dev bundle and install
# it as /Applications/Aiden Studio.app, replacing the one there, then restart a running Aiden into it (`aiden
# restart`: every window opens again, and the session daemon becomes the new build in place, every
# program running on). Signed as `MACOS_SIGN_IDENTITY`, default your `Apple Development`
# certificate (`security find-identity -v -p codesigning`): macOS keys privacy grants
# (Accessibility, Screen Recording, …) and keychain access to a signer, which outlives a rebuild,
# but to an ad-hoc signature's hash, which does not.
# `MACOS_SIGN_IDENTITY=-` signs ad hoc (secrets then live in files, not the keychain). It carries no
# build commit, so it never updates itself from artifactory.rbc.com/artifactory/aiden-release.
# `just aiden-install prebuilt` skips the build and installs the binaries already in the target dir.
[group('aiden')]
[macos]
aiden-install prebuilt="": (_aiden-bundle-install prebuilt)
    "/Applications/Aiden Studio.app/Contents/MacOS/aiden" restart

# `aiden-install` without the restart: a running Aiden keeps the build it has until you restart it
# yourself (`aiden restart`), or quit and reopen it.
[group('aiden')]
[macos]
aiden-install-defer prebuilt="": (_aiden-bundle-install prebuilt)

# Build, sign and install /Applications/Aiden Studio.app; shared by `aiden-install` and `aiden-install-defer`.
# `prebuilt` set to `prebuilt` installs the binaries already in the target dir, with no `cargo build`.
[private]
[macos]
_aiden-bundle-install prebuilt="":
    #!/usr/bin/env bash
    set -euo pipefail
    release=${CARGO_TARGET_DIR:-target}/release
    if [ "{{ prebuilt }}" != prebuilt ]; then
        cargo build -p aiden -p aiden-tray {{ aiden_release }}
    fi
    for binary in aiden aiden-tray; do
        if [ ! -x "$release/$binary" ]; then
            echo "no $release/$binary: build it first or drop the 'prebuilt' argument" >&2
            exit 1
        fi
    done
    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    "$release/aiden" bundle --helper "$release/aiden-tray" --out "$stage"
    # The bundler names the app as the menu bar does: Aiden.
    app="$stage/Aiden Studio.app"
    mv "$stage/Aiden.app" "$app"
    codesign --force --deep --sign "${MACOS_SIGN_IDENTITY:-Apple Development}" \
        --entitlements app/aiden/assets/macos-entitlements.plist "$app"
    rm -rf "/Applications/Aiden Studio.app"
    ditto "$app" "/Applications/Aiden Studio.app"
    echo "installed /Applications/Aiden Studio.app"

# Scenarios (app/aiden/goldens/<name>.txt) default to a standard set; shells start in `AIDEN_SHOT_DIR`
# (default: the cwd), captures go to `AIDEN_SHOT_OUT` (default: target/shots/aiden), e.g.
# `just aiden-shots split find --theme dark`.
[group('aiden')]
aiden-shots *scenarios: (assets test_assets)
    cargo run -p aiden --locked -- shot {{ scenarios }} --dir {{ env("AIDEN_SHOT_DIR", invocation_directory()) }} --out {{ absolute_path(env("AIDEN_SHOT_OUT", "target/shots/aiden")) }}

# Smoke an existing Aiden binary or unpacked package through fresh launch and session restore. Optional arguments: PACKAGE [LOG_DIRECTORY].
[group('aiden')]
[positional-arguments]
smoke *args:
    bun tools/smoke/launch.ts "$@"

# Render the DevTools goldens (lib/devtools/goldens/<name>.txt; all without scenarios) with Aiden into
# `DEVTOOLS_SHOT_OUT` (default target/shots/devtools), e.g. `just devtools-shots devtools-elements`.
[group('aiden')]
devtools-shots *scenarios:
    cargo run -p aiden --locked -- shot {{ if scenarios == "" { "lib/devtools/goldens" } else { replace_regex(scenarios, '(\S+)', 'lib/devtools/goldens/${1}.txt') } }} --dir {{ env("AIDEN_SHOT_DIR", invocation_directory()) }} --out {{ absolute_path(env("DEVTOOLS_SHOT_OUT", "target/shots/devtools")) }}

# Touch audit of Aiden's goldens on an iPhone (390×844 at 3×, the phone shell): every shot gets
# `<shot>.touch.png` outlining covered, cut-off, tiny and invisible controls, colliding and tiny text;
# `target/audit/aiden-phone/touch.txt` ranks them. No scenarios: every golden, e.g.
# `just aiden-audit git-diff files-git --jobs 4`.
[group('aiden')]
aiden-audit *scenarios: (assets test_assets)
    cargo run -p aiden {{ aiden_release }} -- audit --size 390x844@3 --theme dark --prelude app/aiden/audit/phone.txt --dir {{ env("AIDEN_SHOT_DIR", invocation_directory()) }} --out {{ absolute_path("target/audit/aiden-phone") }} {{ scenarios }}

# Benchmark Aiden's VT core (aiden-term's `examples/bench.rs`) against Ghostty's `ghostty-bench` over
# the same generated corpora: MB/s per corpus and Aiden's ratio (tools/aiden/vt-bench.ts; Ghostty
# checkout in `GHOSTTY_SRC`, default /work/ghostty), e.g. `just aiden-vt-bench --corpus ascii --save base`.
[group('aiden')]
aiden-vt-bench *args:
    cargo build --release --locked -p aiden-term --features bench --example bench
    bun tools/aiden/vt-bench.ts {{ args }}

# Benchmark Aiden against Ghostty, kitty and iTerm2 as apps (`--apps ghostty,kitty,iterm2` picks
# them), each in a window on the same grid: CPU and GPU time while the vt-bench corpora stream in
# (`stream`), and over one omp turn with omp's ANSI renderer in each and the Aiden Surface Protocol
# in Aiden, with the bytes omp sent and read (`omp`). iTerm2 must not be running: its preferences
# are set aside and put back. See tools/aiden/window-bench.ts, e.g.
# `just aiden-window-bench stream --corpus ascii,gitlog --apps kitty`.
[group('aiden')]
aiden-window-bench scenario *args:
    cargo build -p aiden {{ aiden_release }}
    bun tools/aiden/window-bench.ts {{ scenario }} {{ args }}

# Film Aiden and Ghostty side by side running `time cat` on the same `mixed` corpus at once, on the
# second display (tools/aiden/race-video.ts), e.g. `just aiden-race-video --size 64`.
[group('aiden')]
aiden-race-video *args:
    cargo build -p aiden {{ aiden_release }}
    bun tools/aiden/race-video.ts {{ args }}

# Film a time-lapse of real omp sessions answering side by side in Aiden: record each session file's
# last turn, then film them (tools/aiden/timelapse-video.ts), e.g.
# `just aiden-timelapse-video record ~/.omp/agent/sessions/…/a.jsonl …/b.jsonl`, then
# `just aiden-timelapse-video film --seconds 16`.
[group('aiden')]
aiden-timelapse-video *args:
    cargo build -p aiden {{ aiden_release }}
    bun tools/aiden/timelapse-video.ts {{ args }}

# Film Aiden's feature showcase: one fix followed from omp's TUI to a pushed tag, in takes scripted
# on a beat grid and cut as lit slabs to a score made from the same beats
# (lib/film/examples/launch-video/film.lua), e.g. `just aiden-showcase-video`, a quick look with
# `just aiden-showcase-video --draft`, or one take laid out flat: `just aiden-showcase-video take agent --sheet`.
[group('aiden')]
aiden-showcase-video *args:
    cargo build -p aiden {{ aiden_release }}
    target/release/aiden film --run lib/film/examples/launch-video/film.lua {{ args }}

# Fuzz editing Markdown in Rendered mode on a headless Aiden (debug build): random typing, editing
# keys, clicks and Source/Rendered switches; every panic, hang or crash is minimized into a
# replayable scenario under target/md-fuzz (tools/aiden/md-fuzz.ts), e.g.
# `just aiden-md-fuzz --sessions 200 --seed 1` or `just aiden-md-fuzz --replay target/md-fuzz/<file>.txt`.
[group('aiden')]
aiden-md-fuzz *args:
    cargo build -p aiden --locked
    bun tools/aiden/md-fuzz.ts {{ args }}

# Serve the Aiden plugin SDK docs (docs, an mdBook) with live reload.
[group('aiden')]
aiden-sdk-docs: (assets "docs")
    mdbook serve docs

# Render TSP views written as HTML + CSS, or `.tsp` transcripts, exactly as Aiden draws them, to
# light and dark PNGs (`just aiden-render --help` for the input language).
[group('aiden')]
aiden-render *args:
    cargo run -p aiden-surface --example surface-render --locked -- {{ args }}

# Re-render the SDK book's figures, docs/figures/*.{html,tsp} → docs/src/figures/*.png
# (all of them, or the given sources).
[group('aiden')]
aiden-sdk-figures *files:
    #!/usr/bin/env bash
    set -euo pipefail
    shopt -s nullglob
    files=({{ files }})
    [ ${#files[@]} -gt 0 ] || files=(docs/figures/*.html docs/figures/*.tsp)
    cargo run -p aiden-surface --example surface-render --locked -- --out docs/src/figures "${files[@]}"

# Build the published Aiden plugin SDK site (aiden-docs.rbc.com/, deployed by the platform
# repo's `deploy/publish.py docs`) into `out`: the docs mdBook with each page's Markdown beside its HTML
# (`<page>.md`, for agents).
[group('aiden')]
aiden-sdk-site out="target/aiden-sdk-site": (assets "docs")
    #!/usr/bin/env bash
    set -euo pipefail
    out={{ quote(absolute_path(out)) }}
    book=$(mktemp -d)
    trap 'rm -rf "$book"' EXIT
    mdbook build docs --dest-dir "$book"
    rm -rf "$out"
    mkdir -p "$out"
    cp -R "$book/html/." "$book/markdown/." "$out/"

# Re-vendor omp's built-in themes into app/aiden/themes/omp.json from the pi checkout
# (`OMP_SRC`, default /work/pi).
[group('aiden')]
aiden-omp-themes:
    bun tools/aiden/omp-themes.ts

# Re-import the file and folder icons (lib/icons/svg/mi-*.svg and the names they go by,
# lib/icons/src/files/table.rs) from a VS Code icon theme extension (default: the newest
# Celestial Icons in ~/.vscode/extensions) and VS Code's built-in language associations.
[group('housekeeping')]
file-icons *args:
    bun tools/icons/file-icons.ts {{ args }}

# Re-record omp's TSP fixtures (app/aiden/goldens/fixtures/<name>.jsonl: omp-tools, omp-picker-tree,
# omp-app-git, omp-chat; default all) from the omp on PATH, driven in a headless Aiden against a
# scripted local model. omp-chat resumes the session file in `OMP_CHAT_SESSION`, e.g.
# `OMP_CHAT_SESSION=~/.omp/agent/sessions/…/x.jsonl just aiden-omp-fixtures omp-chat`.
[group('aiden')]
aiden-omp-fixtures *names:
    cargo build -p aiden --locked
    bun tools/aiden/record-omp.ts {{ names }}

# Benchmark Aiden's frames over a recorded session ($AIDEN_BENCH/session: `aiden record` of 19 panes
# in 6 tabs, omp chats streaming, tab switches and scrolls, replayed headless with its input);
# `--scenario $AIDEN_BENCH/omp/bench.txt` plays a dozen recorded omp sessions on a seeded walk
# instead. The recordings are private: AIDEN_BENCH defaults to ../aiden-wip/bench/aiden.
# tools/aiden/omp-bench.ts records and regenerates them. Headless by default; `--live` in a window.
[group('aiden')]
aiden-omp-bench *args:
    cargo build -p aiden {{ aiden_release }}
    bun tools/aiden/omp-bench.ts run {{ args }}

# Benchmark a remote session over a phone-like link: a real `aiden remote serve --user` with its own
# daemon, a dozen panes (omp surfaces, MB of scrollback, shells, a cat pane typed into), reached
# through a shaped UDP proxy (`default`: 5/2 Mbit/s, 40 ms, 1 s buffer; `bad`: 1.5/0.5 Mbit/s,
# 80 ms, 2 s; `all`): load and reconnect times, bytes, echo (app/aiden/examples/remote_bench.rs;
# its omp surfaces from $AIDEN_BENCH/omp, default ../aiden-wip/bench/aiden),
# e.g. `just remote-bench all` or `just remote-bench --down 10 --delay 20`.
[group('aiden')]
remote-bench *args:
    cargo build -p aiden --locked --bin aiden --example remote_bench
    target/debug/examples/remote_bench {{ args }}

# Re-render Aiden's app icon (app/aiden/assets/icon) from its art (aiden.svg, aiden-small.svg for
# 16–32 px, aiden-full.svg, web/favicon.svg): png/aiden-N.png, aiden.icns, aiden.ico, web/ and ios/;
# and the tray's 36 px template mark (app/aiden/assets/tray.png) from the aiden icon.
[group('aiden')]
aiden-studio-icons:
    cargo run -p aiden-window --example app-icon --locked -- app/aiden/assets/icon aiden
    cargo run -p aiden-window --example mask --locked -- app/aiden-studio-icons/svg/aiden.svg 36 app/aiden/assets/tray.png

# Rewrite the macOS bundle's checked-in files (app/aiden/assets/macos/Aiden Studio.app), which package-aiden.sh
# fills with the executables, icons and version, after a change to what `aiden bundle` declares.
[group('aiden')]
aiden-bundle:
    #!/usr/bin/env bash
    set -euo pipefail
    exe=$(mktemp -d)/aiden
    touch "$exe"
    out=app/aiden/assets/macos
    cargo run -p aiden --bin aiden --locked -- bundle --exe "$exe" --helper "$exe" \
        --icns app/aiden/assets/icon/aiden.icns --version @VERSION@ --out "$out"
    find "$out" -type d \( -name MacOS -o -name Resources \) -prune -exec rm -r {} +

# ---------------------------------------------------------------------------
# UI bench
# ---------------------------------------------------------------------------

# Release-build the four ui-bench apps (bench/perf: AidenKit, GPUI, Rune, Electron) on Linux.
# The environment overrides outrank a machine's ~/.cargo/config.toml (xeon's sets release
# `lto = false` and `incremental = true`), so the Rust apps build with thin LTO and no incremental;
# the repo's .cargo/config.toml adds force-frame-pointers to all three.
[group('bench')]
[linux]
ui-bench-build:
    cd bench && CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
    cd bench/perf/gpui && ./unthrottle.sh && CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
    cd bench/perf/rune && CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
    cd bench/perf/electron && bun install --frozen-lockfile

# Benchmark AidenKit against Electron, GPUI and Rune on the same pages (bench/perf/SPEC.md): launch
# time, memory, CPU and frame pacing of each app's whole process tree, on the NVIDIA GPU under a
# headless 60 Hz Xorg (`--display xvfb` for software rendering). Writes
# bench/perf/results/<date>-<host>-<display>.{json,md}; methodology in bench/perf/README.md.
# Run on the Linux bench box after bench/perf/sync.sh, e.g. `just ui-bench --cases startup`.
[group('bench')]
[linux]
ui-bench *args: ui-bench-build
    bun bench/perf/bench.ts {{ args }}

# Release-build the four ui-bench apps on macOS: the same profile overrides as on Linux (this
# Mac's ~/.cargo/config.toml also overrides release lto and incremental), for GPUI a DEVELOPER_DIR
# at Xcode, whose Metal compiler its build script needs (Command Line Tools have none), and for Rune
# its pinned sources with bench/perf/rune/unthrottle.patch (macOS only; Linux builds pristine).
[group('bench')]
[macos]
ui-bench-build:
    cd bench && CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
    cd bench/perf/gpui && ./unthrottle.sh && DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}" CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release
    cd bench/perf/rune && ./unthrottle.sh && CARGO_PROFILE_RELEASE_LTO=thin CARGO_INCREMENTAL=0 cargo build --release --config target/patched/config.toml
    cd bench/perf/electron && bun install --frozen-lockfile

# Benchmark AidenKit against Electron, GPUI and Rune on this Mac (bench/perf/SPEC.md): each app opens
# 1280x800 at scale 1 on the main display and paces to its refresh; the harness samples each app's
# process tree through libSystem. Windows appear on screen: leave the machine alone while it runs.
# Writes bench/perf/results/<date>-<host>-macos.{json,md}; methodology in bench/perf/README.md.
[group('bench')]
[macos]
ui-bench *args: ui-bench-build
    bun bench/perf/bench.ts {{ args }}

# Tokens an LLM agent (pi's omp, from ../pi) spends building the same designs (a still dashboard, an
# animation) in AidenKit, Electron and GPUI (bench/friend/README.md), e.g.
# `just ui-agent-bench --model anthropic/claude-sonnet-5-5 --tasks motion`.
# Writes bench/friend/results/<label>/{result.json,report.md}. macOS only (GPUI's offscreen shot).
[group('bench')]
[macos]
ui-agent-bench *args:
    bun bench/friend/bench.ts {{ args }}

# Delete the benchmarks' build outputs, all rebuilt on the next run: bench/'s, GPUI's and
# Rune's target/ (the unthrottle-patched sources with them), Electron's node_modules/, and
# ui-agent-bench's cache (its Cargo build dir, AidenKit snapshot, templates and installs).
# Results stay.
[group('bench')]
clean-bench:
    rm -rf bench/target bench/perf/gpui/target bench/perf/rune/target bench/perf/electron/node_modules
    rm -rf "$HOME/.cache/ui-agent-bench"

# ---------------------------------------------------------------------------
# Web
# ---------------------------------------------------------------------------

# Build Aiden's web client (`aiden-web`), its page, web manifest and icons
# (app/aiden/assets/icon/web) into target/aiden-web, which
# `aiden web serve` serves (open the address it prints; needs a WebGPU browser).
[group('web')]
aiden-web:
    wasm-pack build app/aiden-web --profile wasm-player --target web --no-pack --out-name aiden_aiden_web --out-dir ../../target/aiden-web/pkg
    cp app/aiden-web/index.html app/aiden-web/manifest.webmanifest app/aiden-web/bootstrap.js app/aiden-web/bootstrap.json app/aiden/assets/icon/web/* target/aiden-web/

# Build Aiden's pane player (`aiden-player`: `.aidencast` v2 recordings
# on a WebGPU canvas; the live clip viewer serves it) into target/aiden-player/pkg.
[group('web')]
aiden-player:
    wasm-pack build app/aiden-player --profile wasm-player --target web --no-pack --out-name aiden_player --out-dir ../../target/aiden-player/pkg

# Bundle Twemoji for every platform and rebuild the web's Inter and DejaVu Sans text fallbacks.
[group('web')]
web-fonts:
    uv run lib/theme-rbc/tools/web-fonts.py

# Typecheck Aiden's web client for wasm32 (the aiden library and its web entry).
[group('web')]
check-aiden-web:
    cargo check -p aiden-web -p aiden --lib --locked --target wasm32-unknown-unknown

# ---------------------------------------------------------------------------
# iOS
# ---------------------------------------------------------------------------

# Build Aiden Studio.app for an iOS device into target/ios/device (signed with AIDEN_IOS_IDENTITY + AIDEN_IOS_PROFILE).
[group('ios')]
aiden-ios *args:
    tools/ios/build.sh device {{ args }}

# AIDEN_IOS_IDENTITY defaults to Can's development certificate. Each AIDEN_IOS_PROFILE* defaults to
# the newest of Xcode's `iOS Team Provisioning Profile: <bundle id>` for its bundle, which
# `aiden-ios-profiles` makes and which grant push, the app group and the extensions. Without the
# app's, the app is signed with Xcode's `iOS Team Provisioning Profile: *` (regenerated, under a new
# file name, whenever Xcode registers a device), which grants neither push nor the app group;
# build.sh leaves out each extension without a profile. args go to build.sh. Prints cargo's
# `Finished` line, build.sh's warnings and the app path, or on failure the compiler errors (else the
# log's last 20 lines: actool, codesign, …). A locked login keychain (as over SSH, where codesign
# can't ask for it and fails with errSecInternalComponent) is unlocked first, asking for its password.
# Build a signed Aiden Studio.app for an iOS device and verify its signature (`signed-ok`), e.g. `just aiden-ios-signed --release`.
[group('ios')]
aiden-ios-signed *args:
    #!/usr/bin/env bash
    set -euo pipefail
    export AIDEN_IOS_IDENTITY="${AIDEN_IOS_IDENTITY:-86C0142AEA0EEC36A960B468125EBA61C1C3CCDF}"
    # Name<TAB>file of each profile in Xcode's directory, newest first.
    profiles=$(ls -t "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/"*.mobileprovision |
        while IFS= read -r file; do
            printf '%s\t%s\n' "$(security cms -D -i "$file" 2>/dev/null | plutil -extract Name raw -o - -)" "$file"
        done)
    pick() { awk -F'\t' -v name="$1" '$1 == name { print $2; exit }' <<<"$profiles"; }
    if [[ -z ${AIDEN_IOS_PROFILE:-} ]]; then
        AIDEN_IOS_PROFILE=$(pick 'iOS Team Provisioning Profile: ca.rbc.aidenstudio')
        if [[ -z $AIDEN_IOS_PROFILE ]]; then
            echo "aiden-ios-signed: no profile for ca.rbc.aidenstudio (just aiden-ios-profiles makes it):" \
                "signing with the team's wildcard one, without push" >&2
            AIDEN_IOS_PROFILE=$(pick 'iOS Team Provisioning Profile: *')
        fi
    fi
    export AIDEN_IOS_PROFILE="${AIDEN_IOS_PROFILE:?no 'iOS Team Provisioning Profile: *' in Xcode}"
    export AIDEN_IOS_PROFILE_NOTIFY="${AIDEN_IOS_PROFILE_NOTIFY:-$(pick 'iOS Team Provisioning Profile: ca.rbc.aidenstudio.AidenNotify')}"
    export AIDEN_IOS_PROFILE_ACTIVITY="${AIDEN_IOS_PROFILE_ACTIVITY:-$(pick 'iOS Team Provisioning Profile: ca.rbc.aidenstudio.AidenActivity')}"
    export AIDEN_IOS_PROFILE_SHARE="${AIDEN_IOS_PROFILE_SHARE:-$(pick 'iOS Team Provisioning Profile: ca.rbc.aidenstudio.AidenShare')}"
    if ! security show-keychain-info >/dev/null 2>&1; then
        security unlock-keychain
    fi
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    if ! tools/ios/build.sh device {{ args }} >"$log" 2>&1; then
        grep -A1 '^error' "$log" || tail -n 20 "$log"
        exit 1
    fi
    grep -E 'Finished `|^build\.sh: |Aiden Studio.app$' "$log"
    codesign --verify --strict target/ios/device/Aiden Studio.app && echo signed-ok

# Make or renew, through Xcode's account, the development profiles `aiden-ios-signed` signs with
# (push, app group, extensions); again after adding a device.
[group('ios')]
aiden-ios-profiles:
    tools/ios/dev-profiles.sh

# DEVICE is a name or id from `xcrun devicectl list devices`, or `iphone`/`ipad`: the one paired
# device of that kind. Runs share target/ios/device/Aiden Studio.app, which each rebuilds from scratch, so
# concurrent ones (`aiden-ipad-run` beside `aiden-ios-run`) take turns: build, install and launch.
# Build a signed release Aiden Studio.app (`aiden-ios-signed`), install it on DEVICE and launch it.
[group('ios')]
aiden-ios-run device="iphone":
    mkdir -p target/ios
    lockf -k target/ios/device.lock "{{ just_executable() }}" _aiden-ios-install '{{ device }}'

# aiden-ios-run's work, under its lock.
[private]
_aiden-ios-install device: (aiden-ios-signed "--release")
    #!/usr/bin/env bash
    set -euo pipefail
    export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
    device='{{ device }}'
    if [[ $device == iphone || $device == ipad ]]; then
        json=$(mktemp)
        trap 'rm -f "$json"' EXIT
        xcrun devicectl list devices --quiet --json-output "$json"
        ids=$(jq -r --arg kind "$device" '.result.devices[] | select(.hardwareProperties.reality == "physical"
            and (.hardwareProperties.deviceType | ascii_downcase) == $kind
            and .connectionProperties.pairingState == "paired")
            | .hardwareProperties.udid' "$json")
        if [[ $(grep -c . <<<"$ids") != 1 ]]; then
            echo "aiden-ios-run: pass DEVICE; paired $device devices: ${ids:-none}" >&2
            exit 1
        fi
        device=$ids
    fi
    app=target/ios/device/Aiden Studio.app
    xcrun devicectl device install app --quiet --device "$device" "$app"
    bundle=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Info.plist")
    xcrun devicectl device process launch --quiet --device "$device" --terminate-existing "$bundle"
    echo "launched $bundle on $device"

# Build a signed release Aiden Studio.app and run it on the one paired iPad (`aiden-ios-run ipad`).
[group('ios')]
aiden-ipad-run: (aiden-ios-run "ipad")

# Build Aiden Studio.app for the simulator, install, launch it (args after `--` go to Aiden) and screenshot.
[group('ios')]
aiden-ios-sim *args:
    tools/ios/run-sim.sh {{ args }}

# ---------------------------------------------------------------------------
# Android
# ---------------------------------------------------------------------------

# Build target/android/Aiden.apk (arm64; debug-signed unless AIDEN_ANDROID_KEYSTORE is set), e.g. `just aiden-android --release`.
[group('android')]
aiden-android *args:
    tools/android/build.sh {{ args }}

# Build Aiden.apk, boot an emulator (the first AVD), install, launch and screenshot to target/android/shot.png.
[group('android')]
aiden-android-emu *args:
    tools/android/run-emu.sh {{ args }}

# Typecheck Aiden for Android.
[group('android')]
check-aiden-android:
    #!/usr/bin/env bash
    set -euo pipefail
    source tools/android/env.sh
    cargo check -p aiden --locked --target aarch64-linux-android
    cargo check -p aiden --locked --target x86_64-linux-android

# ---------------------------------------------------------------------------
# Housekeeping
# ---------------------------------------------------------------------------

# Translate new UI strings and repair broken ones in {lib,app}/**/locales/*.toml through the model proxy on :4000. Options: --dry-run, --langs de,fr, --files app/aiden/, --seed (see tools/i18n/translate.py).
[group('housekeeping')]
translate *args:
    uv run tools/i18n/translate.py {{ args }}

alias i18n := translate

[group('housekeeping')]
clean:
    cargo clean

# Reproduce CI locally before pushing.
[group('housekeeping')]
ci: fmt-check clippy check-macos check-windows test
