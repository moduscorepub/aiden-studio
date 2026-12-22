//! `OpenEXR` 2.0: single-part and multi-part (first part) scanline and tiled
//! (level 0) images with `NONE`, `RLE`, `ZIPS`, `ZIP` and `PIZ` compression,
//! `HALF` (f16), `FLOAT` (f32) and `UINT` (u32) channels, mapped to linear
//! RGBA and tone-mapped to 8-bit sRGB by [`texture::tonemap`].
//!
//! Deep data (`deepscanline` / `deeptile`) is rejected cleanly.

mod piz;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use aiden_color::Rgba;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed, texture,
};

/// `OpenEXR` file magic (`20000630u32` little-endian).
const MAGIC: [u8; 4] = [0x76, 0x2f, 0x31, 0x01];
/// Version-field flag: single-part tiled file.
const FLAG_TILED: u32 = 1 << 9;
/// Version-field flag: long names (up to 255 bytes instead of 31).
const FLAG_LONG_NAMES: u32 = 1 << 10;
/// Version-field flag: deep data (unsupported).
const FLAG_DEEP: u32 = 1 << 11;
/// Version-field flag: multi-part file.
const FLAG_MULTIPART: u32 = 1 << 12;
/// Mask of all `OpenEXR` 2.0 version-field flags.
const KNOWN_FLAGS: u32 = FLAG_TILED | FLAG_LONG_NAMES | FLAG_DEEP | FLAG_MULTIPART;

/// Maximum attributes accepted in a single header.
const MAX_ATTRIBUTES: usize = 4096;
/// Maximum channels accepted in a single part.
const MAX_CHANNELS: usize = 1024;
/// Maximum parts skipped in a multi-part file header.
const MAX_PARTS: usize = 1024;
/// Maximum name/type length without [`FLAG_LONG_NAMES`].
const MAX_NAME_SHORT: usize = 31;
/// Maximum name/type length with [`FLAG_LONG_NAMES`].
const MAX_NAME_LONG: usize = 255;

/// Whether `bytes` start with an `OpenEXR` 2.0 magic number and version.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= 8 && bytes[..4] == MAGIC && bytes[4] == 2
}

/// Sample storage type of an `OpenEXR` channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PixelType {
	Uint,
	Half,
	Float,
}

impl PixelType {
	const fn from_code(code: i32) -> Option<Self> {
		match code {
			0 => Some(Self::Uint),
			1 => Some(Self::Half),
			2 => Some(Self::Float),
			_ => None,
		}
	}

	const fn bytes(self) -> usize {
		match self {
			Self::Half => 2,
			Self::Uint | Self::Float => 4,
		}
	}

	const fn words(self) -> usize {
		self.bytes() / 2
	}

	const fn bits(self) -> u8 {
		match self {
			Self::Half => 16,
			Self::Uint | Self::Float => 32,
		}
	}
}

/// One entry in the `channels` (`chlist`) attribute.
#[derive(Clone, Debug)]
struct Channel {
	name:       String,
	pixel_type: PixelType,
	x_sampling: i32,
	y_sampling: i32,
}

/// Supported `OpenEXR` compression methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Compression {
	None,
	Rle,
	Zips,
	Zip,
	Piz,
}

impl Compression {
	const fn from_code(code: u8) -> Option<Self> {
		match code {
			0 => Some(Self::None),
			1 => Some(Self::Rle),
			2 => Some(Self::Zips),
			3 => Some(Self::Zip),
			4 => Some(Self::Piz),
			_ => None,
		}
	}

	const fn lines_per_block(self) -> usize {
		match self {
			Self::None | Self::Rle | Self::Zips => 1,
			Self::Zip => 16,
			Self::Piz => 32,
		}
	}
}

/// Inclusive 2D integer rectangle (`box2i`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Box2i {
	x_min: i32,
	y_min: i32,
	x_max: i32,
	y_max: i32,
}

impl Box2i {
	fn parse(bytes: &[u8]) -> Result<Self, Error> {
		let b: &[u8; 16] = bytes
			.try_into()
			.map_err(|_| malformed("invalid OpenEXR box2i attribute"))?;
		let i32_le = |off: usize| i32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]);
		Ok(Self { x_min: i32_le(0), y_min: i32_le(4), x_max: i32_le(8), y_max: i32_le(12) })
	}

	fn size(self) -> Result<(usize, usize), Error> {
		let w = i64::from(self.x_max) - i64::from(self.x_min) + 1;
		let h = i64::from(self.y_max) - i64::from(self.y_min) + 1;
		if w <= 0 || h <= 0 {
			return Err(malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")));
		}
		let (Ok(w), Ok(h)) = (usize::try_from(w), usize::try_from(h)) else {
			return Err(Error::TooLarge);
		};
		Ok((w, h))
	}
}

/// Tiled image resolution-level mode (`tiledesc.mode & 0x0f`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelMode {
	OneLevel,
	Mipmap,
	Ripmap,
}

/// Tiled image level-size rounding mode (`(tiledesc.mode >> 4) & 0x0f`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoundingMode {
	Down,
	Up,
}

/// Tiled image description (`tiles` attribute, type `tiledesc`).
#[derive(Clone, Copy, Debug)]
struct TileDesc {
	x_size:        u32,
	y_size:        u32,
	level_mode:    LevelMode,
	rounding_mode: RoundingMode,
}

impl TileDesc {
	fn parse(bytes: &[u8]) -> Result<Self, Error> {
		let b: &[u8; 9] = bytes
			.try_into()
			.map_err(|_| malformed("invalid OpenEXR tiledesc attribute"))?;
		let x_size = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
		let y_size = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
		if x_size == 0 || y_size == 0 {
			return Err(malformed("zero-sized OpenEXR tile dimensions"));
		}
		let level_mode = match b[8] & 0x0f {
			0 => LevelMode::OneLevel,
			1 => LevelMode::Mipmap,
			2 => LevelMode::Ripmap,
			_ => return Err(malformed("invalid OpenEXR tile level mode")),
		};
		let rounding_mode = match (b[8] >> 4) & 0x0f {
			0 => RoundingMode::Down,
			1 => RoundingMode::Up,
			_ => return Err(malformed("invalid OpenEXR tile rounding mode")),
		};
		Ok(Self { x_size, y_size, level_mode, rounding_mode })
	}
}

/// Part kind from a multi-part header's `type` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartType {
	Scanline,
	Tiled,
}

/// Parsed first-part header of an `OpenEXR` file.
struct Header {
	channels:        Vec<Channel>,
	compression:     Compression,
	data_window:     Box2i,
	display_window:  Option<Box2i>,
	tiles:           Option<TileDesc>,
	is_tiled:        bool,
	is_multipart:    bool,
	chunk_count:     Option<usize>,
	offset_table_at: usize,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head: &[u8; 8] = bytes
			.get(..8)
			.and_then(|s| s.try_into().ok())
			.ok_or_else(|| malformed("truncated OpenEXR header"))?;
		if head[..4] != MAGIC {
			return Err(malformed("not an OpenEXR image"));
		}
		let version_field = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
		if (version_field & 0xff) != 2 {
			return Err(malformed("unsupported OpenEXR version"));
		}
		let flags = version_field & !0xff;
		if flags & FLAG_DEEP != 0 {
			return Err(malformed("deep OpenEXR images are not supported"));
		}
		if flags & !KNOWN_FLAGS != 0 {
			return Err(malformed("unsupported OpenEXR header flags"));
		}
		let is_tiled_flag = flags & FLAG_TILED != 0;
		let is_multipart = flags & FLAG_MULTIPART != 0;
		let max_name = if flags & FLAG_LONG_NAMES != 0 {
			MAX_NAME_LONG
		} else {
			MAX_NAME_SHORT
		};

		let mut at = 8usize;
		let mut channels = None;
		let mut compression = None;
		let mut data_window = None;
		let mut display_window = None;
		let mut tiles = None;
		let mut part_type = None;
		let mut chunk_count = None;

		let mut attr_count = 0usize;
		loop {
			let &next = bytes
				.get(at)
				.ok_or_else(|| malformed("truncated OpenEXR header"))?;
			if next == 0 {
				at += 1;
				break;
			}
			if attr_count >= MAX_ATTRIBUTES {
				return Err(malformed("too many OpenEXR header attributes"));
			}
			attr_count += 1;
			let name = read_cstr(bytes, &mut at, max_name)?;
			let attr_type = read_cstr(bytes, &mut at, max_name)?;
			let size = read_i32(bytes, &mut at)?;
			if size < 0 {
				return Err(malformed("negative OpenEXR attribute size"));
			}
			let end = at
				.checked_add(size as usize)
				.ok_or_else(|| malformed("truncated OpenEXR attribute"))?;
			let value = bytes
				.get(at..end)
				.ok_or_else(|| malformed("truncated OpenEXR attribute"))?;
			at = end;

			match (name, attr_type) {
				("channels", "chlist") => {
					channels = Some(parse_chlist(value, max_name)?);
				},
				("compression", "compression") => {
					let &[code] = value else {
						return Err(malformed("invalid OpenEXR compression attribute"));
					};
					compression = Some(
						Compression::from_code(code)
							.ok_or_else(|| malformed("unsupported OpenEXR compression"))?,
					);
				},
				("dataWindow", "box2i") => {
					data_window = Some(Box2i::parse(value)?);
				},
				("displayWindow", "box2i") => {
					display_window = Some(Box2i::parse(value)?);
				},
				("lineOrder", "lineOrder") => {
					let &[order] = value else {
						return Err(malformed("invalid OpenEXR lineOrder attribute"));
					};
					if order > 2 {
						return Err(malformed("invalid OpenEXR lineOrder value"));
					}
				},
				("tiles", "tiledesc") => {
					tiles = Some(TileDesc::parse(value)?);
				},
				("type", "string") => {
					let kind =
						std::str::from_utf8(value).map_err(|_| malformed("invalid OpenEXR part type"))?;
					part_type = Some(match kind {
						"scanlineimage" => PartType::Scanline,
						"tiledimage" => PartType::Tiled,
						"deepscanline" | "deeptile" => {
							return Err(malformed("deep OpenEXR images are not supported"));
						},
						_ => return Err(malformed("unsupported OpenEXR part type")),
					});
				},
				("chunkCount", "int") => {
					let b: &[u8; 4] = value
						.try_into()
						.map_err(|_| malformed("invalid OpenEXR chunkCount attribute"))?;
					let count = i32::from_le_bytes(*b);
					if count < 0 {
						return Err(malformed("negative OpenEXR chunkCount"));
					}
					chunk_count = Some(count as usize);
				},
				_ => {},
			}
		}

		if is_multipart {
			let mut parts = 1usize;
			loop {
				let &next = bytes
					.get(at)
					.ok_or_else(|| malformed("truncated OpenEXR multipart header"))?;
				if next == 0 {
					at += 1;
					break;
				}
				if parts >= MAX_PARTS {
					return Err(malformed("too many OpenEXR parts"));
				}
				parts += 1;
				skip_header(bytes, &mut at, max_name)?;
			}
		}

		let channels = channels.ok_or_else(|| malformed("OpenEXR missing channels attribute"))?;
		let compression =
			compression.ok_or_else(|| malformed("OpenEXR missing compression attribute"))?;
		let data_window =
			data_window.ok_or_else(|| malformed("OpenEXR missing dataWindow attribute"))?;
		let _ = data_window.size()?;
		if let Some(display) = display_window {
			let _ = display.size()?;
		}
		let is_tiled = if is_multipart {
			matches!(part_type, Some(PartType::Tiled)) || (part_type.is_none() && tiles.is_some())
		} else {
			is_tiled_flag
		};
		if is_tiled {
			if tiles.is_none() {
				return Err(malformed("tiled OpenEXR missing tiles attribute"));
			}
			if channels
				.iter()
				.any(|c| c.x_sampling != 1 || c.y_sampling != 1)
			{
				return Err(malformed("subsampled channels are not valid in tiled OpenEXR"));
			}
		}

		Ok(Self {
			channels,
			compression,
			data_window,
			display_window,
			tiles,
			is_tiled,
			is_multipart,
			chunk_count,
			offset_table_at: at,
		})
	}
}

/// Skips one complete part header (including its terminating zero byte).
fn skip_header(bytes: &[u8], at: &mut usize, max_name: usize) -> Result<(), Error> {
	let mut attr_count = 0usize;
	loop {
		let &next = bytes
			.get(*at)
			.ok_or_else(|| malformed("truncated OpenEXR part header"))?;
		if next == 0 {
			*at += 1;
			return Ok(());
		}
		if attr_count >= MAX_ATTRIBUTES {
			return Err(malformed("too many OpenEXR header attributes"));
		}
		attr_count += 1;
		let _ = read_cstr(bytes, at, max_name)?;
		let _ = read_cstr(bytes, at, max_name)?;
		let size = read_i32(bytes, at)?;
		if size < 0 {
			return Err(malformed("negative OpenEXR attribute size"));
		}
		let end = at
			.checked_add(size as usize)
			.filter(|&end| end <= bytes.len())
			.ok_or_else(|| malformed("truncated OpenEXR attribute"))?;
		*at = end;
	}
}

/// Reads a non-empty null-terminated UTF-8 string of at most `max_len` bytes.
fn read_cstr<'a>(bytes: &'a [u8], at: &mut usize, max_len: usize) -> Result<&'a str, Error> {
	let rest = bytes
		.get(*at..)
		.ok_or_else(|| malformed("truncated OpenEXR string"))?;
	let scan_end = rest.len().min(max_len + 1);
	let nul = rest[..scan_end]
		.iter()
		.position(|&b| b == 0)
		.ok_or_else(|| malformed("unterminated or overly long OpenEXR string"))?;
	if nul == 0 {
		return Err(malformed("empty OpenEXR identifier"));
	}
	let text =
		std::str::from_utf8(&rest[..nul]).map_err(|_| malformed("non-UTF-8 OpenEXR identifier"))?;
	*at += nul + 1;
	Ok(text)
}

/// Reads a little-endian `i32` at `*at`, advancing `*at` by 4.
fn read_i32(bytes: &[u8], at: &mut usize) -> Result<i32, Error> {
	let chunk: [u8; 4] = bytes
		.get(*at..*at + 4)
		.and_then(|s| s.try_into().ok())
		.ok_or_else(|| malformed("truncated OpenEXR integer"))?;
	*at += 4;
	Ok(i32::from_le_bytes(chunk))
}

/// Reads a little-endian `u64` at `at`.
fn read_u64(bytes: &[u8], at: usize) -> Result<u64, Error> {
	let chunk: [u8; 8] = bytes
		.get(at..at + 8)
		.and_then(|s| s.try_into().ok())
		.ok_or_else(|| malformed("truncated OpenEXR offset table"))?;
	Ok(u64::from_le_bytes(chunk))
}

/// Parses a `chlist` attribute payload into channels in file order.
fn parse_chlist(value: &[u8], max_name: usize) -> Result<Vec<Channel>, Error> {
	let mut channels = Vec::new();
	let mut at = 0usize;
	loop {
		let &next = value
			.get(at)
			.ok_or_else(|| malformed("truncated OpenEXR channel list"))?;
		if next == 0 {
			break;
		}
		if channels.len() >= MAX_CHANNELS {
			return Err(malformed("too many OpenEXR channels"));
		}
		let name = read_cstr(value, &mut at, max_name)?.to_owned();
		let desc = value
			.get(at..at + 16)
			.ok_or_else(|| malformed("truncated OpenEXR channel descriptor"))?;
		at += 16;
		let pixel_type_code = i32::from_le_bytes([desc[0], desc[1], desc[2], desc[3]]);
		let pixel_type = PixelType::from_code(pixel_type_code)
			.ok_or_else(|| malformed("unsupported OpenEXR pixel type"))?;
		// desc[4] is pLinear, desc[5..8] are reserved.
		let x_sampling = i32::from_le_bytes([desc[8], desc[9], desc[10], desc[11]]);
		let y_sampling = i32::from_le_bytes([desc[12], desc[13], desc[14], desc[15]]);
		if x_sampling <= 0 || y_sampling <= 0 {
			return Err(malformed("invalid OpenEXR channel sampling"));
		}
		channels.push(Channel { name, pixel_type, x_sampling, y_sampling });
	}
	if channels.is_empty() {
		return Err(malformed("OpenEXR image has no channels"));
	}
	Ok(channels)
}

/// How `OpenEXR` channels map into the linear `[R, G, B, A]` working buffer.
#[derive(Clone, Copy, Debug)]
enum ColorMapping {
	/// Direct RGB(A) channels (`None` defaults to `0.0` for color, `1.0` for A).
	Rgba { r: Option<usize>, g: Option<usize>, b: Option<usize>, a: Option<usize> },
	/// Luminance + chroma (`Y`, `RY`, `BY`), converted to Rec. 709 RGB.
	Yca { y: usize, ry: usize, by: usize, a: Option<usize> },
	/// Single luminance/grayscale channel replicated to RGB.
	Gray { y: usize, a: Option<usize> },
}

impl ColorMapping {
	fn from_channels(channels: &[Channel]) -> Self {
		let top_level: Vec<(usize, &str)> = channels
			.iter()
			.enumerate()
			.filter(|(_, ch)| !ch.name.contains('.'))
			.map(|(i, ch)| (i, ch.name.as_str()))
			.collect();
		if let Some(mapping) = Self::match_named(&top_level) {
			return mapping;
		}
		if let Some(prefix) = channels
			.iter()
			.find_map(|ch| ch.name.rsplit_once('.').map(|(p, _)| p))
		{
			let layered: Vec<(usize, &str)> = channels
				.iter()
				.enumerate()
				.filter_map(|(i, ch)| {
					let (p, leaf) = ch.name.rsplit_once('.')?;
					(p == prefix).then_some((i, leaf))
				})
				.collect();
			if let Some(mapping) = Self::match_named(&layered) {
				return mapping;
			}
		}
		match channels.len() {
			1 => Self::Gray { y: 0, a: None },
			2 => {
				if channels[1].name.eq_ignore_ascii_case("a")
					|| channels[1].name.eq_ignore_ascii_case("alpha")
				{
					Self::Gray { y: 0, a: Some(1) }
				} else {
					Self::Rgba { r: Some(0), g: Some(1), b: None, a: None }
				}
			},
			3 => Self::Rgba { r: Some(0), g: Some(1), b: Some(2), a: None },
			_ => Self::Rgba { r: Some(0), g: Some(1), b: Some(2), a: Some(3) },
		}
	}

	fn match_named(entries: &[(usize, &str)]) -> Option<Self> {
		let find_exact = |target: &str| entries.iter().find(|&&(_, n)| n == target).map(|&(i, _)| i);
		let find_ci = |targets: &[&str]| {
			entries
				.iter()
				.find(|&&(_, n)| targets.iter().any(|t| n.eq_ignore_ascii_case(t)))
				.map(|&(i, _)| i)
		};

		let r = find_exact("R").or_else(|| find_ci(&["r", "red"]));
		let g = find_exact("G").or_else(|| find_ci(&["g", "green"]));
		let b = find_exact("B").or_else(|| find_ci(&["b", "blue"]));
		let a = find_exact("A").or_else(|| find_ci(&["a", "alpha"]));
		if r.is_some() || g.is_some() || b.is_some() {
			return Some(Self::Rgba { r, g, b, a });
		}
		let y = find_exact("Y").or_else(|| find_ci(&["y"]));
		let ry = find_exact("RY").or_else(|| find_ci(&["ry"]));
		let by = find_exact("BY").or_else(|| find_ci(&["by"]));
		if let (Some(y), Some(ry), Some(by)) = (y, ry, by) {
			return Some(Self::Yca { y, ry, by, a });
		}
		y.map(|y| Self::Gray { y, a })
	}

	const fn color_type(self) -> ColorType {
		match self {
			Self::Rgba { a: Some(_), .. } | Self::Yca { a: Some(_), .. } => ColorType::Rgba,
			Self::Rgba { a: None, .. } | Self::Yca { a: None, .. } => ColorType::Rgb,
			Self::Gray { a: Some(_), .. } => ColorType::GrayAlpha,
			Self::Gray { a: None, .. } => ColorType::Gray,
		}
	}

	/// Slot `0..=3` in the working `Rgba` pixel that `ch_idx` writes to, if any.
	const fn slot_for(self, ch_idx: usize) -> Option<usize> {
		match self {
			Self::Rgba { r, g, b, a } => {
				if matches!(r, Some(i) if i == ch_idx) {
					Some(0)
				} else if matches!(g, Some(i) if i == ch_idx) {
					Some(1)
				} else if matches!(b, Some(i) if i == ch_idx) {
					Some(2)
				} else if matches!(a, Some(i) if i == ch_idx) {
					Some(3)
				} else {
					None
				}
			},
			Self::Yca { y, ry, by, a } => {
				if ch_idx == y {
					Some(0)
				} else if ch_idx == ry {
					Some(1)
				} else if ch_idx == by {
					Some(2)
				} else if matches!(a, Some(i) if i == ch_idx) {
					Some(3)
				} else {
					None
				}
			},
			Self::Gray { y, a } => {
				if ch_idx == y {
					Some(0)
				} else if matches!(a, Some(i) if i == ch_idx) {
					Some(3)
				} else {
					None
				}
			},
		}
	}
}

/// The header's metadata without decoding pixels.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let (w, h) = header.data_window.size()?;
	let (Ok(width), Ok(height)) = (u32::try_from(w), u32::try_from(h)) else {
		return Err(Error::TooLarge);
	};
	let mapping = ColorMapping::from_channels(&header.channels);
	let depth = header
		.channels
		.iter()
		.map(|ch| ch.pixel_type.bits())
		.max()
		.unwrap_or(16);
	Ok(still(Format::Exr, width, height, depth, mapping.color_type()))
}

/// Decodes an `OpenEXR` image (single-part or first part of a multi-part file)
/// and tone-maps linear HDR channels to straight-alpha sRGB RGBA8.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (w, h) = header.data_window.size()?;
	let (width, height) = admit(w, h, limits)?;
	if let Some(display) = header.display_window {
		let (dw, dh) = display.size()?;
		let _ = admit(dw, dh, limits)?;
	}

	let pixel_count = w.checked_mul(h).ok_or(Error::TooLarge)?;
	let mapping = ColorMapping::from_channels(&header.channels);
	let mut linear = vec![Rgba([0.0, 0.0, 0.0, 1.0]); pixel_count];

	if header.is_tiled {
		decode_tiled(bytes, &header, w, h, mapping, &mut linear)?;
	} else {
		decode_scanlines(bytes, &header, w, h, mapping, &mut linear)?;
	}

	match mapping {
		ColorMapping::Rgba { .. } => {},
		ColorMapping::Gray { .. } => {
			for px in &mut linear {
				let y = px.0[0];
				px.0[1] = y;
				px.0[2] = y;
			}
		},
		ColorMapping::Yca { .. } => {
			for px in &mut linear {
				let [y, ry, by, a] = px.0;
				let r = (ry + 1.0) * y;
				let b = (by + 1.0) * y;
				let g = (y - r * 0.2126 - b * 0.0722) / 0.7152;
				px.0 = [r, g, b, a];
			}
		},
	}

	let pixels = texture::tonemap(&linear);
	Ok(Bitmap { width, height, pixels })
}

/// Number of samples in `[min, max]` for a channel with subsampling `sampling`.
const fn num_samples(sampling: i32, min: i32, max: i32) -> usize {
	if max < min {
		return 0;
	}
	let s = sampling as i64;
	let a = min as i64;
	let b = max as i64;
	let a1 = a.div_euclid(s);
	let b1 = b.div_euclid(s);
	let first = if a.rem_euclid(s) == 0 { a1 } else { a1 + 1 };
	if b1 >= first {
		(b1 - first + 1) as usize
	} else {
		0
	}
}

/// First coordinate `>= min` that is a multiple of `sampling`.
const fn first_sample_coord(sampling: i32, min: i32) -> i64 {
	let s = sampling as i64;
	let a = min as i64;
	let rem = a.rem_euclid(s);
	if rem == 0 { a } else { a + (s - rem) }
}

/// Decodes all scanline chunks of part 0 into `linear`.
fn decode_scanlines(
	bytes: &[u8],
	header: &Header,
	width: usize,
	height: usize,
	mapping: ColorMapping,
	linear: &mut [Rgba],
) -> Result<(), Error> {
	let lines_per_block = header.compression.lines_per_block();
	let expected_chunks = height.div_ceil(lines_per_block);
	let chunk_count = match header.chunk_count {
		Some(cc) if cc <= expected_chunks => cc,
		Some(_) => return Err(malformed("OpenEXR chunkCount exceeds scanline block count")),
		None => expected_chunks,
	};
	let table_bytes = chunk_count.checked_mul(8).ok_or(Error::TooLarge)?;
	let table_end = header
		.offset_table_at
		.checked_add(table_bytes)
		.ok_or_else(|| malformed("truncated OpenEXR offset table"))?;
	if table_end > bytes.len() {
		return Err(malformed("truncated OpenEXR offset table"));
	}

	let dw = header.data_window;
	let x_counts: Vec<usize> = header
		.channels
		.iter()
		.map(|ch| num_samples(ch.x_sampling, dw.x_min, dw.x_max))
		.collect();

	for idx in 0..chunk_count {
		let offset_u64 = read_u64(bytes, header.offset_table_at + idx * 8)?;
		let Ok(mut at) = usize::try_from(offset_u64) else {
			return Err(malformed("OpenEXR chunk offset out of range"));
		};
		if at >= bytes.len() {
			return Err(malformed("OpenEXR chunk offset out of range"));
		}
		if header.is_multipart {
			let part = read_i32(bytes, &mut at)?;
			if part != 0 {
				return Err(malformed("unexpected OpenEXR part number in part 0 chunk"));
			}
		}
		let y = read_i32(bytes, &mut at)?;
		let data_size = read_i32(bytes, &mut at)?;
		if data_size < 0 {
			return Err(malformed("negative OpenEXR chunk size"));
		}
		if y < dw.y_min || y > dw.y_max {
			return Err(malformed("OpenEXR scanline chunk y out of dataWindow"));
		}
		let remaining_lines = (i64::from(dw.y_max) - i64::from(y) + 1) as usize;
		let chunk_lines = lines_per_block.min(remaining_lines);
		let data_end = at
			.checked_add(data_size as usize)
			.ok_or_else(|| malformed("truncated OpenEXR scanline chunk"))?;
		let chunk_data = bytes
			.get(at..data_end)
			.ok_or_else(|| malformed("truncated OpenEXR scanline chunk"))?;

		let mut expected_bytes = 0usize;
		let mut y_counts = vec![0usize; header.channels.len()];
		for dy in 0..chunk_lines {
			let sy = i64::from(y) + dy as i64;
			for (ci, ch) in header.channels.iter().enumerate() {
				if sy.rem_euclid(i64::from(ch.y_sampling)) == 0 {
					y_counts[ci] += 1;
					let row_bytes = x_counts[ci]
						.checked_mul(ch.pixel_type.bytes())
						.ok_or(Error::TooLarge)?;
					expected_bytes = expected_bytes
						.checked_add(row_bytes)
						.ok_or(Error::TooLarge)?;
				}
			}
		}

		let raw = decompress_chunk(
			header.compression,
			chunk_data,
			expected_bytes,
			&header.channels,
			&x_counts,
			&y_counts,
			y,
			chunk_lines,
		)?;

		unpack_scanline_chunk(
			&raw,
			header,
			&x_counts,
			y,
			chunk_lines,
			width,
			height,
			mapping,
			linear,
		)?;
	}
	Ok(())
}

/// Unpacks one decompressed scanline chunk into `linear`.
fn unpack_scanline_chunk(
	raw: &[u8],
	header: &Header,
	x_counts: &[usize],
	y_start: i32,
	chunk_lines: usize,
	width: usize,
	height: usize,
	mapping: ColorMapping,
	linear: &mut [Rgba],
) -> Result<(), Error> {
	let dw = header.data_window;
	let mut at = 0usize;
	for dy in 0..chunk_lines {
		let sy = i64::from(y_start) + dy as i64;
		let base_y = (sy - i64::from(dw.y_min)) as usize;
		for (ci, ch) in header.channels.iter().enumerate() {
			if sy.rem_euclid(i64::from(ch.y_sampling)) != 0 {
				continue;
			}
			let sample_bytes = ch.pixel_type.bytes();
			let count = x_counts[ci];
			let row_bytes = count * sample_bytes;
			let row_slice = raw
				.get(at..at + row_bytes)
				.ok_or_else(|| malformed("truncated OpenEXR scanline pixel data"))?;
			at += row_bytes;

			let Some(slot) = mapping.slot_for(ci) else {
				continue;
			};

			if ch.x_sampling == 1 && ch.y_sampling == 1 {
				let row_offset = base_y * width;
				for (x, sample) in row_slice.chunks_exact(sample_bytes).enumerate() {
					linear[row_offset + x].0[slot] = read_sample(ch.pixel_type, sample);
				}
			} else {
				let xs = ch.x_sampling as usize;
				let ys = ch.y_sampling as usize;
				let first_x = first_sample_coord(ch.x_sampling, dw.x_min);
				let first_y = first_sample_coord(ch.y_sampling, dw.y_min);
				let y_lo = if sy == first_y { 0 } else { base_y };
				let y_hi = (base_y + ys).min(height);
				for (k, sample) in row_slice.chunks_exact(sample_bytes).enumerate() {
					let val = read_sample(ch.pixel_type, sample);
					let sx = first_x + (k as i64) * i64::from(ch.x_sampling);
					let local_x = (sx - i64::from(dw.x_min)) as usize;
					let x_lo = if k == 0 { 0 } else { local_x };
					let x_hi = (local_x + xs).min(width);
					for ry in y_lo..y_hi {
						let row_offset = ry * width;
						for rx in x_lo..x_hi {
							linear[row_offset + rx].0[slot] = val;
						}
					}
				}
			}
		}
	}
	Ok(())
}

/// Level dimension at `level` for a tiled image.
const fn level_size(base: usize, level: usize, rounding: RoundingMode) -> usize {
	if level == 0 {
		return base;
	}
	if level >= usize::BITS as usize {
		return 1;
	}
	let shifted = match rounding {
		RoundingMode::Down => base >> level,
		RoundingMode::Up => base.saturating_add((1usize << level) - 1) >> level,
	};
	if shifted == 0 { 1 } else { shifted }
}

/// Total mip/rip levels for one axis of length `base >= 1`.
const fn num_levels(base: usize, rounding: RoundingMode) -> usize {
	if base <= 1 {
		return 1;
	}
	match rounding {
		RoundingMode::Down => base.bit_width() as usize,
		RoundingMode::Up => (base - 1).bit_width() as usize + 1,
	}
}

/// Computes total chunks in a tiled part's offset table.
fn total_tile_chunks(width: usize, height: usize, tiles: TileDesc) -> Result<usize, Error> {
	let tw = tiles.x_size as usize;
	let th = tiles.y_size as usize;
	match tiles.level_mode {
		LevelMode::OneLevel => width
			.div_ceil(tw)
			.checked_mul(height.div_ceil(th))
			.ok_or(Error::TooLarge),
		LevelMode::Mipmap => {
			let levels = num_levels(width.max(height), tiles.rounding_mode);
			let mut total = 0usize;
			for l in 0..levels {
				let lw = level_size(width, l, tiles.rounding_mode);
				let lh = level_size(height, l, tiles.rounding_mode);
				let count = lw
					.div_ceil(tw)
					.checked_mul(lh.div_ceil(th))
					.ok_or(Error::TooLarge)?;
				total = total.checked_add(count).ok_or(Error::TooLarge)?;
			}
			Ok(total)
		},
		LevelMode::Ripmap => {
			let nx = num_levels(width, tiles.rounding_mode);
			let ny = num_levels(height, tiles.rounding_mode);
			let mut total = 0usize;
			for ly in 0..ny {
				let lh = level_size(height, ly, tiles.rounding_mode);
				let ty = lh.div_ceil(th);
				for lx in 0..nx {
					let lw = level_size(width, lx, tiles.rounding_mode);
					let count = lw.div_ceil(tw).checked_mul(ty).ok_or(Error::TooLarge)?;
					total = total.checked_add(count).ok_or(Error::TooLarge)?;
				}
			}
			Ok(total)
		},
	}
}

/// Decodes all level-0 tiles of part 0 into `linear`.
fn decode_tiled(
	bytes: &[u8],
	header: &Header,
	width: usize,
	height: usize,
	mapping: ColorMapping,
	linear: &mut [Rgba],
) -> Result<(), Error> {
	let tiles = header
		.tiles
		.ok_or_else(|| malformed("tiled OpenEXR missing tiles attribute"))?;
	let expected_chunks = total_tile_chunks(width, height, tiles)?;
	let chunk_count = match header.chunk_count {
		Some(cc) if cc <= expected_chunks => cc,
		Some(_) => return Err(malformed("OpenEXR chunkCount exceeds tile count")),
		None => expected_chunks,
	};
	let table_bytes = chunk_count.checked_mul(8).ok_or(Error::TooLarge)?;
	let table_end = header
		.offset_table_at
		.checked_add(table_bytes)
		.ok_or_else(|| malformed("truncated OpenEXR tile offset table"))?;
	if table_end > bytes.len() {
		return Err(malformed("truncated OpenEXR tile offset table"));
	}

	let tw = tiles.x_size as usize;
	let th = tiles.y_size as usize;
	let bytes_per_pixel: usize = header
		.channels
		.iter()
		.try_fold(0usize, |acc, ch| acc.checked_add(ch.pixel_type.bytes()))
		.ok_or(Error::TooLarge)?;

	for idx in 0..chunk_count {
		let offset_u64 = read_u64(bytes, header.offset_table_at + idx * 8)?;
		let Ok(mut at) = usize::try_from(offset_u64) else {
			return Err(malformed("OpenEXR tile chunk offset out of range"));
		};
		if at >= bytes.len() {
			return Err(malformed("OpenEXR tile chunk offset out of range"));
		}
		if header.is_multipart {
			let part = read_i32(bytes, &mut at)?;
			if part != 0 {
				return Err(malformed("unexpected OpenEXR part number in part 0 tile"));
			}
		}
		let tile_x = read_i32(bytes, &mut at)?;
		let tile_y = read_i32(bytes, &mut at)?;
		let level_x = read_i32(bytes, &mut at)?;
		let level_y = read_i32(bytes, &mut at)?;
		let data_size = read_i32(bytes, &mut at)?;
		if data_size < 0 {
			return Err(malformed("negative OpenEXR tile chunk size"));
		}
		let data_end = at
			.checked_add(data_size as usize)
			.ok_or_else(|| malformed("truncated OpenEXR tile chunk"))?;
		let chunk_data = bytes
			.get(at..data_end)
			.ok_or_else(|| malformed("truncated OpenEXR tile chunk"))?;

		if level_x < 0 || level_y < 0 {
			return Err(malformed("negative OpenEXR tile level"));
		}
		// Render level 0 only; higher mip/rip levels are skipped cleanly.
		if level_x != 0 || level_y != 0 {
			continue;
		}
		if tile_x < 0 || tile_y < 0 {
			return Err(malformed("negative OpenEXR tile coordinates"));
		}
		let origin_x = (tile_x as usize)
			.checked_mul(tw)
			.filter(|&x| x < width)
			.ok_or_else(|| malformed("OpenEXR tile x coordinate out of dataWindow"))?;
		let origin_y = (tile_y as usize)
			.checked_mul(th)
			.filter(|&y| y < height)
			.ok_or_else(|| malformed("OpenEXR tile y coordinate out of dataWindow"))?;
		let tile_w = tw.min(width - origin_x);
		let tile_h = th.min(height - origin_y);
		let expected_bytes = tile_w
			.checked_mul(tile_h)
			.and_then(|n| n.checked_mul(bytes_per_pixel))
			.ok_or(Error::TooLarge)?;

		let x_counts = vec![tile_w; header.channels.len()];
		let y_counts = vec![tile_h; header.channels.len()];
		let raw = decompress_chunk(
			header.compression,
			chunk_data,
			expected_bytes,
			&header.channels,
			&x_counts,
			&y_counts,
			0,
			tile_h,
		)?;

		let mut raw_at = 0usize;
		for dy in 0..tile_h {
			let row_offset = (origin_y + dy) * width + origin_x;
			for (ci, ch) in header.channels.iter().enumerate() {
				let sample_bytes = ch.pixel_type.bytes();
				let row_bytes = tile_w * sample_bytes;
				let row_slice = raw
					.get(raw_at..raw_at + row_bytes)
					.ok_or_else(|| malformed("truncated OpenEXR tile pixel data"))?;
				raw_at += row_bytes;
				let Some(slot) = mapping.slot_for(ci) else {
					continue;
				};
				for (dx, sample) in row_slice.chunks_exact(sample_bytes).enumerate() {
					linear[row_offset + dx].0[slot] = read_sample(ch.pixel_type, sample);
				}
			}
		}
	}
	Ok(())
}

/// Decompresses a single scanline or tile chunk into `OpenEXR`'s uncompressed
/// scanline-interleaved byte layout.
fn decompress_chunk<'a>(
	compression: Compression,
	chunk_data: &'a [u8],
	expected_bytes: usize,
	channels: &[Channel],
	x_counts: &[usize],
	y_counts: &[usize],
	y_start: i32,
	chunk_lines: usize,
) -> Result<Cow<'a, [u8]>, Error> {
	// OpenEXR stores any chunk verbatim when compression does not shrink it.
	if chunk_data.len() == expected_bytes {
		return Ok(Cow::Borrowed(chunk_data));
	}
	if chunk_data.len() > expected_bytes {
		return Err(malformed("OpenEXR chunk exceeds uncompressed size"));
	}
	match compression {
		Compression::None => Err(malformed("truncated uncompressed OpenEXR chunk")),
		Compression::Rle => {
			let mut tmp = rle_decompress(chunk_data, expected_bytes)?;
			reconstruct(&mut tmp);
			Ok(Cow::Owned(interleave(&tmp)))
		},
		Compression::Zips | Compression::Zip => {
			let mut tmp = decompress_to_vec_zlib_with_limit(chunk_data, expected_bytes)
				.map_err(|_| malformed("invalid OpenEXR zlib data"))?;
			if tmp.len() != expected_bytes {
				return Err(malformed("OpenEXR zlib output length mismatch"));
			}
			reconstruct(&mut tmp);
			Ok(Cow::Owned(interleave(&tmp)))
		},
		Compression::Piz => {
			let plans: Vec<piz::ChannelPlan> = channels
				.iter()
				.enumerate()
				.map(|(i, ch)| piz::ChannelPlan {
					nx:               x_counts[i],
					ny:               y_counts[i],
					words_per_sample: ch.pixel_type.words(),
					y_sampling:       ch.y_sampling,
				})
				.collect();
			let out = piz::decompress(chunk_data, &plans, y_start, chunk_lines)?;
			if out.len() != expected_bytes {
				return Err(malformed("OpenEXR PIZ output length mismatch"));
			}
			Ok(Cow::Owned(out))
		},
	}
}

/// Decodes one little-endian sample (`UINT`, `HALF`, or `FLOAT`) to linear
/// `f32`.
fn read_sample(pixel_type: PixelType, bytes: &[u8]) -> f32 {
	match pixel_type {
		PixelType::Half => texture::half(u16::from_le_bytes([bytes[0], bytes[1]])),
		PixelType::Float => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
		PixelType::Uint => {
			let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
			(f64::from(value) / f64::from(u32::MAX)) as f32
		},
	}
}

/// `OpenEXR` signed-byte RLE decompression: negative count `-n` copies `n`
/// literals, non-negative count `n` repeats the next byte `n + 1` times.
fn rle_decompress(src: &[u8], expected: usize) -> Result<Vec<u8>, Error> {
	let mut out = Vec::with_capacity(expected);
	let mut at = 0usize;
	while at < src.len() {
		let count = src[at] as i8;
		at += 1;
		if count < 0 {
			let run = (-i32::from(count)) as usize;
			let end = at
				.checked_add(run)
				.ok_or_else(|| malformed("truncated OpenEXR RLE literal run"))?;
			let slice = src
				.get(at..end)
				.ok_or_else(|| malformed("truncated OpenEXR RLE literal run"))?;
			if out.len().saturating_add(run) > expected {
				return Err(malformed("OpenEXR RLE literal run overflows chunk"));
			}
			out.extend_from_slice(slice);
			at = end;
		} else {
			let run = usize::from(count as u8) + 1;
			let &value = src
				.get(at)
				.ok_or_else(|| malformed("truncated OpenEXR RLE repeat run"))?;
			at += 1;
			if out.len().saturating_add(run) > expected {
				return Err(malformed("OpenEXR RLE repeat run overflows chunk"));
			}
			out.resize(out.len() + run, value);
		}
	}
	if out.len() != expected {
		return Err(malformed("OpenEXR RLE output length mismatch"));
	}
	Ok(out)
}

/// Undoes `OpenEXR`'s horizontal byte predictor (`t[i] = t[i - 1] + t[i] -
/// 128`).
fn reconstruct(buf: &mut [u8]) {
	for i in 1..buf.len() {
		buf[i] = buf[i - 1].wrapping_add(buf[i]).wrapping_sub(128);
	}
}

/// Re-interleaves `OpenEXR`'s even/odd split byte buffer back to original
/// order.
fn interleave(src: &[u8]) -> Vec<u8> {
	let n = src.len();
	let half = n.div_ceil(2);
	let (t1, t2) = src.split_at(half);
	let mut out = vec![0u8; n];
	for (i, &b) in t1.iter().enumerate() {
		out[i * 2] = b;
	}
	for (i, &b) in t2.iter().enumerate() {
		out[i * 2 + 1] = b;
	}
	out
}
