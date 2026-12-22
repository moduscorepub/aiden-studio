//! What GPU texture containers (DDS, KTX, KTX2, Basis) hold, decoded to
//! straight RGBA8: block-compressed payloads ([`Block`]) tiled into an
//! image, uncompressed texel layouts ([`Plain`]), and high-dynamic-range
//! texels tone-mapped to sRGB ([`tonemap`]).
//!
//! Channels come out as a GPU samples them, then [`Shape`] turns what the
//! texture means into something that looks right as a picture: one red
//! channel shows as gray, two channels (BC5, EAC RG11: normal maps) get the
//! normal's Z rebuilt into blue, and alpha-only texels show as gray at that
//! opacity. Color stored as UNORM or sRGB passes through as is: a model's
//! material decides how it reads its texture.

use aiden_color::{Rgba, Rgba8, linear_to_srgb};

use crate::{Error, malformed};

/// A block-compressed encoding: fixed-size blocks each covering a footprint
/// of texels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
	/// BC1 (DXT1): RGB, with punch-through alpha when `alpha` (the
	/// three-color mode's fourth entry is transparent black, else opaque).
	Bc1 { alpha: bool },
	/// BC2 (DXT2/3): BC1 color plus explicit 4-bit alpha.
	Bc2,
	/// BC3 (DXT4/5): BC1 color plus interpolated alpha.
	Bc3,
	/// BC4 (ATI1): one channel.
	Bc4 { signed: bool },
	/// BC5 (ATI2): two channels.
	Bc5 { signed: bool },
	/// BC6H: half-float RGB.
	Bc6h { signed: bool },
	/// BC7: RGBA in eight modes.
	Bc7,
	/// ETC1 RGB.
	Etc1,
	/// ETC2 RGB.
	Etc2Rgb,
	/// ETC2 RGB with punch-through alpha.
	Etc2Rgba1,
	/// ETC2 RGB with an EAC alpha block before it.
	Etc2Rgba,
	/// EAC R11: one channel.
	EacR11 { signed: bool },
	/// EAC RG11: two channels.
	EacRg11 { signed: bool },
	/// ASTC (LDR) with a `width × height` footprint (4×4 to 12×12).
	Astc { width: u8, height: u8, srgb: bool },
	/// Basis Universal UASTC (LDR, 4×4).
	Uastc,
}

impl Block {
	/// The texels one block covers, `(width, height)`.
	pub const fn footprint(self) -> (usize, usize) {
		match self {
			Self::Astc { width, height, .. } => (width as usize, height as usize),
			_ => (4, 4),
		}
	}

	/// Bytes per block.
	pub const fn bytes(self) -> usize {
		match self {
			Self::Bc1 { .. }
			| Self::Bc4 { .. }
			| Self::Etc1
			| Self::Etc2Rgb
			| Self::Etc2Rgba1
			| Self::EacR11 { .. } => 8,
			_ => 16,
		}
	}

	/// Bytes of a `width × height` image (`None` beyond the address space).
	pub fn size(self, width: u32, height: u32) -> Option<usize> {
		let (bw, bh) = self.footprint();
		(width as usize)
			.div_ceil(bw)
			.checked_mul((height as usize).div_ceil(bh))?
			.checked_mul(self.bytes())
	}

	/// How the decoded channels show as a picture.
	const fn shape(self) -> Shape {
		match self {
			Self::Bc4 { .. } | Self::EacR11 { .. } => Shape::Gray,
			Self::Bc5 { .. } | Self::EacRg11 { .. } => Shape::Normal,
			_ => Shape::Color,
		}
	}
}

/// How decoded channels show as a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
	/// As sampled.
	Color,
	/// Red (or luminance) repeated into green and blue; alpha kept.
	Gray,
	/// Alpha repeated into the color channels (`a, a, a, a`), so an alpha-only
	/// mask reads the same through any channel.
	Alpha,
	/// Red and green as a tangent-space normal's X and Y, with Z rebuilt into
	/// blue (`√(1 − x² − y²)`).
	Normal,
}

/// The type of one stored component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
	/// 8-bit unsigned (normalized or integer).
	U8,
	/// 8-bit signed (normalized or integer).
	S8,
	/// 16-bit unsigned little-endian (normalized or integer).
	U16,
	/// 16-bit signed little-endian (normalized or integer).
	S16,
	/// 32-bit unsigned little-endian (normalized or integer).
	U32,
	/// 32-bit signed little-endian (normalized or integer).
	S32,
	/// IEEE half float, linear light.
	F16,
	/// IEEE single float, linear light.
	F32,
}

impl Sample {
	/// Bytes per component.
	const fn bytes(self) -> usize {
		match self {
			Self::U8 | Self::S8 => 1,
			Self::U16 | Self::S16 | Self::F16 => 2,
			Self::U32 | Self::S32 | Self::F32 => 4,
		}
	}
}

/// An uncompressed texel layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plain {
	/// `channels` (1–4) components of `sample` per texel; stored component
	/// `i` lands in output channel `order[i]` (0 red, 1 green, 2 blue,
	/// 3 alpha, anything else is skipped). Absent color channels read 0,
	/// absent alpha opaque.
	Components { sample: Sample, order: [u8; 4], channels: u8 },
	/// Little-endian texels of `bytes` (1–4) bytes with red, green, blue and
	/// alpha bit masks (zero: the channel is absent).
	Masks { bytes: u8, masks: [u32; 4] },
	/// Packed unsigned floats: red 11 bits (low), green 11, blue 10.
	Rg11b10Float,
	/// Shared-exponent floats: 9-bit red (low), green and blue mantissas and a
	/// 5-bit exponent.
	Rgb9e5,
}

impl Plain {
	/// Bytes per texel.
	pub const fn bytes(self) -> usize {
		match self {
			Self::Components { sample, channels, .. } => sample.bytes() * channels as usize,
			Self::Masks { bytes, .. } => bytes as usize,
			Self::Rg11b10Float | Self::Rgb9e5 => 4,
		}
	}

	/// Whether texels hold linear-light floats (tone-mapped to show).
	const fn is_float(self) -> bool {
		match self {
			Self::Components { sample, .. } => matches!(sample, Sample::F16 | Sample::F32),
			Self::Masks { .. } => false,
			Self::Rg11b10Float | Self::Rgb9e5 => true,
		}
	}
}

/// Decodes a `width × height` image of `block`s (rows of blocks, left to
/// right, top to bottom) from the start of `data`. The size must already be
/// admitted against the caller's limits.
pub fn blocks(block: Block, width: u32, height: u32, data: &[u8]) -> Result<Vec<Rgba8>, Error> {
	let size = block.size(width, height).ok_or(Error::TooLarge)?;
	let data = data
		.get(..size)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.texture_data_is_truncated")))?;
	let (w, h) = (width as usize, height as usize);
	let len = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let footprint = block.footprint();
	if let Block::Bc6h { signed } = block {
		let mut linear = vec![Rgba::default(); len];
		tile::<16, 16, _>(&mut linear, w, footprint, data, |b, t| crate::bcn::bc6h(b, signed, t));
		return Ok(tonemap(&linear));
	}
	let mut pixels = vec![Rgba8::TRANSPARENT; len];
	let out = &mut pixels;
	match block {
		Block::Bc1 { alpha } => tile::<8, 16, _>(out, w, footprint, data, |b, t| {
			crate::bcn::bc1(b, alpha, t);
		}),
		Block::Bc2 => tile::<16, 16, _>(out, w, footprint, data, crate::bcn::bc2),
		Block::Bc3 => tile::<16, 16, _>(out, w, footprint, data, crate::bcn::bc3),
		Block::Bc4 { signed } => {
			tile::<8, 16, _>(out, w, footprint, data, |b, t| crate::bcn::bc4(b, signed, t));
		},
		Block::Bc5 { signed } => {
			tile::<16, 16, _>(out, w, footprint, data, |b, t| crate::bcn::bc5(b, signed, t));
		},
		Block::Bc7 => tile::<16, 16, _>(out, w, footprint, data, crate::bcn::bc7),
		Block::Etc1 => tile::<8, 16, _>(out, w, footprint, data, crate::etc::etc1),
		Block::Etc2Rgb => tile::<8, 16, _>(out, w, footprint, data, crate::etc::etc2_rgb),
		Block::Etc2Rgba1 => tile::<8, 16, _>(out, w, footprint, data, crate::etc::etc2_rgba1),
		Block::Etc2Rgba => tile::<16, 16, _>(out, w, footprint, data, crate::etc::etc2_rgba),
		Block::EacR11 { signed } => {
			tile::<8, 16, _>(out, w, footprint, data, |b, t| crate::etc::eac_r11(b, signed, t));
		},
		Block::EacRg11 { signed } => {
			tile::<16, 16, _>(out, w, footprint, data, |b, t| crate::etc::eac_rg11(b, signed, t));
		},
		Block::Astc { width: bw, height: bh, srgb } => {
			let n = footprint.0 * footprint.1;
			if !(4..=12).contains(&bw) || !(4..=12).contains(&bh) {
				return Err(malformed(aiden_i18n::tr!(
					"error.invalid_astc_block_size",
					bw = bw.to_string(),
					bh = bh.to_string()
				)));
			}
			tile::<16, 144, _>(out, w, footprint, data, |b, t| {
				crate::astc::decode(b, bw, bh, srgb, &mut t[..n]);
			});
		},
		Block::Uastc => tile::<16, 16, _>(out, w, footprint, data, crate::basis::uastc),
		Block::Bc6h { .. } => {},
	}
	present(block.shape(), &mut pixels);
	Ok(pixels)
}

/// Decodes every block of `data` (exactly the image's blocks, `B` bytes
/// each) into `out`, a `width`-wide image, clipping blocks at its right and
/// bottom edges. `P` is the largest footprint's texel count.
fn tile<const B: usize, const P: usize, T: Copy + Default>(
	out: &mut [T],
	width: usize,
	(bw, bh): (usize, usize),
	data: &[u8],
	mut decode: impl FnMut(&[u8; B], &mut [T; P]),
) {
	let across = width.div_ceil(bw);
	let height = out.len() / width;
	let mut texels = [T::default(); P];
	for (index, block) in data.as_chunks::<B>().0.iter().enumerate() {
		let (x, y) = (index % across * bw, index / across * bh);
		if y >= height {
			break;
		}
		decode(block, &mut texels);
		let cols = bw.min(width - x);
		for row in 0..bh.min(height - y) {
			let at = (y + row) * width + x;
			out[at..at + cols].copy_from_slice(&texels[row * bw..row * bw + cols]);
		}
	}
}

/// Decodes a `width × height` image of `layout` texels whose rows start
/// `stride` bytes apart (at least a row's texels) from the start of `data`.
/// The size must already be admitted against the caller's limits.
pub fn plain(
	layout: Plain,
	shape: Shape,
	width: u32,
	height: u32,
	stride: usize,
	data: &[u8],
) -> Result<Vec<Rgba8>, Error> {
	let (w, h) = (width as usize, height as usize);
	let texel = layout.bytes();
	let row = w.checked_mul(texel).ok_or(Error::TooLarge)?;
	if texel == 0 || texel > 16 || stride < row {
		return Err(malformed(aiden_i18n::tr!("error.invalid_texel_layout")));
	}
	let size = stride
		.checked_mul(
			h.checked_sub(1)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")))?,
		)
		.and_then(|size| size.checked_add(row))
		.ok_or(Error::TooLarge)?;
	let data = data
		.get(..size)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.texture_data_is_truncated")))?;
	let len = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let rows = (0..h).map(|y| &data[y * stride..y * stride + row]);
	if layout.is_float() {
		let mut linear = Vec::with_capacity(len);
		for row in rows {
			linear.extend(row.chunks_exact(texel).map(|t| float_texel(layout, t)));
		}
		let mut pixels = tonemap(&linear);
		present(shape, &mut pixels);
		return Ok(pixels);
	}
	let mut pixels = Vec::with_capacity(len);
	match layout {
		Plain::Components { sample, order, channels } => {
			let size = sample.bytes();
			for row in rows {
				pixels.extend(row.chunks_exact(texel).map(|t| {
					let mut px = [0, 0, 0, 255];
					for (component, &slot) in t.chunks_exact(size).zip(&order[..channels as usize]) {
						if let Some(channel) = px.get_mut(usize::from(slot)) {
							*channel = unorm_component(sample, component);
						}
					}
					Rgba8(px)
				}));
			}
		},
		Plain::Masks { masks, .. } => {
			let fields = masks.map(Field::new);
			for row in rows {
				pixels.extend(row.chunks_exact(texel).map(|t| {
					let value = t
						.iter()
						.rev()
						.fold(0u32, |value, &byte| (value << 8) | u32::from(byte));
					let [r, g, b, a] = fields.map(|field| field.read(value));
					Rgba8([r.unwrap_or(0), g.unwrap_or(0), b.unwrap_or(0), a.unwrap_or(255)])
				}));
			}
		},
		Plain::Rg11b10Float | Plain::Rgb9e5 => {},
	}
	present(shape, &mut pixels);
	Ok(pixels)
}

/// One bit field of a masked texel.
#[derive(Clone, Copy)]
struct Field {
	mask:  u32,
	shift: u32,
	/// The field's largest value (0 when absent).
	max:   u64,
}

impl Field {
	const fn new(mask: u32) -> Self {
		let shift = if mask == 0 { 0 } else { mask.trailing_zeros() };
		let max = (mask >> shift) as u64;
		Self { mask, shift, max }
	}

	/// The field of `value` scaled to 8 bits, `None` when absent.
	#[expect(clippy::cast_possible_truncation, reason = "at most 255")]
	const fn read(self, value: u32) -> Option<u8> {
		if self.max == 0 {
			return None;
		}
		let field = ((value & self.mask) >> self.shift) as u64;
		Some(((field * 255 + self.max / 2) / self.max) as u8)
	}
}

/// One integer component as an 8-bit unsigned normalized value (signed
/// components map `-1..=1` onto `0..=255`).
#[expect(
	clippy::cast_possible_truncation,
	clippy::cast_possible_wrap,
	clippy::cast_precision_loss,
	reason = "bit reinterpretation, 8-bit output"
)]
fn unorm_component(sample: Sample, bytes: &[u8]) -> u8 {
	let word = |n: usize| {
		bytes
			.iter()
			.take(n)
			.rev()
			.fold(0u32, |value, &byte| (value << 8) | u32::from(byte))
	};
	match sample {
		Sample::U8 => bytes.first().copied().unwrap_or(0),
		Sample::S8 => snorm8(f32::from((word(1) as u8 as i8).max(-127)) / 127.0),
		Sample::U16 => unorm16(word(2) as u16),
		Sample::S16 => snorm8(f32::from((word(2) as u16 as i16).max(-32767)) / 32767.0),
		Sample::U32 => (word(4) >> 24) as u8,
		Sample::S32 => snorm8((word(4) as i32).max(-i32::MAX) as f32 / i32::MAX as f32),
		Sample::F16 | Sample::F32 => 0,
	}
}

/// A float texel of `layout` as linear `[r, g, b, a]`.
fn float_texel(layout: Plain, bytes: &[u8]) -> Rgba {
	let word = bytes
		.iter()
		.take(4)
		.rev()
		.fold(0u32, |value, &byte| (value << 8) | u32::from(byte));
	match layout {
		Plain::Components { sample, order, channels } => {
			let mut px = Rgba([0.0, 0.0, 0.0, 1.0]);
			let size = sample.bytes();
			for (c, &slot) in bytes.chunks_exact(size).zip(&order[..channels as usize]) {
				let value = match *c {
					[a, b] => half(u16::from_le_bytes([a, b])),
					[a, b, c, d] => f32::from_le_bytes([a, b, c, d]),
					_ => 0.0,
				};
				if let Some(channel) = px.0.get_mut(usize::from(slot)) {
					*channel = value;
				}
			}
			px
		},
		Plain::Rg11b10Float => Rgba([
			small_float(word & 0x7ff, 6),
			small_float((word >> 11) & 0x7ff, 6),
			small_float(word >> 22, 5),
			1.0,
		]),
		Plain::Rgb9e5 => {
			let exponent = (word >> 27).cast_signed() - 15 - 9;
			let scale = 2f32.powi(exponent);
			Rgba([
				f32_from(word & 0x1ff) * scale,
				f32_from((word >> 9) & 0x1ff) * scale,
				f32_from((word >> 18) & 0x1ff) * scale,
				1.0,
			])
		},
		Plain::Masks { .. } => Rgba([0.0, 0.0, 0.0, 1.0]),
	}
}

/// A small integer as `f32` (exact below 2²⁴).
#[expect(clippy::cast_precision_loss, reason = "callers pass at most 24 bits")]
const fn f32_from(value: u32) -> f32 {
	value as f32
}

/// An unsigned float with a 5-bit exponent and `mantissa` bits (the packed
/// 11- and 10-bit floats of `B10G11R11`).
fn small_float(bits: u32, mantissa: u32) -> f32 {
	let exponent = (bits >> mantissa).cast_signed();
	let fraction = f32_from(bits & ((1 << mantissa) - 1)) / f32_from(1 << mantissa);
	match exponent {
		0 => fraction * 2f32.powi(-14),
		31 => 0.0,
		_ => (1.0 + fraction) * 2f32.powi(exponent - 15),
	}
}

/// An IEEE half float's value (infinities and NaN as 0, so they cannot
/// poison tone mapping).
pub fn half(bits: u16) -> f32 {
	let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
	let exponent = i32::from((bits >> 10) & 0x1f);
	let fraction = f32::from(bits & 0x3ff) / 1024.0;
	sign
		* match exponent {
			0 => fraction * 2f32.powi(-14),
			31 => 0.0,
			_ => (1.0 + fraction) * 2f32.powi(exponent - 15),
		}
}

/// A signed normalized value (`-1..=1`) as 8 bits: `-1 → 0`, `0 → 128`,
/// `1 → 255`.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=255")]
pub fn snorm8(value: f32) -> u8 {
	((value.clamp(-1.0, 1.0) + 1.0) * 127.5).round() as u8
}

/// A 16-bit unsigned normalized value as 8 bits, rounded.
#[expect(clippy::cast_possible_truncation, reason = "at most 255")]
pub const fn unorm16(value: u16) -> u8 {
	((value as u32 * 255 + 32767) / 65535) as u8
}

/// A `0..=1` value as 8 bits, rounded and clamped (NaN → 0).
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped to 0..=255")]
pub fn unit8(value: f32) -> u8 {
	if value.is_nan() {
		0
	} else {
		(value.clamp(0.0, 1.0) * 255.0).round() as u8
	}
}

/// Applies `shape` to decoded pixels.
fn present(shape: Shape, pixels: &mut [Rgba8]) {
	match shape {
		Shape::Color => {},
		Shape::Gray => {
			for px in pixels {
				px.0 = [px.0[0], px.0[0], px.0[0], px.0[3]];
			}
		},
		Shape::Alpha => {
			for px in pixels {
				px.0 = [px.0[3]; 4];
			}
		},
		Shape::Normal => {
			for px in pixels {
				let x = f32::from(px.0[0]) / 127.5 - 1.0;
				let y = f32::from(px.0[1]) / 127.5 - 1.0;
				let z = (1.0 - x.mul_add(x, y * y)).max(0.0).sqrt();
				px.0[2] = snorm8(z);
				px.0[3] = 255;
			}
		},
	}
}

/// Entries in the linear → sRGB lookup [`tonemap`] encodes through.
const ENCODE: u32 = 1 << 14;

/// Linear-light `[r, g, b, a]` texels (straight alpha `0..=1`) → sRGB RGBA8.
///
/// Light is compressed by extended Reinhard on luminance,
/// `L' = L (1 + L / W²) / (1 + L)`, with the white point `W` at the image's
/// 99.5th luminance percentile (never below 1). Images within `0..=1` pass
/// unchanged (`W = 1` makes the curve the identity); brighter ones keep
/// their mid-tones while the brightest highlights roll off to white rather
/// than every value above 1 clipping. Negative, infinite and NaN channels
/// read 0.
pub fn tonemap(texels: &[Rgba]) -> Vec<Rgba8> {
	let white = white_point(texels);
	let inverse = 1.0 / (white * white);
	let top = f32_from(ENCODE - 1);
	let encode: Vec<u8> = (0..ENCODE)
		.map(|i| unit8(linear_to_srgb(f32_from(i) / top)))
		.collect();
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "clamped to the table"
	)]
	let lookup = |c: f32| encode[(c.clamp(0.0, 1.0) * top).round() as usize];
	texels
		.iter()
		.map(|texel| {
			let [r, g, b, a] = texel.0;
			let [r, g, b] = [r, g, b].map(finite);
			let l = luminance(r, g, b);
			let k = if l > 0.0 {
				l.mul_add(inverse, 1.0) / (1.0 + l)
			} else {
				1.0
			};
			Rgba8([lookup(r * k), lookup(g * k), lookup(b * k), unit8(a)])
		})
		.collect()
}

/// A channel with negative, infinite and NaN values read as 0.
const fn finite(value: f32) -> f32 {
	if value.is_finite() && value > 0.0 {
		value
	} else {
		0.0
	}
}

/// Rec. 709 relative luminance of linear RGB.
fn luminance(r: f32, g: f32, b: f32) -> f32 {
	0.0722f32.mul_add(b, 0.2126f32.mul_add(r, 0.7152 * g))
}

/// Histogram bins per doubling of luminance in [`white_point`].
const BINS_PER_STOP: f32 = 16.0;
/// The darkest stop the histogram tracks (`2⁻¹⁶`); the brightest is `2¹⁶`.
const LOWEST_STOP: f32 = -16.0;
/// Histogram bins in [`white_point`].
const BINS: u32 = 512;

/// The tone-mapping white: the 99.5th percentile of the lit texels'
/// luminance by a log₂ histogram, at least 1 and at most the brightest
/// texel.
fn white_point(texels: &[Rgba]) -> f32 {
	let mut histogram = [0usize; BINS as usize];
	let (mut lit, mut brightest) = (0usize, 0f32);
	for texel in texels {
		let [r, g, b, _] = texel.0;
		let l = luminance(finite(r), finite(g), finite(b));
		if l <= 0.0 {
			continue;
		}
		brightest = brightest.max(l);
		lit += 1;
		#[expect(
			clippy::cast_possible_truncation,
			clippy::cast_sign_loss,
			reason = "clamped to the bins"
		)]
		let bin = ((l.log2() - LOWEST_STOP) * BINS_PER_STOP).clamp(0.0, f32_from(BINS - 1)) as usize;
		histogram[bin] += 1;
	}
	if brightest <= 1.0 {
		return 1.0;
	}
	let target = lit - lit / 200;
	let mut seen = 0;
	for (bin, &count) in (1..).zip(&histogram) {
		seen += count;
		if seen >= target {
			let top = f32_from(bin) / BINS_PER_STOP + LOWEST_STOP;
			return top.exp2().clamp(1.0, brightest);
		}
	}
	brightest
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plain_components_reorder_and_default() {
		let bgr = Plain::Components { sample: Sample::U8, order: [2, 1, 0, 9], channels: 3 };
		let pixels = plain(bgr, Shape::Color, 2, 1, 6, &[1, 2, 3, 4, 5, 6]).unwrap();
		assert_eq!(pixels, [Rgba8([3, 2, 1, 255]), Rgba8([6, 5, 4, 255])]);
		let r16 = Plain::Components { sample: Sample::U16, order: [0; 4], channels: 1 };
		let pixels = plain(r16, Shape::Gray, 1, 2, 4, &[0xff, 0xff, 0, 0, 0x00, 0x80]).unwrap();
		assert_eq!(pixels, [Rgba8([255, 255, 255, 255]), Rgba8([128, 128, 128, 255])]);
		let s8 = Plain::Components { sample: Sample::S8, order: [0, 1, 9, 9], channels: 2 };
		let pixels = plain(s8, Shape::Normal, 1, 1, 2, &[0, 0]).unwrap();
		assert_eq!(pixels, [Rgba8([128, 128, 255, 255])]);
	}

	#[test]
	fn plain_masks_scale_fields() {
		// R5G6B5 white and pure green; A4L4 via masks.
		let rgb565 = Plain::Masks { bytes: 2, masks: [0xf800, 0x07e0, 0x001f, 0] };
		let pixels = plain(rgb565, Shape::Color, 2, 1, 4, &[0xff, 0xff, 0xe0, 0x07]).unwrap();
		assert_eq!(pixels, [Rgba8([255, 255, 255, 255]), Rgba8([0, 255, 0, 255])]);
		let a4l4 = Plain::Masks { bytes: 1, masks: [0x0f, 0, 0, 0xf0] };
		let pixels = plain(a4l4, Shape::Gray, 1, 1, 1, &[0x8f]).unwrap();
		assert_eq!(pixels, [Rgba8([255, 255, 255, 136])]);
	}

	#[test]
	fn plain_floats_tonemap() {
		let rgba16f =
			Plain::Components { sample: Sample::F16, order: [0, 1, 2, 3], channels: 4 };
		// 1.0 = 0x3c00, 0.5 = 0x3800, 0 = 0.
		let texel = [0x00, 0x3c, 0x00, 0x38, 0, 0, 0x00, 0x3c];
		let pixels = plain(rgba16f, Shape::Color, 1, 1, 8, &texel).unwrap();
		assert_eq!(pixels, [Rgba8([255, 188, 0, 255])]);
		// Shared exponent: 1.0 = mantissa 256 at exponent 16 (2^(16-15-9) · 256).
		let one = 256 | (16 << 27);
		let pixels = plain(Plain::Rgb9e5, Shape::Color, 1, 1, 4, &u32::to_le_bytes(one)).unwrap();
		assert_eq!(pixels, [Rgba8([255, 0, 0, 255])]);
		// B10G11R11: 1.0 in red is exponent 15, mantissa 0.
		let bits = 15 << 6;
		let pixels = plain(Plain::Rg11b10Float, Shape::Color, 1, 1, 4, &u32::to_le_bytes(bits));
		assert_eq!(pixels.unwrap(), [Rgba8([255, 0, 0, 255])]);
	}

	#[test]
	fn plain_honors_stride_and_truncation() {
		let r8 = Plain::Components { sample: Sample::U8, order: [0; 4], channels: 1 };
		let pixels = plain(r8, Shape::Color, 1, 2, 4, &[7, 0, 0, 0, 9]).unwrap();
		assert_eq!(pixels, [Rgba8([7, 0, 0, 255]), Rgba8([9, 0, 0, 255])]);
		assert!(plain(r8, Shape::Color, 1, 2, 4, &[7, 0, 0, 0]).is_err());
		assert!(plain(r8, Shape::Color, 2, 1, 1, &[7, 7]).is_err());
	}

	#[test]
	fn tonemap_keeps_ldr_and_rolls_off_highlights() {
		let ldr = tonemap(&[Rgba([1.0, 0.5, 0.0, 1.0]), Rgba([f32::NAN, -1.0, f32::INFINITY, 0.5])]);
		assert_eq!(ldr, [Rgba8([255, 188, 0, 255]), Rgba8([0, 0, 0, 128])]);
		let mut hdr = vec![Rgba([0.18, 0.18, 0.18, 1.0]); 999];
		hdr.push(Rgba([100.0, 100.0, 100.0, 1.0]));
		let mapped = tonemap(&hdr);
		// Mid-gray stays close to its unmapped sRGB value (118), the
		// highlight maps to white.
		assert!((110..=118).contains(&mapped[0].0[0]), "{:?}", mapped[0]);
		assert_eq!(mapped[999], Rgba8([255, 255, 255, 255]));
	}

	#[test]
	fn half_floats() {
		assert_eq!(half(0x3c00), 1.0);
		assert_eq!(half(0xc000), -2.0);
		assert_eq!(half(0x0001), 2f32.powi(-24));
		assert_eq!(half(0x7c00), 0.0);
	}

	#[test]
	fn block_sizes() {
		assert_eq!(Block::Bc1 { alpha: false }.size(5, 5), Some(32));
		assert_eq!(Block::Astc { width: 12, height: 10, srgb: false }.size(13, 10), Some(32));
		assert!(blocks(Block::Bc7, 4, 4, &[0; 15]).is_err());
	}
}
