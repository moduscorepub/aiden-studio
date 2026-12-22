# app

A GPUI 0.3.0 app (Zed's UI framework) with one 1280×800 window. `src/main.rs`: the `Root` view's `render` builds the element tree; `main` opens the window. Geist is registered from `fonts/` with weights 400, 500, 600 and 700 (`.font_family("Geist")`, `.font_weight(FontWeight(600.))`).

- `./shot [PATH] [MS]` builds the app and saves its window, 1280×800, to `shot.png` (or PATH): as it first appears, or its frame MS milliseconds after the first.
- `cargo run` opens the window.

GPUI's source is in `~/.cargo/registry/src/index.crates.io-*/gpui-0.3.0/`: `src/` (styling methods in `src/styled.rs`), `examples/` and `docs/`.
