//! Decoded AV1 planes and their conversion to straight-alpha RGBA8.
//!
//! Samples (8 to 12 bits, limited or full range) become `0..=1` values,
//! chroma interpolated bilinearly at its sample position (centered unless
//! the sequence header puts it on the luma grid), then RGB through the
//! signaled matrix: BT.601, BT.709, FCC, SMPTE 240, BT.2020, `YCgCo` and its
//! reversible variants, identity (GBR), or the luma coefficients derived
//! from the primaries. Color stays as coded (sRGB-like); only PQ and HLG
//! images are taken to linear light, into BT.709 primaries, and tone-mapped
//! by [`texture::tonemap`].

use aiden_color::{PremulRgba, Rgba, Rgba8};
use aiden_math::{DMat3, DVec3, Mat3, Vec3};

use crate::{Error, PixelRect, malformed, texture};

/// "Unspecified" in each H.273 table.
const UNSPECIFIED: u16 = 2;
/// Primaries and matrix: BT.709.
const BT709: u16 = 1;
/// Transfer: SMPTE ST 2084 (PQ).
const PQ: u16 = 16;
/// Transfer: ARIB STD-B67 (HLG).
const HLG: u16 = 18;
/// Nits of diffuse white in HDR content (ITU-R BT.2408): linear 1.0.
const REFERENCE_WHITE: f32 = 203.0;

/// Chroma position: horizontally on the luma grid, vertically between rows.
pub const VERTICAL: u8 = 1;
/// Chroma position: on the top-left luma sample.
pub const COLOCATED: u8 = 2;

/// Color signaling as ITU-T H.273 code points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cicp {
	/// Colour primaries.
	pub primaries:  u16,
	/// Transfer characteristics.
	pub transfer:   u16,
	/// Matrix coefficients.
	pub matrix:     u16,
	/// Full (`true`) or limited (studio) range.
	pub full_range: bool,
}

impl Cicp {
	/// `self` with its unspecified code points taken from `fallback` (the
	/// range is always `self`'s).
	pub const fn or(self, fallback: Self) -> Self {
		/// `code` unless unspecified.
		const fn pick(code: u16, fallback: u16) -> u16 {
			if code == UNSPECIFIED { fallback } else { code }
		}
		Self {
			primaries:  pick(self.primaries, fallback.primaries),
			transfer:   pick(self.transfer, fallback.transfer),
			matrix:     pick(self.matrix, fallback.matrix),
			full_range: self.full_range,
		}
	}
}

/// A decoded picture's planes, samples widened to 16 bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planes {
	/// Luma width in px.
	pub width:           u32,
	/// Luma height in px.
	pub height:          u32,
	/// Bits per sample: 8, 10 or 12.
	pub depth:           u8,
	/// Whether only luma is coded (4:0:0).
	pub monochrome:      bool,
	/// Horizontal and vertical chroma subsampling shifts (0 or 1).
	pub subsampling:     (u8, u8),
	/// The AV1 chroma sample position (0 unknown, [`VERTICAL`],
	/// [`COLOCATED`]).
	pub chroma_position: u8,
	/// The sequence header's color signaling.
	pub cicp:            Cicp,
	/// Luma rows.
	pub luma:            Vec<u16>,
	/// Cb (U) rows, empty when monochrome.
	pub cb:              Vec<u16>,
	/// Cr (V) rows, empty when monochrome.
	pub cr:              Vec<u16>,
}

impl Planes {
	/// The chroma planes' width and height.
	pub const fn chroma_size(&self) -> (usize, usize) {
		let (x, y) = (self.subsampling.0 as usize, self.subsampling.1 as usize);
		((self.width as usize + x) >> x, (self.height as usize + y) >> y)
	}

	/// A `width × height` canvas in `like`'s format: black luma, neutral
	/// chroma.
	pub fn blank(width: u32, height: u32, like: &Self) -> Result<Self, Error> {
		let mut planes = Self {
			width,
			height,
			depth: like.depth,
			monochrome: like.monochrome,
			subsampling: like.subsampling,
			chroma_position: like.chroma_position,
			cicp: like.cicp,
			luma: Vec::new(),
			cb: Vec::new(),
			cr: Vec::new(),
		};
		let len = (width as usize)
			.checked_mul(height as usize)
			.ok_or(Error::TooLarge)?;
		planes.luma = vec![0; len];
		if !planes.monochrome {
			let (w, h) = planes.chroma_size();
			let neutral = 1u16 << planes.depth.clamp(1, 16).saturating_sub(1);
			planes.cb = vec![neutral; w * h];
			planes.cr = vec![neutral; w * h];
		}
		Ok(planes)
	}

	/// Copies `tile` (of the same format) onto the planes with its top-left
	/// corner at `(x, y)`, clipped to the planes.
	pub fn paste(&mut self, tile: &Self, x: u32, y: u32) -> Result<(), Error> {
		if (tile.depth, tile.monochrome, tile.subsampling)
			!= (self.depth, self.monochrome, self.subsampling)
		{
			return Err(malformed(aiden_i18n::tr!("error.the_avif_grid_tiles_differ_in_format")));
		}
		let (sx, sy) = self.subsampling;
		if !x.is_multiple_of(1 << sx) || !y.is_multiple_of(1 << sy) {
			return Err(malformed(aiden_i18n::tr!(
				"error.the_avif_grid_tiles_split_chroma_samples"
			)));
		}
		let (x, y) = (x as usize, y as usize);
		copy(&mut self.luma, self.width as usize, &tile.luma, tile.width as usize, x, y);
		if !self.monochrome {
			let (to, _) = self.chroma_size();
			let (from, _) = tile.chroma_size();
			let (cx, cy) = (x >> sx, y >> sy);
			copy(&mut self.cb, to, &tile.cb, from, cx, cy);
			copy(&mut self.cr, to, &tile.cr, from, cx, cy);
		}
		Ok(())
	}
}

/// Copies the rows of `src` (`src_width` wide) into `dst` (`dst_width`
/// wide) at `(x, y)`, clipped to `dst`.
fn copy(dst: &mut [u16], dst_width: usize, src: &[u16], src_width: usize, x: usize, y: usize) {
	if src_width == 0 || x >= dst_width {
		return;
	}
	let width = src_width.min(dst_width - x);
	let rows = dst.chunks_exact_mut(dst_width).skip(y);
	for (to, from) in rows.zip(src.chunks_exact(src_width)) {
		if let (Some(to), Some(from)) = (to.get_mut(x..x + width), from.get(..width)) {
			to.copy_from_slice(from);
		}
	}
}

/// Converts the `rect` of `color` (with `alpha`'s luma as alpha, the same
/// size) to straight-alpha RGBA8 under `cicp`; `premultiplied` color is
/// divided by alpha.
pub fn convert(
	color: &Planes,
	alpha: Option<&Planes>,
	cicp: Cicp,
	premultiplied: bool,
	rect: PixelRect,
) -> Vec<Rgba8> {
	let converter = Converter::new(color, cicp);
	let alpha = alpha.map(|plane| (plane, Levels::new(plane.depth, plane.cicp.full_range)));
	let hdr = Hdr::new(cicp);
	let (chroma_width, _) = color.chroma_size();
	let cosited = color.chroma_position == VERTICAL || color.chroma_position == COLOCATED;
	let columns: Vec<Tap> = (rect.x..rect.x + rect.width)
		.map(|x| Tap::new(x as usize, color.subsampling.0, cosited, chroma_width))
		.collect();
	let chroma_rows = if color.monochrome { 0 } else { chroma_width };
	let mut chroma = (vec![0.0; chroma_rows], vec![0.0; chroma_rows]);
	let mut row = vec![Rgba([0.0, 0.0, 0.0, 1.0]); rect.width as usize];
	let count = rect.width as usize * rect.height as usize;
	let (mut out, mut linear) = if hdr.is_some() {
		(Vec::new(), Vec::with_capacity(count))
	} else {
		(Vec::with_capacity(count), Vec::new())
	};
	for y in rect.y as usize..rect.y as usize + rect.height as usize {
		converter.row(y, rect.x as usize, &columns, &mut chroma, &mut row);
		if let Some((plane, levels)) = alpha {
			let start = y * plane.width as usize + rect.x as usize;
			if let Some(samples) = plane.luma.get(start..start + row.len()) {
				for (px, &a) in row.iter_mut().zip(samples) {
					px.0[3] = levels.luma(f32::from(a)).clamp(0.0, 1.0);
				}
			}
		}
		match &hdr {
			None => out.extend(row.iter().map(|&px| quantize(px, premultiplied))),
			Some(hdr) if premultiplied => {
				linear.extend(
					row.iter()
						.map(|&px| hdr.linear(unpremultiply(PremulRgba(px.0)))),
				);
			},
			Some(hdr) => linear.extend(row.iter().map(|&px| hdr.linear(px))),
		}
	}
	if hdr.is_some() {
		texture::tonemap(&linear)
	} else {
		out
	}
}

/// A pixel as RGBA8; `premultiplied` color divided by alpha after
/// quantizing, as libavif does.
fn quantize(px: Rgba, premultiplied: bool) -> Rgba8 {
	let [r, g, b, a] = px.0.map(texture::unit8);
	match a {
		255 => Rgba8([r, g, b, a]),
		_ if !premultiplied => Rgba8([r, g, b, a]),
		0 => Rgba8([0; 4]),
		_ => {
			let a32 = u32::from(a);
			let divide = |c: u8| ((u32::from(c) * 255 + a32 / 2) / a32).min(255) as u8;
			Rgba8([divide(r), divide(g), divide(b), a])
		},
	}
}

/// Divides color by alpha (transparent pixels become transparent black).
const fn unpremultiply(PremulRgba([r, g, b, a]): PremulRgba) -> Rgba {
	if a > 0.0 {
		Rgba([(r / a).min(1.0), (g / a).min(1.0), (b / a).min(1.0), a])
	} else {
		Rgba([0.0; 4])
	}
}

/// How sample values map to `0..=1` (luma) and `-0.5..=0.5` (chroma).
#[derive(Clone, Copy, Debug)]
struct Levels {
	/// The luma value of black.
	luma_bias:    f32,
	/// One over the luma value span.
	luma_scale:   f32,
	/// The chroma value of zero.
	chroma_bias:  f32,
	/// One over the chroma value span.
	chroma_scale: f32,
}

impl Levels {
	/// The levels of `depth`-bit samples in full or limited range.
	fn new(depth: u8, full: bool) -> Self {
		let depth = depth.clamp(8, 16);
		let unit = f32::from(1u16 << (depth - 8));
		let max = ((1u32 << depth) - 1) as f32;
		if full {
			Self {
				luma_bias:    0.0,
				luma_scale:   1.0 / max,
				chroma_bias:  128.0 * unit,
				chroma_scale: 1.0 / max,
			}
		} else {
			Self {
				luma_bias:    16.0 * unit,
				luma_scale:   1.0 / (219.0 * unit),
				chroma_bias:  128.0 * unit,
				chroma_scale: 1.0 / (224.0 * unit),
			}
		}
	}

	/// A luma (or identity-matrix) sample as `0..=1`.
	const fn luma(self, sample: f32) -> f32 {
		(sample - self.luma_bias) * self.luma_scale
	}

	/// A chroma sample as `-0.5..=0.5`.
	const fn chroma(self, sample: f32) -> f32 {
		(sample - self.chroma_bias) * self.chroma_scale
	}
}

/// How luma and chroma combine into RGB.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Matrix {
	/// Y′CbCr with the factors from luma coefficients `Kr` and `Kb`.
	Ycbcr {
		/// `2 (1 − Kr)`: Cr into red.
		r_cr: f32,
		/// `2 Kb (1 − Kb) / Kg`: Cb out of green.
		g_cb: f32,
		/// `2 Kr (1 − Kr) / Kg`: Cr out of green.
		g_cr: f32,
		/// `2 (1 − Kb)`: Cb into blue.
		b_cb: f32,
	},
	/// GBR: luma is green, Cb blue, Cr red (matrix 0).
	Identity,
	/// `YCgCo` (matrix 8).
	Ycgco,
	/// Reversible `YCgCo-R` (matrices 16 and 17), lossless integer math on
	/// samples `extra` bits deeper than the RGB they code.
	YcgcoR {
		/// Bits the coding adds: 2 for `YCgCo-Re`, 1 for `YCgCo-Ro`.
		extra: u8,
	},
}

impl Matrix {
	/// The matrix `cicp` signals (BT.601 when unspecified or unsupported).
	fn new(cicp: Cicp) -> Self {
		let (kr, kb) = match cicp.matrix {
			0 => return Self::Identity,
			8 => return Self::Ycgco,
			16 => return Self::YcgcoR { extra: 2 },
			17 => return Self::YcgcoR { extra: 1 },
			1 => (0.2126, 0.0722),
			4 => (0.30, 0.11),
			7 => (0.212, 0.087),
			9 | 10 => (0.2627, 0.0593),
			12 | 13 => luma_coefficients(cicp.primaries)
				.or_else(|| luma_coefficients(BT709))
				.unwrap_or((0.2126, 0.0722)),
			_ => (0.299, 0.114),
		};
		Self::from_coefficients(kr, kb)
	}

	/// The Y′CbCr matrix of luma coefficients `kr` and `kb`.
	const fn from_coefficients(kr: f32, kb: f32) -> Self {
		let kg = 1.0 - kr - kb;
		Self::Ycbcr {
			r_cr: 2.0 * (1.0 - kr),
			g_cb: 2.0 * kb * (1.0 - kb) / kg,
			g_cr: 2.0 * kr * (1.0 - kr) / kg,
			b_cb: 2.0 * (1.0 - kb),
		}
	}

	/// RGB (`0..=1`, unclamped) of the samples `y`, `cb` and `cr` of
	/// `depth` bits.
	fn rgb(self, y: f32, cb: f32, cr: f32, levels: Levels, depth: u8) -> [f32; 3] {
		match self {
			Self::Ycbcr { r_cr, g_cb, g_cr, b_cb } => {
				let (y, cb, cr) = (levels.luma(y), levels.chroma(cb), levels.chroma(cr));
				[y + r_cr * cr, y - g_cb * cb - g_cr * cr, y + b_cb * cb]
			},
			Self::Identity => [levels.luma(cr), levels.luma(y), levels.luma(cb)],
			Self::Ycgco => {
				let (y, cg, co) = (levels.luma(y), levels.chroma(cb), levels.chroma(cr));
				let t = y - cg;
				[t + co, y + cg, t - co]
			},
			Self::YcgcoR { extra } => {
				let half = f32::from(1u16 << depth.clamp(1, 16).saturating_sub(1));
				let (cg, co) = (cb.round() - half, cr.round() - half);
				let t = y.round() - (cg / 2.0).floor();
				let g = t + cg;
				let b = t - (co / 2.0).floor();
				let r = b + co;
				let max = ((1u32 << depth.saturating_sub(extra).clamp(1, 16)) - 1) as f32;
				[r / max, g / max, b / max]
			},
		}
	}
}

/// The luma coefficients `(Kr, Kb)` of colour primaries `code`: the
/// luminance row of their RGB → XYZ matrix.
fn luma_coefficients(code: u16) -> Option<(f32, f32)> {
	let luminance = rgb_to_xyz(code)?.row(1);
	Some((luminance.x as f32, luminance.z as f32))
}

/// Where one output sample reads its chroma: two neighbors and the weight
/// of the far one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tap {
	/// The nearest chroma sample.
	near:   usize,
	/// The other neighbor.
	far:    usize,
	/// The far neighbor's weight.
	weight: f32,
}

impl Tap {
	/// The tap of luma index `i` into `len` chroma samples subsampled by
	/// `shift` (0 or 1), chroma `cosited` with even luma samples or else
	/// centered between them.
	fn new(i: usize, shift: u8, cosited: bool, len: usize) -> Self {
		let last = len.saturating_sub(1);
		if shift == 0 {
			let i = i.min(last);
			return Self { near: i, far: i, weight: 0.0 };
		}
		let near = (i >> 1).min(last);
		let (far, weight) = match (cosited, i & 1 == 1) {
			(false, false) => (near.saturating_sub(1), 0.25),
			(false, true) => ((near + 1).min(last), 0.25),
			(true, false) => (near, 0.0),
			(true, true) => ((near + 1).min(last), 0.5),
		};
		Self { near, far, weight }
	}

	/// The interpolated value of `samples`.
	fn apply(self, samples: &[f32]) -> f32 {
		let near = samples.get(self.near).copied().unwrap_or_default();
		let far = samples.get(self.far).copied().unwrap_or_default();
		near + (far - near) * self.weight
	}
}

/// Converts the rows of one picture.
struct Converter<'a> {
	/// The picture.
	planes:  &'a Planes,
	/// Its matrix.
	matrix:  Matrix,
	/// Its sample levels.
	levels:  Levels,
	/// Whether chroma rows sit on even luma rows rather than between them.
	cosited: bool,
}

impl<'a> Converter<'a> {
	/// A converter of `planes` under `cicp`.
	fn new(planes: &'a Planes, cicp: Cicp) -> Self {
		Self {
			planes,
			matrix: Matrix::new(cicp),
			levels: Levels::new(planes.depth, cicp.full_range),
			cosited: planes.chroma_position == COLOCATED,
		}
	}

	/// Converts luma row `y` from column `x` into `out` (nonlinear RGB in
	/// `0..=1`, opaque), interpolating chroma through `columns` (one tap per
	/// output pixel) and the scratch rows `chroma`.
	fn row(
		&self,
		y: usize,
		x: usize,
		columns: &[Tap],
		chroma: &mut (Vec<f32>, Vec<f32>),
		out: &mut [Rgba],
	) {
		let planes = self.planes;
		let start = y * planes.width as usize + x;
		let luma = planes
			.luma
			.get(start..start + out.len())
			.unwrap_or_default();
		let levels = self.levels;
		if planes.monochrome {
			for (px, &sample) in out.iter_mut().zip(luma) {
				let v = levels.luma(f32::from(sample)).clamp(0.0, 1.0);
				*px = Rgba([v, v, v, 1.0]);
			}
			return;
		}
		let (width, height) = planes.chroma_size();
		let tap = Tap::new(y, planes.subsampling.1, self.cosited, height);
		blend(&planes.cb, width, tap, &mut chroma.0);
		blend(&planes.cr, width, tap, &mut chroma.1);
		for ((px, &sample), column) in out.iter_mut().zip(luma).zip(columns) {
			let (cb, cr) = (column.apply(&chroma.0), column.apply(&chroma.1));
			let rgb = self
				.matrix
				.rgb(f32::from(sample), cb, cr, levels, planes.depth);
			let [r, g, b] = rgb.map(|c| c.clamp(0.0, 1.0));
			*px = Rgba([r, g, b, 1.0]);
		}
	}
}

/// Interpolates the two chroma rows of `tap` (rows `width` wide) into
/// `out`.
fn blend(plane: &[u16], width: usize, tap: Tap, out: &mut [f32]) {
	let row = |i: usize| plane.get(i * width..(i + 1) * width).unwrap_or_default();
	for ((value, &near), &far) in out.iter_mut().zip(row(tap.near)).zip(row(tap.far)) {
		let (near, far) = (f32::from(near), f32::from(far));
		*value = near + (far - near) * tap.weight;
	}
}

/// The way PQ and HLG pictures reach linear BT.709 light.
#[derive(Clone, Copy, Debug)]
struct Hdr {
	/// PQ or HLG.
	transfer: u16,
	/// The primaries → BT.709 matrix, when the primaries differ.
	gamut:    Option<Mat3>,
}

impl Hdr {
	/// The conversion `cicp` calls for: `None` for SDR transfers.
	fn new(cicp: Cicp) -> Option<Self> {
		matches!(cicp.transfer, PQ | HLG)
			.then(|| Self { transfer: cicp.transfer, gamut: gamut(cicp.primaries) })
	}

	/// A nonlinear pixel in linear BT.709 light, 1.0 being diffuse white.
	fn linear(&self, Rgba([r, g, b, a]): Rgba) -> Rgba {
		let rgb = if self.transfer == PQ {
			[r, g, b].map(pq)
		} else {
			hlg([r, g, b])
		};
		let [r, g, b] = match &self.gamut {
			Some(m) => (m * Vec3::from(rgb)).to_array(),
			None => rgb,
		};
		Rgba([r, g, b, a])
	}
}

/// The SMPTE ST 2084 (PQ) EOTF: a signal in `0..=1` to linear light
/// relative to [`REFERENCE_WHITE`].
fn pq(signal: f32) -> f32 {
	const M1: f32 = 2610.0 / 16384.0;
	const M2: f32 = 2523.0 / 4096.0 * 128.0;
	const C1: f32 = 3424.0 / 4096.0;
	const C2: f32 = 2413.0 / 4096.0 * 32.0;
	const C3: f32 = 2392.0 / 4096.0 * 32.0;
	let p = signal.clamp(0.0, 1.0).powf(1.0 / M2);
	let nits = ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1) * 10_000.0;
	nits / REFERENCE_WHITE
}

/// The HLG inverse OETF and the BT.2100 OOTF of a 1000-nit display (system
/// gamma 1.2): a signal to linear light relative to [`REFERENCE_WHITE`].
fn hlg(signal: [f32; 3]) -> [f32; 3] {
	const A: f32 = 0.178_832_77;
	const B: f32 = 0.284_668_92;
	const C: f32 = 0.559_910_7;
	const PEAK: f32 = 1000.0;
	let scene = signal.map(|e| {
		let e = e.clamp(0.0, 1.0);
		if e <= 0.5 {
			e * e / 3.0
		} else {
			(((e - C) / A).exp() + B) / 12.0
		}
	});
	let [r, g, b] = scene;
	let luminance = 0.2627 * r + 0.6780 * g + 0.0593 * b;
	let gain = luminance.max(0.0).powf(0.2) * PEAK / REFERENCE_WHITE;
	scene.map(|c| c * gain)
}

/// The matrix taking linear RGB in colour primaries `code` to BT.709's;
/// `None` when they are BT.709, unspecified or unknown.
fn gamut(code: u16) -> Option<Mat3> {
	if code == BT709 || code == UNSPECIFIED {
		return None;
	}
	let to_xyz = rgb_to_xyz(code)?;
	let bt709 = rgb_to_xyz(BT709)?;
	if bt709.determinant().abs() < 1e-12 {
		return None;
	}
	Some((bt709.inverse() * to_xyz).as_mat3())
}

/// The red, green, blue and white chromaticities `[xr, yr, xg, yg, xb, yb,
/// xw, yw]` of H.273 colour primaries `code`.
const fn chromaticities(code: u16) -> Option<[f64; 8]> {
	const D65: (f64, f64) = (0.3127, 0.3290);
	const C: (f64, f64) = (0.310, 0.316);
	let (rgb, (xw, yw)) = match code {
		1 => ([0.640, 0.330, 0.300, 0.600, 0.150, 0.060], D65),
		4 => ([0.67, 0.33, 0.21, 0.71, 0.14, 0.08], C),
		5 => ([0.64, 0.33, 0.29, 0.60, 0.15, 0.06], D65),
		6 | 7 => ([0.630, 0.340, 0.310, 0.595, 0.155, 0.070], D65),
		8 => ([0.681, 0.319, 0.243, 0.692, 0.145, 0.049], C),
		9 => ([0.708, 0.292, 0.170, 0.797, 0.131, 0.046], D65),
		11 => ([0.680, 0.320, 0.265, 0.690, 0.150, 0.060], (0.314, 0.351)),
		12 => ([0.680, 0.320, 0.265, 0.690, 0.150, 0.060], D65),
		22 => ([0.630, 0.340, 0.295, 0.605, 0.155, 0.077], D65),
		_ => return None,
	};
	let [xr, yr, xg, yg, xb, yb] = rgb;
	Some([xr, yr, xg, yg, xb, yb, xw, yw])
}

/// The linear RGB → CIE XYZ matrix of colour primaries `code`.
fn rgb_to_xyz(code: u16) -> Option<DMat3> {
	let [xr, yr, xg, yg, xb, yb, xw, yw] = chromaticities(code)?;
	let xyz = |x: f64, y: f64| [x / y, 1.0, (1.0 - x - y) / y];
	let ([rx, ry, rz], [gx, gy, gz], [bx, by, bz]) = (xyz(xr, yr), xyz(xg, yg), xyz(xb, yb));
	// The rows above are the primaries' XYZ; store them column-major.
	let primaries =
		DMat3::from_cols_array_2d(&[[rx, gx, bx], [ry, gy, by], [rz, gz, bz]]).transpose();
	if primaries.determinant().abs() < 1e-12 {
		return None;
	}
	let inverse = primaries.inverse();
	let [wx, wy, wz] = xyz(xw, yw);
	let s = inverse * DVec3::new(wx, wy, wz);
	Some(DMat3::from_cols(primaries.x_axis * s.x, primaries.y_axis * s.y, primaries.z_axis * s.z))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A 1 × 1 4:4:4 picture of samples `[y, cb, cr]`.
	fn pixel(depth: u8, samples: [u16; 3], cicp: Cicp) -> Planes {
		Planes {
			width: 1,
			height: 1,
			depth,
			monochrome: false,
			subsampling: (0, 0),
			chroma_position: 0,
			cicp,
			luma: vec![samples[0]],
			cb: vec![samples[1]],
			cr: vec![samples[2]],
		}
	}

	/// Signaling of `matrix` in full or limited range, sRGB otherwise.
	const fn cicp(matrix: u16, full_range: bool) -> Cicp {
		Cicp { primaries: 1, transfer: 13, matrix, full_range }
	}

	/// The RGBA8 of one pixel.
	fn rgba(depth: u8, samples: [u16; 3], cicp: Cicp) -> [u8; 4] {
		let planes = pixel(depth, samples, cicp);
		let out = convert(&planes, None, cicp, false, PixelRect::new(0, 0, 1, 1));
		out[0].0
	}

	#[test]
	fn limited_range_bt601_reaches_black_white_and_primaries() {
		let bt601 = cicp(6, false);
		assert_eq!(rgba(8, [16, 128, 128], bt601), [0, 0, 0, 255]);
		assert_eq!(rgba(8, [235, 128, 128], bt601), [255, 255, 255, 255]);
		// BT.601 red: Y 81, Cb 90, Cr 240 (the textbook studio values).
		let [r, g, b, _] = rgba(8, [81, 90, 240], bt601);
		assert!(r >= 253 && g <= 2 && b <= 2, "{r} {g} {b}");
		// Below black and above white clamp.
		assert_eq!(rgba(8, [0, 128, 128], bt601), [0, 0, 0, 255]);
		assert_eq!(rgba(8, [255, 128, 128], bt601), [255, 255, 255, 255]);
	}

	#[test]
	fn full_range_bt709_matches_the_equations() {
		let bt709 = cicp(1, true);
		assert_eq!(rgba(8, [0, 128, 128], bt709), [0, 0, 0, 255]);
		assert_eq!(rgba(8, [255, 128, 128], bt709), [255, 255, 255, 255]);
		// Y 100, Cb 150, Cr 90: R = Y + 1.5748 Cr', G = Y − 0.1873 Cb' −
		// 0.4681 Cr', B = Y + 1.8556 Cb' (Cb' = 22/255, Cr' = −38/255).
		let y = 100.0 / 255.0;
		let (cb, cr) = (22.0 / 255.0, -38.0 / 255.0);
		let expect = [y + 1.5748 * cr, y - 0.187_324 * cb - 0.468_124 * cr, y + 1.8556 * cb]
			.map(|c: f32| (c * 255.0).round() as u8);
		let [r, g, b, _] = rgba(8, [100, 150, 90], bt709);
		assert_eq!([r, g, b], expect);
	}

	#[test]
	fn ten_bit_samples_scale_by_four() {
		let bt709 = cicp(1, false);
		assert_eq!(rgba(10, [64, 512, 512], bt709), [0, 0, 0, 255]);
		assert_eq!(rgba(10, [940, 512, 512], bt709), [255, 255, 255, 255]);
		// A 10-bit sample four times an 8-bit one is the same color.
		assert_eq!(rgba(10, [400, 600, 360], bt709), rgba(8, [100, 150, 90], bt709));
		let full = cicp(6, true);
		assert_eq!(rgba(10, [1023, 512, 512], full), [255, 255, 255, 255]);
		assert_eq!(rgba(12, [2048, 2048, 2048], full)[..3], [128, 128, 128]);
	}

	#[test]
	fn identity_ycgco_and_unspecified_matrices() {
		// GBR: luma is green, Cb blue, Cr red.
		assert_eq!(rgba(8, [10, 20, 30], cicp(0, true)), [30, 10, 20, 255]);
		assert_eq!(rgba(8, [16, 16, 235], cicp(0, false)), [255, 0, 0, 255]);
		// YCgCo: Y 128, Cg 128 + 64, Co 128: green up, red and blue down.
		let [r, g, b, _] = rgba(8, [128, 192, 128], cicp(8, true));
		assert_eq!([r, g, b], [64, 192, 64]);
		// YCgCo-Re: 10-bit samples code 8-bit RGB losslessly.
		let (red, green, blue) = (200i32, 100i32, 50i32);
		let co = red - blue;
		let t = blue + (co >> 1);
		let cg = green - t;
		let y = t + (cg >> 1);
		let samples = [y, cg + 512, co + 512].map(|s| s as u16);
		assert_eq!(rgba(10, samples, cicp(16, true)), [200, 100, 50, 255]);
		// Unspecified falls back to BT.601.
		assert_eq!(rgba(8, [81, 90, 240], cicp(2, false)), rgba(8, [81, 90, 240], cicp(6, false)));
	}

	#[test]
	fn primaries_derive_the_standard_luma_coefficients() {
		let (kr, kb) = luma_coefficients(1).unwrap();
		assert!((kr - 0.2126).abs() < 1e-3 && (kb - 0.0722).abs() < 1e-3, "{kr} {kb}");
		let (kr, kb) = luma_coefficients(9).unwrap();
		assert!((kr - 0.2627).abs() < 1e-3 && (kb - 0.0593).abs() < 1e-3, "{kr} {kb}");
		assert_eq!(rgba(8, [100, 150, 90], cicp(12, true)), rgba(8, [100, 150, 90], cicp(1, true)));
		// BT.709 to itself is no conversion; BT.2020 red is beyond BT.709's.
		assert!(gamut(1).is_none());
		let m = gamut(9).unwrap();
		assert!((m.x_axis.x - 1.6605).abs() < 1e-3, "{m:?}");
	}

	#[test]
	fn chroma_taps_follow_the_sample_position() {
		// Centered 4:2:0: even luma reads ¾ of its chroma, ¼ of the left.
		assert_eq!(Tap::new(4, 1, false, 4), Tap { near: 2, far: 1, weight: 0.25 });
		assert_eq!(Tap::new(5, 1, false, 4), Tap { near: 2, far: 3, weight: 0.25 });
		// Edges clamp.
		assert_eq!(Tap::new(0, 1, false, 4), Tap { near: 0, far: 0, weight: 0.25 });
		assert_eq!(Tap::new(7, 1, false, 4), Tap { near: 3, far: 3, weight: 0.25 });
		// Co-sited: even luma reads its chroma, odd the midpoint.
		assert_eq!(Tap::new(4, 1, true, 4), Tap { near: 2, far: 2, weight: 0.0 });
		assert_eq!(Tap::new(5, 1, true, 4), Tap { near: 2, far: 3, weight: 0.5 });
		assert_eq!(Tap::new(3, 0, false, 4), Tap { near: 3, far: 3, weight: 0.0 });
	}

	#[test]
	fn subsampled_chroma_interpolates_between_samples() {
		// 4 × 1 luma, 2 × 1 chroma: red-ish then blue-ish chroma.
		let cicp = cicp(1, true);
		let planes = Planes {
			width: 4,
			height: 1,
			subsampling: (1, 1),
			luma: vec![128; 4],
			cb: vec![100, 156],
			cr: vec![156, 100],
			..pixel(8, [0; 3], cicp)
		};
		let out = convert(&planes, None, cicp, false, PixelRect::new(0, 0, 4, 1));
		let reds: Vec<u8> = out.iter().map(|px| px.0[0]).collect();
		// Red falls monotonically across the row, the inner pixels between
		// the outer ones.
		assert!(reds.is_sorted_by(|a, b| a > b), "{reds:?}");
		// A crop converts the same pixels.
		let crop = convert(&planes, None, cicp, false, PixelRect::new(1, 0, 2, 1));
		assert_eq!(crop, out[1..3]);
	}

	#[test]
	fn alpha_planes_and_premultiplication() {
		let cicp = cicp(1, true);
		let color = pixel(8, [128, 128, 128], cicp);
		let mut alpha = pixel(8, [64, 128, 128], cicp);
		alpha.monochrome = true;
		let rect = PixelRect::new(0, 0, 1, 1);
		let straight = convert(&color, Some(&alpha), cicp, false, rect);
		assert_eq!(straight[0].0, [128, 128, 128, 64]);
		let premul = convert(&color, Some(&alpha), cicp, true, rect);
		assert_eq!(premul[0].0, [255, 255, 255, 64]);
		// Limited-range alpha stretches to full.
		alpha.cicp.full_range = false;
		alpha.luma = vec![235];
		assert_eq!(convert(&color, Some(&alpha), cicp, false, rect)[0].0[3], 255);
		alpha.luma = vec![16];
		assert_eq!(convert(&color, Some(&alpha), cicp, true, rect)[0].0, [0, 0, 0, 0]);
	}

	#[test]
	fn pq_and_hlg_are_tone_mapped() {
		// PQ 0.58 is about 203 nits: diffuse white.
		assert!((pq(0.5807) - 1.0).abs() < 0.02, "{}", pq(0.5807));
		assert!(pq(0.0).abs() < 1e-6);
		// HLG's 75% signal is diffuse white on a 1000-nit display.
		let [r, ..] = hlg([0.75; 3]);
		assert!((r - 1.0).abs() < 0.05, "{r}");
		let hdr = Cicp { primaries: 9, transfer: 16, matrix: 9, full_range: true };
		let black = rgba(10, [0, 512, 512], hdr);
		assert_eq!(black, [0, 0, 0, 255]);
		// Brighter signals stay brighter after tone mapping.
		let mid = rgba(10, [500, 512, 512], hdr);
		let high = rgba(10, [900, 512, 512], hdr);
		assert!(mid[0] < high[0] && high[0] > 200, "{mid:?} {high:?}");
	}

	#[test]
	fn grid_tiles_paste_and_clip() {
		let cicp = cicp(1, true);
		let tile = |value: u16| Planes {
			width: 2,
			height: 2,
			subsampling: (1, 1),
			luma: vec![value; 4],
			cb: vec![value],
			cr: vec![value],
			..pixel(8, [0; 3], cicp)
		};
		let mut canvas = Planes::blank(3, 3, &tile(0)).unwrap();
		assert_eq!(canvas.chroma_size(), (2, 2));
		for (i, (x, y)) in [(0, 0), (2, 0), (0, 2), (2, 2)].into_iter().enumerate() {
			canvas.paste(&tile(i as u16 + 1), x, y).unwrap();
		}
		assert_eq!(canvas.luma, [1, 1, 2, 1, 1, 2, 3, 3, 4]);
		assert_eq!(canvas.cb, [1, 2, 3, 4]);
		// Odd offsets would split 4:2:0 chroma; formats must match.
		assert!(canvas.paste(&tile(9), 1, 0).is_err());
		let mut deep = tile(9);
		deep.depth = 10;
		assert!(canvas.paste(&deep, 0, 0).is_err());
	}
}
