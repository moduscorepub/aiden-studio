//! PDF graphics operator codes and compiled page operator list (modeled on
//! PDF.js `OPS`).

use std::sync::Arc;

use aiden_color::Rgba;
use aiden_math::{Affine2, Rect};
use aiden_path::{FillRule, LineCap, LineJoin, Path};

/// PDF graphics operator code (mirrors PDF.js `OPS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Ops {
	/// `w` — Set line width.
	SetLineWidth         = 2,
	/// `J` — Set line cap style.
	SetLineCap           = 3,
	/// `j` — Set line join style.
	SetLineJoin          = 4,
	/// `M` — Set miter limit.
	SetMiterLimit        = 5,
	/// `d` — Set line dash pattern.
	SetDash              = 6,
	/// `ri` — Set color rendering intent.
	SetRenderingIntent   = 7,
	/// `i` — Set flatness tolerance.
	SetFlatness          = 8,
	/// `gs` — Set parameters from an `ExtGState` dictionary.
	SetGState            = 9,
	/// `q` — Save graphics state.
	Save                 = 10,
	/// `Q` — Restore graphics state.
	Restore              = 11,
	/// `cm` — Concatenate transformation matrix.
	Transform            = 12,
	/// `m` — Begin new subpath.
	MoveTo               = 13,
	/// `l` — Append straight line segment.
	LineTo               = 14,
	/// `c` — Append cubic Bézier curve.
	CurveTo              = 15,
	/// `v` — Append cubic Bézier curve (initial control point = current point).
	CurveTo2             = 16,
	/// `y` — Append cubic Bézier curve (final control point = end point).
	CurveTo3             = 17,
	/// `h` — Close current subpath.
	ClosePath            = 18,
	/// `re` — Append rectangle.
	Rectangle            = 19,
	/// `S` — Stroke path.
	Stroke               = 20,
	/// `s` — Close and stroke path.
	CloseStroke          = 21,
	/// `f` / `F` — Fill path (nonzero winding).
	Fill                 = 22,
	/// `f*` — Fill path (even-odd).
	EoFill               = 23,
	/// `B` — Fill and stroke path (nonzero winding).
	FillStroke           = 24,
	/// `B*` — Fill and stroke path (even-odd).
	EoFillStroke         = 25,
	/// `b` — Close, fill, and stroke path (nonzero winding).
	CloseFillStroke      = 26,
	/// `b*` — Close, fill, and stroke path (even-odd).
	CloseEoFillStroke    = 27,
	/// `n` — End path without filling or stroking.
	EndPath              = 28,
	/// `W` — Clip path (nonzero winding).
	Clip                 = 29,
	/// `W*` — Clip path (even-odd).
	EoClip               = 30,
	/// `BT` — Begin text object.
	BeginText            = 31,
	/// `ET` — End text object.
	EndText              = 32,
	/// `Tc` — Set character spacing.
	SetCharSpacing       = 33,
	/// `Tw` — Set word spacing.
	SetWordSpacing       = 34,
	/// `Tz` — Set horizontal scaling (percentage).
	SetHScale            = 35,
	/// `TL` — Set text leading.
	SetLeading           = 36,
	/// `Tf` — Set text font and size.
	SetFont              = 37,
	/// `Tr` — Set text rendering mode.
	SetTextRenderingMode = 38,
	/// `Ts` — Set text rise.
	SetTextRise          = 39,
	/// `Td` — Move text position.
	MoveText             = 40,
	/// `TD` — Move text position and set leading.
	SetLeadingMoveText   = 41,
	/// `Tm` — Set text matrix and text line matrix.
	SetTextMatrix        = 42,
	/// `T*` — Move to start of next text line.
	NextLine             = 43,
	/// `Tj` — Show text string.
	ShowText             = 44,
	/// `TJ` — Show text with individual glyph adjustments.
	ShowSpacedText       = 45,
	/// `'` — Move to next line and show text.
	NextLineShowText     = 46,
	/// `"` — Set word/char spacing, move to next line, and show text.
	NextLineSetSpacingShowText = 47,
	/// `CS` — Set stroke color space.
	SetStrokeColorSpace  = 52,
	/// `cs` — Set fill color space.
	SetFillColorSpace    = 53,
	/// `SC` / `SCN` — Set stroke color.
	SetStrokeColor       = 54,
	/// `sc` / `scn` — Set fill color.
	SetFillColor         = 55,
	/// `G` — Set stroke gray.
	SetStrokeGray        = 56,
	/// `g` — Set fill gray.
	SetFillGray          = 57,
	/// `RG` — Set stroke RGB.
	SetStrokeRgbColor    = 58,
	/// `rg` — Set fill RGB.
	SetFillRgbColor      = 59,
	/// `K` — Set stroke CMYK.
	SetStrokeCmykColor   = 60,
	/// `k` — Set fill CMYK.
	SetFillCmykColor     = 61,
	/// `sh` — Paint shading pattern.
	ShadingFill          = 62,
	/// `BMC` — Begin marked-content sequence.
	BeginMarkedContent   = 69,
	/// `BDC` — Begin marked-content sequence with property list.
	BeginMarkedContentProps = 70,
	/// `EMC` — End marked-content sequence.
	EndMarkedContent     = 71,
	/// Begin transparency/form group.
	BeginGroup           = 74,
	/// End transparency/form group.
	EndGroup             = 75,
	/// Paint a Form `XObject` (begin).
	PaintFormXObjectBegin = 72,
	/// Paint a Form `XObject` (end).
	PaintFormXObjectEnd  = 73,
	/// Paint an Image `XObject`.
	PaintImageXObject    = 85,
	/// Paint an Image Mask `XObject` (aiden mask).
	PaintImageMaskXObject = 83,
	/// Paint an Inline Image (`BI`/`ID`/`EI`).
	PaintInlineImageXObject = 86,
	/// Paint a Tiling Pattern fill/stroke.
	SetFillPattern       = 89,
	/// Paint a Tiling Pattern stroke.
	SetStrokePattern     = 90,
	/// Compound path construction (like PDF.js `constructPath`).
	ConstructPath        = 91,
	/// Set soft mask (`/SMask` from `ExtGState`).
	SetSoftMask          = 92,
}

/// PDF blend mode names (ISO 32000-1 §11.3.5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PdfBlendMode {
	/// Default `Normal` (or `Compatible`) compositing.
	#[default]
	Normal,
	/// `Multiply`.
	Multiply,
	/// `Screen`.
	Screen,
	/// `Overlay`.
	Overlay,
	/// `Darken`.
	Darken,
	/// `Lighten`.
	Lighten,
	/// `ColorDodge`.
	ColorDodge,
	/// `ColorBurn`.
	ColorBurn,
	/// `HardLight`.
	HardLight,
	/// `SoftLight`.
	SoftLight,
	/// `Difference`.
	Difference,
	/// `Exclusion`.
	Exclusion,
	/// `Hue`.
	Hue,
	/// `Saturation`.
	Saturation,
	/// `Color`.
	Color,
	/// `Luminosity`.
	Luminosity,
}

impl PdfBlendMode {
	/// Parses a PDF `/BM` name into a `PdfBlendMode`.
	pub fn from_name(name: &str) -> Self {
		match name {
			"Multiply" => Self::Multiply,
			"Screen" => Self::Screen,
			"Overlay" => Self::Overlay,
			"Darken" => Self::Darken,
			"Lighten" => Self::Lighten,
			"ColorDodge" => Self::ColorDodge,
			"ColorBurn" => Self::ColorBurn,
			"HardLight" => Self::HardLight,
			"SoftLight" => Self::SoftLight,
			"Difference" => Self::Difference,
			"Exclusion" => Self::Exclusion,
			"Hue" => Self::Hue,
			"Saturation" => Self::Saturation,
			"Color" => Self::Color,
			"Luminosity" => Self::Luminosity,
			_ => Self::Normal,
		}
	}
}

/// PDF text rendering mode (`Tr`, ISO 32000-1 §9.3.6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TextRenderingMode {
	/// 0: Fill text.
	#[default]
	Fill           = 0,
	/// 1: Stroke text.
	Stroke         = 1,
	/// 2: Fill, then stroke text.
	FillStroke     = 2,
	/// 3: Neither fill nor stroke text (invisible).
	Invisible      = 3,
	/// 4: Fill text and add to path for clipping.
	FillClip       = 4,
	/// 5: Stroke text and add to path for clipping.
	StrokeClip     = 5,
	/// 6: Fill, then stroke text and add to path for clipping.
	FillStrokeClip = 6,
	/// 7: Add text to path for clipping.
	Clip           = 7,
}

impl TextRenderingMode {
	/// Converts a PDF integer (`0..=7`) to a `TextRenderingMode`.
	pub const fn from_i64(v: i64) -> Self {
		match v {
			1 => Self::Stroke,
			2 => Self::FillStroke,
			3 => Self::Invisible,
			4 => Self::FillClip,
			5 => Self::StrokeClip,
			6 => Self::FillStrokeClip,
			7 => Self::Clip,
			_ => Self::Fill,
		}
	}

	/// Whether glyphs are filled.
	pub const fn fills(self) -> bool {
		matches!(self, Self::Fill | Self::FillStroke | Self::FillClip | Self::FillStrokeClip)
	}

	/// Whether glyphs are stroked.
	pub const fn strokes(self) -> bool {
		matches!(self, Self::Stroke | Self::FillStroke | Self::StrokeClip | Self::FillStrokeClip)
	}

	/// Whether glyphs contribute to the text clipping path.
	pub const fn clips(self) -> bool {
		matches!(self, Self::FillClip | Self::StrokeClip | Self::FillStrokeClip | Self::Clip)
	}
}

/// PDF color rendering intent (`ri`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RenderingIntent {
	/// `AbsoluteColorimetric`.
	AbsoluteColorimetric,
	/// `RelativeColorimetric` (default).
	#[default]
	RelativeColorimetric,
	/// `Saturation`.
	Saturation,
	/// `Perceptual`.
	Perceptual,
}

impl RenderingIntent {
	/// Parses a PDF rendering intent name.
	pub fn from_name(name: &str) -> Self {
		match name {
			"AbsoluteColorimetric" => Self::AbsoluteColorimetric,
			"Saturation" => Self::Saturation,
			"Perceptual" => Self::Perceptual,
			_ => Self::RelativeColorimetric,
		}
	}
}

/// A soft mask definition (`/SMask` in `ExtGState`).
#[derive(Clone, Debug)]
pub struct SoftMask {
	/// True for `/Luminosity`, false for `/Alpha`.
	pub luminosity: bool,
	/// Bounding box of the mask form in user space.
	pub bbox:       Rect,
	/// Optional backdrop color for luminosity masks.
	pub backdrop:   Option<Rgba>,
	/// Compiled operations drawing the mask group.
	pub ops:        Arc<OperatorList>,
}

/// A tiling pattern definition (PDF Type 1 Pattern).
#[derive(Clone, Debug)]
pub struct TilingPattern {
	/// Paint type: `true` for colored (1), `false` for uncolored (2).
	pub colored: bool,
	/// Bounding box of a single pattern cell in pattern space.
	pub bbox:    Rect,
	/// Horizontal spacing between cells in pattern space.
	pub x_step:  f32,
	/// Vertical spacing between cells in pattern space.
	pub y_step:  f32,
	/// Pattern matrix mapping pattern space to the initial page space.
	pub matrix:  Affine2,
	/// Compiled operations drawing one tile cell.
	pub ops:     Arc<OperatorList>,
	/// Replacement color for uncolored (`PaintType` 2) tiling patterns.
	pub color:   Option<Rgba>,
}

/// A resolved paint value (solid color, tiling pattern, or shading).
#[derive(Clone, Debug)]
pub enum PdfPaint {
	/// Solid sRGB color (alpha comes from graphics state `ca`/`CA`).
	Solid(Rgba),
	/// Type 1 tiling pattern.
	Tiling(Arc<TilingPattern>),
	/// Type 2 shading pattern.
	Shading(Arc<crate::shading::Shading>),
}

/// A decoded raster image ready for GPU emission.
#[derive(Clone, Debug)]
pub struct PdfImage {
	/// Pixel width.
	pub width:       u32,
	/// Pixel height.
	pub height:      u32,
	/// Premultiplied RGBA8 pixels (length `width * height * 4`), or `A8` alpha
	/// bytes when `is_mask` is true.
	pub pixels:      Arc<[u8]>,
	/// Whether this is a 1-channel aiden mask (`/ImageMask true`) tinted by
	/// the current fill paint.
	pub is_mask:     bool,
	/// Whether smooth interpolation (`/Interpolate true`) was requested.
	pub interpolate: bool,
}

/// A single positioned glyph emitted by a text showing operator
/// (`Tj`/`TJ`/`'`/`"`).
#[derive(Clone, Debug)]
pub struct PositionedGlyph {
	/// Character code from the content stream.
	pub code:      u32,
	/// Decoded Unicode string (may be multi-char for ligatures, empty if
	/// unmapped).
	pub unicode:   String,
	/// Resolved glyph ID in the embedded font (or 0 if using fallback / Type 3).
	pub glyph_id:  u16,
	/// Horizontal advance in text-space units (already scaled by font size &
	/// `Tz`, before `Tm`).
	pub advance:   f32,
	/// Text-rendering matrix transforming 1/1000-em glyph coordinates to current
	/// user space.
	pub transform: Affine2,
	/// Pre-extracted vector outline in glyph space (if available from the
	/// embedded font or Type 3).
	pub outline:   Option<Path>,
	/// Optional Type 3 character procedure operations (in glyph space).
	pub type3_ops: Option<Arc<OperatorList>>,
	/// Font family hint for fallback rendering when `outline` and `type3_ops`
	/// are `None`.
	pub fallback:  FallbackFont,
	/// Glyph font size in user space (approximate, for fallback shaping/sizing).
	pub font_size: f32,
}

/// Fallback font classification when an embedded outline is unavailable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FallbackFont {
	/// Generic family classification.
	pub family: FallbackFamily,
	/// Bold weight.
	pub bold:   bool,
	/// Italic/oblique slant.
	pub italic: bool,
}

/// Generic PDF Standard-14 fallback family.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FallbackFamily {
	/// Sans-serif (Helvetica / Arial).
	#[default]
	Sans,
	/// Serif (Times).
	Serif,
	/// Monospace (Courier).
	Mono,
	/// Symbol.
	Symbol,
	/// `ZapfDingbats`.
	Dingbats,
}

/// A resolved drawing operation inside a compiled [`OperatorList`].
#[derive(Clone, Debug)]
pub enum Op {
	/// Save graphics state (`q`).
	Save,
	/// Restore graphics state (`Q`).
	Restore,
	/// Concatenate matrix onto CTM (`cm`).
	Transform(Affine2),
	/// Set stroke line width (`w`).
	SetLineWidth(f32),
	/// Set stroke line cap (`J`).
	SetLineCap(LineCap),
	/// Set stroke line join (`j`).
	SetLineJoin(LineJoin),
	/// Set stroke miter limit (`M`).
	SetMiterLimit(f32),
	/// Set stroke dash pattern (`d`).
	SetDash {
		/// Dash lengths array (empty = solid).
		array: Arc<[f32]>,
		/// Dash phase offset.
		phase: f32,
	},
	/// Set fill opacity (`ca`).
	SetFillAlpha(f32),
	/// Set stroke opacity (`CA`).
	SetStrokeAlpha(f32),
	/// Set blend mode (`/BM`).
	SetBlendMode(PdfBlendMode),
	/// Set or clear soft mask (`/SMask`).
	SetSoftMask(Option<Arc<SoftMask>>),
	/// Set fill paint.
	SetFillPaint(PdfPaint),
	/// Set stroke paint.
	SetStrokePaint(PdfPaint),
	/// Fill and/or stroke a constructed path.
	DrawPath {
		/// Path geometry in current user space.
		path:   Path,
		/// Fill rule if the path is filled.
		fill:   Option<FillRule>,
		/// Whether the path is stroked.
		stroke: bool,
	},
	/// Intersect the current clipping region with a path (`W` / `W*`).
	ClipPath {
		/// Clip path geometry in current user space.
		path: Path,
		/// Winding rule.
		rule: FillRule,
	},
	/// Paint a shading pattern (`sh`).
	Shading(Arc<crate::shading::Shading>),
	/// Paint a raster image or image mask in the unit square `[0,0]..[1,1]` of
	/// current user space.
	Image(Arc<PdfImage>),
	/// Begin an isolated or non-isolated transparency / Form `XObject` group.
	BeginGroup {
		/// Optional clipping bounding box in the group's local space.
		bbox:     Option<Rect>,
		/// Matrix mapping group space into parent user space.
		matrix:   Affine2,
		/// Whether the group is isolated (`/I true`).
		isolated: bool,
		/// Whether the group is a knockout group (`/K true`).
		knockout: bool,
	},
	/// End the current transparency / Form `XObject` group.
	EndGroup,
	/// Draw a run of positioned glyphs.
	ShowGlyphs {
		/// Positioned glyphs to draw.
		glyphs: Arc<[PositionedGlyph]>,
		/// Text rendering mode (`Tr`).
		mode:   TextRenderingMode,
	},
	/// Begin marked content (`BMC` / `BDC`).
	BeginMarkedContent(Arc<str>),
	/// End marked content (`EMC`).
	EndMarkedContent,
}

impl Op {
	/// Returns the corresponding PDF.js-style [`Ops`] opcode for this operation.
	pub fn opcode(&self) -> Ops {
		match self {
			Self::Save => Ops::Save,
			Self::Restore => Ops::Restore,
			Self::Transform(_) => Ops::Transform,
			Self::SetLineWidth(_) => Ops::SetLineWidth,
			Self::SetLineCap(_) => Ops::SetLineCap,
			Self::SetLineJoin(_) => Ops::SetLineJoin,
			Self::SetMiterLimit(_) => Ops::SetMiterLimit,
			Self::SetDash { .. } => Ops::SetDash,
			Self::SetFillAlpha(_) | Self::SetStrokeAlpha(_) | Self::SetBlendMode(_) => Ops::SetGState,
			Self::SetSoftMask(_) => Ops::SetSoftMask,
			Self::SetFillPaint(_) => Ops::SetFillColor,
			Self::SetStrokePaint(_) => Ops::SetStrokeColor,
			Self::DrawPath { fill: Some(FillRule::NonZero), stroke: false, .. } => Ops::Fill,
			Self::DrawPath { fill: Some(FillRule::EvenOdd), stroke: false, .. } => Ops::EoFill,
			Self::DrawPath { fill: None, stroke: true, .. } => Ops::Stroke,
			Self::DrawPath { fill: Some(FillRule::NonZero), stroke: true, .. } => Ops::FillStroke,
			Self::DrawPath { fill: Some(FillRule::EvenOdd), stroke: true, .. } => Ops::EoFillStroke,
			Self::DrawPath { fill: None, stroke: false, .. } => Ops::EndPath,
			Self::ClipPath { rule: FillRule::NonZero, .. } => Ops::Clip,
			Self::ClipPath { rule: FillRule::EvenOdd, .. } => Ops::EoClip,
			Self::Shading(_) => Ops::ShadingFill,
			Self::Image(img) if img.is_mask => Ops::PaintImageMaskXObject,
			Self::Image(_) => Ops::PaintImageXObject,
			Self::BeginGroup { .. } => Ops::BeginGroup,
			Self::EndGroup => Ops::EndGroup,
			Self::ShowGlyphs { .. } => Ops::ShowText,
			Self::BeginMarkedContent(_) => Ops::BeginMarkedContent,
			Self::EndMarkedContent => Ops::EndMarkedContent,
		}
	}
}

/// A compiled list of PDF graphics operations for a page, Form `XObject`, or
/// annotation appearance.
///
/// Mirrors PDF.js's `OperatorList` (`fnArray` + `argsArray`) in strongly typed
/// Rust.
#[derive(Clone, Debug, Default)]
pub struct OperatorList {
	/// Sequence of resolved operations in paint order.
	pub ops: Vec<Op>,
}

impl OperatorList {
	/// Creates an empty operator list.
	pub const fn new() -> Self {
		Self { ops: Vec::new() }
	}

	/// Appends an operation.
	pub fn push(&mut self, op: Op) {
		self.ops.push(op);
	}

	/// Number of operations.
	pub const fn len(&self) -> usize {
		self.ops.len()
	}

	/// Whether there are no operations.
	pub const fn is_empty(&self) -> bool {
		self.ops.is_empty()
	}

	/// Returns an iterator over the PDF.js-style [`Ops`] opcodes.
	pub fn opcodes(&self) -> impl Iterator<Item = Ops> + '_ {
		self.ops.iter().map(Op::opcode)
	}
}
