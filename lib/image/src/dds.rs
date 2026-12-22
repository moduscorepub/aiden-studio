//! DDS (`DirectDraw` Surface) textures.
//!
//! The 124-byte header with legacy pixel
//! formats (`FourCC` block compressions DXT1–DXT5, ATI1/ATI2, BC4U/S,
//! BC5U/S, RXGB, the numeric D3DFMT codes 36 and 110–117, packed
//! `RGBG`/`GRGB`/`YUY2`/`UYVY`; RGB, luminance, alpha, bump (du/dv) and
//! 8-bit palette bit-mask layouts at 8–32 bits per texel) and the `DX10`
//! extension (DXGI formats: every BC1–BC7 and ASTC variant, 8/16/32-bit
//! unsigned, signed and float RGBA, packed 10/11/9e5/5-6-5/5-5-5-1/4-4-4-4
//! layouts and the packed and planar YUV formats). The image is the first
//! mip level of the first array element, cube face or depth slice: the
//! data right after the headers. Header pitch and size fields are not
//! trusted; row sizes come from the width. DXT2/DXT4 and premultiplied
//! DX10 images are un-premultiplied, NVIDIA's swizzled DXT5 normal maps
//! (`DDPF_NORMAL`) and Doom 3's RXGB are unswizzled.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits,
	decode::admit,
	info::still,
	malformed,
	texture::{self, Block, Plain, Sample, Shape},
};

/// The file magic.
const MAGIC: &[u8; 4] = b"DDS ";
/// Bytes of the magic and the header.
const HEADER: usize = 128;
/// Bytes of the `DX10` extension header.
const DX10_HEADER: usize = 20;

/// `DDPF_ALPHAPIXELS`: the alpha mask is valid.
const ALPHAPIXELS: u32 = 0x1;
/// `DDPF_ALPHA`: alpha-only texels.
const ALPHA: u32 = 0x2;
/// `DDPF_FOURCC`: the `FourCC` names the format.
const FOURCC: u32 = 0x4;
/// `DDPF_PALETTEINDEXED8`: 8-bit palette indices.
const PAL8: u32 = 0x20;
/// `DDPF_RGB`: the masks are red, green and blue.
const RGB: u32 = 0x40;
/// `DDPF_YUV`: the masks are luma and chroma.
const YUV: u32 = 0x200;
/// `DDPF_LUMINANCE`: the red mask is luminance.
const LUMINANCE: u32 = 0x2_0000;
/// `DDPF_BUMPLUMINANCE`: signed du/dv with unsigned luminance.
const BUMPLUMINANCE: u32 = 0x4_0000;
/// `DDPF_BUMPDUDV`: signed du/dv texels.
const BUMPDUDV: u32 = 0x8_0000;
/// NVIDIA's `DDPF_NORMAL`: a tangent-space normal map.
const NORMAL: u32 = 0x8000_0000;

/// `D3D10_RESOURCE_DIMENSION_TEXTURE1D`.
const TEXTURE1D: u32 = 2;

/// RGBA component order.
const RGBA: [u8; 4] = [0, 1, 2, 3];
/// BGRA component order.
const BGRA: [u8; 4] = [2, 1, 0, 3];
/// BGR with a skipped fourth component.
const BGRX: [u8; 4] = [2, 1, 0, 4];
/// One alpha component.
const A: [u8; 4] = [3, 4, 4, 4];
/// One component, then a skipped one.
const RX: [u8; 4] = [0, 4, 4, 4];

/// How the texels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
	/// Compressed blocks.
	Blocks(Block),
	/// Uncompressed texels.
	Plain(Plain, Shape),
	/// Signed bump-map masks over `bytes`-byte texels: red and green are
	/// signed, blue too unless it is `luminance`, alpha unsigned.
	Bump { bytes: u8, masks: [u32; 4], luminance: bool },
	/// 8-bit indices into the 256-entry RGBA palette after the header
	/// (alpha read when `alpha`).
	Palette { alpha: bool },
	/// Two texels per pair of 4 samples of `size` bytes: two lumas (or
	/// greens) at `first` and `second` and two shared chromas (or red and
	/// blue) at `u` and `v`; `rgb` when they are already RGB.
	Pair { size: u8, first: u8, second: u8, u: u8, v: u8, rgb: bool },
	/// 4:4:4 YUV: `AYUV`, `Y410` or `Y416`.
	Yuv444(Yuv444),
	/// 4:2:0 planar YUV (NV12, P010, P016) of `size`-byte samples.
	Planar { size: u8 },
	/// `R10G10B10_XR_BIAS_A2`: extended-range color with 2-bit alpha.
	XrBias,
}

/// A packed 4:4:4 YUV layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Yuv444 {
	/// Bytes V, U, Y, A.
	Ayuv,
	/// 10-bit U, Y, V and 2-bit alpha in 32 bits.
	Y410,
	/// 16-bit U, Y, V, A.
	Y416,
}

/// A fix applied after decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fix {
	/// None.
	None,
	/// Premultiplied alpha → straight.
	Unpremultiply,
	/// Alpha is meaningless: make it opaque.
	Opaque,
	/// RXGB: red is stored in alpha.
	Rxgb,
	/// NVIDIA's DXT5 normal map: X in alpha, Y in green, Z rebuilt.
	SwizzledNormal,
}

/// A recognized texel format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
	/// Storage.
	kind:  Kind,
	/// Stored bits per sample (for metadata).
	depth: u8,
	/// Stored channels (for metadata).
	color: ColorType,
	/// Post-processing.
	fix:   Fix,
}

impl Layout {
	/// A layout without post-processing.
	const fn new(kind: Kind, depth: u8, color: ColorType) -> Self {
		Self { kind, depth, color, fix: Fix::None }
	}

	/// This layout with `fix`.
	const fn with(self, fix: Fix) -> Self {
		Self { fix, ..self }
	}
}

/// What the headers say.
#[derive(Debug)]
struct Header {
	/// Width in px.
	width:  u32,
	/// Height in px.
	height: u32,
	/// The texel format.
	layout: Layout,
	/// Offset of the first image's data.
	offset: usize,
}

/// The little-endian `u32` at `at`.
fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
	b.get(at..)
		.and_then(<[u8]>::first_chunk)
		.map(|&s| u32::from_le_bytes(s))
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_dds_header_is_truncated")))
}

/// Whether `bytes` start like a DDS file: the `DDS ` magic followed by a
/// plausible header size (at least one NUL byte in the 32-bit size word, so
/// plain text starting with `"DDS "` does not match).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(MAGIC) && bytes.get(4..8).is_some_and(|size| size.contains(&0))
}

/// Reads the headers.
fn header(bytes: &[u8]) -> Result<Header, Error> {
	if !bytes.starts_with(MAGIC) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_dds_file")));
	}
	if bytes.len() < HEADER {
		return Err(malformed(aiden_i18n::tr!("error.the_dds_header_is_truncated")));
	}
	let height = u32_at(bytes, 12)?;
	let width = u32_at(bytes, 16)?;
	let flags = u32_at(bytes, 80)?;
	let fourcc = u32_at(bytes, 84)?;
	let explicit = flags & (RGB | LUMINANCE | ALPHA | BUMPDUDV | BUMPLUMINANCE | YUV | PAL8) != 0;
	if flags & FOURCC != 0 || (fourcc != 0 && !explicit) {
		if &fourcc.to_le_bytes() == b"DX10" {
			return dx10(bytes, width, height);
		}
		let layout = legacy_fourcc(fourcc, flags).ok_or_else(|| {
			malformed(aiden_i18n::tr!("error.unsupported_dds_fourcc", detail = show(fourcc)))
		})?;
		return Ok(Header { width, height, layout, offset: HEADER });
	}
	let layout = masks(bytes, flags)?;
	let offset = if matches!(layout.kind, Kind::Palette { .. }) {
		HEADER + 1024
	} else {
		HEADER
	};
	Ok(Header { width, height, layout, offset })
}

/// A `FourCC` as text when printable, else as a number.
fn show(fourcc: u32) -> String {
	let bytes = fourcc.to_le_bytes();
	if bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
		format!("\"{}\"", String::from_utf8_lossy(&bytes))
	} else {
		fourcc.to_string()
	}
}

/// Reads the `DX10` extension header.
fn dx10(bytes: &[u8], width: u32, height: u32) -> Result<Header, Error> {
	let format = u32_at(bytes, HEADER)?;
	let dimension = u32_at(bytes, HEADER + 4)?;
	let alpha_mode = u32_at(bytes, HEADER + 16)? & 7;
	let layout = dxgi(format).ok_or_else(|| {
		malformed(aiden_i18n::tr!("error.unsupported_dxgi_format", format = format.to_string()))
	})?;
	let layout = match (alpha_mode, layout.fix) {
		(2, Fix::None) => layout.with(Fix::Unpremultiply),
		(3, Fix::None) => layout.with(Fix::Opaque),
		_ => layout,
	};
	// 1D textures may state no height.
	let height = if height == 0 && dimension == TEXTURE1D {
		1
	} else {
		height
	};
	Ok(Header { width, height, layout, offset: HEADER + DX10_HEADER })
}

/// Uncompressed components.
const fn comp(sample: Sample, order: [u8; 4], channels: u8, shape: Shape) -> Kind {
	Kind::Plain(Plain::Components { sample, order, channels }, shape)
}

/// Texels described by bit masks.
const fn mask(bytes: u8, masks: [u32; 4], shape: Shape) -> Kind {
	Kind::Plain(Plain::Masks { bytes, masks }, shape)
}

/// A block-compressed layout.
const fn blocks(block: Block, depth: u8, color: ColorType) -> Layout {
	Layout::new(Kind::Blocks(block), depth, color)
}

/// The layout of a legacy `FourCC`.
const fn legacy_fourcc(fourcc: u32, flags: u32) -> Option<Layout> {
	use ColorType::{Gray, Rgb, Rgba};
	use Sample::{F16, F32, S8, S16, U16};
	use Shape::{Color, Normal};
	Some(match &fourcc.to_le_bytes() {
		b"DXT1" => blocks(Block::Bc1 { alpha: true }, 8, Rgba),
		b"DXT2" => blocks(Block::Bc2, 8, Rgba).with(Fix::Unpremultiply),
		b"DXT3" => blocks(Block::Bc2, 8, Rgba),
		b"DXT4" => blocks(Block::Bc3, 8, Rgba).with(Fix::Unpremultiply),
		b"DXT5" if flags & NORMAL != 0 => blocks(Block::Bc3, 8, Rgb).with(Fix::SwizzledNormal),
		b"DXT5" => blocks(Block::Bc3, 8, Rgba),
		b"RXGB" => blocks(Block::Bc3, 8, Rgb).with(Fix::Rxgb),
		b"ATI1" | b"BC4U" => blocks(Block::Bc4 { signed: false }, 8, Gray),
		b"BC4S" => blocks(Block::Bc4 { signed: true }, 8, Gray),
		b"ATI2" | b"BC5U" => blocks(Block::Bc5 { signed: false }, 8, Rgb),
		b"BC5S" => blocks(Block::Bc5 { signed: true }, 8, Rgb),
		b"RGBG" => Layout::new(pair_rgb([1, 3, 0, 2]), 8, Rgb),
		b"GRGB" => Layout::new(pair_rgb([0, 2, 1, 3]), 8, Rgb),
		b"YUY2" => Layout::new(pair_yuv(1, [0, 2, 1, 3]), 8, ColorType::YCbCr),
		b"UYVY" => Layout::new(pair_yuv(1, [1, 3, 0, 2]), 8, ColorType::YCbCr),
		_ => match fourcc {
			36 => Layout::new(comp(U16, RGBA, 4, Color), 16, Rgba),
			110 => Layout::new(comp(S16, RGBA, 4, Color), 16, Rgba),
			111 => Layout::new(comp(F16, RGBA, 1, Shape::Gray), 16, Gray),
			112 => Layout::new(comp(F16, RGBA, 2, Normal), 16, Rgb),
			113 => Layout::new(comp(F16, RGBA, 4, Color), 16, Rgba),
			114 => Layout::new(comp(F32, RGBA, 1, Shape::Gray), 32, Gray),
			115 => Layout::new(comp(F32, RGBA, 2, Normal), 32, Rgb),
			116 => Layout::new(comp(F32, RGBA, 4, Color), 32, Rgba),
			117 => Layout::new(comp(S8, RGBA, 2, Normal), 8, Rgb),
			_ => return None,
		},
	})
}

/// Packed RGB pairs with greens at `[first, second]` and red and blue at
/// `[u, v]` of 4 bytes.
const fn pair_rgb([first, second, u, v]: [u8; 4]) -> Kind {
	Kind::Pair { size: 1, first, second, u, v, rgb: true }
}

/// Packed 4:2:2 YUV pairs of `size`-byte samples with lumas at
/// `[first, second]` and chromas at `[u, v]`.
const fn pair_yuv(size: u8, [first, second, u, v]: [u8; 4]) -> Kind {
	Kind::Pair { size, first, second, u, v, rgb: false }
}

/// The layout of a DXGI format.
fn dxgi(format: u32) -> Option<Layout> {
	use ColorType::{Gray, GrayAlpha, Rgb, Rgba, YCbCr};
	use Sample::{F16, F32, S8, S16, S32, U8, U16, U32};
	use Shape::{Alpha, Color, Normal};
	let gray = Shape::Gray;
	Some(match format {
		1 | 2 => Layout::new(comp(F32, RGBA, 4, Color), 32, Rgba),
		3 => Layout::new(comp(U32, RGBA, 4, Color), 32, Rgba),
		4 => Layout::new(comp(S32, RGBA, 4, Color), 32, Rgba),
		5 | 6 => Layout::new(comp(F32, RGBA, 3, Color), 32, Rgb),
		7 => Layout::new(comp(U32, RGBA, 3, Color), 32, Rgb),
		8 => Layout::new(comp(S32, RGBA, 3, Color), 32, Rgb),
		10 => Layout::new(comp(F16, RGBA, 4, Color), 16, Rgba),
		9 | 11 | 12 => Layout::new(comp(U16, RGBA, 4, Color), 16, Rgba),
		13 | 14 => Layout::new(comp(S16, RGBA, 4, Color), 16, Rgba),
		15 | 16 => Layout::new(comp(F32, RGBA, 2, Normal), 32, Rgb),
		17 => Layout::new(comp(U32, RGBA, 2, Normal), 32, Rgb),
		18 => Layout::new(comp(S32, RGBA, 2, Normal), 32, Rgb),
		// 32-bit float depth, then aiden and padding.
		19..=21 => Layout::new(comp(F32, RX, 2, gray), 32, Gray),
		23..=25 => Layout::new(mask(4, [0x3ff, 0xf_fc00, 0x3ff0_0000, 0xc000_0000], Color), 10, Rgba),
		26 => Layout::new(Kind::Plain(Plain::Rg11b10Float, Color), 11, Rgb),
		27..=30 => Layout::new(comp(U8, RGBA, 4, Color), 8, Rgba),
		31 | 32 => Layout::new(comp(S8, RGBA, 4, Color), 8, Rgba),
		34 => Layout::new(comp(F16, RGBA, 2, Normal), 16, Rgb),
		33 | 35 | 36 => Layout::new(comp(U16, RGBA, 2, Normal), 16, Rgb),
		37 | 38 => Layout::new(comp(S16, RGBA, 2, Normal), 16, Rgb),
		39..=41 => Layout::new(comp(F32, RGBA, 1, gray), 32, Gray),
		42 => Layout::new(comp(U32, RGBA, 1, gray), 32, Gray),
		43 => Layout::new(comp(S32, RGBA, 1, gray), 32, Gray),
		44..=46 => Layout::new(mask(4, [0xff_ffff, 0, 0, 0], gray), 24, Gray),
		47 => Layout::new(mask(4, [0xff00_0000, 0, 0, 0], gray), 8, Gray),
		48..=50 => Layout::new(comp(U8, RGBA, 2, Normal), 8, Rgb),
		51 | 52 => Layout::new(comp(S8, RGBA, 2, Normal), 8, Rgb),
		54 => Layout::new(comp(F16, RGBA, 1, gray), 16, Gray),
		53 | 55..=57 => Layout::new(comp(U16, RGBA, 1, gray), 16, Gray),
		58 | 59 => Layout::new(comp(S16, RGBA, 1, gray), 16, Gray),
		60..=62 => Layout::new(comp(U8, RGBA, 1, gray), 8, Gray),
		63 | 64 => Layout::new(comp(S8, RGBA, 1, gray), 8, Gray),
		65 => Layout::new(comp(U8, A, 1, Alpha), 8, GrayAlpha),
		67 => Layout::new(Kind::Plain(Plain::Rgb9e5, Color), 9, Rgb),
		68 => Layout::new(pair_rgb([1, 3, 0, 2]), 8, Rgb),
		69 => Layout::new(pair_rgb([0, 2, 1, 3]), 8, Rgb),
		70..=72 => blocks(Block::Bc1 { alpha: true }, 8, Rgba),
		73..=75 => blocks(Block::Bc2, 8, Rgba),
		76..=78 => blocks(Block::Bc3, 8, Rgba),
		79 | 80 => blocks(Block::Bc4 { signed: false }, 8, Gray),
		81 => blocks(Block::Bc4 { signed: true }, 8, Gray),
		82 | 83 => blocks(Block::Bc5 { signed: false }, 8, Rgb),
		84 => blocks(Block::Bc5 { signed: true }, 8, Rgb),
		85 => Layout::new(mask(2, [0xf800, 0x7e0, 0x1f, 0], Color), 6, Rgb),
		86 => Layout::new(mask(2, [0x7c00, 0x3e0, 0x1f, 0x8000], Color), 5, Rgba),
		87 | 90 | 91 => Layout::new(comp(U8, BGRA, 4, Color), 8, Rgba),
		88 | 92 | 93 => Layout::new(comp(U8, BGRX, 4, Color), 8, Rgb),
		89 => Layout::new(Kind::XrBias, 10, Rgba),
		94 | 95 => blocks(Block::Bc6h { signed: false }, 16, Rgb),
		96 => blocks(Block::Bc6h { signed: true }, 16, Rgb),
		97..=99 => blocks(Block::Bc7, 8, Rgba),
		100 => Layout::new(Kind::Yuv444(Yuv444::Ayuv), 8, YCbCr),
		101 => Layout::new(Kind::Yuv444(Yuv444::Y410), 10, YCbCr),
		102 => Layout::new(Kind::Yuv444(Yuv444::Y416), 16, YCbCr),
		103 => Layout::new(Kind::Planar { size: 1 }, 8, YCbCr),
		104 => Layout::new(Kind::Planar { size: 2 }, 10, YCbCr),
		105 => Layout::new(Kind::Planar { size: 2 }, 16, YCbCr),
		107 => Layout::new(pair_yuv(1, [0, 2, 1, 3]), 8, YCbCr),
		108 => Layout::new(pair_yuv(2, [0, 2, 1, 3]), 10, YCbCr),
		109 => Layout::new(pair_yuv(2, [0, 2, 1, 3]), 16, YCbCr),
		115 => Layout::new(mask(2, [0xf00, 0xf0, 0xf, 0xf000], Color), 4, Rgba),
		// ASTC 4×4 … 12×12, each as TYPELESS, UNORM, UNORM_SRGB.
		133..=187 => {
			let footprints = [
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
			let index = format - 133;
			let &(width, height) = footprints.get(index as usize / 4)?;
			if index % 4 == 3 {
				return None;
			}
			let srgb = index % 4 == 2;
			blocks(Block::Astc { width, height, srgb }, 8, Rgba)
		},
		191 => Layout::new(mask(2, [0xf000, 0xf00, 0xf0, 0xf], Color), 4, Rgba),
		_ => return None,
	})
}

/// The layout of a legacy bit-mask pixel format.
fn masks(bytes: &[u8], flags: u32) -> Result<Layout, Error> {
	let bits = u32_at(bytes, 88)?;
	let [r, g, b, a] = [92, 96, 100, 104].map(|at| u32_at(bytes, at).unwrap_or(0));
	let size = match bits {
		8 | 16 | 24 | 32 => (bits / 8) as u8,
		_ => {
			return Err(malformed(aiden_i18n::tr!(
				"error.unsupported_dds_bit_count",
				bits = bits.to_string()
			)));
		},
	};
	let depth = |m: u32| m.count_ones().clamp(1, 32) as u8;
	let alpha = if flags & (ALPHAPIXELS | ALPHA) != 0 {
		a
	} else {
		0
	};
	if flags & PAL8 != 0 {
		if size != 1 {
			return Err(malformed(aiden_i18n::tr!(
				"error.dds_palette_images_must_have_8_bit_indices"
			)));
		}
		let alpha = flags & ALPHAPIXELS != 0;
		return Ok(Layout::new(Kind::Palette { alpha }, 8, ColorType::Indexed));
	}
	if flags & (BUMPDUDV | BUMPLUMINANCE) != 0 {
		let luminance = flags & BUMPLUMINANCE != 0;
		let kind = Kind::Bump { bytes: size, masks: [r, g, b, a], luminance };
		let color = if a == 0 {
			ColorType::Rgb
		} else {
			ColorType::Rgba
		};
		return Ok(Layout::new(kind, depth(r.max(g)), color));
	}
	if flags & LUMINANCE != 0 {
		let color = if alpha == 0 {
			ColorType::Gray
		} else {
			ColorType::GrayAlpha
		};
		return Ok(Layout::new(mask(size, [r, 0, 0, alpha], Shape::Gray), depth(r), color));
	}
	if flags & RGB != 0 || r | g | b != 0 {
		// Some writers leave the masks of plain BGR(A) texels empty.
		let (r, g, b) = match (r | g | b, size) {
			(0, 3 | 4) => (0xff_0000, 0xff00, 0xff),
			_ => (r, g, b),
		};
		let alpha = match (alpha, a, size) {
			(0, 0, 4) if flags & ALPHAPIXELS != 0 => 0xff00_0000,
			_ => alpha,
		};
		if r | g | b == 0 {
			return Err(malformed(aiden_i18n::tr!(
				"error.the_dds_pixel_format_has_no_channel_masks"
			)));
		}
		let color = if alpha == 0 {
			ColorType::Rgb
		} else {
			ColorType::Rgba
		};
		let kind = mask(size, [r, g, b, alpha], Shape::Color);
		return Ok(Layout::new(kind, depth(r.max(g).max(b)), color));
	}
	if flags & ALPHA != 0 && a != 0 {
		return Ok(Layout::new(
			mask(size, [0, 0, 0, a], Shape::Alpha),
			depth(a),
			ColorType::GrayAlpha,
		));
	}
	Err(malformed(aiden_i18n::tr!("error.unsupported_dds_pixel_format")))
}

/// Decodes the first image of a DDS file.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = header(bytes)?;
	let (width, height) = admit(header.width as usize, header.height as usize, limits)?;
	let data = bytes
		.get(header.offset..)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.dds_data_is_truncated")))?;
	let w = width as usize;
	let mut pixels = match header.layout.kind {
		Kind::Blocks(block) => texture::blocks(block, width, height, data)?,
		Kind::Plain(layout, shape) => {
			let stride = w.checked_mul(layout.bytes()).ok_or(Error::TooLarge)?;
			texture::plain(layout, shape, width, height, stride, data)?
		},
		Kind::Bump { bytes: size, masks, luminance } => {
			bump(data, w, height, size, masks, luminance)?
		},
		Kind::Palette { alpha } => palette(bytes, data, w, height, alpha)?,
		Kind::Pair { size, first, second, u, v, rgb } => {
			pair(data, w, height, size, [first, second, u, v], rgb)?
		},
		Kind::Yuv444(layout) => yuv444(data, w, height, layout)?,
		Kind::Planar { size } => planar(data, w, height, size)?,
		Kind::XrBias => xr_bias(data, w, height)?,
	};
	fix(header.layout.fix, &mut pixels);
	Ok(Bitmap { width, height, pixels })
}

/// A DDS file's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = header(bytes)?;
	let Layout { depth, color, .. } = header.layout;
	Ok(still(Format::Dds, header.width, header.height, depth, color))
}

/// The first `len` bytes of `data`, or an error when it is shorter.
fn take(data: &[u8], len: Option<usize>) -> Result<&[u8], Error> {
	let len = len.ok_or(Error::TooLarge)?;
	data
		.get(..len)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.dds_data_is_truncated")))
}

/// The little-endian unsigned integer in `bytes` (at most 4).
fn word(bytes: &[u8]) -> u32 {
	bytes
		.iter()
		.take(4)
		.rev()
		.fold(0, |value, &byte| (value << 8) | u32::from(byte))
}

/// Decodes bump-map (du/dv) texels.
fn bump(
	data: &[u8],
	width: usize,
	height: u32,
	size: u8,
	masks: [u32; 4],
	luminance: bool,
) -> Result<Vec<Rgba8>, Error> {
	let size = usize::from(size);
	let len = width.checked_mul(height as usize);
	let data = take(data, len.and_then(|len| len.checked_mul(size)))?;
	let fields = masks.map(|m| (m, m.lowest_one().unwrap_or(0), m.count_ones()));
	let signed = [true, true, !luminance, false];
	// Two signed channels are a normal map's X and Y.
	let normal = masks[2] == 0 && masks[3] == 0;
	Ok(data
		.chunks_exact(size)
		.map(|texel| {
			let value = word(texel);
			let mut px = [0, 0, 0, 255];
			for (c, (&(m, shift, bits), &signed)) in fields.iter().zip(&signed).enumerate() {
				if bits == 0 {
					continue;
				}
				let field = (value & m) >> shift;
				let channel = if signed {
					let field = i64::from(field);
					let half = 1i64 << (bits - 1);
					let value = if field >= half {
						field - 2 * half
					} else {
						field
					};
					texture::snorm8(value as f32 / (half - 1).max(1) as f32)
				} else {
					let max = u64::from(m >> shift);
					((u64::from(field) * 255 + max / 2) / max) as u8
				};
				if let Some(slot) = px.get_mut(c) {
					*slot = channel;
				}
			}
			if normal {
				px[2] = normal_z(px[0], px[1]);
			}
			Rgba8(px)
		})
		.collect())
}

/// Decodes 8-bit palette indices against the palette after the header.
fn palette(
	bytes: &[u8],
	data: &[u8],
	width: usize,
	height: u32,
	alpha: bool,
) -> Result<Vec<Rgba8>, Error> {
	let entries = bytes
		.get(HEADER..HEADER + 1024)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_dds_palette_is_truncated")))?;
	let mut table = [Rgba8([0, 0, 0, 255]); 256];
	for (entry, &[r, g, b, a]) in table.iter_mut().zip(entries.as_chunks::<4>().0) {
		*entry = Rgba8([r, g, b, if alpha { a } else { 255 }]);
	}
	let data = take(data, width.checked_mul(height as usize))?;
	Ok(data.iter().map(|&i| table[usize::from(i)]).collect())
}

/// BT.601 studio-swing YUV of `bits`-wide samples (8, 10 or 16, sample
/// values scaled to that width) → sRGB.
fn yuv(y: u32, u: u32, v: u32, alpha: u8, bits: u32) -> Rgba8 {
	let scale = f32::from(1u16 << (bits.clamp(8, 16) - 8));
	let luma = (y as f32 / scale - 16.0) / 219.0;
	let cb = (u as f32 / scale - 128.0) / 224.0;
	let cr = (v as f32 / scale - 128.0) / 224.0;
	Rgba8([
		texture::unit8(luma + 1.402 * cr),
		texture::unit8(luma - 0.344_136 * cb - 0.714_136 * cr),
		texture::unit8(luma + 1.772 * cb),
		alpha,
	])
}

/// Decodes pairs of texels sharing chroma (or red and blue): 4 samples of
/// `size` bytes at sample offsets `[first, second, u, v]`.
fn pair(
	data: &[u8],
	width: usize,
	height: u32,
	size: u8,
	[first, second, u, v]: [u8; 4],
	rgb: bool,
) -> Result<Vec<Rgba8>, Error> {
	let size = usize::from(size);
	let stride = width.div_ceil(2).checked_mul(4 * size);
	let data = take(data, stride.and_then(|s| s.checked_mul(height as usize)))?;
	let stride = stride.unwrap_or(0);
	let mut pixels = Vec::with_capacity(width * height as usize);
	let sample = |group: &[u8], index: u8| {
		let at = usize::from(index) * size;
		word(group.get(at..at + size).unwrap_or_default())
	};
	for row in data.chunks_exact(stride.max(1)).take(height as usize) {
		for x in 0..width {
			let group = row.get(x / 2 * 4 * size..).unwrap_or_default();
			let luma = sample(group, if x.is_multiple_of(2) { first } else { second });
			let (cu, cv) = (sample(group, u), sample(group, v));
			pixels.push(if rgb {
				Rgba8([cu as u8, luma as u8, cv as u8, 255])
			} else {
				yuv(luma, cu, cv, 255, size as u32 * 8)
			});
		}
	}
	Ok(pixels)
}

/// Decodes packed 4:4:4 YUV.
fn yuv444(data: &[u8], width: usize, height: u32, layout: Yuv444) -> Result<Vec<Rgba8>, Error> {
	let size = if layout == Yuv444::Y416 { 8 } else { 4 };
	let len = width.checked_mul(height as usize);
	let data = take(data, len.and_then(|len| len.checked_mul(size)))?;
	Ok(data
		.chunks_exact(size)
		.map(|t| match layout {
			Yuv444::Ayuv => {
				let [v, u, y, a] = [0, 1, 2, 3].map(|i| t.get(i).copied().unwrap_or(0));
				yuv(y.into(), u.into(), v.into(), a, 8)
			},
			Yuv444::Y410 => {
				let w = word(t);
				let a = (w >> 30) as u8 * 85;
				yuv((w >> 10) & 0x3ff, w & 0x3ff, (w >> 20) & 0x3ff, a, 10)
			},
			Yuv444::Y416 => {
				let [u, y, v, a] = [0, 2, 4, 6].map(|i| word(t.get(i..i + 2).unwrap_or_default()));
				yuv(y, u, v, texture::unorm16(a as u16), 16)
			},
		})
		.collect())
}

/// Decodes 4:2:0 planar YUV: a luma plane, then half-height rows of
/// interleaved U and V for each 2×2 texels, with `size`-byte samples.
fn planar(data: &[u8], width: usize, height: u32, size: u8) -> Result<Vec<Rgba8>, Error> {
	let size = usize::from(size);
	let height = height as usize;
	let stride = width.div_ceil(2).checked_mul(2 * size);
	let rows = height.checked_add(height.div_ceil(2));
	let data = take(data, stride.zip(rows).and_then(|(s, r)| s.checked_mul(r)))?;
	let stride = stride.unwrap_or(0);
	let at = |row: usize, col: usize| {
		let at = row * stride + col * size;
		word(data.get(at..at + size).unwrap_or_default())
	};
	let bits = size as u32 * 8;
	let mut pixels = Vec::with_capacity(width * height);
	for y in 0..height {
		let chroma = height + y / 2;
		for x in 0..width {
			let pair = x / 2 * 2;
			pixels.push(yuv(at(y, x), at(chroma, pair), at(chroma, pair + 1), 255, bits));
		}
	}
	Ok(pixels)
}

/// Decodes `R10G10B10_XR_BIAS_A2` (each color `(x − 384) / 510`).
fn xr_bias(data: &[u8], width: usize, height: u32) -> Result<Vec<Rgba8>, Error> {
	let len = width.checked_mul(height as usize);
	let data = take(data, len.and_then(|len| len.checked_mul(4)))?;
	let channel = |x: u32| texture::unit8((x as f32 - 384.0) / 510.0);
	Ok(data
		.as_chunks::<4>()
		.0
		.iter()
		.map(|t| {
			let w = u32::from_le_bytes(*t);
			Rgba8([
				channel(w & 0x3ff),
				channel((w >> 10) & 0x3ff),
				channel((w >> 20) & 0x3ff),
				(w >> 30) as u8 * 85,
			])
		})
		.collect())
}

/// Applies a layout's post-processing.
fn fix(fix: Fix, pixels: &mut [Rgba8]) {
	match fix {
		Fix::None => {},
		Fix::Unpremultiply => {
			for px in pixels {
				let [r, g, b, a] = px.0;
				if a > 0 && a < 255 {
					let a = u32::from(a);
					let un = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
					px.0 = [un(r), un(g), un(b), px.0[3]];
				}
			}
		},
		Fix::Opaque => {
			for px in pixels {
				px.0[3] = 255;
			}
		},
		Fix::Rxgb => {
			for px in pixels {
				px.0 = [px.0[3], px.0[1], px.0[2], 255];
			}
		},
		Fix::SwizzledNormal => {
			for px in pixels {
				let [x, y] = [px.0[3], px.0[1]];
				px.0 = [x, y, normal_z(x, y), 255];
			}
		},
	}
}

/// The Z of a unit normal from its X and Y stored as `0..=255` for
/// `-1..=1`, stored likewise.
fn normal_z(x: u8, y: u8) -> u8 {
	let (x, y) = (f32::from(x) / 127.5 - 1.0, f32::from(y) / 127.5 - 1.0);
	texture::snorm8((1.0 - x * x - y * y).max(0.0).sqrt())
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use super::*;

	/// A DDS header for `width × height` with pixel format `flags`,
	/// `fourcc`, `bits` and `masks`, and `caps2`.
	fn header(
		width: u32,
		height: u32,
		flags: u32,
		fourcc: [u8; 4],
		bits: u32,
		masks: [u32; 4],
		caps2: u32,
	) -> Vec<u8> {
		let mut out = Vec::with_capacity(HEADER);
		out.extend_from_slice(MAGIC);
		// Some writers store a wrong size: it is not checked.
		for value in [0u32, 0x1007, height, width, 0xdead, 0, 1] {
			out.extend_from_slice(&value.to_le_bytes());
		}
		out.extend_from_slice(&[0; 44]);
		out.extend_from_slice(&32u32.to_le_bytes());
		out.extend_from_slice(&flags.to_le_bytes());
		out.extend_from_slice(&fourcc);
		out.extend_from_slice(&bits.to_le_bytes());
		for m in masks {
			out.extend_from_slice(&m.to_le_bytes());
		}
		for value in [0x1000u32, caps2, 0, 0, 0] {
			out.extend_from_slice(&value.to_le_bytes());
		}
		assert_eq!(out.len(), HEADER);
		out
	}

	/// A `FourCC` file of `data`.
	fn fourcc(width: u32, height: u32, code: [u8; 4], data: &[u8]) -> Vec<u8> {
		let mut out = header(width, height, FOURCC, code, 0, [0; 4], 0);
		out.extend_from_slice(data);
		out
	}

	/// A `DX10` file of DXGI `format` and `data`.
	fn dx10(width: u32, height: u32, format: u32, alpha_mode: u32, data: &[u8]) -> Vec<u8> {
		let mut out = header(width, height, FOURCC, *b"DX10", 0, [0; 4], 0);
		for value in [format, 3, 0, 1, alpha_mode] {
			out.extend_from_slice(&value.to_le_bytes());
		}
		out.extend_from_slice(data);
		out
	}

	/// A bit-mask file of `data`.
	fn masked(
		width: u32,
		height: u32,
		flags: u32,
		bits: u32,
		masks: [u32; 4],
		data: &[u8],
	) -> Vec<u8> {
		let mut out = header(width, height, flags, [0; 4], bits, masks, 0);
		out.extend_from_slice(data);
		out
	}

	/// Decoded texels as RGBA arrays.
	fn texels(file: &[u8]) -> Vec<[u8; 4]> {
		decode(file, Limits::NONE)
			.expect("decodes")
			.pixels
			.iter()
			.map(|p| p.0)
			.collect()
	}

	/// A BC1 block: red / blue endpoints, texel indices `0, 1, 2, 3, …`.
	const BC1: [u8; 8] = [0x00, 0xf8, 0x1f, 0x00, 0xe4, 0xe4, 0xe4, 0xe4];

	#[test]
	fn sniffs_the_magic() {
		assert!(sniff(b"DDS \x7c\0\0\0"));
		assert!(!sniff(b"DDS"));
		assert!(!sniff(b"dds \x7c\0\0\0"));
		assert!(!sniff(b"\x89PNG\r\n\x1a\n"));
	}

	#[test]
	fn dxt1_decodes_blocks() {
		let file = fourcc(4, 4, *b"DXT1", &BC1);
		let colors = [[255, 0, 0, 255], [0, 0, 255, 255], [170, 0, 85, 255], [85, 0, 170, 255]];
		let px = texels(&file);
		assert_eq!(px.len(), 16);
		for (i, texel) in px.iter().enumerate() {
			assert_eq!(*texel, colors[i % 4]);
		}
	}

	#[test]
	fn dxt1_clips_partial_blocks() {
		let file = fourcc(3, 2, *b"DXT1", &BC1);
		let px = texels(&file);
		assert_eq!(px.len(), 6);
		assert_eq!(px[3], [255, 0, 0, 255]);
	}

	#[test]
	fn dxt5_decodes_alpha_and_color() {
		let mut block = [0u8; 16];
		// Alpha endpoints 255 and 0, every index 1 → alpha 0.
		block[..8].copy_from_slice(&[255, 0, 0x49, 0x92, 0x24, 0x49, 0x92, 0x24]);
		block[8..].copy_from_slice(&BC1);
		let px = texels(&fourcc(4, 4, *b"DXT5", &block));
		for (i, texel) in px.iter().enumerate() {
			assert_eq!(texel[3], 0, "texel {i}");
		}
		assert_eq!(px[0][..3], [255, 0, 0]);
		assert_eq!(px[1][..3], [0, 0, 255]);
	}

	#[test]
	fn dxt4_is_unpremultiplied() {
		let mut block = [0u8; 16];
		// Alpha 128 everywhere (both endpoints).
		block[..2].copy_from_slice(&[128, 128]);
		// Color 0x7bef: (123, 125, 123) premultiplied.
		block[8..12].copy_from_slice(&[0xef, 0x7b, 0xef, 0x7b]);
		let px = texels(&fourcc(4, 4, *b"DXT4", &block));
		assert_eq!(px[0], [245, 249, 245, 128]);
	}

	#[test]
	fn rxgb_moves_alpha_into_red() {
		let mut block = [0u8; 16];
		block[..2].copy_from_slice(&[200, 200]);
		block[8..12].copy_from_slice(&[0xe0, 0x07, 0xe0, 0x07]);
		let px = texels(&fourcc(4, 4, *b"RXGB", &block));
		assert_eq!(px[5], [200, 255, 0, 255]);
	}

	#[test]
	fn r5g6b5_masks() {
		let data = [0x00, 0xf8, 0xe0, 0x07, 0x1f, 0x00, 0xff, 0xff];
		let file = masked(4, 1, RGB, 16, [0xf800, 0x07e0, 0x001f, 0], &data);
		assert_eq!(texels(&file), [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [
			255, 255, 255, 255
		]],);
	}

	#[test]
	fn a8r8g8b8_masks() {
		let data = [0x10, 0x20, 0x30, 0x40, 0xff, 0xfe, 0xfd, 0x00];
		let masks = [0xff_0000, 0xff00, 0xff, 0xff00_0000];
		let file = masked(2, 1, RGB | ALPHAPIXELS, 32, masks, &data);
		assert_eq!(texels(&file), [[0x30, 0x20, 0x10, 0x40], [0xfd, 0xfe, 0xff, 0]]);
		// Without DDPF_ALPHAPIXELS the alpha mask is ignored (X8R8G8B8).
		let file = masked(2, 1, RGB, 32, masks, &data);
		assert_eq!(texels(&file), [[0x30, 0x20, 0x10, 255], [0xfd, 0xfe, 0xff, 255]]);
	}

	#[test]
	fn l8_and_a8_masks() {
		let file = masked(2, 1, LUMINANCE, 8, [0xff, 0, 0, 0], &[0x40, 0xc0]);
		assert_eq!(texels(&file), [[0x40, 0x40, 0x40, 255], [0xc0, 0xc0, 0xc0, 255]]);
		let file = masked(2, 1, ALPHA, 8, [0, 0, 0, 0xff], &[0x40, 0xc0]);
		assert_eq!(texels(&file), [[0x40; 4], [0xc0; 4]]);
		let file = masked(1, 1, LUMINANCE | ALPHAPIXELS, 16, [0xff, 0, 0, 0xff00], &[9, 7]);
		assert_eq!(texels(&file), [[9, 9, 9, 7]]);
	}

	#[test]
	fn v8u8_bump_masks_are_signed_normals() {
		// (0, 0) → straight up; (127, 0) → +X.
		let file = masked(2, 1, BUMPDUDV, 16, [0xff, 0xff00, 0, 0], &[0, 0, 0x7f, 0]);
		assert_eq!(texels(&file), [[128, 128, 255, 255], [255, 128, 128, 255]]);
	}

	#[test]
	fn palette_indices() {
		let mut file = header(2, 1, PAL8, [0; 4], 8, [0; 4], 0);
		let mut palette = [0u8; 1024];
		palette[4..8].copy_from_slice(&[1, 2, 3, 0]);
		file.extend_from_slice(&palette);
		file.extend_from_slice(&[1, 0]);
		assert_eq!(texels(&file), [[1, 2, 3, 255], [0, 0, 0, 255]]);
	}

	#[test]
	fn dx10_bc7_srgb_passes_blocks_through() {
		let block = [
			0xc0, 0x93, 0xfe, 0xae, 0xd2, 0x72, 0x48, 0xb7, 0x62, 0xe3, 0xab, 0x58, 0x05, 0xf0, 0x76,
			0x5a,
		];
		let mut expected = [Rgba8::default(); 16];
		crate::bcn::bc7(&block, &mut expected);
		let file = dx10(4, 4, 99, 0, &block);
		assert_eq!(texels(&file), expected.map(|p| p.0).to_vec());
		let meta = info(&file).expect("info");
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (4, 4, 8, ColorType::Rgba));
	}

	#[test]
	fn dx10_rgba16_float_is_tone_mapped() {
		let mut data = Vec::new();
		for half in [0x3c00u16, 0, 0, 0x3c00, 0, 0x3c00, 0, 0x3c00] {
			data.extend_from_slice(&half.to_le_bytes());
		}
		let file = dx10(2, 1, 10, 0, &data);
		assert_eq!(texels(&file), [[255, 0, 0, 255], [0, 255, 0, 255]]);
		let meta = info(&file).expect("info");
		assert_eq!((meta.depth, meta.color), (16, ColorType::Rgba));
	}

	#[test]
	fn dx10_premultiplied_and_opaque_alpha_modes() {
		let data = [64, 32, 0, 128];
		assert_eq!(texels(&dx10(1, 1, 28, 2, &data)), [[128, 64, 0, 128]]);
		assert_eq!(texels(&dx10(1, 1, 28, 3, &data)), [[64, 32, 0, 255]]);
		assert_eq!(texels(&dx10(1, 1, 87, 0, &data)), [[0, 32, 64, 128]]);
	}

	#[test]
	fn dx10_r8g8_is_a_normal_map() {
		assert_eq!(texels(&dx10(1, 1, 49, 0, &[128, 128])), [[128, 128, 255, 255]]);
	}

	#[test]
	fn yuy2_pairs() {
		// Black and white sharing neutral chroma.
		let file = fourcc(2, 1, *b"YUY2", &[16, 128, 235, 128]);
		assert_eq!(texels(&file), [[0, 0, 0, 255], [255, 255, 255, 255]]);
	}

	#[test]
	fn cube_map_takes_the_first_face() {
		let masks = [0xff_0000, 0xff00, 0xff, 0xff00_0000];
		let mut file = header(1, 1, RGB | ALPHAPIXELS, [0; 4], 32, masks, 0xfe00);
		for face in 0..6u8 {
			file.extend_from_slice(&[face, face, face, 255]);
		}
		assert_eq!(texels(&file), [[0, 0, 0, 255]]);
	}

	#[test]
	fn every_truncation_is_an_error() {
		let mut data = Vec::new();
		for _ in 0..4 {
			data.extend_from_slice(&BC1);
		}
		let file = fourcc(8, 8, *b"DXT1", &data);
		assert!(decode(&file, Limits::NONE).is_ok());
		for len in 0..file.len() {
			assert!(decode(&file[..len], Limits::NONE).is_err(), "prefix {len}");
			if len < HEADER {
				assert!(info(&file[..len]).is_err(), "prefix {len}");
			}
		}
		let file = dx10(2, 1, 10, 0, &[0; 16]);
		for len in 0..file.len() {
			assert!(decode(&file[..len], Limits::NONE).is_err(), "prefix {len}");
		}
	}

	#[test]
	fn malformed_headers_are_errors() {
		assert!(decode(&fourcc(0, 4, *b"DXT1", &BC1), Limits::NONE).is_err());
		assert!(decode(&fourcc(4, 4, *b"NOPE", &BC1), Limits::NONE).is_err());
		assert!(decode(&dx10(4, 4, 9999, 0, &BC1), Limits::NONE).is_err());
		assert!(
			decode(&masked(1, 1, RGB, 12, [0xf, 0xf0, 0xf00, 0], &[0; 2]), Limits::NONE).is_err()
		);
		let huge = fourcc(u32::MAX, u32::MAX, *b"DXT1", &BC1);
		assert!(decode(&huge, Limits::NONE).is_err());
	}

	#[test]
	fn limits_are_too_large() {
		let file = fourcc(8, 8, *b"DXT1", &[0; 32]);
		let limits = Limits { side: 4, pixels: 64 };
		assert_eq!(decode(&file, limits), Err(Error::TooLarge));
		let limits = Limits { side: 8, pixels: 63 };
		assert_eq!(decode(&file, limits), Err(Error::TooLarge));
	}

	#[test]
	fn info_reads_headers() {
		let meta = info(&fourcc(640, 480, *b"ATI2", &[])).expect("info");
		assert_eq!((meta.format, meta.width, meta.height), (Format::Dds, 640, 480));
		assert_eq!((meta.depth, meta.color), (8, ColorType::Rgb));
		let file = masked(1, 1, LUMINANCE, 16, [0xffff, 0, 0, 0], &[]);
		let meta = info(&file).expect("info");
		assert_eq!((meta.depth, meta.color), (16, ColorType::Gray));
	}
}
