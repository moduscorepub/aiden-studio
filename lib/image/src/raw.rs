//! Camera RAW previews: extracts the largest embedded JPEG preview and the
//! photographic EXIF metadata from TIFF-based RAW files (DNG, CR2, NEF, ARW,
//! ORF, RW2, PEF, SRW), Fujifilm RAF and Canon CR3.
//!
//! Every offset, count and box size is bounds-checked with checked arithmetic,
//! IFD walks are cycle-safe and bounded in depth and count, and header
//! dimensions are checked against [`Limits`] before decoding any pixels.

use crate::{
	Bitmap, Error, Format, Info, Limits, Orientation,
	decode::{admit, jpeg as decode_jpeg},
	exif::{self, Entry, Exif, Tiff},
	info::jpeg as info_jpeg,
	malformed,
};

/// Maximum IFDs visited in one TIFF-based RAW file.
const MAX_IFDS: usize = 64;
/// Maximum `SubIFDs` / `ExifIFD` nesting depth.
const MAX_IFD_DEPTH: u8 = 4;
/// Maximum entries read from a single offset/size table (`SubIFDs`, strips,
/// `stco`, `stsz`).
const MAX_TABLE_ENTRIES: usize = 64;
/// Maximum ISO-BMFF boxes visited in a CR3 file.
const MAX_CR3_BOXES: usize = 256;
/// Maximum ISO-BMFF box nesting depth in a CR3 file.
const MAX_CR3_DEPTH: u8 = 8;

/// Canon CR3 metadata container `uuid`
/// (`85c0b687-820f-11e0-8111-f4ce462b6a48`).
const CR3_META_UUID: [u8; 16] =
	[0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];

/// Canon CR3 preview container `uuid` (`eaf42b5e-1c98-4b88-b9fb-b7dc406e4d16`).
const CR3_PREVIEW_UUID: [u8; 16] =
	[0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d, 0x16];

/// Fujifilm RAF 16-byte signature.
const RAF_MAGIC: &[u8; 16] = b"FUJIFILMCCD-RAW ";

/// TIFF tags inspected in RAW containers.
mod tag {
	pub const JPG_FROM_RAW: u16 = 0x002e;
	pub const NEW_SUBFILE_TYPE: u16 = 0x00fe;
	pub const COMPRESSION: u16 = 0x0103;
	pub const PHOTOMETRIC: u16 = 0x0106;
	pub const STRIP_OFFSETS: u16 = 0x0111;
	pub const STRIP_COUNTS: u16 = 0x0117;
	pub const SUB_IFDS: u16 = 0x014a;
	pub const JPEG_OFFSET: u16 = 0x0201;
	pub const JPEG_LENGTH: u16 = 0x0202;
	pub const CFA_REPEAT_PATTERN_DIM: u16 = 0x828d;
	pub const CFA_PATTERN: u16 = 0x828e;
	pub const EXIF_IFD: u16 = 0x8769;
	pub const MAKER_NOTE: u16 = 0x927c;
	pub const DNG_VERSION: u16 = 0xc612;
	// Olympus MakerNote / CameraSettings preview tags.
	pub const OLYMPUS_THUMBNAIL: u16 = 0x0100;
	pub const OLYMPUS_PREVIEW_START: u16 = 0x0101;
	pub const OLYMPUS_PREVIEW_LENGTH: u16 = 0x0102;
	pub const OLYMPUS_CAMERA_SETTINGS: u16 = 0x2020;
}

/// The best embedded JPEG preview found alongside container EXIF metadata.
struct Preview<'a> {
	/// The largest valid embedded JPEG's bytes.
	jpeg: &'a [u8],
	/// Un-oriented header metadata already parsed from `jpeg`.
	info: Info,
	/// Photographic EXIF extracted from the RAW container itself.
	exif: Exif,
}

/// Whether `bytes` start with a recognized Camera RAW container:
/// Fujifilm RAF, Canon CR3, Olympus ORF, Panasonic RW2, Canon CR2, or a
/// TIFF-based RAW carrying DNG, CFA, RAW compression or preview markers.
pub fn sniff(bytes: &[u8]) -> bool {
	if bytes.starts_with(RAF_MAGIC) {
		return true;
	}
	if aiden_filetype::FileType::from_ftyp(bytes) == Some(aiden_filetype::FileType::Raw) {
		return true;
	}
	if is_orf(bytes) || is_rw2(bytes) {
		return true;
	}
	sniff_tiff_raw(bytes)
}

/// Metadata of a Camera RAW file: its largest embedded JPEG preview's
/// stored dimensions, color model, ICC profile and density, merged with
/// photographic EXIF facts from the RAW container.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let preview = extract(bytes)?;
	let mut info = preview.info;
	info.format = Format::Raw;
	if let Some(orientation) = preview.exif.orientation {
		info.orientation = orientation;
	}
	if preview.exif.density.is_some() {
		info.density = preview.exif.density;
	}
	if !preview.exif.fields.is_empty() {
		let mut merged = preview.exif.fields;
		for (label, value) in info.exif {
			let covered = merged
				.iter()
				.any(|(existing, _)| *existing == label || (*existing == "Taken" && label == "Date"));
			if !covered {
				merged.push((label, value));
			}
		}
		info.exif = merged;
	}
	Ok(info)
}

/// Decodes a Camera RAW file's largest embedded JPEG preview, checking
/// `limits` against the preview header before allocating any pixels, and
/// returns the stored bitmap with its merged orientation for [`crate::decode`]
/// to apply.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<(Bitmap, Orientation), Error> {
	let preview = extract(bytes)?;
	admit(preview.info.width as usize, preview.info.height as usize, limits)?;
	let (bitmap, jpeg_orientation) = decode_jpeg(preview.jpeg, limits)?;
	let orientation = preview.exif.orientation.unwrap_or(jpeg_orientation);
	Ok((bitmap, orientation))
}

/// Whether `bytes` start with an Olympus ORF header (`IIRO`, `IIRS` or `MMOR`).
fn is_orf(bytes: &[u8]) -> bool {
	bytes.len() >= 8
		&& (bytes.starts_with(b"IIRO") || bytes.starts_with(b"IIRS") || bytes.starts_with(b"MMOR"))
}

/// Whether `bytes` start with a Panasonic RW2 header (`IIU\0`).
fn is_rw2(bytes: &[u8]) -> bool {
	bytes.len() >= 8 && bytes.starts_with(b"IIU\0")
}

/// Byte order of any TIFF-family RAW header (`II*\0`, `MM\0*`, ORF, RW2).
fn tiff_byte_order(bytes: &[u8]) -> Option<bool> {
	if bytes.len() < 8 {
		return None;
	}
	match &bytes[..4] {
		b"II*\0" | b"IIRO" | b"IIRS" | b"IIU\0" => Some(true),
		b"MM\0*" | b"MMOR" => Some(false),
		_ => None,
	}
}

/// Dispatches to the container family matching `bytes`.
fn extract(bytes: &[u8]) -> Result<Preview<'_>, Error> {
	if bytes.starts_with(RAF_MAGIC) {
		return extract_raf(bytes);
	}
	if aiden_filetype::FileType::from_ftyp(bytes) == Some(aiden_filetype::FileType::Raw) {
		return extract_cr3(bytes);
	}
	if let Some(little) = tiff_byte_order(bytes) {
		return extract_tiff(bytes, little);
	}
	Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")))
}

/// Keeps `slice` as the best embedded JPEG preview when it starts with JPEG
/// SOI, has a valid non-empty frame header, and is larger than the current
/// best (by pixel area, then byte length).
fn consider<'a>(best: &mut Option<(&'a [u8], Info)>, slice: &'a [u8]) {
	if !slice.starts_with(&[0xff, 0xd8, 0xff]) {
		return;
	}
	let Ok(info) = info_jpeg(slice) else {
		return;
	};
	if info.width == 0 || info.height == 0 {
		return;
	}
	let score = (u64::from(info.width) * u64::from(info.height), slice.len());
	let better = best.as_ref().is_none_or(|(prev_slice, prev_info)| {
		let prev = (u64::from(prev_info.width) * u64::from(prev_info.height), prev_slice.len());
		score > prev
	});
	if better {
		*best = Some((slice, info));
	}
}

/// Every value of a `SHORT`, `LONG` or `IFD` entry, capped at `limit`.
fn uints(tiff: &Tiff<'_>, entry: &Entry, limit: usize) -> Vec<u32> {
	let Some(range) = tiff.value(entry) else {
		return Vec::new();
	};
	match entry.kind {
		3 => range
			.step_by(2)
			.take(limit)
			.filter_map(|at| tiff.u16(at).map(u32::from))
			.collect(),
		4 | 13 => range
			.step_by(4)
			.take(limit)
			.filter_map(|at| tiff.u32(at))
			.collect(),
		_ => Vec::new(),
	}
}

/// Whether `entries` carry a JPEG-compressed (`Compression` 6 or 7) strip
/// starting with JPEG SOI (`0xff 0xd8 0xff`).
fn has_jpeg_strip(bytes: &[u8], tiff: &Tiff<'_>, entries: &[Entry]) -> bool {
	let find = |tag: u16| entries.iter().find(|e| e.tag == tag).copied();
	if !matches!(find(tag::COMPRESSION).and_then(|e| tiff.uint(&e)), Some(6 | 7)) {
		return false;
	}
	let Some(offsets) = find(tag::STRIP_OFFSETS).map(|e| uints(tiff, &e, 16)) else {
		return false;
	};
	let Some(counts) = find(tag::STRIP_COUNTS).map(|e| uints(tiff, &e, 16)) else {
		return false;
	};
	offsets.into_iter().zip(counts).any(|(off, len)| {
		let start = off as usize;
		let Some(end) = start.checked_add(len as usize) else {
			return false;
		};
		bytes
			.get(start..end)
			.is_some_and(|s| s.starts_with(&[0xff, 0xd8, 0xff]))
	})
}

/// Whether an IFD describes CFA/`LinearRaw` sensor data or a RAW-only
/// compression.
fn is_raw_ifd(tiff: &Tiff<'_>, entries: &[Entry]) -> bool {
	let find = |tag: u16| entries.iter().find(|e| e.tag == tag).copied();
	if find(tag::CFA_REPEAT_PATTERN_DIM).is_some() || find(tag::CFA_PATTERN).is_some() {
		return true;
	}
	if matches!(find(tag::PHOTOMETRIC).and_then(|e| tiff.uint(&e)), Some(32803 | 34892)) {
		return true;
	}
	matches!(
		find(tag::COMPRESSION).and_then(|e| tiff.uint(&e)),
		Some(32767 | 32769 | 32770 | 32772 | 34712 | 34713 | 34892 | 34925 | 65535)
	)
}

/// Whether a standard TIFF (`II*\0` or `MM\0*`) carries camera RAW markers.
fn sniff_tiff_raw(bytes: &[u8]) -> bool {
	let Some(tiff) = Tiff::new(bytes) else {
		return false;
	};
	// Canon CR2: standard little-endian TIFF header + "CR\x02\0" at offset 8.
	if tiff.little && bytes.get(8..10) == Some(b"CR") {
		return true;
	}
	let Some(ifd0_at) = tiff
		.u32(4)
		.filter(|&at| at >= 8 && (at as usize) < bytes.len())
	else {
		return false;
	};
	let ifd0 = tiff.entries(ifd0_at);
	if ifd0.is_empty() {
		return false;
	}
	let find = |entries: &[Entry], tag: u16| entries.iter().find(|e| e.tag == tag).copied();
	let has = |entries: &[Entry], tag: u16| find(entries, tag).is_some();

	if has(&ifd0, tag::DNG_VERSION) || has(&ifd0, tag::JPG_FROM_RAW) {
		return true;
	}
	if has(&ifd0, tag::JPEG_OFFSET) && has(&ifd0, tag::JPEG_LENGTH) {
		return true;
	}
	if has_jpeg_strip(bytes, &tiff, &ifd0) {
		return true;
	}
	let ifd0_is_thumb = find(&ifd0, tag::NEW_SUBFILE_TYPE).and_then(|e| tiff.uint(&e)) == Some(1);
	if ifd0_is_thumb && (has(&ifd0, tag::SUB_IFDS) || tiff.next_ifd(ifd0_at).is_some()) {
		return true;
	}

	let mut visited = Vec::new();
	let mut queue = vec![(ifd0_at, 0u8, false)];
	while let Some((at, depth, is_sub)) = queue.pop() {
		if visited.len() >= MAX_IFDS
			|| at < 8
			|| (at as usize) >= bytes.len()
			|| visited.contains(&at)
		{
			continue;
		}
		visited.push(at);
		let entries = tiff.entries(at);
		if is_raw_ifd(&tiff, &entries) {
			return true;
		}
		if is_sub
			&& ((has(&entries, tag::JPEG_OFFSET) && has(&entries, tag::JPEG_LENGTH))
				|| has_jpeg_strip(bytes, &tiff, &entries))
		{
			return true;
		}
		if depth < MAX_IFD_DEPTH
			&& let Some(sub) = find(&entries, tag::SUB_IFDS)
		{
			for sub_at in uints(&tiff, &sub, MAX_TABLE_ENTRIES) {
				queue.push((sub_at, depth + 1, true));
			}
		}
		if let Some(next) = tiff.next_ifd(at) {
			queue.push((next, depth, is_sub));
		}
	}
	false
}

/// Extracts the largest embedded JPEG preview and EXIF metadata from a
/// TIFF-based RAW file (DNG, CR2, NEF, ARW, ORF, RW2, PEF, SRW).
fn extract_tiff(bytes: &[u8], little: bool) -> Result<Preview<'_>, Error> {
	let tiff = Tiff::with_order(bytes, little);
	let ifd0_at = tiff
		.u32(4)
		.filter(|&at| at >= 8 && (at as usize) < bytes.len())
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_tiff_header")))?;
	let exif = exif::parse_tiff(bytes, little);

	let mut best: Option<(&[u8], Info)> = None;
	let mut visited = Vec::new();
	let mut queue = vec![(ifd0_at, 0u8)];
	while let Some((at, depth)) = queue.pop() {
		if visited.len() >= MAX_IFDS
			|| at < 8
			|| (at as usize) >= bytes.len()
			|| visited.contains(&at)
		{
			continue;
		}
		visited.push(at);
		let entries = tiff.entries(at);
		collect_ifd_jpegs(bytes, &tiff, &entries, &mut best);

		if depth < MAX_IFD_DEPTH {
			if let Some(sub) = entries.iter().find(|e| e.tag == tag::SUB_IFDS) {
				for sub_at in uints(&tiff, sub, MAX_TABLE_ENTRIES) {
					queue.push((sub_at, depth + 1));
				}
			}
			if let Some(exif_ifd) = entries.iter().find(|e| e.tag == tag::EXIF_IFD)
				&& let Some(exif_at) = tiff.uint(exif_ifd)
			{
				queue.push((exif_at, depth + 1));
			}
		}
		if let Some(next) = tiff.next_ifd(at) {
			queue.push((next, depth));
		}
	}

	let (jpeg, info) = best.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_jpeg")))?;
	Ok(Preview { jpeg, info, exif })
}

/// Collects every embedded JPEG candidate referenced by `entries` in one IFD.
fn collect_ifd_jpegs<'a>(
	bytes: &'a [u8],
	tiff: &Tiff<'a>,
	entries: &[Entry],
	best: &mut Option<(&'a [u8], Info)>,
) {
	let find = |tag: u16| entries.iter().find(|e| e.tag == tag).copied();

	// `JPEGInterchangeFormat` + `JPEGInterchangeFormatLength`.
	if let (Some(off_entry), Some(len_entry)) = (find(tag::JPEG_OFFSET), find(tag::JPEG_LENGTH))
		&& let (Some(off), Some(len)) = (tiff.uint(&off_entry), tiff.uint(&len_entry))
	{
		let start = off as usize;
		if let Some(end) = start.checked_add(len as usize)
			&& let Some(slice) = bytes.get(start..end)
		{
			consider(best, slice);
		}
	}

	// `StripOffsets` + `StripByteCounts` when `Compression` is 6 or 7.
	if matches!(find(tag::COMPRESSION).and_then(|e| tiff.uint(&e)), Some(6 | 7))
		&& let (Some(off_entry), Some(len_entry)) =
			(find(tag::STRIP_OFFSETS), find(tag::STRIP_COUNTS))
	{
		let offsets = uints(tiff, &off_entry, MAX_TABLE_ENTRIES);
		let counts = uints(tiff, &len_entry, MAX_TABLE_ENTRIES);
		for (off, len) in offsets.into_iter().zip(counts) {
			let start = off as usize;
			if let Some(end) = start.checked_add(len as usize)
				&& let Some(slice) = bytes.get(start..end)
			{
				consider(best, slice);
			}
		}
	}

	// Panasonic RW2 `JpgFromRaw` (tag `0x002e`).
	if let Some(jpg_entry) = find(tag::JPG_FROM_RAW)
		&& let Some(range) = tiff.value(&jpg_entry)
		&& let Some(slice) = bytes.get(range)
	{
		consider(best, slice);
	}

	// Olympus `MakerNote` preview (`CameraSettings` ->
	// `PreviewImageStart`/`Length`).
	if let Some(mn_entry) = find(tag::MAKER_NOTE)
		&& let Some(range) = tiff.value(&mn_entry)
		&& let Some(mn) = bytes.get(range.clone())
	{
		collect_olympus_makernote(bytes, range.start, mn, best);
	}
}

/// Checks an Olympus `MakerNote` (`OLYMPUS\0II\x03\0` / `MM\x03\0`) for an
/// embedded `ThumbnailImage` or `CameraSettings` full preview.
fn collect_olympus_makernote<'a>(
	file: &'a [u8],
	mn_base: usize,
	mn: &'a [u8],
	best: &mut Option<(&'a [u8], Info)>,
) {
	let little = if mn.starts_with(b"OLYMPUS\0II\x03\0") {
		true
	} else if mn.starts_with(b"OLYMPUS\0MM\x03\0") {
		false
	} else {
		return;
	};
	let mn_tiff = Tiff::with_order(mn, little);
	let entries = mn_tiff.entries(12);
	if let Some(thumb) = entries.iter().find(|e| e.tag == tag::OLYMPUS_THUMBNAIL)
		&& let Some(range) = mn_tiff.value(thumb)
		&& let Some(slice) = mn.get(range)
	{
		consider(best, slice);
	}
	if let Some(cs_entry) = entries
		.iter()
		.find(|e| e.tag == tag::OLYMPUS_CAMERA_SETTINGS)
		&& let Some(cs_at) = mn_tiff.uint(cs_entry)
	{
		let cs_entries = mn_tiff.entries(cs_at);
		let start_entry = cs_entries
			.iter()
			.find(|e| e.tag == tag::OLYMPUS_PREVIEW_START);
		let len_entry = cs_entries
			.iter()
			.find(|e| e.tag == tag::OLYMPUS_PREVIEW_LENGTH);
		if let (Some(s), Some(l)) = (start_entry, len_entry)
			&& let (Some(off), Some(len)) = (mn_tiff.uint(s), mn_tiff.uint(l))
		{
			let len = len as usize;
			// Depending on body, offset is relative to the MakerNote or the file.
			for base in [mn_base, 0] {
				if let Some(start) = base.checked_add(off as usize)
					&& let Some(end) = start.checked_add(len)
					&& let Some(slice) = file.get(start..end)
				{
					consider(best, slice);
				}
			}
		}
	}
}

/// Extracts the embedded JPEG preview from a Fujifilm RAF file.
fn extract_raf(bytes: &[u8]) -> Result<Preview<'_>, Error> {
	if !bytes.starts_with(RAF_MAGIC) || bytes.len() < 92 {
		return Err(malformed(aiden_i18n::tr!("error.not_a_recognized_image_format")));
	}
	let offset = u32::from_be_bytes([bytes[84], bytes[85], bytes[86], bytes[87]]) as usize;
	let length = u32::from_be_bytes([bytes[88], bytes[89], bytes[90], bytes[91]]) as usize;
	let end = offset
		.checked_add(length)
		.filter(|&end| offset >= 92 && length > 0 && end <= bytes.len())
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_jpeg")))?;
	let slice = &bytes[offset..end];
	let mut best = None;
	consider(&mut best, slice);
	let (jpeg, info) = best.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_jpeg")))?;
	Ok(Preview { jpeg, info, exif: Exif::default() })
}

/// One ISO-BMFF box inside a Canon CR3 file.
struct IsoBox<'a> {
	kind: [u8; 4],
	uuid: Option<[u8; 16]>,
	body: &'a [u8],
}

/// Iterates sequential ISO-BMFF boxes inside `data`, stopping on malformed
/// headers without panicking.
struct IsoBoxes<'a> {
	data: &'a [u8],
}

impl<'a> Iterator for IsoBoxes<'a> {
	type Item = IsoBox<'a>;

	fn next(&mut self) -> Option<Self::Item> {
		if self.data.len() < 8 {
			self.data = &[];
			return None;
		}
		let raw_size = u32::from_be_bytes([self.data[0], self.data[1], self.data[2], self.data[3]]);
		let kind = [self.data[4], self.data[5], self.data[6], self.data[7]];
		let (size, mut header) = match raw_size {
			0 => (self.data.len(), 8usize),
			1 => {
				let Some(ext) = self.data.get(8..16) else {
					self.data = &[];
					return None;
				};
				let wide =
					u64::from_be_bytes([ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7]]);
				let Ok(size) = usize::try_from(wide) else {
					self.data = &[];
					return None;
				};
				(size, 16usize)
			},
			n => (n as usize, 8usize),
		};
		let uuid = if kind == *b"uuid" {
			let Some(raw) = self.data.get(header..header + 16) else {
				self.data = &[];
				return None;
			};
			let mut id = [0u8; 16];
			id.copy_from_slice(raw);
			header += 16;
			Some(id)
		} else {
			None
		};
		if size < header || size > self.data.len() {
			self.data = &[];
			return None;
		}
		let body = &self.data[header..size];
		self.data = &self.data[size..];
		Some(IsoBox { kind, uuid, body })
	}
}

/// Accumulated previews and EXIF blocks discovered while walking a Canon CR3.
#[derive(Default)]
struct Cr3Scan<'a> {
	best:   Option<(&'a [u8], Info)>,
	cmt1:   Option<&'a [u8]>,
	cmt2:   Option<&'a [u8]>,
	budget: usize,
}

/// Extracts the largest embedded JPEG preview and `CMT1`/`CMT2` EXIF from a
/// Canon CR3 file.
fn extract_cr3(bytes: &[u8]) -> Result<Preview<'_>, Error> {
	let mut scan = Cr3Scan { budget: MAX_CR3_BOXES, ..Cr3Scan::default() };
	walk_cr3(bytes, bytes, 0, &mut scan);
	let (jpeg, info) = scan
		.best
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_a_jpeg")))?;
	let exif = exif::parse_split(scan.cmt1, scan.cmt2);
	Ok(Preview { jpeg, info, exif })
}

/// Walks CR3 boxes recursively up to [`MAX_CR3_DEPTH`] and [`MAX_CR3_BOXES`].
fn walk_cr3<'a>(file: &'a [u8], container: &'a [u8], depth: u8, scan: &mut Cr3Scan<'a>) {
	if depth >= MAX_CR3_DEPTH || scan.budget == 0 {
		return;
	}
	for b in (IsoBoxes { data: container }) {
		if scan.budget == 0 {
			break;
		}
		scan.budget -= 1;
		match &b.kind {
			b"moov" => walk_cr3(file, b.body, depth + 1, scan),
			b"trak" => collect_cr3_track(file, b.body, scan),
			b"uuid" => match b.uuid {
				Some(CR3_META_UUID) => walk_cr3(file, b.body, depth + 1, scan),
				Some(CR3_PREVIEW_UUID) => {
					// Canon's preview UUID box begins with 8 zero bytes before
					// `PRVW`.
					if b.body.len() > 8 && b.body[..8] == [0; 8] {
						walk_cr3(file, &b.body[8..], depth + 1, scan);
					} else {
						walk_cr3(file, b.body, depth + 1, scan);
					}
				},
				_ => {
					if b.body.starts_with(&[0xff, 0xd8, 0xff]) {
						consider(&mut scan.best, b.body);
					} else {
						walk_cr3(file, b.body, depth + 1, scan);
					}
				},
			},
			b"CMT1" => {
				scan.cmt1.get_or_insert(b.body);
			},
			b"CMT2" => {
				scan.cmt2.get_or_insert(b.body);
			},
			b"THMB" | b"thmb" => {
				if let Some(jpeg) = extract_cr3_box_jpeg(b.body, 8) {
					consider(&mut scan.best, jpeg);
				}
			},
			b"PRVW" | b"prvw" => {
				if let Some(jpeg) = extract_cr3_box_jpeg(b.body, 12) {
					consider(&mut scan.best, jpeg);
				}
			},
			b"mdat" if b.body.starts_with(&[0xff, 0xd8, 0xff]) => {
				consider(&mut scan.best, b.body);
			},
			_ => {},
		}
	}
}

/// Extracts a JPEG payload from a CR3 `THMB` (`size_offset = 8`) or `PRVW`
/// (`size_offset = 12`) box body.
fn extract_cr3_box_jpeg(body: &[u8], size_offset: usize) -> Option<&[u8]> {
	if let Some(raw) = body.get(size_offset..size_offset + 4) {
		let jpeg_size = u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize;
		if jpeg_size > 0 {
			for start in [16usize, 12] {
				if let Some(end) = start.checked_add(jpeg_size)
					&& let Some(slice) = body.get(start..end)
					&& slice.starts_with(&[0xff, 0xd8, 0xff])
				{
					return Some(slice);
				}
			}
		}
	}
	let probe_end = body.len().min(32);
	for i in 0..probe_end.saturating_sub(2) {
		if body[i..].starts_with(&[0xff, 0xd8, 0xff]) {
			return Some(&body[i..]);
		}
	}
	None
}

/// Walks `trak/mdia/minf/stbl` to locate JPEG preview track samples in `mdat`.
fn collect_cr3_track<'a>(file: &'a [u8], trak_body: &'a [u8], scan: &mut Cr3Scan<'a>) {
	for b in (IsoBoxes { data: trak_body }) {
		if b.kind != *b"mdia" {
			continue;
		}
		for m in (IsoBoxes { data: b.body }) {
			if m.kind != *b"minf" {
				continue;
			}
			for minf in (IsoBoxes { data: m.body }) {
				if minf.kind == *b"stbl" {
					collect_cr3_stbl(file, minf.body, scan);
				}
			}
		}
	}
}

/// Reads `stsz` + `stco`/`co64` from `stbl` and considers any sample starting
/// with JPEG SOI.
fn collect_cr3_stbl<'a>(file: &'a [u8], stbl_body: &'a [u8], scan: &mut Cr3Scan<'a>) {
	let mut sizes = None;
	let mut offsets = None;
	for b in (IsoBoxes { data: stbl_body }) {
		match &b.kind {
			b"stsz" => sizes = parse_stsz(b.body),
			b"stco" => offsets = parse_chunk_offsets(b.body, false),
			b"co64" => offsets = parse_chunk_offsets(b.body, true),
			_ => {},
		}
	}
	let (Some(sizes), Some(offsets)) = (sizes, offsets) else {
		return;
	};
	for (offset, size) in offsets.into_iter().zip(sizes) {
		let Ok(start) = usize::try_from(offset) else {
			continue;
		};
		let len = size as usize;
		if len > 0
			&& let Some(end) = start.checked_add(len)
			&& let Some(slice) = file.get(start..end)
		{
			consider(&mut scan.best, slice);
		}
	}
}

/// Reads up to [`MAX_TABLE_ENTRIES`] sample sizes from a `stsz` full box body.
fn parse_stsz(body: &[u8]) -> Option<Vec<u32>> {
	if body.len() < 12 {
		return None;
	}
	let fixed = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
	let count = u32::from_be_bytes([body[8], body[9], body[10], body[11]]) as usize;
	let take = count.min(MAX_TABLE_ENTRIES);
	if fixed != 0 {
		return Some(vec![fixed; take]);
	}
	let mut sizes = Vec::with_capacity(take);
	for i in 0..take {
		let at = 12 + i * 4;
		let raw = body.get(at..at + 4)?;
		sizes.push(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]));
	}
	Some(sizes)
}

/// Reads up to [`MAX_TABLE_ENTRIES`] chunk offsets from `stco` (`wide = false`)
/// or `co64` (`wide = true`).
fn parse_chunk_offsets(body: &[u8], wide: bool) -> Option<Vec<u64>> {
	if body.len() < 8 {
		return None;
	}
	let count = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
	let take = count.min(MAX_TABLE_ENTRIES);
	let stride = if wide { 8 } else { 4 };
	let mut offsets = Vec::with_capacity(take);
	for i in 0..take {
		let at = 8 + i * stride;
		let val = if wide {
			let raw = body.get(at..at + 8)?;
			u64::from_be_bytes([raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7]])
		} else {
			let raw = body.get(at..at + 4)?;
			u64::from(u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]))
		};
		offsets.push(val);
	}
	Some(offsets)
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;

	use super::*;
	use crate::{
		decode, encode_jpeg,
		exif::tests::{ascii, rational, short, tiff as exif_tiff},
		info, read_info,
	};

	const RED: Rgba8 = Rgba8::new(220, 30, 30, 255);
	const BLUE: Rgba8 = Rgba8::new(30, 60, 220, 255);
	const GREEN: Rgba8 = Rgba8::new(30, 200, 60, 255);

	fn make_jpeg(width: u32, height: u32, color: Rgba8) -> Vec<u8> {
		let pixels = vec![color; (width * height) as usize];
		let mut out = Vec::new();
		encode_jpeg(width, height, &pixels, 90, &mut out).unwrap();
		out
	}

	/// Splices an `APP1` `Exif\0\0` segment right after SOI (`0xff 0xd8`).
	fn jpeg_with_exif(jpeg: &[u8], exif_tiff_bytes: &[u8]) -> Vec<u8> {
		let mut payload = b"Exif\0\0".to_vec();
		payload.extend_from_slice(exif_tiff_bytes);
		let mut out = vec![0xff, 0xd8, 0xff, 0xe1];
		out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
		out.extend_from_slice(&payload);
		out.extend_from_slice(&jpeg[2..]);
		out
	}

	fn u16b(little: bool, v: u16) -> Vec<u8> {
		if little {
			v.to_le_bytes()
		} else {
			v.to_be_bytes()
		}
		.to_vec()
	}

	fn u32b(little: bool, v: u32) -> Vec<u8> {
		if little {
			v.to_le_bytes()
		} else {
			v.to_be_bytes()
		}
		.to_vec()
	}

	fn box_of(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
		let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
		out.extend_from_slice(&kind);
		out.extend_from_slice(body);
		out
	}

	fn uuid_box(uuid: [u8; 16], body: &[u8]) -> Vec<u8> {
		let mut out = ((body.len() + 24) as u32).to_be_bytes().to_vec();
		out.extend_from_slice(b"uuid");
		out.extend_from_slice(&uuid);
		out.extend_from_slice(body);
		out
	}

	fn full_box(kind: [u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
		let mut full = vec![version, 0, 0, 0];
		full.extend_from_slice(body);
		box_of(kind, &full)
	}

	/// Builds a synthetic DNG with IFD0 (EXIF + `DNGVersion` + `SubIFDs` +
	/// chained IFD1 small thumbnail) and a `SubIFD` holding the larger preview.
	fn synthetic_dng(
		little: bool,
		small_jpeg: &[u8],
		large_jpeg: &[u8],
		orientation: u16,
	) -> Vec<u8> {
		let ascii_e = |tag, s: &str| (tag, 2u16, s.len() as u32 + 1, ascii(s));
		let exif_entries = vec![
			(0x829a, 5u16, 1u32, rational(little, 1, 500)),
			(0x829d, 5, 1, rational(little, 28, 10)),
			(0x8827, 3, 1, short(little, 200)),
			ascii_e(0x9003, "2025:03:14 10:20:30"),
			(0x920a, 5, 1, rational(little, 50, 1)),
			ascii_e(0xa434, "Summilux-M 50mm f/1.4"),
		];
		// Layout: header (8) | IFD0 | IFD1 | SubIFD | ExifIFD | data | small_jpeg
		// | large_jpeg.
		let ifd_len = |n: usize| 2 + n * 12 + 4;
		let ifd0_count = 6; // Make, Model, Orientation, SubIFDs, ExifIFD, DNGVersion
		let ifd1_count = 3; // Compression, JPEG_OFFSET, JPEG_LENGTH
		let sub_count = 3; // Compression, JPEG_OFFSET, JPEG_LENGTH

		let ifd0_at = 8usize;
		let ifd1_at = ifd0_at + ifd_len(ifd0_count);
		let sub_at = ifd1_at + ifd_len(ifd1_count);
		let exif_at = sub_at + ifd_len(sub_count);
		let data_start = exif_at + ifd_len(exif_entries.len());

		// First pass to compute extra data size for strings/rationals.
		let mut data = Vec::new();
		let write_ifd =
			|entries: &[(u16, u16, u32, Vec<u8>)], next: u32, data: &mut Vec<u8>| -> Vec<u8> {
				let mut sorted = entries.to_vec();
				sorted.sort_by_key(|e| e.0);
				let mut out = u16b(little, sorted.len() as u16);
				for (tag, kind, count, val) in sorted {
					out.extend_from_slice(&u16b(little, tag));
					out.extend_from_slice(&u16b(little, kind));
					out.extend_from_slice(&u32b(little, count));
					if val.len() <= 4 {
						let mut inline = val;
						inline.resize(4, 0);
						out.extend_from_slice(&inline);
					} else {
						let at = (data_start + data.len()) as u32;
						out.extend_from_slice(&u32b(little, at));
						data.extend_from_slice(&val);
					}
				}
				out.extend_from_slice(&u32b(little, next));
				out
			};

		let ifd0_entries = vec![
			ascii_e(0x010f, "Leica"),
			ascii_e(0x0110, "M11"),
			(0x0112, 3, 1, short(little, orientation)),
			// Use TIFF `IFD` field type (13) to test type-13 SubIFDs!
			(tag::SUB_IFDS, 13, 1, u32b(little, sub_at as u32)),
			(tag::EXIF_IFD, 4, 1, u32b(little, exif_at as u32)),
			(tag::DNG_VERSION, 1, 4, vec![1, 6, 0, 0]),
		];
		let ifd0_bytes = write_ifd(&ifd0_entries, ifd1_at as u32, &mut data);
		let exif_bytes = write_ifd(&exif_entries, 0, &mut data);

		let small_at = (data_start + data.len()) as u32;
		data.extend_from_slice(small_jpeg);
		let large_at = (data_start + data.len()) as u32;
		data.extend_from_slice(large_jpeg);

		let ifd1_entries = vec![
			(tag::COMPRESSION, 3, 1, short(little, 6)),
			(tag::JPEG_OFFSET, 4, 1, u32b(little, small_at)),
			(tag::JPEG_LENGTH, 4, 1, u32b(little, small_jpeg.len() as u32)),
		];
		let sub_entries = vec![
			(tag::COMPRESSION, 3, 1, short(little, 6)),
			(tag::JPEG_OFFSET, 4, 1, u32b(little, large_at)),
			(tag::JPEG_LENGTH, 4, 1, u32b(little, large_jpeg.len() as u32)),
		];
		let mut dummy = Vec::new();
		let ifd1_bytes = write_ifd(&ifd1_entries, 0, &mut dummy);
		let sub_bytes = write_ifd(&sub_entries, 0, &mut dummy);

		let mut out = if little { b"II*\0" } else { b"MM\0*" }.to_vec();
		out.extend_from_slice(&u32b(little, ifd0_at as u32));
		out.extend_from_slice(&ifd0_bytes);
		out.extend_from_slice(&ifd1_bytes);
		out.extend_from_slice(&sub_bytes);
		out.extend_from_slice(&exif_bytes);
		out.extend_from_slice(&data);
		out
	}

	/// Builds a synthetic Canon CR2 (`II*\0` + `CR\x02\0` at offset 8) with
	/// a full preview in IFD0 (`StripOffsets` + `Compression` 6) and a tiny
	/// thumbnail in IFD1 (`JPEGInterchangeFormat`).
	fn synthetic_cr2(large_jpeg: &[u8], small_jpeg: &[u8]) -> Vec<u8> {
		let ifd_len = |n: usize| 2 + n * 12 + 4;
		let ifd0_at = 16usize;
		let ifd1_at = ifd0_at + ifd_len(4);
		let data_start = ifd1_at + ifd_len(2);
		let large_at = data_start as u32;
		let small_at = (data_start + large_jpeg.len()) as u32;

		let write_ifd = |entries: &[(u16, u16, u32, u32)], next: u32| -> Vec<u8> {
			let mut out = (entries.len() as u16).to_le_bytes().to_vec();
			for &(tag, kind, count, val) in entries {
				out.extend_from_slice(&tag.to_le_bytes());
				out.extend_from_slice(&kind.to_le_bytes());
				out.extend_from_slice(&count.to_le_bytes());
				out.extend_from_slice(&val.to_le_bytes());
			}
			out.extend_from_slice(&next.to_le_bytes());
			out
		};

		let ifd0 = write_ifd(
			&[
				(tag::COMPRESSION, 3, 1, 6),
				(0x0112, 3, 1, 1),
				(tag::STRIP_OFFSETS, 4, 1, large_at),
				(tag::STRIP_COUNTS, 4, 1, large_jpeg.len() as u32),
			],
			ifd1_at as u32,
		);
		let ifd1 = write_ifd(
			&[(tag::JPEG_OFFSET, 4, 1, small_at), (tag::JPEG_LENGTH, 4, 1, small_jpeg.len() as u32)],
			0,
		);

		let mut out = b"II*\0".to_vec();
		out.extend_from_slice(&(ifd0_at as u32).to_le_bytes());
		out.extend_from_slice(b"CR\x02\0");
		out.extend_from_slice(&0u32.to_le_bytes());
		out.extend_from_slice(&ifd0);
		out.extend_from_slice(&ifd1);
		out.extend_from_slice(large_jpeg);
		out.extend_from_slice(small_jpeg);
		out
	}

	/// Builds a synthetic Panasonic RW2 (`IIU\0`) carrying `JpgFromRaw`
	/// (`0x002e`) and EXIF `Make`/`Model`.
	fn synthetic_rw2(preview: &[u8]) -> Vec<u8> {
		let ifd0_at = 8usize;
		let ifd_len = 2 + 3 * 12 + 4;
		let data_start = ifd0_at + ifd_len;
		let make = ascii("Panasonic");
		let model = ascii("DC-S5M2");
		let make_at = data_start as u32;
		let model_at = make_at + make.len() as u32;
		let jpg_at = model_at + model.len() as u32;

		let mut out = b"IIU\0".to_vec();
		out.extend_from_slice(&(ifd0_at as u32).to_le_bytes());
		out.extend_from_slice(&3u16.to_le_bytes());
		for (tag, kind, count, val) in [
			(tag::JPG_FROM_RAW, 7u16, preview.len() as u32, jpg_at),
			(0x010f, 2, make.len() as u32, make_at),
			(0x0110, 2, model.len() as u32, model_at),
		] {
			out.extend_from_slice(&tag.to_le_bytes());
			out.extend_from_slice(&kind.to_le_bytes());
			out.extend_from_slice(&count.to_le_bytes());
			out.extend_from_slice(&val.to_le_bytes());
		}
		out.extend_from_slice(&0u32.to_le_bytes());
		out.extend_from_slice(&make);
		out.extend_from_slice(&model);
		out.extend_from_slice(preview);
		out
	}

	/// Builds a synthetic Olympus ORF (`IIRO` or `IIRS`) with an embedded JPEG.
	fn synthetic_orf(magic: [u8; 4], preview: &[u8]) -> Vec<u8> {
		let ifd0_at = 8usize;
		let ifd_len = 2 + 3 * 12 + 4;
		let data_start = ifd0_at + ifd_len;
		let make = ascii("OM Digital Solutions");
		let make_at = data_start as u32;
		let jpg_at = make_at + make.len() as u32;

		let mut out = magic.to_vec();
		out.extend_from_slice(&(ifd0_at as u32).to_le_bytes());
		out.extend_from_slice(&3u16.to_le_bytes());
		for (tag, kind, count, val) in [
			(0x010f, 2u16, make.len() as u32, make_at),
			(tag::JPEG_OFFSET, 4, 1, jpg_at),
			(tag::JPEG_LENGTH, 4, 1, preview.len() as u32),
		] {
			out.extend_from_slice(&tag.to_le_bytes());
			out.extend_from_slice(&kind.to_le_bytes());
			out.extend_from_slice(&count.to_le_bytes());
			out.extend_from_slice(&val.to_le_bytes());
		}
		out.extend_from_slice(&0u32.to_le_bytes());
		out.extend_from_slice(&make);
		out.extend_from_slice(preview);
		out
	}

	/// Builds a synthetic Fujifilm RAF with an embedded JPEG at offset 92.
	fn synthetic_raf(preview: &[u8]) -> Vec<u8> {
		let mut out = vec![0u8; 92];
		out[..16].copy_from_slice(RAF_MAGIC);
		out[16..20].copy_from_slice(b"0201");
		out[84..88].copy_from_slice(&92u32.to_be_bytes());
		out[88..92].copy_from_slice(&(preview.len() as u32).to_be_bytes());
		out.extend_from_slice(preview);
		out
	}

	/// Builds a synthetic Canon CR3 with `CMT1`/`CMT2` EXIF, `THMB`, `PRVW`
	/// and optionally a `trak` preview sample inside `mdat` (`use_co64`).
	fn synthetic_cr3(
		thumb_jpeg: &[u8],
		prvw_jpeg: &[u8],
		mdat_jpeg: Option<&[u8]>,
		use_co64: bool,
	) -> Vec<u8> {
		let ftyp = box_of(*b"ftyp", b"crx \0\0\0\x01crx isom");

		let ascii_e = |tag, s: &str| (tag, 2u16, s.len() as u32 + 1, ascii(s));
		let cmt1 = exif_tiff(
			true,
			&[
				ascii_e(0x010f, "Canon"),
				ascii_e(0x0110, "Canon EOS R5"),
				(0x0112, 3, 1, short(true, 6)),
			],
			&[],
		);
		let cmt2 = exif_tiff(
			true,
			&[
				(0x829a, 5, 1, rational(true, 1, 1000)),
				(0x829d, 5, 1, rational(true, 40, 10)),
				(0x8827, 3, 1, short(true, 800)),
				ascii_e(0x9003, "2025:06:15 09:30:00"),
				(0x920a, 5, 1, rational(true, 85, 1)),
				ascii_e(0xa434, "RF85mm F1.2 L"),
			],
			&[],
		);

		let mut thmb_body = vec![0u8; 16];
		thmb_body[4..6].copy_from_slice(&8u16.to_be_bytes());
		thmb_body[6..8].copy_from_slice(&8u16.to_be_bytes());
		thmb_body[8..12].copy_from_slice(&(thumb_jpeg.len() as u32).to_be_bytes());
		thmb_body.extend_from_slice(thumb_jpeg);

		let mut meta_children = Vec::new();
		meta_children.extend_from_slice(&box_of(*b"CNCV", b"CanonCRM0005"));
		meta_children.extend_from_slice(&box_of(*b"CMT1", &cmt1));
		meta_children.extend_from_slice(&box_of(*b"CMT2", &cmt2));
		meta_children.extend_from_slice(&box_of(*b"THMB", &thmb_body));
		let meta_uuid = uuid_box(CR3_META_UUID, &meta_children);

		let mut prvw_body = vec![0u8; 16];
		prvw_body[6..8].copy_from_slice(&16u16.to_be_bytes());
		prvw_body[8..10].copy_from_slice(&16u16.to_be_bytes());
		prvw_body[12..16].copy_from_slice(&(prvw_jpeg.len() as u32).to_be_bytes());
		prvw_body.extend_from_slice(prvw_jpeg);
		let mut prvw_uuid_body = vec![0u8; 8];
		prvw_uuid_body.extend_from_slice(&box_of(*b"PRVW", &prvw_body));
		let prvw_uuid = uuid_box(CR3_PREVIEW_UUID, &prvw_uuid_body);

		let build = |mdat_offset: u64| -> Vec<u8> {
			let mut moov_body = meta_uuid.clone();
			if let Some(track_jpeg) = mdat_jpeg {
				let mut stsz_body = Vec::new();
				stsz_body.extend_from_slice(&0u32.to_be_bytes()); // variable sizes
				stsz_body.extend_from_slice(&1u32.to_be_bytes()); // 1 sample
				stsz_body.extend_from_slice(&(track_jpeg.len() as u32).to_be_bytes());
				let stsz = full_box(*b"stsz", 0, &stsz_body);

				let mut body = 1u32.to_be_bytes().to_vec();
				let offsets = if use_co64 {
					body.extend_from_slice(&mdat_offset.to_be_bytes());
					full_box(*b"co64", 0, &body)
				} else {
					body.extend_from_slice(&(mdat_offset as u32).to_be_bytes());
					full_box(*b"stco", 0, &body)
				};

				let stbl = box_of(*b"stbl", &[stsz, offsets].concat());
				let minf = box_of(*b"minf", &stbl);
				let mdia = box_of(*b"mdia", &minf);
				let trak = box_of(*b"trak", &mdia);
				moov_body.extend_from_slice(&trak);
			}
			let moov = box_of(*b"moov", &moov_body);
			let mut out = ftyp.clone();
			out.extend_from_slice(&moov);
			out.extend_from_slice(&prvw_uuid);
			if let Some(track_jpeg) = mdat_jpeg {
				// Prefix `mdat` with 4 non-JPEG bytes so only `stco`/`co64` locates
				// it.
				let mut payload = b"CRX!".to_vec();
				payload.extend_from_slice(track_jpeg);
				out.extend_from_slice(&box_of(*b"mdat", &payload));
			}
			out
		};

		let prefix_len = if let Some(track_jpeg) = mdat_jpeg {
			let probe = build(0);
			// Track JPEG sits at the end of `mdat`, right after `"CRX!"`.
			(probe.len() - track_jpeg.len()) as u64
		} else {
			0
		};
		build(prefix_len)
	}

	#[test]
	fn tiff_dng_picks_largest_embedded_jpeg_and_extracts_exif() {
		let small = make_jpeg(8, 8, RED);
		let large = make_jpeg(24, 16, BLUE);
		for little in [true, false] {
			let dng = synthetic_dng(little, &small, &large, 6);
			assert_eq!(Format::sniff(&dng), Some(Format::Raw));

			let meta = info(&dng).unwrap();
			assert_eq!(meta.format, Format::Raw);
			// Orientation 6 swaps 24×16 → 16×24.
			assert_eq!((meta.width, meta.height), (16, 24));
			assert_eq!(meta.orientation, Orientation::Rotate90);
			assert_eq!(meta.exif, [
				("Camera", "Leica M11".to_owned()),
				("Lens", "Summilux-M 50mm f/1.4".to_owned()),
				("Taken", "2025-03-14 10:20:30".to_owned()),
				("Exposure", "1/500 s".to_owned()),
				("Aperture", "ƒ/2.8".to_owned()),
				("ISO", "200".to_owned()),
				("Focal length", "50 mm".to_owned()),
			]);

			let bitmap = decode(Format::Raw, &dng, Limits::NONE).unwrap();
			assert_eq!((bitmap.width, bitmap.height), (16, 24));
			let Rgba8([r, _, b, _]) = bitmap.pixel(8, 12);
			assert!(b > 180 && r < 80, "expected blue large preview, got ({r}, {b})");
		}
	}

	#[test]
	fn cr2_orf_rw2_and_cfa_tiff_raws_sniff_and_decode() {
		let small = make_jpeg(8, 8, RED);
		let large = make_jpeg(24, 16, GREEN);

		// Canon CR2: strip preview in IFD0 beats smaller IFD1 thumbnail.
		let cr2 = synthetic_cr2(&large, &small);
		assert_eq!(Format::sniff(&cr2), Some(Format::Raw));
		let meta = info(&cr2).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Raw, 24, 16));
		let bmp = decode(Format::Raw, &cr2, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (24, 16));
		assert!(bmp.pixel(12, 8).0[1] > 160);

		// Panasonic RW2 (`IIU\0` + `JpgFromRaw`).
		let rw2 = synthetic_rw2(&large);
		assert_eq!(Format::sniff(&rw2), Some(Format::Raw));
		let meta = info(&rw2).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Raw, 24, 16));
		assert_eq!(meta.exif, [("Camera", "Panasonic DC-S5M2".to_owned())]);
		assert_eq!(decode(Format::Raw, &rw2, Limits::NONE).unwrap().width, 24);

		// Olympus ORF (`IIRO` and `IIRS`).
		for magic in [*b"IIRO", *b"IIRS"] {
			let orf = synthetic_orf(magic, &large);
			assert_eq!(Format::sniff(&orf), Some(Format::Raw));
			let meta = info(&orf).unwrap();
			assert_eq!((meta.format, meta.width, meta.height), (Format::Raw, 24, 16));
			assert_eq!(meta.exif, [("Camera", "OM Digital Solutions".to_owned())]);
			assert_eq!(decode(Format::Raw, &orf, Limits::NONE).unwrap().height, 16);
		}

		// Standard TIFF-EP RAW (NEF/ARW/PEF/SRW: `NewSubfileType = 1` + `SubIFDs`
		// with CFA + embedded JPEG, no `DNGVersion`).
		let ifd_len = |n: usize| 2 + n * 12 + 4;
		let ifd0_at = 8usize;
		let sub_cfa_at = ifd0_at + ifd_len(3);
		let sub_jpg_at = sub_cfa_at + ifd_len(2);
		let data_at = sub_jpg_at + ifd_len(2);
		let sub_offsets_at = data_at as u32;
		let jpg_at = sub_offsets_at + 8;
		let mut nef = b"II*\0".to_vec();
		nef.extend_from_slice(&(ifd0_at as u32).to_le_bytes());
		// IFD0: NewSubfileType = 1, SubIFDs = [sub_cfa_at, sub_jpg_at],
		// Orientation = 1.
		nef.extend_from_slice(&3u16.to_le_bytes());
		for (t, k, c, v) in [
			(tag::NEW_SUBFILE_TYPE, 4u16, 1u32, 1u32),
			(0x0112, 3, 1, 1),
			(tag::SUB_IFDS, 4, 2, sub_offsets_at),
		] {
			nef.extend_from_slice(&t.to_le_bytes());
			nef.extend_from_slice(&k.to_le_bytes());
			nef.extend_from_slice(&c.to_le_bytes());
			nef.extend_from_slice(&v.to_le_bytes());
		}
		nef.extend_from_slice(&0u32.to_le_bytes());
		// SubIFD 0: CFA photometric (32803) + Nikon compression (34713).
		nef.extend_from_slice(&2u16.to_le_bytes());
		for (t, k, c, v) in
			[(tag::COMPRESSION, 3u16, 1u32, 34713u32), (tag::PHOTOMETRIC, 3, 1, 32803)]
		{
			nef.extend_from_slice(&t.to_le_bytes());
			nef.extend_from_slice(&k.to_le_bytes());
			nef.extend_from_slice(&c.to_le_bytes());
			nef.extend_from_slice(&v.to_le_bytes());
		}
		nef.extend_from_slice(&0u32.to_le_bytes());
		// SubIFD 1: full preview JPEG.
		nef.extend_from_slice(&2u16.to_le_bytes());
		for (t, k, c, v) in
			[(tag::JPEG_OFFSET, 4u16, 1u32, jpg_at), (tag::JPEG_LENGTH, 4, 1, large.len() as u32)]
		{
			nef.extend_from_slice(&t.to_le_bytes());
			nef.extend_from_slice(&k.to_le_bytes());
			nef.extend_from_slice(&c.to_le_bytes());
			nef.extend_from_slice(&v.to_le_bytes());
		}
		nef.extend_from_slice(&0u32.to_le_bytes());
		nef.extend_from_slice(&(sub_cfa_at as u32).to_le_bytes());
		nef.extend_from_slice(&(sub_jpg_at as u32).to_le_bytes());
		nef.extend_from_slice(&large);
		assert_eq!(Format::sniff(&nef), Some(Format::Raw));
		let meta = info(&nef).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Raw, 24, 16));
		assert_eq!(decode(Format::Raw, &nef, Limits::NONE).unwrap().width, 24);
	}

	#[test]
	fn fujifilm_raf_decodes_embedded_jpeg_and_exif() {
		let exif_block = exif_tiff(
			false,
			&[
				(0x010f, 2, 9, ascii("FUJIFILM")),
				(0x0110, 2, 5, ascii("X-T5")),
				(0x0112, 3, 1, short(false, 8)),
			],
			&[(0x8827, 3, 1, short(false, 125))],
		);
		let preview = jpeg_with_exif(&make_jpeg(24, 16, BLUE), &exif_block);
		let raf = synthetic_raf(&preview);
		assert_eq!(Format::sniff(&raf), Some(Format::Raw));

		let meta = info(&raf).unwrap();
		assert_eq!(meta.format, Format::Raw);
		assert_eq!(meta.orientation, Orientation::Rotate270);
		assert_eq!((meta.width, meta.height), (16, 24));
		assert_eq!(meta.exif, [("Camera", "FUJIFILM X-T5".to_owned()), ("ISO", "125".to_owned()),]);

		let bitmap = decode(Format::Raw, &raf, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (16, 24));
		assert!(bitmap.pixel(8, 12).0[2] > 180);
	}

	#[test]
	fn canon_cr3_picks_largest_preview_and_extracts_cmt1_cmt2_exif() {
		let thumb = make_jpeg(8, 8, RED);
		let prvw = make_jpeg(16, 16, GREEN);
		let full = make_jpeg(32, 16, BLUE);

		// Without a track, `PRVW` beats `THMB`.
		let cr3_prvw = synthetic_cr3(&thumb, &prvw, None, false);
		assert_eq!(Format::sniff(&cr3_prvw), Some(Format::Raw));
		let meta = info(&cr3_prvw).unwrap();
		assert_eq!((meta.format, meta.width, meta.height), (Format::Raw, 16, 16));
		assert_eq!(meta.orientation, Orientation::Rotate90);
		assert_eq!(meta.exif, [
			("Camera", "Canon EOS R5".to_owned()),
			("Lens", "RF85mm F1.2 L".to_owned()),
			("Taken", "2025-06-15 09:30:00".to_owned()),
			("Exposure", "1/1000 s".to_owned()),
			("Aperture", "ƒ/4".to_owned()),
			("ISO", "800".to_owned()),
			("Focal length", "85 mm".to_owned()),
		]);
		let bmp = decode(Format::Raw, &cr3_prvw, Limits::NONE).unwrap();
		assert!(bmp.pixel(8, 8).0[1] > 160, "expected green PRVW");

		// With a full-res track in `mdat` (`stco` and `co64`), track sample beats
		// `PRVW`.
		for use_co64 in [false, true] {
			let cr3_full = synthetic_cr3(&thumb, &prvw, Some(&full), use_co64);
			assert_eq!(Format::sniff(&cr3_full), Some(Format::Raw));
			let meta = info(&cr3_full).unwrap();
			// 32×16 rotated 90° → 16×32.
			assert_eq!((meta.width, meta.height), (16, 32));
			let bmp = decode(Format::Raw, &cr3_full, Limits::NONE).unwrap();
			assert_eq!((bmp.width, bmp.height), (16, 32));
			assert!(bmp.pixel(8, 16).0[2] > 180, "expected blue full mdat track");
		}
	}

	#[test]
	fn normal_baseline_tiff_does_not_sniff_as_raw() {
		let normal = exif_tiff(
			true,
			&[
				(256, 3, 1, short(true, 2)),
				(257, 3, 1, short(true, 1)),
				(258, 3, 1, short(true, 8)),
				(259, 3, 1, short(true, 1)),
				(262, 3, 1, short(true, 1)),
			],
			&[],
		);
		assert_eq!(Format::sniff(&normal), Some(Format::Tiff));
	}

	#[test]
	fn limits_zero_dimensions_wrong_magic_cycles_and_truncation() {
		let small = make_jpeg(8, 8, RED);
		let large = make_jpeg(24, 16, BLUE);
		let dng = synthetic_dng(true, &small, &large, 1);
		let cr2 = synthetic_cr2(&large, &small);
		let rw2 = synthetic_rw2(&large);
		let orf = synthetic_orf(*b"IIRO", &large);
		let raf = synthetic_raf(&large);
		let cr3 = synthetic_cr3(&small, &large, None, false);

		// Header larger than Limits returns TooLarge before allocating pixels.
		for sample in [&dng, &cr2, &rw2, &orf, &raf, &cr3] {
			assert_eq!(
				decode(Format::Raw, sample, Limits { side: 10, ..Limits::NONE }),
				Err(Error::TooLarge)
			);
			assert_eq!(
				decode(Format::Raw, sample, Limits { pixels: 100, ..Limits::NONE }),
				Err(Error::TooLarge)
			);
		}

		// Zero dimensions in embedded JPEG SOF0.
		let zero_dim_jpeg = [
			0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x00, 0x00, 0x10, 0x01, 0x01, 0x11, 0x00,
			0xff, 0xda, 0x00, 0x02, 0xff, 0xd9,
		];
		let zero_raf = synthetic_raf(&zero_dim_jpeg);
		assert!(read_info(Format::Raw, &zero_raf).is_err());
		assert!(decode(Format::Raw, &zero_raf, Limits::NONE).is_err());

		// Wrong magic.
		let bad_inputs: [&[u8]; 4] =
			[b"", b"not a raw file", b"FUJIFILMCCD-RAW", b"\0\0\0\x14ftypmp42\0\0\0\0mp42"];
		for bad in bad_inputs {
			assert_ne!(Format::sniff(bad), Some(Format::Raw));
			assert!(read_info(Format::Raw, bad).is_err());
			assert!(decode(Format::Raw, bad, Limits::NONE).is_err());
		}

		// Circular TIFF IFD (`SubIFDs` and `next_ifd` pointing back at IFD0)
		// stays bounded.
		let mut cyclic = b"II*\0\x08\0\0\0".to_vec();
		cyclic.extend_from_slice(&2u16.to_le_bytes());
		// DNGVersion + SubIFDs pointing to offset 8 + next_ifd pointing to offset
		// 8.
		for (tag, kind, count, val) in
			[(tag::SUB_IFDS, 4u16, 1u32, 8u32), (tag::DNG_VERSION, 1, 4, 1)]
		{
			cyclic.extend_from_slice(&tag.to_le_bytes());
			cyclic.extend_from_slice(&kind.to_le_bytes());
			cyclic.extend_from_slice(&count.to_le_bytes());
			cyclic.extend_from_slice(&val.to_le_bytes());
		}
		cyclic.extend_from_slice(&8u32.to_le_bytes());
		assert_eq!(Format::sniff(&cyclic), Some(Format::Raw));
		assert!(decode(Format::Raw, &cyclic, Limits::NONE).is_err());

		// Every truncated prefix never panics.
		for sample in [&dng, &cr2, &rw2, &orf, &raf, &cr3] {
			for len in 0..sample.len() {
				let _ = Format::sniff(&sample[..len]);
				let _ = read_info(Format::Raw, &sample[..len]);
				let _ = decode(Format::Raw, &sample[..len], Limits::NONE);
			}
		}
	}
}
