//! Radiance HDR (RGBE): the header's `FORMAT` (`32-bit_rle_rgbe` or
//! `32-bit_rle_xyze`), any of the eight resolution-line orientations, and
//! flat, old-style run-length and adaptive run-length scanlines. Radiance
//! is tone-mapped to 8-bit sRGB by [`texture::tonemap`].
//!
//! Pixel values are shown as stored: the header's `EXPOSURE` records what
//! was already applied to them.

use aiden_color::Rgba;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed, texture,
};

/// The longest header accepted, in bytes (real headers are a few hundred).
const MAX_HEADER: usize = 1 << 16;

/// Whether `bytes` start with a Radiance header's magic line.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(b"#?RADIANCE\n")
		|| bytes.starts_with(b"#?RGBE\n")
		|| bytes.starts_with(b"#?AUTOPANO\n")
		|| (bytes.starts_with(b"#?") && Header::read(bytes).is_ok())
}

/// The header and resolution line.
#[derive(Clone, Copy, Debug)]
struct Header {
	/// Whether pixels are CIE XYZ rather than RGB.
	xyz:       bool,
	/// Scanlines in the file.
	scanlines: usize,
	/// Pixels per scanline.
	length:    usize,
	/// The resolution line's orientation.
	layout:    Layout,
	/// Where pixel data starts.
	data:      usize,
}

/// How scanlines map onto the picture: the resolution line names the slow
/// axis first, each with the direction coordinates run (`-Y` top to bottom,
/// `+X` left to right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
	/// Scanlines are columns (`±X` first).
	transposed: bool,
	/// Scanlines advance upward (`+Y`) or, transposed, leftward (`-X`).
	slow_back:  bool,
	/// Pixels advance leftward (`-X`) or, transposed, upward (`+Y`).
	fast_back:  bool,
}

impl Header {
	fn read(bytes: &[u8]) -> Result<Self, Error> {
		let head = &bytes[..bytes.len().min(MAX_HEADER)];
		if !head.starts_with(b"#?") {
			return Err(malformed(aiden_i18n::tr!("error.not_a_radiance_hdr_image")));
		}
		let mut at = 0;
		let mut xyz = false;
		line(head, &mut at)?;
		loop {
			let text = line(head, &mut at)?;
			if text.trim_ascii().is_empty() {
				break;
			}
			if let Some(format) = text.strip_prefix(b"FORMAT=") {
				match format.trim_ascii() {
					b"32-bit_rle_rgbe" => xyz = false,
					b"32-bit_rle_xyze" => xyz = true,
					_ => {
						return Err(malformed(aiden_i18n::tr!(
							"error.unsupported_radiance_pixel_format"
						)));
					},
				}
			}
		}
		let resolution = line(head, &mut at)?;
		let text = std::str::from_utf8(resolution)
			.map_err(|_| malformed(aiden_i18n::tr!("error.bad_radiance_resolution")))?;
		let mut fields = text.split_ascii_whitespace();
		let mut axis = || -> Option<(u8, bool, usize)> {
			let name = fields.next()?.as_bytes();
			let size = fields.next()?.parse().ok()?;
			match name {
				&[sign @ (b'+' | b'-'), axis @ (b'X' | b'Y')] => Some((axis, sign == b'+', size)),
				_ => None,
			}
		};
		let bad = || malformed(aiden_i18n::tr!("error.bad_radiance_resolution"));
		let (slow, slow_plus, scanlines) = axis().ok_or_else(bad)?;
		let (fast, fast_plus, length) = axis().ok_or_else(bad)?;
		if slow == fast {
			return Err(bad());
		}
		let transposed = slow == b'X';
		// Normal: `-Y` rows run down, `+X` pixels run right.
		let layout = if transposed {
			Layout { transposed, slow_back: !slow_plus, fast_back: fast_plus }
		} else {
			Layout { transposed, slow_back: slow_plus, fast_back: !fast_plus }
		};
		Ok(Self { xyz, scanlines, length, layout, data: at })
	}

	/// The picture's `(width, height)`.
	const fn size(&self) -> (usize, usize) {
		if self.layout.transposed {
			(self.scanlines, self.length)
		} else {
			(self.length, self.scanlines)
		}
	}
}

/// The header line starting at `*at` (without its newline), moving `*at`
/// past it.
fn line<'a>(head: &'a [u8], at: &mut usize) -> Result<&'a [u8], Error> {
	let rest = head.get(*at..).unwrap_or_default();
	let end = rest
		.iter()
		.position(|&b| b == b'\n')
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_radiance_header")))?;
	*at += end + 1;
	Ok(&rest[..end])
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let header = Header::read(bytes)?;
	let (width, height) = header.size();
	let (Ok(width), Ok(height)) = (u32::try_from(width), u32::try_from(height)) else {
		return Err(Error::TooLarge);
	};
	Ok(still(Format::Hdr, width, height, 32, ColorType::Rgb))
}

/// Decodes and tone-maps the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let header = Header::read(bytes)?;
	let (w, h) = header.size();
	let (width, height) = admit(w, h, limits)?;
	let mut data = bytes.get(header.data..).unwrap_or_default();
	let length = header.length;
	let mut scanline = vec![[0u8; 4]; length];
	let mut linear = vec![Rgba::default(); w * h];
	let layout = header.layout;
	for s in 0..header.scanlines {
		data = read_scanline(data, &mut scanline)?;
		for (p, &rgbe) in scanline.iter().enumerate() {
			let slow = if layout.slow_back {
				header.scanlines - 1 - s
			} else {
				s
			};
			let fast = if layout.fast_back { length - 1 - p } else { p };
			let (x, y) = if layout.transposed {
				(slow, fast)
			} else {
				(fast, slow)
			};
			let color = rgbe_to_float(rgbe);
			linear[y * w + x] = if header.xyz {
				xyz_to_srgb(color)
			} else {
				color
			};
		}
	}
	let pixels = texture::tonemap(&linear);
	Ok(Bitmap { width, height, pixels })
}

/// One RGBE pixel as linear `[r, g, b, 1]` (Radiance's `colr_color`:
/// mantissas centered in their step).
fn rgbe_to_float([r, g, b, e]: [u8; 4]) -> Rgba {
	if e == 0 {
		return Rgba([0.0, 0.0, 0.0, 1.0]);
	}
	let scale = 2f32.powi(i32::from(e) - (128 + 8));
	let channel = |c: u8| (f32::from(c) + 0.5) * scale;
	Rgba([channel(r), channel(g), channel(b), 1.0])
}

/// CIE XYZ (D65) → linear sRGB.
fn xyz_to_srgb(Rgba([x, y, z, a]): Rgba) -> Rgba {
	Rgba([
		3.240_454_2f32.mul_add(x, (-1.537_138_5f32).mul_add(y, -0.498_531_4 * z)),
		(-0.969_266f32).mul_add(x, 1.876_010_8f32.mul_add(y, 0.041_556 * z)),
		0.055_643_4f32.mul_add(x, (-0.204_025_9f32).mul_add(y, 1.057_225_2 * z)),
		a,
	])
}

/// Reads one scanline of `out.len()` pixels from the start of `data`,
/// returning what follows it.
fn read_scanline<'a>(data: &'a [u8], out: &mut [[u8; 4]]) -> Result<&'a [u8], Error> {
	let truncated = || malformed(aiden_i18n::tr!("error.truncated_radiance_pixel_data"));
	let length = out.len();
	// Adaptive run-length scanlines start `2 2` and the length (8 ≤ n < 2¹⁵).
	if (8..0x8000).contains(&length)
		&& let Some(&[2, 2, hi, lo]) = data.get(..4)
		&& hi & 0x80 == 0
	{
		if usize::from(u16::from_be_bytes([hi, lo])) != length {
			return Err(malformed(aiden_i18n::tr!("error.radiance_scanline_length_mismatch")));
		}
		return adaptive(data, out);
	}
	// Flat pixels, where `1 1 1 n` repeats the previous pixel n times (the
	// count's bytes shift by 8 bits per consecutive repeat).
	let mut at = 0;
	let mut x = 0;
	let mut shift = 0;
	while x < length {
		let &px = data
			.get(at..)
			.and_then(<[u8]>::first_chunk::<4>)
			.ok_or_else(truncated)?;
		at += 4;
		if px[..3] == [1, 1, 1] {
			let previous = x
				.checked_sub(1)
				.and_then(|p| out.get(p).copied())
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.radiance_repeat_without_a_pixel")))?;
			let count = usize::from(px[3])
				.checked_shl(shift)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.radiance_repeat_too_long")))?;
			let end = x.checked_add(count).filter(|&end| end <= length);
			let end =
				end.ok_or_else(|| malformed(aiden_i18n::tr!("error.radiance_run_overflows")))?;
			out[x..end].fill(previous);
			x = end;
			shift += 8;
		} else {
			out[x] = px;
			x += 1;
			shift = 0;
		}
	}
	Ok(data.get(at..).unwrap_or_default())
}

/// Reads an adaptive run-length scanline (its 4-byte start already
/// checked): each channel in turn, as runs (`128 + n`, value) and literals
/// (`n`, n values).
fn adaptive<'a>(data: &'a [u8], out: &mut [[u8; 4]]) -> Result<&'a [u8], Error> {
	let truncated = || malformed(aiden_i18n::tr!("error.truncated_radiance_pixel_data"));
	let overflow = || malformed(aiden_i18n::tr!("error.radiance_run_overflows"));
	let mut at = 4;
	for channel in 0..4 {
		let mut x = 0;
		while x < out.len() {
			let &code = data.get(at).ok_or_else(truncated)?;
			at += 1;
			if code > 128 {
				let run = usize::from(code - 128);
				let &value = data.get(at).ok_or_else(truncated)?;
				at += 1;
				for p in out.get_mut(x..x + run).ok_or_else(overflow)? {
					p[channel] = value;
				}
				x += run;
			} else {
				let run = usize::from(code);
				if run == 0 {
					return Err(malformed(aiden_i18n::tr!("error.empty_radiance_run")));
				}
				let values = data.get(at..at + run).ok_or_else(truncated)?;
				at += run;
				for (p, &value) in out
					.get_mut(x..x + run)
					.ok_or_else(overflow)?
					.iter_mut()
					.zip(values)
				{
					p[channel] = value;
				}
				x += run;
			}
		}
	}
	Ok(data.get(at..).unwrap_or_default())
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use super::*;
	use crate::decode;

	fn file(resolution: &str, body: &[u8]) -> Vec<u8> {
		let mut out = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nEXPOSURE=2\n\n".to_vec();
		out.extend(resolution.as_bytes());
		out.push(b'\n');
		out.extend(body);
		out
	}

	/// RGBE for 1.0 is mantissa 128 at exponent 129; 0.5 at exponent 128.
	const ONE: [u8; 4] = [128, 0, 0, 129];
	const HALF_GREEN: [u8; 4] = [0, 128, 0, 128];

	fn pixels(bytes: &[u8]) -> Vec<Rgba8> {
		assert_eq!(Format::sniff(bytes), Some(Format::Hdr));
		decode(Format::Hdr, bytes, Limits::NONE).unwrap().pixels
	}

	#[test]
	fn flat_pixels_and_orientations() {
		// Zero mantissas read as half a step, as in Radiance.
		let red = Rgba8([255, 13, 13, 255]);
		let green = Rgba8([6, 188, 6, 255]);
		let body = [ONE, HALF_GREEN].concat();
		assert_eq!(pixels(&file("-Y 1 +X 2", &body)), [red, green]);
		assert_eq!(pixels(&file("-Y 1 -X 2", &body)), [green, red]);
		assert_eq!(pixels(&file("+Y 2 +X 1", &body)), [green, red]);
		let column = decode(Format::Hdr, &file("+X 2 -Y 1", &body), Limits::NONE).unwrap();
		assert_eq!((column.width, column.height), (2, 1));
		assert_eq!(column.pixels, [red, green]);
		let meta = crate::info(&file("+X 2 +Y 3", &[])).unwrap();
		assert_eq!((meta.width, meta.height), (2, 3));
	}

	#[test]
	fn old_style_repeats() {
		let body = [ONE, [1, 1, 1, 2], [0, 0, 0, 0]].concat();
		let red = Rgba8([255, 13, 13, 255]);
		assert_eq!(pixels(&file("-Y 1 +X 4", &body)), [red, red, red, Rgba8([0, 0, 0, 255])]);
	}

	#[test]
	fn adaptive_run_length() {
		// Ten pixels: red mantissa as a run, green as literals, exponents a run.
		let mut body = vec![2, 2, 0, 10];
		body.extend([128 + 10, 128]);
		body.extend([128 + 10, 0]);
		body.push(10);
		body.extend([0, 128, 0, 128, 0, 128, 0, 128, 0, 128]);
		body.extend([128 + 10, 129]);
		let px = pixels(&file("-Y 1 +X 10", &body));
		assert_eq!(px[0], Rgba8([255, 13, 13, 255]));
		assert_eq!(px[1], Rgba8([255, 13, 255, 255]));
		assert_eq!(px[0..10].iter().filter(|p| p.0[2] == 255).count(), 5);
	}

	#[test]
	fn bright_images_roll_off() {
		// 4.0 (exponent 131) next to 0.25: both visible, the bright one white.
		let body = [[128, 128, 128, 131], [128, 128, 128, 127]].concat();
		let px = pixels(&file("-Y 1 +X 2", &body));
		assert_eq!(px[0], Rgba8([255, 255, 255, 255]));
		assert!(px[1].0[0] > 60 && px[1].0[0] < 137, "{:?}", px[1]);
	}

	#[test]
	fn malformed_input_errors() {
		let bytes = file("-Y 2 +X 2", &[ONE, ONE, ONE, ONE].concat());
		assert!(decode(Format::Hdr, &bytes, Limits::NONE).is_ok());
		for cut in 0..bytes.len() {
			assert!(decode(Format::Hdr, &bytes[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert!(decode(Format::Hdr, &file("-Y 1 -Y 1", &ONE), Limits::NONE).is_err());
		assert!(decode(Format::Hdr, &file("-Y 1 +X 1", &[1, 1, 1, 1]), Limits::NONE).is_err());
		let overflow = file("-Y 1 +X 8", &[2, 2, 0, 8, 128 + 9, 0]);
		assert!(decode(Format::Hdr, &overflow, Limits::NONE).is_err());
		assert_eq!(
			decode(Format::Hdr, &bytes, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
	}
}
