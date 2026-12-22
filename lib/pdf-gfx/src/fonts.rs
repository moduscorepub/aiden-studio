//! Host and system font fallback outlining for PDF text without embedded
//! outlines.

use std::{
	fmt,
	sync::{Arc, LazyLock, OnceLock},
};

use parking_lot::{Mutex, RwLock};
use aiden_hash::HashMap;
use aiden_math::Affine2;
use aiden_path::{Path, PathBuilder};
use aiden_pdf::{FallbackFamily, FallbackFont};
use aiden_text::{Family, FontRegistrations, FontSystem, TextStyle};

/// Shaping reference size in px; dividing advances and offsets by this size
/// yields normalized 1-em coordinates without small-size rounding artifacts.
const SHAPE_EM_SIZE: f32 = 1000.0;

/// Soft upper bound on cached fallback glyph outlines per cache table in
/// [`PdfFonts`].
const MAX_CACHED_OUTLINES: usize = 32_768;

/// Shares the host's fonts and caches 1-em fallback glyph outlines for PDF
/// rendering.
///
/// Outlines returned by [`Self::outline_fallback`] live in 1-em PDF glyph
/// coordinates (y-up, `1.0` = 1 em), matching
/// [`aiden_pdf::PositionedGlyph::outline`].
#[derive(Clone)]
pub struct PdfFonts(Arc<PdfFontsInner>);

struct PdfFontsInner {
	registrations: FontRegistrations,
	fonts:         OnceLock<Mutex<FontSystem>>,
	/// Zero-allocation fast-path cache for single-character glyphs (99.9% of PDF
	/// glyphs).
	single_char:   RwLock<HashMap<(FallbackFont, char), Option<Path>>>,
	/// Fallback cache for multi-character ligature/cluster strings.
	multi_char:    RwLock<HashMap<(FallbackFont, String), Option<Path>>>,
}

impl fmt::Debug for PdfFonts {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let cached = self.0.single_char.read().len() + self.0.multi_char.read().len();
		f.debug_struct("PdfFonts")
			.field("initialized", &self.0.fonts.get().is_some())
			.field("cached_outlines", &cached)
			.finish()
	}
}

impl PdfFontsInner {
	fn fonts(&self) -> &Mutex<FontSystem> {
		self.fonts.get_or_init(|| {
			let _span = tracing::debug_span!("pdf_fonts").entered();
			Mutex::new(self.registrations.font_system())
		})
	}
}

impl PdfFonts {
	/// Returns the PDF fallback font bridge for a host [`FontSystem`], reusing
	/// it until the host's font registrations change.
	pub fn of(fonts: &mut FontSystem) -> Self {
		fonts.derived(|registrations| {
			Self(Arc::new(PdfFontsInner {
				registrations: registrations.clone(),
				fonts:         OnceLock::new(),
				single_char:   RwLock::new(HashMap::default()),
				multi_char:    RwLock::new(HashMap::default()),
			}))
		})
	}

	/// Returns a shared process-wide [`PdfFonts`] backed by the system's
	/// installed fonts.
	pub fn system() -> Self {
		static SYSTEM: LazyLock<PdfFonts> = LazyLock::new(|| {
			PdfFonts(Arc::new(PdfFontsInner {
				registrations: FontRegistrations::default(),
				fonts:         OnceLock::from(Mutex::new(FontSystem::new())),
				single_char:   RwLock::new(HashMap::default()),
				multi_char:    RwLock::new(HashMap::default()),
			}))
		});
		SYSTEM.clone()
	}

	/// Shapes and outlines `text` using the best matching fallback font face,
	/// returning a retained [`Path`] in **1-em PDF glyph coordinates (y-up)**.
	///
	/// Results are cached per `(fallback, text)`. Single-character lookups use a
	/// zero-allocation fast path. Returns `None` for empty or whitespace-only
	/// text or when no vector outline is available.
	pub fn outline_fallback(&self, fallback: FallbackFont, text: &str) -> Option<Path> {
		let mut chars = text.chars();
		let first = chars.next()?;
		let Some(second) = chars.next() else {
			if first.is_whitespace() {
				return None;
			}
			{
				let cache = self.0.single_char.read();
				if let Some(cached) = cache.get(&(fallback, first)) {
					return cached.clone();
				}
			}
			let path = {
				let mut fonts = self.0.fonts().lock();
				shape_and_outline(&mut fonts, fallback, text)
			};
			{
				let mut cache = self.0.single_char.write();
				if cache.len() >= MAX_CACHED_OUTLINES {
					evict_half(&mut cache);
				}
				cache.insert((fallback, first), path.clone());
			}
			return path;
		};

		if first.is_whitespace() && second.is_whitespace() && chars.all(char::is_whitespace) {
			return None;
		}

		{
			let cache = self.0.multi_char.read();
			if let Some(cached) = cache.get(&(fallback, text.to_owned())) {
				return cached.clone();
			}
		}

		let path = {
			let mut fonts = self.0.fonts().lock();
			shape_and_outline(&mut fonts, fallback, text)
		};

		{
			let mut cache = self.0.multi_char.write();
			if cache.len() >= MAX_CACHED_OUTLINES {
				evict_half(&mut cache);
			}
			cache.insert((fallback, text.to_owned()), path.clone());
		}

		path
	}
}

/// Drops roughly half the entries in `cache` when it reaches capacity, avoiding
/// a full cache-wipe cliff.
fn evict_half<K, V>(cache: &mut HashMap<K, V>) {
	let mut keep = true;
	cache.retain(|_, _| {
		keep = !keep;
		keep
	});
}

/// Shapes `text` with `fallback` and extracts its combined outline in 1-em PDF
/// y-up coordinates.
fn shape_and_outline(fonts: &mut FontSystem, fallback: FallbackFont, text: &str) -> Option<Path> {
	let style = fallback_style(fallback);
	let spans = [(0..text.len(), style)];

	let mut shaped = Vec::new();
	fonts.shape_vector_line(text, &spans, false, false, |_span, face, _upright, glyph| {
		shaped.push((face, glyph));
	});

	if shaped.is_empty() {
		return None;
	}

	let mut builder = PathBuilder::new();
	let mut pen_x = 0.0_f32;
	for (face, glyph) in shaped {
		let x = (pen_x + glyph.x_offset) / SHAPE_EM_SIZE;
		// ShapedGlyph::y_offset is y-down; flip to PDF y-up.
		let y = -glyph.y_offset / SHAPE_EM_SIZE;
		// FontSystem::outline_glyph outputs y-down outlines at `size = 1.0`.
		// Flipping y via `[1, 0, 0, -1, x, y]` converts back to 1-em PDF y-up
		// space while preserving italic skew direction.
		let placement = Affine2::from_cols_array(&[1.0, 0.0, 0.0, -1.0, x, y]);
		fonts.outline_glyph(face, glyph.glyph, 1.0, placement, &mut builder);
		pen_x += glyph.advance;
	}

	builder.finish()
}

/// Maps a PDF Standard-14 [`FallbackFont`] hint to a prioritized [`TextStyle`].
fn fallback_style(fallback: FallbackFont) -> TextStyle {
	let families = match fallback.family {
		FallbackFamily::Sans => vec![
			Family::from_name("Helvetica"),
			Family::from_name("Arial"),
			Family::from_name("sans-serif"),
			Family::SystemUi,
		],
		FallbackFamily::Serif => vec![
			Family::from_name("Times New Roman"),
			Family::from_name("Times"),
			Family::from_name("Georgia"),
			Family::from_name("serif"),
		],
		FallbackFamily::Mono => {
			vec![Family::from_name("Courier New"), Family::from_name("Courier"), Family::Monospace]
		},
		FallbackFamily::Symbol => vec![
			Family::from_name("Symbol"),
			Family::from_name("Apple Symbols"),
			Family::from_name("sans-serif"),
			Family::SystemUi,
		],
		FallbackFamily::Dingbats => vec![
			Family::from_name("Zapf Dingbats"),
			Family::from_name("Apple Symbols"),
			Family::from_name("sans-serif"),
			Family::SystemUi,
		],
	};

	TextStyle {
		size: SHAPE_EM_SIZE,
		weight: if fallback.bold { 700.0 } else { 400.0 },
		italic: fallback.italic,
		disable_optical_sizing: true,
		..TextStyle::with_families(families)
	}
}
