# app

A AidenKit app (`aiden-ui`'s retained DOM and CSS engine, run by `aiden-window`) with one 1280×800 window. `src/main.rs` builds the page with `ui!` and styles it inline with `css!`. Geist is registered from `fonts/` with weights 100–900 (`font-family: Geist`).

- `./shot [PATH] [MS]` builds the app and saves its window, 1280×800, to `shot.png` (or PATH) and its element boxes to `shot.layout.json`: its first frame, or the frame MS milliseconds after it.
- `./shot --compare [DIR|PNG] [MS…]` diffs the window against the design: `design/reference.png` (or DIR's) at the first frame, each `reference-<MS>ms.png` at MS (only the MS given, if any), in one build and run. Per frame it prints `maxΔ`, `meanΔ`, pixels over 24 and a verdict (`same`; `antialiasing only`: nothing left to fix; `differs`), then the differing regions largest first with the element holding each (`aa` marks an antialiasing-only edge), and writes `compare/<MS>ms.compare.png`: reference | shot | Δ, zoomed around them.
- `./shot --layout [MS] [SELECTOR]` prints every element's box (`x,y w×h` in CSS px; `display`/`position`/`visibility`/`opacity`/`transform` when not the default; its text), or SELECTOR's matches with the CSS rules each matches.
- `cargo run` opens the window.
- `css! { … }` compiles the stylesheet at build time. Use `css!(r#"…"#)` for syntax Rust cannot tokenize, such as `1em`. Errors name the line and column in the inline sheet (`main.css`).

AidenKit's source is at the path dependencies in `Cargo.toml`. In that checkout, `docs/src/styles/css-summary.md` lists the CSS it supports and what it rejects (`docs/src/styles/css.md` for details), `lib/ui/src/lib.rs` documents the document and `ui!`, `lib/window/src/lib.rs` the app runtime.

## Building the page

`boot` returns the `Document`. `ui!(retain &mut ui, body => …)` takes HTML-like markup:

```rust
use aiden_ui::{Document, NodeId, css::Property as P, ui};

let mut counter = NodeId::default(); // filled by `ref=`
ui!(retain &mut ui, body =>
	<div class="card" class:busy={busy} style:width={w}>
		<span ref={&mut counter} class="counter">"0%"</span>
		for (i, row) in ROWS.iter().enumerate(), key = row.0 {   // `key` is required (any Hash + Eq value)
			<p class="row" style:--i={i}>{row.1}</p>
		}
		if busy { <i class="spinner"></i> }
		<svg viewBox="0 0 20 20" width="20" height="20">
			<circle cx="10" cy="10" r="8" fill="none" stroke="#171717" stroke-width="2"/>
		</svg>
	</div>
);
```

- Text is a quoted literal or `{expr}` (`&str`, `String`, numbers). Lowercase tags are HTML/SVG elements (`aiden_ui::Tag`); other attributes become DOM attributes.
- Values that differ per element are typed bindings, never CSS text built with `format!`: `style:width={w}` binds a longhand (a number is px for lengths, a plain number for `opacity`), `style:--i={i}` a custom property the sheet reads (a stagger: `animation-delay: calc(var(--i) * 150ms)`). Fixed values belong in `css!`, looks that switch in classes (`class:busy={busy}`).
- Change the page later through a `NodeId`: `set_text(id, "55%")`, `toggle_class(id, "done", on)`, `ui.style(id).set(P::Width, 251.0).set(P::Opacity, 0.5)` or `.var("--p", p)` (typed writes: no CSS text to format and parse), `set_attr(id, "d", "M0 0 L20 0")`.

## Time and motion

- CSS `@keyframes`, `animation` and `transition` start on the first frame. `./shot PATH MS` shows them exactly MS into their run, as a browser would: prefer CSS for anything a keyframe can express (SVG `stroke-dashoffset` animates too).
- Per-frame Rust, for what CSS cannot express (a number counting up, a class flipped at a time):

  ```rust
  ui.on_refresh(move |doc| {
  	let p = (doc.now / 2000.0).min(1.0);
  	doc.set_text(counter, &format!("{}%", (p * 100.0).round()));
  	doc.style(bar).set(P::Width, p * 454.0);
  	doc.toggle_class(mark, "done", doc.now >= 2000.0);
  	doc.now >= 2000.0 // true stops the calls
  });
  ```

  It runs on every frame (8.33 ms apart under `./shot`) until it returns `true`. `doc.now` is ms since the first frame: 0 on it, and exactly `MS` on the frame `./shot PATH MS` captures, so use it directly.
- A one-off delay: `ui.after_for(id, 300.0, move |doc| doc.toggle_class(id, "on", true))` runs on the frame at 300 ms.
- Not supported: `@property` (custom properties do not animate), `counter()`/`counter-reset`: show changing numbers with `on_refresh` + `set_text`.
