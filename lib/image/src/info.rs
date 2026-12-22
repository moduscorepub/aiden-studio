//! Image metadata from the headers alone: [`info`] walks the container
//! (PNG chunks, JPEG markers, GIF blocks, RIFF chunks) up to the pixel data
//! or, for animations, across the frame headers, and never decodes pixels.
//! A GIF's frame count is found by skipping its LZW sub-blocks, about one
//! step per 256 bytes of image data.

use std::io::Cursor;

use crate::{Error, Format, Orientation, exif, icc, malformed, playable_delay};

/// What an image is, read from its headers by [`info`].
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
	/// The container format.
	pub format:      Format,
	/// Displayed width in px: after the EXIF orientation, as [`decode`]
	/// returns it.
	///
	/// [`decode`]: crate::decode
	pub width:       u32,
	/// Displayed height in px, like [`Self::width`].
	pub height:      u32,
	/// Bits per sample as stored (1–32; 32 for float samples).
	pub depth:       u8,
	/// The stored color model.
	pub color:       ColorType,
	/// Horizontal density in dots per inch (PNG `pHYs`, JPEG JFIF or EXIF),
	/// when the file states one.
	pub density:     Option<f32>,
	/// Frames in one loop of the animation (1 for stills).
	pub frames:      u32,
	/// One loop's duration in ms, with each delay as browsers play it (0 for
	/// stills).
	pub duration_ms: u32,
	/// How many times the animation plays: 0 forever, 1 for stills.
	pub plays:       u32,
	/// The embedded ICC profile's name (empty when it has none), `None`
	/// without a profile. Profiles are not applied.
	pub icc:         Option<String>,
	/// The EXIF orientation, which [`decode`](crate::decode) applies.
	pub orientation: Orientation,
	/// Pages in a multi-page image (1 for single-page images; > 1 for
	/// multi-page TIFFs).
	pub pages:       u32,
	/// Photographic EXIF fields in panel order: `("Camera", "Canon EOS R5")`,
	/// then lens, date, exposure, aperture, ISO and focal length when present.
	pub exif:        Vec<(&'static str, String)>,
}

impl Info {
	/// The whole screen scale (2×–4×) in the image density, or 1 for absent or
	/// print DPI.
	pub fn screen_scale(&self) -> f32 {
		let Some(dpi) = self.density else { return 1.0 };
		let scale = dpi / 72.0;
		let whole = scale.round();
		if (2.0..=4.0).contains(&whole) && (scale - whole).abs() < 0.05 {
			whole
		} else {
			1.0
		}
	}
}

/// How an image stores color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorType {
	/// One gray channel.
	Gray,
	/// Gray with alpha.
	GrayAlpha,
	/// Red, green and blue.
	Rgb,
	/// Red, green, blue and alpha.
	Rgba,
	/// Palette indices.
	Indexed,
	/// Luma and chroma (JPEG).
	YCbCr,
	/// Cyan, magenta, yellow and black inks (JPEG).
	Cmyk,
	/// YCbCr plus black (Adobe JPEG).
	Ycck,
}

impl ColorType {
	/// A display name for metadata panels.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Gray => "Grayscale",
			Self::GrayAlpha => "Grayscale + alpha",
			Self::Rgb => "RGB",
			Self::Rgba => "RGBA",
			Self::Indexed => "Indexed",
			Self::YCbCr => "YCbCr",
			Self::Cmyk => "CMYK",
			Self::Ycck => "YCCK",
		}
	}
}

/// Reads `bytes`' metadata from its headers without decoding pixels.
///
/// Fails with [`Error::Malformed`] for data that is not an image
/// [`Format::sniff`] recognizes, or whose headers are broken.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let format = Format::sniff(bytes)
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")))?;
	read(format, bytes)
}

/// [`info`] for data known to be `format`.
pub fn read(format: Format, bytes: &[u8]) -> Result<Info, Error> {
	let mut info = match format {
		Format::Png => png(bytes),
		Format::Jpeg => jpeg(bytes),
		Format::Gif => gif(bytes),
		Format::Webp => webp(bytes).map(|(info, _)| info),
		Format::Bmp => crate::bmp::info(bytes),
		Format::Ico => crate::ico::info(bytes),
		Format::Tiff => crate::tiff::info(bytes),
		Format::Tga => crate::tga::info(bytes),
		Format::Dds => crate::dds::info(bytes),
		Format::Ktx => crate::ktx::info_ktx(bytes),
		Format::Ktx2 => crate::ktx::info_ktx2(bytes),
		Format::Basis => crate::basis::info(bytes),
		Format::Avif => crate::avif::info(bytes),
		Format::Psd => crate::psd::info(bytes),
		Format::Hdr => crate::hdr::info(bytes),
		#[cfg(target_vendor = "apple")]
		Format::Heif => crate::apple::info_heif(bytes),
		#[cfg(not(target_vendor = "apple"))]
		Format::Heif => Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format"))),
		Format::Jp2 => crate::jp2::info(bytes),
		Format::Cur => crate::ico::info_cur(bytes),
		Format::Icns => crate::icns::info(bytes),
		Format::Ani => crate::ani::info(bytes),
		Format::Pcx => crate::pcx::info(bytes),
		Format::Sgi => crate::sgi::info(bytes),
		Format::SunRas => crate::sunras::info(bytes),
		Format::Xbm => crate::xbm::info(bytes),
		Format::Xpm => crate::xpm::info(bytes),
		Format::Wbmp => crate::wbmp::info(bytes),
		Format::Raw => crate::raw::info(bytes),
		Format::Netpbm => crate::netpbm::info_netpbm(bytes),
		Format::Pfm => crate::netpbm::info_pfm(bytes),
		Format::Qoi => crate::qoi::info(bytes),
		Format::Farbfeld => crate::farbfeld::info(bytes),
		Format::Jxl => crate::jxl::info(bytes),
		Format::Exr => crate::exr::info(bytes),
	}?;
	if info.width == 0 || info.height == 0 {
		return Err(malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")));
	}
	(info.width, info.height) = info.orientation.display_size(info.width, info.height);
	if info.frames <= 1 {
		(info.frames, info.duration_ms, info.plays) = (1, 0, 1);
	}
	if info.pages == 0 {
		info.pages = 1;
	}
	Ok(info)
}

/// The number of pages in `bytes` of `format` (`1` for non-TIFF formats).
pub fn page_count(format: Format, bytes: &[u8]) -> u32 {
	match format {
		Format::Tiff => crate::tiff::page_count(bytes),
		_ => 1,
	}
}

/// Metadata of `page` (0-based) of `bytes` known to be `format`.
///
/// For non-TIFF formats, page `0` delegates to [`read`] and any higher page
/// fails with [`Error::Malformed`].
pub fn info_page(format: Format, bytes: &[u8], page: u32) -> Result<Info, Error> {
	if format != Format::Tiff {
		if page == 0 {
			return read(format, bytes);
		}
		return Err(malformed(aiden_i18n::tr!(
			"error.image_page_out_of_range",
			page = page.saturating_add(1).to_string()
		)));
	}
	let mut info = crate::tiff::info_page(bytes, page)?;
	if info.width == 0 || info.height == 0 {
		return Err(malformed(aiden_i18n::tr!("error.the_image_has_no_pixels")));
	}
	(info.width, info.height) = info.orientation.display_size(info.width, info.height);
	if info.frames <= 1 {
		(info.frames, info.duration_ms, info.plays) = (1, 0, 1);
	}
	if info.pages == 0 {
		info.pages = 1;
	}
	Ok(info)
}

/// The VRML97 texture component class of `bytes` (4.6.11.2).
///
/// 1 intensity, 2 intensity and alpha, 3 RGB, 4 RGBA, told by the file's
/// stored color model rather than its pixel values, so a gray-valued RGB
/// image is still 3 and an opaque RGBA one still 4. A PNG `tRNS` chunk or a
/// GIF transparent index adds alpha. `None` when the headers do not say
/// (broken headers, or a palette whose entries may carry alpha), leaving the
/// caller to judge by the pixels.
pub fn components(format: Format, bytes: &[u8]) -> Option<u8> {
	let (color, keyed) = match format {
		Format::Png => (read(format, bytes).ok()?.color, png_keyed(bytes)),
		Format::Gif => gif_keyed(bytes)
			.map(|(info, keyed)| (info.color, keyed))
			.ok()?,
		_ => (read(format, bytes).ok()?.color, false),
	};
	let palette_alpha = matches!(format, Format::Png | Format::Gif | Format::Bmp);
	Some(match (color, keyed) {
		(ColorType::Gray, false) => 1,
		(ColorType::Gray, true) | (ColorType::GrayAlpha, _) => 2,
		(ColorType::Rgb | ColorType::YCbCr | ColorType::Cmyk | ColorType::Ycck, false) => 3,
		(ColorType::Indexed, false) if palette_alpha => 3,
		(ColorType::Rgb | ColorType::YCbCr | ColorType::Cmyk | ColorType::Ycck, true)
		| (ColorType::Rgba, _) => 4,
		(ColorType::Indexed, true) if palette_alpha => 4,
		(ColorType::Indexed, _) => return None,
	})
}

/// Whether a PNG has a `tRNS` chunk before its image data: a transparent
/// gray or RGB key, or alpha for palette entries.
fn png_keyed(bytes: &[u8]) -> bool {
	let mut at = 8;
	while let Some(head) = bytes.get(at..at + 8) {
		match &head[4..8] {
			b"tRNS" => return true,
			b"IDAT" | b"IEND" => return false,
			_ => {},
		}
		let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
		at = at.saturating_add(12).saturating_add(len);
	}
	false
}

/// An [`Info`] for a `width × height` still of `format` with nothing else
/// known yet.
pub const fn still(format: Format, width: u32, height: u32, depth: u8, color: ColorType) -> Info {
	Info {
		format,
		width,
		height,
		depth,
		color,
		density: None,
		frames: 1,
		duration_ms: 0,
		plays: 1,
		icc: None,
		orientation: Orientation::Normal,
		pages: 1,
		exif: Vec::new(),
	}
}

/// Folds an EXIF block into `info`: orientation, fields and (unless the
/// container stated one) density.
fn apply_exif(info: &mut Info, block: &[u8]) {
	let exif = exif::parse(block);
	info.orientation = exif.orientation.unwrap_or_default();
	info.density = info.density.or(exif.density);
	info.exif = exif.fields;
}

/// An APNG `fcTL` delay in ms: `num / den` seconds, a zero denominator
/// meaning hundredths.
pub fn apng_delay(num: u16, den: u16) -> u32 {
	let den = if den == 0 { 100 } else { u32::from(den) };
	playable_delay((u32::from(num) * 1000 + den / 2) / den)
}

/// PNG: the `png` crate reads the chunks before the image data (`IHDR`,
/// `pHYs`, `iCCP`, `eXIf`, `acTL`); the frame delays come from a walk over
/// every `fcTL` chunk.
fn png(bytes: &[u8]) -> Result<Info, Error> {
	let reader = png::Decoder::new(Cursor::new(bytes))
		.read_info()
		.map_err(malformed)?;
	let header = reader.info();
	let color = match header.color_type {
		png::ColorType::Grayscale => ColorType::Gray,
		png::ColorType::GrayscaleAlpha => ColorType::GrayAlpha,
		png::ColorType::Rgb => ColorType::Rgb,
		png::ColorType::Rgba => ColorType::Rgba,
		png::ColorType::Indexed => ColorType::Indexed,
	};
	let mut info = still(Format::Png, header.width, header.height, header.bit_depth as u8, color);
	info.density = header
		.pixel_dims
		.filter(|d| d.unit == png::Unit::Meter && d.xppu > 0)
		.map(|d| d.xppu as f32 * 0.0254);
	info.icc = header.icc_profile.as_deref().map(|p| {
		icc::name(p).unwrap_or_else(|| {
			tracing::debug!(bytes = p.len(), "ICC profile without a readable name");
			String::new()
		})
	});
	if let Some(block) = header.exif_metadata.as_deref() {
		apply_exif(&mut info, block);
	}
	if let Some(animation) = header.animation_control {
		info.frames = animation.num_frames;
		info.plays = animation.num_plays;
		let mut at = 8;
		while let Some(head) = bytes.get(at..at + 8) {
			let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
			if &head[4..8] == b"fcTL"
				&& let Some(fc) = bytes.get(at + 8..at + 34)
			{
				let delay = apng_delay(
					u16::from_be_bytes([fc[20], fc[21]]),
					u16::from_be_bytes([fc[22], fc[23]]),
				);
				info.duration_ms = info.duration_ms.saturating_add(delay);
			}
			if &head[4..8] == b"IEND" {
				break;
			}
			at = at.saturating_add(12).saturating_add(len);
		}
	}
	Ok(info)
}

/// JPEG: markers up to the start of scan: the frame header (`SOFn`), JFIF
/// density (`APP0`), EXIF (`APP1`), the ICC profile split over `APP2`
/// segments, and Adobe's color transform (`APP14`).
pub fn jpeg(bytes: &[u8]) -> Result<Info, Error> {
	let be16 = |at: usize| {
		bytes
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.map(|&b| usize::from(u16::from_be_bytes(b)))
	};
	let mut frame = None;
	let (mut jfif_density, mut adobe, mut exif) = (None, None, None);
	let mut icc_chunks: Vec<(u8, &[u8])> = Vec::new();
	let mut at = 2;
	loop {
		if bytes.get(at) != Some(&0xff) {
			break;
		}
		while bytes.get(at) == Some(&0xff) {
			at += 1;
		}
		let Some(&marker) = bytes.get(at) else { break };
		at += 1;
		match marker {
			0x01 | 0xd0..=0xd8 => continue,
			0xd9 | 0xda => break,
			_ => {},
		}
		let Some(len) = be16(at).filter(|&len| len >= 2) else {
			break;
		};
		let Some(segment) = bytes.get(at + 2..at + len) else {
			break;
		};
		at += len;
		match marker {
			0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
				if let Some(&[precision, h0, h1, w0, w1, count]) = segment.get(..6) {
					let ids: Vec<u8> = segment[6..]
						.as_chunks::<3>()
						.0
						.iter()
						.map(|c| c[0])
						.collect();
					let size = (u16::from_be_bytes([w0, w1]), u16::from_be_bytes([h0, h1]));
					frame = Some((precision, size, count, ids));
				}
			},
			0xe0 if segment.starts_with(b"JFIF\0") => {
				if let Some(&[_, _, units, x0, x1]) = segment.get(5..10) {
					let dots = f32::from(u16::from_be_bytes([x0, x1]));
					jfif_density = match units {
						1 => Some(dots),
						2 => Some(dots * 2.54),
						_ => None,
					}
					.filter(|&d| d > 0.0);
				}
			},
			0xe1 if exif.is_none() && segment.starts_with(b"Exif\0\0") => exif = Some(segment),
			0xe2 if segment.starts_with(b"ICC_PROFILE\0") && segment.len() > 14 => {
				icc_chunks.push((segment[12], &segment[14..]));
			},
			0xee if segment.starts_with(b"Adobe") => adobe = segment.get(11).copied(),
			_ => {},
		}
	}
	let (precision, (width, height), count, ids) =
		frame.ok_or_else(|| malformed(aiden_i18n::tr!("error.jpeg_without_a_frame_header")))?;
	let color = match count {
		1 => ColorType::Gray,
		3 if adobe == Some(0) || ids == b"RGB" => ColorType::Rgb,
		3 => ColorType::YCbCr,
		4 if adobe == Some(2) => ColorType::Ycck,
		4 => ColorType::Cmyk,
		_ => {
			return Err(malformed(aiden_i18n::tr!(
				"error.unsupported_jpeg_with_components",
				count = count.to_string()
			)));
		},
	};
	let mut info = still(Format::Jpeg, u32::from(width), u32::from(height), precision, color);
	info.density = jfif_density;
	if let Some(block) = exif {
		apply_exif(&mut info, block);
	}
	if !icc_chunks.is_empty() {
		icc_chunks.sort_by_key(|&(sequence, _)| sequence);
		let profile: Vec<u8> = icc_chunks
			.iter()
			.flat_map(|(_, chunk)| chunk.iter().copied())
			.collect();
		info.icc = Some(icc::name(&profile).unwrap_or_else(|| {
			tracing::debug!(bytes = profile.len(), "ICC profile without a readable name");
			String::new()
		}));
	}
	Ok(info)
}

/// GIF: the logical screen, then every block: graphic control extensions
/// (delays), the Netscape looping extension, and image descriptors whose
/// LZW data is skipped sub-block by sub-block. Only complete frames count.
fn gif(bytes: &[u8]) -> Result<Info, Error> {
	gif_keyed(bytes).map(|(info, _)| info)
}

/// [`gif`] and whether any graphic control extension names a transparent
/// index.
fn gif_keyed(bytes: &[u8]) -> Result<(Info, bool), Error> {
	let mut keyed = false;
	let le16 = |at: usize| {
		bytes
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.map(|&b| u16::from_le_bytes(b))
	};
	let (Some(width), Some(height), Some(&packed)) = (le16(6), le16(8), bytes.get(10)) else {
		return Err(malformed(aiden_i18n::tr!("error.truncated_gif_header")));
	};
	let mut info = still(Format::Gif, u32::from(width), u32::from(height), 8, ColorType::Indexed);
	let table = |packed: u8| {
		if packed & 0x80 == 0 {
			0
		} else {
			3 << ((packed & 7) + 1)
		}
	};
	// Skips the sub-blocks starting at `at`; the offset after the terminator.
	let skip = |mut at: usize| -> Option<usize> {
		loop {
			let len = usize::from(*bytes.get(at)?);
			at += 1 + len;
			if len == 0 {
				return (at <= bytes.len()).then_some(at);
			}
		}
	};
	let (mut frames, mut duration, mut delay) = (0u32, 0u32, 0u16);
	let mut at = 13 + table(packed);
	while let Some(&block) = bytes.get(at) {
		match block {
			0x21 => {
				let Some(&label) = bytes.get(at + 1) else {
					break;
				};
				if label == 0xf9 && bytes.get(at + 2) == Some(&4) {
					keyed |= bytes.get(at + 3).is_some_and(|&flags| flags & 1 != 0);
					delay = le16(at + 4).unwrap_or(0);
				}
				if label == 0xff
					&& bytes.get(at + 2) == Some(&11)
					&& matches!(bytes.get(at + 3..at + 14), Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0"))
					&& bytes.get(at + 14) == Some(&3)
					&& bytes.get(at + 15) == Some(&1)
					&& let Some(loops) = le16(at + 16)
				{
					info.plays = if loops == 0 { 0 } else { u32::from(loops) + 1 };
				}
				let Some(next) = skip(at + 2) else { break };
				at = next;
			},
			0x2c => {
				let Some(&local) = bytes.get(at + 9) else {
					break;
				};
				// Descriptor, local table, LZW minimum code size, data.
				let Some(next) = skip(at + 10 + table(local) + 1) else {
					break;
				};
				at = next;
				frames += 1;
				duration = duration.saturating_add(playable_delay(u32::from(delay) * 10));
				delay = 0;
			},
			_ => break,
		}
	}
	info.frames = frames;
	info.duration_ms = duration;
	Ok((info, keyed))
}

/// One `ANMF` frame header of an animated WebP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebpFrame {
	/// Left edge on the canvas, in px.
	pub x:       u32,
	/// Top edge, in px.
	pub y:       u32,
	/// Width in px.
	pub width:   u32,
	/// Height in px.
	pub height:  u32,
	/// Delay in ms as stored.
	pub delay:   u32,
	/// Whether the frame's area is cleared after it shows.
	pub dispose: bool,
	/// Whether the frame is alpha-blended over the canvas (else it replaces).
	pub blend:   bool,
}

/// WebP: the RIFF chunks: `VP8X` (canvas and feature flags), `VP8 `/`VP8L`
/// (a simple file's size), `ANIM` (looping), each `ANMF` frame header,
/// `ICCP` and `EXIF`. Also returns the frame headers, for
/// [`decode_frames`](crate::decode_frames).
pub fn webp(bytes: &[u8]) -> Result<(Info, Vec<WebpFrame>), Error> {
	let le24 = |b: &[u8]| u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16;
	let mut size = None;
	let (mut alpha, mut plays) = (false, 1);
	let (mut icc, mut exif) = (None, None);
	let mut frames = Vec::new();
	let mut at = 12;
	while let Some(head) = bytes.get(at..at + 8) {
		let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
		let Some(data) = bytes.get(at + 8..(at + 8).saturating_add(len)) else {
			break;
		};
		match &head[..4] {
			b"VP8X" if data.len() >= 10 => {
				alpha |= data[0] & 0x10 != 0;
				size = Some((le24(&data[4..7]) + 1, le24(&data[7..10]) + 1));
			},
			b"VP8 " if size.is_none() && data.len() >= 10 && data[3..6] == [0x9d, 0x01, 0x2a] => {
				let side = |at: usize| u32::from(u16::from_le_bytes([data[at], data[at + 1]]) & 0x3fff);
				size = Some((side(6), side(8)));
			},
			b"VP8L" if size.is_none() && data.len() >= 5 && data[0] == 0x2f => {
				let bits = u32::from_le_bytes([data[1], data[2], data[3], data[4]]);
				alpha |= bits >> 28 & 1 != 0;
				size = Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1));
			},
			b"ALPH" => alpha = true,
			b"ANIM" if data.len() >= 6 => plays = u32::from(u16::from_le_bytes([data[4], data[5]])),
			b"ANMF" if data.len() >= 16 => frames.push(WebpFrame {
				x:       le24(&data[0..3]) * 2,
				y:       le24(&data[3..6]) * 2,
				width:   le24(&data[6..9]) + 1,
				height:  le24(&data[9..12]) + 1,
				delay:   le24(&data[12..15]),
				dispose: data[15] & 1 != 0,
				blend:   data[15] & 2 == 0,
			}),
			b"ICCP" => icc = Some(data),
			b"EXIF" => exif = Some(data),
			_ => {},
		}
		at = at
			.saturating_add(8)
			.saturating_add(len)
			.saturating_add(len & 1);
	}
	let (width, height) =
		size.ok_or_else(|| malformed(aiden_i18n::tr!("error.webp_without_an_image")))?;
	let mut info = still(
		Format::Webp,
		width,
		height,
		8,
		if alpha {
			ColorType::Rgba
		} else {
			ColorType::Rgb
		},
	);
	info.icc = icc.map(|p| {
		icc::name(p).unwrap_or_else(|| {
			tracing::debug!(bytes = p.len(), "ICC profile without a readable name");
			String::new()
		})
	});
	if let Some(block) = exif {
		apply_exif(&mut info, block);
	}
	if !frames.is_empty() {
		info.frames = u32::try_from(frames.len()).unwrap_or(u32::MAX);
		info.plays = plays;
		info.duration_ms = frames
			.iter()
			.fold(0u32, |sum, f| sum.saturating_add(playable_delay(f.delay)));
	}
	Ok((info, frames))
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::exif::tests::{Rng, ascii, rational, short, tiff};

	/// A PNG with the extra chunks `extra` spliced in after `IHDR`.
	pub fn png_with(width: u32, height: u32, extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
		let mut out = Vec::new();
		let mut encoder = png::Encoder::new(&mut out, width, height);
		encoder.set_color(png::ColorType::Rgba);
		let mut writer = encoder.write_header().unwrap();
		for (kind, data) in extra {
			writer
				.write_chunk(png::chunk::ChunkType(**kind), data)
				.unwrap();
		}
		writer
			.write_image_data(&vec![0; (width * height * 4) as usize])
			.unwrap();
		writer.finish().unwrap();
		out
	}

	/// A 1×1 PNG of `color` with `pixel`, plus a `tRNS` chunk when given.
	fn png_of(color: png::ColorType, pixel: &[u8], trns: Option<&[u8]>) -> Vec<u8> {
		let mut out = Vec::new();
		let mut encoder = png::Encoder::new(&mut out, 1, 1);
		encoder.set_color(color);
		if color == png::ColorType::Indexed {
			encoder.set_palette(vec![10, 20, 30]);
		}
		if let Some(trns) = trns {
			encoder.set_trns(trns.to_vec());
		}
		let mut writer = encoder.write_header().unwrap();
		writer.write_image_data(pixel).unwrap();
		writer.finish().unwrap();
		out
	}

	#[test]
	fn components_follow_the_stored_color_model_not_the_pixels() {
		use png::ColorType as C;
		let class = |bytes: Vec<u8>| components(Format::sniff(&bytes).unwrap(), &bytes);
		assert_eq!(class(png_of(C::Grayscale, &[80], None)), Some(1));
		assert_eq!(class(png_of(C::Grayscale, &[80], Some(&[0, 9]))), Some(2));
		// Opaque, yet the file stores alpha.
		assert_eq!(class(png_of(C::GrayscaleAlpha, &[80, 255], None)), Some(2));
		// Gray values, yet the file stores color.
		assert_eq!(class(png_of(C::Rgb, &[80, 80, 80], None)), Some(3));
		assert_eq!(class(png_of(C::Rgb, &[80, 80, 80], Some(&[0, 1, 0, 2, 0, 3]))), Some(4));
		assert_eq!(class(png_of(C::Rgba, &[80, 80, 80, 255], None)), Some(4));
		assert_eq!(class(png_of(C::Indexed, &[0], None)), Some(3));
		assert_eq!(class(png_of(C::Indexed, &[0], Some(&[255]))), Some(4));
		assert_eq!(class(jpeg_with(&[], 1, 1, &[1])), Some(1));
		assert_eq!(class(jpeg_with(&[], 1, 1, &[1, 2, 3])), Some(3));
		assert_eq!(class(gif_with(&[0], None)), Some(3));
		let mut keyed = Vec::new();
		{
			let mut encoder = gif::Encoder::new(&mut keyed, 1, 1, &[0, 0, 0, 9, 9, 9]).unwrap();
			let frame = gif::Frame::from_indexed_pixels(1, 1, vec![0], Some(1));
			encoder.write_frame(&frame).unwrap();
		}
		assert_eq!(class(keyed), Some(4));
		assert_eq!(components(Format::Png, b"broken"), None);
	}

	#[test]
	fn png_density_comes_from_phys() {
		// 5669 px per metre is 144 dpi.
		let phys = [5669u32.to_be_bytes(), 5669u32.to_be_bytes()].concat();
		let bytes = png_with(3, 2, &[(b"pHYs", [phys.as_slice(), &[1]].concat())]);
		let info = info(&bytes).unwrap();
		assert_eq!((info.format, info.width, info.height), (Format::Png, 3, 2));
		assert_eq!((info.depth, info.color), (8, ColorType::Rgba));
		assert!((info.density.unwrap() - 144.0).abs() < 0.01, "{:?}", info.density);
		assert_eq!((info.frames, info.duration_ms, info.plays), (1, 0, 1));
		// An aspect-ratio-only pHYs (unit 0) states no density.
		let aspect = png_with(1, 1, &[(b"pHYs", [phys.as_slice(), &[0]].concat())]);
		assert_eq!(super::info(&aspect).unwrap().density, None);
	}

	#[test]
	fn png_exif_orients_the_reported_size() {
		let block = tiff(false, &[(0x0112, 3, 1, short(false, 8))], &[]);
		let bytes = png_with(3, 2, &[(b"eXIf", block)]);
		let info = info(&bytes).unwrap();
		assert_eq!(info.orientation, Orientation::Rotate270);
		assert_eq!((info.width, info.height), (2, 3));
	}

	/// A minimal JPEG header: SOI, the given segments, a baseline SOF0 of
	/// `width × height` with `components`, then SOS.
	fn jpeg_with(segments: &[(u8, Vec<u8>)], width: u16, height: u16, components: &[u8]) -> Vec<u8> {
		let mut out = vec![0xff, 0xd8];
		let mut push = |marker: u8, data: &[u8]| {
			out.extend_from_slice(&[0xff, marker]);
			out.extend_from_slice(&(data.len() as u16 + 2).to_be_bytes());
			out.extend_from_slice(data);
		};
		for (marker, data) in segments {
			push(*marker, data);
		}
		let mut sof = vec![8];
		sof.extend_from_slice(&height.to_be_bytes());
		sof.extend_from_slice(&width.to_be_bytes());
		sof.push(components.len() as u8);
		for &id in components {
			sof.extend_from_slice(&[id, 0x11, 0]);
		}
		push(0xc0, &sof);
		push(0xda, &[0]);
		out
	}

	#[test]
	fn jpeg_headers_give_density_icc_exif_and_color() {
		let jfif =
			[b"JFIF\0".as_slice(), &[1, 2, 1], &300u16.to_be_bytes(), &300u16.to_be_bytes(), &[0, 0]]
				.concat();
		let profile = icc::tests::profile(&icc::tests::desc_v2("Display P3"));
		let (first, second) = profile.split_at(100);
		let icc_segment =
			|seq: u8, data: &[u8]| (0xe2, [b"ICC_PROFILE\0".as_slice(), &[seq, 2], data].concat());
		let exif_block = tiff(
			true,
			&[
				(0x0112, 3, 1, short(true, 6)),
				(0x010f, 2, 6, ascii("Apple")),
				(0x0110, 2, 14, ascii("iPhone 15 Pro")),
			],
			&[(0x829d, 5, 1, rational(true, 18, 10))],
		);
		let bytes = jpeg_with(
			&[
				(0xe0, jfif),
				(0xe1, [b"Exif\0\0".as_slice(), &exif_block].concat()),
				// Out of order on purpose: chunks join by sequence number.
				icc_segment(2, second),
				icc_segment(1, first),
			],
			40,
			30,
			&[1, 2, 3],
		);
		let info = info(&bytes).unwrap();
		assert_eq!((info.format, info.width, info.height), (Format::Jpeg, 30, 40));
		assert_eq!((info.depth, info.color), (8, ColorType::YCbCr));
		assert_eq!(info.density, Some(300.0));
		assert_eq!(info.icc.as_deref(), Some("Display P3"));
		assert_eq!(info.orientation, Orientation::Rotate90);
		assert_eq!(info.exif, [
			("Camera", "Apple iPhone 15 Pro".to_owned()),
			("Aperture", "ƒ/1.8".to_owned())
		]);
	}

	#[test]
	fn jpeg_color_models_follow_components_and_adobe() {
		let adobe = |transform: u8| (0xee, [b"Adobe".as_slice(), &[0; 6], &[transform]].concat());
		let color = |segments: &[(u8, Vec<u8>)], ids: &[u8]| {
			info(&jpeg_with(segments, 1, 1, ids)).unwrap().color
		};
		assert_eq!(color(&[], &[1]), ColorType::Gray);
		assert_eq!(color(&[], b"RGB"), ColorType::Rgb);
		assert_eq!(color(&[adobe(0)], &[1, 2, 3]), ColorType::Rgb);
		assert_eq!(color(&[adobe(0)], &[1, 2, 3, 4]), ColorType::Cmyk);
		assert_eq!(color(&[adobe(2)], &[1, 2, 3, 4]), ColorType::Ycck);
		assert!(info(&jpeg_with(&[], 1, 1, &[1, 2])).is_err());
		assert!(info(&jpeg_with(&[], 0, 1, &[1])).is_err(), "no pixels");
	}

	#[test]
	fn exif_density_is_the_fallback_to_jfif() {
		let exif_block = tiff(true, &[(0x011a, 5, 1, rational(true, 144, 1))], &[]);
		let segment = (0xe1, [b"Exif\0\0".as_slice(), &exif_block].concat());
		assert_eq!(
			info(&jpeg_with(std::slice::from_ref(&segment), 1, 1, &[1]))
				.unwrap()
				.density,
			Some(144.0)
		);
		let jfif = (
			0xe0,
			[b"JFIF\0".as_slice(), &[1, 2, 1], &72u16.to_be_bytes(), &72u16.to_be_bytes(), &[0, 0]]
				.concat(),
		);
		assert_eq!(
			info(&jpeg_with(&[jfif, segment], 1, 1, &[1]))
				.unwrap()
				.density,
			Some(72.0)
		);
	}

	/// An animated GIF of `delays` (hundredths), 2×2, looping `loops` times
	/// (`None`: no Netscape extension).
	pub fn gif_with(delays: &[u16], loops: Option<u16>) -> Vec<u8> {
		let mut out = Vec::new();
		{
			let mut encoder = gif::Encoder::new(&mut out, 2, 2, &[0, 0, 0, 255, 255, 255]).unwrap();
			if let Some(loops) = loops {
				encoder
					.set_repeat(if loops == 0 {
						gif::Repeat::Infinite
					} else {
						gif::Repeat::Finite(loops)
					})
					.unwrap();
			}
			for &delay in delays {
				let mut frame = gif::Frame::from_indexed_pixels(2, 2, vec![0, 1, 1, 0], None);
				frame.delay = delay;
				encoder.write_frame(&frame).unwrap();
			}
		}
		out
	}

	#[test]
	fn gif_frames_duration_and_loops_without_decoding() {
		let info = info(&gif_with(&[5, 0, 20], Some(0))).unwrap();
		assert_eq!((info.width, info.height, info.color), (2, 2, ColorType::Indexed));
		// 50 ms, 0 → 100 ms as browsers play it, 200 ms.
		assert_eq!((info.frames, info.duration_ms, info.plays), (3, 350, 0));
		assert_eq!(super::info(&gif_with(&[5, 5], Some(2))).unwrap().plays, 3);
		assert_eq!(super::info(&gif_with(&[5, 5], None)).unwrap().plays, 1);
		let still = super::info(&gif_with(&[30], None)).unwrap();
		assert_eq!((still.frames, still.duration_ms), (1, 0));
	}

	#[test]
	fn truncated_gifs_count_complete_frames_only() {
		let bytes = gif_with(&[5; 4], None);
		let mut last = 0;
		for len in 13..bytes.len() {
			let frames = info(&bytes[..len]).map_or_default(|i| i.frames);
			assert!(frames >= last && frames <= 4, "frames never regress with more data");
			last = frames;
		}
		assert_eq!(info(&bytes).unwrap().frames, 4);
	}

	#[test]
	fn every_prefix_and_mutation_of_valid_headers_is_safe() {
		let exif_block = tiff(true, &[(0x0112, 3, 1, short(true, 3))], &[]);
		let seeds = [
			png_with(2, 2, &[(b"eXIf", exif_block.clone())]),
			jpeg_with(&[(0xe1, [b"Exif\0\0".as_slice(), &exif_block].concat())], 2, 2, &[1, 2, 3]),
			gif_with(&[1, 2, 3], Some(1)),
		];
		for seed in &seeds {
			for len in 0..seed.len() {
				let _ = info(&seed[..len]);
			}
		}
		let mut rng = Rng(42);
		for round in 0..6_000 {
			let mut bytes = seeds[round % seeds.len()].clone();
			for _ in 0..=rng.below(4) {
				let at = rng.below(bytes.len());
				bytes[at] = rng.next() as u8;
			}
			let _ = info(&bytes);
		}
	}
}
