//! Headless gallery of kit's views, each rendered in the light theme and then,
//! on the same document, the dark theme (diagrams re-render on the switch).
//!
//! - Content: the seeded `auth-architecture` doc in the page's doc view wrapper
//!   (`article.doc > h1.doc-title + div.md`) and the request-flow diagram in a
//!   tile-preview-sized `.tl-prev` → `target/kit-gallery-light.png` and
//!   `target/kit-gallery-dark.png`.
//! - Markdown features ([`FEATURES_MD`]): every construct beyond the
//!   prototype's (typeset math, h5/h6, loose and numbered lists, highlighted
//!   code, swatches, images, breaks, raw HTML) in the doc view wrapper →
//!   `target/kit-gallery-markdown-light.png` and
//!   `target/kit-gallery-markdown-dark.png`.
//! - Sidebar shapes ([`SHAPES`]): one window per shape (sidebar, panel), open
//!   and collapsed → `target/kit-gallery-shape-<name>-<theme>.png`.
//! - Form controls ([`controls`]): a menu with sections, checks, a disabled and
//!   a danger item and an open submenu; selects, a combo, checkboxes, text /
//!   number / search fields, split views and color wells →
//!   `target/kit-gallery-controls-<theme>.png`.
//! - Dialog ([`dialog`]): a tabbed form dialog scoped to one pane of a split
//!   window (form rows, two columns, an inline and a banner error) with its
//!   color picker open → `target/kit-gallery-dialog-<theme>.png`.
//! - Data grid (`gallery_grid/demo.rs`): a 100 000 × 50 table with a frozen
//!   column, filters, sorts, skeleton rows and a selection; its inline editor
//!   open; scrolled far →
//!   `target/kit-gallery-grid[-edit|-scrolled]-<theme>.png`.
//!
//! `cargo run -p aiden-kit --example gallery [-- --css DIR]`: `--css DIR`
//! reads every compiled style sheet again before each shot, its file looked
//! up from `DIR` and its parents (`--css .` from the workspace shows the
//! working tree's CSS without a rebuild, as `<app> shot --css` does).

use std::{
	path::{Path, PathBuf},
	sync::LazyLock,
};

use aiden_diagram_view::{DiagramFit, DiagramView};
use aiden_icons::Icon;
use aiden_kit::{
	Axis, CheckState, Checkbox, ColorWell, Combo, Dialog, DialogAction, DialogSize, MenuItemSpec,
	MenuRow, MenuSpec, NumberField, NumberRange, Popup, PopupAction, PopupPlace, PopupProps,
	SearchField, Select, SelectOption, Side, Split, TREE_ROW, TextField, Theme, Tree, TreeItem,
	TreePane, flatten, form, place_at,
};
use aiden_markdown_view::MarkdownView;
use aiden_ui::{
	Document, InputEvent, ItemSelection, Key, Modifiers, NodeId, Tag, gfx, sheet,
	top_layer::{InputTrap, LayerTier},
	ui,
};

#[path = "gallery_grid/demo.rs"]
mod grid_demo;

/// Viewport width in CSS px (the doc XP's scroll area is 860 wide; the article
/// is 700).
const WIDTH: u32 = 760;
/// Viewport height in CSS px (fits the whole doc).
const HEIGHT: u32 = 1900;
/// Sidebar-shape window size in CSS px (a MacBook-sized app window).
const SHAPE_SIZE: (u32, u32) = (1440, 900);
/// Device pixels per CSS px.
const SCALE: f32 = 2.0;

/// An app's `.tl-prev` rules (its `tiles.css`), which the tile previews
/// below borrow.
const TILE_PREVIEW_CSS: &str = "
.tl-prev{flex:1;min-height:0;margin:0 7px \
                                7px;border-radius:7px;background:var(--bg-4);box-shadow:inset 0 0 \
                                0 1px var(--l1);overflow:hidden;position:relative}
[data-theme=dark] .tl-prev{background:#0b0b0c}
.tl-prev .mmd{position:absolute;inset:6px;display:grid;place-items:center}
.tl-prev .mmd svg{width:100%!important;height:100%!important;max-width:none!important}
";

/// The markdown-features page: one of each construct the prototype page does
/// not render.
const FEATURES_MD: &str = r#"Inline math sits on the baseline: $e^{i\pi}+1=0$, and the roots of $ax^2+bx+c=0$ are $x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}$ in running text.

$$
x = \frac{-b \pm \sqrt{b^2-4ac}}{2a}
$$

$$\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6} \qquad \int_{0}^{\infty} e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2} \qquad \lim_{n\to\infty}\left(1+\frac{1}{n}\right)^n = e$$

\begin{pmatrix} a & b \\ c & d \end{pmatrix}\begin{bmatrix} x \\ y \end{bmatrix} = \begin{bmatrix} ax+by \\ cx+dy \end{bmatrix}

$$|x| = \begin{cases} x & \text{if } x \ge 0 \\ -x & \text{otherwise} \end{cases}$$

$$\begin{aligned} (a+b)^2 &= a^2 + 2ab + b^2 \\ &\le 2\left(a^2+b^2\right) \end{aligned}$$

$$\textcolor{#e5484d}{\alpha} + \textcolor{#3d6fff}{\beta} = \colorbox{#3d6fff33}{$\gamma$} + \fcolorbox{teal}{#2fae7422}{$\delta$} + \boxed{\varepsilon}$$

Colored inline: $\color{orange} a^2+b^2=c^2$, and a broken formula $\frac{1}{$ shows its source.

Setext heading
--------------

##### Fifth-level heading

###### Sixth-level heading

3. ordered from three
4. with `inline code`

- loose item one

  with a second paragraph

- loose item two

* [x] done task
* [ ] open task
  - nested bullet

| Left | Center | Right |
|:-----|:------:|------:|
| a    |  $x^2$ |  1.50 |
| long cell | ~~struck~~ | 12.00 |

```rust
fn main() {
	let v: Vec<u32> = (1..=3).collect(); // three
	println!("{v:?}");
}
```

```python
def area(r: float) -> float:
    return 3.14159 * r ** 2
```

```json
{ "name": "aiden", "math": true, "size": 42 }
```

Autolinks: <https://example.com>, www.aiden.dev and hello@example.com. Image: ![architecture diagram](https://example.com/arch.png "Architecture").

Swatches: #1e90ff, #e5484d80 and `#2fae74`. ~~Strikethrough~~ text.
Hard break here\
next line, and inline <kbd>html</kbd> stays literal.

<details>
<summary>Raw HTML block</summary>
</details>
"#;

/// `--css DIR`: where the documents read their compiled style sheets again
/// from before each shot ([`restyle`]).
static CSS_DIR: LazyLock<Option<PathBuf>> = LazyLock::new(css_arg);

/// Reads `doc`'s compiled style sheets again from [`CSS_DIR`] when given,
/// each sheet's workspace-relative file looked up from it and its parents,
/// and prints parse errors and sheets it could not read.
fn restyle(doc: &mut Document) {
	let Some(dir) = &*CSS_DIR else {
		return;
	};
	let reloads = doc.reload_sheets(|file| {
		let found = dir
			.ancestors()
			.map(|at| at.join(file))
			.find(|path| path.is_file())
			.ok_or_else(|| format!("not found from {}", dir.display()))?;
		std::fs::read_to_string(&found).map_err(|e| format!("{}: {e}", found.display()))
	});
	for reload in reloads {
		match reload.outcome {
			Ok(errors) => {
				for error in errors {
					eprintln!(
						"css: {}:{}:{}: {}",
						reload.file.display(),
						error.line,
						error.column,
						error.message
					);
				}
			},
			Err(err) => eprintln!("css: {}: {err}", reload.name),
		}
	}
}

/// The command line's `--css DIR` ([`CSS_DIR`]), made absolute.
fn css_arg() -> Option<PathBuf> {
	let mut dir = None;
	let mut args = std::env::args().skip(1);
	while let Some(arg) = args.next() {
		match arg.as_str() {
			"--css" => {
				let given = args.next().expect("usage: gallery [--css DIR]");
				dir = Some(std::path::absolute(&given).expect("--css: an absolute path"));
			},
			other => panic!("unknown argument {other:?} (usage: gallery [--css DIR])"),
		}
	}
	dir
}

/// A "Sidebar shapes" window: file name part and the view filling the body.
type Shape = (&'static str, fn(&mut Document));

/// Sidebar shapes, one window each: the docked tree (and its pooled, flat-row
/// form), open and collapsed.
const SHAPES: &[Shape] = &[
	("tree", docked_tree),
	("tree-collapsed", |doc| {
		docked_tree(doc);
		doc.add_class(doc.root(), "side-collapsed");
	}),
	("tree-pooled", pooled_tree),
];

fn main() {
	// A bad command line fails before any work.
	LazyLock::force(&CSS_DIR);
	let gpu = gfx::Gpu::new().expect("a GPU");
	let out = aiden_checkout::crate_dir!().join("../../target");
	std::fs::create_dir_all(&out).expect("target directory");
	content(&gpu, &mut gfx::Renderer::new(&gpu), &out);
	features(&gpu, &mut gfx::Renderer::new(&gpu), &out);
	grid_demo::run(&gpu, &out);
	for theme in [Theme::Light, Theme::Dark] {
		for (name, build) in [("controls", controls as fn(&mut Document)), ("dialog", dialog)] {
			let mut renderer = gfx::Renderer::new(&gpu);
			let mut doc = Document::new();
			aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
			let errors = doc.add_sheet("gallery.css", CONTROLS_CSS);
			assert!(errors.is_empty(), "{errors:?}");
			#[expect(clippy::cast_precision_loss, reason = "small viewport sizes")]
			doc.set_viewport(CONTROLS_SIZE.0 as f32, CONTROLS_SIZE.1 as f32, SCALE);
			// The palette and glass follow the theme the views open under.
			theme.apply(&mut doc);
			build(&mut doc);
			let path = out.join(format!("kit-gallery-{name}-{}.png", theme.name()));
			shoot(&mut doc, &gpu, &mut renderer, CONTROLS_SIZE, theme, 0.0, &path);
			println!("{name} {}: {}", theme.name(), path.display());
		}
	}
	for &(name, build) in SHAPES {
		// A renderer per document: its glyph atlas is keyed by the document's
		// glyph source.
		let mut renderer = gfx::Renderer::new(&gpu);
		let mut doc = Document::new();
		aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
		doc.add_style(sheet!("gallery.css", "gallery-shapes.css"));
		#[expect(clippy::cast_precision_loss, reason = "small viewport sizes")]
		doc.set_viewport(SHAPE_SIZE.0 as f32, SHAPE_SIZE.1 as f32, SCALE);
		build(&mut doc);
		for (theme, now) in [(Theme::Light, 0.0), (Theme::Dark, 10_000.0)] {
			let path = out.join(format!("kit-gallery-shape-{name}-{}.png", theme.name()));
			shoot(&mut doc, &gpu, &mut renderer, SHAPE_SIZE, theme, now, &path);
			println!("{name} {}: {}", theme.name(), path.display());
		}
	}
}

/// The content views: markdown doc and diagram tile previews.
fn content(gpu: &gfx::Gpu, renderer: &mut gfx::Renderer, out: &Path) {
	let mut doc = markdown_document();
	let errors = doc.add_sheet("gallery.css", TILE_PREVIEW_CSS);
	assert!(errors.is_empty(), "{errors:?}");
	let doc_src = include_str!("seeds/auth-architecture.md");
	let tiles =
		[include_str!("seeds/request-flow.mmd"), include_str!("seeds/session-lifecycle.mmd")];

	// The doc XP's surface and the shelf's tile previews: wide flowcharts
	// meet the box, state diagrams slice from the top.
	let mut markdown = NodeId::default();
	ui!(retain &mut doc, doc.body() =>
		<div style="background:var(--bg-6);min-height:100vh;padding:1px 0 40px">
			<article class="doc" style="padding-bottom:24px">
				<h1 class="doc-title">"Auth architecture"</h1>
				<MarkdownView ref={&mut markdown} source={doc_src} skip-title/>
			</article>
			<div style="display:flex;gap:16px;padding:0 32px;justify-content:center">
				for src in tiles, key = src {
					<div class="tl-prev" style="flex:none;width:186px;height:111.25px;margin:0">
						<DiagramView source={src} fit={DiagramFit::Auto}/>
					</div>
				}
			</div>
		</div>
	);

	for (theme, now) in [(Theme::Light, 0.0), (Theme::Dark, 10_000.0)] {
		let path = out.join(format!("kit-gallery-{}.png", theme.name()));
		shoot(&mut doc, gpu, renderer, (WIDTH, HEIGHT), theme, now, &path);
		let md = doc
			.component_state::<MarkdownView>(markdown)
			.expect("mounted article");
		let root = doc.rect_now(md.root).raw();
		println!(
			"{}: {} (md {:.1}x{:.1} at {:.1},{:.1})",
			theme.name(),
			path.display(),
			root.w,
			root.h,
			root.x,
			root.y
		);
		for (id, el) in &md.headings {
			let r = doc.rect_now(*el).raw();
			println!("  h-{id}: y {:.1}", r.y);
		}
	}
}

/// A content page using the doc view's fonts and styles.
fn markdown_document() -> Document {
	let mut doc = Document::new();
	aiden_kit::install(&mut doc, &[&aiden_theme_rbc::GEIST]);
	aiden_kit::add_sheets(&mut doc, aiden_markdown_view::SHEETS);
	#[expect(clippy::cast_precision_loss, reason = "small viewport sizes")]
	doc.set_viewport(WIDTH as f32, HEIGHT as f32, SCALE);
	doc.set_style(doc.body(), "margin:0");
	doc
}

/// The markdown-features page ([`FEATURES_MD`]) in the doc view wrapper, the
/// viewport fitted to its height.
fn features(gpu: &gfx::Gpu, renderer: &mut gfx::Renderer, out: &Path) {
	let mut doc = markdown_document();
	let surface = ui!(retain &mut doc, doc.body() =>
		<div style="background:var(--bg-6);min-height:100vh;padding:1px 0 16px">
			<article class="doc" style="padding-bottom:0">
				<h1 class="doc-title">"Markdown features"</h1>
				<MarkdownView source={FEATURES_MD}/>
			</article>
		</div>
	);
	frame(&mut doc, 0.0);
	#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "page height")]
	let height = doc.rect_now(surface).raw().h.ceil() as u32;
	#[expect(clippy::cast_precision_loss, reason = "small viewport sizes")]
	doc.set_viewport(WIDTH as f32, height as f32, SCALE);
	for (theme, now) in [(Theme::Light, 0.0), (Theme::Dark, 10_000.0)] {
		let path = out.join(format!("kit-gallery-markdown-{}.png", theme.name()));
		shoot(&mut doc, gpu, renderer, (WIDTH, height), theme, now, &path);
		println!("markdown {}: {}", theme.name(), path.display());
	}
}

/// Drives a gallery frame, including node-owned jobs and post-layout effects.
fn frame(doc: &mut Document, now: f64) {
	doc.begin_layout_batch();
	doc.update(now);
	doc.run_callbacks();
	doc.finish_layout(|doc| {
		doc.dispatch_pending();
	});
}

/// Applies `theme`, lets any running transitions finish and settles code
/// highlighting and diagrams, then writes the `size` (CSS px) frame to `path`.
fn shoot(
	doc: &mut Document,
	gpu: &gfx::Gpu,
	renderer: &mut gfx::Renderer,
	size: (u32, u32),
	theme: Theme,
	now: f64,
	path: &Path,
) {
	restyle(doc);
	theme.apply(doc);
	aiden_highlight::settle();
	frame(doc, now);
	frame(doc, now + 2_000.0);
	doc.scene(gpu, renderer);
	while aiden_diagram_view::settle_diagrams() {
		doc.drain_work();
		doc.scene(gpu, renderer);
	}
	let canvas = doc.canvas_color();
	let (scene, fonts) = doc.last_frame();
	#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "scale 2")]
	let px = |css: u32| (css as f32 * SCALE) as u32;
	let image = renderer.render_to_image(gpu, scene, fonts, px(size.0), px(size.1), SCALE, canvas);
	aiden_image::write_png(path, image.width, image.height, &image.pixels).expect("write png");
}

/// The `#panel` every shape shares. Returns it.
fn window(doc: &mut Document) -> NodeId {
	doc.add_class(doc.root(), "side-docked");
	ui!(retain doc, doc.body() => <main id="panel"/>)
}

/// The stand-in work surface inside the panel: a diff of `NOTES.md`.
fn stage(doc: &mut Document, panel: NodeId) {
	let lines = [
		"# Notes",
		"",
		"- Sidebar shapes land in the kit: list, navigator, docked tree, floating card.",
		"- Git sidebars adopt the navigator; the rail stays for collapse.",
	];
	ui!(retain doc, panel =>
		<div class="g-stage">
			<div class="g-head"><i:file/>"NOTES.md"<span class="st">"+4 −0"</span></div>
			<div class="g-body">
				for (i, text) in lines.into_iter().enumerate(), key = i {
					<div class="g-line add">
						<span class="gut">{(i + 1).to_string()}</span>{format!("+ {text}")}
					</div>
				}
			</div>
		</div>
	);
}

/// Docked tree (`html.side-docked` + [`TreePane`]): a git ref tree
/// flush inside the panel, with a folder, a closed folder, the checked-out
/// branch, an attention badge and empty kinds.
fn docked_tree(doc: &mut Document) {
	let panel = window(doc);
	let items = vec![
		TreeItem::new("history", "History")
			.icon(Icon::History)
			.meta("1"),
		TreeItem::new("changes", "Changes")
			.icon(Icon::Diff)
			.badge("3"),
		TreeItem::new("terminal", "Terminal").icon(Icon::Terminal),
		TreeItem::section("branches", "Branches")
			.meta("5")
			.spaced()
			.children(vec![
				TreeItem::new("feature", "feature")
					.icon(Icon::Folder)
					.meta("2")
					.open(true)
					.children(vec![
						TreeItem::new("feature/graph-lanes", "graph-lanes")
							.icon(Icon::Branch)
							.meta("↑2"),
						TreeItem::new("feature/x", "x").icon(Icon::Branch),
					]),
				TreeItem::new("fix", "fix")
					.icon(Icon::Folder)
					.meta("2")
					.children(vec![
						TreeItem::new("fix/lane-colors", "lane-colors").icon(Icon::Branch),
						TreeItem::new("fix/utf8-paths", "utf8-paths").icon(Icon::Branch),
					]),
				TreeItem::new("main", "main")
					.icon(Icon::Check)
					.meta("↑0 ↓0")
					.current(true),
			]),
		TreeItem::section("tags", "Tags").meta("1").children(vec![
			TreeItem::new("v0.1.0", "v0.1.0")
				.icon(Icon::Tag)
				.meta("bd71cc7"),
		]),
		TreeItem::section("remotes", "Remotes"),
		TreeItem::section("stashes", "Stashes"),
		TreeItem::section("worktrees", "Worktrees"),
		TreeItem::section("submodules", "Submodules"),
	];
	let tree = Tree::default()
		.label("Repository")
		.items(items)
		.selected("changes");
	ui!(retain doc, panel =>
		<TreePane tree={tree}>
			<div class="g-foot">
				<div class="r1"><i:branch/>"main"<span class="ab">"↑0 ↓0"</span></div>
				<div class="r2">"No upstream · 1 commit"</div>
			</div>
		</TreePane>
	);
	stage(doc, panel);
}

/// The immutable file hierarchy the flat rows borrow.
fn files() -> Vec<TreeItem> {
	let file =
		|id: &str, icon: Icon| TreeItem::new(id, id.rsplit('/').next().unwrap_or(id)).icon(icon);
	let dir = |id: &str, open: bool, kids: Vec<TreeItem>| {
		let icon = if open { Icon::FolderOpen } else { Icon::Folder };
		file(id, icon).open(open).children(kids)
	};
	vec![
		dir("crates", true, vec![
			dir("crates/files", true, vec![
				dir("crates/files/src", true, vec![
					file("crates/files/src/lib.rs", Icon::FileCode),
					file("crates/files/src/model.rs", Icon::FileCode),
					file("crates/files/src/worker.rs", Icon::FileCode),
				]),
				file("crates/files/Cargo.toml", Icon::File),
				file("crates/files/README.md", Icon::Markdown),
			]),
			dir("crates/kit", false, vec![file("crates/kit/Cargo.toml", Icon::File)]),
		]),
		dir("docs", true, vec![file("docs/PLAN.md", Icon::Markdown)]),
		file(".gitignore", Icon::File),
		file("justfile", Icon::File),
	]
}

/// Virtualized tree: a file tree in the docked pane, each row drawing its
/// indent guides from `--d` as `FlatRow::sync` binds the visible window.
fn pooled_tree(doc: &mut Document) {
	static FILES: LazyLock<Vec<TreeItem>> = LazyLock::new(files);
	let panel = window(doc);
	let mut list = NodeId::default();
	ui!(retain doc, panel =>
		<nav class="tree-pane">
			<label class="tree-filter"><i:funnel/><input placeholder="Filter files"/></label>
			<div class="tree-body">
				<div ref={&mut list} style="position:relative;flex:none;width:100%"/>
			</div>
		</nav>
	);
	let rows = flatten(&FILES, &|item| item.open);
	doc.set_uniform_items(list, ItemSelection::Widget, rows.len(), TREE_ROW);
	doc.on_item_demand(list, move |doc, list| {
		doc.bind_item_rows(list, |doc, i, _, old| {
			let node = old.unwrap_or_else(|| {
				let node = doc.create(Tag::Div);
				doc.style(node)
					.set(aiden_ui::css::Property::Height, TREE_ROW);
				node
			});
			let row = rows[i];
			ui!(patch doc, node => <div class:on={row.item.id == "crates/files/src/model.rs"}/>);
			row.sync(doc, node);
			node
		});
	});
	stage(doc, panel);
}

/// The form-control pages' viewport (CSS px).
const CONTROLS_SIZE: (u32, u32) = (1120, 760);

/// The control pages' frame: cards on the panel, and the split window the
/// dialog is scoped to.
const CONTROLS_CSS: &str = "
.gx-page{position:absolute;inset:0;display:flex;flex-wrap:wrap;align-content:flex-start;gap:18px;\
                            padding:26px;background:var(--bg-3)}
.gx-card{width:338px;display:flex;flex-direction:column;gap:12px;padding:16px 18px \
                            18px;border-radius:12px;background:var(--bg-4);box-shadow:0 0 0 1px \
                            var(--l2),0 1px 2px rgba(0,0,0,.03)}
.gx-card.tall{height:334px}
.gx-t{margin:0;font-size:12.5px;font-weight:500;color:var(--t3)}
.gx-row{display:flex;align-items:center;flex-wrap:wrap;gap:10px 14px}
.gx-col{display:flex;flex-direction:column;align-items:flex-start;gap:10px}
.gx-col>.fld{align-self:stretch}
.gx-split{height:196px;border-radius:10px;overflow:hidden;box-shadow:inset 0 0 0 1px var(--l2)}
.gx-fill{flex:1;display:grid;place-items:center;font:12px var(--mono);color:var(--t3)}
.gx-win{position:absolute;inset:0;display:flex;padding:8px;background:var(--bg-2)}
.gx-win>.sv{border-radius:16px;overflow:hidden;background:var(--bg-3);box-shadow:0 0 0 1px \
                            var(--l1),0 30px 80px -40px rgba(24,30,70,.28)}
.gx-lines{display:flex;flex-direction:column;gap:12px;padding:22px 26px}
.gx-line{height:12px;border-radius:6px;background:var(--fill-2)}
.gx-side{padding:18px;font-size:13px;color:var(--t3)}
";

/// Presses `key` on the focused element.
fn gx_press(doc: &mut Document, key: Key) {
	let event = InputEvent::KeyDown {
		key,
		mods: Modifiers::default(),
		repeat: false,
		physical: Default::default(),
	};
	doc.handle_input(event);
}

/// Select options whose shown labels are also their values.
fn options<const N: usize>(values: [&str; N]) -> Vec<SelectOption<String>> {
	values
		.into_iter()
		.map(|s| SelectOption::new(s.to_owned(), s))
		.collect()
}

/// Form controls: a context menu opened from the keyboard with its Export
/// submenu open, selects (plain, compact mono, empty) and a combo,
/// checkboxes (on, off, mixed, disabled), text / invalid / number / search
/// fields, a row split holding a column split, and color wells.
fn controls(doc: &mut Document) {
	let body = doc.body();
	doc.set_style(body, "margin:0");
	let encodings = vec![
		SelectOption::new("utf8".to_owned(), "UTF-8"),
		SelectOption::new("utf16".to_owned(), "UTF-16").detail("le"),
		SelectOption::new("latin1".to_owned(), "Latin-1"),
	];
	let types = options(["INTEGER", "TEXT", "BLOB", "REAL", "NUMERIC"]);
	let suggestions = ["INTEGER", "TEXT", "VARCHAR(255)", "BLOB"].map(String::from);
	let range = NumberRange { min: 512, max: 65_536, step: 512 };
	let mut menu_card = NodeId::default();
	let mut split = NodeId::default();
	ui!(retain doc, body =>
		<div class="gx-page">
			<div class="gx-card tall" ref={&mut menu_card}><h3 class="gx-t">"Menu"</h3></div>
			<div class="gx-card">
				<h3 class="gx-t">"Select and combo"</h3>
				<div class="gx-col">
					<div class="gx-row">
						<Select label="Encoding" options={encodings} value={"utf8".into()}/>
						<Select label="Type" sm mono options={types} value={"INTEGER".into()}/>
					</div>
					<Select label="Table" placeholder="Choose a table…" options={options(["users"])}/>
					<Combo label="Type" mono value="VARCHAR(255)" suggestions={suggestions.into()}/>
				</div>
			</div>
			<div class="gx-card">
				<h3 class="gx-t">"Checkbox"</h3>
				<div class="gx-col">
					<Checkbox label="Not null" checked/>
					<Checkbox label="Primary key"/>
					<Checkbox label="Select all columns" state={CheckState::Mixed}/>
					<Checkbox label="Unique" disabled/>
				</div>
			</div>
			<div class="gx-card">
				<h3 class="gx-t">"Fields"</h3>
				<div class="gx-col">
					<TextField label="Table name" mono value="users"/>
					<TextField label="Name" clearable invalid value="1st table"/>
					<NumberField label="Page size" number={4096} unit="bytes" range={range}/>
					<SearchField placeholder="Find in table" keys="⌘F"/>
					<SearchField sm value="alice"/>
				</div>
			</div>
			<div class="gx-card">
				<h3 class="gx-t">"Split"</h3>
				<div class="gx-split">
					<Split ref={&mut split}
						props={Split::default().fraction(0.38).min(60.0, 60.0).label("Resize editor")}/>
				</div>
			</div>
			<div class="gx-card">
				<h3 class="gx-t">"Color"</h3>
				<div class="gx-row">
					<ColorWell label="Text color" value={Some("#3d6fff".into())}/>
					<ColorWell label="Background" none="Default"/>
				</div>
			</div>
		</div>
	);
	let split = Split::handle(doc, split).expect("editor panes");
	ui!(retain doc, split.first => <div class="gx-fill">"tables"</div>);
	let inner = ui!(retain doc, split.second =>
		<Split props={Split::default().axis(Axis::Column).fraction(0.62)
			.min(40.0, 32.0).label("Resize results")}/>
	);
	let inner = Split::handle(doc, inner).expect("result panes");
	ui!(retain doc, inner.first => <div class="gx-fill">"results"</div>);
	ui!(retain doc, inner.second => <div class="gx-fill">"messages"</div>);
	doc.after_layout(menu_card, move |doc| menu(doc, menu_card));
}

/// The context menu over its card, opened from the keyboard down to Export
/// and into its submenu.
fn menu(doc: &mut Document, card: NodeId) {
	let r = doc.rect_now(card).raw();
	let row = |key: &str, label: &str| MenuRow {
		key: key.into(),
		label: label.into(),
		..MenuRow::default()
	};
	// Popup adopts the contents of each leading slot into the corresponding row.
	let mut lead = |icon| {
		let slot = doc.create(Tag::Span);
		doc.append(card, slot);
		ui!(retain doc, slot => <i:{icon}/>);
		Some(slot)
	};
	let spec = MenuSpec {
		items: vec![
			MenuItemSpec::Section { label: "Table users".into() },
			MenuItemSpec::Row(MenuRow {
				lead: lead(Icon::Grid),
				keys: Some("⌘1".into()),
				..row("browse", "Browse table")
			}),
			MenuItemSpec::Row(MenuRow {
				lead: lead(Icon::Copy),
				..row("copy", "Copy create statement")
			}),
			MenuItemSpec::Row(MenuRow { checked: Some(true), ..row("ids", "Show row ids") }),
			MenuItemSpec::Row(MenuRow { checked: Some(false), ..row("wrap", "Wrap long values") }),
			MenuItemSpec::Separator,
			MenuItemSpec::Submenu {
				row:   MenuRow { lead: lead(Icon::Download), ..row("export", "Export") },
				items: vec![
					MenuItemSpec::Row(MenuRow { keys: Some("⌘⇧E".into()), ..row("csv", "CSV…") }),
					MenuItemSpec::Row(row("json", "JSON…")),
					MenuItemSpec::Row(MenuRow { disabled: true, ..row("sql", "SQL dump…") }),
				],
			},
			MenuItemSpec::Row(MenuRow {
				lead: lead(Icon::Pen),
				disabled: true,
				..row("modify", "Modify table…")
			}),
			MenuItemSpec::Separator,
			MenuItemSpec::Row(MenuRow {
				lead: lead(Icon::Trash),
				danger: true,
				..row("delete", "Delete table…")
			}),
		],
		select: Some(0),
		..MenuSpec::default()
	};
	let place = PopupPlace {
		owner:   card,
		home:    card,
		tier:    LayerTier::Menu,
		trap:    InputTrap::None,
		place:   None,
		invoker: None,
		confine: None,
	};
	let popup = ui!(retain doc, card =>
		<Popup props={PopupProps { place, spec }} on:action={move |doc, _, action| {
			let PopupAction::Menu(choice) = action else { return false };
			if !choice.is_empty() {
				ui!(retain doc, card => <span>{choice.as_str()}</span>);
			}
			true
		}}/>
	);
	place_at(doc, popup, r.x + 18.0, r.y + 40.0);
	for key in [Key::Down, Key::Down, Key::Down, Key::Down, Key::Right] {
		gx_press(doc, key);
	}
}

/// A form dialog scoped to the left pane of a split window: header icon,
/// title, subtitle and tabs; a section of rows (field, select, checkboxes),
/// a two-column section with an inline error and a color well whose picker
/// is open; help text, an error banner and the footer (Show SQL lead,
/// Cancel, Save ⌘⏎).
fn dialog(doc: &mut Document) {
	let body = doc.body();
	doc.set_style(body, "margin:0");
	let mut split = NodeId::default();
	ui!(retain doc, body =>
		<div class="gx-win">
			<Split ref={&mut split}
				props={Split::default().fraction(0.76).min(420.0, 160.0).label("Resize sidebar")}/>
		</div>
	);
	let split = Split::handle(doc, split).expect("window panes");
	let widths = [62u8, 88, 74, 91, 55, 80, 67, 85, 72, 60, 90, 77, 58, 83, 70, 64, 92, 75, 81, 69];
	ui!(retain doc, split.first =>
		<div class="gx-lines">
			for (i, width) in widths.into_iter().enumerate(), key = i {
				<div class="gx-line" style:width={aiden_ui::css::Length::Percent(f32::from(width))}/>
			}
		</div>
	);
	ui!(retain doc, split.second => <div class="gx-side">"Schema"</div>);
	doc.after_layout(split.first, move |doc| edit_table(doc, split.first));
}

/// Opens the table form over the editor pane, not the sidebar.
fn edit_table(doc: &mut Document, pane: NodeId) {
	let tabs = [("fields", "Fields"), ("constraints", "Constraints"), ("sql", "SQL")]
		.into_iter()
		.map(|(v, l)| (v.to_owned(), l.to_owned()))
		.collect();
	let props = Dialog::new("Edit table")
		.subtitle("main.users · 4 columns")
		.icon(Icon::Database)
		.size(DialogSize::Md)
		.tabs_action(tabs, "fields")
		.primary_action("Save")
		.button_action("Show SQL", Side::Lead);
	let layer = ui!(retain doc, pane => <Dialog props={props}/>);
	let dlg = doc
		.component_state::<Dialog>(layer)
		.expect("open dialog")
		.handle;

	let rows = form::section(doc, dlg.body, None);
	let name = form::row(doc, rows, "Table name");
	let table = ui!(retain doc, name.control => <TextField mono value="users"/>);
	let schema = form::row(doc, rows, "Schema");
	let database = ui!(retain doc, schema.control =>
		<Select options={options(["main", "temp"])} value={"main".into()}/>
	);
	let opts = form::bare(doc, rows);
	ui!(retain doc, opts.control => <Checkbox label="Without rowid"/>);
	ui!(retain doc, opts.control => <Checkbox label="Strict" checked/>);

	let section = form::section(doc, dlg.body, Some("Column"));
	let [left, right] = form::columns(doc, section);
	let col = form::row(doc, left, "Name");
	ui!(retain doc, col.control => <TextField mono value="email"/>);
	col.set_error(doc, Some("A column named email already exists"));
	let ty = form::row(doc, left, "Type");
	ui!(retain doc, ty.control =>
		<Combo mono value="TEXT" suggestions={["INTEGER", "TEXT", "BLOB"].map(String::from).into()}/>
	);
	let def = form::row(doc, right, "Default");
	ui!(retain doc, def.control => <TextField mono placeholder="NULL"/>);
	let collation = form::row(doc, right, "Collation");
	ui!(retain doc, collation.control =>
		<Select mono options={options(["BINARY", "NOCASE", "RTRIM"])} value={"NOCASE".into()}/>
	);
	let color = form::row(doc, left, "Color");
	let well = ui!(retain doc, color.control =>
		<ColorWell label="Color" value={Some("#2fae74".into())} none="Default"
			recent={["#e5484d", "#2fae74", "#6e56cf"].map(String::from).into()}/>
	);
	let help = form::help(
		doc,
		dlg.body,
		"Saving rebuilds the table in one transaction; nothing changes until then.",
	);
	dlg.set_error(doc, Some("near \"FORM\": syntax error"));
	let fields = doc.parent(rows).expect("table section");
	let column = doc.parent(section).expect("column section");
	doc.on_action::<DialogAction>(layer, move |doc, action| {
		let tab = match action {
			DialogAction::Tab(value) => value.as_str(),
			DialogAction::Extra(_) => {
				dlg.tabs.expect("header tabs").set_value(doc, "sql");
				"sql"
			},
			DialogAction::Primary => {
				dlg.shake(doc);
				return true;
			},
			DialogAction::Close => return false,
		};
		let sql = tab == "sql";
		doc.set_attr(fields, "hidden", sql);
		doc.set_attr(column, "hidden", tab != "fields");
		doc.set_attr(help, "hidden", sql);
		let preview = sql.then(|| {
			let schema = Select::current(doc, database).expect("selected schema");
			let name = doc
				.component_state::<TextField>(table)
				.expect("table name")
				.field()
				.value(doc);
			format!("INSERT INTO new_users SELECT * FORM {schema}.\"{}\";", name.replace('"', "\"\""))
		});
		ui!(retain doc, dlg.body => <pre class="mono" hidden={!sql}>{preview}</pre>);
		true
	});
	dlg.focus_first(doc);
	// Use the well's own picker so a choice updates the swatch and recent
	// colors.
	doc.after_layout(well, move |doc| {
		doc.click(well);
	});
}
