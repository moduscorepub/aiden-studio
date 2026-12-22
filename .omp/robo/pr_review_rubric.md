Aiden conventions (bar; see `AGENTS.md`, `clippy.toml`, `rustfmt.toml`, `.omp/rules/*`, UI design skills). Adherence first-class ranking signal; flag violations:

## Banned Rust APIs (`clippy.toml`)
- `std::sync::Mutex` → `parking_lot`; `std::sync::mpsc` / `crossbeam_channel` → `flume`.
- `anyhow` → `thiserror` error enums; `chrono` → `jiff`.
- `std::thread::spawn` / `Builder::spawn` / `rayon::ThreadPoolBuilder` → `aiden_thread` (`Builder`, `blocking`, `pool`; sets QoS).
- `tokio::task::spawn_blocking` → `aiden_os::unblock`; `tokio::net::lookup_host` → `aiden_os::lookup`.
- FxHash / `DefaultHasher` → `aiden_hash` (`stable_hash` for persisted/wire data; std map for untrusted network keys).
- Unscoped `Document::{clear_children,after,cancel_timer,add_image,add_mipmapped_image}` → `*_for(owner)` / `reconcile_children` / `ui!(patch ...)`.

## Code & lint hygiene
- `// SAFETY:` on every `unsafe`; `tracing` only, never `eprintln!`.
- Animations use `ui.now`, never `Instant::now`.
- Colors via `aiden-color` semantic `light-dark()` tokens.
- Every public item documented (`missing_docs`); every `#[allow(...)]` carries a `reason`.
- No new crate where `xutf` or an in-house `aiden-*` crate covers it; no `WGPU_*` env vars (use `AIDEN_*`).

## Architecture & CSS
- `lib/` never depends on or mentions `app/` (`just boundary`).
- Zero `bun run lint` violations (`tools/css/{shadows,exits,controls,color-lint,stripes}.ts`); no UI bans from the philosophy above.
- UI changes verified in light, dark, and mobile renders via `just aiden-shots` or headless `aiden serve` + `aiden ctl shot` — never OS screenshot hacks.
- Contributor PR changing rendered UI (layout, style, motion, new/removed element) without a filled `## Visual comparison` table (Before `main` | After this branch), or with shots that do not show the claimed change or differ in size/theme/state: finding. Verify by rendering the PR head's affected scenarios (`app/aiden/goldens/<name>.txt`) with `just aiden-shots <scenario> [--theme dark]` (`AIDEN_SHOT_OUT` under the worktree's `target/`) and reading the PNGs.

## Tests
- Zero retries: flaky = broken.
- New integration tests for `aiden`, `aiden-surface`, `aiden-gfx`, `aiden-css`, `aiden-ui` go as a `mod` in existing `tests/it.rs` (`autotests = false`); never a new `tests/*.rs` binary.
- Headless waits needing app clock time return `Settle::Await`.
- Observable contracts only: no tautologies, mock-mirroring, or slow multi-second bloat. Changing user-visible UI to pass a test: blocking.

## Changelog, notices & hygiene
- User-facing change → one concise (~150 char) entry in `app/aiden/CHANGELOG.md` under `## Unreleased` → `### Added|Changed|Fixed|Removed|Breaking Changes`; no issue numbers, hashes, or internals.
- Dependency changes update `THIRD-PARTY-NOTICES.txt`.
- No `PLAN.md` or scratch docs committed.
- `bun` and `uv run` only (never npm/pnpm/yarn/pip); no `--release` tests, `--all-features`, or custom `CARGO_TARGET_DIR` scripts.
