//! A node's primary font metrics and CSS `ch`, plus a separate measured
//! horizontal zero advance for terminal cells.

use std::{
	cell::{Cell, Ref, RefCell, RefMut},
	rc::Rc,
};

use aiden_hash::HashMap;

use crate::{
	ComputedStyle, Document, NodeId,
	css::{FontLengthMetrics, Length, Property, Value},
	text,
};

/// Document-local font matching and metric caches for computed lengths. SVG
/// also needs them from immutable geometry queries, so the matching backend
/// is made from the document's registrations on first use, not at every pass.
#[derive(Default)]
pub struct LengthMemos(RefCell<Option<LengthBackend>>);

struct LengthBackend {
	generation: u64,
	fonts:      text::FontSystem,
}

/// The font registrations available where lengths are being evaluated.
#[derive(Clone, Copy)]
pub struct LengthSource<'a> {
	pub(crate) memos: &'a LengthMemos,
	pub(crate) fonts: FontSource<'a>,
}

#[derive(Clone, Copy)]
pub enum FontSource<'a> {
	Document(&'a text::FontSystem),
	Paint(&'a dyn PaintFonts),
}

/// Allows disjoint evaluator callbacks to reborrow the live font system
/// without exposing the lifetime of the renderer's original mutable loan.
pub trait PaintFonts {
	fn borrow_fonts(&self) -> RefMut<'_, text::FontSystem>;
}

impl PaintFonts for RefCell<&mut text::FontSystem> {
	fn borrow_fonts(&self) -> RefMut<'_, text::FontSystem> {
		RefMut::map(self.borrow_mut(), |fonts| &mut **fonts)
	}
}

impl LengthSource<'_> {
	pub(crate) fn resolve(
		self,
		upright: bool,
		style: impl FnOnce() -> text::TextStyle,
	) -> FontLengthMetrics {
		match self.fonts {
			FontSource::Document(fonts) => self.memos.resolve(fonts, upright, style),
			FontSource::Paint(fonts) => primary_lengths(&mut fonts.borrow_fonts(), &style(), upright),
		}
	}
}

impl LengthMemos {
	fn resolve(
		&self,
		fonts: &text::FontSystem,
		upright: bool,
		style: impl FnOnce() -> text::TextStyle,
	) -> FontLengthMetrics {
		let mut stored = self.0.borrow_mut();
		let generation = fonts.cascade_generation();
		if stored
			.as_ref()
			.is_none_or(|old| old.generation != generation)
		{
			*stored = Some(LengthBackend { generation, fonts: fonts.registrations().font_system() });
		}
		primary_lengths(&mut stored.as_mut().unwrap().fonts, &style(), upright)
	}
}

fn primary_lengths(
	fonts: &mut text::FontSystem,
	face: &text::TextStyle,
	upright: bool,
) -> FontLengthMetrics {
	if upright {
		fonts.upright_length_metrics(face)
	} else {
		fonts.length_metrics(face)
	}
}

/// The absolute used line-height when it does not depend on font metrics.
/// `normal` is left to the shared length resolver.
pub fn explicit_line_height(value: &Value, size: f32) -> Option<f32> {
	match value {
		Value::Number(n) => Some(*n * size),
		Value::Length(Length::Px(px)) => Some(*px),
		_ => None,
	}
}

pub fn line_height(style: &ComputedStyle) -> Option<f32> {
	explicit_line_height(style.get(Property::LineHeight), style.font_size())
}

/// The font a node's computed style resolves to, in CSS px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedFont {
	/// The primary font's metrics at the computed size.
	pub metrics:     text::FontMetrics,
	/// The computed `font-size`.
	pub size:        f32,
	/// The computed `line-height` resolved against the metrics.
	pub line_height: f32,
	/// The primary face's `0` advance on the text axis (CSS `ch`).
	pub ch:          f32,
}

/// A node's [`ResolvedFont`] with what it was resolved from: the computed
/// style (held, so its address cannot name another style while cached) and
/// the fonts' [`text::FontSystem::cascade_generation`].
pub struct Memo {
	/// The style it was resolved for.
	style:    Rc<ComputedStyle>,
	/// The cascade generation it was resolved at.
	cascade:  u64,
	/// Independently populated caches: callers reading line metrics or CSS
	/// `ch` don't shape a terminal digit.
	font:     Cell<Option<ResolvedFont>>,
	terminal: Cell<Option<TerminalAdvance>>,
}

#[derive(Clone, Copy)]
struct TerminalAdvance {
	size: f32,
	px:   f32,
}

/// Per-node [`Memo`]s, dropped with their nodes.
pub type Memos = RefCell<HashMap<NodeId, Memo>>;

fn memo<'a>(
	memos: &'a Memos,
	node: NodeId,
	style: &Rc<ComputedStyle>,
	cascade: u64,
) -> Ref<'a, Memo> {
	if let Ok(cached) = Ref::filter_map(memos.borrow(), |entries| {
		entries
			.get(&node)
			.filter(|m| m.cascade == cascade && Rc::ptr_eq(&m.style, style))
	}) {
		return cached;
	}
	memos.borrow_mut().insert(node, Memo {
		style: Rc::clone(style),
		cascade,
		font: Cell::new(None),
		terminal: Cell::new(None),
	});
	Ref::map(memos.borrow(), |entries| &entries[&node])
}

/// `node`'s primary font metrics, independent of terminal shaping.
pub fn resolve(
	fonts: &mut text::FontSystem,
	memos: &Memos,
	node: NodeId,
	style: &Rc<ComputedStyle>,
) -> ResolvedFont {
	let cached = memo(memos, node, style, fonts.cascade_generation());
	if let Some(font) = cached.font.get() {
		return font;
	}
	let face = crate::style::text_style(style);
	let metrics = fonts.metrics(&face);
	let line_height = metrics.line_height(face.line_height, face.size);
	let size = face.size;
	let upright = crate::style::upright_zero(|p| style.get(p));
	let ch = primary_lengths(fonts, &face, upright)
		.zero_advance
		.unwrap_or(crate::css::CH_EM)
		* size;
	let font = ResolvedFont { metrics, size, line_height, ch };
	cached.font.set(Some(font));
	font
}

impl Document {
	/// The font `node`'s computed style resolves to (resolving pending
	/// styles that reach it, without layout); `None` for a removed node.
	/// Cached per node until its computed style or the font cascade
	/// changes.
	pub fn font_metrics(&mut self, node: NodeId) -> Option<ResolvedFont> {
		if !self.contains(node) {
			return None;
		}
		self.resolve_pending_styles(node);
		let style = Rc::clone(&self.nodes[node].style.computed);
		Some(resolve(&mut self.fonts, &self.paint.font_memos, node, &style))
	}

	/// Horizontal advance of a shaped terminal `0` at the grid's font size.
	/// Honors fallback and numerical features but not letter-spacing or CSS
	/// writing mode. Cached separately from [`Self::font_metrics`].
	pub fn terminal_cell_advance(&mut self, node: NodeId, size: f32) -> Option<f32> {
		if !self.contains(node) {
			return None;
		}
		self.resolve_pending_styles(node);
		let style = &self.nodes[node].style.computed;
		let cached = memo(&self.paint.font_memos, node, style, self.fonts.cascade_generation());
		if let Some(advance) = cached.terminal.get()
			&& advance.size.to_bits() == size.to_bits()
		{
			return Some(advance.px);
		}
		let mut face = crate::style::text_style(style);
		face.size = size;
		face.letter_spacing = 0.0;
		let px = self.fonts.terminal_zero_advance(&face);
		cached.terminal.set(Some(TerminalAdvance { size, px }));
		Some(px)
	}
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use crate::{Document, Tag};

	#[test]
	fn late_font_registration_updates_font_relative_box_lengths() {
		use crate::css::Property;

		let mut doc = Document::new();
		let body = doc.body();
		let node = doc.create(Tag::Div);
		doc.append(body, node);
		let fixtures = Path::new("../text/tests/fixtures");
		doc.fonts
			.add_face(
				"Fallback fixture",
				&fixtures.join("web/Inter-Fallback.ttf"),
				(400.0, 400.0),
				false,
			)
			.expect("the fallback fixture face");
		doc.set_style(
			node,
			"font:24px 'Length fixture', 'Fallback fixture';width:calc(10ch + 2ex + 1cap + 1ic)",
		);
		doc.flush();
		let before = doc.node(node).style.computed.px(Property::Width, 0.0);

		doc.fonts
			.add_face(
				"Length fixture",
				&fixtures.join("IoskeleyMonoTerm-Regular.ttf"),
				(400.0, 400.0),
				false,
			)
			.expect("the fixture face");
		doc.flush();
		let style = doc.node(node).style.computed.clone();
		let face = crate::style::text_style(&style);
		let m = doc.fonts.length_metrics(&face);
		let expected = face.size
			* (10.0 * m.zero_advance.unwrap()
				+ 2.0 * m.x_height.unwrap()
				+ m.cap_height.or(m.ascent).unwrap()
				+ m.water_advance.unwrap_or(1.0));
		let width = style.px(Property::Width, 0.0);
		assert!((width - expected).abs() < 0.001, "computed {width}, expected {expected}");
		assert!((before - width).abs() > 0.01, "registration did not change {before}");
		assert_eq!(doc.box_size(node).w, (width * 64.0).round() / 64.0);
	}

	#[test]
	fn terminal_zero_uses_shaping_fallback_independently_of_css_ch() {
		let mut doc = Document::new();
		let fonts = Path::new("../text/tests/fixtures");
		for (family, file) in
			[("Icons", "SymbolsNerdFont-Regular.ttf"), ("Cell Text", "IoskeleyMonoTerm-Regular.ttf")]
		{
			doc.fonts
				.add_face(family, &fonts.join(file), (400.0, 400.0), false)
				.expect("the fixture face");
		}
		let css = "body{margin:0;font:13px/18px Icons,'Cell \
		           Text'}.zeros{position:absolute;white-space:pre;font-variant-numeric:\
		           tabular-nums}.big{font-size:26px}";
		assert!(doc.add_sheet("t.css", css).is_empty());
		let zeros = doc.create(Tag::Span);
		doc.add_class(zeros, "zeros");
		doc.append_text(zeros, &"0".repeat(64));
		let body = doc.body();
		doc.append(body, zeros);
		for (class, size) in [(false, 13.0), (true, 26.0)] {
			doc.toggle_class(zeros, "big", class);
			let font = doc.font_metrics(zeros).expect("a live node");
			let cell = doc.terminal_cell_advance(zeros, size).expect("a live node");
			doc.flush();
			let laid_out = doc.box_size(zeros).w / 64.0;
			assert_eq!(font.size, size);
			// The icon font lacks zero: only shaped text takes the second family.
			assert_eq!(font.ch, 0.5 * size);
			assert_ne!(cell, font.ch);
			assert!((cell - laid_out).abs() < 1.0 / (64.0 * 64.0), "{cell} against {laid_out}");
		}
	}
}
