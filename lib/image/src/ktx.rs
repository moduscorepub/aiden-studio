//! Khronos textures: KTX 1.1 (`.ktx`, OpenGL format enums, either byte
//! order) and KTX 2.0 (`.ktx2`, Vulkan formats, a data format descriptor
//! and Zstandard, zlib or `BasisLZ` supercompression).
//!
//! Both decode level 0's first array layer, cube face and depth slice:
//! block-compressed formats (S3TC/BC1–BC7, RGTC, BPTC, ETC1/ETC2/EAC, ASTC,
//! UASTC, Basis ETC1S) through [`texture::blocks`] and the codec modules,
//! uncompressed 8/16/32-bit integer, normalized and float layouts and the
//! packed ones through [`texture::plain`]. A `KTXorientation` key whose
//! `T` axis points up (`T=u`) flips the rows top to bottom. PVRTC (an
//! Apple-only legacy format whose patents and hardware support have lapsed)
//! and 64-bit channels are rejected as unsupported.

use std::{borrow::Cow, io::Read};

use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_zlib_with_limit};
use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits,
	decode::admit,
	info::still,
	malformed,
	texture::{self, Block, Plain, Sample, Shape},
};

#[cfg(test)]
mod tests;

/// The KTX 1.1 file identifier.
const KTX1_MAGIC: [u8; 12] = *b"\xABKTX 11\xBB\r\n\x1A\n";
/// The KTX 2.0 file identifier.
const KTX2_MAGIC: [u8; 12] = *b"\xABKTX 20\xBB\r\n\x1A\n";
/// The key/value key stating the texture's axis directions.
const ORIENTATION_KEY: &[u8] = b"KTXorientation\0";
/// ASTC block footprints in the order both OpenGL and Vulkan enumerate them.
const ASTC_SIZES: [(u8, u8); 14] = [
	(4, 4),
	(5, 4),
	(5, 5),
	(6, 5),
	(6, 6),
	(8, 5),
	(8, 6),
	(8, 8),
	(10, 5),
	(10, 6),
	(10, 8),
	(10, 10),
	(12, 10),
	(12, 12),
];
/// Stored components landing in red, green, blue and alpha.
const RGBA: [u8; 4] = [0, 1, 2, 3];
/// Stored components landing in blue, green, red and alpha.
const BGRA: [u8; 4] = [2, 1, 0, 3];

/// How a texture's texels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
	/// Fixed-size compressed blocks.
	Block(Block),
	/// Uncompressed texels and how they show.
	Plain(Plain, Shape),
}

/// Whether `bytes` start with the KTX 1.1 identifier.
pub fn sniff_ktx(bytes: &[u8]) -> bool {
	bytes.starts_with(&KTX1_MAGIC)
}

/// Whether `bytes` start with the KTX 2.0 identifier.
pub fn sniff_ktx2(bytes: &[u8]) -> bool {
	bytes.starts_with(&KTX2_MAGIC)
}

/// The error for data ending early.
fn truncated() -> Error {
	malformed(aiden_i18n::tr!("error.ktx_data_is_truncated"))
}

/// The 32-bit word at `at`, big-endian when `big`.
fn word(bytes: &[u8], at: usize, big: bool) -> Option<u32> {
	let b = *bytes.get(at..)?.first_chunk::<4>()?;
	Some(if big {
		u32::from_be_bytes(b)
	} else {
		u32::from_le_bytes(b)
	})
}

/// The little-endian 64-bit word at `at`.
fn word64(bytes: &[u8], at: usize) -> Option<u64> {
	bytes
		.get(at..)?
		.first_chunk::<8>()
		.map(|b| u64::from_le_bytes(*b))
}

/// `value` as a `usize`.
fn size(value: impl TryInto<usize>) -> Result<usize, Error> {
	value.try_into().map_err(|_| Error::TooLarge)
}

/// The `len` bytes at `offset` of `bytes`.
fn span(bytes: &[u8], offset: u64, len: u64) -> Result<&[u8], Error> {
	let start = size(offset)?;
	let end = start.checked_add(size(len)?).ok_or(Error::TooLarge)?;
	bytes.get(start..end).ok_or_else(truncated)
}

/// Whether key/value data (entries of a length word, `key\0value` and
/// padding to 4 bytes) states rows stored bottom to top (`T=u`).
fn flipped(kvd: &[u8], big: bool) -> bool {
	let mut at = 0usize;
	while let Some(len) = word(kvd, at, big) {
		let Ok(len) = usize::try_from(len) else { break };
		let Some(start) = at.checked_add(4) else {
			break;
		};
		let Some(entry) = start.checked_add(len).and_then(|end| kvd.get(start..end)) else {
			break;
		};
		if let Some(value) = entry.strip_prefix(ORIENTATION_KEY) {
			return value.array_windows().any(|w| w == b"T=u");
		}
		let Some(next) = len
			.checked_next_multiple_of(4)
			.and_then(|len| start.checked_add(len))
		else {
			break;
		};
		at = next;
	}
	false
}

/// Reverses the order of `pixels`' `width`-long rows.
fn flip(pixels: &mut [Rgba8], width: usize) {
	let mut rows = pixels.chunks_exact_mut(width);
	while let (Some(top), Some(bottom)) = (rows.next(), rows.next_back()) {
		top.swap_with_slice(bottom);
	}
}

/// How the uncompressed components of a 1–4 channel layout show.
const fn shape(channels: u8) -> Shape {
	match channels {
		1 => Shape::Gray,
		2 => Shape::Normal,
		_ => Shape::Color,
	}
}

/// `channels` components of `sample` landing in `order`, shown as their
/// count suggests.
const fn components(sample: Sample, order: [u8; 4], channels: u8) -> Layout {
	Layout::Plain(Plain::Components { sample, order, channels }, shape(channels))
}

/// Little-endian `bytes`-byte texels with red, green, blue and alpha
/// `masks`.
const fn masks(bytes: u8, masks: [u32; 4]) -> Layout {
	Layout::Plain(Plain::Masks { bytes, masks }, Shape::Color)
}

/// The bits per stored sample and color type [`Info`] reports for `layout`.
fn describe(layout: Layout) -> (u8, ColorType) {
	let alpha = |alpha: bool, gray: bool| match (gray, alpha) {
		(true, false) => ColorType::Gray,
		(true, true) => ColorType::GrayAlpha,
		(false, false) => ColorType::Rgb,
		(false, true) => ColorType::Rgba,
	};
	match layout {
		Layout::Block(block) => match block {
			Block::Bc1 { alpha: false }
			| Block::Etc1
			| Block::Etc2Rgb
			| Block::Bc5 { .. }
			| Block::EacRg11 { .. } => (8, ColorType::Rgb),
			Block::Bc4 { .. } | Block::EacR11 { .. } => (8, ColorType::Gray),
			Block::Bc6h { .. } => (16, ColorType::Rgb),
			_ => (8, ColorType::Rgba),
		},
		Layout::Plain(plain, shape) => match plain {
			Plain::Components { sample, order, channels } => {
				let depth = match sample {
					Sample::U8 | Sample::S8 => 8,
					Sample::U16 | Sample::S16 | Sample::F16 => 16,
					Sample::U32 | Sample::S32 | Sample::F32 => 32,
				};
				let used = order
					.get(..usize::from(channels))
					.unwrap_or(order.as_slice());
				match shape {
					Shape::Alpha => (depth, ColorType::Gray),
					Shape::Gray => (depth, alpha(used.contains(&3), true)),
					Shape::Color | Shape::Normal => (depth, alpha(used.contains(&3), false)),
				}
			},
			Plain::Masks { masks, .. } => {
				let bits = masks.iter().map(|m| m.count_ones()).max().unwrap_or(8);
				let depth = u8::try_from(bits).unwrap_or(32);
				(depth, alpha(masks[3] != 0, shape == Shape::Gray))
			},
			Plain::Rg11b10Float => (11, ColorType::Rgb),
			Plain::Rgb9e5 => (9, ColorType::Rgb),
		},
	}
}

// ---------------------------------------------------------------------------
// KTX 1.1
// ---------------------------------------------------------------------------

/// OpenGL `GL_UNSIGNED_BYTE`.
const GL_UNSIGNED_BYTE: u32 = 0x1401;
/// OpenGL `GL_BYTE`.
const GL_BYTE: u32 = 0x1400;
/// OpenGL `GL_UNSIGNED_SHORT`.
const GL_UNSIGNED_SHORT: u32 = 0x1403;
/// OpenGL `GL_SHORT`.
const GL_SHORT: u32 = 0x1402;
/// OpenGL `GL_UNSIGNED_INT`.
const GL_UNSIGNED_INT: u32 = 0x1405;
/// OpenGL `GL_INT`.
const GL_INT: u32 = 0x1404;
/// OpenGL `GL_HALF_FLOAT`.
const GL_HALF_FLOAT: u32 = 0x140b;
/// OpenGL ES `GL_HALF_FLOAT_OES`.
const GL_HALF_FLOAT_OES: u32 = 0x8d61;
/// OpenGL `GL_FLOAT`.
const GL_FLOAT: u32 = 0x1406;
/// OpenGL `GL_UNSIGNED_INT_10F_11F_11F_REV`.
const GL_R11F_G11F_B10F: u32 = 0x8c3b;
/// OpenGL `GL_UNSIGNED_INT_5_9_9_9_REV`.
const GL_RGB9_E5: u32 = 0x8c3e;
/// OpenGL `GL_UNSIGNED_INT_24_8` (depth in the high 24 bits).
const GL_UNSIGNED_INT_24_8: u32 = 0x84fa;

/// A parsed KTX 1.1 file.
struct Ktx1<'a> {
	/// How texels are stored.
	layout: Layout,
	/// Width in px.
	width:  u32,
	/// Height in px (1 for a 1D texture).
	height: u32,
	/// Whether rows are stored bottom to top.
	flip:   bool,
	/// Big-endian data: uncompressed texels need swapping in `unit`s.
	big:    bool,
	/// The bytes of one swappable data unit (the `glType`'s size).
	unit:   usize,
	/// Level 0 (from its first image on).
	data:   &'a [u8],
}

/// Parses a KTX 1.1 header, key/value data and level 0's location.
fn parse_ktx(bytes: &[u8]) -> Result<Ktx1<'_>, Error> {
	if !sniff_ktx(bytes) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_ktx_file")));
	}
	let big = match word(bytes, 12, false).ok_or_else(truncated)? {
		0x0403_0201 => false,
		0x0102_0304 => true,
		_ => return Err(malformed(aiden_i18n::tr!("error.invalid_ktx_endianness"))),
	};
	let field = |index: usize| word(bytes, 16 + 4 * index, big).ok_or_else(truncated);
	let (gl_type, gl_format, internal) = (field(0)?, field(2)?, field(3)?);
	let (width, height, faces, kvd_len) = (field(5)?, field(6)?, field(9)?, field(11)?);
	if faces == 0 {
		return Err(malformed(aiden_i18n::tr!("error.ktx_texture_has_no_faces")));
	}
	let (layout, unit) = if gl_type == 0 {
		(Layout::Block(gl_block(internal)?), 1)
	} else {
		gl_plain(gl_format, gl_type)?
	};
	let kvd = span(bytes, 64, u64::from(kvd_len))?;
	let at = 64usize.checked_add(kvd.len()).ok_or(Error::TooLarge)?;
	let image_size = word(bytes, at, big).ok_or_else(truncated)?;
	let start = at.checked_add(4).ok_or(Error::TooLarge)?;
	let data = bytes
		.get(start..)
		.and_then(|data| data.get(..usize::try_from(image_size).ok()?))
		.ok_or_else(truncated)?;
	Ok(Ktx1 { layout, width, height: height.max(1), flip: flipped(kvd, big), big, unit, data })
}

/// The block a compressed `glInternalFormat` names.
fn gl_block(internal: u32) -> Result<Block, Error> {
	Ok(match internal {
		0x83f0 | 0x8c4c => Block::Bc1 { alpha: false },
		0x83f1 | 0x8c4d => Block::Bc1 { alpha: true },
		0x83f2 | 0x8c4e => Block::Bc2,
		0x83f3 | 0x8c4f => Block::Bc3,
		0x8dbb | 0x8c70 => Block::Bc4 { signed: false },
		0x8dbc | 0x8c71 => Block::Bc4 { signed: true },
		0x8dbd => Block::Bc5 { signed: false },
		0x8dbe => Block::Bc5 { signed: true },
		0x8e8c | 0x8e8d => Block::Bc7,
		0x8e8e => Block::Bc6h { signed: true },
		0x8e8f => Block::Bc6h { signed: false },
		0x8d64 => Block::Etc1,
		0x9274 | 0x9275 => Block::Etc2Rgb,
		0x9276 | 0x9277 => Block::Etc2Rgba1,
		0x9278 | 0x9279 => Block::Etc2Rgba,
		0x9270 => Block::EacR11 { signed: false },
		0x9271 => Block::EacR11 { signed: true },
		0x9272 => Block::EacRg11 { signed: false },
		0x9273 => Block::EacRg11 { signed: true },
		0x93b0..=0x93bd | 0x93d0..=0x93dd => {
			let srgb = internal >= 0x93d0;
			let index = size(internal & 0xf)?;
			let &(width, height) = ASTC_SIZES
				.get(index)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.bad_astc")))?;
			Block::Astc { width, height, srgb }
		},
		0x8c00..=0x8c03 | 0x8a54..=0x8a57 | 0x9137 | 0x9138 => {
			return Err(malformed(aiden_i18n::tr!("error.pvrtc_textures_are_not_supported")));
		},
		_ => {
			return Err(malformed(aiden_i18n::tr!(
				"error.unsupported_ktx_compressed_format",
				internal = format!("{:#06x}", internal)
			)));
		},
	})
}

/// The uncompressed layout of `format` texels of `ty` components, and the
/// size of `ty` (the unit a big-endian file swaps).
fn gl_plain(format: u32, ty: u32) -> Result<(Layout, usize), Error> {
	let (count, order, shape) = match format {
		// RED, RED_INTEGER, LUMINANCE, DEPTH_COMPONENT, AIDEN_INDEX,
		// DEPTH_AIDEN
		0x1903 | 0x8d94 | 0x1909 | 0x1902 | 0x1901 | 0x84f9 => (1, RGBA, Shape::Gray),
		0x1906 => (1, [3, 0, 0, 0], Shape::Alpha),
		0x190a => (2, [0, 3, 0, 0], Shape::Gray),
		0x8227 | 0x8228 => (2, RGBA, Shape::Normal),
		0x1907 | 0x8d98 => (3, RGBA, Shape::Color),
		0x80e0 | 0x8d9a => (3, BGRA, Shape::Color),
		0x1908 | 0x8d99 => (4, RGBA, Shape::Color),
		0x80e1 | 0x8d9b => (4, BGRA, Shape::Color),
		_ => {
			return Err(malformed(aiden_i18n::tr!(
				"error.unsupported_ktx_format",
				format = format!("{:#06x}", format)
			)));
		},
	};
	let plain = |sample: Sample| Plain::Components { sample, order, channels: count };
	let (layout, unit) = match ty {
		GL_UNSIGNED_BYTE => (plain(Sample::U8), 1),
		GL_BYTE => (plain(Sample::S8), 1),
		GL_UNSIGNED_SHORT => (plain(Sample::U16), 2),
		GL_SHORT => (plain(Sample::S16), 2),
		GL_UNSIGNED_INT => (plain(Sample::U32), 4),
		GL_INT => (plain(Sample::S32), 4),
		GL_HALF_FLOAT | GL_HALF_FLOAT_OES => (plain(Sample::F16), 2),
		GL_FLOAT => (plain(Sample::F32), 4),
		GL_R11F_G11F_B10F if count == 3 => (Plain::Rg11b10Float, 4),
		GL_RGB9_E5 if count == 3 => (Plain::Rgb9e5, 4),
		_ => {
			let (bytes, packed, fields): (u8, [u32; 4], u8) = match ty {
				0x8032 => (1, [0xe0, 0x1c, 0x03, 0], 3),
				0x8362 => (1, [0x07, 0x38, 0xc0, 0], 3),
				0x8363 => (2, [0xf800, 0x07e0, 0x001f, 0], 3),
				0x8364 => (2, [0x001f, 0x07e0, 0xf800, 0], 3),
				0x8033 => (2, [0xf000, 0x0f00, 0x00f0, 0x000f], 4),
				0x8365 => (2, [0x000f, 0x00f0, 0x0f00, 0xf000], 4),
				0x8034 => (2, [0xf800, 0x07c0, 0x003e, 0x0001], 4),
				0x8366 => (2, [0x001f, 0x03e0, 0x7c00, 0x8000], 4),
				0x8035 => (4, [0xff00_0000, 0x00ff_0000, 0xff00, 0xff], 4),
				0x8367 => (4, [0xff, 0xff00, 0x00ff_0000, 0xff00_0000], 4),
				0x8036 => (4, [0xffc0_0000, 0x003f_f000, 0xffc, 0x3], 4),
				0x8368 => (4, [0x3ff, 0x000f_fc00, 0x3ff0_0000, 0xc000_0000], 4),
				GL_UNSIGNED_INT_24_8 => (4, [0xffff_ff00, 0, 0, 0], 1),
				_ => {
					return Err(malformed(aiden_i18n::tr!(
						"error.unsupported_ktx_type",
						ty = format!("{:#06x}", ty)
					)));
				},
			};
			if fields != count {
				return Err(malformed(aiden_i18n::tr!(
					"error.ktx_packed_type_does_not_match_its_format"
				)));
			}
			let mut rgba = [0; 4];
			for (&mask, &slot) in packed.iter().zip(&order).take(usize::from(count)) {
				if let Some(channel) = rgba.get_mut(usize::from(slot)) {
					*channel = mask;
				}
			}
			(Plain::Masks { bytes, masks: rgba }, usize::from(bytes))
		},
	};
	Ok((Layout::Plain(layout, shape), unit))
}

/// Decodes a KTX 1.1 file's first image.
pub fn decode_ktx(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let ktx = parse_ktx(bytes)?;
	let (width, height) = admit(size(ktx.width)?, size(ktx.height)?, limits)?;
	let mut pixels = match ktx.layout {
		Layout::Block(block) => texture::blocks(block, width, height, ktx.data)?,
		Layout::Plain(plain, shape) => {
			let row = size(width)?
				.checked_mul(plain.bytes())
				.ok_or(Error::TooLarge)?;
			let stride = row.checked_next_multiple_of(4).ok_or(Error::TooLarge)?;
			let data = if ktx.big && ktx.unit > 1 {
				let len = ktx.data.len().min(stride.saturating_mul(size(height)?));
				let mut owned = ktx.data.get(..len).unwrap_or_default().to_vec();
				for unit in owned.chunks_exact_mut(ktx.unit) {
					unit.reverse();
				}
				Cow::Owned(owned)
			} else {
				Cow::Borrowed(ktx.data)
			};
			texture::plain(plain, shape, width, height, stride, &data)?
		},
	};
	if ktx.flip {
		flip(&mut pixels, size(width)?);
	}
	Ok(Bitmap { width, height, pixels })
}

/// Reads a KTX 1.1 file's metadata from its header.
pub fn info_ktx(bytes: &[u8]) -> Result<Info, Error> {
	let ktx = parse_ktx(bytes)?;
	let (depth, color) = describe(ktx.layout);
	Ok(still(Format::Ktx, ktx.width, ktx.height, depth, color))
}

// ---------------------------------------------------------------------------
// KTX 2.0
// ---------------------------------------------------------------------------

/// The DFD color model of UASTC data.
const MODEL_UASTC: u8 = 166;
/// The DFD color model of Basis ETC1S data.
const MODEL_ETC1S: u8 = 163;

/// What a KTX2 file's texels are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
	/// A Vulkan format (or UASTC blocks).
	Layout(Layout),
	/// Basis ETC1S slices (`BasisLZ` supercompressed).
	Etc1s,
}

/// A parsed KTX 2.0 file.
struct Ktx2<'a> {
	/// What texels are.
	kind:         Kind,
	/// Width in px.
	width:        u32,
	/// Height in px (1 for a 1D texture).
	height:       u32,
	/// The supercompression scheme.
	scheme:       u32,
	/// Level 0's (possibly supercompressed) bytes.
	level:        &'a [u8],
	/// Level 0's byte length once decompressed.
	uncompressed: u64,
	/// Supercompression global data.
	sgd:          &'a [u8],
	/// The first descriptor block's channel ids (UASTC and ETC1S).
	channels:     Vec<u8>,
	/// Whether rows are stored bottom to top.
	flip:         bool,
}

/// Parses a KTX 2.0 header, index, descriptor and key/value data.
fn parse_ktx2(bytes: &[u8]) -> Result<Ktx2<'_>, Error> {
	if !sniff_ktx2(bytes) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_ktx2_file")));
	}
	let field = |at: usize| word(bytes, at, false).ok_or_else(truncated);
	let field64 = |at: usize| word64(bytes, at).ok_or_else(truncated);
	let (vk, width, height, scheme) = (field(12)?, field(20)?, field(24)?, field(44)?);
	if field(36)? == 0 {
		return Err(malformed(aiden_i18n::tr!("error.ktx2_texture_has_no_faces")));
	}
	let dfd = span(bytes, field(48)?.into(), field(52)?.into())?;
	let kvd = span(bytes, field(56)?.into(), field(60)?.into())?;
	let sgd = span(bytes, field64(64)?, field64(72)?)?;
	let level = span(bytes, field64(80)?, field64(88)?)?;
	let uncompressed = field64(96)?;
	// The first descriptor block follows the descriptor's total size word.
	let model = dfd.get(12).copied();
	let block_size = dfd
		.get(10..)
		.and_then(<[u8]>::first_chunk::<2>)
		.map_or_default(|b| u16::from_le_bytes(*b));
	let samples = usize::from(block_size.saturating_sub(24) / 16);
	let channels = (0..samples)
		.filter_map(|i| dfd.get(28 + 16 * i + 3).map(|t| t & 0x0f))
		.collect();
	let kind = match (vk, model) {
		(0, Some(MODEL_UASTC)) => Kind::Layout(Layout::Block(Block::Uastc)),
		(0, Some(MODEL_ETC1S)) => Kind::Etc1s,
		(0, _) => {
			return Err(malformed(aiden_i18n::tr!(
				"error.ktx2_vkformat_0_without_uastc_or_etc1s_data"
			)));
		},
		_ => Kind::Layout(vk_layout(vk)?),
	};
	Ok(Ktx2 {
		kind,
		width,
		height: height.max(1),
		scheme,
		level,
		uncompressed,
		sgd,
		channels,
		flip: flipped(kvd, false),
	})
}

/// The layout of a Vulkan format.
fn vk_layout(vk: u32) -> Result<Layout, Error> {
	use Sample::{F16, F32, S8, S16, S32, U8, U16, U32};
	/// 8-bit UNORM, SNORM, USCALED, SSCALED, UINT, SINT, SRGB.
	const BYTES: [Sample; 7] = [U8, S8, U8, S8, U8, S8, U8];
	/// 16-bit UNORM, SNORM, USCALED, SSCALED, UINT, SINT, SFLOAT.
	const SHORTS: [Sample; 7] = [U16, S16, U16, S16, U16, S16, F16];
	/// 32-bit UINT, SINT, SFLOAT.
	const WORDS: [Sample; 3] = [U32, S32, F32];
	let group = |first: u32, samples: &[Sample], order: [u8; 4], channels: u8| -> Result<_, Error> {
		let sample = size(vk - first)
			.ok()
			.and_then(|i| samples.get(i).copied())
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.bad_vkformat")))?;
		Ok(components(sample, order, channels))
	};
	let gray = |layout: Layout| match layout {
		Layout::Plain(plain, _) => Layout::Plain(plain, Shape::Gray),
		block @ Layout::Block(_) => block,
	};
	let astc = |index: u32, srgb: bool| -> Result<_, Error> {
		let &(width, height) = size(index)
			.ok()
			.and_then(|i| ASTC_SIZES.get(i))
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.bad_astc_vkformat")))?;
		Ok(Layout::Block(Block::Astc { width, height, srgb }))
	};
	let block = |block: Block| -> Result<_, Error> { Ok(Layout::Block(block)) };
	match vk {
		1 => Ok(masks(1, [0xf0, 0x0f, 0, 0])),
		2 => Ok(masks(2, [0xf000, 0x0f00, 0x00f0, 0x000f])),
		3 => Ok(masks(2, [0x00f0, 0x0f00, 0xf000, 0x000f])),
		4 => Ok(masks(2, [0xf800, 0x07e0, 0x001f, 0])),
		5 => Ok(masks(2, [0x001f, 0x07e0, 0xf800, 0])),
		6 => Ok(masks(2, [0xf800, 0x07c0, 0x003e, 0x0001])),
		7 => Ok(masks(2, [0x003e, 0x07c0, 0xf800, 0x0001])),
		8 => Ok(masks(2, [0x7c00, 0x03e0, 0x001f, 0x8000])),
		9..=15 => group(9, &BYTES, RGBA, 1),
		16..=22 => group(16, &BYTES, RGBA, 2),
		23..=29 => group(23, &BYTES, RGBA, 3),
		30..=36 => group(30, &BYTES, BGRA, 3),
		37..=43 => group(37, &BYTES, RGBA, 4),
		44..=50 => group(44, &BYTES, BGRA, 4),
		// A8B8G8R8 packs: red in the low (first) byte.
		51..=57 => group(51, &BYTES, RGBA, 4),
		58..=63 => Ok(masks(4, [0x3ff0_0000, 0x000f_fc00, 0x3ff, 0xc000_0000])),
		64..=69 => Ok(masks(4, [0x3ff, 0x000f_fc00, 0x3ff0_0000, 0xc000_0000])),
		70..=76 => group(70, &SHORTS, RGBA, 1),
		77..=83 => group(77, &SHORTS, RGBA, 2),
		84..=90 => group(84, &SHORTS, RGBA, 3),
		91..=97 => group(91, &SHORTS, RGBA, 4),
		98..=100 => group(98, &WORDS, RGBA, 1),
		101..=103 => group(101, &WORDS, RGBA, 2),
		104..=106 => group(104, &WORDS, RGBA, 3),
		107..=109 => group(107, &WORDS, RGBA, 4),
		122 => Ok(Layout::Plain(Plain::Rg11b10Float, Shape::Color)),
		123 => Ok(Layout::Plain(Plain::Rgb9e5, Shape::Color)),
		124 => Ok(components(U16, RGBA, 1)),
		125 => Ok(gray(masks(4, [0x00ff_ffff, 0, 0, 0]))),
		126 => Ok(components(F32, RGBA, 1)),
		127 => Ok(components(U8, RGBA, 1)),
		131 | 132 => block(Block::Bc1 { alpha: false }),
		133 | 134 => block(Block::Bc1 { alpha: true }),
		135 | 136 => block(Block::Bc2),
		137 | 138 => block(Block::Bc3),
		139 => block(Block::Bc4 { signed: false }),
		140 => block(Block::Bc4 { signed: true }),
		141 => block(Block::Bc5 { signed: false }),
		142 => block(Block::Bc5 { signed: true }),
		143 => block(Block::Bc6h { signed: false }),
		144 => block(Block::Bc6h { signed: true }),
		145 | 146 => block(Block::Bc7),
		147 | 148 => block(Block::Etc2Rgb),
		149 | 150 => block(Block::Etc2Rgba1),
		151 | 152 => block(Block::Etc2Rgba),
		153 => block(Block::EacR11 { signed: false }),
		154 => block(Block::EacR11 { signed: true }),
		155 => block(Block::EacRg11 { signed: false }),
		156 => block(Block::EacRg11 { signed: true }),
		157..=184 => astc((vk - 157) / 2, (vk - 157) % 2 == 1),
		1_000_066_000..=1_000_066_013 => astc(vk - 1_000_066_000, false),
		1_000_054_000..=1_000_054_007 => {
			Err(malformed(aiden_i18n::tr!("error.pvrtc_textures_are_not_supported")))
		},
		1_000_340_000 => Ok(masks(2, [0x0f00, 0x00f0, 0x000f, 0xf000])),
		1_000_340_001 => Ok(masks(2, [0x000f, 0x00f0, 0x0f00, 0xf000])),
		1_000_470_000 => Ok(masks(2, [0x001f, 0x03e0, 0x7c00, 0x8000])),
		1_000_470_001 => Ok(Layout::Plain(
			Plain::Components { sample: U8, order: [3, 0, 0, 0], channels: 1 },
			Shape::Alpha,
		)),
		_ => {
			Err(malformed(aiden_i18n::tr!("error.unsupported_ktx2_vkformat", vk = vk.to_string())))
		},
	}
}

/// The first `need` bytes of level 0, decompressed.
fn level_data<'a>(ktx: &Ktx2<'a>, need: usize) -> Result<Cow<'a, [u8]>, Error> {
	let need64 = u64::try_from(need).map_err(|_| Error::TooLarge)?;
	if (ktx.scheme == 2 || ktx.scheme == 3) && ktx.uncompressed < need64 {
		return Err(malformed(aiden_i18n::tr!("error.ktx2_level_is_smaller_than_its_image")));
	}
	let data = match ktx.scheme {
		0 => return Ok(Cow::Borrowed(ktx.level)),
		2 => {
			let mut decoder = ruzstd::decoding::StreamingDecoder::new(ktx.level).map_err(|e| {
				malformed(aiden_i18n::tr!("error.ktx2_zstandard_data", e = e.to_string()))
			})?;
			let mut out = Vec::new();
			decoder
				.by_ref()
				.take(need64)
				.read_to_end(&mut out)
				.map_err(|e| {
					malformed(aiden_i18n::tr!("error.ktx2_zstandard_data", e = e.to_string()))
				})?;
			out
		},
		3 => match decompress_to_vec_zlib_with_limit(ktx.level, need) {
			Ok(out) => out,
			Err(e) if e.status == TINFLStatus::HasMoreOutput => e.output,
			Err(e) => {
				return Err(malformed(aiden_i18n::tr!("error.ktx2_zlib_data", e = e.to_string())));
			},
		},
		1 => {
			return Err(malformed(aiden_i18n::tr!(
				"error.ktx2_basislz_supercompression_of_non_etc1s_data"
			)));
		},
		other => {
			return Err(malformed(aiden_i18n::tr!(
				"error.unknown_ktx2_supercompression",
				other = other.to_string()
			)));
		},
	};
	if data.len() < need {
		return Err(truncated());
	}
	Ok(Cow::Owned(data))
}

/// Decodes a KTX 2.0 file's first image.
pub fn decode_ktx2(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let ktx = parse_ktx2(bytes)?;
	let (width, height) = admit(size(ktx.width)?, size(ktx.height)?, limits)?;
	let mut pixels = match ktx.kind {
		Kind::Etc1s => {
			if ktx.scheme != 1 {
				return Err(malformed(aiden_i18n::tr!(
					"error.ktx2_etc1s_data_without_basislz_supercompression"
				)));
			}
			crate::basis::ktx2_etc1s(ktx.sgd, ktx.level, width, height)?
		},
		Kind::Layout(Layout::Block(block)) => {
			let need = block.size(width, height).ok_or(Error::TooLarge)?;
			texture::blocks(block, width, height, &level_data(&ktx, need)?)?
		},
		Kind::Layout(Layout::Plain(plain, shape)) => {
			let row = size(width)?
				.checked_mul(plain.bytes())
				.ok_or(Error::TooLarge)?;
			let need = row.checked_mul(size(height)?).ok_or(Error::TooLarge)?;
			let data = level_data(&ktx, need)?;
			texture::plain(plain, shape, width, height, row, &data)?
		},
	};
	if ktx.flip {
		flip(&mut pixels, size(width)?);
	}
	Ok(Bitmap { width, height, pixels })
}

/// Reads a KTX 2.0 file's metadata from its header and descriptor.
pub fn info_ktx2(bytes: &[u8]) -> Result<Info, Error> {
	let ktx = parse_ktx2(bytes)?;
	let first = ktx.channels.first().copied();
	let color = match ktx.kind {
		Kind::Etc1s if ktx.channels.contains(&15) => ColorType::Rgba,
		Kind::Etc1s if ktx.channels == [3] => ColorType::Gray,
		Kind::Etc1s => ColorType::Rgb,
		Kind::Layout(Layout::Block(Block::Uastc)) => match first {
			Some(3) => ColorType::Rgba,
			Some(4) => ColorType::Gray,
			Some(5) => ColorType::GrayAlpha,
			_ => ColorType::Rgb,
		},
		Kind::Layout(layout) => {
			let (depth, color) = describe(layout);
			return Ok(still(Format::Ktx2, ktx.width, ktx.height, depth, color));
		},
	};
	Ok(still(Format::Ktx2, ktx.width, ktx.height, 8, color))
}
