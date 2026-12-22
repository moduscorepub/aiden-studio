//! Shapes SVG text, positions glyph runs, and outlines them only on demand.

use std::{borrow::Cow, iter, mem, ops::Range, ptr, sync::Arc};

use kurbo::{
	CubicBez, Line, ParamCurve, ParamCurveArclen, ParamCurveDeriv, Point, QuadBez, common::solve_itp,
};
use smallvec::SmallVec;
use aiden_math::{Affine2, Rect, Vec2};
use aiden_path::{
	DecorationGeometry, DecorationLine, DecorationStyle, LineCap, LineJoin, Path, PathBuilder,
	PathSink, Seg,
};
use unicode_vo::{Orientation, char_orientation};

use crate::{
	Fill, Font, FontFamily, Group, ImageKind, ImageNode, Node, Options, Paint, PaintOrder, PathNode,
	ShapeRendering, TextNode, TextRendering,
	eval::{Placement, PointerEvents, ResolvedFill, ResolvedStroke, TextInk, stroke_padding},
};

/// One styled UTF-8 slice of the text supplied to a [`Typesetter`].
#[derive(Clone, Debug)]
pub struct TypesetSpan<'a> {
	/// The byte range of this slice within the chunk.
	pub range:          Range<usize>,
	/// The requested face, including family preferences.
	pub font:           &'a Font,
	/// Font size in user units.
	pub size:           f32,
	/// Extra advance after each cluster; suppresses unspecified optional
	/// ligatures.
	pub letter_spacing: f32,
	/// Extra advance after a word separator.
	pub word_spacing:   f32,
	/// Whether to enable small capitals.
	pub small_caps:     bool,
}

/// A positioned glyph in a typeset chunk, in visual order.
#[derive(Clone, Copy, Debug)]
pub struct TypesetGlyph {
	/// Index of the glyph's style in the supplied spans.
	pub span:    u32,
	/// The UTF-8 byte offset of the glyph's cluster within the chunk.
	pub cluster: u32,
	/// The selected face, including fallback, for a call to
	/// [`Typesetter::outline`].
	pub face:    u32,
	/// Glyph ID in the selected face.
	pub glyph:   u16,
	/// Horizontal displacement from the glyph's pen, right positive.
	pub x:       f32,
	/// Vertical displacement from the glyph's pen, down positive.
	pub y:       f32,
	/// Natural inline advance to the next pen position, excluding SVG spacing.
	pub advance: f32,
	/// Whether the glyph uses its font's upright vertical form and advance.
	pub upright: bool,
}

/// Positive font distances in user units at the requested size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TypesetMetrics {
	/// Distance from the baseline up to the nominal top.
	pub ascent:              f32,
	/// Distance from the baseline down to the nominal bottom.
	pub descent:             f32,
	/// Height of lowercase letters without ascenders.
	pub x_height:            f32,
	/// Height of capital letters.
	pub cap_height:          f32,
	/// Distance from the baseline down to the center of the underline.
	pub underline_position:  f32,
	/// Width across the underline.
	pub underline_thickness: f32,
	/// Distance from the baseline up to the center of the strikeout.
	pub strikeout_position:  f32,
	/// Width across the strikeout.
	pub strikeout_thickness: f32,
}

/// Paragraph direction and writing mode for shaping an SVG text chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextFlow {
	/// Whether the paragraph's base direction is right to left.
	pub rtl:      bool,
	/// Whether its inline axis is vertical and may use upright forms.
	pub vertical: bool,
}

/// One fill in a vector color glyph, in sized baseline coordinates.
#[derive(Clone, Debug)]
pub struct ColorGlyphLayer {
	/// The outline of this layer.
	pub path: Path,
	/// Its palette paint.
	pub fill: Fill,
}

/// A self-painted glyph in sized baseline coordinates.
#[derive(Clone, Debug)]
pub enum ColorGlyph {
	/// Ordered OpenType color outlines and their paints.
	Layers(Vec<ColorGlyphLayer>),
	/// An image and its destination relative to the baseline.
	Image {
		/// The glyph image, which can retain a lazy font bitmap.
		image:  ImageKind,
		/// The image extent before decoding or cropping.
		bounds: Rect,
	},
}

/// Supplies the host's font matching, shaping, metrics, and outlines to SVG.
pub trait Typesetter: Send + Sync {
	/// Appends the visual-order glyphs of one unbroken line using the requested
	/// base direction, resolving fonts and fallback per cluster. Each cluster
	/// starts at a UTF-8 character boundary within its reported span.
	fn typeset(
		&self,
		text: &str,
		spans: &[TypesetSpan<'_>],
		flow: TextFlow,
		out: &mut Vec<TypesetGlyph>,
	);

	/// Returns the metrics of the shaped face, or the primary face if omitted.
	fn metrics(&self, face: Option<u32>, font: &Font, size: f32) -> TypesetMetrics;

	/// Returns em ratios from the primary font at `size` for CSS length units.
	fn length_metrics(&self, _font: &Font, _size: f32) -> aiden_css::FontLengthMetrics {
		aiden_css::FontLengthMetrics::default()
	}

	/// Whether the selected face can return self-painted glyphs.
	fn has_color(&self, _face: u32) -> bool {
		false
	}

	/// Returns a glyph's intrinsic OpenType paint, when present.
	fn color_glyph(&self, _face: u32, _glyph: u16, _size: f32) -> Option<ColorGlyph> {
		None
	}

	/// Appends the glyph's outline, if any, with `placement` mapping sized glyph
	/// coordinates (origin on the baseline, y down) into the path.
	fn outline(&self, face: u32, glyph: u16, size: f32, placement: Affine2, sink: &mut dyn PathSink);
}

/// Mutable font access for one SVG evaluation, including live, unlocked font
/// systems.
pub trait Shaper {
	/// Document default to try after the authored font families, if available.
	fn default_family(&self) -> Option<&FontFamily> {
		None
	}

	/// Appends visual-order glyphs, using the requested base direction and UTF-8
	/// cluster offsets.
	fn typeset(
		&mut self,
		text: &str,
		spans: &[TypesetSpan<'_>],
		flow: TextFlow,
		out: &mut Vec<TypesetGlyph>,
	);

	/// Returns the shaped face's metrics, or the primary font's when omitted.
	fn metrics(&mut self, face: Option<u32>, font: &Font, size: f32) -> TypesetMetrics;

	/// Whether the selected face can return self-painted glyphs.
	fn has_color(&mut self, _face: u32) -> bool {
		false
	}

	/// Returns a glyph's intrinsic OpenType paint, when present.
	fn color_glyph(&mut self, _face: u32, _glyph: u16, _size: f32) -> Option<ColorGlyph> {
		None
	}

	/// Appends a sized glyph outline under this local affine placement.
	fn outline(
		&mut self,
		face: u32,
		glyph: u16,
		size: f32,
		placement: Affine2,
		path: &mut dyn PathSink,
	);
}

/// Adapts the shared, thread-safe typesetter in [`Options`] to a walk's mutable
/// font access.
pub struct SharedShaper<'a> {
	typesetter: &'a dyn Typesetter,
	fallback:   FontFamily,
}

impl<'a> SharedShaper<'a> {
	/// Applies the document's default family after its authored family list.
	pub fn new(typesetter: &'a dyn Typesetter, default_family: &str) -> Self {
		let fallback = [
			("serif", FontFamily::Serif),
			("sans-serif", FontFamily::SansSerif),
			("cursive", FontFamily::Cursive),
			("fantasy", FontFamily::Fantasy),
			("monospace", FontFamily::Monospace),
		]
		.into_iter()
		.find(|(name, _)| default_family.eq_ignore_ascii_case(name))
		.map_or_else(|| FontFamily::Named(default_family.to_owned()), |(_, family)| family);
		Self { typesetter, fallback }
	}
}

impl Shaper for SharedShaper<'_> {
	fn default_family(&self) -> Option<&FontFamily> {
		Some(&self.fallback)
	}

	fn typeset(
		&mut self,
		text: &str,
		spans: &[TypesetSpan<'_>],
		flow: TextFlow,
		out: &mut Vec<TypesetGlyph>,
	) {
		self.typesetter.typeset(text, spans, flow, out);
	}

	fn metrics(&mut self, face: Option<u32>, font: &Font, size: f32) -> TypesetMetrics {
		self.typesetter.metrics(face, font, size)
	}

	fn has_color(&mut self, face: u32) -> bool {
		self.typesetter.has_color(face)
	}

	fn color_glyph(&mut self, face: u32, glyph: u16, size: f32) -> Option<ColorGlyph> {
		self.typesetter.color_glyph(face, glyph, size)
	}

	fn outline(
		&mut self,
		face: u32,
		glyph: u16,
		size: f32,
		placement: Affine2,
		path: &mut dyn PathSink,
	) {
		self.typesetter.outline(face, glyph, size, placement, path);
	}
}

/// The inline axis on which glyphs advance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWritingMode {
	/// Inline advance is along the x-axis.
	#[default]
	Horizontal,
	/// The horizontal line is placed along the y-axis with glyphs turned
	/// clockwise.
	Vertical,
}

/// The base direction for bidirectional reordering and anchoring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextDirection {
	/// Left-to-right base direction.
	#[default]
	Ltr,
	/// Right-to-left base direction.
	Rtl,
}

/// Alignment of the advance of a text chunk at its initial position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAnchor {
	/// Align the inline start.
	#[default]
	Start,
	/// Align the inline midpoint.
	Middle,
	/// Align the inline end.
	End,
}

/// The baseline to use for positioning a span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DominantBaseline {
	/// Use the writing mode's default baseline (alphabetic or central).
	#[default]
	Auto,
	/// Align the bottom of the text.
	TextBottom,
	/// Align the alphabetic baseline.
	Alphabetic,
	/// Align the ideographic baseline.
	Ideographic,
	/// Align the midpoint of the x-height.
	Middle,
	/// Align the midpoint between ascent and descent.
	Central,
	/// Align the mathematical baseline.
	Mathematical,
	/// Align the hanging baseline.
	Hanging,
	/// Align the top of the text.
	TextTop,
}

/// The baseline of a span to align to the current text position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlignmentBaseline {
	/// Use the dominant baseline.
	#[default]
	Auto,
	/// Match the dominant baseline.
	Baseline,
	/// Align the edge before the text.
	BeforeEdge,
	/// Align the upper text edge.
	TextBeforeEdge,
	/// Align the midpoint of the x-height.
	Middle,
	/// Align the midpoint between ascent and descent.
	Central,
	/// Align the edge after the text.
	AfterEdge,
	/// Align the lower text edge.
	TextAfterEdge,
	/// Align the ideographic baseline.
	Ideographic,
	/// Align the alphabetic baseline.
	Alphabetic,
	/// Align the hanging baseline.
	Hanging,
	/// Align the mathematical baseline.
	Mathematical,
}

/// Resolved positioning for a Unicode scalar in the normalized text.
#[derive(Clone, Copy, Debug, Default)]
pub struct CharPosition {
	/// Absolute x coordinate; starts a new text chunk when present.
	pub x:      Option<f32>,
	/// Absolute y coordinate; starts a new text chunk when present.
	pub y:      Option<f32>,
	/// Relative x displacement in user units.
	pub dx:     f32,
	/// Relative y displacement in user units.
	pub dy:     f32,
	/// Clockwise rotation in degrees, if specified for this character.
	pub rotate: Option<f32>,
}

/// Resolved line decorations and their paint.
#[derive(Clone, Debug)]
pub struct TextDecoration<P = Paint> {
	/// Paint an underline.
	pub underline:    bool,
	/// Paint an overline.
	pub overline:     bool,
	/// Paint a line through the text.
	pub line_through: bool,
	/// Styles of the underline, overline, and strikeout respectively.
	pub styles:       [DecorationStyle; 3],
	/// Paint overrides on the underline, overline, and strikeout respectively.
	pub paints:       [Option<DecorationPaint<P>>; 3],
}

impl<P> Default for TextDecoration<P> {
	fn default() -> Self {
		Self {
			underline:    false,
			overline:     false,
			line_through: false,
			styles:       [DecorationStyle::Solid; 3],
			paints:       [None, None, None],
		}
	}
}

/// The paint of a line decoration, carried from the span that introduced it.
#[derive(Clone, Debug)]
pub struct DecorationPaint<P> {
	/// The decoration's interior paint.
	pub fill:   Option<ResolvedFill<P>>,
	/// The decoration's stroke paint.
	pub stroke: Option<ResolvedStroke<P>>,
}

/// The initial position on a text path, resolved when that path is measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextPathOffset {
	/// An absolute distance along the path in user units.
	Length(f32),
	/// A percentage of the total measured path length.
	Percent(f32),
}

impl TextPathOffset {
	fn resolve(self, length: f64) -> f64 {
		match self {
			Self::Length(distance) => f64::from(distance),
			Self::Percent(percent) => f64::from(percent) / 100.0 * length,
		}
	}
}

/// A path along which text is laid out in the text's local coordinate space.
#[derive(Clone, Debug)]
pub struct TextPathInput {
	/// The path geometry, which may be retained by the host independently of
	/// text.
	pub path:         Path,
	/// Initial distance along the path.
	pub start_offset: TextPathOffset,
	/// Author-provided path length used to calibrate absolute offsets.
	pub path_length:  Option<f32>,
	/// Lay out text in the opposite direction along the path.
	pub reverse:      bool,
	/// Warp outline points to the local path normals.
	pub stretch:      bool,
}

/// The layout flow of a span, including unusable `textPath` elements.
#[derive(Clone, Debug)]
pub enum TextPath {
	/// Ordinary linear text.
	Linear,
	/// A `textPath` whose geometry is missing or unusable.
	Invalid,
	/// Text following a usable path; spans of one element share this allocation.
	Path(Arc<TextPathInput>),
}

impl TextPath {
	fn input(&self) -> Option<&TextPathInput> {
		match self {
			Self::Path(path) => Some(path),
			_ => None,
		}
	}
}

/// Resolved style and paint for a contiguous slice of normalized text.
#[derive(Clone, Debug)]
pub struct TextSpanInput<P = Paint> {
	/// UTF-8 byte range into [`TextInput::full_text`].
	pub range:              Range<usize>,
	/// Requested font families and style.
	pub font:               Font,
	/// Font size in user units.
	pub font_size:          f32,
	/// Extra advance between typographic clusters in user units.
	pub letter_spacing:     f32,
	/// Extra advance for a word separator in user units.
	pub word_spacing:       f32,
	/// Whether the span paints under the computed `visibility` property.
	pub visible:            bool,
	/// Glyph interior paint.
	pub fill:               Option<ResolvedFill<P>>,
	/// Glyph stroke paint and geometry.
	pub stroke:             Option<ResolvedStroke<P>>,
	/// Extra CSS glyph ink from the evaluated host style.
	pub ink:                TextInk,
	/// Order in which fill and stroke are painted.
	pub paint_order:        PaintOrder,
	/// Opacity applied to the composited glyph outlines and decorations.
	pub opacity:            f32,
	/// Anchoring to use when the span starts a text chunk.
	pub text_anchor:        TextAnchor,
	/// Dominant baseline for this span.
	pub dominant_baseline:  DominantBaseline,
	/// Alignment of this span to the baseline.
	pub alignment_baseline: AlignmentBaseline,
	/// Extra baseline displacement in user units, positive towards the text top.
	pub baseline_shift:     f32,
	/// Lines to paint below, above, or through the text.
	pub decoration:         TextDecoration<P>,
	/// The span's linear or path layout flow.
	pub text_path:          TextPath,
	/// Enable OpenType small capitals when supported by the selected face.
	pub small_caps:         bool,
}

/// One authored `textLength`, applied after all its descendant adjustments.
#[derive(Clone, Debug)]
pub struct TextLength {
	/// UTF-8 byte range of the element's normalized text.
	pub range:     Range<usize>,
	/// Requested inline extent in user units.
	pub length:    f32,
	/// Whether to scale outlines as well as adjusting positions.
	pub scale_ink: bool,
}

/// Normalized content and resolved positioning of an SVG text element.
#[derive(Clone, Debug)]
pub struct TextInput<P = Paint> {
	/// SVG ID, or an empty string if absent.
	pub id:             String,
	/// Rendering preference for text outlines.
	pub rendering_mode: TextRendering,
	/// Inline axis and default glyph orientation.
	pub writing_mode:   TextWritingMode,
	/// Bidirectional paragraph base direction.
	pub direction:      TextDirection,
	/// Spans in logical order, partitioning the UTF-8 byte range of the text.
	pub spans:          Vec<TextSpanInput<P>>,
	/// Positions indexed by Unicode scalar, not by byte. Omitted entries use
	/// defaults.
	pub positions:      Vec<CharPosition>,
	/// Nested length adjustments, deepest first.
	pub lengths:        Vec<TextLength>,
	/// Combined, whitespace-normalized contents of the text element.
	pub full_text:      String,
}

impl<P> Default for TextInput<P> {
	fn default() -> Self {
		Self {
			id:             String::new(),
			rendering_mode: TextRendering::default(),
			writing_mode:   TextWritingMode::default(),
			direction:      TextDirection::default(),
			spans:          Vec::new(),
			positions:      Vec::new(),
			lengths:        Vec::new(),
			full_text:      String::new(),
		}
	}
}

/// Places and outlines typeset text in user space, retaining its absolute
/// transform.
///
/// Returns `None` when no typesetter is available, the spans do not partition
/// the text, or no glyphs can be placed.
pub fn layout_text(
	input: &TextInput,
	options: &Options<'_>,
	abs_transform: Affine2,
) -> Option<TextNode> {
	let mut shaping = SharedShaper::new(options.typesetter.as_deref()?, &options.font_family);
	position_text(input, &mut shaping, abs_transform, false)?.outline(input, &mut shaping, false)
}

/// Positions text independently of paint, so object-bounding-box paints need no
/// second shaping pass.
pub(crate) fn position_text<P>(
	input: &TextInput<P>,
	shaping: &mut (impl Shaper + ?Sized),
	abs_transform: Affine2,
	track_clusters: bool,
) -> Option<PositionedText> {
	let chars = addressable_chars(input)?;
	if chars.is_empty() {
		return None;
	}
	let mut layout = PositionedText {
		abs_transform,
		bounds: None,
		abs_bounds: None,
		placements: Vec::new(),
		metrics: vec![None; input.spans.len()],
		track_clusters,
		warps: Vec::new(),
	};
	let mut path: Option<PathPlacement<'_>> = None;
	let mut path_end = None;
	let mut cursor = Vec2::ZERO;
	let mut spans = Vec::new();
	let mut glyphs = Vec::new();
	let mut clusters = Vec::new();
	let mut chunks = SmallVec::<[ShapedChunk; 4]>::new();
	let mut word_clusters = Vec::new();
	let mut natural = 0.0;
	let mut shifts = Vec::new();
	let rtl = input.direction == TextDirection::Rtl;
	let vertical = input.writing_mode == TextWritingMode::Vertical;
	let mut last_face_metrics = None;
	let fonts = shaping.default_family().map(|family| {
		input
			.spans
			.iter()
			.map(|span| {
				if span.font.families.contains(family) {
					Cow::Borrowed(&span.font)
				} else {
					let mut font = span.font.clone();
					font.families.push(family.clone());
					Cow::Owned(font)
				}
			})
			.collect::<SmallVec<[Cow<'_, Font>; 4]>>()
	});
	let font = |index: usize| {
		fonts
			.as_ref()
			.map_or(&input.spans[index].font, |fonts| &*fonts[index])
	};

	for (chunk, restart_cursor) in text_chunks(input, &chars) {
		let first_span = chars[chunk.start].span;
		let on_path = input.spans[first_span].text_path.input().is_some();
		let vertical_on_path = vertical && on_path;
		let start = chars[chunk.start].byte;
		let end = chars
			.get(chunk.end)
			.map_or(input.full_text.len(), |ch| ch.byte);
		let last_span = chars[chunk.end - 1].span;
		spans.clear();
		spans.extend((first_span..=last_span).map(|index| {
			let span = &input.spans[index];
			TypesetSpan {
				range:          (span.range.start.max(start) - start)
					..(span.range.end.min(end) - start),
				font:           font(index),
				size:           span.font_size,
				letter_spacing: span.letter_spacing,
				word_spacing:   span.word_spacing,
				small_caps:     span.small_caps,
			}
		}));
		let first_glyph = glyphs.len();
		shaping.typeset(
			&input.full_text[start..end],
			&spans,
			// A text path turns horizontally shaped glyphs, rather than using
			// the font's vertical advances and origins for upright forms.
			TextFlow { rtl, vertical: vertical && !on_path },
			&mut glyphs,
		);
		let relative = relative_positions(input, chunk.clone(), on_path, &mut shifts);
		let start_shift = relative.get(chunk.start);
		let end_shift = relative.get(chunk.end - 1);
		let characters = &chars[chunk.clone()];
		let first_cluster = clusters.len();
		word_clusters.clear();
		if spans.iter().any(|span| span.word_spacing != 0.0) {
			word_clusters.resize(characters.len(), None);
		}
		let mut glyph_start = first_glyph;
		for glyph_group in
			glyphs[first_glyph..].chunk_by(|a, b| a.span == b.span && a.cluster == b.cluster)
		{
			let first = &glyph_group[0];
			let byte = start + first.cluster as usize;
			let character = chunk.start
				+ characters
					.binary_search_by_key(&byte, |ch| ch.byte)
					.expect("typesetter clusters start at character boundaries");
			let span_index = first_span + first.span as usize;
			let glyph_end = glyph_start + glyph_group.len();
			let width: f32 = glyph_group.iter().map(|glyph| glyph.advance).sum();
			let ink_width = if vertical_on_path && glyph_group.len() > 1 {
				glyph_group
					.iter()
					.map(|glyph| glyph.advance)
					.fold(0.0, f32::max)
			} else {
				width
			};
			if let Some(owner) = word_clusters.get_mut(character - chunk.start) {
				*owner = Some(clusters.len());
			}
			clusters.push(Cluster {
				glyphs: glyph_start..glyph_end,
				span: span_index,
				character,
				offset: Vec2::ZERO,
				ink_width,
				width,
				advance: 0.0,
				natural_x: 0.0,
				scale: 1.0,
				length_group: None,
			});
			glyph_start = glyph_end;
		}

		// Count separators by logical cluster coverage; a ligature or mark
		// group can consume more than the first scalar.
		if !word_clusters.is_empty() {
			let mut owner = None;
			for (ch, next) in characters.iter().zip(&word_clusters) {
				if next.is_some() {
					owner = *next;
				}
				if let Some(index) = owner {
					let cluster = &mut clusters[index];
					if ch.span == cluster.span && input.full_text[ch.byte..].starts_with([' ', '\u{a0}'])
					{
						cluster.width += input.spans[cluster.span].word_spacing;
					}
				}
			}
		}

		let mut pen = natural;
		let chunk_clusters = &mut clusters[first_cluster..];
		let last = chunk_clusters.len().saturating_sub(1);
		let cursive = |cluster: &Cluster| {
			input.full_text[chars[cluster.character].byte..]
				.chars()
				.next()
				.is_some_and(cursive_letter)
		};
		for index in 0..chunk_clusters.len() {
			let cluster = &chunk_clusters[index];
			let spacing = input.spans[cluster.span].letter_spacing;
			let gap = if index == last
				|| spacing != 0.0 && cursive(cluster) && cursive(&chunk_clusters[index + 1])
			{
				0.0
			} else {
				spacing
			};
			let cluster = &mut chunk_clusters[index];
			cluster.advance = cluster.width + gap;
			cluster.offset = relative.get(cluster.character) - start_shift + Vec2::new(pen, 0.0);
			cluster.natural_x = cluster.offset.x;
			pen += cluster.advance;
		}
		let tail_dx = chunk_clusters
			.last()
			.map_or(0.0, |last| end_shift.x - relative.get(last.character).x);
		chunks.push(ShapedChunk {
			character: chunk.start,
			restart_cursor,
			clusters: first_cluster..clusters.len(),
			natural,
			start_shift,
			end_shift,
			tail_dx,
		});
		if !input.lengths.is_empty() {
			natural = pen + end_shift.x;
		}
	}

	for (group, length) in input.lengths.iter().enumerate() {
		adjust_length(&mut clusters, &chars, group, length);
	}

	let default_baseline = if vertical {
		AlignmentBaseline::Central
	} else {
		AlignmentBaseline::Alphabetic
	};
	for chunk in chunks {
		let span = &input.spans[chars[chunk.character].span];
		if chunk.restart_cursor {
			cursor = Vec2::ZERO;
			path = None;
			path_end = None;
		}
		let next_path = span.text_path.input();
		if !same_text_path(path.as_ref().map(|path| path.input), next_path) {
			if let Some(next) = next_path {
				path = Some(PathPlacement::new(next, abs_transform));
				cursor = Vec2::ZERO;
			} else if let Some(previous) = path.take() {
				let endpoint = match path_end {
					Some(TextPathEnd::Point(point)) => Some(point),
					Some(TextPathEnd::Distance(distance)) => previous
						.measured
						.sample(previous.start_offset + f64::from(distance))
						.map(|(point, _)| point),
					None if vertical => Some(Vec2::ZERO),
					None => previous
						.measured
						.sample(previous.start_offset)
						.map(|(point, _)| point),
				};
				if let Some(point) = endpoint {
					cursor = inline_axes(input.writing_mode, point);
				}
			}
			path_end = None;
		}

		let pos = input.position(chunk.character);
		cursor = if vertical {
			Vec2::new(pos.y.unwrap_or(cursor.x), pos.x.map_or(cursor.y, |x| -x))
		} else {
			Vec2::new(pos.x.unwrap_or(cursor.x), pos.y.unwrap_or(cursor.y))
		};
		let clusters = &clusters[chunk.clusters];
		if clusters.is_empty() {
			cursor += chunk.end_shift;
			continue;
		}

		// In the first pass positions are measured in a continuous inline
		// coordinate space. Absolute positions and anchoring work per chunk.
		let natural_end = clusters.last().unwrap().offset.x + clusters.last().unwrap().advance;
		let first = &clusters[0];
		let base = chunk.natural + (first.offset.x - first.natural_x);
		let (low, high) = clusters.iter().fold((base, base), |(low, high), c| {
			let end = c.offset.x + c.advance;
			(low.min(c.offset.x).min(end), high.max(c.offset.x).max(end))
		});
		let width = high - low;
		let rtl = rtl && !vertical;
		let offset = if rtl {
			anchor_offset(span.text_anchor, -width) - width
		} else {
			anchor_offset(span.text_anchor, width)
		};
		let origin = cursor + chunk.start_shift + Vec2::new(offset - low, 0.0);
		let path_anchor = match (span.text_anchor, rtl) {
			(TextAnchor::Middle, _) => -0.5,
			(TextAnchor::End, false) | (TextAnchor::Start, true) => -1.0,
			_ => 0.0,
		};
		let mut decoration_run: Option<VerticalDecorationRun> = None;
		for cluster in clusters {
			let span = &input.spans[cluster.span];
			let alignment = span
				.alignment_baseline
				.resolve(span.dominant_baseline, default_baseline);
			let aligns = alignment != default_baseline;
			let metrics = if span.decoration.has_lines() || aligns {
				*layout.metrics[cluster.span]
					.get_or_insert_with(|| shaping.metrics(None, font(cluster.span), span.font_size))
			} else {
				TypesetMetrics::default()
			};
			let glyphs = &glyphs[cluster.glyphs.clone()];
			let first = &glyphs[0];
			let key = (first.face, span.font_size.to_bits());
			let face_metrics = match last_face_metrics {
				Some((previous, metrics)) if key == previous => metrics,
				_ => {
					let metrics = shaping.metrics(Some(first.face), font(cluster.span), span.font_size);
					last_face_metrics = Some((key, metrics));
					metrics
				},
			};
			let mut at = origin + cluster.offset;
			let alignment_shift = if aligns {
				metrics.baseline(alignment) - metrics.baseline(default_baseline)
			} else {
				0.0
			};
			at.y -= alignment_shift + span.baseline_shift;
			let path_upright = vertical
				&& path.is_some()
				&& input.full_text[chars[cluster.character].byte..]
					.chars()
					.next()
					.is_some_and(upright);
			let center = if vertical && !(first.upright || path_upright) {
				f32::midpoint(face_metrics.ascent, -face_metrics.descent)
			} else {
				0.0
			};
			let rotation = input.position(cluster.character).rotate.unwrap_or_default();
			let decoration_shift = if vertical && path.is_none() && span.decoration.has_lines() {
				// Upright and sideways glyphs in one straight decoration span
				// keep their own origins; the line follows the first cluster.
				let mut run = VerticalDecorationRun {
					span: cluster.span,
					end: at + Vec2::new(cluster.advance, 0.0),
					center,
				};
				if rotation == 0.0
					&& let Some(previous) = decoration_run
					&& previous.span == run.span
					&& adjoining(previous.end, at)
				{
					run.center = previous.center;
				}
				decoration_run = (rotation == 0.0).then_some(run);
				center - run.center
			} else {
				0.0
			};
			at.y += center;
			let placement = GlyphFrame {
				at,
				decoration_shift,
				rotation: (rotation != 0.0).then(|| Affine2::from_angle(rotation.to_radians())),
				vertical,
				path: path.as_ref(),
				path_anchor,
				path_upright,
			};
			if let Some(end) = layout.place(cluster, span, face_metrics, &placement, glyphs) {
				path_end = Some(end);
			}
		}
		cursor = if rtl {
			origin + Vec2::new(low, chunk.end_shift.y - chunk.start_shift.y)
		} else {
			origin + Vec2::new(natural_end + chunk.tail_dx, chunk.end_shift.y - chunk.start_shift.y)
		};
	}
	(layout.bounds.is_some() || !layout.placements.is_empty()).then_some(layout)
}

impl<P> TextInput<P> {
	fn position(&self, index: usize) -> CharPosition {
		self.positions.get(index).copied().unwrap_or_default()
	}
}

#[derive(Clone, Copy)]
struct Character {
	byte: usize,
	span: usize,
}

struct ShapedChunk {
	character:      usize,
	restart_cursor: bool,
	clusters:       Range<usize>,
	natural:        f32,
	start_shift:    Vec2,
	end_shift:      Vec2,
	tail_dx:        f32,
}

#[derive(Clone, Copy)]
struct VerticalDecorationRun {
	span:   usize,
	end:    Vec2,
	center: f32,
}

struct Cluster {
	glyphs:       Range<usize>,
	span:         usize,
	character:    usize,
	offset:       Vec2,
	ink_width:    f32,
	width:        f32,
	advance:      f32,
	natural_x:    f32,
	scale:        f32,
	length_group: Option<usize>,
}

// Tracking within joining scripts breaks the connections between their
// contextual glyph forms. Apply it only at the edges of a cursive run.
fn cursive_letter(ch: char) -> bool {
	ch.is_alphabetic()
		&& matches!(
			u32::from(ch),
			0x0600..=0x08ff | 0x1800..=0x18af | 0xfb50..=0xfdff | 0xfe70..=0xfeff | 0x1ee00..=0x1eeff
		)
}

fn adjust_length(clusters: &mut [Cluster], chars: &[Character], group: usize, length: &TextLength) {
	let mut count = 0;
	let mut prev = None;
	let mut low = f32::INFINITY;
	let mut high = f32::NEG_INFINITY;
	let mut end = 0;
	for (index, cluster) in clusters.iter().enumerate() {
		if !length.range.contains(&chars[cluster.character].byte) {
			continue;
		}
		end = index + 1;
		if cluster.length_group.is_none() || cluster.length_group != prev {
			count += 1;
		}
		prev = cluster.length_group;
		let right = cluster.offset.x + cluster.width;
		low = low.min(cluster.offset.x).min(right);
		high = high.max(cluster.offset.x).max(right);
	}
	if count == 0 {
		return;
	}
	let actual = high - low;
	let includes = |cluster: &Cluster| length.range.contains(&chars[cluster.character].byte);
	let after = if length.scale_ink {
		// Nested textLength has already fixed its own extents. Scale the
		// remaining glyphs and gaps, moving (not scaling) those subtrees.
		let child =
			|a: &Cluster, b: &Cluster| a.length_group.is_some() && a.length_group == b.length_group;
		let edges = |clusters: &[Cluster]| {
			clusters
				.iter()
				.fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), cluster| {
					(low.min(cluster.offset.x), high.max(cluster.offset.x + cluster.width))
				})
		};
		let fixed: f32 = clusters
			.chunk_by(child)
			.filter(|run| run[0].length_group.is_some() && includes(&run[0]))
			.map(|run| {
				let (start, end) = edges(run);
				end - start
			})
			.sum();
		let scalable = actual - fixed;
		let scale = if scalable > 0.0 {
			(length.length - fixed).max(0.0) / scalable
		} else {
			1.0
		};
		let mut correction = 0.0;
		for run in clusters.chunk_by_mut(child).filter(|run| includes(&run[0])) {
			if run[0].length_group.is_some() {
				let (start, end) = edges(run);
				let offset = (start - low).mul_add(scale - 1.0, correction);
				for cluster in run {
					cluster.offset.x += offset;
					cluster.length_group = Some(group);
				}
				correction += (end - start) * (1.0 - scale);
			} else {
				let cluster = &mut run[0];
				cluster.offset.x = (cluster.offset.x - low).mul_add(scale, low + correction);
				cluster.advance *= scale;
				cluster.width *= scale;
				cluster.scale *= scale;
				cluster.length_group = Some(group);
			}
		}
		actual.mul_add(scale - 1.0, correction)
	} else {
		let gap = if count > 1 {
			(length.length - actual) / (count - 1) as f32
		} else {
			0.0
		};
		let mut shift = 0.0;
		let mut prev = None;
		let mut previous = None;
		// In visual order, treat each resolved descendant as one unit.
		for index in 0..clusters.len() {
			if !includes(&clusters[index]) {
				continue;
			}
			let next = clusters[index].length_group;
			if let Some(before) = previous
				&& (next.is_none() || next != prev)
			{
				shift += gap;
				// Decorations traverse the inserted space, but glyph ink does not.
				let before: usize = before;
				if before + 1 == index {
					clusters[before].advance += gap;
				}
			}
			previous = Some(index);
			prev = next;
			let cluster = &mut clusters[index];
			cluster.length_group = Some(group);
			cluster.offset.x += shift;
		}
		shift
	};
	if after != 0.0 {
		for cluster in &mut clusters[end..] {
			cluster.offset.x += after;
		}
	}
}

fn addressable_chars<P>(input: &TextInput<P>) -> Option<Vec<Character>> {
	let mut end = 0;
	let mut chars = Vec::with_capacity(input.full_text.len().min(input.positions.len()));
	for (index, span) in input.spans.iter().enumerate() {
		if span.range.start != end {
			return None;
		}
		let text = input.full_text.get(span.range.clone())?;
		chars.extend(
			text
				.char_indices()
				.map(|(byte, _)| Character { byte: end + byte, span: index }),
		);
		end = span.range.end;
	}
	(end == input.full_text.len()).then_some(chars)
}

fn same_text_path(a: Option<&TextPathInput>, b: Option<&TextPathInput>) -> bool {
	match (a, b) {
		(None, None) => true,
		(Some(a), Some(b)) => ptr::eq(a, b),
		_ => false,
	}
}

fn text_chunks<'a, P>(
	input: &'a TextInput<P>,
	chars: &'a [Character],
) -> impl Iterator<Item = (Range<usize>, bool)> + 'a {
	let mut start = 0;
	iter::from_fn(move || {
		let mut restart_cursor = false;
		let first = loop {
			let first = chars.get(start)?;
			if matches!(input.spans[first.span].text_path, TextPath::Invalid) {
				// There is no path endpoint from which to continue the next
				// linear characters. An absolute position can start anew.
				restart_cursor = true;
			} else if !restart_cursor || starts_anchored_chunk(input.position(start)) {
				break first;
			}
			start += 1;
		};
		let path = input.spans[first.span].text_path.input();
		let mut end = start + 1;
		while let Some(ch) = chars.get(end) {
			let next = &input.spans[ch.span].text_path;
			if starts_anchored_chunk(input.position(end))
				|| (ch.span != first.span
					&& (matches!(next, TextPath::Invalid) || !same_text_path(path, next.input())))
			{
				break;
			}
			end += 1;
		}
		let range = start..end;
		start = end;
		Some((range, restart_cursor))
	})
}

const fn starts_anchored_chunk(position: CharPosition) -> bool {
	position.x.is_some() || position.y.is_some()
}

fn anchor_offset(anchor: TextAnchor, width: f32) -> f32 {
	match anchor {
		TextAnchor::Start => 0.0,
		TextAnchor::Middle => -width * 0.5,
		TextAnchor::End => -width,
	}
}

fn inline_axes(writing: TextWritingMode, point: Vec2) -> Vec2 {
	match writing {
		TextWritingMode::Horizontal => point,
		TextWritingMode::Vertical => Vec2::new(point.y, -point.x),
	}
}

struct RelativePositions<'a> {
	start:  usize,
	shifts: &'a [Vec2],
}

impl RelativePositions<'_> {
	fn get(&self, character: usize) -> Vec2 {
		self
			.shifts
			.get(character - self.start)
			.or_else(|| self.shifts.last())
			.copied()
			.unwrap_or_default()
	}
}

fn relative_positions<'a, P>(
	input: &TextInput<P>,
	chunk: Range<usize>,
	on_path: bool,
	shifts: &'a mut Vec<Vec2>,
) -> RelativePositions<'a> {
	shifts.clear();
	let end = chunk.end.min(input.positions.len());
	let mut offset = Vec2::ZERO;
	for pos in input.positions.get(chunk.start..end).unwrap_or_default() {
		let shift = Vec2::new(pos.dx, pos.dy);
		offset += if on_path {
			shift
		} else {
			inline_axes(input.writing_mode, shift)
		};
		shifts.push(offset);
	}
	RelativePositions { start: chunk.start, shifts }
}

impl TypesetMetrics {
	fn decoration_metrics(mut self, writing: TextWritingMode) -> Self {
		if writing == TextWritingMode::Vertical {
			let half_height = f32::midpoint(self.ascent, self.descent);
			self.ascent = half_height;
			self.underline_position = half_height;
			self.strikeout_position = 0.0;
			self.strikeout_thickness = self.underline_thickness;
		}
		self
	}

	// Baseline coordinates are relative to the alphabetic baseline, y down.
	fn baseline(self, alignment: AlignmentBaseline) -> f32 {
		use AlignmentBaseline as A;
		match alignment {
			A::Auto | A::Baseline | A::Alphabetic => 0.0,
			A::Middle => -self.x_height * 0.5,
			A::Mathematical => -self.ascent * 0.5,
			A::Central => (self.descent - self.ascent) * 0.5,
			A::Hanging => -self.ascent * 0.8,
			A::BeforeEdge | A::TextBeforeEdge => -self.ascent,
			A::AfterEdge | A::TextAfterEdge | A::Ideographic => self.descent,
		}
	}
}

impl AlignmentBaseline {
	const fn resolve(self, dominant: DominantBaseline, default: Self) -> Self {
		use DominantBaseline as D;
		match self {
			Self::Auto | Self::Baseline => match dominant {
				D::Auto => default,
				D::Alphabetic => Self::Alphabetic,
				D::TextBottom => Self::TextAfterEdge,
				D::Ideographic => Self::Ideographic,
				D::Middle => Self::Middle,
				D::Central => Self::Central,
				D::Mathematical => Self::Mathematical,
				D::Hanging => Self::Hanging,
				D::TextTop => Self::TextBeforeEdge,
			},
			value => value,
		}
	}
}

struct PathSegment {
	curve:    CubicBez,
	start:    f64,
	length:   f64,
	straight: bool,
}

impl PathSegment {
	fn end(&self) -> f64 {
		self.start + self.length
	}

	fn parameter_at(&self, distance: f64, accuracy: f64) -> f64 {
		if distance <= self.start {
			return 0.0;
		}
		if distance >= self.end() {
			return 1.0;
		}
		let distance = distance - self.start;
		// Use Kurbo's inverse-arclength strategy with the already measured total
		// as the upper bracket. Integrate only the interval since the last probe.
		// ITP computes a finite iteration budget in a u64. Do not request
		// a parameter resolution finer than f64 can represent.
		let epsilon = (accuracy / self.length).max(f64::EPSILON);
		let intervals = 1.0 - epsilon.log2().ceil().min(0.0);
		let accuracy = accuracy / intervals;
		let mut previous_t = 0.0;
		let mut previous_length = 0.0;
		let residual = |t| {
			let (range, sign) = if t >= previous_t {
				(previous_t..t, 1.0)
			} else {
				(t..previous_t, -1.0)
			};
			previous_length += sign * self.curve.subsegment(range).arclen(accuracy);
			previous_t = t;
			previous_length - distance
		};
		solve_itp(residual, 0.0, 1.0, epsilon, 1, 0.2, -distance, self.length - distance)
	}

	fn sample(&self, distance: f64, accuracy: f64, reverse: bool) -> (Point, kurbo::Vec2) {
		if self.straight {
			// Inverting a linear cubic by distance is just the chord
			// interpolation; the nonuniform parameterization need not be recovered
			// for its frame.
			let tangent = (self.curve.p3 - self.curve.p0) / self.length;
			let point = if distance == self.end() {
				self.curve.p3
			} else {
				self.curve.p0 + tangent * (distance - self.start)
			};
			return (point, tangent);
		}
		let t = self.parameter_at(distance, accuracy);
		let derivative = self.curve.deriv();
		let mut tangent = derivative.eval(t).to_vec2();
		if tangent == kurbo::Vec2::ZERO {
			// At a stationary point use the first nonzero term of the one-sided
			// derivative. At an endpoint only the interior side exists.
			let second = derivative.deriv();
			tangent = second.eval(t).to_vec2();
			if tangent == kurbo::Vec2::ZERO {
				tangent = (second.p1 - second.p0) * 2.0;
			} else if t == 1.0 || (t > 0.0 && reverse) {
				tangent = -tangent;
			}
		}
		(self.curve.eval(t), tangent / tangent.hypot())
	}
}

struct MeasuredPath {
	length:   f64,
	accuracy: f64,
	segments: Vec<PathSegment>,
	closed:   bool,
	reverse:  bool,
}

impl MeasuredPath {
	fn new(path: &Path, reverse: bool, transform: Affine2) -> Self {
		let [sx, ky, kx, sy, ..] = transform.to_cols_array().map(f64::from);
		// Keep usvg's geometric-mean scale but use half of an 8-bit coverage
		// step for a pixel-wide edge as the arclength accuracy budget.
		let accuracy = (0.5 / 256.0) / (sx.hypot(kx) * ky.hypot(sy)).sqrt().max(1.0);
		let point = |p: Vec2| Point::new(f64::from(p.x), f64::from(p.y));
		let linear = |start, end| {
			let line = Line::new(start, end);
			CubicBez::new(start, line.eval(0.33), line.eval(0.66), end)
		};
		let mut length = 0.0;
		let mut segments = Vec::new();
		let mut first = Point::ORIGIN;
		let mut current = first;
		let mut subpaths = 0;
		let mut drawn = false;
		let mut closed = false;
		for &segment in path.segs() {
			let (curve, straight) = match segment {
				Seg::Move(p) => {
					subpaths += usize::from(drawn);
					drawn = false;
					first = point(p);
					current = first;
					continue;
				},
				Seg::Line(p) => (linear(current, point(p)), true),
				Seg::Quad(c, p) => (QuadBez::new(current, point(c), point(p)).raise(), false),
				Seg::Cubic(a, b, p) => (CubicBez::new(current, point(a), point(b), point(p)), false),
				Seg::Close => {
					if !drawn {
						continue;
					}
					subpaths += 1;
					closed = true;
					(linear(current, first), true)
				},
			};
			drawn = segment != Seg::Close;
			current = curve.p3;
			let distance = if straight {
				(curve.p3 - curve.p0).hypot()
			} else {
				curve.arclen(accuracy)
			};
			if distance > 0.0 {
				segments.push(PathSegment { curve, start: length, length: distance, straight });
				length += distance;
			}
		}
		let closed = closed && subpaths + usize::from(drawn) == 1 && length > 0.0;
		Self { length, accuracy, segments, closed, reverse }
	}

	const fn needs_warp(&self) -> bool {
		match self.segments.as_slice() {
			[] => false,
			[segment] => !segment.straight,
			_ => true,
		}
	}

	// Extended by the endpoint tangents on open paths. The caller clips
	// whole glyphs by their midpoint, not by their individual outline points.
	#[expect(clippy::cast_possible_truncation, reason = "glyph frames use f32 renderer coordinates")]
	fn sample(&self, distance: f64) -> Option<(Vec2, Vec2)> {
		if !distance.is_finite() {
			return None;
		}
		let distance = if self.reverse {
			self.length - distance
		} else {
			distance
		};
		let distance = if self.closed && !(0.0..=self.length).contains(&distance) {
			distance.rem_euclid(self.length)
		} else {
			distance
		};
		let clamped = distance.clamp(0.0, self.length);
		let index = if self.reverse {
			self
				.segments
				.partition_point(|segment| segment.end() <= clamped)
		} else {
			self
				.segments
				.partition_point(|segment| segment.end() < clamped)
		};
		let segment = self.segments.get(index).or_else(|| self.segments.last())?;
		let (point, tangent) = segment.sample(clamped, self.accuracy, self.reverse);
		let point = point + tangent * (distance - clamped);
		let tangent = if self.reverse { -tangent } else { tangent };
		Some((
			Vec2::new(point.x as f32, point.y as f32),
			Vec2::new(tangent.x as f32, tangent.y as f32),
		))
	}
}

struct PathPlacement<'a> {
	input:        &'a TextPathInput,
	measured:     Arc<MeasuredPath>,
	start_offset: f64,
}

impl<'a> PathPlacement<'a> {
	fn new(input: &'a TextPathInput, transform: Affine2) -> Self {
		let measured = MeasuredPath::new(&input.path, input.reverse, transform);
		let start_offset = match (input.start_offset, input.path_length) {
			(TextPathOffset::Length(offset), Some(authored)) => {
				f64::from(offset) * (measured.length / f64::from(authored))
			},
			(offset, _) => offset.resolve(measured.length),
		};
		Self {
			input,
			measured: Arc::new(measured),
			start_offset: if start_offset.is_finite() {
				start_offset
			} else {
				0.0
			},
		}
	}

	fn mid_point(&self, at: f32, anchor: f32) -> Option<(Vec2, Vec2)> {
		let at = f64::from(at);
		let distance = self.start_offset + at;
		let allowed = if self.measured.closed {
			let min = f64::from(anchor) * self.measured.length;
			(min..=min + self.measured.length).contains(&at)
		} else {
			(0.0..=self.measured.length).contains(&distance)
		};
		if !allowed {
			return None;
		}
		self.measured.sample(distance)
	}
}

enum TextPathEnd {
	Distance(f32),
	Point(Vec2),
}

struct GlyphFrame<'a> {
	at:               Vec2,
	decoration_shift: f32,
	rotation:         Option<Affine2>,
	vertical:         bool,
	path:             Option<&'a PathPlacement<'a>>,
	path_anchor:      f32,
	path_upright:     bool,
}

impl GlyphFrame<'_> {
	fn frame(&self, offset: f32, center: f32) -> Option<(Affine2, Vec2)> {
		let at = self.at + Vec2::new(offset, 0.0);
		let (base, pivot) = if let Some(path) = self.path {
			let (point, along) = path.mid_point(at.x + center, self.path_anchor)?;
			let across = along.perp();
			let origin = point - center * along + at.y * across;
			(
				Affine2::from_cols_array(&[along.x, along.y, across.x, across.y, origin.x, origin.y]),
				point,
			)
		} else if self.vertical {
			let origin = Vec2::new(-at.y, at.x);
			(Affine2::from_cols_array(&[0.0, 1.0, -1.0, 0.0, origin.x, origin.y]), origin)
		} else {
			(Affine2::from_translation(at), at)
		};
		Some((self.rotation.map_or(base, |rotation| base * rotation), pivot))
	}
}

struct GlyphWarp {
	path:         Arc<MeasuredPath>,
	start_offset: f64,
	local:        Affine2,
}

impl GlyphWarp {
	fn sink<'a>(&'a self, sink: &'a mut dyn PathSink) -> WarpSink<'a> {
		WarpSink { warp: self, sink, from: Vec2::ZERO, first: Vec2::ZERO }
	}

	fn outline(&self, path: &Path) -> Option<Path> {
		let mut warped = PathBuilder::default();
		path.emit(&mut self.sink(&mut warped));
		warped.finish()
	}
}

struct WarpSink<'a> {
	warp:  &'a GlyphWarp,
	sink:  &'a mut dyn PathSink,
	from:  Vec2,
	first: Vec2,
}

impl WarpSink<'_> {
	fn point(&self, p: Vec2) -> Vec2 {
		let Some((base, tangent)) = self
			.warp
			.path
			.sample(self.warp.start_offset + f64::from(p.x))
		else {
			// An invalid outline coordinate cannot be mapped onto the path.
			return p;
		};
		base + tangent.perp() * p.y
	}

	fn line_to_local(&mut self, p: Vec2) {
		let end = self.point(p);
		if self.from.x == p.x {
			self.sink.line_to(end);
		} else {
			let a = self.point(self.from.lerp(p, 1.0 / 3.0));
			let b = self.point(self.from.lerp(p, 2.0 / 3.0));
			self.sink.cubic_to(a, b, end);
		}
		self.from = p;
	}
}

impl PathSink for WarpSink<'_> {
	fn move_to(&mut self, p: Vec2) {
		self.first = self.warp.local.transform_point2(p);
		self.from = self.first;
		let p = self.point(self.first);
		self.sink.move_to(p);
	}

	fn line_to(&mut self, p: Vec2) {
		self.line_to_local(self.warp.local.transform_point2(p));
	}

	fn quad_to(&mut self, a: Vec2, p: Vec2) {
		self.from = self.warp.local.transform_point2(p);
		let a = self.point(self.warp.local.transform_point2(a));
		let p = self.point(self.from);
		self.sink.quad_to(a, p);
	}

	fn cubic_to(&mut self, a: Vec2, b: Vec2, p: Vec2) {
		self.from = self.warp.local.transform_point2(p);
		let a = self.point(self.warp.local.transform_point2(a));
		let b = self.point(self.warp.local.transform_point2(b));
		let p = self.point(self.from);
		self.sink.cubic_to(a, b, p);
	}

	fn close(&mut self) {
		if self.from != self.first {
			self.line_to_local(self.first);
		}
		self.sink.close();
	}
}

/// Glyph, cluster, and decoration placements before the evaluator resolves
/// paint.
pub(crate) struct PositionedText {
	abs_transform:  Affine2,
	bounds:         Option<Rect>,
	abs_bounds:     Option<Rect>,
	placements:     Vec<Placed>,
	metrics:        Vec<Option<TypesetMetrics>>,
	track_clusters: bool,
	warps:          Vec<GlyphWarp>,
}

struct Placed {
	span:  usize,
	frame: Affine2,
	kind:  PlacedKind,
}

impl Placed {
	fn outline(
		&self,
		shaping: &mut (impl Shaper + ?Sized),
		size: f32,
		warps: &[GlyphWarp],
		sink: &mut dyn PathSink,
	) {
		if let Some(glyph) = self.contour(size, warps) {
			glyph.outline(shaping, sink);
		}
	}

	fn contour<'a>(&self, size: f32, warps: &'a [GlyphWarp]) -> Option<GlyphContour<'a>> {
		let PlacedKind::Glyph { face, glyph, warp } = self.kind else {
			return None;
		};
		Some(GlyphContour {
			positioned: PositionedGlyph { glyph, placement: self.frame },
			face,
			size,
			warp: warp.map(|i| &warps[i]),
		})
	}
}

#[derive(Clone, Copy)]
enum PlacedKind {
	Glyph {
		face:  u32,
		glyph: u16,
		warp:  Option<usize>,
	},
	Cluster {
		bounds:           Rect,
		width:            f32,
		join:             bool,
		decoration_shift: f32,
	},
}

impl PositionedText {
	fn place<P>(
		&mut self,
		cluster: &Cluster,
		span: &TextSpanInput<P>,
		metrics: TypesetMetrics,
		placement: &GlyphFrame<'_>,
		glyphs: &[TypesetGlyph],
	) -> Option<TextPathEnd> {
		let on_path = placement.path.is_some();
		let vertical_on_path = placement.vertical && on_path;
		let half_width = cluster.ink_width * 0.5;
		let frame = placement.frame(0.0, cluster.ink_width * cluster.scale * 0.5);
		let mut path_end = None;
		if let Some((frame, pivot)) = frame {
			if vertical_on_path {
				// Continuation starts at the last visible cluster's midpoint
				// plus its advance in user-space x, not farther along the curve.
				path_end = Some(TextPathEnd::Point(pivot + Vec2::new(cluster.advance, 0.0)));
			}
			let height = metrics.ascent + metrics.descent;
			let top = if glyphs[0].upright || placement.path_upright {
				-height * 0.5
			} else {
				-metrics.ascent
			};
			let bounds = Rect::new(0.0, top, cluster.width.max(0.0), height);
			include_rect(&mut self.bounds, bounds.transform(&frame));
			include_rect(&mut self.abs_bounds, bounds.transform(&(self.abs_transform * frame)));
			if self.track_clusters || span.decoration.has_lines() {
				self.placements.push(Placed {
					span: cluster.span,
					frame,
					kind: PlacedKind::Cluster {
						bounds,
						width: cluster.advance,
						join: !on_path,
						decoration_shift: placement.decoration_shift,
					},
				});
			}
		}

		const UPRIGHT_TO_INLINE: Affine2 = Affine2::from_cols_array(&[0.0, -1.0, 1.0, 0.0, 0.0, 0.0]);
		let scale = Affine2::from_scale(Vec2::new(cluster.scale, 1.0));
		let local_base = if placement.path_upright {
			// Rotate around the center of the horizontal advance box, with the
			// font's ascent/descent midpoint on the path baseline.
			let center = f32::midpoint(metrics.ascent, -metrics.descent);
			scale
				* Affine2::from_translation(Vec2::new(half_width + center, half_width))
				* UPRIGHT_TO_INLINE
		} else {
			scale
		};
		let frame = frame.map(|(frame, _)| frame);
		let mut inline = 0.0;
		let mut last_base = None;
		for glyph in glyphs {
			let origin = if glyphs.len() == 1 || vertical_on_path {
				frame
			} else if !on_path {
				frame.map(|frame| {
					frame * Affine2::from_translation(Vec2::new(inline * cluster.scale, 0.0))
				})
			} else if glyph.advance == 0.0 {
				// Marks follow the tangent of their base glyph, not the bend in the
				// baseline.
				last_base.map_or(frame, |(base, base_inline): (Option<Affine2>, f32)| {
					base.map(|base| {
						base
							* Affine2::from_translation(Vec2::new(
								(inline - base_inline) * cluster.scale,
								0.0,
							))
					})
				})
			} else {
				let origin = placement
					.frame(inline * cluster.scale, glyph.advance * cluster.scale * 0.5)
					.map(|(frame, _)| frame);
				last_base = Some((origin, inline));
				origin
			};
			if let Some(origin) = origin {
				if on_path && !vertical_on_path {
					path_end = Some(TextPathEnd::Distance(
						placement.at.x + (inline + glyph.advance) * cluster.scale,
					));
				}
				let (glyph_x, path_inline) = if vertical_on_path {
					(glyph.x + inline, 0.0)
				} else {
					(glyph.x, inline)
				};
				let glyph_offset = Affine2::from_translation(Vec2::new(glyph_x, glyph.y));
				let local = if glyph.upright {
					local_base * UPRIGHT_TO_INLINE * glyph_offset
				} else {
					local_base * glyph_offset
				};
				let warp = placement
					.path
					.filter(|path| path.input.stretch && path.measured.needs_warp())
					.map(|path| {
						let index = self.warps.len();
						let at = Vec2::new(placement.at.x + path_inline * cluster.scale, placement.at.y);
						self.warps.push(GlyphWarp {
							path:         Arc::clone(&path.measured),
							start_offset: path.start_offset,
							local:        Affine2::from_translation(at)
								* placement.rotation.unwrap_or_default()
								* local,
						});
						index
					});
				self.placements.push(Placed {
					span:  cluster.span,
					frame: origin * local,
					kind:  PlacedKind::Glyph { face: glyph.face, glyph: glyph.glyph, warp },
				});
			}
			inline += glyph.advance;
		}
		path_end
	}

	/// Returns the local text bounds for resolving object-bounding-box paints.
	pub(crate) fn bounding_box(&self) -> Rect {
		self.bounds.unwrap_or(Rect::ZERO)
	}

	/// Changes the output transform after measuring all typographic cells.
	pub(crate) fn set_absolute(&mut self, absolute: Affine2) {
		self.abs_transform = absolute;
		self.abs_bounds = None;
		for placed in &self.placements {
			if let PlacedKind::Cluster { bounds, .. } = placed.kind {
				include_rect(&mut self.abs_bounds, bounds.transform(&(absolute * placed.frame)));
			}
		}
	}

	/// Typographic cells plus their continuous stroke, before the owning
	/// element's transform is applied.
	pub(crate) fn stroke_reference_bounds(&self, mut width: impl FnMut(usize) -> f32) -> Rect {
		let mut bounds = self.bounds;
		let (mut previous, mut pad) = (usize::MAX, 0.0);
		for placed in &self.placements {
			if let PlacedKind::Cluster { bounds: cell, .. } = placed.kind {
				if placed.span != previous {
					previous = placed.span;
					pad = 0.5 * width(previous);
				}
				if pad > 0.0 {
					include_rect(&mut bounds, cell.outset(pad).transform(&placed.frame));
				}
			}
		}
		bounds.unwrap_or(Rect::ZERO)
	}

	/// Outlines the positioned glyphs and merges consecutive ones with the same
	/// paint.
	pub(crate) fn outline(
		&self,
		input: &TextInput,
		shaping: &mut (impl Shaper + ?Sized),
		clip_only: bool,
	) -> Option<TextNode> {
		let abs_transform = self.abs_transform;
		let mut flattened = Group { abs_transform, ..Group::default() };
		let rendering_mode = match input.rendering_mode {
			TextRendering::OptimizeSpeed => ShapeRendering::OptimizeSpeed,
			TextRendering::OptimizeLegibility | TextRendering::GeometricPrecision => {
				ShapeRendering::GeometricPrecision
			},
		};
		let mut batch: Option<PaintBatch> = None;
		let mut color_face = None;
		for placed in &self.placements {
			let span = &input.spans[placed.span];
			if let Some(current) = &batch
				&& current.span != placed.span
				&& !same_span_paint(&input.spans[current.span], span)
			{
				batch
					.take()
					.unwrap()
					.finish(input, rendering_mode, &mut flattened);
			}
			let current = batch.get_or_insert_with(|| PaintBatch::new(placed.span));
			current.span = placed.span;
			match placed.kind {
				PlacedKind::Glyph { face, glyph, warp } => {
					let has_color = !clip_only
						&& span.visible
						&& match color_face {
							Some((previous, color)) if previous == face => color,
							_ => {
								let color = shaping.has_color(face);
								color_face = Some((face, color));
								color
							},
						};
					if has_color && let Some(color) = shaping.color_glyph(face, glyph, span.font_size) {
						current.flush_ink(span, rendering_mode, abs_transform);
						let group = color.group(
							self.abs_transform,
							placed.frame,
							warp.map(|warp| &self.warps[warp]),
							rendering_mode,
						);
						if group.has_children() {
							current.ink.push(Node::Group(Box::new(group)));
						}
					} else {
						placed.outline(shaping, span.font_size, &self.warps, &mut current.outline);
					}
				},
				PlacedKind::Cluster { width, join, decoration_shift, .. }
					if !clip_only && span.decoration.has_lines() =>
				{
					let metrics = self.metrics[placed.span]
						.expect("decorations have metrics")
						.decoration_metrics(input.writing_mode);
					current.decorate(
						input,
						DecorationRun {
							span: placed.span,
							frame: decoration_frame(placed.frame, decoration_shift),
							width,
							metrics,
						},
						join,
					);
				},
				PlacedKind::Cluster { .. } => {},
			}
		}
		if let Some(batch) = batch {
			batch.finish(input, rendering_mode, &mut flattened);
		}
		flattened.recompute_bounds();
		let bounding_box = self
			.bounds
			.or_else(|| flattened.has_children().then_some(flattened.bounding_box))?;
		Some(TextNode {
			id: input.id.clone(),
			bounding_box,
			abs_bounding_box: self.abs_bounds.unwrap_or(flattened.abs_bounding_box),
			stroke_bounding_box: flattened.stroke_bounding_box,
			flattened: Box::new(flattened),
		})
	}
}

/// The source element and interaction mode of a shaped span.
#[derive(Clone, Copy, Debug)]
pub struct TextSource<N> {
	/// The `text`, `tspan`, `tref`, `a`, or `textPath` that authored the glyphs.
	pub node:           N,
	/// Its computed pointer interaction.
	pub pointer_events: PointerEvents,
}

/// Text already shaped and painted in local SVG coordinates, with no outlines
/// requested.
pub struct TextStep<'a, N, P> {
	/// Maps the text's local space into the enclosing and output spaces.
	pub placement:      Placement,
	/// How vector outlines or rasterized glyphs should be rendered.
	pub rendering:      TextRendering,
	/// Whether the text is being used as clip geometry rather than painted.
	pub clip_only:      bool,
	pub(crate) input:   &'a TextInput<P>,
	pub(crate) layout:  &'a PositionedText,
	pub(crate) sources: &'a [TextSource<N>],
}

impl<'a, N: Copy, P> TextStep<'a, N, P> {
	/// Returns the local typographic bounds used for object-bounding-box paint
	/// servers.
	pub fn bounds(&self) -> Rect {
		self.layout.bounding_box()
	}

	/// Visits consecutive glyphs of a face and span together, in visual paint
	/// order.
	pub fn runs(&self) -> impl Iterator<Item = GlyphRun<'a, N, P>> {
		let mut remaining = self.layout.placements.as_slice();
		let input = self.input;
		let sources = self.sources;
		let warps = &self.layout.warps;
		iter::from_fn(move || {
			let first = remaining
				.iter()
				.position(|placed| matches!(placed.kind, PlacedKind::Glyph { .. }))?;
			remaining = &remaining[first..];
			let span = remaining[0].span;
			let PlacedKind::Glyph { face, .. } = remaining[0].kind else {
				unreachable!()
			};
			let end = remaining[1..]
				.iter()
				.position(|placed| {
					placed.span != span
						|| matches!(placed.kind, PlacedKind::Glyph { face: next, .. } if next != face)
				})
				.map_or(remaining.len(), |i| i + 1);
			let (placements, rest) = remaining.split_at(end);
			remaining = rest;
			Some(GlyphRun { face, span: &input.spans[span], source: sources[span], placements, warps })
		})
	}

	/// Visits typographic clusters retained for geometry queries or decorations.
	pub fn clusters(&self) -> impl Iterator<Item = TextCluster<'a, N, P>> {
		let layout = self.layout;
		let input = self.input;
		let sources = self.sources;
		layout.placements.iter().filter_map(move |placed| {
			let PlacedKind::Cluster { width, bounds, join, decoration_shift } = placed.kind else {
				return None;
			};
			let metrics = layout.metrics[placed.span]
				.unwrap_or_default()
				.decoration_metrics(input.writing_mode);
			Some(TextCluster {
				span: &input.spans[placed.span],
				source: sources[placed.span],
				placement: placed.frame,
				width,
				metrics,
				bounds,
				join,
				decoration_shift,
			})
		})
	}

	/// Visits one kind of painted decoration. Collinear clusters in a span
	/// share a rule so a dash or wave does not restart at every glyph.
	pub fn decorations(
		&self,
		line: DecorationLine,
	) -> impl Iterator<Item = (&'a TextSpanInput<P>, PositionedDecoration)> {
		let mut clusters = self
			.clusters()
			.take_while(move |_| !self.clip_only)
			.peekable();
		iter::from_fn(move || {
			loop {
				let first = clusters.next()?;
				if !first.span.visible || !first.span.decoration.contains(line) {
					continue;
				}
				let frame = decoration_frame(first.placement, first.decoration_shift);
				let mut width = first.width;
				if first.join {
					while let Some(next) = clusters.peek() {
						let next_frame = decoration_frame(next.placement, next.decoration_shift);
						if !next.join
							|| !ptr::eq(first.span, next.span)
							|| !decoration_adjoins(frame, width, next_frame, next.width)
						{
							break;
						}
						width += next.width;
						clusters.next();
					}
				}
				if let Some(decoration) =
					positioned_decoration(&first.span.decoration, frame, width, first.metrics, line)
				{
					return Some((first.span, decoration));
				}
			}
		})
	}
}

impl<N> TextStep<'_, N, Paint> {
	/// Builds the resolved tree's text node using these same positions and
	/// paints.
	pub fn outline(&self, shaping: &mut (impl Shaper + ?Sized)) -> Option<TextNode> {
		self.layout.outline(self.input, shaping, self.clip_only)
	}
}

/// One visual run of glyphs sharing a face, font size, and span appearance.
pub struct GlyphRun<'a, N, P> {
	/// The shaping provider's face handle, including fallback.
	pub face:   u32,
	/// Computed size, paint, text decoration, and visibility of the span.
	pub span:   &'a TextSpanInput<P>,
	/// DOM origin and interaction of this run.
	pub source: TextSource<N>,
	placements: &'a [Placed],
	warps:      &'a [GlyphWarp],
}

impl<N, P> GlyphRun<'_, N, P> {
	/// Visits glyphs with their sized baseline frames, including a path tangent
	/// or authored rotation.
	pub fn glyphs(&self) -> impl Iterator<Item = PositionedGlyph> + '_ {
		self.contours().map(|glyph| glyph.positioned)
	}

	/// Visits individual glyphs with access to warped text-path contours.
	pub fn contours(&self) -> impl Iterator<Item = GlyphContour<'_>> + '_ {
		self
			.placements
			.iter()
			.filter_map(|placed| placed.contour(self.span.font_size, self.warps))
	}

	/// Appends the run's glyph contours, for sinks that cannot use them
	/// directly.
	pub fn append_outlines(&self, shaping: &mut (impl Shaper + ?Sized), path: &mut dyn PathSink) {
		for placed in self.placements {
			placed.outline(shaping, self.span.font_size, self.warps, path);
		}
	}
}

/// A glyph and the local affine frame used for painting it.
#[derive(Clone, Copy, Debug)]
pub struct PositionedGlyph {
	/// Glyph ID in the run's face.
	pub glyph:     u16,
	/// Sized baseline coordinates to local SVG; its translation is the pen
	/// position.
	pub placement: Affine2,
}

/// One glyph's placement and access to its stretched text-path geometry.
pub struct GlyphContour<'a> {
	/// The affine baseline frame, also used to place color glyph images.
	pub positioned: PositionedGlyph,
	face:           u32,
	size:           f32,
	warp:           Option<&'a GlyphWarp>,
}

impl GlyphContour<'_> {
	/// Appends this glyph's outline in the local SVG coordinate space.
	pub fn outline(&self, shaping: &mut (impl Shaper + ?Sized), path: &mut dyn PathSink) {
		let PositionedGlyph { glyph, placement } = self.positioned;
		if let Some(warp) = self.warp {
			shaping.outline(self.face, glyph, self.size, Affine2::IDENTITY, &mut warp.sink(path));
		} else {
			shaping.outline(self.face, glyph, self.size, placement, path);
		}
	}

	/// Warps palette outlines for `textPath method="stretch"`, if needed,
	/// returning the placement of the resulting paths.
	pub fn place_color_layers(&self, layers: &mut Vec<ColorGlyphLayer>) -> Affine2 {
		let Some(warp) = self.warp else {
			return self.positioned.placement;
		};
		layers.retain_mut(|layer| {
			let Some(path) = warp.outline(&layer.path) else {
				return false;
			};
			layer.path = path;
			true
		});
		Affine2::IDENTITY
	}
}

/// A typographic cluster and any text decoration attached to it.
pub struct TextCluster<'a, N, P> {
	/// The computed span, including paints and decorations.
	pub span:         &'a TextSpanInput<P>,
	/// DOM origin and interaction of this cluster.
	pub source:       TextSource<N>,
	/// Maps the cluster's baseline coordinates into the text's local space.
	pub placement:    Affine2,
	/// Inline advance in baseline coordinates before applying `placement`.
	pub width:        f32,
	metrics:          TypesetMetrics,
	bounds:           Rect,
	join:             bool,
	decoration_shift: f32,
}

impl<N, P> TextCluster<'_, N, P> {
	/// Returns the typographic rectangle in baseline coordinates.
	pub const fn bounds(&self) -> Rect {
		self.bounds
	}

	/// Visits underline and overline geometry below glyphs and strikeout
	/// geometry above them.
	pub fn decorations(&self) -> impl Iterator<Item = PositionedDecoration> {
		let frame = decoration_frame(self.placement, self.decoration_shift);
		DecorationLine::ALL.into_iter().filter_map(move |line| {
			positioned_decoration(&self.span.decoration, frame, self.width, self.metrics, line)
		})
	}
}

/// A decoration rule positioned in the text's local coordinate space.
#[derive(Clone, Copy, Debug)]
pub struct PositionedDecoration {
	/// The line whose paint is drawn with this geometry.
	pub line: DecorationLine,
	frame:    Affine2,
	geometry: DecorationGeometry,
}

impl PositionedDecoration {
	/// Appends the closed contours of the decoration.
	pub fn append_to(self, path: &mut dyn PathSink) {
		self.geometry.append_to(self.frame, path);
	}

	/// Bounds of the decoration band after an extra outer transform.
	pub fn bounds(self, outer: Affine2) -> Rect {
		self.geometry.band().transform(&(outer * self.frame))
	}
}

fn decoration_frame(mut frame: Affine2, shift: f32) -> Affine2 {
	frame.translation.x += shift;
	frame
}

fn adjoining(end: Vec2, start: Vec2) -> bool {
	(end - start).length_squared() < 1e-8
}

fn decoration_adjoins(frame: Affine2, width: f32, next: Affine2, next_width: f32) -> bool {
	width.signum() == next_width.signum()
		&& frame.matrix2 == next.matrix2
		&& adjoining(frame.transform_point2(Vec2::new(width, 0.0)), next.translation)
}

fn positioned_decoration<P>(
	lines: &TextDecoration<P>,
	frame: Affine2,
	width: f32,
	metrics: TypesetMetrics,
	line: DecorationLine,
) -> Option<PositionedDecoration> {
	if !lines.contains(line) {
		return None;
	}
	let (offset, thickness) = match line {
		DecorationLine::Underline => (metrics.underline_position, metrics.underline_thickness),
		DecorationLine::Overline => (-metrics.ascent, metrics.underline_thickness),
		DecorationLine::LineThrough => (-metrics.strikeout_position, metrics.strikeout_thickness),
	};
	let geometry = DecorationGeometry::new(lines.styles[line as usize], width, offset, thickness)?;
	Some(PositionedDecoration { line, frame, geometry })
}

fn include_rect(bounds: &mut Option<Rect>, rect: Rect) {
	*bounds = Some(bounds.map_or(rect, |bounds| bounds.union(&rect)));
}

impl<P> TextDecoration<P> {
	const fn has_lines(&self) -> bool {
		self.underline || self.overline || self.line_through
	}

	const fn contains(&self, line: DecorationLine) -> bool {
		match line {
			DecorationLine::Underline => self.underline,
			DecorationLine::Overline => self.overline,
			DecorationLine::LineThrough => self.line_through,
		}
	}
}

/// Whether `ch` stays upright in vertical text (CSS `text-orientation: mixed`:
/// `Vertical_Orientation` U and Tu), the rule the text engine shapes with.
fn upright(ch: char) -> bool {
	matches!(char_orientation(ch), Orientation::Upright | Orientation::TransformedOrUpright)
}

fn same_span_paint(a: &TextSpanInput, b: &TextSpanInput) -> bool {
	a.visible == b.visible
		&& a.paint_order == b.paint_order
		&& a.opacity == b.opacity
		&& same_fill(a.fill.as_ref(), b.fill.as_ref())
		&& same_stroke(a.stroke.as_ref(), b.stroke.as_ref())
}

impl<P> TextSpanInput<P> {
	/// Returns the resolved fill and stroke of this decoration line.
	pub fn decoration_paint(
		&self,
		line: DecorationLine,
	) -> (Option<&ResolvedFill<P>>, Option<&ResolvedStroke<P>>) {
		self.decoration.paints[line as usize]
			.as_ref()
			.map_or((self.fill.as_ref(), self.stroke.as_ref()), |paint| {
				(paint.fill.as_ref(), paint.stroke.as_ref())
			})
	}
}

fn same_decoration_paint(
	a: &TextSpanInput,
	a_line: DecorationLine,
	b: &TextSpanInput,
	b_line: DecorationLine,
) -> bool {
	let (fill, stroke) = a.decoration_paint(a_line);
	let (other_fill, other_stroke) = b.decoration_paint(b_line);
	same_fill(fill, other_fill) && same_stroke(stroke, other_stroke)
}

fn same_fill(a: Option<&ResolvedFill<Paint>>, b: Option<&ResolvedFill<Paint>>) -> bool {
	match (a, b) {
		(Some(a), Some(b)) => {
			a.opacity == b.opacity && a.rule == b.rule && same_paint(&a.paint, &b.paint)
		},
		(None, None) => true,
		_ => false,
	}
}

fn same_stroke(a: Option<&ResolvedStroke<Paint>>, b: Option<&ResolvedStroke<Paint>>) -> bool {
	match (a, b) {
		(Some(a), Some(b)) => {
			a.style == b.style
				&& a.opacity == b.opacity
				&& a.viewport_space == b.viewport_space
				&& same_paint(&a.paint, &b.paint)
		},
		(None, None) => true,
		_ => false,
	}
}

fn same_paint(a: &Paint, b: &Paint) -> bool {
	match (a, b) {
		(Paint::Color(a), Paint::Color(b)) => a == b,
		(Paint::LinearGradient(a), Paint::LinearGradient(b)) => Arc::ptr_eq(a, b) || a == b,
		(Paint::RadialGradient(a), Paint::RadialGradient(b)) => Arc::ptr_eq(a, b) || a == b,
		(Paint::Pattern(a), Paint::Pattern(b)) => Arc::ptr_eq(a, b),
		_ => false,
	}
}

impl ColorGlyph {
	/// Appends the glyph as standalone SVG ink in an existing SVG document
	/// (with the xlink namespace declared), including any palette or image.
	pub fn write_svg(self, out: &mut String, placement: Affine2, precision: u8) {
		let group = self.group(Affine2::IDENTITY, placement, None, ShapeRendering::default());
		if group.has_children() {
			crate::write::append_group(out, &group, precision);
		}
	}

	fn group(
		self,
		absolute: Affine2,
		frame: Affine2,
		warp: Option<&GlyphWarp>,
		rendering_mode: ShapeRendering,
	) -> Group {
		match self {
			ColorGlyph::Layers(layers) => {
				let transform = if warp.is_none() {
					frame
				} else {
					Affine2::IDENTITY
				};
				let abs_transform = absolute * transform;
				let mut group = Group { transform, abs_transform, ..Group::default() };
				for layer in layers {
					let data = if let Some(warp) = warp {
						let Some(path) = warp.outline(&layer.path) else {
							continue;
						};
						path
					} else {
						layer.path
					};
					let bounds = data.tight_bounds();
					group.children.push(Node::Path(Box::new(PathNode {
						axis_raster: None,
						id: String::new(),
						visible: true,
						fill: Some(layer.fill),
						stroke: None,
						paint_order: PaintOrder::default(),
						rendering_mode,
						data,
						abs_transform,
						bounding_box: bounds,
						stroke_bounding_box: bounds,
					})));
				}
				group
			},
			ColorGlyph::Image { image, bounds } => {
				let transform = frame * Affine2::from_translation(Vec2::new(bounds.x, bounds.y));
				let abs_transform = absolute * transform;
				let mut group = Group { transform, abs_transform, ..Group::default() };
				group.children.push(Node::Image(Box::new(ImageNode {
					id: String::new(),
					visible: true,
					size: bounds.size(),
					rendering_mode: crate::ImageRendering::OptimizeQuality,
					kind: image,
					abs_transform,
					bounding_box: Rect::new(0.0, 0.0, bounds.w, bounds.h),
				})));
				group
			},
		}
	}
}

#[derive(Clone, Copy)]
struct DecorationRun {
	span:    usize,
	frame:   Affine2,
	width:   f32,
	metrics: TypesetMetrics,
}

struct PaintBatch {
	span:        usize,
	outline:     PathBuilder,
	ink:         Vec<Node>,
	runs:        [Option<DecorationRun>; 3],
	decorations: Vec<DecorationBatch>,
}

impl PaintBatch {
	fn new(span: usize) -> Self {
		Self {
			span,
			outline: PathBuilder::default(),
			ink: Vec::new(),
			runs: [None, None, None],
			decorations: Vec::new(),
		}
	}

	fn decorate(&mut self, input: &TextInput, next: DecorationRun, join: bool) {
		let span = &input.spans[next.span];
		for line in DecorationLine::ALL {
			let active = span.decoration.contains(line);
			if active
				&& join
				&& let Some(run) = &mut self.runs[line as usize]
			{
				let previous = &input.spans[run.span];
				if run.metrics == next.metrics
					&& decoration_adjoins(run.frame, run.width, next.frame, next.width)
					&& previous.decoration.styles[line as usize] == span.decoration.styles[line as usize]
					&& same_decoration_paint(previous, line, span, line)
				{
					run.width += next.width;
					continue;
				}
			}
			self.flush_decoration(input, line);
			self.runs[line as usize] = active.then_some(next);
		}
	}

	fn flush_decoration(&mut self, input: &TextInput, line: DecorationLine) {
		let Some(run) = self.runs[line as usize].take() else {
			return;
		};
		let span = &input.spans[run.span];
		let Some(decoration) =
			positioned_decoration(&span.decoration, run.frame, run.width, run.metrics, line)
		else {
			return;
		};
		if self.decorations.last().is_none_or(|batch| {
			!same_decoration_paint(&input.spans[batch.span], batch.line, span, line)
		}) {
			self.decorations.push(DecorationBatch {
				span: run.span,
				line,
				below: PathBuilder::default(),
				above: PathBuilder::default(),
			});
		}
		let batch = self.decorations.last_mut().unwrap();
		decoration.append_to(if line.before_glyphs() {
			&mut batch.below
		} else {
			&mut batch.above
		});
	}

	fn flush_ink(
		&mut self,
		span: &TextSpanInput,
		rendering_mode: ShapeRendering,
		transform: Affine2,
	) {
		let outline = mem::take(&mut self.outline);
		if let Some(path) = path_node(
			outline,
			span,
			span.fill.as_ref(),
			span.stroke.as_ref(),
			rendering_mode,
			transform,
		) {
			self.ink.push(Node::Path(Box::new(path)));
		}
	}

	fn finish(mut self, input: &TextInput, rendering_mode: ShapeRendering, flattened: &mut Group) {
		for line in DecorationLine::ALL {
			self.flush_decoration(input, line);
		}
		let span = &input.spans[self.span];
		let abs_transform = flattened.abs_transform;
		let mut layer = Group { opacity: span.opacity, abs_transform, ..Group::default() };
		let target = if span.opacity < 1.0 {
			&mut layer
		} else {
			&mut *flattened
		};
		for batch in &mut self.decorations {
			let span = &input.spans[batch.span];
			let (fill, stroke) = span.decoration_paint(batch.line);
			if let Some(path) = path_node(
				mem::take(&mut batch.below),
				span,
				fill,
				stroke,
				rendering_mode,
				abs_transform,
			) {
				target.children.push(Node::Path(Box::new(path)));
			}
		}
		if self.ink.is_empty() {
			if let Some(path) = path_node(
				mem::take(&mut self.outline),
				span,
				span.fill.as_ref(),
				span.stroke.as_ref(),
				rendering_mode,
				abs_transform,
			) {
				target.children.push(Node::Path(Box::new(path)));
			}
		} else {
			self.flush_ink(span, rendering_mode, abs_transform);
			target.children.append(&mut self.ink);
		}
		for batch in self.decorations {
			let span = &input.spans[batch.span];
			let (fill, stroke) = span.decoration_paint(batch.line);
			if let Some(path) =
				path_node(batch.above, span, fill, stroke, rendering_mode, abs_transform)
			{
				target.children.push(Node::Path(Box::new(path)));
			}
		}
		if layer.has_children() {
			flattened.children.push(Node::Group(Box::new(layer)));
		}
	}
}

struct DecorationBatch {
	span:  usize,
	line:  DecorationLine,
	below: PathBuilder,
	above: PathBuilder,
}

fn path_node(
	builder: PathBuilder,
	span: &TextSpanInput,
	fill: Option<&ResolvedFill<Paint>>,
	stroke: Option<&ResolvedStroke<Paint>>,
	rendering_mode: ShapeRendering,
	abs_transform: Affine2,
) -> Option<PathNode> {
	let data = builder.finish()?;
	let bounds = data.tight_bounds();
	let stroke = stroke
		.cloned()
		.map(|stroke| stroke.into_tree(abs_transform));
	let stroke_bounds = stroke.as_ref().map_or(bounds, |stroke| {
		let style = &stroke.style;
		let miter =
			matches!(style.join, LineJoin::Miter | LineJoin::MiterClip).then_some(style.miter_limit);
		bounds.outset(stroke_padding(style.width, style.cap == LineCap::Square, miter))
	});
	Some(PathNode {
		axis_raster: None,
		id: String::new(),
		visible: span.visible,
		fill: fill.map(|fill| Fill {
			paint:   fill.paint.clone(),
			opacity: fill.opacity,
			rule:    fill.rule,
		}),
		stroke,
		paint_order: span.paint_order,
		rendering_mode,
		data,
		abs_transform,
		bounding_box: bounds,
		stroke_bounding_box: stroke_bounds,
	})
}

#[cfg(test)]
pub(crate) mod tests {
	use aiden_color::Rgb8;

	use super::*;
	use crate::Color;

	/// Shapes deterministic visual-order squares without fixture or system
	/// fonts.
	pub struct TestTypesetter;

	impl Typesetter for TestTypesetter {
		fn typeset(
			&self,
			text: &str,
			spans: &[TypesetSpan<'_>],
			flow: TextFlow,
			out: &mut Vec<TypesetGlyph>,
		) {
			// A fallback conjunct has one cluster, a base, and an attached mark.
			if text == "A क्षB" {
				out.extend([
					TypesetGlyph {
						span:    0,
						cluster: 0,
						face:    0,
						glyph:   1,
						x:       0.0,
						y:       0.0,
						advance: 10.0,
						upright: false,
					},
					TypesetGlyph {
						span:    0,
						cluster: 1,
						face:    0,
						glyph:   0,
						x:       0.0,
						y:       0.0,
						advance: 10.0,
						upright: false,
					},
					TypesetGlyph {
						span:    1,
						cluster: 2,
						face:    7,
						glyph:   1,
						x:       0.0,
						y:       0.0,
						advance: 12.0,
						upright: false,
					},
					TypesetGlyph {
						span:    1,
						cluster: 2,
						face:    7,
						glyph:   1,
						x:       -7.0,
						y:       -2.0,
						advance: 0.0,
						upright: false,
					},
					TypesetGlyph {
						span:    2,
						cluster: 11,
						face:    0,
						glyph:   1,
						x:       0.0,
						y:       0.0,
						advance: 10.0,
						upright: false,
					},
				]);
				return;
			}
			// A mock Arabic ligature in its visual position before the Latin
			// glyph.
			if text == "لاa" {
				out.extend([
					TypesetGlyph {
						span:    0,
						cluster: 0,
						face:    0,
						glyph:   1,
						x:       0.0,
						y:       0.0,
						advance: 10.0,
						upright: false,
					},
					TypesetGlyph {
						span:    0,
						cluster: 0,
						face:    0,
						glyph:   1,
						x:       -8.0,
						y:       -2.0,
						advance: 0.0,
						upright: false,
					},
					TypesetGlyph {
						span:    0,
						cluster: 4,
						face:    0,
						glyph:   1,
						x:       0.0,
						y:       0.0,
						advance: 10.0,
						upright: false,
					},
				]);
				return;
			}
			let append = |(cluster, ch): (usize, char)| {
				let span = spans
					.iter()
					.position(|style| style.range.contains(&cluster))
					.unwrap();
				let style = &spans[span];
				let space = ch == ' ';
				let face = match style.font.families.first() {
					Some(FontFamily::Named(name)) if name == "Outer" => 3,
					Some(FontFamily::Named(name)) if name == "Inner" => 7,
					_ if style
						.font
						.families
						.contains(&FontFamily::Named("Default Face".into())) =>
					{
						3
					},
					_ => 0,
				};
				let upright = flow.vertical && ch == '字';
				let advance = if upright {
					15.0
				} else if matches!(style.font.families.first(), Some(FontFamily::Named(name)) if name == "Optical Test")
				{
					if style.font.disable_optical_sizing {
						14.0
					} else {
						style.size
					}
				} else if matches!(style.font.families.first(), Some(FontFamily::Named(name)) if name == "Axis Test")
				{
					let get = |tag, fallback| {
						style
							.font
							.variations
							.as_deref()
							.unwrap_or_default()
							.iter()
							.rev()
							.find(|(axis, _)| *axis == tag)
							.map_or(fallback, |(_, value)| *value)
					};
					get(*b"wght", f32::from(style.font.weight.0)) / 100.0
						+ get(*b"wdth", style.font.stretch_percent.unwrap_or(100.0)) / 10.0
						- get(*b"slnt", -style.font.oblique_angle.unwrap_or(0.0))
				} else {
					10.0
				};
				out.push(TypesetGlyph {
					span: span as u32,
					cluster: cluster as u32,
					face,
					glyph: match ch {
						'🌈' => 2,
						'📷' => 3,
						_ => u16::from(!space),
					},
					x: if upright { -3.0 } else { 0.0 },
					y: if upright { 8.0 } else { 0.0 },
					advance,
					upright,
				});
			};
			if flow.rtl {
				text.char_indices().rev().for_each(append);
			} else if text == "aبرb" {
				iter::once((0, 'a'))
					.chain(text[1..5].char_indices().rev().map(|(at, ch)| (at + 1, ch)))
					.chain([(5, 'b')])
					.for_each(append);
			} else {
				text.char_indices().for_each(append);
			}
		}

		fn metrics(&self, face: Option<u32>, font: &Font, size: f32) -> TypesetMetrics {
			let (ascent, descent) = match face {
				Some(7) => (11.0, 3.0),
				None if matches!(font.families.first(), Some(FontFamily::Named(name)) if name == "Script Face") => {
					(size * 0.75, size * 0.25)
				},
				None
					if font.families.iter().any(
						|family| matches!(family, FontFamily::Named(name) if name == "Default Face"),
					) =>
				{
					(9.0, 2.0)
				},
				_ => (8.0, 2.0),
			};
			TypesetMetrics {
				ascent,
				descent,
				x_height: 4.0,
				cap_height: 6.0,
				underline_position: 2.0,
				underline_thickness: 2.0,
				strikeout_position: 3.0,
				strikeout_thickness: 2.0,
			}
		}

		fn has_color(&self, face: u32) -> bool {
			face == 0
		}

		fn color_glyph(&self, _: u32, glyph: u16, _: f32) -> Option<ColorGlyph> {
			match glyph {
				2 => {
					let mut layers = Vec::new();
					for (color, size) in [(Rgb8::new(255, 0, 0), 4.0), (Rgb8::new(0, 0, 255), 2.0)] {
						let mut path = PathBuilder::default();
						path.push_rect(0.0, -size, size, size, 0.0, 0.0);
						layers.push(ColorGlyphLayer {
							path: path.finish().unwrap(),
							fill: Fill {
								paint:   Paint::Color(Color::Rgb(color)),
								opacity: 1.0,
								rule:    Default::default(),
							},
						});
					}
					Some(ColorGlyph::Layers(layers))
				},
				3 => {
					let image = crate::RasterImage::from_pixels(crate::Pixels {
						width:  1,
						height: 1,
						data:   vec![aiden_color::PremulRgba8([0, 255, 0, 255])],
					});
					Some(ColorGlyph::Image {
						image:  ImageKind::Raster(Arc::new(image)),
						bounds: Rect::new(1.0, -4.0, 4.0, 4.0),
					})
				},
				_ => None,
			}
		}

		fn outline(
			&self,
			face: u32,
			glyph: u16,
			_: f32,
			placement: Affine2,
			path: &mut dyn PathSink,
		) {
			if glyph == 0 {
				return;
			}
			let top = match face {
				3 => -5.0,
				7 => -6.0,
				_ => -4.0,
			};
			let [a, b, c, d] =
				[Vec2::new(0.0, top), Vec2::new(4.0, top), Vec2::new(4.0, 0.0), Vec2::ZERO]
					.map(|point| placement.transform_point2(point));
			path.move_to(a);
			path.line_to(b);
			path.line_to(c);
			path.line_to(d);
			path.close();
		}
	}

	fn fill(color: Rgb8) -> ResolvedFill<Paint> {
		ResolvedFill {
			paint:   Paint::Color(Color::Rgb(color)),
			opacity: 1.0,
			rule:    Default::default(),
		}
	}

	fn span(range: Range<usize>) -> TextSpanInput {
		TextSpanInput {
			range,
			font: Font::default(),
			font_size: 12.0,
			letter_spacing: 0.0,
			word_spacing: 0.0,
			visible: true,
			fill: Some(fill(Rgb8::BLACK)),
			stroke: None,
			ink: TextInk::default(),
			paint_order: PaintOrder::default(),
			opacity: 1.0,
			text_anchor: TextAnchor::Start,
			dominant_baseline: DominantBaseline::Auto,
			alignment_baseline: AlignmentBaseline::Auto,
			baseline_shift: 0.0,
			decoration: TextDecoration::default(),
			text_path: TextPath::Linear,
			small_caps: false,
		}
	}

	fn draw(input: &TextInput) -> TextNode {
		let options = Options { typesetter: Some(Arc::new(TestTypesetter)), ..Options::default() };
		layout_text(input, &options, Affine2::IDENTITY).unwrap()
	}

	fn read_tree(svg: &str) -> crate::Tree {
		let options = Options { typesetter: Some(Arc::new(TestTypesetter)), ..Options::default() };
		let doc = aiden_xml::Document::parse(svg).unwrap();
		crate::Tree::from_xml(&doc, &options).unwrap()
	}

	fn text_in(group: &Group) -> Option<&TextNode> {
		group.children.iter().find_map(|node| match node {
			Node::Group(group) => text_in(group),
			Node::Text(text) => Some(&**text),
			_ => None,
		})
	}

	fn paths(text: &TextNode) -> impl Iterator<Item = &PathNode> {
		text.flattened.children.iter().map(|node| match node {
			Node::Path(path) => &**path,
			_ => panic!("expected an outline path"),
		})
	}

	fn starts(path: &PathNode) -> impl Iterator<Item = Vec2> {
		path
			.data
			.segs()
			.iter()
			.filter_map(|segment| match *segment {
				Seg::Move(point) => Some(point),
				_ => None,
			})
	}

	fn assert_starts(actual: impl Iterator<Item = Vec2>, expected: &[(f32, f32)]) {
		let actual: Vec<_> = actual.collect();
		assert_eq!(actual.len(), expected.len());
		for (actual, &(x, y)) in actual.into_iter().zip(expected) {
			let expected = Vec2::new(x, y);
			assert!((actual - expected).length() < 1e-4, "{actual:?} != {expected:?}");
		}
	}

	#[test]
	fn absolute_coordinates_start_new_chunks_at_utf8_character_boundaries() {
		let text = draw(&TextInput {
			full_text: "éABC".into(),
			spans: vec![span(0..3), span(3..5)],
			positions: vec![
				CharPosition { x: Some(10.0), y: Some(20.0), ..CharPosition::default() },
				CharPosition { x: Some(40.0), ..CharPosition::default() },
				CharPosition { y: Some(60.0), ..CharPosition::default() },
			],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[
			(10.0, 16.0),
			(40.0, 16.0),
			(50.0, 56.0),
			(60.0, 56.0),
		]);
	}

	#[test]
	fn anchor_uses_the_chunk_advance_in_both_base_directions() {
		for (direction, positions) in
			[(TextDirection::Ltr, [30.0, 19.0, 8.0]), (TextDirection::Rtl, [8.0, 19.0, 30.0])]
		{
			for (text_anchor, left) in [TextAnchor::Start, TextAnchor::Middle, TextAnchor::End]
				.into_iter()
				.zip(positions)
			{
				let text = draw(&TextInput {
					full_text: "ab".into(),
					spans: vec![TextSpanInput { text_anchor, letter_spacing: 2.0, ..span(0..2) }],
					direction,
					positions: vec![CharPosition {
						x: Some(30.0),
						y: Some(8.0),
						..CharPosition::default()
					}],
					..TextInput::default()
				});
				assert_starts(paths(&text).flat_map(starts), &[(left, 4.0), (left + 12.0, 4.0)]);
			}
		}
	}

	#[test]
	fn anchor_uses_both_edges_of_negatively_displaced_clusters() {
		for (anchor, left) in
			[(TextAnchor::Start, 100.0), (TextAnchor::Middle, 70.0), (TextAnchor::End, 40.0)]
		{
			let text = draw(&TextInput {
				full_text: "ABC".into(),
				spans: vec![TextSpanInput { text_anchor: anchor, ..span(0..3) }],
				positions: vec![
					CharPosition { x: Some(100.0), ..CharPosition::default() },
					CharPosition { dx: -60.0, ..CharPosition::default() },
				],
				..TextInput::default()
			});
			assert_starts(paths(&text).flat_map(starts), &[
				(left + 50.0, -4.0),
				(left, -4.0),
				(left + 10.0, -4.0),
			]);
		}
	}

	#[test]
	fn anchoring_omits_trailing_spacing_and_keeps_negative_gaps() {
		let ideograph = draw(&TextInput {
			full_text: "字".into(),
			spans: vec![TextSpanInput {
				text_anchor: TextAnchor::Middle,
				letter_spacing: 100.0,
				..span(0..3)
			}],
			positions: vec![CharPosition { x: Some(100.0), ..CharPosition::default() }],
			..TextInput::default()
		});
		assert_starts(paths(&ideograph).flat_map(starts), &[(95.0, -4.0)]);

		let negative = draw(&TextInput {
			full_text: "ABC".into(),
			spans: vec![TextSpanInput {
				text_anchor: TextAnchor::Middle,
				letter_spacing: -40.0,
				..span(0..3)
			}],
			positions: vec![CharPosition { x: Some(100.0), ..CharPosition::default() }],
			..TextInput::default()
		});
		assert_starts(paths(&negative).flat_map(starts), &[
			(130.0, -4.0),
			(100.0, -4.0),
			(70.0, -4.0),
		]);
		assert_eq!(negative.bounding_box, Rect::new(70.0, -8.0, 70.0, 10.0));
	}

	#[test]
	fn object_bounds_measure_clusters_without_trailing_letter_spacing() {
		let text = draw(&TextInput {
			full_text: "a b".into(),
			spans: vec![TextSpanInput { letter_spacing: 3.0, word_spacing: 4.0, ..span(0..3) }],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(0.0, -4.0), (30.0, -4.0)]);
		assert_eq!(text.bounding_box, Rect::new(0.0, -8.0, 40.0, 10.0));
	}

	#[test]
	fn a_fallback_conjunct_is_not_split_at_its_scalar_boundary() {
		let text = draw(&TextInput {
			full_text: "A क्षB".into(),
			spans: vec![span(0..2), span(2..11), span(11..12)],
			positions: vec![
				CharPosition::default(),
				CharPosition::default(),
				CharPosition::default(),
				CharPosition { dx: 4.0, ..CharPosition::default() },
			],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[
			(0.0, -4.0),
			(20.0, -6.0),
			(25.0, -8.0),
			(36.0, -4.0),
		]);
		assert_eq!(text.bounding_box, Rect::new(0.0, -11.0, 46.0, 14.0));
	}

	#[test]
	fn rotation_moves_a_ligature_and_its_mark_together() {
		let text = draw(&TextInput {
			full_text: "لاa".into(),
			spans: vec![span(0..5)],
			positions: vec![
				CharPosition { rotate: Some(90.0), ..CharPosition::default() },
				CharPosition { dx: 4.0, dy: 3.0, rotate: Some(-90.0), ..CharPosition::default() },
			],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(4.0, 0.0), (6.0, 2.0), (14.0, -1.0)]);
	}

	#[test]
	fn relative_displacement_and_rotation_follow_visual_glyph_clusters() {
		let text = draw(&TextInput {
			full_text: "éb".into(),
			spans: vec![span(0..3)],
			direction: TextDirection::Rtl,
			positions: vec![
				CharPosition {
					x:      Some(40.0),
					y:      Some(20.0),
					dx:     2.0,
					dy:     3.0,
					rotate: None,
				},
				CharPosition { dx: 4.0, dy: -2.0, rotate: Some(90.0), ..CharPosition::default() },
			],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(30.0, 21.0), (32.0, 19.0)]);
	}

	#[test]
	fn baselines_and_shifts_use_the_font_metrics() {
		let text = draw(&TextInput {
			full_text: "abc".into(),
			spans: vec![
				TextSpanInput {
					dominant_baseline: DominantBaseline::TextTop,
					baseline_shift: 2.0,
					..span(0..1)
				},
				TextSpanInput {
					dominant_baseline: DominantBaseline::Central,
					alignment_baseline: AlignmentBaseline::Middle,
					..span(1..2)
				},
				TextSpanInput { dominant_baseline: DominantBaseline::TextBottom, ..span(2..3) },
			],
			positions: vec![CharPosition { y: Some(20.0), ..CharPosition::default() }],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(0.0, 22.0), (10.0, 18.0), (20.0, 14.0)]);
	}

	#[test]
	fn text_path_starts_a_chunk_and_does_not_bridge_move_to_gaps() {
		let mut path = PathBuilder::default();
		path.parse("M0 10 H10 M30 20 V30");
		let text = draw(&TextInput {
			full_text: "aBCZ".into(),
			spans: vec![span(0..1), TextSpanInput {
				text_path: TextPath::Path(Arc::new(TextPathInput {
					path:         path.finish().unwrap(),
					start_offset: TextPathOffset::Length(0.0),
					path_length:  None,
					reverse:      false,
					stretch:      false,
				})),
				..span(1..4)
			}],
			positions: vec![CharPosition { x: Some(10.0), y: Some(40.0), ..CharPosition::default() }],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(10.0, 36.0), (0.0, 6.0), (34.0, 20.0)]);
	}

	#[test]
	fn text_path_samples_ink_and_decorates_the_spaced_cluster() {
		let mut path = PathBuilder::default();
		path.parse("M0 10 H12 V40");
		let text = draw(&TextInput {
			full_text: "ab".into(),
			spans: vec![TextSpanInput {
				letter_spacing: 10.0,
				decoration: TextDecoration { underline: true, ..TextDecoration::default() },
				text_path: TextPath::Path(Arc::new(TextPathInput {
					path:         path.finish().unwrap(),
					start_offset: TextPathOffset::Length(0.0),
					path_length:  None,
					reverse:      false,
					stretch:      false,
				})),
				..span(0..2)
			}],
			..TextInput::default()
		});
		let outlines: Vec<_> = paths(&text).collect();
		assert_starts(starts(outlines[0]), &[(0.0, 11.0), (11.0, 18.0)]);
		assert_starts(starts(outlines[1]), &[(0.0, 6.0), (16.0, 18.0)]);
		assert_eq!(outlines[0].bounding_box, Rect::new(0.0, 11.0, 20.0, 17.0));
	}

	#[test]
	fn consecutive_equal_paints_share_one_path_across_spans_and_chunks() {
		let text = draw(&TextInput {
			full_text: "abcd".into(),
			spans: vec![
				span(0..1),
				TextSpanInput { font_size: 14.0, ..span(1..2) },
				TextSpanInput { fill: Some(fill(Rgb8::new(255, 0, 0))), ..span(2..3) },
				span(3..4),
			],
			positions: vec![CharPosition::default(), CharPosition {
				x: Some(30.0),
				..CharPosition::default()
			}],
			..TextInput::default()
		});
		let outlines: Vec<_> = paths(&text).collect();
		assert_eq!(outlines.len(), 3);
		assert_starts(starts(outlines[0]), &[(0.0, -4.0), (30.0, -4.0)]);
		assert_starts(starts(outlines[1]), &[(40.0, -4.0)]);
		assert_starts(starts(outlines[2]), &[(50.0, -4.0)]);
	}

	#[test]
	fn decorations_use_their_own_offsets_and_do_not_split_the_glyph_paint_run() {
		let baseline = 20.0;
		let input = TextInput {
			full_text: "abc".into(),
			spans: vec![
				TextSpanInput {
					decoration: TextDecoration {
						underline: true,
						overline: true,
						line_through: true,
						..TextDecoration::default()
					},
					..span(0..1)
				},
				TextSpanInput {
					decoration: TextDecoration {
						underline: true,
						overline: true,
						line_through: true,
						..TextDecoration::default()
					},
					..span(1..2)
				},
				span(2..3),
			],
			positions: vec![CharPosition { y: Some(baseline), ..CharPosition::default() }],
			..TextInput::default()
		};
		let span = &input.spans[0];
		let metrics = TestTypesetter.metrics(None, &span.font, span.font_size);
		// The overline is centered on the ascent line and shares the underline's
		// thickness.
		let overline_top = baseline - metrics.ascent - metrics.underline_thickness * 0.5;
		let underline_top = baseline + metrics.underline_position - metrics.underline_thickness * 0.5;
		let underline_bottom = underline_top + metrics.underline_thickness;
		let text = draw(&input);
		let outlines: Vec<_> = paths(&text).collect();
		assert_eq!(outlines.len(), 3);
		assert_starts(starts(outlines[0]), &[(0.0, underline_top), (0.0, overline_top)]);
		assert_eq!(
			outlines[0].bounding_box,
			Rect::new(0.0, overline_top, 20.0, underline_bottom - overline_top)
		);
		assert_starts(starts(outlines[1]), &[(0.0, 16.0), (10.0, 16.0), (20.0, 16.0)]);
		assert_eq!(outlines[2].bounding_box, Rect::new(0.0, 16.0, 20.0, 2.0));
	}

	#[test]
	fn inherited_decoration_styles_follow_glyph_rotation_and_outer_transform() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
				<g transform="translate(4 8) scale(2 3)">
					<text x="10" y="20" rotate="90" style="text-decoration: underline double red"><tspan
						style="text-decoration: overline wavy blue">A</tspan></text>
				</g>
			</svg>"#,
		);
		let mut outlines = paths(text_in(tree.root()).unwrap());
		let underline = outlines.next().unwrap();
		let overline = outlines.next().unwrap();
		assert_starts(starts(underline), &[(11.0, 20.0), (7.0, 20.0)]);
		assert_starts(starts(underline).map(|p| underline.abs_transform.transform_point2(p)), &[
			(26.0, 68.0),
			(18.0, 68.0),
		]);
		assert!(
			overline
				.data
				.segs()
				.iter()
				.any(|segment| matches!(segment, Seg::Quad(..)))
		);
	}

	#[test]
	fn vertical_text_uses_upright_origins_and_advances_between_sideways_glyphs() {
		let text = draw(&TextInput {
			full_text: "a字b".into(),
			spans: vec![span(0..5)],
			writing_mode: TextWritingMode::Vertical,
			positions: vec![CharPosition { x: Some(20.0), y: Some(10.0), ..CharPosition::default() }],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(21.0, 10.0), (17.0, 24.0), (21.0, 35.0)]);
	}

	#[test]
	fn vertical_baselines_measure_from_the_center_of_the_column() {
		// Primary metrics: ascent 8, descent 2, x-height 4. Move right
		// by (8 − 2) / 2 minus the selected baseline's height.
		for property in ["alignment-baseline", "dominant-baseline"] {
			for (value, dx) in [
				("auto", 0.0),
				("hanging", -3.4),
				("middle", 1.0),
				("central", 0.0),
				("alphabetic", 3.0),
				("ideographic", 5.0),
				("mathematical", -1.0),
				("text-before-edge", -5.0),
				("text-after-edge", 5.0),
			] {
				let tree = read_tree(&format!(
					r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
					<text x="100" y="20" writing-mode="tb" {property}="{value}">字A</text>
				</svg>"#,
				));
				assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
					(97.0 + dx, 24.0),
					(101.0 + dx, 35.0),
				]);
			}
		}
	}

	#[test]
	fn baseline_alignment_uses_primary_metrics_but_bounds_use_the_shaped_face() {
		let text = draw(&TextInput {
			full_text: "a".into(),
			spans: vec![TextSpanInput {
				font: Font { families: vec![FontFamily::Named("Inner".into())], ..Font::default() },
				alignment_baseline: AlignmentBaseline::BeforeEdge,
				..span(0..1)
			}],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(0.0, 2.0)]);
		assert_eq!(text.bounding_box, Rect::new(0.0, -3.0, 10.0, 14.0));
	}

	#[test]
	fn default_family_follows_authored_families_for_shape_and_metrics() {
		let input = TextInput {
			full_text: "ab".into(),
			spans: vec![
				TextSpanInput {
					font: Font {
						families: vec![FontFamily::Named("Missing".into())],
						..Font::default()
					},
					alignment_baseline: AlignmentBaseline::BeforeEdge,
					..span(0..1)
				},
				TextSpanInput {
					font: Font { families: vec![FontFamily::Named("Inner".into())], ..Font::default() },
					..span(1..2)
				},
			],
			..TextInput::default()
		};
		let options = Options {
			font_family: "Default Face".into(),
			typesetter: Some(Arc::new(TestTypesetter)),
			..Options::default()
		};
		let text = layout_text(&input, &options, Affine2::IDENTITY).unwrap();
		assert_starts(paths(&text).flat_map(starts), &[(0.0, 4.0), (10.0, -6.0)]);
	}

	#[test]
	fn inherited_underline_and_strikeout_keep_independent_paints() {
		let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<g text-decoration="line-through"><text x="10" y="20" fill="blue">
				<tspan fill="green" text-decoration="underline"><tspan fill="red">A</tspan><tspan fill="red" text-decoration="underline">B</tspan></tspan>
			</text></g>
		</svg>"#;
		let options = Options { typesetter: Some(Arc::new(TestTypesetter)), ..Options::default() };
		let doc = aiden_xml::Document::parse(svg).unwrap();
		let tree = crate::Tree::from_xml(&doc, &options).unwrap();
		let text = text_in(tree.root()).unwrap();
		let paths: Vec<_> = paths(text).collect();
		assert_eq!(paths.len(), 4);
		for (path, (color, expected)) in paths.iter().zip([
			(Rgb8::new(0, 128, 0), &[(10.0, 21.0)][..]),
			(Rgb8::new(255, 0, 0), &[(20.0, 21.0)][..]),
			(Rgb8::new(255, 0, 0), &[(10.0, 16.0), (20.0, 16.0)][..]),
			(Rgb8::new(0, 0, 255), &[(10.0, 16.0)][..]),
		]) {
			assert!(
				matches!(&path.fill.as_ref().unwrap().paint, Paint::Color(Color::Rgb(c)) if *c == color)
			);
			assert_starts(starts(path), expected);
		}
	}

	#[test]
	fn reordered_glyphs_keep_their_span_paint_and_logical_shifts() {
		let text = draw(&TextInput {
			full_text: "aبرb".into(),
			spans: vec![
				span(0..1),
				TextSpanInput { fill: Some(fill(Rgb8::new(0, 128, 0))), ..span(1..3) },
				span(3..6),
			],
			positions: vec![CharPosition::default(), CharPosition {
				dy: 8.0,
				..CharPosition::default()
			}],
			..TextInput::default()
		});
		let outlines: Vec<_> = paths(&text).collect();
		assert_eq!(outlines.len(), 3);
		assert_starts(starts(outlines[0]), &[(0.0, -4.0), (10.0, 4.0)]);
		assert_starts(starts(outlines[1]), &[(20.0, 4.0)]);
		assert_starts(starts(outlines[2]), &[(30.0, 4.0)]);
	}

	#[test]
	fn text_length_changes_spacing_or_ink_before_centering() {
		for (adjust, second, width) in [("spacing", 45.0, 4.0), ("spacingAndGlyphs", 40.0, 8.0)] {
			let tree = read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
					<text x="50" y="20" text-anchor="middle" textLength="60" lengthAdjust="{adjust}">ABC</text>
				</svg>"#,
			));
			let text = text_in(tree.root()).unwrap();
			let outline = paths(text).next().unwrap();
			assert_starts(starts(outline), &[
				(20.0, 16.0),
				(second, 16.0),
				(second * 2.0 - 20.0, 16.0),
			]);
			assert_eq!(outline.bounding_box.w, second * 2.0 - 40.0 + width);
		}
	}

	#[test]
	fn nested_text_lengths_use_the_child_as_one_spacing_unit() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text y="20" textLength="80%">A<tspan textLength="40" lengthAdjust="spacingAndGlyphs">BC</tspan>D</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[
			(0.0, 16.0),
			(20.0, 16.0),
			(40.0, 16.0),
			(70.0, 16.0),
		]);
	}

	#[test]
	fn scaling_a_text_length_does_not_scale_an_already_adjusted_child() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text y="20" textLength="80" lengthAdjust="spacingAndGlyphs">A<tspan textLength="40" lengthAdjust="spacingAndGlyphs">BC</tspan>DE</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		let outline = paths(text).next().unwrap();
		assert_starts(starts(outline), &[
			(0.0, 16.0),
			(40.0 / 3.0, 16.0),
			(100.0 / 3.0, 16.0),
			(160.0 / 3.0, 16.0),
			(200.0 / 3.0, 16.0),
		]);
	}

	#[test]
	fn text_anchor_belongs_to_the_span_starting_each_absolute_chunk() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text x="10" y="20">A<tspan x="60" text-anchor="middle">BC</tspan>D</text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(10.0, 16.0),
			(45.0, 16.0),
			(55.0, 16.0),
			(65.0, 16.0),
		]);
	}

	#[test]
	fn vertical_inline_displacements_continue_across_cross_axis_resets() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text x="20" y="10" writing-mode="tb">A<tspan x="30" dy="-5">B</tspan>C</text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(21.0, 10.0),
			(31.0, 15.0),
			(31.0, 25.0),
		]);
	}

	#[test]
	fn text_length_zero_collapses_ink_when_scaling_and_ignores_negative_lengths() {
		for (length, width) in [(0, 0.0), (-1, 14.0)] {
			let tree = read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
					<text x="10" y="20" textLength="{length}" lengthAdjust="spacingAndGlyphs">AB</text>
				</svg>"#,
			));
			let text = text_in(tree.root()).unwrap();
			let outline = paths(text).next().unwrap();
			assert_eq!(outline.bounding_box.w, width);
			assert_eq!(outline.bounding_box.x, 10.0);
		}
	}

	#[test]
	fn scaling_vertical_text_length_stretches_only_its_inline_axis() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text x="20" y="10" writing-mode="tb" textLength="40" lengthAdjust="spacingAndGlyphs">AB</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		let outline = paths(text).next().unwrap();
		assert_starts(starts(outline), &[(21.0, 10.0), (21.0, 30.0)]);
		assert_eq!(outline.bounding_box, Rect::new(17.0, 10.0, 4.0, 28.0));
	}

	#[test]
	fn path_length_calibrates_numeric_offsets_without_rescaling_percentages() {
		for offset in ["4", "25%"] {
			let tree = read_tree(&format!(
				r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="50">
					<defs><path id="track" d="M20 20 H180" pathLength="16"/></defs>
					<text><textPath href="#track" startOffset="{offset}">AB</textPath></text>
				</svg>"##,
			));
			let text = text_in(tree.root()).unwrap();
			assert_starts(paths(text).flat_map(starts), &[(60.0, 16.0), (70.0, 16.0)]);
		}
	}

	#[test]
	fn text_path_reversed_side_calibrates_absolute_start_offset() {
		let tree = read_tree(
			r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<defs><path id="track" d="M0 20 H50" transform="scale(2 1)" pathLength="10"/></defs>
			<text><textPath href="#track" side="right" startOffset="2">AB</textPath></text>
		</svg>"##,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[(80.0, 24.0), (70.0, 24.0)]);
	}

	#[test]
	fn closed_text_path_wraps_once_at_the_start_offset() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text><textPath path="M0 20 H20 V40 H0 Z" startOffset="95%">ABCDEFGHIJ</textPath></text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		let positions: Vec<_> = paths(text).flat_map(starts).collect();
		assert_starts(positions.iter().take(2).copied(), &[(-4.0, 16.0), (6.0, 16.0)]);
		assert_eq!(positions.len(), 8);
	}

	#[test]
	fn inline_path_error_falls_back_only_without_a_drawable_prefix() {
		for (inline, expected) in [("Error", (0.0, 26.0)), ("M0 20 H14 Error", (0.0, 16.0))] {
			let tree = read_tree(&format!(
				r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
					<defs><path id="track" d="M0 30 H14"/></defs>
					<text><textPath href="#track" path="{inline}" x="8" y="8">ABC</textPath></text>
				</svg>"##,
			));
			let text = text_in(tree.root()).unwrap();
			assert_starts(paths(text).flat_map(starts), &[expected]);
		}
	}

	#[test]
	fn path_spans_keep_relative_normal_displacement_and_continue_from_the_last_glyph() {
		let tree = read_tree(
			r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<defs><path id="track" d="M0 20 H50"/></defs>
			<text><textPath href="#track">A<tspan dy="3" rotate="90">B</tspan><textPath href="#track">X</textPath>C</textPath>D</text>
		</svg>"##,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 16.0),
			(14.0, 23.0),
			(20.0, 19.0),
			(30.0, 16.0),
		]);
	}

	#[test]
	fn text_after_a_path_can_override_either_coordinate() {
		for (attrs, expected) in [
			("", (15.0, 16.0)),
			(r#"x="40""#, (40.0, 16.0)),
			(r#"y="30""#, (15.0, 26.0)),
			(r#"x="40" y="30""#, (40.0, 26.0)),
		] {
			let tree = read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
				<text><textPath path="M0 20 H80" startOffset="5">A</textPath><tspan {attrs}>B</tspan></text>
				</svg>"#,
			));
			assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
				(5.0, 16.0),
				expected,
			]);
		}
	}

	#[test]
	fn text_after_an_unplaced_path_glyph_starts_at_the_start_offset() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text><textPath path="M0 20 H10" startOffset="7">A</textPath>B</text>
			</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[(7.0, 16.0)]);
	}

	#[test]
	fn alternating_path_and_linear_text_keep_independent_path_origins() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
			<text x="5" y="15">A<textPath path="M10 30 H90">B</textPath><tspan>C</tspan><textPath path="M40 40 V75">D</textPath>.</text>
			</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(5.0, 11.0),
			(10.0, 26.0),
			(20.0, 26.0),
			(44.0, 40.0),
			(40.0, 46.0),
		]);
	}

	#[test]
	fn collapsed_space_in_a_path_advances_along_it_across_element_boundaries() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
			<text x="5" y="15">
				A
				<textPath path="M10 30 H22 V80">
					B
				</textPath>
				<tspan> C </tspan>
				<textPath path="M40 40 V75"> D </textPath>
				.
			</text>
			</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(5.0, 11.0),
			(10.0, 26.0),
			(22.0, 34.0),
			(44.0, 40.0),
			(40.0, 56.0),
		]);
	}

	#[test]
	fn an_invalid_text_path_ends_the_anchored_chunk() {
		for attrs in ["", r##"href="#missing""##, r#"path="M8 16h0 M9 17h0""#] {
			let tree = read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160">
				<text x="100" y="60" text-anchor="middle">Some <textPath {attrs}>long</textPath> text</text>
			</svg>"#,
			));
			// Four glyphs plus the collapsed space each advance ten units,
			// so the first chunk starts at 100 − 50 / 2.
			assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
				(75.0, 56.0),
				(85.0, 56.0),
				(95.0, 56.0),
				(105.0, 56.0),
			]);
		}
	}

	#[test]
	fn an_absolute_position_resumes_text_after_an_invalid_path() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160">
			<text x="100" y="60" text-anchor="middle">Some <textPath>long</textPath> text <tspan x="100" y="120">next</tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(75.0, 56.0),
			(85.0, 56.0),
			(95.0, 56.0),
			(105.0, 56.0),
			(80.0, 116.0),
			(90.0, 116.0),
			(100.0, 116.0),
			(110.0, 116.0),
		]);
	}

	#[test]
	fn initial_invalid_path_hides_unanchored_following_text() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160">
			<text x="100" y="60" text-anchor="middle"><textPath>long</textPath> text</text>
		</svg>"#,
		);
		assert!(text_in(tree.root()).is_none());
	}

	#[test]
	fn text_path_nested_in_a_tspan_is_ignored_before_collapsing_whitespace() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="160">
			<text x="100" y="60" text-anchor="middle">Some <tspan><textPath>long</textPath></tspan> text</text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(55.0, 56.0),
			(65.0, 56.0),
			(75.0, 56.0),
			(85.0, 56.0),
			(105.0, 56.0),
			(115.0, 56.0),
			(125.0, 56.0),
			(135.0, 56.0),
		]);
	}

	#[test]
	fn text_path_dy_translates_the_entire_outline_along_the_normal() {
		let tree = |dy| {
			read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="80">
				<text dy="{dy}"><textPath path="M20 20 V50 H60">A</textPath></text>
				</svg>"#,
			))
		};
		let baseline = tree(0);
		let shifted = tree(5);
		let expected = paths(text_in(baseline.root()).unwrap())
			.next()
			.unwrap()
			.data
			.transformed(&Affine2::from_translation(Vec2::new(-5.0, 0.0)))
			.unwrap();
		let outline = paths(text_in(shifted.root()).unwrap()).next().unwrap();
		assert_eq!(outline.data.segs(), expected.segs());
	}

	#[test]
	fn curved_text_path_samples_analytical_points_and_tangents() {
		let mut builder = PathBuilder::default();
		builder.parse("M0 0 C0 80 80 80 80 0");
		let path = builder.finish().unwrap();
		let transform = Affine2::from_scale(Vec2::splat(8192.0));
		let measured = MeasuredPath::new(&path, false, transform);
		// This symmetric cubic is at (40, 60), heading right, halfway along.
		let (mid, mid_tangent) = measured.sample(measured.length * 0.5).unwrap();
		assert_starts([mid, mid_tangent].into_iter(), &[(40.0, 60.0), (1.0, 0.0)]);
		let (start, start_tangent) = measured.sample(-5.0).unwrap();
		let (end, end_tangent) = measured.sample(measured.length + 5.0).unwrap();
		assert_eq!((start, start_tangent), (Vec2::new(0.0, -5.0), Vec2::Y));
		assert_eq!((end, end_tangent), (Vec2::new(80.0, -5.0), -Vec2::Y));
	}

	#[test]
	fn text_path_stationary_endpoints_keep_one_sided_tangents_under_reversal() {
		let mut builder = PathBuilder::default();
		builder.parse("M0 0 C0 0 0 10 5 10 C10 10 10 10 10 10");
		let path = builder.finish().unwrap();
		let measured = MeasuredPath::new(&path, true, Affine2::IDENTITY);
		let (start, start_tangent) = measured.sample(-2.0).unwrap();
		let (end, end_tangent) = measured.sample(measured.length + 2.0).unwrap();
		assert_eq!((start, start_tangent), (Vec2::new(12.0, 10.0), -Vec2::X));
		assert_eq!((end, end_tangent), (Vec2::new(0.0, -2.0), -Vec2::Y));
	}

	#[test]
	fn closed_subpath_does_not_wrap_or_join_across_a_following_move() {
		let mut builder = PathBuilder::default();
		builder.parse("M0 0 H10 Z M30 0 V10");
		let path = builder.finish().unwrap();
		let forward = MeasuredPath::new(&path, false, Affine2::IDENTITY);
		let reverse = MeasuredPath::new(&path, true, Affine2::IDENTITY);
		assert_eq!(forward.sample(20.0), Some((Vec2::ZERO, -Vec2::X)));
		assert_eq!(reverse.sample(10.0), Some((Vec2::new(30.0, 0.0), -Vec2::Y)));
		assert_eq!(forward.sample(35.0), Some((Vec2::new(30.0, 15.0), Vec2::Y)));
	}

	#[test]
	fn stretch_warps_outlines_on_a_single_cubic() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
			<text><textPath path="M20 20 C20 60 60 60 60 20" method="stretch">A</textPath></text>
		</svg>"#,
		);
		// The glyph starts four units above its baseline. Its outline starts on
		// the normal at the path origin, not on the tangent at the glyph
		// midpoint.
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[(24.0, 20.0)]);
	}

	#[test]
	fn text_path_glyph_spacing_and_normal_offsets_scale_with_the_path() {
		let layout = |curve, scale: f32| {
			let mut path = PathBuilder::default();
			path.parse(curve);
			let input = TextInput {
				full_text: "ABC".into(),
				spans: vec![TextSpanInput {
					text_path: TextPath::Path(Arc::new(TextPathInput {
						path:         path.finish().unwrap(),
						start_offset: TextPathOffset::Length(0.0),
						path_length:  None,
						reverse:      false,
						stretch:      false,
					})),
					..span(0..3)
				}],
				positions: [12.0, -6.0, 3.0]
					.map(|dy| CharPosition { dy: dy * scale, ..CharPosition::default() })
					.into(),
				lengths: vec![TextLength { range: 0..3, length: 30.0 * scale, scale_ink: true }],
				..TextInput::default()
			};
			let mut shaping = SharedShaper::new(&TestTypesetter, "sans-serif");
			let device_transform = Affine2::from_scale(Vec2::splat(scale.recip()));
			position_text(&input, &mut shaping, device_transform, false).unwrap()
		};
		let large = layout("M20 73 C35 108 85 108 100 73 C115 38 165 38 180 73", 1.0);
		let small = layout("M.2 .73 C.35 1.08 .85 1.08 1 .73 C1.15 .38 1.65 .38 1.8 .73", 0.01);
		assert_eq!(large.placements.len(), 3);
		assert_eq!(small.placements.len(), 3);
		for (large, small) in large.placements.iter().zip(&small.placements) {
			assert!((large.frame.translation - 100.0 * small.frame.translation).length() < 0.01);
		}
	}

	#[test]
	fn vertical_text_path_uses_horizontal_glyph_metrics_and_continues_from_the_last_midpoint() {
		for spacing in [0.0, 5.0] {
			let mut path = PathBuilder::default();
			path.parse("M0 20 H17");
			let input = TextInput {
				full_text: "字字A".into(),
				spans: vec![
					TextSpanInput {
						text_path: TextPath::Path(Arc::new(TextPathInput {
							path:         path.finish().unwrap(),
							start_offset: TextPathOffset::Length(-3.0),
							path_length:  None,
							reverse:      false,
							stretch:      false,
						})),
						letter_spacing: spacing,
						..span(0..6)
					},
					span(6..7),
				],
				writing_mode: TextWritingMode::Vertical,
				..TextInput::default()
			};
			let mut shaping = SharedShaper::new(&TestTypesetter, "sans-serif");
			let layout = position_text(&input, &mut shaping, Affine2::IDENTITY, false).unwrap();
			let frames = || layout.placements.iter().map(|placed| placed.frame);
			assert_starts(frames().map(|frame| frame.translation), &[
				(5.0, 25.0),
				(15.0 + spacing, 25.0),
				(19.0 + spacing, 20.0),
			]);
			assert_starts(frames().map(|frame| frame.transform_vector2(Vec2::X)), &[
				(0.0, -1.0),
				(0.0, -1.0),
				(0.0, 1.0),
			]);
		}
	}

	#[test]
	fn vertical_text_path_overline_uses_half_the_font_height() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text writing-mode="tb" text-decoration="overline"><textPath path="M0 20 H80">字</textPath></text>
			</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(starts(paths(text).next().unwrap()), &[(0.0, 14.0)]);
	}

	#[test]
	fn vertical_text_path_exit_lays_out_the_shared_space_in_the_straight_column() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
			<text writing-mode="tb" letter-spacing="5" text-decoration="overline"><textPath path="M0 20 H12 V80">字 </textPath> 字</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		// The last path glyph has midpoint (5, 20) and advance 10.
		// The linear space starts at (15, 20), then advances 10 + 5.
		let mut outlines = paths(text);
		assert_starts(starts(outlines.next().unwrap()), &[(0.0, 14.0), (18.0, 20.0)]);
		assert_starts(starts(outlines.next().unwrap()), &[(4.0, 25.0), (12.0, 39.0)]);
	}

	#[test]
	fn stretched_text_path_warps_outline_points_instead_of_rotating_the_glyph() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text><textPath path="M0 20 H7 V40" startOffset="5" method="stretch">A</textPath></text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[(5.0, 16.0)]);
		let path = paths(text).next().unwrap();
		assert!(
			path.data.segs().iter().any(
				|segment| matches!(*segment, Seg::Cubic(_, _, end) if end == Vec2::new(11.0, 22.0))
			)
		);
	}

	#[test]
	fn tref_uses_only_referenced_characters_with_the_callers_positions_and_paint() {
		let tree = read_tree(
			r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<defs>
				<g id="words" x="90"><title>skip</title>A<tspan fill="red">B</tspan><tref href="#loop"/></g>
				<tref id="loop" href="#loop"/>
			</defs>
			<text y="20"><tref href="#missing">invalid</tref><tref x="40" fill="green" href="#words">ignored</tref>C</text>
		</svg>"##,
		);
		let text = text_in(tree.root()).unwrap();
		let outlines: Vec<_> = paths(text).collect();
		assert_eq!(outlines.len(), 2);
		assert_starts(starts(outlines[0]), &[(40.0, 16.0), (50.0, 16.0)]);
		assert_starts(starts(outlines[1]), &[(60.0, 16.0)]);
		assert!(
			matches!(&outlines[0].fill.as_ref().unwrap().paint, Paint::Color(Color::Rgb(color)) if *color == Rgb8::new(0, 128, 0))
		);
	}

	#[test]
	fn tref_does_not_follow_a_reference_inside_the_target() {
		let tree = read_tree(
			r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
				<defs><text id="indirect"><tref href="#letters"/></text><text id="letters">XY</text></defs>
				<text x="10" y="20">A<tref href="#indirect"/>B</text>
			</svg>"##,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[(10.0, 16.0), (20.0, 16.0)]);
	}

	#[test]
	fn tref_does_not_copy_unknown_svg_or_foreign_elements() {
		let tree = read_tree(
			r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
				<defs>
					<not-a-text id="unknown">XY</not-a-text>
					<text xmlns="http://www.w3.org/1999/xhtml" id="foreign">XY</text>
				</defs>
				<text x="10" y="20">A<tref href="#unknown"/><tref href="#foreign"/>B</text>
			</svg>"##,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[(10.0, 16.0), (20.0, 16.0)]);
	}

	#[test]
	fn baseline_shift_on_text_moves_its_direct_characters() {
		for (shift, ink_top) in [("10", 6.0), ("50%", 4.0), ("super", 11.0)] {
			let tree = read_tree(&format!(
				r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
				<text y="20" font-size="24" baseline-shift="{shift}">A</text>
			</svg>"#,
			));
			assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[(0.0, ink_top)]);
		}
	}

	#[test]
	fn baseline_shift_on_text_also_moves_and_accumulates_with_its_spans() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text y="40" baseline-shift="10">A<tspan baseline-shift="10">B</tspan><tspan baseline-shift="baseline">C</tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 26.0),
			(10.0, 16.0),
			(20.0, 26.0),
		]);
	}

	#[test]
	fn vertical_baseline_shift_on_text_moves_the_column_right() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
			<text x="100" y="20" writing-mode="tb" baseline-shift="10">字<tspan>A</tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(107.0, 24.0),
			(111.0, 35.0),
		]);
	}

	#[test]
	fn baseline_shift_percentages_use_the_declaring_span_font_size() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
			<text y="60" font-size="12" style="line-height:20px"><tspan font-size="40" baseline-shift="25%">A<tspan font-size="8">B</tspan></tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 46.0),
			(10.0, 46.0),
		]);
	}

	#[test]
	fn baseline_shift_script_keywords_use_the_declaring_font_and_size() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
			<text y="60" font-size="12"><tspan baseline-shift="super">A<tspan font-family="Script Face" font-size="40" baseline-shift="sub">B</tspan></tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 51.0),
			(10.0, 71.0),
		]);
	}

	#[test]
	fn baseline_shift_scripts_move_by_half_the_font_height_in_either_direction() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
			<text y="60" font-family="Script Face" font-size="24"><tspan baseline-shift="super">A</tspan><tspan baseline-shift="sub">B</tspan></text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 44.0),
			(10.0, 68.0),
		]);
	}

	#[test]
	fn baselines_accumulate_script_offsets_and_nested_percentages() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text y="20" font-size="20" style="line-height:32px">A<tspan baseline-shift="super">B<tspan baseline-shift="-25%">C
				<tspan baseline-shift="sub">D</tspan></tspan></tspan><tspan alignment-baseline="mathematical">E</tspan></text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[
			(0.0, 16.0),
			(10.0, 11.0),
			(20.0, 16.0),
			(40.0, 21.0),
			(50.0, 20.0),
		]);
	}

	#[test]
	fn optical_sizing_inherits_and_accepts_a_css_override() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<g font-optical-sizing="none">
				<text font-family="Optical Test" font-size="24" y="20">A<tspan style="font-optical-sizing: auto">B</tspan>C</text>
			</g>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, 16.0),
			(14.0, 16.0),
			(38.0, 16.0),
		]);
	}

	#[test]
	fn explicit_font_axes_override_matching_and_normal_inherits_no_axes() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text font-family="Axis Test" font-weight="400" font-stretch="83%" font-style="oblique 9deg" y="20"
				font-variation-settings="'wght' 800, 'wght' 200, 'wdth' 50, 'slnt' -3">
				A<tspan font-weight="bolder" font-variation-settings="normal">B</tspan>CD
			</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		assert_starts(paths(text).flat_map(starts), &[
			(0.0, 16.0),
			(10.0, 16.0),
			(34.3, 16.0),
			(44.3, 16.0),
		]);
	}

	#[test]
	fn color_outlines_and_bitmaps_keep_intrinsic_paint_placement_and_order() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text x="10" y="20" fill="purple">A🌈📷B</text>
		</svg>"#,
		);
		let text = text_in(tree.root()).unwrap();
		let [Node::Path(first), Node::Group(layers), Node::Group(bitmap), Node::Path(last)] =
			text.flattened.children.as_slice()
		else {
			panic!("expected monochrome, vector, bitmap, monochrome")
		};
		assert_starts(starts(first), &[(10.0, 16.0)]);
		assert_starts(starts(last), &[(40.0, 16.0)]);
		assert_eq!(layers.transform.translation, Vec2::new(20.0, 20.0));
		let colors: Vec<_> = layers
			.children
			.iter()
			.map(|node| {
				let Node::Path(path) = node else {
					panic!("expected a palette outline")
				};
				let Paint::Color(color) = path.fill.as_ref().unwrap().paint else {
					panic!("expected solid color")
				};
				color
			})
			.collect();
		assert_eq!(colors, [Color::Rgb(Rgb8::new(255, 0, 0)), Color::Rgb(Rgb8::new(0, 0, 255))]);
		assert_eq!(bitmap.transform.translation, Vec2::new(31.0, 16.0));
		let [Node::Image(image)] = bitmap.children.as_slice() else {
			panic!("expected one glyph image")
		};
		let ImageKind::Raster(image) = &image.kind else {
			panic!("expected premultiplied glyph pixels")
		};
		assert_eq!(image.pixels().unwrap().data[0].0, [0, 255, 0, 255]);
	}

	#[test]
	fn percentage_tracking_uses_the_run_font_size() {
		let tree = read_tree(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
			<text font-size="20" letter-spacing="5%">AB</text>
		</svg>"#,
		);
		assert_starts(paths(text_in(tree.root()).unwrap()).flat_map(starts), &[
			(0.0, -4.0),
			(11.0, -4.0),
		]);
	}

	#[test]
	fn tracking_does_not_break_cursive_runs_in_mixed_text() {
		let text = draw(&TextInput {
			full_text: "aبرb".into(),
			spans: vec![TextSpanInput { letter_spacing: 4.0, ..span(0..6) }],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[
			(0.0, -4.0),
			(14.0, -4.0),
			(24.0, -4.0),
			(38.0, -4.0),
		]);
	}

	#[test]
	fn text_path_preserves_marks_and_applies_dy_to_logical_clusters() {
		let mut path = PathBuilder::default();
		path.parse("M0 50 H80");
		let text = draw(&TextInput {
			full_text: "لاa".into(),
			spans: vec![TextSpanInput {
				text_path: TextPath::Path(Arc::new(TextPathInput {
					path:         path.finish().unwrap(),
					start_offset: TextPathOffset::Length(0.0),
					path_length:  None,
					reverse:      false,
					stretch:      false,
				})),
				..span(0..5)
			}],
			positions: vec![CharPosition::default(), CharPosition {
				dy: 8.0,
				..CharPosition::default()
			}],
			..TextInput::default()
		});
		assert_starts(paths(&text).flat_map(starts), &[(0.0, 46.0), (2.0, 44.0), (10.0, 54.0)]);
	}
}
