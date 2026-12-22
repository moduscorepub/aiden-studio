//! A header-only EXIF reader: the TIFF structure inside a JPEG `APP1`
//! segment, a PNG `eXIf` chunk or a WebP `EXIF` chunk.
//!
//! Only IFD0, the Exif sub-IFD it points to and IFD1 (the thumbnail's) are
//! visited, one level deep and never twice, so no input can make the walk
//! loop. Every offset is bounds-checked with checked arithmetic, entry
//! counts are capped by the bytes that could hold them, and strings are cut
//! at [`MAX_TEXT`] bytes:
//! the work is linear in the input and nothing panics on malformed or
//! hostile data.
//!
//! What it reads: the orientation, the density (`XResolution` in its unit)
//! and the fields a photo's metadata panel shows (camera, lens, date,
//! exposure time, aperture, ISO, focal length), formatted for display, and
//! where IFD1's JPEG thumbnail lies.

use crate::Orientation;

/// Longest string field kept, in bytes.
const MAX_TEXT: usize = 128;

/// What [`parse`] found.
#[derive(Debug, Default, PartialEq)]
pub struct Exif {
	/// The orientation tag, when present and valid.
	pub orientation: Option<Orientation>,
	/// Horizontal density in dots per inch, when present and positive.
	pub density:     Option<f32>,
	/// Display fields in panel order: `(label, value)`.
	pub fields:      Vec<(&'static str, String)>,
	/// The embedded JPEG thumbnail (IFD1's `JPEGInterchangeFormat`): its
	/// bytes within the block given to [`parse`].
	pub thumbnail:   Option<std::ops::Range<usize>>,
}

/// Tags read from IFD0.
mod tag {
	pub const MAKE: u16 = 0x010f;
	pub const MODEL: u16 = 0x0110;
	pub const ORIENTATION: u16 = 0x0112;
	pub const X_RESOLUTION: u16 = 0x011a;
	pub const RESOLUTION_UNIT: u16 = 0x0128;
	pub const DATE_TIME: u16 = 0x0132;
	pub const EXIF_IFD: u16 = 0x8769;
	// Exif sub-IFD.
	pub const EXPOSURE_TIME: u16 = 0x829a;
	pub const F_NUMBER: u16 = 0x829d;
	pub const ISO: u16 = 0x8827;
	pub const DATE_TIME_ORIGINAL: u16 = 0x9003;
	pub const OFFSET_TIME_ORIGINAL: u16 = 0x9011;
	pub const FOCAL_LENGTH: u16 = 0x920a;
	pub const FOCAL_LENGTH_35MM: u16 = 0xa405;
	pub const LENS_MODEL: u16 = 0xa434;
	// IFD1.
	pub const COMPRESSION: u16 = 0x0103;
	pub const JPEG_OFFSET: u16 = 0x0201;
	pub const JPEG_LENGTH: u16 = 0x0202;
}

/// Reads the EXIF block `data`: a TIFF header (`II*\0` or `MM\0*`), optionally
/// behind the `Exif\0\0` marker JPEG uses. Anything unreadable is skipped.
pub fn parse(block: &[u8]) -> Exif {
	let data = block.strip_prefix(b"Exif\0\0").unwrap_or(block);
	let prefix = block.len() - data.len();
	let Some(tiff) = Tiff::new(data) else {
		tracing::debug!(bytes = block.len(), "EXIF block without a TIFF header");
		return Exif::default();
	};
	let ifd0_at = tiff.u32(4);
	let ifd0 = ifd0_at.map_or_default(|at| tiff.entries(at));
	let exif_entries = ifd0
		.iter()
		.find(|e| e.tag == tag::EXIF_IFD)
		.and_then(|e| tiff.uint(e))
		.map_or_default(|at| tiff.entries(at));
	let mut out = extract_exif(Some(&tiff), &ifd0, Some(&tiff), &exif_entries);
	let uint =
		|ifd: &[Entry], tag: u16| ifd.iter().find(|e| e.tag == tag).and_then(|e| tiff.uint(e));
	// IFD1 follows IFD0's entries; a JPEG thumbnail (compression 6, or
	// unstated) is an offset and a length.
	out.thumbnail = ifd0_at
		.and_then(|at| {
			let count = usize::from(tiff.u16(at as usize)?);
			let next = (at as usize).checked_add(2 + count * 12)?;
			tiff
				.u32(next)
				.filter(|&ifd1| ifd1 != 0 && Some(ifd1) != ifd0_at)
		})
		.and_then(|ifd1| {
			let ifd1 = tiff.entries(ifd1);
			if uint(&ifd1, tag::COMPRESSION).is_some_and(|c| c != 6) {
				return None;
			}
			let start = uint(&ifd1, tag::JPEG_OFFSET)? as usize;
			let end = start.checked_add(uint(&ifd1, tag::JPEG_LENGTH)? as usize)?;
			(start < end && end <= data.len()).then(|| prefix + start..prefix + end)
		});
	out
}

/// Reads EXIF fields from a TIFF-structured file whose magic differs from
/// `II*\0`/`MM\0*` (such as Olympus ORF or Panasonic RW2).
pub fn parse_tiff(data: &[u8], little: bool) -> Exif {
	let tiff = Tiff::with_order(data, little);
	let ifd0 = tiff.u32(4).map_or_default(|at| tiff.entries(at));
	let exif_entries = ifd0
		.iter()
		.find(|e| e.tag == tag::EXIF_IFD)
		.and_then(|e| tiff.uint(e))
		.map_or_default(|at| tiff.entries(at));
	extract_exif(Some(&tiff), &ifd0, Some(&tiff), &exif_entries)
}

/// Reads EXIF fields when IFD0 (`CMT1`) and the Exif sub-IFD (`CMT2`) live in
/// separate TIFF blocks, as in Canon CR3.
pub fn parse_split(ifd0_block: Option<&[u8]>, exif_block: Option<&[u8]>) -> Exif {
	let ifd0_tiff = ifd0_block.and_then(Tiff::new);
	let ifd0 = ifd0_tiff
		.as_ref()
		.and_then(|t| t.u32(4).map(|at| t.entries(at)))
		.unwrap_or_default();
	let exif_tiff = exif_block.and_then(Tiff::new);
	if let Some(exif_t) = exif_tiff.as_ref() {
		let exif_entries = exif_t.u32(4).map_or_default(|at| exif_t.entries(at));
		extract_exif(ifd0_tiff.as_ref(), &ifd0, Some(exif_t), &exif_entries)
	} else {
		let exif_entries = ifd0_tiff
			.as_ref()
			.and_then(|t| {
				ifd0
					.iter()
					.find(|e| e.tag == tag::EXIF_IFD)
					.and_then(|e| t.uint(e))
					.map(|at| t.entries(at))
			})
			.unwrap_or_default();
		extract_exif(ifd0_tiff.as_ref(), &ifd0, ifd0_tiff.as_ref(), &exif_entries)
	}
}

/// Extracts orientation, density and display fields from IFD0 and the Exif
/// sub-IFD (which may belong to separate TIFF blocks).
fn extract_exif(
	ifd0_tiff: Option<&Tiff<'_>>,
	ifd0: &[Entry],
	exif_tiff: Option<&Tiff<'_>>,
	exif: &[Entry],
) -> Exif {
	let find = |ifd: &[Entry], tag: u16| ifd.iter().find(|e| e.tag == tag).copied();
	let text = |tiff: Option<&Tiff<'_>>, ifd: &[Entry], tag: u16| {
		tiff.and_then(|t| find(ifd, tag).and_then(|e| t.text(&e)))
	};
	let rational = |tiff: Option<&Tiff<'_>>, ifd: &[Entry], tag: u16| {
		tiff.and_then(|t| find(ifd, tag).and_then(|e| t.rational(&e)))
	};
	let uint = |tiff: Option<&Tiff<'_>>, ifd: &[Entry], tag: u16| {
		tiff.and_then(|t| find(ifd, tag).and_then(|e| t.uint(&e)))
	};

	let orientation = uint(ifd0_tiff, ifd0, tag::ORIENTATION)
		.and_then(|v| u16::try_from(v).ok())
		.and_then(Orientation::from_exif);
	let density = rational(ifd0_tiff, ifd0, tag::X_RESOLUTION).and_then(|dots| {
		let per_inch = match uint(ifd0_tiff, ifd0, tag::RESOLUTION_UNIT).unwrap_or(2) {
			2 => dots,
			3 => dots * 2.54,
			_ => return None,
		};
		(per_inch > 0.0).then_some(per_inch as f32)
	});

	let mut fields = Vec::new();
	if let Some(camera) = camera(text(ifd0_tiff, ifd0, tag::MAKE), text(ifd0_tiff, ifd0, tag::MODEL))
	{
		fields.push(("Camera", camera));
	}
	if let Some(lens) = text(exif_tiff, exif, tag::LENS_MODEL) {
		fields.push(("Lens", lens));
	}
	if let Some(taken) = text(exif_tiff, exif, tag::DATE_TIME_ORIGINAL).and_then(|d| date(&d)) {
		let zone = text(exif_tiff, exif, tag::OFFSET_TIME_ORIGINAL);
		fields.push(("Taken", zone.map_or_else(|| taken.clone(), |zone| format!("{taken} {zone}"))));
	} else if let Some(modified) = text(ifd0_tiff, ifd0, tag::DATE_TIME).and_then(|d| date(&d)) {
		fields.push(("Date", modified));
	}
	if let Some(seconds) = rational(exif_tiff, exif, tag::EXPOSURE_TIME).filter(|&t| t > 0.0) {
		fields.push(("Exposure", exposure(seconds)));
	}
	if let Some(f) = rational(exif_tiff, exif, tag::F_NUMBER).filter(|&f| f > 0.0) {
		fields.push(("Aperture", format!("ƒ/{}", decimal(f))));
	}
	if let Some(iso) = uint(exif_tiff, exif, tag::ISO).filter(|&iso| iso > 0) {
		fields.push(("ISO", iso.to_string()));
	}
	if let Some(mm) = rational(exif_tiff, exif, tag::FOCAL_LENGTH).filter(|&mm| mm > 0.0) {
		let value = match uint(exif_tiff, exif, tag::FOCAL_LENGTH_35MM).filter(|&e| e > 0) {
			Some(equivalent) => format!("{} mm ({equivalent} mm equiv.)", decimal(mm)),
			None => format!("{} mm", decimal(mm)),
		};
		fields.push(("Focal length", value));
	}
	Exif { orientation, density, fields, thumbnail: None }
}

/// "Make Model", or just the model when it already names the make.
fn camera(make: Option<String>, model: Option<String>) -> Option<String> {
	match (make, model) {
		(Some(make), Some(model)) => {
			let first = model.split_whitespace().next().unwrap_or_default();
			let named = make.split_whitespace().next().unwrap_or_default();
			Some(if first.eq_ignore_ascii_case(named) {
				model
			} else {
				format!("{make} {model}")
			})
		},
		(make, model) => model.or(make),
	}
}

/// `YYYY:MM:DD HH:MM:SS` as `YYYY-MM-DD HH:MM:SS`; `None` for blank or
/// malformed dates (cameras write all-spaces or all-zeros when unset).
fn date(value: &str) -> Option<String> {
	let b = value.as_bytes();
	let digits =
		|r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
	let shaped = b.len() >= 19
		&& digits(0..4)
		&& digits(5..7)
		&& digits(8..10)
		&& digits(11..13)
		&& digits(14..16)
		&& digits(17..19)
		&& b[4] == b':'
		&& b[7] == b':';
	if !shaped || value.starts_with("0000") {
		return None;
	}
	Some(format!("{}-{}-{} {}", &value[0..4], &value[5..7], &value[8..10], &value[11..19]))
}

/// An exposure time: `1/250 s` below a second, `2 s` or `1.5 s` above.
fn exposure(seconds: f64) -> String {
	if seconds >= 1.0 {
		format!("{} s", decimal(seconds))
	} else {
		format!("1/{} s", (1.0 / seconds).round())
	}
}

/// `value` with at most one decimal, trailing `.0` dropped.
fn decimal(value: f64) -> String {
	let tenths = (value * 10.0).round() / 10.0;
	if tenths.fract() == 0.0 {
		format!("{tenths:.0}")
	} else {
		format!("{tenths:.1}")
	}
}

/// One IFD entry: its tag, field type, value count and the offset of its
/// 4-byte value-or-offset field.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
	pub(crate) tag:   u16,
	pub(crate) kind:  u16,
	pub(crate) count: u32,
	pub(crate) at:    usize,
}

/// The TIFF bytes and their byte order (also the TIFF decoder's reader).
pub struct Tiff<'a> {
	data:              &'a [u8],
	pub(crate) little: bool,
}

impl<'a> Tiff<'a> {
	/// The TIFF structure of `data`, when its header is valid.
	pub(crate) fn new(data: &'a [u8]) -> Option<Self> {
		let little = match data.get(..4)? {
			b"II*\0" => true,
			b"MM\0*" => false,
			_ => return None,
		};
		Some(Self { data, little })
	}

	/// A TIFF reader over `data` with a caller-supplied byte order (for RAW
	/// variants such as ORF and RW2 that use custom magic bytes).
	pub(crate) const fn with_order(data: &'a [u8], little: bool) -> Self {
		Self { data, little }
	}

	fn bytes<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
		self.data.get(at..)?.first_chunk().copied()
	}

	pub(crate) fn u16(&self, at: usize) -> Option<u16> {
		let b = self.bytes::<2>(at)?;
		Some(if self.little {
			u16::from_le_bytes(b)
		} else {
			u16::from_be_bytes(b)
		})
	}

	pub(crate) fn u32(&self, at: usize) -> Option<u32> {
		let b = self.bytes::<4>(at)?;
		Some(if self.little {
			u32::from_le_bytes(b)
		} else {
			u32::from_be_bytes(b)
		})
	}

	/// The entries of the IFD at `offset`, as many as the data holds.
	pub(crate) fn entries(&self, offset: u32) -> Vec<Entry> {
		let at = offset as usize;
		let Some(count) = self.u16(at) else {
			return Vec::new();
		};
		let room = self.data.len().saturating_sub(at.saturating_add(2)) / 12;
		(0..usize::from(count).min(room))
			.filter_map(|i| {
				let e = at + 2 + i * 12;
				Some(Entry {
					tag:   self.u16(e)?,
					kind:  self.u16(e + 2)?,
					count: self.u32(e + 4)?,
					at:    e + 8,
				})
			})
			.collect()
	}

	/// The offset of the next IFD after the one at `offset`, or `None` when
	/// it is zero or past the end of the file.
	pub(crate) fn next_ifd(&self, offset: u32) -> Option<u32> {
		let at = offset as usize;
		let count = usize::from(self.u16(at)?);
		let next_pos = at.checked_add(2)?.checked_add(count.checked_mul(12)?)?;
		self.u32(next_pos).filter(|&next| next != 0)
	}

	/// The raw byte slice of `entry`'s value, when it lies within the data.
	pub(crate) fn slice(&self, entry: &Entry) -> Option<&'a [u8]> {
		let range = self.value(entry)?;
		self.data.get(range)
	}

	/// Where the value bytes of `entry` sit: inline when they fit in 4 bytes,
	/// else at the offset stored there. `None` when they overrun the data.
	pub(crate) fn value(&self, entry: &Entry) -> Option<std::ops::Range<usize>> {
		let size: usize = match entry.kind {
			1 | 2 | 6 | 7 => 1,
			3 | 8 => 2,
			4 | 9 | 11 | 13 => 4,
			5 | 10 | 12 => 8,
			_ => return None,
		};
		let len = size.checked_mul(entry.count as usize)?;
		let start = if len <= 4 {
			entry.at
		} else {
			self.u32(entry.at)? as usize
		};
		let end = start.checked_add(len)?;
		(end <= self.data.len()).then_some(start..end)
	}

	/// The first value of an unsigned `SHORT` or `LONG` entry.
	pub(crate) fn uint(&self, entry: &Entry) -> Option<u32> {
		if entry.count == 0 {
			return None;
		}
		match entry.kind {
			3 => self.u16(entry.at).map(u32::from),
			4 | 13 => self.u32(entry.at),
			_ => None,
		}
	}

	/// The first value of a `RATIONAL` or `SRATIONAL` entry; `None` for a
	/// zero denominator.
	pub(crate) fn rational(&self, entry: &Entry) -> Option<f64> {
		if entry.count == 0 {
			return None;
		}
		let at = self.value(entry)?.start;
		let (num, den) = (self.u32(at)?, self.u32(at + 4)?);
		let ratio = match entry.kind {
			5 => f64::from(num) / f64::from(den),
			10 => f64::from(num.cast_signed()) / f64::from(den.cast_signed()),
			_ => return None,
		};
		(den != 0 && ratio.is_finite()).then_some(ratio)
	}

	/// An `ASCII` entry up to its first NUL, cut at [`MAX_TEXT`] bytes,
	/// control characters dropped and whitespace trimmed; `None` when blank.
	fn text(&self, entry: &Entry) -> Option<String> {
		if entry.kind != 2 {
			return None;
		}
		let range = self.value(entry)?;
		let raw = &self.data[range.start..range.end.min(range.start + MAX_TEXT)];
		let raw = raw.split(|&b| b == 0).next().unwrap_or_default();
		let text: String = String::from_utf8_lossy(raw)
			.chars()
			.filter(|c| !c.is_control())
			.collect();
		let text = text.trim();
		(!text.is_empty()).then(|| text.to_owned())
	}
}

#[cfg(test)]
pub mod tests {
	use super::*;

	/// Builds a TIFF block of the given byte order from IFD0 and Exif
	/// sub-IFD entries `(tag, kind, count, value bytes)`; values over 4 bytes
	/// go to a data area after the IFDs.
	pub fn tiff(
		little: bool,
		ifd0: &[(u16, u16, u32, Vec<u8>)],
		exif: &[(u16, u16, u32, Vec<u8>)],
	) -> Vec<u8> {
		let u16b = |v: u16| {
			if little {
				v.to_le_bytes()
			} else {
				v.to_be_bytes()
			}
		};
		let u32b = |v: u32| {
			if little {
				v.to_le_bytes()
			} else {
				v.to_be_bytes()
			}
		};
		let ifd_len = |n: usize| 2 + n * 12 + 4;
		let has_exif = !exif.is_empty();
		let n0 = ifd0.len() + usize::from(has_exif);
		let exif_at = 8 + ifd_len(n0);
		let mut data_at = exif_at + if has_exif { ifd_len(exif.len()) } else { 0 };
		let mut out = Vec::new();
		out.extend_from_slice(if little { b"II*\0" } else { b"MM\0*" });
		out.extend_from_slice(&u32b(8));
		let mut data = Vec::new();
		let mut write_ifd =
			|out: &mut Vec<u8>, entries: &[(u16, u16, u32, Vec<u8>)], pointer: Option<u32>| {
				let mut all: Vec<(u16, u16, u32, Vec<u8>)> = entries.to_vec();
				if let Some(p) = pointer {
					all.push((tag::EXIF_IFD, 4, 1, u32b(p).to_vec()));
				}
				all.sort_by_key(|e| e.0);
				out.extend_from_slice(&u16b(all.len() as u16));
				for (tag, kind, count, value) in all {
					out.extend_from_slice(&u16b(tag));
					out.extend_from_slice(&u16b(kind));
					out.extend_from_slice(&u32b(count));
					if value.len() <= 4 {
						let mut inline = value;
						inline.resize(4, 0);
						out.extend_from_slice(&inline);
					} else {
						out.extend_from_slice(&u32b(data_at as u32));
						data_at += value.len();
						data.extend_from_slice(&value);
					}
				}
				out.extend_from_slice(&u32b(0));
			};
		write_ifd(&mut out, ifd0, has_exif.then_some(exif_at as u32));
		if has_exif {
			write_ifd(&mut out, exif, None);
		}
		out.extend_from_slice(&data);
		out
	}

	pub fn short(little: bool, v: u16) -> Vec<u8> {
		(if little {
			v.to_le_bytes()
		} else {
			v.to_be_bytes()
		})
		.to_vec()
	}

	pub fn rational(little: bool, n: u32, d: u32) -> Vec<u8> {
		let b = |v: u32| {
			if little {
				v.to_le_bytes()
			} else {
				v.to_be_bytes()
			}
		};
		[b(n), b(d)].concat()
	}

	pub fn ascii(s: &str) -> Vec<u8> {
		let mut v = s.as_bytes().to_vec();
		v.push(0);
		v
	}

	fn photo(little: bool) -> Vec<u8> {
		let ascii_entry = |tag, s: &str| (tag, 2, s.len() as u32 + 1, ascii(s));
		tiff(
			little,
			&[
				ascii_entry(tag::MAKE, "Canon"),
				ascii_entry(tag::MODEL, "Canon EOS R5"),
				(tag::ORIENTATION, 3, 1, short(little, 6)),
				(tag::X_RESOLUTION, 5, 1, rational(little, 144, 1)),
				(tag::RESOLUTION_UNIT, 3, 1, short(little, 2)),
			],
			&[
				(tag::EXPOSURE_TIME, 5, 1, rational(little, 10, 2500)),
				(tag::F_NUMBER, 5, 1, rational(little, 28, 10)),
				(tag::ISO, 3, 1, short(little, 400)),
				ascii_entry(tag::DATE_TIME_ORIGINAL, "2024:05:01 14:03:22"),
				ascii_entry(tag::OFFSET_TIME_ORIGINAL, "+02:00"),
				(tag::FOCAL_LENGTH, 5, 1, rational(little, 350, 10)),
				(tag::FOCAL_LENGTH_35MM, 3, 1, short(little, 35)),
				ascii_entry(tag::LENS_MODEL, "RF24-70mm F2.8 L IS USM"),
			],
		)
	}

	#[test]
	fn reads_both_byte_orders_into_display_fields() {
		for little in [true, false] {
			let exif = parse(&photo(little));
			assert_eq!(exif.orientation, Some(Orientation::Rotate90));
			assert_eq!(exif.density, Some(144.0));
			assert_eq!(exif.fields, [
				("Camera", "Canon EOS R5".to_owned()),
				("Lens", "RF24-70mm F2.8 L IS USM".to_owned()),
				("Taken", "2024-05-01 14:03:22 +02:00".to_owned()),
				("Exposure", "1/250 s".to_owned()),
				("Aperture", "ƒ/2.8".to_owned()),
				("ISO", "400".to_owned()),
				("Focal length", "35 mm (35 mm equiv.)".to_owned()),
			]);
		}
		// The JPEG `APP1` form carries the `Exif\0\0` marker first.
		let jpeg_form = [b"Exif\0\0".as_slice(), &photo(true)].concat();
		assert_eq!(parse(&jpeg_form).orientation, Some(Orientation::Rotate90));
	}

	#[test]
	fn field_formatting_edge_cases() {
		assert_eq!(camera(Some("SONY".into()), Some("ILCE-7M3".into())).unwrap(), "SONY ILCE-7M3");
		assert_eq!(
			camera(Some("NIKON CORPORATION".into()), Some("NIKON Z 6".into())).unwrap(),
			"NIKON Z 6"
		);
		assert_eq!(camera(None, Some("X100V".into())).unwrap(), "X100V");
		assert_eq!(exposure(2.0), "2 s");
		assert_eq!(exposure(1.5), "1.5 s");
		assert_eq!(exposure(0.5), "1/2 s");
		assert_eq!(date("    :  :     :  :  "), None);
		assert_eq!(date("0000:00:00 00:00:00"), None);
		assert_eq!(date("2024:05:01 14:03"), None);
	}

	#[test]
	fn the_thumbnail_is_located_through_ifd1() {
		let thumb = b"\xff\xd8thumbnail\xff\xd9";
		let (_, block) = crate::jpeg::tests::exif_app1(6, thumb);
		let exif = parse(&block);
		assert_eq!(exif.orientation, Some(Orientation::Rotate90));
		assert_eq!(&block[exif.thumbnail.unwrap()], thumb);
		// IFD1 at 26 in the TIFF (6 into the block): compression is its
		// first entry's value, the length its third's.
		let mut raw = block.clone();
		raw[6 + 28 + 9] = 1;
		assert_eq!(parse(&raw).thumbnail, None, "uncompressed thumbnails are not JPEGs");
		let mut long = block;
		long[6 + 52 + 8..6 + 52 + 12].copy_from_slice(&u32::MAX.to_be_bytes());
		assert_eq!(parse(&long).thumbnail, None, "a length past the end");
		assert_eq!(parse(&photo(true)).thumbnail, None, "no IFD1");
	}

	#[test]
	fn centimetre_density_converts_and_invalid_units_are_ignored() {
		let with_unit = |unit| {
			parse(&tiff(
				true,
				&[
					(tag::X_RESOLUTION, 5, 1, rational(true, 100, 1)),
					(tag::RESOLUTION_UNIT, 3, 1, short(true, unit)),
				],
				&[],
			))
			.density
		};
		assert_eq!(with_unit(3), Some(254.0));
		assert_eq!(with_unit(1), None);
		let zero_den = tiff(true, &[(tag::X_RESOLUTION, 5, 1, rational(true, 72, 0))], &[]);
		assert_eq!(parse(&zero_den).density, None);
	}

	#[test]
	fn invalid_values_are_skipped_not_trusted() {
		// Orientation 9 is not an orientation; a string whose offset points
		// past the end is dropped; a wrong field type is ignored.
		let data = tiff(
			true,
			&[
				(tag::ORIENTATION, 3, 1, short(true, 9)),
				(tag::MAKE, 2, 0x1000_0000, vec![0xff, 0xff, 0xff, 0x7f]),
				(tag::MODEL, 3, 1, short(true, 7)),
			],
			&[],
		);
		assert_eq!(parse(&data), Exif::default());
	}

	/// A tiny deterministic generator (xorshift64*), so the fuzz cases are
	/// reproducible without a dependency.
	pub struct Rng(pub u64);

	impl Rng {
		pub fn next(&mut self) -> u64 {
			self.0 ^= self.0 >> 12;
			self.0 ^= self.0 << 25;
			self.0 ^= self.0 >> 27;
			self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
		}

		pub fn below(&mut self, n: usize) -> usize {
			(self.next() % n as u64) as usize
		}
	}

	#[test]
	fn truncated_and_mutated_inputs_never_panic() {
		let seeds = [photo(true), photo(false)];
		// Every prefix, including an empty block and a bare header.
		for seed in &seeds {
			for len in 0..=seed.len() {
				let exif = parse(&seed[..len]);
				assert!(exif.fields.iter().all(|(_, v)| v.len() <= 3 * MAX_TEXT));
			}
		}
		// Random byte flips, offset rewrites and splices of the valid blocks.
		let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
		for round in 0..20_000 {
			let mut data = seeds[round % 2].clone();
			for _ in 0..=rng.below(8) {
				let at = rng.below(data.len());
				match rng.below(4) {
					0 => data[at] = rng.next() as u8,
					1 => data[at] = 0xff,
					2 => {
						let end = (at + 4).min(data.len());
						data[at..end].fill(if rng.below(2) == 0 { 0 } else { 0xff });
					},
					_ => data.truncate(at.max(8)),
				}
			}
			let _ = parse(&data);
		}
	}

	#[test]
	fn hostile_structures_stay_bounded() {
		// IFD0 claiming 65535 entries in a 14-byte block, and an Exif pointer
		// back at IFD0 itself: both read only what exists, once.
		let mut huge = b"II*\0\x08\0\0\0\xff\xff".to_vec();
		huge.extend_from_slice(&[0; 4]);
		assert_eq!(parse(&huge), Exif::default());
		let looped = tiff(true, &[(tag::EXIF_IFD, 4, 1, 8u32.to_le_bytes().to_vec())], &[]);
		assert_eq!(parse(&looped), Exif::default());
		// A 4 GiB rational count and an offset of u32::MAX.
		let far =
			tiff(true, &[(tag::X_RESOLUTION, 5, u32::MAX, u32::MAX.to_le_bytes().to_vec())], &[]);
		assert_eq!(parse(&far).density, None);
	}
}
