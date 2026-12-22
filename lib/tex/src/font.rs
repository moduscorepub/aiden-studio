//! The bundled Latin Modern Math font: character mapping, advances, glyph
//! outlines with exact ink bounds (decoded once per glyph and cached), the
//! `MATH` table ([`math_table`]) and the `ssty` script-size alternates.
//!
//! Lengths leave this module in em of the font size (font units divided by
//! units-per-em); outlines stay in font units (`y` up) for the painter.

mod math_table;

use std::sync::{Arc, LazyLock};

use parking_lot::RwLock;
use skrifa::{
	FontRef, GlyphId, MetadataProvider, OutlineGlyphCollection, Tag,
	charmap::Charmap,
	instance::{LocationRef, Size},
	metrics::GlyphMetrics,
	outline::{DrawSettings, pen::PathElement},
	raw::{
		TableProvider,
		tables::gsub::{AlternateSubstFormat1, SubstitutionSubtables},
	},
};
use aiden_hash::HashMap;
use aiden_math::Vec2;

use self::math_table::MathTable;
pub use self::math_table::{Assembly, Constants, Construction, Part};

static DATA: &[u8] = include_bytes!("../fonts/latinmodern-math.otf");

static FONT: LazyLock<Font> = LazyLock::new(Font::load);

/// The bundled font, loaded on first use.
pub fn font() -> &'static Font {
	&FONT
}

/// Ink bounds in em, `y` up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
	/// Left edge.
	pub x_min: f32,
	/// Bottom edge.
	pub y_min: f32,
	/// Right edge.
	pub x_max: f32,
	/// Top edge.
	pub y_max: f32,
}

/// A decoded glyph outline in font units (`y` up) with its ink bounds in em.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
	/// Path elements.
	pub path:   Vec<PathElement>,
	/// Exact ink bounds (curve extrema included), em.
	pub bounds: Bounds,
}

/// Unstyled characters outside the math face use the platform's drawable
/// text cascade. Keep glyph ids local to their face; MATH metrics apply
/// only to the bundled font.
pub fn fallback(ch: char) -> Option<(Outline, f32, f32)> {
	use aiden_text::{FontSystem, TextStyle};
	thread_local! {
		static TEXT: std::cell::RefCell<(FontSystem, TextStyle)> = Default::default();
	}
	TEXT.with_borrow_mut(|(fonts, style)| {
		let (id, face) = fonts.drawable_face_for_char(style, ch)?;
		let index = face.index;
		let unit = 1.0 / face.upem;
		let data = fonts.outline_data(id)?;
		let font = FontRef::from_index(&data, index).ok()?;
		let glyph = font.charmap().map(ch)?;
		let advance = font
			.glyph_metrics(Size::unscaled(), LocationRef::default())
			.advance_width(glyph)?;
		let mut path = Vec::new();
		let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
		font
			.outline_glyphs()
			.get(glyph)?
			.draw(settings, &mut path)
			.ok()?;
		let bounds = ink_bounds(&path, unit);
		Some((Outline { path, bounds }, unit, advance * unit))
	})
}

/// The optical-size step a glyph is drawn at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptLevel {
	/// Text and display sizes: the base glyph.
	Base,
	/// Script size: the first `ssty` alternate.
	Script,
	/// Script-script size: the second `ssty` alternate.
	ScriptScript,
}

/// The loaded math font.
pub struct Font {
	charmap:          Charmap<'static>,
	glyphs:           OutlineGlyphCollection<'static>,
	metrics:          GlyphMetrics<'static>,
	/// Font units to em.
	unit:             f32,
	math:             MathTable,
	ssty:             Vec<AlternateSubstFormat1<'static>>,
	outlines:         RwLock<HashMap<u16, Arc<Outline>>>,
	/// Outer contours wind counterclockwise in font space (y up).
	counterclockwise: bool,
}

impl Font {
	fn load() -> Self {
		let _load = tracing::debug_span!("font_load").entered();
		let font = FontRef::new(DATA).expect("the bundled math font is a valid OpenType font");
		let unit = 1.0 / f32::from(font.head().map_or(1000, |head| head.units_per_em()));
		let math = MathTable::new(
			font
				.table_data(Tag::new(b"MATH"))
				.map(|data| data.as_bytes()),
			unit,
		);
		let mut loaded = Self {
			charmap: font.charmap(),
			glyphs: font.outline_glyphs(),
			metrics: font.glyph_metrics(Size::unscaled(), LocationRef::default()),
			unit,
			math,
			ssty: script_alternates(&font),
			outlines: RwLock::default(),
			counterclockwise: true,
		};
		// The minus sign is a single outer contour: its orientation is the
		// font's.
		if let Some(minus) = loaded.glyph('−') {
			loaded.counterclockwise = signed_area(&loaded.outline(minus).path) >= 0.0;
		}
		loaded
	}

	/// Whether outer contours wind counterclockwise in font space (y up);
	/// rules painted into the same path must wind the same way to unite
	/// with overlapping glyphs under the nonzero rule.
	pub const fn counterclockwise(&self) -> bool {
		self.counterclockwise
	}

	/// Layout constants of the `MATH` table.
	pub const fn constants(&self) -> &Constants {
		&self.math.constants
	}

	/// Minimum connector overlap of glyph assemblies, em.
	pub const fn min_overlap(&self) -> f32 {
		self.math.min_overlap
	}

	/// The glyph for `ch`, if the font has one.
	pub fn glyph(&self, ch: char) -> Option<u16> {
		let glyph = self.charmap.map(ch)?.to_u32();
		u16::try_from(glyph).ok().filter(|&glyph| glyph != 0)
	}

	/// `glyph` at an optical size: its `ssty` alternate for script sizes.
	pub fn at_level(&self, glyph: u16, level: ScriptLevel) -> u16 {
		let index = match level {
			ScriptLevel::Base => return glyph,
			ScriptLevel::Script => 0,
			ScriptLevel::ScriptScript => 1,
		};
		for subtable in &self.ssty {
			let Some(set) = subtable
				.coverage()
				.ok()
				.and_then(|coverage| coverage.get(GlyphId::from(glyph)))
			else {
				continue;
			};
			let Ok(set) = subtable.alternate_sets().get(usize::from(set)) else {
				continue;
			};
			let alternates = set.alternate_glyph_ids();
			if let Some(alternate) = alternates.get(index).or_else(|| alternates.last()) {
				return alternate.get().to_u16();
			}
		}
		glyph
	}

	/// Advance width of `glyph`, em.
	pub fn advance(&self, glyph: u16) -> f32 {
		self
			.metrics
			.advance_width(GlyphId::from(glyph))
			.unwrap_or(0.0)
			* self.unit
	}

	/// Ink bounds of `glyph`, em.
	pub fn bounds(&self, glyph: u16) -> Bounds {
		self.outline(glyph).bounds
	}

	/// The decoded outline of `glyph`, cached after the first call.
	pub fn outline(&self, glyph: u16) -> Arc<Outline> {
		if let Some(outline) = self.outlines.read().get(&glyph) {
			return outline.clone();
		}
		let mut path = Vec::new();
		if let Some(outline) = self.glyphs.get(GlyphId::from(glyph)) {
			let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
			if outline.draw(settings, &mut path).is_err() {
				path.clear();
			}
		}
		let bounds = ink_bounds(&path, self.unit);
		let outline = Arc::new(Outline { path, bounds });
		self
			.outlines
			.write()
			.entry(glyph)
			.or_insert(outline)
			.clone()
	}

	/// Em per font unit.
	pub const fn unit(&self) -> f32 {
		self.unit
	}

	/// Italic correction of `glyph`, em.
	pub fn italic(&self, glyph: u16) -> f32 {
		self.math.italic(glyph)
	}

	/// Top accent attachment of `glyph`, em.
	pub fn top_accent(&self, glyph: u16) -> Option<f32> {
		self.math.top_accent(glyph)
	}

	/// Whether `glyph` is an extended shape.
	pub fn is_extended(&self, glyph: u16) -> bool {
		self.math.is_extended(glyph)
	}

	/// How `glyph` grows vertically.
	pub fn vertical(&self, glyph: u16) -> Option<Construction> {
		self.math.vertical(glyph)
	}

	/// How `glyph` grows horizontally.
	pub fn horizontal(&self, glyph: u16) -> Option<Construction> {
		self.math.horizontal(glyph)
	}
}

/// The alternate-substitution subtables of the `ssty` feature.
fn script_alternates(font: &FontRef<'static>) -> Vec<AlternateSubstFormat1<'static>> {
	let Ok(gsub) = font.gsub() else {
		return Vec::new();
	};
	let (Ok(features), Ok(lookups)) = (gsub.feature_list(), gsub.lookup_list()) else {
		return Vec::new();
	};
	let mut subtables = Vec::new();
	for record in features.feature_records() {
		if record.feature_tag() != Tag::new(b"ssty") {
			continue;
		}
		let Ok(feature) = record.feature(features.offset_data()) else {
			continue;
		};
		for index in feature.lookup_list_indices() {
			let Ok(lookup) = lookups.lookups().get(usize::from(index.get())) else {
				continue;
			};
			if let Ok(SubstitutionSubtables::Alternate(tables)) = lookup.subtables() {
				subtables.extend(tables.iter().filter_map(Result::ok));
			}
		}
	}
	subtables
}

/// Shoelace area of a path's points (control points included), positive for
/// counterclockwise contours in a y-up space.
fn signed_area(path: &[PathElement]) -> f32 {
	let mut area = 0.0;
	let (mut start, mut last) = (Vec2::ZERO, Vec2::ZERO);
	let mut edge = |from: Vec2, to: Vec2| area += from.x * to.y - to.x * from.y;
	for element in path {
		let points: &[Vec2] = &match *element {
			PathElement::MoveTo { x, y } => {
				edge(last, start);
				start = Vec2::new(x, y);
				last = start;
				continue;
			},
			PathElement::LineTo { x, y } => [Vec2::new(x, y); 3],
			PathElement::QuadTo { cx0, cy0, x, y } => {
				[Vec2::new(cx0, cy0), Vec2::new(x, y), Vec2::new(x, y)]
			},
			PathElement::CurveTo { cx0, cy0, cx1, cy1, x, y } => {
				[Vec2::new(cx0, cy0), Vec2::new(cx1, cy1), Vec2::new(x, y)]
			},
			PathElement::Close => [start; 3],
		};
		for &point in points {
			edge(last, point);
			last = point;
		}
	}
	edge(last, start);
	area / 2.0
}

/// Exact ink bounds of a path in font units, returned in em: on-curve points
/// plus the extrema of every curve.
pub(crate) fn ink_bounds(path: &[PathElement], unit: f32) -> Bounds {
	let mut bounds: Option<Bounds> = None;
	let mut add = |x: f32, y: f32| {
		let b = bounds.get_or_insert(Bounds { x_min: x, y_min: y, x_max: x, y_max: y });
		b.x_min = b.x_min.min(x);
		b.y_min = b.y_min.min(y);
		b.x_max = b.x_max.max(x);
		b.y_max = b.y_max.max(y);
	};
	let (mut cx, mut cy) = (0.0, 0.0);
	for element in path {
		match *element {
			PathElement::MoveTo { x, y } | PathElement::LineTo { x, y } => {
				add(x, y);
				(cx, cy) = (x, y);
			},
			PathElement::QuadTo { cx0, cy0, x, y } => {
				for t in [quad_extremum(cx, cx0, x), quad_extremum(cy, cy0, y)]
					.into_iter()
					.flatten()
				{
					let (px, py) = (quad(cx, cx0, x, t), quad(cy, cy0, y, t));
					add(px, py);
				}
				add(x, y);
				(cx, cy) = (x, y);
			},
			PathElement::CurveTo { cx0, cy0, cx1, cy1, x, y } => {
				let ts = cubic_extrema(cx, cx0, cx1, x)
					.into_iter()
					.chain(cubic_extrema(cy, cy0, cy1, y));
				for t in ts.flatten() {
					add(cubic(cx, cx0, cx1, x, t), cubic(cy, cy0, cy1, y, t));
				}
				add(x, y);
				(cx, cy) = (x, y);
			},
			PathElement::Close => {},
		}
	}
	let b = bounds.unwrap_or_default();
	Bounds {
		x_min: b.x_min * unit,
		y_min: b.y_min * unit,
		x_max: b.x_max * unit,
		y_max: b.y_max * unit,
	}
}

fn quad(p0: f32, p1: f32, p2: f32, t: f32) -> f32 {
	let u = 1.0 - t;
	u * u * p0 + 2.0 * u * t * p1 + t * t * p2
}

fn quad_extremum(p0: f32, p1: f32, p2: f32) -> Option<f32> {
	let denominator = p0 - 2.0 * p1 + p2;
	if denominator.abs() < f32::EPSILON {
		return None;
	}
	let t = (p0 - p1) / denominator;
	(t > 0.0 && t < 1.0).then_some(t)
}

fn cubic(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
	let u = 1.0 - t;
	u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

/// Parameters in (0, 1) where a cubic's derivative vanishes.
fn cubic_extrema(p0: f32, p1: f32, p2: f32, p3: f32) -> [Option<f32>; 2] {
	let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
	let b = 2.0 * (p0 - 2.0 * p1 + p2);
	let c = p1 - p0;
	let inside = |t: f32| (t > 0.0 && t < 1.0).then_some(t);
	if a.abs() < 1e-6 {
		if b.abs() < 1e-6 {
			return [None, None];
		}
		return [inside(-c / b), None];
	}
	let discriminant = b * b - 4.0 * a * c;
	if discriminant < 0.0 {
		return [None, None];
	}
	let root = discriminant.sqrt();
	[inside((-b + root) / (2.0 * a)), inside((-b - root) / (2.0 * a))]
}
