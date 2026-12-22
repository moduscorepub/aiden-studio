//! The flame graph: one painted canvas drawing a call tree as rows of boxes,
//! each as wide as its share of the samples, callers above callees (an
//! icicle: the outermost calls on top).
//!
//! The view keeps a [`Flame`] the painter reads: the tree, the horizontal
//! span shown (shares of the root, `0..1`; zooming narrows it, animated on
//! the painter's clock), the vertical scroll, the hovered and selected
//! nodes and the frames a search or a picked function lights (the rest
//! fade). Only boxes in view and wider than [`MIN_W`] are drawn; labels
//! are shaped once per frame and cut with an ellipsis to their box, kept at
//! the canvas's left edge when the box starts off it.
//!
//! Colors come from the canvas's custom properties (`--fl-0` … `--fl-7` by
//! crate or namespace, else by binary; `--fl-app` for the process's own
//! crate; `--fl-idle`, `--fl-thread`, `--fl-ink`, `--fl-ring`, `--fl-sel`),
//! so both themes are the sheet's. Each function's box is a shade of its
//! family's color, the shade fixed by its name.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[cfg(native)]
use aiden_math::Rect;
use aiden_math::Size;
use aiden_ui::{
	PaintCx, Painted, VarColor,
	color::Rgba,
	css::{Property, Value},
	gfx,
	style::{font_smoothing, text_snap, text_style},
	text::{self, GlyphMask, InlineItem, Paragraph, ParagraphStyle, WhiteSpace},
};

use crate::profiling::{Label, Profile, Tree, compact, short};

/// A row's height at the default font (px).
pub const ROW: f32 = 20.0;
/// The labels' font size at the default font (px).
const FONT: f32 = 11.5;
/// Space above the first row (px).
const PAD: f32 = 4.0;
/// The narrowest box drawn (px): narrower ones and everything under them
/// are left out.
pub const MIN_W: f32 = 0.75;
/// The narrowest box labeled (px).
const LABEL_W: f32 = 26.0;
/// The narrowest a hovered or selected box's ring is drawn (px).
const MARK_W: f32 = 4.0;
/// A label's inset from its box's left edge (px).
const INSET: f32 = 5.0;
/// How long a zoom glides (ms).
const GLIDE_MS: f64 = 340.0;
/// The narrowest span a zoom reaches (a share of the root).
const MIN_SPAN: f64 = 1e-7;
/// The binary colors (`--fl-0` …).
const HUES: usize = 8;

/// Where a box's color comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tone {
	/// The palette slot (`--fl-N`, then app, idle, thread).
	slot:  usize,
	/// How far the shade moves toward white (positive) or black, by name.
	shade: f32,
}

/// The palette slots past the binary colors.
const APP: usize = HUES;
/// Blocking waits.
const IDLE: usize = HUES + 1;
/// Thread rows.
const THREAD: usize = HUES + 2;
/// Every fill slot.
const FILLS: usize = HUES + 3;
/// The custom properties of the fill slots.
const FILL_VARS: [&str; FILLS] = [
	"--fl-0",
	"--fl-1",
	"--fl-2",
	"--fl-3",
	"--fl-4",
	"--fl-5",
	"--fl-6",
	"--fl-7",
	"--fl-app",
	"--fl-idle",
	"--fl-thread",
];

/// A zoom gliding from one span to another.
#[derive(Clone, Copy, Debug)]
struct Glide {
	/// The span it starts from.
	from:  [f64; 2],
	/// The span it ends at.
	to:    [f64; 2],
	/// When it started (document ms).
	start: f64,
}

/// What the painter keeps between paints.
#[derive(Default)]
struct Cache {
	/// Labels by node label, shaped at `size`.
	labels:   HashMap<Label, Paragraph>,
	/// "…", shaped.
	ellipsis: Option<Paragraph>,
	/// The font size and family the labels were shaped in.
	size:     Option<(f32, Value)>,
	/// Fill colors by slot.
	fills:    [VarColor; FILLS],
	/// Label ink, ring, selection.
	inks:     [VarColor; 3],
	/// Nodes to visit (reused).
	stack:    Vec<u32>,
	/// Glyphs to emit (reused).
	glyphs:   Vec<gfx::GlyphInstance>,
	/// The focus's ancestors (reused).
	above:    Vec<u32>,
	/// The hovered and selected boxes (reused).
	marks:    Vec<(u32, gfx::Rect)>,
}

/// What the canvas shows: kept by the view, read by its painter.
pub struct Flame {
	/// The profile the tree is of.
	pub profile:  Option<Rc<Profile>>,
	/// The call tree drawn.
	pub tree:     Option<Rc<Tree>>,
	/// The span asked for (shares of the root).
	span:         [f64; 2],
	/// The span last painted (hit tests use it).
	shown:        [f64; 2],
	/// A zoom in flight.
	glide:        Option<Glide>,
	/// Vertical scroll (window px).
	pub top:      f32,
	/// The node zoomed into (0: the root).
	pub focus:    u32,
	/// The node under the pointer.
	pub hover:    Option<u32>,
	/// The selected node.
	pub selected: Option<u32>,
	/// Frames a search or a picked function lights, by frame; `None`:
	/// nothing lit, nothing fades.
	pub lit:      Option<Rc<Vec<bool>>>,
	/// The font size over the default (`--tn-zoom`).
	pub zoom:     f32,
	/// The canvas's content size (window px), as laid out or last painted.
	pub size:     Size,
	/// Each frame's color.
	tones:        Vec<Tone>,
	/// Each thread's color shade.
	threads:      Vec<f32>,
	/// The painter's caches.
	cache:        Cache,
}

impl Default for Flame {
	fn default() -> Self {
		Self {
			profile:  None,
			tree:     None,
			span:     [0.0, 1.0],
			shown:    [0.0, 1.0],
			glide:    None,
			top:      0.0,
			focus:    0,
			hover:    None,
			selected: None,
			lit:      None,
			zoom:     1.0,
			size:     Size::ZERO,
			tones:    Vec::new(),
			threads:  Vec::new(),
			cache:    Cache::default(),
		}
	}
}

/// A stable 64-bit hash of `text` (FNV-1a): colors stay put across runs.
fn hash(text: &str) -> u64 {
	aiden_hash::fnv1a_64(text.as_bytes())
}

/// A shade in `-0.07..=0.07` picked by `text`.
fn shade(text: &str) -> f32 {
	#[expect(clippy::cast_precision_loss, reason = "a value below 15")]
	let step = (hash(text) % 15) as f32;
	(step - 7.0) * 0.01
}

/// `n` as a float for geometry.
#[expect(clippy::cast_precision_loss, reason = "sample counts stay far below 2^53")]
const fn float(n: u64) -> f64 {
	n as f64
}

/// Window px from a geometry float.
#[expect(clippy::cast_possible_truncation, reason = "canvas geometry in px")]
const fn px(x: f64) -> f32 {
	x as f32
}

impl Flame {
	/// Shows `tree` of `profile`, keeping the span (a new shape of the same
	/// profile) unless `reset`.
	pub fn set(&mut self, profile: Rc<Profile>, tree: Rc<Tree>, reset: bool) {
		let fresh = self
			.profile
			.as_ref()
			.is_none_or(|p| !Rc::ptr_eq(p, &profile));
		if fresh {
			self.tones = tones(&profile);
			self.threads = profile.threads.iter().map(|t| shade(t)).collect();
			self.cache.labels.clear();
		}
		self.profile = Some(profile);
		self.tree = Some(tree);
		self.hover = None;
		if reset {
			self.span = [0.0, 1.0];
			self.shown = self.span;
			self.glide = None;
			self.top = 0.0;
			self.focus = 0;
			self.selected = None;
		}
	}

	/// Drops the profile.
	pub fn clear(&mut self) {
		*self = Self { zoom: self.zoom, ..Self::default() };
	}

	/// A row's height (window px).
	pub fn row(&self) -> f32 {
		ROW * self.zoom
	}

	/// The tallest scroll.
	pub fn max_top(&self) -> f32 {
		let Some(tree) = &self.tree else {
			return 0.0;
		};
		#[expect(clippy::cast_precision_loss, reason = "tree depths stay small")]
		let rows = tree.depth as f32;
		(PAD * self.zoom + rows * self.row() + self.row() - self.size.h).max(0.0)
	}

	/// Scrolls by `dy` window px (clamped).
	pub fn scroll(&mut self, dy: f32) -> bool {
		let top = (self.top + dy).clamp(0.0, self.max_top());
		let moved = (top - self.top).abs() > 0.01;
		self.top = top;
		moved
	}

	/// The span last painted (shares of the root).
	pub const fn shown(&self) -> [f64; 2] {
		self.shown
	}

	/// Whether the span is narrower than the whole.
	pub fn zoomed(&self) -> bool {
		self.span[1] - self.span[0] < 1.0 - 1e-9
	}

	/// Brings the span shown up to document time `now`: a glide in flight
	/// eases toward its end. Whether one still flies.
	pub fn advance(&mut self, now: f64) -> bool {
		let Some(glide) = self.glide else {
			self.shown = self.span;
			return false;
		};
		let t = ((now - glide.start) / GLIDE_MS).clamp(0.0, 1.0);
		if t >= 1.0 {
			self.shown = glide.to;
			self.glide = None;
			return false;
		}
		let e = 1.0 - (1.0 - t).powi(4);
		self.shown = [
			glide.from[0] + (glide.to[0] - glide.from[0]) * e,
			glide.from[1] + (glide.to[1] - glide.from[1]) * e,
		];
		true
	}

	/// Zooms to `node`'s width (gliding from document time `now`) and makes
	/// it the focus; the rows scroll so it shows.
	pub fn zoom_to(&mut self, node: u32, now: f64) {
		let Some(tree) = &self.tree else {
			return;
		};
		let total = float(tree.nodes[0].total).max(1.0);
		let n = &tree.nodes[node as usize];
		let to = if node == 0 {
			[0.0, 1.0]
		} else {
			[float(n.start) / total, float(n.start + n.total) / total]
		};
		#[expect(clippy::cast_precision_loss, reason = "tree depths stay small")]
		let depth = n.depth.saturating_sub(1) as f32;
		let y = PAD * self.zoom + depth * self.row();
		if y < self.top {
			self.top = (y - self.row()).max(0.0);
		} else if self.size.h > 0.0 && y + self.row() > self.top + self.size.h {
			self.top = (y + 2.0 * self.row() - self.size.h).clamp(0.0, self.max_top());
		}
		self.focus = node;
		self.advance(now);
		self.span = to;
		self.glide = (self.size.w > 0.0).then_some(Glide { from: self.shown, to, start: now });
		if self.glide.is_none() {
			self.shown = to;
		}
	}

	/// Zooms the span by `factor` (below 1: in) around the share at canvas
	/// x `at` (window px from its left edge), at once.
	pub fn zoom_at(&mut self, at: f32, factor: f64) {
		if self.size.w <= 0.0 {
			return;
		}
		let [x0, x1] = self.shown;
		let anchor = x0 + f64::from(at / self.size.w) * (x1 - x0);
		let width = ((x1 - x0) * factor).clamp(MIN_SPAN, 1.0);
		let left = anchor - (anchor - x0) * width / (x1 - x0);
		self.set_span(left, width);
	}

	/// Pans the span by `dx` window px, at once.
	pub fn pan(&mut self, dx: f32) -> bool {
		if self.size.w <= 0.0 || !self.zoomed() {
			return false;
		}
		let [x0, x1] = self.shown;
		let width = x1 - x0;
		let left = x0 + f64::from(dx / self.size.w) * width;
		let was = self.shown;
		self.set_span(left, width);
		was != self.shown
	}

	/// Brings `node` into view at once: the rows scroll to it and, when its
	/// box lies off the canvas, the span slides to center it (zooming out to
	/// its width when it is wider than the span).
	pub fn reveal(&mut self, node: u32) {
		let Some((start, end, depth)) = self.tree.as_ref().and_then(|tree| {
			let n = tree.nodes.get(node as usize)?;
			let total = float(tree.nodes[0].total).max(1.0);
			Some((float(n.start) / total, float(n.start + n.total) / total, n.depth))
		}) else {
			return;
		};
		let [x0, x1] = self.span;
		if start < x0 || end > x1 {
			let width = (x1 - x0).max(end - start);
			self.set_span(f64::midpoint(start, end) - width * 0.5, width);
		}
		#[expect(clippy::cast_precision_loss, reason = "tree depths stay small")]
		let y = PAD * self.zoom + depth.saturating_sub(1) as f32 * self.row();
		if y < self.top {
			self.top = y;
		} else if self.size.h > 0.0 && y + self.row() > self.top + self.size.h {
			self.top = (y + self.row() - self.size.h).clamp(0.0, self.max_top());
		}
	}

	/// Shows `width` of the root from `left`, kept inside `0..1`.
	fn set_span(&mut self, left: f64, width: f64) {
		let left = left.clamp(0.0, 1.0 - width);
		self.span = [left, left + width];
		self.shown = self.span;
		self.glide = None;
	}

	/// The node drawn at canvas point (`x`, `y`) (window px from its top
	/// left).
	pub fn hit(&self, x: f32, y: f32) -> Option<u32> {
		let tree = self.tree.as_ref()?;
		if self.size.w <= 0.0 || x < 0.0 || x > self.size.w {
			return None;
		}
		let row = (y + self.top - PAD * self.zoom) / self.row();
		if row < 0.0 {
			return None;
		}
		#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a row index")]
		let depth = row.floor() as u32 + 1;
		if depth > tree.depth {
			return None;
		}
		let total = float(tree.nodes[0].total);
		let [x0, x1] = self.shown;
		let share = x0 + f64::from(x / self.size.w) * (x1 - x0);
		let sample = share * total;
		let mut at = 0u32;
		for _ in 0..depth {
			at = tree.nodes[at as usize]
				.children
				.iter()
				.copied()
				.find(|&c| {
					let n = &tree.nodes[c as usize];
					float(n.start) <= sample && sample < float(n.start + n.total)
				})?;
		}
		let n = &tree.nodes[at as usize];
		let width = float(n.total) / total / (x1 - x0) * f64::from(self.size.w);
		(width >= f64::from(MIN_W)).then_some(at)
	}

	/// Node `node`'s box in canvas coordinates (window px from its top
	/// left): left, top, width, height.
	#[cfg(native)]
	pub fn rect(&self, node: u32) -> Option<Rect> {
		let tree = self.tree.as_ref()?;
		let n = tree.nodes.get(node as usize)?;
		let total = float(tree.nodes[0].total).max(1.0);
		let [x0, x1] = self.shown;
		let k = f64::from(self.size.w) / (x1 - x0);
		let left = px((float(n.start) / total - x0) * k);
		let width = px(float(n.total) / total * k);
		#[expect(clippy::cast_precision_loss, reason = "tree depths stay small")]
		let top = PAD * self.zoom + n.depth.saturating_sub(1) as f32 * self.row() - self.top;
		Some(Rect::new(left, top, width, self.row()))
	}
}

/// What colors frame `name` in `module`: its crate or namespace
/// (`aiden_ui` in `<aiden_ui::tree::Document>::flush`, `CA` in
/// `CA::Transaction::commit()`), else its binary.
fn family<'a>(name: &'a str, module: &'a str) -> &'a str {
	let bare = name
		.trim_start_matches(['<', '&', '*', '(', '[', ' '])
		.trim_start_matches("dyn ")
		.trim_start_matches("mut ");
	match bare.split_once("::") {
		Some((head, _))
			if !head.is_empty() && head.chars().all(|c| c.is_alphanumeric() || c == '_') =>
		{
			head
		},
		_ => module,
	}
}

/// Each frame's color: its family's slot ([`family`]; the process's own
/// crate gets [`APP`], blocking waits [`IDLE`]) and a shade by its name.
fn tones(profile: &Profile) -> Vec<Tone> {
	let own = profile.meta.process.replace('-', "_");
	let own_crate = format!("_{own}");
	profile
		.frames
		.iter()
		.map(|f| {
			let module = f
				.module
				.and_then(|m| profile.modules.get(m as usize))
				.map_or_default(String::as_str);
			let family = family(&f.name, module);
			let slot = if f.idle {
				IDLE
			} else if !own.is_empty() && (family == own || family.ends_with(&own_crate)) {
				APP
			} else {
				#[expect(clippy::cast_possible_truncation, reason = "below HUES")]
				let slot = (hash(family) % HUES as u64) as usize;
				slot
			};
			Tone { slot, shade: shade(&f.name) }
		})
		.collect()
}

/// `color` moved toward white by `shade` (toward black when negative).
fn tint(color: Rgba, shade: f32) -> Rgba {
	let toward = if shade >= 0.0 { 1.0 } else { 0.0 };
	let t = shade.abs();
	let [r, g, b, a] = color.0;
	Rgba::new(r + (toward - r) * t, g + (toward - g) * t, b + (toward - b) * t, a)
}

/// A canvas showing the flame graph its profiler view shares.
pub struct Canvas(pub Rc<RefCell<Flame>>);

impl Painted for Canvas {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		paint(&mut self.0.borrow_mut(), cx);
	}

	/// Never culled: painting keeps the graph's size and animation current.
	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// Brings the shaping font up to date; true when it changed.
fn sync_font(cache: &mut Cache, cx: &PaintCx<'_>, size: f32) -> bool {
	let family = cx.style.get(Property::FontFamily);
	if cache
		.size
		.as_ref()
		.is_some_and(|(s, f)| *s == size && f == family)
	{
		return false;
	}
	cache.size = Some((size, family.clone()));
	cache.labels.clear();
	cache.ellipsis = None;
	true
}

/// `text` shaped in the canvas's font at `size`.
fn shape(cx: &mut PaintCx<'_>, text: &str, size: f32) -> Paragraph {
	let mut style = text_style(cx.style);
	style.size = size;
	style.weight = 400.0;
	style.letter_spacing = 0.0;
	let item = InlineItem::Text { text: text.to_owned(), style, span: 0 };
	let para = ParagraphStyle { white_space: WhiteSpace::Pre, ..ParagraphStyle::default() };
	text::layout(cx.fonts, &[item], None, &para)
}

/// What a node's label says.
fn label_text(profile: &Profile, label: Label) -> String {
	match label {
		Label::Root => String::from("all"),
		Label::Thread(t) => profile.threads[t as usize].clone(),
		Label::Frame(f) => compact(&short(&profile.frames[f as usize].name)).into_owned(),
	}
}

/// Paints `f` into the content box of `cx`.
#[expect(clippy::too_many_lines, reason = "one pass over the visible tree")]
fn paint(f: &mut Flame, cx: &mut PaintCx<'_>) {
	let content = cx.content.raw();
	f.size = content.size();
	let (Some(profile), Some(tree)) = (f.profile.clone(), f.tree.clone()) else {
		return;
	};
	let total = tree.nodes[0].total;
	if total == 0 || content.w <= 0.0 || content.h <= 0.0 {
		return;
	}
	let _span = tracing::trace_span!("flame_paint", nodes = tree.nodes.len()).entered();
	if f.advance(cx.now) {
		cx.request_frame();
	}
	f.top = f.top.clamp(0.0, f.max_top());
	let scale = cx.scale;
	let snap = |v: f32| (v * scale).round() / scale;
	let zoom = f.zoom;
	let row = ROW * zoom;
	let font = FONT * zoom;
	let cache = &mut f.cache;
	sync_font(cache, cx, font);
	for (color, name) in cache.fills.iter_mut().zip(FILL_VARS) {
		color.sync(cx.style, name);
	}
	for (color, name) in cache
		.inks
		.iter_mut()
		.zip(["--fl-ink", "--fl-ring", "--fl-sel"])
	{
		color.sync(cx.style, name);
	}
	let ink = cache.inks[0].get(Rgba::new(0.1, 0.1, 0.1, 1.0));
	let ring = cache.inks[1].get(Rgba::new(0.0, 0.0, 0.0, 0.5));
	let sel = cache.inks[2].get(Rgba::new(0.2, 0.4, 1.0, 1.0));
	let smoothing = font_smoothing(cx.style);
	let mask = GlyphMask::new(smoothing, ink.to_rgba8().rgb());
	let snapping = text_snap(cx.style);
	if cache.ellipsis.is_none() {
		cache.ellipsis = Some(shape(cx, "…", font));
	}
	let ellipsis_w = cache
		.ellipsis
		.as_ref()
		.and_then(|p| p.lines.first())
		.map_or(8.0, |l| l.width);
	let baseline = {
		let probe = cache
			.ellipsis
			.as_ref()
			.and_then(|p| p.lines.first())
			.map_or((row * 0.7, row), |l| (l.baseline, l.height));
		(row - probe.1) * 0.5 + probe.0
	};
	let [x0, x1] = f.shown;
	let k = f64::from(content.w) / (x1 - x0);
	let whole = float(total);
	let left_of = |s: u64| content.x + px((float(s) / whole - x0) * k);
	let right_edge = content.right();
	let bottom = content.bottom();
	let pad = PAD * zoom;
	// The focus's ancestors span the canvas: they fade behind it.
	let mut above = std::mem::take(&mut cache.above);
	above.clear();
	if (f.focus as usize) < tree.nodes.len() {
		let mut at = tree.nodes[f.focus as usize].parent;
		while at != 0 {
			above.push(at);
			at = tree.nodes[at as usize].parent;
		}
	}
	cx.scene.push_clip(content, gfx::Radii::ZERO);
	let mut stack = std::mem::take(&mut cache.stack);
	let mut glyphs = std::mem::take(&mut cache.glyphs);
	let mut marks = std::mem::take(&mut cache.marks);
	marks.clear();
	stack.clear();
	stack.extend(tree.nodes[0].children.iter().rev());
	while let Some(id) = stack.pop() {
		let node = &tree.nodes[id as usize];
		let left = left_of(node.start);
		let right = left_of(node.start + node.total);
		if right < content.x || left > right_edge || right - left < MIN_W {
			continue;
		}
		#[expect(clippy::cast_precision_loss, reason = "tree depths stay small")]
		let y = content.y + pad + (node.depth - 1) as f32 * row - f.top;
		if y > bottom {
			continue;
		}
		stack.extend(node.children.iter().rev());
		if y + row < content.y {
			continue;
		}
		let x = snap(left.max(content.x - 2.0));
		let r = snap(right.min(right_edge + 2.0));
		let w = r - x;
		let gap = if w > 3.0 { 1.0 } else { 0.0 };
		let rect = gfx::Rect::new(x, snap(y), (w - gap).max(MIN_W), snap(row - 1.0));
		let (slot, shade) = match node.label {
			Label::Frame(frame) => {
				let t = f.tones[frame as usize];
				(t.slot, t.shade)
			},
			Label::Thread(t) => (THREAD, f.threads.get(t as usize).copied().unwrap_or(0.0)),
			Label::Root => (THREAD, 0.0),
		};
		let base = cache.fills[slot].get(Rgba::new(0.85, 0.6, 0.4, 1.0));
		let mut fill = tint(base, shade);
		let lit = match (&f.lit, node.label) {
			(None, _) => true,
			(Some(lit), Label::Frame(frame)) => lit.get(frame as usize).copied().unwrap_or(false),
			(Some(_), _) => false,
		};
		let faded = !lit || (f.focus != 0 && above.contains(&id));
		if faded {
			fill = fill.fade(if lit { 0.55 } else { 0.28 });
		}
		let radius = if rect.w > 6.0 { 3.0 } else { 0.0 };
		cx.scene
			.fill(rect, gfx::Radii::all(radius), &gfx::Paint::Solid(fill));
		if f.hover == Some(id) || f.selected == Some(id) {
			marks.push((id, rect));
		}
		// The label, kept on the canvas when its box starts off it.
		let text_x = x.max(content.x) + INSET * zoom;
		let avail = r.min(right_edge) - text_x - INSET * zoom * 0.6;
		if avail < LABEL_W * zoom * 0.6 || w < LABEL_W * zoom {
			continue;
		}
		let para = cache
			.labels
			.entry(node.label)
			.or_insert_with(|| shape(cx, &label_text(&profile, node.label), font));
		let Some(line) = para.lines.first() else {
			continue;
		};
		let fits = line.width <= avail;
		let limit = if fits { avail } else { avail - ellipsis_w };
		let base_y = snap(y + baseline);
		glyphs.clear();
		let mut cut = None;
		'runs: for run in &line.runs {
			let run_glyphs = para.run_glyphs(cx.fonts, run, mask, snapping, scale);
			for (i, g) in run.glyphs.iter().enumerate() {
				let end = run.glyphs.get(i + 1).map_or(run.x + run.width, |n| n.x);
				if !fits && end > limit {
					cut = Some(g.x);
					break 'runs;
				}
				let (key, pen) = run_glyphs.key(g, (text_x + g.x) * scale);
				glyphs.push(gfx::GlyphInstance {
					key: gfx::GlyphKey(key.0),
					x:   pen / scale,
					y:   snap(base_y + g.y),
				});
			}
		}
		if let (Some(at), Some(dots)) = (cut, &cache.ellipsis) {
			if glyphs.is_empty() {
				continue;
			}
			if let Some(line) = dots.lines.first() {
				for run in &line.runs {
					let run_glyphs = dots.run_glyphs(cx.fonts, run, mask, snapping, scale);
					for g in &run.glyphs {
						let (key, pen) = run_glyphs.key(g, (text_x + at + g.x) * scale);
						glyphs.push(gfx::GlyphInstance {
							key: gfx::GlyphKey(key.0),
							x:   pen / scale,
							y:   snap(base_y + g.y),
						});
					}
				}
			}
		}
		let ink = if faded { ink.fade(0.45) } else { ink };
		cx.scene.glyphs(&glyphs, &gfx::Paint::Solid(ink));
	}
	// The hovered and selected boxes, over their neighbors.
	for &(id, rect) in &marks {
		// A sliver's ring still shows: it grows around the box's middle.
		let rect = if rect.w < MARK_W {
			gfx::Rect::new(rect.center().x - MARK_W * 0.5, rect.y, MARK_W, rect.h)
		} else {
			rect
		};
		let radius = gfx::Radii::all(if rect.w > 6.0 { 3.0 } else { 1.0 });
		if f.selected == Some(id) {
			cx.scene.ring(rect, radius, 2.0, &gfx::Paint::Solid(sel));
		} else {
			cx.scene
				.fill(rect, radius, &gfx::Paint::Solid(ring.fade(0.35)));
			cx.scene.ring(rect, radius, 1.0, &gfx::Paint::Solid(ring));
		}
	}
	// A scroll thumb while the rows outgrow the canvas.
	let max_top = f.max_top();
	if max_top > 0.0 {
		let span = content.h + max_top;
		let h = (content.h * content.h / span).max(24.0);
		let y = content.y + (content.h - h) * (f.top / max_top);
		let thumb = gfx::Rect::new(right_edge - 5.0, y + 2.0, 3.0, h - 4.0);
		cx.scene
			.fill(thumb, gfx::Radii::all(1.5), &gfx::Paint::Solid(ring.fade(0.5)));
	}
	cx.scene.pop_clip();
	f.cache.stack = stack;
	f.cache.glyphs = glyphs;
	f.cache.above = above;
	f.cache.marks = marks;
}
