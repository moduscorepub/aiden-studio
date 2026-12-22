//! ICO (Windows icons, and CUR cursors): a directory of images, of which the
//! largest (then the deepest) is shown, whether stored as a PNG or as a DIB
//! with its AND mask ([`crate::bmp::decode_icon`]).

use crate::{Bitmap, ColorType, Error, Format, Info, Limits, bmp, info::still, malformed};

/// One directory entry: where its image sits and what it claims to be.
struct Entry<'a> {
	/// Width in px.
	width:  u32,
	/// Height in px.
	height: u32,
	/// Bits per pixel (0: unstated).
	bpp:    u16,
	/// The image: a PNG or a DIB.
	data:   &'a [u8],
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
	Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

/// Whether `bytes` start like an icon file: type 1 with a directory of at
/// least one entry that fits.
pub fn sniff(bytes: &[u8]) -> bool {
	let count = u16_at(bytes, 4).map_or_default(usize::from);
	bytes.starts_with(&[0, 0, 1, 0]) && count > 0 && bytes.len() >= 6 + 16 * count
}

/// Whether `bytes` start like a Windows cursor file: type 2 with a directory
/// of at least one entry pointing to image bytes after the directory.
pub fn sniff_cur(bytes: &[u8]) -> bool {
	let count = u16_at(bytes, 4).map_or_default(usize::from);
	if !bytes.starts_with(&[0, 0, 2, 0]) || count == 0 {
		return false;
	}
	let Some(dir_end) = count.checked_mul(16).and_then(|n| n.checked_add(6)) else {
		return false;
	};
	if bytes.len() < dir_end {
		return false;
	}
	(0..count).any(|i| {
		let at = 6 + 16 * i;
		let size = u32_at(bytes, at + 8).unwrap_or(0) as usize;
		let offset = u32_at(bytes, at + 12).unwrap_or(0) as usize;
		size > 0 && offset >= dir_end && offset < bytes.len()
	})
}

/// The entry shown: the largest, then the deepest.
fn pick(bytes: &[u8]) -> Result<Entry<'_>, Error> {
	let kind = u16_at(bytes, 2);
	if !bytes.starts_with(&[0, 0]) || !matches!(kind, Some(1 | 2)) {
		return Err(malformed(aiden_i18n::tr!("error.not_an_ico_image")));
	}
	let is_cur = kind == Some(2);
	let count = usize::from(u16_at(bytes, 4).unwrap_or(0));
	let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
	let mut best: Option<Entry<'_>> = None;
	for i in 0..count {
		let at = 6 + 16 * i;
		let Some(e) = bytes.get(at..at + 16) else {
			break;
		};
		let (Some(size), Some(offset)) = (u32_at(e, 8), u32_at(e, 12)) else {
			continue;
		};
		let start = offset as usize;
		let end = start.saturating_add(size as usize).min(bytes.len());
		let Some(data) = bytes.get(start..end).filter(|d| !d.is_empty()) else {
			continue;
		};
		// CUR stores hotspot X/Y at bytes 4..8 instead of planes/bpp.
		let bpp = if is_cur {
			if is_png(data) {
				32
			} else {
				bmp::dib(data, true).map_or(0, |d| d.bpp)
			}
		} else {
			u16_at(e, 6).unwrap_or(0)
		};
		let entry = Entry { width: side(e[0]), height: side(e[1]), bpp, data };
		let better = best.as_ref().is_none_or(|b| {
			let area = |e: &Entry<'_>| u64::from(e.width) * u64::from(e.height);
			(area(&entry), entry.bpp) > (area(b), b.bpp)
		});
		if better {
			best = Some(entry);
		}
	}
	best.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_icon_has_no_images")))
}

/// Whether an entry's image is a PNG.
fn is_png(data: &[u8]) -> bool {
	data.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// An icon or cursor's metadata tagged with `format`.
pub fn info_as(format: Format, bytes: &[u8]) -> Result<Info, Error> {
	let entry = pick(bytes)?;
	if is_png(entry.data) {
		return Ok(Info { format, ..crate::info::read(Format::Png, entry.data)? });
	}
	let dib = bmp::dib(entry.data, true)?;
	let (depth, color) = match dib.bpp {
		1 | 2 | 4 | 8 => (dib.bpp as u8, ColorType::Indexed),
		_ => (8, ColorType::Rgba),
	};
	Ok(still(format, dib.width, dib.height, depth, color))
}

/// An icon's metadata: its shown entry's.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	info_as(Format::Ico, bytes)
}

/// A Windows cursor's metadata: its shown entry's.
pub fn info_cur(bytes: &[u8]) -> Result<Info, Error> {
	info_as(Format::Cur, bytes)
}

/// Decodes an icon's shown entry.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let entry = pick(bytes)?;
	tracing::trace!(width = entry.width, height = entry.height, bpp = entry.bpp, "icon entry");
	if is_png(entry.data) {
		crate::decode(Format::Png, entry.data, limits)
	} else {
		bmp::decode_icon(entry.data, limits)
	}
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use crate::{Format, Limits, decode, encode_png, info};

	/// An icon file of `images` (directory width byte, height byte, bpp,
	/// image bytes).
	fn ico(images: &[(u8, u8, u16, Vec<u8>)]) -> Vec<u8> {
		let mut out = vec![0, 0, 1, 0];
		out.extend_from_slice(&(images.len() as u16).to_le_bytes());
		let mut offset = 6 + 16 * images.len();
		for (w, h, bpp, data) in images {
			out.extend_from_slice(&[*w, *h, 0, 0]);
			out.extend_from_slice(&1u16.to_le_bytes());
			out.extend_from_slice(&bpp.to_le_bytes());
			out.extend_from_slice(&(data.len() as u32).to_le_bytes());
			out.extend_from_slice(&(offset as u32).to_le_bytes());
			offset += data.len();
		}
		for (.., data) in images {
			out.extend_from_slice(data);
		}
		out
	}

	/// A 2×2 DIB of `bpp` 24 or 32 (pixel rows bottom-up, BGR(A)) with an
	/// AND mask whose rows are `mask` (bottom-up, one byte each).
	fn dib(bpp: u16, rows: &[&[u8]; 2], mask: [u8; 2]) -> Vec<u8> {
		let mut out = Vec::new();
		out.extend_from_slice(&40u32.to_le_bytes());
		out.extend_from_slice(&2i32.to_le_bytes());
		out.extend_from_slice(&4i32.to_le_bytes());
		out.extend_from_slice(&1u16.to_le_bytes());
		out.extend_from_slice(&bpp.to_le_bytes());
		out.extend_from_slice(&[0; 24]);
		for row in rows {
			out.extend_from_slice(row);
		}
		for m in mask {
			out.extend_from_slice(&[m, 0, 0, 0]);
		}
		out
	}

	#[test]
	fn the_largest_entry_shows_with_its_mask() {
		let red = [0, 0, 255];
		let blue = [255, 0, 0];
		// 24-bit rows pad to 8 bytes.
		let bottom: Vec<u8> = [red, blue].concat().into_iter().chain([0, 0]).collect();
		let top: Vec<u8> = [blue, red].concat().into_iter().chain([0, 0]).collect();
		let big = dib(24, &[&bottom[..], &top[..]], [0b0100_0000, 0]);
		let mut small_png = Vec::new();
		encode_png(1, 1, &[Rgba8::new(9, 9, 9, 255)], &mut small_png).unwrap();
		let file = ico(&[(1, 1, 32, small_png), (2, 2, 24, big)]);
		assert_eq!(Format::sniff(&file), Some(Format::Ico));
		let meta = info(&file).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Ico, 2, 2));
		let bitmap = decode(Format::Ico, &file, Limits::NONE).unwrap();
		let (r, b) = (Rgba8::new(255, 0, 0, 255), Rgba8::new(0, 0, 255, 255));
		// The bottom row's second pixel is masked out.
		assert_eq!(bitmap.pixels, [b, r, r, Rgba8::TRANSPARENT]);
	}

	#[test]
	fn alpha_wins_over_the_mask_and_pngs_embed() {
		let px = |a: u8| [10, 20, 30, a];
		let rows = [px(255), px(0)].concat();
		let file = ico(&[(2, 2, 32, dib(32, &[&rows[..], &rows[..]], [0xff, 0xff]))]);
		let bitmap = decode(Format::Ico, &file, Limits::NONE).unwrap();
		let (on, off) = (Rgba8::new(30, 20, 10, 255), Rgba8::new(30, 20, 10, 0));
		assert_eq!(bitmap.pixels, [on, off, on, off], "alpha, not the all-set mask");

		let mut png = Vec::new();
		encode_png(3, 1, &[Rgba8::new(1, 2, 3, 4); 3], &mut png).unwrap();
		let file = ico(&[(3, 1, 32, png)]);
		let bitmap = decode(Format::Ico, &file, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (3, 1));
		assert_eq!(info(&file).unwrap().format, Format::Ico);
	}

	#[test]
	fn broken_directories_fail_without_panicking() {
		let blank = [0u8; 8];
		let file = ico(&[(2, 2, 24, dib(24, &[&blank[..], &blank[..]], [0, 0]))]);
		for cut in 0..file.len() {
			let _ = decode(Format::Ico, &file[..cut], Limits::NONE);
		}
		assert!(decode(Format::Ico, &[0, 0, 1, 0, 0, 0], Limits::NONE).is_err());
	}

	/// A Windows cursor (type 2) of `(width, height, hotspot_x, hotspot_y,
	/// data)` entries.
	fn cur(images: &[(u8, u8, u16, u16, Vec<u8>)]) -> Vec<u8> {
		let mut out = vec![0, 0, 2, 0];
		out.extend_from_slice(&(images.len() as u16).to_le_bytes());
		let mut offset = 6 + 16 * images.len();
		for (w, h, hx, hy, data) in images {
			out.extend_from_slice(&[*w, *h, 0, 0]);
			out.extend_from_slice(&hx.to_le_bytes());
			out.extend_from_slice(&hy.to_le_bytes());
			out.extend_from_slice(&(data.len() as u32).to_le_bytes());
			out.extend_from_slice(&(offset as u32).to_le_bytes());
			offset += data.len();
		}
		for (.., data) in images {
			out.extend_from_slice(data);
		}
		out
	}

	#[test]
	fn cur_sniffs_and_decodes_dib_and_png_with_hotspots() {
		let px_a = [0, 255, 0, 255];
		let px_b = [255, 0, 0, 128];
		let rows = [px_a, px_b].concat();
		// Two 2×2 entries: 24-bit with larger hotspot Y, and 32-bit with smaller
		// hotspot Y. Entry selection must pick the deeper 32-bit entry, not sort
		// by hotspot Y.
		let blank24 = [0u8; 8];
		let dib24 = dib(24, &[&blank24[..], &blank24[..]], [0, 0]);
		let dib32 = dib(32, &[&rows[..], &rows[..]], [0, 0]);
		let file = cur(&[(2, 2, 1, 99, dib24), (2, 2, 1, 0, dib32)]);
		assert_eq!(Format::sniff(&file), Some(Format::Cur));
		let meta = info(&file).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Cur, 2, 2));
		let bitmap = decode(Format::Cur, &file, Limits::NONE).unwrap();
		let (g, b) = (Rgba8::new(0, 255, 0, 255), Rgba8::new(0, 0, 255, 128));
		assert_eq!(bitmap.pixels, [g, b, g, b]);

		// Embedded PNG inside a CUR, limits, truncation, zero dims, wrong magic.
		let mut png = Vec::new();
		encode_png(3, 2, &[Rgba8::new(7, 8, 9, 255); 6], &mut png).unwrap();
		let png_cur = cur(&[(3, 2, 1, 1, png)]);
		assert_eq!(Format::sniff(&png_cur), Some(Format::Cur));
		assert_eq!(info(&png_cur).unwrap().format, Format::Cur);
		assert_eq!(
			decode(Format::Cur, &png_cur, Limits { side: 2, ..Limits::NONE }),
			Err(crate::Error::TooLarge)
		);
		for cut in 0..png_cur.len() {
			let _ = decode(Format::Cur, &png_cur[..cut], Limits::NONE);
		}
		assert!(decode(Format::Cur, b"not-a-cur", Limits::NONE).is_err());

		// Zero-dimension DIB inside a CUR fails.
		let mut zero_dib = vec![0u8; 40];
		zero_dib[0..4].copy_from_slice(&40u32.to_le_bytes());
		let zero_cur = cur(&[(2, 2, 0, 0, zero_dib)]);
		assert!(decode(Format::Cur, &zero_cur, Limits::NONE).is_err());
	}
}
