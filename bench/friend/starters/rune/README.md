# app

A Rune app (Anomaly's native GPU-rendered Rust UI framework, `dev` at `fd7aa09`) with one 1280×800 window. `src/main.rs`: `view` builds the element tree from the state; `main` runs the app. Geist is registered from `fonts/` with weights 100–900 (`.font(TextStyle::new(size, weight))`).

- `./shot [PATH] [MS]` builds the app and saves its window, 1280×800, to `shot.png` (or PATH): as it first appears, or its frame MS milliseconds after the first (Rune's virtual clock: `poll`, springs and tweens all run on it).
- `cargo run` opens the window.

Rune's source is in `~/.cargo/git/checkouts/rune-*/fd7aa09/`: start from `examples/hello`, the examples index `examples/README.md` and `crates/rune/README.md`, whose "Agent tooling" section lists the headless flags of `target/debug/app` (`--tree` dumps the element tree with its layout).
