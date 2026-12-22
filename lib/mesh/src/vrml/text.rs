//! VRML97 `Text` (§6.47) with its `FontStyle` (§6.20): flat glyphs in the
//! Z = 0 plane, filled from the outlines of the faces the host's
//! [`FontSource`] answers with (read with skrifa).
//!
//! Layout follows §6.20.3 without shaping (no kerning or ligatures):
//! characters advance by their natural advance width (horizontal) or height
//! (vertical: the face's `vmtx`, else one em), lines by `size × spacing`.
//! One em is `size` long. `length` stretches or compresses a string along
//! its major axis by scaling it; `maxExtent` then compresses every string by
//! the one factor that brings the longest down to it.
//!
//! The boxes Tables 6.2 to 6.5 justify are the following. Along the major
//! axis a line spans its advances. Across it, a horizontal line spans from
//! its baseline to `size` above (Figure 6.7: size measured up from the
//! baseline, so a line's bottom edge is its baseline, as the "FIRST" and
//! "BEGIN" markers of Table 6.6 coincide for bottom-to-top text); a
//! vertical line is a column `size` wide centred on its axis, the glyphs
//! centred on it too.
//!
//! Outlines are flattened to within 1/1000 em and filled by the nonzero
//! rule with a trapezoid sweep ([`fill`]): holes stay open whichever way a
//! format winds them, and overlapping or self-intersecting contours, which
//! variable fonts keep (Geist's `<`), fill exactly once. Ear-clipping each
//! contour ([`crate::polygon`]) cannot: it needs simple polygons.
//!
//! Texture coordinates (§6.47.3): the origin is the first string's pen start
//! after justification, one unit is `size`, s to the right and t up. Text is
//! two-sided (`solid` FALSE); it never collides, which the caller enforces.

use skrifa::{
	FontRef, GlyphId, MetadataProvider, OutlineGlyphCollection, Tag,
	charmap::Charmap,
	instance::{Location, Size},
	metrics::GlyphMetrics,
	outline::{DrawSettings, OutlinePen},
	raw::{TableProvider, tables::vmtx::Vmtx},
};
use aiden_hash::HashMap;
use aiden_math::{DVec2, Vec2, Vec3};

use super::{
	geometry::{Built, Geometry, Polys},
	syntax::Fields,
};
use crate::{Face, FontFamily, FontQuery, FontSource};

/// Most points one glyph's fill keeps (it has at most twice as many
/// triangles): a glyph flattened finer than this is flattened coarser until
/// it fits.
const MAX_GLYPH_POINTS: usize = 1024;
/// Curve flattening tolerance, em.
const TOLERANCE: f32 = 1.0 / 1000.0;
/// Most segments one curve flattens into.
const MAX_CURVE_SEGMENTS: usize = 64;
/// Horizontal shear of a synthetic italic ([`Face::oblique`]): x moves by
/// this times y.
const OBLIQUE: f32 = 0.25;

/// At most how many vertices and indices `Text` node `node` emits.
pub fn estimate<'a>(node: impl Fields<'a>) -> (usize, usize) {
	let chars: usize = node.strs(b"string").iter().map(|s| s.chars().count()).sum();
	let points = chars.saturating_mul(MAX_GLYPH_POINTS);
	(points, points.saturating_mul(6))
}

/// Builds `Text` node `node` with the faces `fonts` answers with
/// (`textured`: compute texture coordinates).
pub fn build<'a>(node: impl Fields<'a>, textured: bool, fonts: Option<&dyn FontSource>) -> Built {
	let strings = node.strs(b"string");
	let Some(style) = Style::of(node.child(b"fontStyle").filter(|s| s.is(b"FontStyle"))) else {
		return Built { geometry: None, skipped: 1, fonts_missing: false };
	};
	let drawable = |c: char| !c.is_control();
	if !strings.iter().flat_map(|s| s.chars()).any(drawable) {
		return Built::default();
	}
	let Some(fonts) = fonts else {
		return Built { geometry: None, skipped: 1, fonts_missing: true };
	};
	let query = style.query();

	// Each character's face, the faces deduplicated.
	let mut faces: Vec<Face> = Vec::new();
	let mut face_of: HashMap<char, Option<usize>> = HashMap::default();
	for c in strings
		.iter()
		.flat_map(|s| s.chars())
		.filter(|&c| drawable(c))
	{
		face_of.entry(c).or_insert_with(|| {
			let face = fonts.face(&query, c)?;
			let at = faces.iter().position(|f| same_face(f, &face));
			Some(at.unwrap_or_else(|| {
				faces.push(face);
				faces.len() - 1
			}))
		});
	}
	let refs: Vec<Option<FontRef<'_>>> = faces
		.iter()
		.map(|f| FontRef::from_index((*f.data).as_ref(), f.index).ok())
		.collect();
	let locations: Vec<Location> = refs
		.iter()
		.zip(&faces)
		.map(|(font, face)| {
			font.as_ref().map_or_default(|font| {
				font.axes().location(
					face
						.variations
						.iter()
						.map(|&(tag, value)| (Tag::new(&tag), value)),
				)
			})
		})
		.collect();
	let loaded: Vec<Option<Loaded<'_>>> = refs
		.iter()
		.zip(&locations)
		.zip(&faces)
		.map(|((font, location), face)| font.as_ref().map(|font| Loaded::new(font, location, face)))
		.collect();
	if loaded.iter().all(Option::is_none) {
		return Built { geometry: None, skipped: 1, fonts_missing: true };
	}

	// Lines of glyphs at their natural advances.
	let mut skipped = 0;
	let mut lines: Vec<Vec<Placed>> = Vec::with_capacity(strings.len());
	for string in strings {
		let mut line = Vec::new();
		for c in string.chars().filter(|&c| drawable(c)) {
			let found = face_of[&c].and_then(|f| {
				let font = loaded[f].as_ref()?;
				let glyph = font.charmap.map(c).filter(|g| g.to_u32() != 0)?;
				Some((f, font, glyph))
			});
			let Some((face, font, glyph)) = found else {
				skipped += 1;
				continue;
			};
			let advance = if style.horizontal {
				font.metrics.advance_width(glyph).unwrap_or(0.0)
			} else {
				font.vertical_advance(glyph)
			} / font.upem;
			line.push(Placed { face, glyph, advance: advance * style.size });
		}
		lines.push(line);
	}
	if lines.iter().all(Vec::is_empty) {
		return Built { geometry: None, skipped: skipped.max(1), fonts_missing: true };
	}
	let natural: Vec<f32> = lines
		.iter()
		.map(|l| l.iter().map(|g| g.advance).sum())
		.collect();
	let wanted = node.nums(b"length").0;
	let max_extent = node.float(b"maxExtent", 0.0);
	let starts = layout(&style, &natural, wanted, max_extent);

	// Glyph outlines, filled once per glyph.
	let mut filled: HashMap<(usize, GlyphId), Option<Fill>> = HashMap::default();
	let mut polys = Polys {
		uvs: textured.then(Vec::new),
		normals: Some(Vec::new()),
		ccw: true,
		convex: true,
		solid: false,
		..Polys::default()
	};
	let texture_origin = starts.first().map_or(Vec2::ZERO, |s| s.start);
	for (line, start) in lines.iter().zip(&starts) {
		let mut pen = 0.0;
		for placed in line {
			let Some(font) = loaded[placed.face].as_ref() else {
				continue;
			};
			let fill = filled
				.entry((placed.face, placed.glyph))
				.or_insert_with(|| font.fill(placed.glyph));
			let Some(fill) = fill else {
				skipped += 1;
				pen += placed.advance;
				continue;
			};
			let em = style.size / font.upem;
			let k = start.stretch;
			// Where the glyph's origin goes, and how font units scale to
			// local ones along x and y (the major axis stretched).
			let (origin, scale) = if style.horizontal {
				let x = if style.left_to_right {
					start.start.x + k * pen
				} else {
					start.start.x - k * (pen + placed.advance)
				};
				(Vec2::new(x, start.start.y), Vec2::new(k * em, em))
			} else {
				// Centred on the column; the cell's height shared between
				// ascent and descent.
				let width = font.metrics.advance_width(placed.glyph).unwrap_or(0.0) * em;
				let (above, below) = (font.ascent, font.descent);
				let share = |part: f32| {
					if above + below > 0.0 {
						part / (above + below)
					} else {
						0.5
					}
				};
				let baseline = if style.top_to_bottom {
					start.start.y - k * (pen + placed.advance * share(above))
				} else {
					start.start.y + k * (pen + placed.advance * share(below))
				};
				(Vec2::new(start.start.x - width * 0.5, baseline), Vec2::new(em, k * em))
			};
			let base = polys.points.len() as u32;
			polys.points.extend(
				fill
					.points
					.iter()
					.map(|&p| (origin + scale * p).extend(0.0)),
			);
			for &corner in &fill.triangles {
				polys.corners.push(base + corner);
				if let Some(uvs) = &mut polys.uvs {
					let p = polys.points[(base + corner) as usize].truncate();
					uvs.push((p - texture_origin) / style.size);
				}
			}
			polys
				.sizes
				.extend(std::iter::repeat_n(3, fill.triangles.len() / 3));
			pen += placed.advance;
		}
	}
	if let Some(normals) = &mut polys.normals {
		normals.resize(polys.corners.len(), Vec3::Z);
	}
	Built { geometry: Some(Geometry::Polys(polys)), skipped, fonts_missing: false }
}

/// Whether two answers of the font source are the same face instance.
fn same_face(a: &Face, b: &Face) -> bool {
	std::ptr::addr_eq(std::sync::Arc::as_ptr(&a.data), std::sync::Arc::as_ptr(&b.data))
		&& a.index == b.index
		&& a.variations == b.variations
		&& a.oblique == b.oblique
}

/// Alignment along one axis (§6.20.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Justify {
	/// `FIRST`: as `BEGIN`, except across horizontal text: the first
	/// baseline at the origin.
	First,
	/// `BEGIN`.
	Begin,
	/// `MIDDLE`.
	Middle,
	/// `END`.
	End,
}

impl Justify {
	/// The enumerant `name`; None for anything else.
	fn of(name: &str) -> Option<Self> {
		match name {
			"FIRST" => Some(Self::First),
			"BEGIN" => Some(Self::Begin),
			"MIDDLE" => Some(Self::Middle),
			"END" => Some(Self::End),
			_ => None,
		}
	}
}

/// A `FontStyle`'s fields (§6.20).
#[derive(Clone, Debug, PartialEq)]
struct Style {
	/// Families in preference order, ending with a generic one.
	families:      Vec<FontFamily>,
	/// `BOLD` or `BOLDITALIC`.
	bold:          bool,
	/// `ITALIC` or `BOLDITALIC`.
	italic:        bool,
	/// `language`.
	language:      String,
	/// One em, local units.
	size:          f32,
	/// Line advance in `size`s.
	spacing:       f32,
	/// Characters advance along X (else along Y).
	horizontal:    bool,
	/// `leftToRight`.
	left_to_right: bool,
	/// `topToBottom`.
	top_to_bottom: bool,
	/// Alignment along the major axis.
	major:         Justify,
	/// Alignment along the minor axis.
	minor:         Justify,
}

impl Style {
	/// The style of `FontStyle` node `node` (its defaults without one);
	/// None when `size` is outside (0, ∞) or `spacing` outside [0, ∞).
	fn of<'a>(node: Option<impl Fields<'a>>) -> Option<Self> {
		let flag = |name: &[u8]| node.is_none_or(|n| n.flag(name, true));
		let strs = |name: &[u8]| node.map_or_default(|n| n.strs(name));
		let size = node.map_or(1.0, |n| n.float(b"size", 1.0));
		let spacing = node.map_or(1.0, |n| n.float(b"spacing", 1.0));
		if !(size > 0.0 && size.is_finite() && spacing >= 0.0 && spacing.is_finite()) {
			return None;
		}
		let mut families: Vec<FontFamily> = strs(b"family")
			.iter()
			.filter(|f| !f.is_empty())
			.map(|f| match f.as_str() {
				"SERIF" => FontFamily::Serif,
				"SANS" => FontFamily::Sans,
				"TYPEWRITER" => FontFamily::Typewriter,
				named => FontFamily::Named(named.to_owned()),
			})
			.collect();
		if !families.iter().any(|f| !matches!(f, FontFamily::Named(_))) {
			families.push(FontFamily::Serif);
		}
		let style = strs(b"style").first().map_or("PLAIN", String::as_str);
		let justify = strs(b"justify");
		let pick = |at: usize, default: Justify| {
			justify
				.get(at)
				.and_then(|j| Justify::of(j))
				.unwrap_or(default)
		};
		Some(Self {
			families,
			bold: matches!(style, "BOLD" | "BOLDITALIC"),
			italic: matches!(style, "ITALIC" | "BOLDITALIC"),
			language: node
				.and_then(|n| n.strs(b"language").first().cloned())
				.unwrap_or_default(),
			size,
			spacing,
			horizontal: flag(b"horizontal"),
			left_to_right: flag(b"leftToRight"),
			top_to_bottom: flag(b"topToBottom"),
			major: pick(0, Justify::Begin),
			minor: pick(1, Justify::First),
		})
	}

	/// What to ask the font source for.
	fn query(&self) -> FontQuery<'_> {
		FontQuery {
			families: &self.families,
			bold:     self.bold,
			italic:   self.italic,
			language: &self.language,
		}
	}
}

/// Where a line goes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
	/// Its pen start after justification: the first glyph's origin
	/// (horizontal; its right end for right-to-left text) or the top (bottom
	/// for bottom-to-top text) of its column's axis (vertical).
	start:   Vec2,
	/// How much its advances stretch along the major axis (`length`,
	/// `maxExtent`).
	stretch: f32,
}

/// Places lines of `natural` major-axis lengths per `style` (Tables 6.2 to
/// 6.5), stretched to the `wanted` lengths (missing or not positive: as
/// they are) and compressed so none exceeds `max_extent` (when positive).
fn layout(style: &Style, natural: &[f32], wanted: &[f64], max_extent: f32) -> Vec<Line> {
	let mut stretch: Vec<f32> = natural
		.iter()
		.enumerate()
		.map(|(i, &n)| match wanted.get(i) {
			Some(&w) if w > 0.0 && n > 0.0 => w as f32 / n,
			_ => 1.0,
		})
		.collect();
	let longest = natural
		.iter()
		.zip(&stretch)
		.map(|(n, k)| n * k)
		.fold(0.0f32, f32::max);
	if max_extent > 0.0 && longest > max_extent {
		let squeeze = max_extent / longest;
		for k in &mut stretch {
			*k *= squeeze;
		}
	}
	let (size, step) = (style.size, style.size * style.spacing);
	let span = step * natural.len().saturating_sub(1) as f32;
	// Where along the major axis a line of length `l` starts: lines advance
	// along `dir` (+1 or −1) from their start.
	let major = |l: f32, dir: f32| match style.major {
		Justify::First | Justify::Begin => 0.0,
		Justify::Middle => -dir * l * 0.5,
		Justify::End => -dir * l,
	};
	let (major_dir, minor_dir) = if style.horizontal {
		(if style.left_to_right { 1.0 } else { -1.0 }, if style.top_to_bottom { -1.0 } else { 1.0 })
	} else {
		(if style.top_to_bottom { -1.0 } else { 1.0 }, if style.left_to_right { 1.0 } else { -1.0 })
	};
	// The first line's position across: lines advance along `minor_dir`.
	let first = if style.horizontal {
		// A line spans [baseline, baseline + size].
		match (style.minor, style.top_to_bottom) {
			(Justify::First, _) | (Justify::Begin, false) => 0.0,
			(Justify::Begin, true) => -size,
			(Justify::Middle, true) => (span - size) * 0.5,
			(Justify::Middle, false) => -(span + size) * 0.5,
			(Justify::End, true) => span,
			(Justify::End, false) => -(span + size),
		}
	} else {
		// A column spans its axis ± size / 2.
		match style.minor {
			Justify::First | Justify::Begin => minor_dir * size * 0.5,
			Justify::Middle => -minor_dir * span * 0.5,
			Justify::End => -minor_dir * (span + size * 0.5),
		}
	};
	natural
		.iter()
		.zip(&stretch)
		.enumerate()
		.map(|(i, (&n, &k))| {
			let along = major(n * k, major_dir);
			let across = first + minor_dir * step * i as f32;
			let start = if style.horizontal {
				Vec2::new(along, across)
			} else {
				Vec2::new(across, along)
			};
			Line { start, stretch: k }
		})
		.collect()
}

/// A glyph in a line.
struct Placed {
	/// Index of its face.
	face:    usize,
	/// The glyph.
	glyph:   GlyphId,
	/// Natural advance along the major axis, local units.
	advance: f32,
}

/// A face ready to draw from.
struct Loaded<'f> {
	/// Character to glyph.
	charmap:  Charmap<'f>,
	/// Glyph outlines.
	outlines: OutlineGlyphCollection<'f>,
	/// Advance widths at the face's variation position.
	metrics:  GlyphMetrics<'f>,
	/// Vertical advances, when the face has them.
	vmtx:     Option<Vmtx<'f>>,
	/// Where in its variation space it is drawn.
	location: &'f Location,
	/// Font units per em.
	upem:     f32,
	/// Ascent above the baseline, font units.
	ascent:   f32,
	/// Descent below the baseline (positive), font units.
	descent:  f32,
	/// Slant the outlines (synthetic italic).
	oblique:  bool,
}

impl<'f> Loaded<'f> {
	/// `font` at `location`, as `face` asks.
	fn new(font: &FontRef<'f>, location: &'f Location, face: &Face) -> Self {
		let metrics = font.metrics(Size::unscaled(), location);
		let upem = f32::from(metrics.units_per_em.max(1));
		let (ascent, descent) = if metrics.ascent > 0.0 {
			(metrics.ascent, -metrics.descent.min(0.0))
		} else {
			(0.8 * upem, 0.2 * upem)
		};
		Self {
			charmap: font.charmap(),
			outlines: font.outline_glyphs(),
			metrics: font.glyph_metrics(Size::unscaled(), location),
			vmtx: font.vmtx().ok(),
			location,
			upem,
			ascent,
			descent,
			oblique: face.oblique,
		}
	}

	/// The natural advance height of `glyph` (§6.20.3), font units: its
	/// `vmtx` advance, else one em.
	fn vertical_advance(&self, glyph: GlyphId) -> f32 {
		self
			.vmtx
			.as_ref()
			.and_then(|v| v.advance(glyph))
			.map_or(self.upem, f32::from)
	}

	/// The filled outline of `glyph`, font units; None when it cannot be
	/// drawn (or not within [`MAX_GLYPH_POINTS`]). Blank glyphs (no outline)
	/// fill with nothing.
	fn fill(&self, glyph: GlyphId) -> Option<Fill> {
		let Some(outline) = self.outlines.get(glyph) else {
			return Some(Fill::default());
		};
		let mut tolerance = TOLERANCE * self.upem;
		for _ in 0..5 {
			let mut pen = Flatten { contours: Vec::new(), tolerance };
			outline
				.draw(DrawSettings::unhinted(Size::unscaled(), self.location), &mut pen)
				.ok()?;
			let mut contours = pen.finish();
			if self.oblique {
				for p in contours.iter_mut().flatten() {
					p.x += OBLIQUE * p.y;
				}
			}
			if let Some(fill) = fill(&contours) {
				return Some(fill);
			}
			tolerance *= 4.0;
		}
		None
	}
}

/// A glyph's filled outline: triangles over points, counterclockwise.
#[derive(Debug, Default)]
struct Fill {
	/// Points.
	points:    Vec<Vec2>,
	/// Three indices into `points` per triangle.
	triangles: Vec<u32>,
}

/// A pen flattening an outline into closed contours.
struct Flatten {
	/// Contours so far, the last one open.
	contours:  Vec<Vec<Vec2>>,
	/// Most distance a curve may stray from its flattening.
	tolerance: f32,
}

impl Flatten {
	/// The current point.
	fn last(&self) -> Vec2 {
		self
			.contours
			.last()
			.and_then(|c| c.last())
			.copied()
			.unwrap_or(Vec2::ZERO)
	}

	/// Appends `p` to the open contour.
	fn push(&mut self, p: Vec2) {
		if let Some(contour) = self.contours.last_mut() {
			if contour.last() != Some(&p) {
				contour.push(p);
			}
		} else {
			self.contours.push(vec![p]);
		}
	}

	/// How many segments a curve whose control polygon bends by `bend`
	/// (the largest second difference, times `factor` for its degree)
	/// needs to stay within the tolerance.
	fn segments(&self, bend: f32, factor: f32) -> usize {
		let n = (factor * bend / self.tolerance).sqrt().ceil();
		if n.is_finite() {
			(n as usize).clamp(1, MAX_CURVE_SEGMENTS)
		} else {
			1
		}
	}

	/// The closed contours with at least three corners, closing duplicates
	/// dropped.
	fn finish(mut self) -> Vec<Vec<Vec2>> {
		self.contours.retain_mut(|c| {
			while c.len() > 1 && c.first() == c.last() {
				c.pop();
			}
			c.len() >= 3
		});
		self.contours
	}
}

impl OutlinePen for Flatten {
	fn move_to(&mut self, x: f32, y: f32) {
		self.contours.push(vec![Vec2::new(x, y)]);
	}

	fn line_to(&mut self, x: f32, y: f32) {
		self.push(Vec2::new(x, y));
	}

	fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
		let (p0, p1, p2) = (self.last(), Vec2::new(cx0, cy0), Vec2::new(x, y));
		// A quadratic strays at most |p0 − 2p1 + p2| / (4 n²) from n chords.
		let n = self.segments((p0 - 2.0 * p1 + p2).length(), 0.25);
		for i in 1..=n {
			let t = i as f32 / n as f32;
			let u = 1.0 - t;
			self.push(u * u * p0 + 2.0 * u * t * p1 + t * t * p2);
		}
	}

	fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
		let (p0, p1, p2, p3) =
			(self.last(), Vec2::new(cx0, cy0), Vec2::new(cx1, cy1), Vec2::new(x, y));
		// A cubic strays at most 3/4 · max |second difference| / n² from n
		// chords.
		let bend = (p0 - 2.0 * p1 + p2)
			.length()
			.max((p1 - 2.0 * p2 + p3).length());
		let n = self.segments(bend, 0.75);
		for i in 1..=n {
			let t = i as f32 / n as f32;
			let u = 1.0 - t;
			self.push(u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3);
		}
	}

	fn close(&mut self) {}
}

/// A glyph outline edge, lower end first.
struct Edge {
	/// Lower end.
	a:    DVec2,
	/// Upper end.
	b:    DVec2,
	/// +1 where the outline runs up along it, −1 down.
	wind: i32,
}

impl Edge {
	/// Its x at height `y` (exact at its ends, so edges meeting at a point
	/// agree there).
	fn x(&self, y: f64) -> f64 {
		if y == self.a.y {
			self.a.x
		} else if y == self.b.y {
			self.b.x
		} else {
			self.a.x + (y - self.a.y) * (self.b.x - self.a.x) / (self.b.y - self.a.y)
		}
	}

	/// The height where it crosses `other` strictly between the heights
	/// both span, if it does.
	fn crossing(&self, other: &Self) -> Option<f64> {
		let (lo, hi) = (self.a.y.max(other.a.y), self.b.y.min(other.b.y));
		if lo >= hi {
			return None;
		}
		let (d0, d1) = (self.x(lo) - other.x(lo), self.x(hi) - other.x(hi));
		((d0 < 0.0 && d1 > 0.0) || (d0 > 0.0 && d1 < 0.0))
			.then_some(lo + (hi - lo) * d0 / (d0 - d1))
			.filter(|y| *y > lo && *y < hi)
	}
}

/// A trapezoid of a glyph's fill: between two edges, from `y0` up to
/// `y1`.
struct Trapezoid {
	/// Index of its left edge.
	left:  usize,
	/// Index of its right edge.
	right: usize,
	/// Bottom.
	y0:    f64,
	/// Top.
	y1:    f64,
}

/// Fills a glyph's `contours` by the nonzero rule, which is how TrueType
/// and CFF outlines are filled, overlapping and self-intersecting contours
/// (common in variable fonts) included: a sweep cuts the plane into bands
/// at every end and crossing of an edge; within a band, edges do not cross,
/// so the stretches where the winding number is not zero are trapezoids,
/// merged up through bands while the same two edges bound them. Corners of
/// neighbouring trapezoids on a trapezoid's top or bottom become its corners
/// too (no T-junctions to crack). None when the result holds more than
/// [`MAX_GLYPH_POINTS`] points.
fn fill(contours: &[Vec<Vec2>]) -> Option<Fill> {
	let mut edges: Vec<Edge> = Vec::new();
	for contour in contours {
		for (p, q) in contour.iter().zip(contour.iter().cycle().skip(1)) {
			let (p, q) = (p.as_dvec2(), q.as_dvec2());
			match p.y.total_cmp(&q.y) {
				std::cmp::Ordering::Less => edges.push(Edge { a: p, b: q, wind: 1 }),
				std::cmp::Ordering::Greater => edges.push(Edge { a: q, b: p, wind: -1 }),
				std::cmp::Ordering::Equal => {},
			}
		}
	}
	edges.sort_by(|e, f| e.a.y.total_cmp(&f.a.y));
	let mut ys: Vec<f64> = edges.iter().flat_map(|e| [e.a.y, e.b.y]).collect();
	for (i, e) in edges.iter().enumerate() {
		for f in edges[i + 1..].iter().take_while(|f| f.a.y < e.b.y) {
			ys.extend(e.crossing(f));
		}
	}
	ys.sort_by(f64::total_cmp);
	ys.dedup();

	let mut open: Vec<Trapezoid> = Vec::new();
	let mut traps: Vec<Trapezoid> = Vec::new();
	let mut active: Vec<(f64, usize)> = Vec::new();
	for &[y0, y1] in ys.array_windows() {
		let middle = f64::midpoint(y0, y1);
		active.clear();
		active.extend(
			edges
				.iter()
				.enumerate()
				.take_while(|(_, e)| e.a.y <= y0)
				.filter(|(_, e)| e.b.y >= y1)
				.map(|(k, e)| (e.x(middle), k)),
		);
		active.sort_by(|a, b| a.0.total_cmp(&b.0));
		let (mut winding, mut left) = (0, 0);
		let mut continued = Vec::with_capacity(open.len());
		for &(_, k) in &active {
			let before = winding;
			winding += edges[k].wind;
			if before == 0 && winding != 0 {
				left = k;
			} else if before != 0 && winding == 0 {
				let right = k;
				if let Some(at) = open.iter().position(|t| t.left == left && t.right == right) {
					let mut t = open.swap_remove(at);
					t.y1 = y1;
					continued.push(t);
				} else {
					continued.push(Trapezoid { left, right, y0, y1 });
				}
			}
		}
		traps.append(&mut open);
		open = continued;
	}
	traps.append(&mut open);

	// Every corner's x at each height, for the T-junctions.
	let mut corners: HashMap<u64, Vec<f64>> = HashMap::default();
	for t in &traps {
		let (l, r) = (&edges[t.left], &edges[t.right]);
		for y in [t.y0, t.y1] {
			corners
				.entry(y.to_bits())
				.or_default()
				.extend([l.x(y), r.x(y)]);
		}
	}
	for xs in corners.values_mut() {
		xs.sort_by(f64::total_cmp);
		xs.dedup();
	}
	let mut out = Fill::default();
	let mut ids: HashMap<[u32; 2], u32> = HashMap::default();
	let (mut bottom, mut top) = (Vec::new(), Vec::new());
	for t in &traps {
		let (l, r) = (&edges[t.left], &edges[t.right]);
		// The corners along the bottom and top, left to right.
		let mut chain = |y: f64, out: &mut Fill, chain: &mut Vec<(f64, u32)>| -> Option<()> {
			let (xl, xr) = (l.x(y), r.x(y));
			chain.clear();
			let xs = &corners[&y.to_bits()];
			let inner = xs.iter().copied().filter(|&x| x > xl && x < xr);
			for x in std::iter::once(xl)
				.chain(inner)
				.chain((xr > xl).then_some(xr))
			{
				let p = Vec2::new(x as f32, y as f32);
				let next = out.points.len() as u32;
				let id = *ids.entry([p.x.to_bits(), p.y.to_bits()]).or_insert(next);
				if id == next {
					out.points.push(p);
				}
				if chain.last().is_none_or(|&(_, last)| last != id) {
					chain.push((x, id));
				}
			}
			(out.points.len() <= MAX_GLYPH_POINTS).then_some(())
		};
		chain(t.y0, &mut out, &mut bottom)?;
		chain(t.y1, &mut out, &mut top)?;
		if bottom.len() + top.len() < 3 {
			continue;
		}
		// Zigzag up between the chains: every triangle counterclockwise.
		let (mut i, mut j) = (0, 0);
		while i + 1 < bottom.len() || j + 1 < top.len() {
			if j + 1 >= top.len() || (i + 1 < bottom.len() && bottom[i + 1].0 <= top[j + 1].0) {
				out.triangles
					.extend([bottom[i].1, bottom[i + 1].1, top[j].1]);
				i += 1;
			} else {
				out.triangles.extend([bottom[i].1, top[j + 1].1, top[j].1]);
				j += 1;
			}
		}
	}
	(out.triangles.len() <= 6 * MAX_GLYPH_POINTS).then_some(out)
}

/// Twice the signed area of `contour` (counterclockwise positive).
#[cfg(test)]
fn area(contour: &[Vec2]) -> f32 {
	let o = contour[0];
	contour
		.iter()
		.zip(contour.iter().cycle().skip(1))
		.map(|(&a, &b)| (a - o).perp_dot(b - o))
		.sum()
}

/// Whether `p` lies in triangle `t` (edges included), either winding.
#[cfg(test)]
fn in_triangle(p: Vec2, [a, b, c]: [Vec2; 3]) -> bool {
	let d = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
	d.iter().all(|&v| v >= 0.0) || d.iter().all(|&v| v <= 0.0)
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use skrifa::instance::LocationRef;

	use super::*;

	/// A field value of a test node.
	#[derive(Clone, Debug)]
	enum Value {
		/// Numbers.
		Nums(Vec<f64>),
		/// Strings.
		Strs(Vec<String>),
		/// `TRUE`/`FALSE`.
		Bool(bool),
		/// A node.
		Node(Box<Node>),
	}

	/// A node as the parser would hand it over, built in place.
	#[derive(Clone, Debug)]
	struct Node {
		kind:   &'static [u8],
		fields: Vec<(&'static [u8], Value)>,
	}

	impl Node {
		fn get(&self, name: &[u8]) -> Option<&Value> {
			self.fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
		}
	}

	impl<'a> Fields<'a> for &'a Node {
		fn kind(self) -> &'a [u8] {
			self.kind
		}

		fn closed(self) -> bool {
			true
		}

		fn has(self, name: &[u8]) -> bool {
			self.get(name).is_some()
		}

		fn nums(self, name: &[u8]) -> (&'a [f64], bool) {
			match self.get(name) {
				Some(Value::Nums(v)) => (v, true),
				_ => (&[], true),
			}
		}

		fn flag(self, name: &[u8], default: bool) -> bool {
			match self.get(name) {
				Some(Value::Bool(b)) => *b,
				_ => default,
			}
		}

		fn strs(self, name: &[u8]) -> &'a [String] {
			match self.get(name) {
				Some(Value::Strs(v)) => v,
				_ => &[],
			}
		}

		fn child(self, name: &[u8]) -> Option<Self> {
			match self.get(name) {
				Some(Value::Node(n)) => Some(n),
				_ => None,
			}
		}
	}

	static GEIST: &[u8] = include_bytes!("../../../theme-rbc/fonts/GeistVariable.ttf");

	/// Geist for every family, bold through its `wght` axis, italic slanted.
	struct Geist;

	impl FontSource for Geist {
		fn face(&self, query: &FontQuery<'_>, ch: char) -> Option<Face> {
			let font = FontRef::new(GEIST).ok()?;
			font.charmap().map(ch).filter(|g| g.to_u32() != 0)?;
			Some(Face {
				data:       Arc::new(GEIST),
				index:      0,
				variations: if query.bold {
					vec![(*b"wght", 700.0)]
				} else {
					Vec::new()
				},
				oblique:    query.italic,
			})
		}
	}

	fn strs(values: &[&str]) -> Value {
		Value::Strs(values.iter().map(|s| (*s).to_owned()).collect())
	}

	fn nums(values: &[f64]) -> Value {
		Value::Nums(values.to_vec())
	}

	/// A `Text` node with `fields` and a `FontStyle` with `style`.
	fn text(fields: Vec<(&'static [u8], Value)>, style: Vec<(&'static [u8], Value)>) -> Node {
		let mut fields = fields;
		let style = Node { kind: b"FontStyle", fields: style };
		fields.push((b"fontStyle", Value::Node(Box::new(style))));
		Node { kind: b"Text", fields }
	}

	fn polys(built: Built) -> Polys {
		match built.geometry {
			Some(Geometry::Polys(p)) => p,
			other => panic!("no faces: {other:?}"),
		}
	}

	fn draw(node: &Node) -> Polys {
		let built = build(node, true, Some(&Geist));
		assert_eq!(built.skipped, 0);
		polys(built)
	}

	/// Smallest and largest x and y of the corners' points.
	fn ink(p: &Polys) -> (Vec2, Vec2) {
		p.corners
			.iter()
			.map(|&c| p.points[c as usize].truncate())
			.fold((Vec2::MAX, Vec2::MIN), |(lo, hi), q| (lo.min(q), hi.max(q)))
	}

	/// The natural advance of `s` in Geist, em.
	fn advance(s: &str) -> f32 {
		let font = FontRef::new(GEIST).unwrap();
		let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
		let upem = f32::from(font.head().unwrap().units_per_em());
		s.chars()
			.map(|c| {
				metrics
					.advance_width(font.charmap().map(c).unwrap())
					.unwrap()
			})
			.sum::<f32>()
			/ upem
	}

	fn style(fields: &[(&'static [u8], Value)]) -> Style {
		let node = Node { kind: b"FontStyle", fields: fields.to_vec() };
		Style::of(Some(&node)).unwrap()
	}

	fn starts(style: &Style, natural: &[f32]) -> Vec<Vec2> {
		layout(style, natural, &[], 0.0)
			.iter()
			.map(|l| l.start)
			.collect()
	}

	#[test]
	fn horizontal_justification_follows_tables_6_2_and_6_4() {
		let lines = [2.0, 4.0];
		let at = |major: &str, minor: &str, ltr: bool, ttb: bool| {
			starts(
				&style(&[
					(b"justify", strs(&[major, minor])),
					(b"leftToRight", Value::Bool(ltr)),
					(b"topToBottom", Value::Bool(ttb)),
				]),
				&lines,
			)
		};
		// Major, left to right: left edge, centre, right edge at x = 0.
		assert_eq!(at("BEGIN", "FIRST", true, true), [Vec2::new(0.0, 0.0), Vec2::new(0.0, -1.0)]);
		assert_eq!(at("FIRST", "FIRST", true, true), [Vec2::new(0.0, 0.0), Vec2::new(0.0, -1.0)]);
		assert_eq!(at("MIDDLE", "FIRST", true, true), [Vec2::new(-1.0, 0.0), Vec2::new(-2.0, -1.0)]);
		assert_eq!(at("END", "FIRST", true, true), [Vec2::new(-2.0, 0.0), Vec2::new(-4.0, -1.0)]);
		// Right to left the start is the right end: END puts the left edge
		// at x = 0.
		assert_eq!(at("MIDDLE", "FIRST", false, true), [Vec2::new(1.0, 0.0), Vec2::new(2.0, -1.0)]);
		assert_eq!(at("END", "FIRST", false, true), [Vec2::new(2.0, 0.0), Vec2::new(4.0, -1.0)]);
		// Minor, top to bottom (lines span baseline..baseline + size): top of
		// the first line, block centre, bottom of the last line at y = 0.
		assert_eq!(at("BEGIN", "BEGIN", true, true), [Vec2::new(0.0, -1.0), Vec2::new(0.0, -2.0)]);
		assert_eq!(at("BEGIN", "MIDDLE", true, true), [Vec2::new(0.0, 0.0), Vec2::new(0.0, -1.0)]);
		assert_eq!(at("BEGIN", "END", true, true), [Vec2::new(0.0, 1.0), Vec2::new(0.0, 0.0)]);
		// Bottom to top: lines go up; BEGIN is the first baseline, END the
		// top of the last line.
		assert_eq!(at("BEGIN", "FIRST", true, false), [Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0)]);
		assert_eq!(at("BEGIN", "BEGIN", true, false), [Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0)]);
		assert_eq!(at("BEGIN", "MIDDLE", true, false), [Vec2::new(0.0, -1.0), Vec2::new(0.0, 0.0)]);
		assert_eq!(at("BEGIN", "END", true, false), [Vec2::new(0.0, -2.0), Vec2::new(0.0, -1.0)]);
		// An empty justify is the default.
		assert_eq!(at("", "", true, true), [Vec2::new(0.0, 0.0), Vec2::new(0.0, -1.0)]);
	}

	#[test]
	fn vertical_justification_follows_tables_6_3_and_6_5() {
		let lines = [2.0, 4.0];
		let at = |major: &str, minor: &str, ltr: bool, ttb: bool| {
			starts(
				&style(&[
					(b"horizontal", Value::Bool(false)),
					(b"justify", strs(&[major, minor])),
					(b"leftToRight", Value::Bool(ltr)),
					(b"topToBottom", Value::Bool(ttb)),
				]),
				&lines,
			)
		};
		// Columns one size wide advance in +x; FIRST is BEGIN: the first
		// column's left edge at x = 0, its top at y = 0.
		assert_eq!(at("BEGIN", "FIRST", true, true), [Vec2::new(0.5, 0.0), Vec2::new(1.5, 0.0)]);
		assert_eq!(at("BEGIN", "BEGIN", true, true), [Vec2::new(0.5, 0.0), Vec2::new(1.5, 0.0)]);
		assert_eq!(at("MIDDLE", "MIDDLE", true, true), [Vec2::new(-0.5, 1.0), Vec2::new(0.5, 2.0)]);
		assert_eq!(at("END", "END", true, true), [Vec2::new(-1.5, 2.0), Vec2::new(-0.5, 4.0)]);
		// Bottom to top, right to left.
		assert_eq!(at("BEGIN", "BEGIN", false, false), [Vec2::new(-0.5, 0.0), Vec2::new(-1.5, 0.0)]);
		assert_eq!(at("END", "END", false, false), [Vec2::new(1.5, -2.0), Vec2::new(0.5, -4.0)]);
	}

	#[test]
	fn spacing_and_size_space_the_baselines() {
		let style = style(&[(b"size", nums(&[0.5])), (b"spacing", nums(&[2.0]))]);
		assert_eq!(starts(&style, &[1.0, 1.0, 1.0]), [
			Vec2::ZERO,
			Vec2::new(0.0, -1.0),
			Vec2::new(0.0, -2.0)
		]);
		// Glyphs follow: the second line's ink sits one unit lower.
		let one = draw(&text(vec![(b"string", strs(&["H"]))], vec![(b"size", nums(&[0.5]))]));
		let two = draw(&text(vec![(b"string", strs(&["", "H"]))], vec![
			(b"size", nums(&[0.5])),
			(b"spacing", nums(&[2.0])),
		]));
		let (lo1, hi1) = ink(&one);
		let (lo2, hi2) = ink(&two);
		assert!((lo2.y - (lo1.y - 1.0)).abs() < 1e-5 && (hi2.y - (hi1.y - 1.0)).abs() < 1e-5);
	}

	#[test]
	fn length_stretches_and_max_extent_compresses() {
		let natural = advance("Hi");
		let plain = draw(&text(vec![(b"string", strs(&["Hi"]))], vec![]));
		let wide = draw(&text(
			vec![(b"string", strs(&["Hi"])), (b"length", nums(&[f64::from(natural) * 3.0]))],
			vec![],
		));
		let ((lo, hi), (wlo, whi)) = (ink(&plain), ink(&wide));
		assert!((wlo.x - lo.x * 3.0).abs() < 1e-4 && (whi.x - hi.x * 3.0).abs() < 1e-4);
		assert!((wlo.y - lo.y).abs() < 1e-6 && (whi.y - hi.y).abs() < 1e-6, "only along x");
		// The longest string (twice "Hi") squeezed to maxExtent, the other by
		// the same factor; a larger maxExtent changes nothing.
		let lines = |max: f64| {
			let p = draw(&text(
				vec![(b"string", strs(&["HiHi", "Hi"])), (b"maxExtent", nums(&[max]))],
				vec![(b"justify", strs(&["END"]))],
			));
			ink(&p).0.x
		};
		let natural_left = lines(100.0);
		assert!((natural_left + 2.0 * natural).abs() < 0.1, "END: the longest ends at 0");
		let squeezed = lines(f64::from(natural));
		assert!((squeezed - natural_left * 0.5).abs() < 1e-4, "{squeezed} vs {natural_left}");
	}

	#[test]
	fn right_to_left_places_characters_leftwards() {
		let rtl = |s: &str| {
			ink(&draw(&text(vec![(b"string", strs(&[s]))], vec![(
				b"leftToRight",
				Value::Bool(false),
			)])))
		};
		let (lo_h, hi_h) = rtl("H");
		let (lo_hh, hi_hh) = rtl("HI");
		assert!(hi_h.x <= 0.0 && (hi_hh.x - hi_h.x).abs() < 1e-6, "the first char ends at 0");
		assert!(lo_hh.x < lo_h.x - 0.1, "the second char is left of it");
	}

	#[test]
	fn glyph_holes_stay_open() {
		let location = Location::default();
		let font = Loaded::new(&FontRef::new(GEIST).unwrap(), &location, &Face {
			data:       Arc::new(GEIST),
			index:      0,
			variations: Vec::new(),
			oblique:    false,
		});
		let glyph = font.charmap.map('O').unwrap();
		let fill = font.fill(glyph).unwrap();
		let tri = |t: &[u32; 3]| t.map(|k| fill.points[k as usize]);
		let covered = |p: Vec2| {
			fill
				.triangles
				.as_chunks::<3>()
				.0
				.iter()
				.any(|t| in_triangle(p, tri(t)))
		};
		let (lo, hi) = fill
			.points
			.iter()
			.fold((Vec2::MAX, Vec2::MIN), |(lo, hi), &p| (lo.min(p), hi.max(p)));
		let centre = (lo + hi) * 0.5;
		assert!(!covered(centre), "the counter of O is empty");
		assert!(covered(Vec2::new(lo.x + (hi.x - lo.x) * 0.02, centre.y)), "the bowl is filled");
		// Triangle areas add up to outer minus hole, all counterclockwise.
		let mut pen = Flatten { contours: Vec::new(), tolerance: TOLERANCE * font.upem };
		font
			.outlines
			.get(glyph)
			.unwrap()
			.draw(DrawSettings::unhinted(Size::unscaled(), font.location), &mut pen)
			.unwrap();
		let contours = pen.finish();
		assert_eq!(contours.len(), 2);
		let expected = contours.iter().map(|c| area(c)).sum::<f32>().abs();
		let areas: Vec<f32> = fill
			.triangles
			.as_chunks::<3>()
			.0
			.iter()
			.map(|t| {
				let [a, b, c] = tri(t);
				(b - a).perp_dot(c - a)
			})
			.collect();
		assert!(areas.iter().all(|&a| a >= 0.0));
		let total: f32 = areas.iter().sum();
		assert!((total - expected).abs() < expected * 1e-4, "{total} vs {expected}");
	}

	#[test]
	fn every_latin_glyph_fills_exactly_its_outline() {
		// Holes (B, 8, %, @, Ø …), several contours (i, ;, ") and the
		// overlapping, self-intersecting contours Geist keeps (<, ¥ …): every
		// sample point is covered by exactly one triangle where the
		// outline's winding number is not zero, by none elsewhere.
		let winding = |p: Vec2, contours: &[Vec<Vec2>]| -> i32 {
			let mut w = 0;
			for c in contours {
				for (&a, &b) in c.iter().zip(c.iter().cycle().skip(1)) {
					let side = (b - a).perp_dot(p - a);
					if a.y <= p.y && p.y < b.y && side > 0.0 {
						w += 1;
					} else if b.y <= p.y && p.y < a.y && side < 0.0 {
						w -= 1;
					}
				}
			}
			w
		};
		let near_edge = |p: Vec2, contours: &[Vec<Vec2>]| {
			contours.iter().any(|c| {
				c.iter().zip(c.iter().cycle().skip(1)).any(|(&a, &b)| {
					let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
					p.distance(a + (b - a) * t) < 0.5
				})
			})
		};
		for weight in [100.0, 400.0, 900.0] {
			let geist = FontRef::new(GEIST).unwrap();
			let location = geist.axes().location([("wght", weight)]);
			let face = Face {
				data:       Arc::new(GEIST),
				index:      0,
				variations: Vec::new(),
				oblique:    false,
			};
			let font = Loaded::new(&geist, &location, &face);
			for ch in ('!'..='~').chain('¡'..='ÿ') {
				let Some(glyph) = font.charmap.map(ch) else {
					continue;
				};
				let fill = font.fill(glyph).unwrap();
				let mut pen = Flatten { contours: Vec::new(), tolerance: TOLERANCE * font.upem };
				font
					.outlines
					.get(glyph)
					.unwrap()
					.draw(DrawSettings::unhinted(Size::unscaled(), font.location), &mut pen)
					.unwrap();
				let contours = pen.finish();
				let triangles: Vec<[Vec2; 3]> = fill
					.triangles
					.as_chunks::<3>()
					.0
					.iter()
					.map(|t| t.map(|k| fill.points[k as usize]))
					.collect();
				assert!(
					triangles
						.iter()
						.all(|[a, b, c]| (*b - *a).perp_dot(*c - *a) > 0.0),
					"{ch:?} at {weight}: a triangle not counterclockwise"
				);
				let Some((lo, hi)) =
					contours
						.iter()
						.flatten()
						.fold(None, |b: Option<(Vec2, Vec2)>, &p| {
							Some(b.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
						})
				else {
					continue;
				};
				for i in 0..24 {
					for j in 0..24 {
						// Off any lattice the outline could align with.
						let f = Vec2::new((i as f32 + 0.37) / 24.0, (j as f32 + 0.61) / 24.0);
						let p = lo + (hi - lo) * f;
						if near_edge(p, &contours) {
							continue;
						}
						let covered = triangles.iter().filter(|t| in_triangle(p, **t)).count();
						let inside = usize::from(winding(p, &contours) != 0);
						assert_eq!(covered, inside, "{ch:?} at {weight}, {p}");
					}
				}
			}
		}
	}

	#[test]
	fn texture_origin_is_the_first_string_start() {
		let p = draw(&text(vec![(b"string", strs(&["Hi", "Hi"]))], vec![
			(b"size", nums(&[2.0])),
			(b"justify", strs(&["MIDDLE"])),
		]));
		let start = Vec2::new(-advance("Hi"), 0.0);
		let uvs = p.uvs.as_ref().unwrap();
		for (k, &c) in p.corners.iter().enumerate() {
			let at = p.points[c as usize];
			let expected = (at.truncate() - start) / 2.0;
			assert!(uvs[k].distance(expected) < 1e-5);
			assert_eq!(at.z, 0.0);
		}
		assert!(!p.solid, "two-sided");
	}

	#[test]
	fn font_style_becomes_the_query() {
		let fancy = style(&[
			(b"family", strs(&["Fancy", "TYPEWRITER", "Other"])),
			(b"style", strs(&["BOLDITALIC"])),
			(b"language", strs(&["zh_TW"])),
		]);
		assert_eq!(fancy.query(), FontQuery {
			families: &[
				FontFamily::Named("Fancy".into()),
				FontFamily::Typewriter,
				FontFamily::Named("Other".into())
			],
			bold:     true,
			italic:   true,
			language: "zh_TW",
		});
		for (name, bold, italic) in [
			("", false, false),
			("PLAIN", false, false),
			("BOLD", true, false),
			("ITALIC", false, true),
		] {
			let query = style(&[(b"style", strs(&[name]))]);
			assert_eq!((query.bold, query.italic), (bold, italic), "{name}");
		}
		// Bold and italic reach the glyphs: a heavier, slanted "l".
		let l = |s: &str| {
			let p = draw(&text(vec![(b"string", strs(&["l"]))], vec![(b"style", strs(&[s]))]));
			let (lo, hi) = ink(&p);
			hi.x - lo.x
		};
		assert!(l("BOLD") > l("PLAIN") * 1.2 && l("ITALIC") > l("PLAIN") * 1.3);
		// No generic family named: SERIF closes the list; none at all: SERIF.
		assert_eq!(style(&[(b"family", strs(&["Fancy"]))]).families, [
			FontFamily::Named("Fancy".into()),
			FontFamily::Serif
		]);
		assert_eq!(style(&[(b"family", strs(&[""]))]).families, [FontFamily::Serif]);
		assert_eq!(style(&[]).families, [FontFamily::Serif]);
	}

	#[test]
	fn text_without_fonts_or_with_bad_sizes_is_reported() {
		let node = text(vec![(b"string", strs(&["Hi"]))], vec![]);
		let built = build(&node, false, None);
		assert!(built.geometry.is_none() && built.fonts_missing && built.skipped == 1);
		let empty = text(vec![(b"string", strs(&[""]))], vec![]);
		let built = build(&empty, false, None);
		assert!(built.geometry.is_none() && !built.fonts_missing && built.skipped == 0);
		for bad in [(&b"size"[..], -1.0), (b"size", 0.0), (b"spacing", -0.5)] {
			let node = text(vec![(b"string", strs(&["Hi"]))], vec![(bad.0, nums(&[bad.1]))]);
			let built = build(&node, false, Some(&Geist));
			assert!(built.geometry.is_none() && built.skipped == 1, "{bad:?}");
		}
	}
}
