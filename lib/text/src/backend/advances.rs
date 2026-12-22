//! Glyph advances of the backends that measure from the font bytes (portable
//! and DirectWrite): skrifa's unhinted metrics, the linear advances of
//! DirectWrite's natural measuring mode.

use harfrust::font::{BuiltinFontFuncs, FontFuncs};
use skrifa::{
	GlyphId, MetadataProvider,
	instance::{LocationRef, Size},
	metrics::GlyphMetrics,
};
use aiden_hash::HashMap;

use crate::fonts::{Face, FontInstance};

/// Glyph advances of one font instance at one size, in 16.16 px, from
/// skrifa's unhinted metrics with HVAR deltas at full precision.
pub struct Advances {
	/// Size in CSS px.
	size:   f32,
	/// Glyph → advance in 16.16 px.
	glyphs: HashMap<u32, i32>,
}

impl Advances {
	/// Advances of `font` (an instance of `face`) at `size` CSS px.
	#[expect(
		clippy::unnecessary_wraps,
		reason = "matches the CoreText backend, whose face load can fail"
	)]
	pub fn new(_face: &mut Face, _font: &FontInstance, size: f32) -> Option<Self> {
		Some(Self { size, glyphs: HashMap::default() })
	}

	/// harfrust callbacks reading advances of `font` from `face`'s bytes.
	pub fn funcs<'a>(&'a mut self, face: &'a Face, font: &'a FontInstance) -> AdvanceFuncs<'a> {
		let metrics = skrifa::FontRef::from_index(&face.data, face.index)
			.expect("face bytes parsed when the face was loaded")
			.glyph_metrics(Size::new(self.size), LocationRef::new(&font.coords));
		AdvanceFuncs { metrics, glyphs: &mut self.glyphs }
	}
}

/// [`Advances`] as harfrust font callbacks, converted to HarfBuzz positions
/// with Blink's truncating cast (`SkScalarToHarfBuzzPosition`).
pub struct AdvanceFuncs<'a> {
	/// Scaled metrics at the instance's variation position.
	metrics: GlyphMetrics<'a>,
	/// Glyph → advance in 16.16 px.
	glyphs:  &'a mut HashMap<u32, i32>,
}

impl FontFuncs for AdvanceFuncs<'_> {
	fn advance_width(&mut self, _builtin: &BuiltinFontFuncs, glyph: harfrust::GlyphId) -> i32 {
		let metrics = &self.metrics;
		let id = glyph.to_u32();
		*self.glyphs.entry(id).or_insert_with(|| {
			let advance = metrics.advance_width(GlyphId::new(id)).unwrap_or_default();
			(advance * 65536.0) as i32
		})
	}
}
