//! The HEIF box structure of an AVIF file: the `meta` box's items, where
//! their data lies (`iloc`, `idat`), how they relate (`iref`) and the
//! properties associated with them (`iprp`), resolved into the [`Image`] to
//! decode.
//!
//! Every read is bounds-checked and every count is bounded by the bytes
//! that must hold its entries, so no input can make the parser panic or
//! allocate beyond its size. Boxes nest only along the fixed paths read
//! here, so nesting depth is bounded by construction.

use std::borrow::Cow;

use super::{sequence, yuv::Cicp};
use crate::{Error, Orientation, PixelRect, malformed};

/// The auxiliary type URNs of an alpha plane (AVIF, and HEVC's as HEIF
/// writers also use it).
const ALPHA_URNS: [&[u8]; 2] =
	[b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha", b"urn:mpeg:hevc:2015:auxid:1"];

/// What to decode: the color image with its alpha plane and how to show
/// them.
#[derive(Debug)]
pub struct Image<'a> {
	/// The color (or gray) image.
	pub color:           Coded<'a>,
	/// The alpha plane, when the image has one.
	pub alpha:           Option<Coded<'a>>,
	/// Whether the color is premultiplied by the alpha.
	pub premultiplied:   bool,
	/// The stored width in px (`ispe`, the grid's output or the track's).
	pub width:           u32,
	/// The stored height in px.
	pub height:          u32,
	/// Bits per sample, when stated (`pixi`, else `av1C`).
	pub depth:           Option<u8>,
	/// Whether the image is grayscale (`av1C` monochrome).
	pub monochrome:      bool,
	/// The container's color signaling (`colr` of type `nclx`).
	pub nclx:            Option<Cicp>,
	/// The embedded ICC profile (`colr` of type `prof` or `rICC`).
	pub icc:             Option<&'a [u8]>,
	/// The clean aperture (`clap`).
	pub clap:            Option<Clap>,
	/// What rotation (`irot`) then mirroring (`imir`) amount to.
	pub orientation:     Orientation,
	/// The AV1 operating point to decode (`a1op`).
	pub operating_point: u8,
	/// The EXIF metadata item describing the image.
	pub exif:            Option<Location<'a>>,
}

/// One coded image: an AV1 payload or a grid of them.
#[derive(Debug)]
pub enum Coded<'a> {
	/// An AV1 image item's data (or a track's sample).
	Single(Location<'a>),
	/// A grid of AV1 image items.
	Grid(Grid<'a>),
}

/// An image grid (`grid` item): tiles of one size laid in rows, cropped to
/// the output size.
#[derive(Debug)]
pub struct Grid<'a> {
	/// Tile rows.
	pub rows:    u32,
	/// Tile columns.
	pub columns: u32,
	/// The output width in px.
	pub width:   u32,
	/// The output height in px.
	pub height:  u32,
	/// The tiles' data in raster order.
	pub tiles:   Vec<Location<'a>>,
}

/// Where an item's data lies: extents of the file or of the `idat` box.
#[derive(Clone, Debug)]
pub struct Location<'a> {
	/// The bytes the extents address.
	source:  &'a [u8],
	/// `(offset, length)` of each extent, a length of 0 meaning "to the end
	/// of the source".
	extents: Vec<(u64, u64)>,
}

impl<'a> Location<'a> {
	/// `length` bytes of `source` at `offset`.
	pub fn new(source: &'a [u8], offset: u64, length: u64) -> Self {
		Self { source, extents: vec![(offset, length)] }
	}

	/// The data: borrowed when it is one extent, joined when several.
	pub fn bytes(&self) -> Result<Cow<'a, [u8]>, Error> {
		match self.extents.as_slice() {
			[] => Err(malformed(aiden_i18n::tr!("error.an_avif_item_has_no_data"))),
			&[extent] => self.extent(extent).map(Cow::Borrowed),
			extents => {
				let mut total = 0usize;
				for &extent in extents {
					total = total.saturating_add(self.extent(extent)?.len());
				}
				// Extents of a valid file never overlap: more data than the
				// source holds is an attempt to amplify it.
				if total > self.source.len() {
					return Err(malformed(aiden_i18n::tr!("error.avif_item_extents_overlap")));
				}
				let mut joined = Vec::with_capacity(total);
				for &extent in extents {
					joined.extend_from_slice(self.extent(extent)?);
				}
				Ok(Cow::Owned(joined))
			},
		}
	}

	/// One extent's bytes.
	fn extent(&self, (offset, length): (u64, u64)) -> Result<&'a [u8], Error> {
		let outside = || malformed(aiden_i18n::tr!("error.avif_item_data_lies_outside_the_file"));
		let start = usize::try_from(offset).map_err(|_| outside())?;
		let end = if length == 0 {
			self.source.len()
		} else {
			usize::try_from(length)
				.ok()
				.and_then(|length| start.checked_add(length))
				.ok_or_else(outside)?
		};
		self.source.get(start..end).ok_or_else(outside)
	}
}

/// A clean aperture (`clap`): a centered crop in rationals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clap {
	/// Width as numerator and denominator.
	pub width:      (u32, u32),
	/// Height as numerator and denominator.
	pub height:     (u32, u32),
	/// Horizontal offset of the center from the image's center.
	pub horizontal: (i32, u32),
	/// Vertical offset of the center from the image's center.
	pub vertical:   (i32, u32),
}

impl Clap {
	/// The crop of a `width × height` image, when it is whole pixels inside
	/// the image (as libavif requires); `None` otherwise.
	pub fn rect(self, width: u32, height: u32) -> Option<PixelRect> {
		let (x, w) = Self::span(self.width, self.horizontal, width)?;
		let (y, h) = Self::span(self.height, self.vertical, height)?;
		Some(PixelRect::new(x, y, w, h))
	}

	/// The first pixel and length of a crop of `size` px along one axis.
	fn span(
		(num, den): (u32, u32),
		(off_num, off_den): (i32, u32),
		size: u32,
	) -> Option<(u32, u32)> {
		if den == 0 || off_den == 0 || !num.is_multiple_of(den) {
			return None;
		}
		let length = num / den;
		if length == 0 || length > size {
			return None;
		}
		// start = offset + (size - length) / 2, exactly.
		let numerator = 2 * i128::from(off_num) + i128::from(size - length) * i128::from(off_den);
		let denominator = 2 * i128::from(off_den);
		if numerator % denominator != 0 {
			return None;
		}
		let start = u32::try_from(numerator / denominator).ok()?;
		(start.checked_add(length)? <= size).then_some((start, length))
	}
}

/// What an AV1 codec configuration (`av1C`) says of the samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Av1Config {
	/// Bits per sample: 8, 10 or 12.
	pub depth:      u8,
	/// Whether only luma is coded.
	pub monochrome: bool,
}

impl Av1Config {
	/// Reads an `av1C` box body.
	pub fn parse(body: &[u8]) -> Result<Self, Error> {
		let [_marker_version, _profile_level, flags, _] = Bytes::new(body).array::<4>()?;
		let high = flags & 0x40 != 0;
		let twelve = flags & 0x20 != 0;
		let depth = match (high, twelve) {
			(false, _) => 8,
			(true, false) => 10,
			(true, true) => 12,
		};
		Ok(Self { depth, monochrome: flags & 0x10 != 0 })
	}
}

/// A big-endian reader that consumes a box body from the front.
#[derive(Clone, Copy, Debug)]
pub struct Bytes<'a> {
	/// What is left to read.
	data: &'a [u8],
}

impl<'a> Bytes<'a> {
	/// A reader over `data`.
	pub const fn new(data: &'a [u8]) -> Self {
		Self { data }
	}

	/// The next `n` bytes.
	pub fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
		let (head, rest) = self.data.split_at_checked(n).ok_or_else(truncated)?;
		self.data = rest;
		Ok(head)
	}

	/// The next `N` bytes.
	pub fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
		let (head, rest) = self.data.split_first_chunk::<N>().ok_or_else(truncated)?;
		self.data = rest;
		Ok(*head)
	}

	/// The next byte.
	pub fn u8(&mut self) -> Result<u8, Error> {
		let [byte] = self.array()?;
		Ok(byte)
	}

	/// The next 16-bit value.
	pub fn u16(&mut self) -> Result<u16, Error> {
		self.array().map(u16::from_be_bytes)
	}

	/// The next 32-bit value.
	pub fn u32(&mut self) -> Result<u32, Error> {
		self.array().map(u32::from_be_bytes)
	}

	/// The next 64-bit value.
	pub fn u64(&mut self) -> Result<u64, Error> {
		self.array().map(u64::from_be_bytes)
	}

	/// An item or track ID: 32 bits when `wide`, else 16.
	pub fn id(&mut self, wide: bool) -> Result<u32, Error> {
		if wide {
			self.u32()
		} else {
			self.u16().map(u32::from)
		}
	}

	/// An `iloc` field of `size` bytes (0, 4 or 8; 0 reads as 0).
	fn sized(&mut self, size: u8) -> Result<u64, Error> {
		match size {
			0 => Ok(0),
			4 => self.u32().map(u64::from),
			8 => self.u64(),
			_ => Err(malformed(aiden_i18n::tr!("error.invalid_avif_iloc_field_size"))),
		}
	}

	/// A NUL-terminated string (without the NUL; the rest when unterminated).
	pub fn string(&mut self) -> &'a [u8] {
		let end = self.data.iter().position(|&b| b == 0);
		let (text, rest) = match end {
			Some(end) => (self.data.get(..end), self.data.get(end + 1..)),
			None => (Some(self.data), None),
		};
		self.data = rest.unwrap_or_default();
		text.unwrap_or_default()
	}

	/// What is left.
	pub const fn rest(self) -> &'a [u8] {
		self.data
	}
}

/// The error for reading past a box's end.
fn truncated() -> Error {
	malformed(aiden_i18n::tr!("error.truncated_avif_box"))
}

/// A box: its type and body.
#[derive(Clone, Copy, Debug)]
pub struct Atom<'a> {
	/// The four-character type.
	pub kind: [u8; 4],
	/// The bytes after the header.
	pub body: &'a [u8],
}

/// The boxes laid end to end in some bytes; the first malformed header
/// yields an error and ends the iteration.
#[derive(Clone, Debug)]
pub struct Atoms<'a> {
	/// The bytes not yet read.
	data: &'a [u8],
}

/// The boxes in `data`.
pub const fn atoms(data: &[u8]) -> Atoms<'_> {
	Atoms { data }
}

impl<'a> Atoms<'a> {
	/// Reads the next box header.
	fn read(&mut self) -> Result<Atom<'a>, Error> {
		let mut bytes = Bytes::new(self.data);
		let size = bytes.u32()?;
		let kind = bytes.array::<4>()?;
		let (size, mut header) = match size {
			0 => (self.data.len(), 8),
			1 => (usize::try_from(bytes.u64()?).unwrap_or(usize::MAX), 16),
			size => (size as usize, 8),
		};
		if kind == *b"uuid" {
			bytes.take(16)?;
			header += 16;
		}
		if size < header {
			return Err(malformed(aiden_i18n::tr!("error.invalid_avif_box_size")));
		}
		let body = self
			.data
			.get(header..size)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.an_avif_box_overruns_its_parent")))?;
		self.data = self.data.get(size..).unwrap_or_default();
		Ok(Atom { kind, body })
	}
}

impl<'a> Iterator for Atoms<'a> {
	type Item = Result<Atom<'a>, Error>;

	fn next(&mut self) -> Option<Self::Item> {
		if self.data.is_empty() {
			return None;
		}
		let atom = self.read();
		if atom.is_err() {
			self.data = &[];
		}
		Some(atom)
	}
}

/// A full box's version and flags, and a reader over the rest.
pub fn full(body: &[u8]) -> Result<(u8, u32, Bytes<'_>), Error> {
	let mut bytes = Bytes::new(body);
	let word = bytes.u32()?;
	Ok(((word >> 24) as u8, word & 0x00ff_ffff, bytes))
}

/// The handler type of an `hdlr` box.
pub fn handler(body: &[u8]) -> Result<[u8; 4], Error> {
	let (_, _, mut bytes) = full(body)?;
	bytes.u32()?;
	bytes.array()
}

/// The container metadata of a HEIF still image (any codec: HEVC, AVC, …).
#[cfg(target_vendor = "apple")]
#[derive(Debug)]
pub struct HeifInfo<'a> {
	/// Stored width in px (`ispe` or `grid`).
	pub width:       u32,
	/// Stored height in px.
	pub height:      u32,
	/// Bits per sample, when stated (`pixi`).
	pub depth:       Option<u8>,
	/// Whether an auxiliary alpha item is present.
	pub has_alpha:   bool,
	/// The container's color signaling (`colr` of type `nclx`).
	pub nclx:        Option<Cicp>,
	/// The embedded ICC profile (`colr` of type `prof` or `rICC`).
	pub icc:         Option<&'a [u8]>,
	/// The clean aperture (`clap`).
	pub clap:        Option<Clap>,
	/// What rotation (`irot`) then mirroring (`imir`) amount to.
	pub orientation: Orientation,
	/// The EXIF metadata item describing the image.
	pub exif:        Option<Location<'a>>,
}

/// The image the file shows: its primary item, or else the first frame of
/// its image sequence.
pub fn parse(file: &[u8]) -> Result<Image<'_>, Error> {
	let (mut meta, mut moov) = (None, None);
	for atom in atoms(file) {
		match atom {
			Ok(atom) => match &atom.kind {
				b"meta" => {
					meta.get_or_insert(atom.body);
				},
				b"moov" => {
					moov.get_or_insert(atom.body);
				},
				_ => {},
			},
			// Trailing junk or a truncated media box after the metadata:
			// item data outside the file fails on its own.
			Err(error) if meta.is_some() || moov.is_some() => {
				tracing::debug!(%error, "AVIF: ignoring a broken top-level box");
			},
			Err(error) => return Err(error),
		}
	}
	let still = meta.map(|body| Meta::parse(file, body).and_then(|meta| meta.image()));
	match (still, moov) {
		(Some(Ok(image)), _) => Ok(image),
		(Some(Err(error)), Some(moov)) => sequence::image(file, moov).map_err(|sequence| {
			tracing::debug!(%sequence, "AVIF: no usable image sequence either");
			error
		}),
		(None, Some(moov)) => sequence::image(file, moov),
		(Some(Err(error)), None) => Err(error),
		(None, None) => Err(malformed(aiden_i18n::tr!("error.not_an_avif_file_no_meta_or_moov"))),
	}
}

/// Reads a HEIF still image's container metadata without requiring AV1
/// payloads.
#[cfg(target_vendor = "apple")]
pub fn parse_heif(file: &[u8]) -> Result<HeifInfo<'_>, Error> {
	let mut meta = None;
	for atom in atoms(file) {
		match atom {
			Ok(atom) if &atom.kind == b"meta" => {
				meta.get_or_insert(atom.body);
			},
			Ok(_) => {},
			Err(error) if meta.is_some() => {
				tracing::debug!(%error, "HEIF: ignoring a broken top-level box");
			},
			Err(error) => return Err(error),
		}
	}
	let body =
		meta.ok_or_else(|| malformed(aiden_i18n::tr!("error.not_an_avif_file_no_meta_or_moov")))?;
	Meta::parse(file, body)?.heif_info()
}

/// An item's ID and type (`infe`).
#[derive(Clone, Copy, Debug)]
struct Item {
	/// The item ID.
	id:   u32,
	/// The item type (`av01`, `grid`, `Exif`, …; zeros when unstated).
	kind: [u8; 4],
}

/// An item reference (`iref` entry): `from` refers to each of `to`.
#[derive(Clone, Debug)]
struct Reference {
	/// The reference type (`auxl`, `dimg`, `prem`, `thmb`, `cdsc`, …).
	kind: [u8; 4],
	/// The referring item.
	from: u32,
	/// The referenced items, in order.
	to:   Vec<u32>,
}

/// An item property (`ipco` child) this decoder reads.
#[derive(Clone, Copy, Debug)]
enum Property<'a> {
	/// Image spatial extents (`ispe`).
	Size(u32, u32),
	/// AV1 codec configuration (`av1C`).
	Av1(Av1Config),
	/// Bits of the first channel (`pixi`).
	Depth(u8),
	/// Color signaling (`colr` `nclx`).
	Nclx(Cicp),
	/// An ICC profile (`colr` `prof` or `rICC`).
	Icc(&'a [u8]),
	/// The auxiliary image type (`auxC`).
	Auxiliary(&'a [u8]),
	/// Counterclockwise quarter turns (`irot`).
	Rotation(u8),
	/// The mirroring axis (`imir`).
	Mirror(u8),
	/// The clean aperture (`clap`).
	Clap(Clap),
	/// The operating point (`a1op`).
	OperatingPoint(u8),
	/// Any other property.
	Other,
}

impl<'a> Property<'a> {
	/// Reads the property box `atom`.
	fn parse(atom: Atom<'a>) -> Result<Self, Error> {
		let mut bytes = Bytes::new(atom.body);
		Ok(match &atom.kind {
			b"ispe" => {
				let (_, _, mut bytes) = full(atom.body)?;
				Self::Size(bytes.u32()?, bytes.u32()?)
			},
			b"av1C" => Self::Av1(Av1Config::parse(atom.body)?),
			b"pixi" => {
				let (_, _, mut bytes) = full(atom.body)?;
				match bytes.u8()? {
					0 => Self::Other,
					_ => Self::Depth(bytes.u8()?),
				}
			},
			b"colr" => colour(atom.body)?.unwrap_or(Self::Other),
			b"auxC" => {
				let (_, _, mut bytes) = full(atom.body)?;
				Self::Auxiliary(bytes.string())
			},
			b"irot" => Self::Rotation(bytes.u8()? & 3),
			b"imir" => Self::Mirror(bytes.u8()? & 1),
			b"clap" => {
				let [wn, wd, hn, hd, xn, xd, yn, yd] = [(); 8].map(|()| bytes.u32());
				Self::Clap(Clap {
					width:      (wn?, wd?),
					height:     (hn?, hd?),
					horizontal: (xn?.cast_signed(), xd?),
					vertical:   (yn?.cast_signed(), yd?),
				})
			},
			b"a1op" => Self::OperatingPoint(bytes.u8()?),
			_ => Self::Other,
		})
	}
}

/// A `colr` box (shared with sample entries): its `nclx` signaling or ICC
/// profile; `None` for other colour types.
fn colour(body: &[u8]) -> Result<Option<Property<'_>>, Error> {
	let mut bytes = Bytes::new(body);
	Ok(match &bytes.array::<4>()? {
		b"nclx" => Some(Property::Nclx(Cicp {
			primaries:  bytes.u16()?,
			transfer:   bytes.u16()?,
			matrix:     bytes.u16()?,
			full_range: bytes.u8()? & 0x80 != 0,
		})),
		b"prof" | b"rICC" => Some(Property::Icc(bytes.rest())),
		_ => None,
	})
}

/// The `nclx` signaling or the ICC profile of a `colr` box, for sample
/// entries.
pub fn colour_parts(body: &[u8]) -> Result<(Option<Cicp>, Option<&[u8]>), Error> {
	Ok(match colour(body)? {
		Some(Property::Nclx(cicp)) => (Some(cicp), None),
		Some(Property::Icc(profile)) => (None, Some(profile)),
		_ => (None, None),
	})
}

/// Whether an auxiliary type names an alpha plane.
pub fn is_alpha_urn(urn: &[u8]) -> bool {
	ALPHA_URNS.contains(&urn)
}

/// The parsed `meta` box.
#[derive(Debug, Default)]
struct Meta<'a> {
	/// The primary item (`pitm`).
	primary:      Option<u32>,
	/// Items by ID (sorted).
	items:        Vec<Item>,
	/// Item locations by ID (sorted).
	locations:    Vec<(u32, Location<'a>)>,
	/// Item references in file order.
	references:   Vec<Reference>,
	/// Properties in `ipco` order (1-based in associations).
	properties:   Vec<Property<'a>>,
	/// Each item's property indices in association order, by ID (sorted).
	associations: Vec<(u32, Vec<u16>)>,
}

/// An `iloc` entry before its data source (`idat` may follow it) is known.
struct RawLocation {
	/// The item ID.
	id:      u32,
	/// 0: file offsets, 1: `idat` offsets, 2: item offsets.
	method:  u16,
	/// `(offset, length)` with the base offset added.
	extents: Vec<(u64, u64)>,
}

impl<'a> Meta<'a> {
	/// Reads the `meta` box `body` of `file`.
	fn parse(file: &'a [u8], body: &'a [u8]) -> Result<Self, Error> {
		let (_, _, bytes) = full(body)?;
		let mut meta = Self::default();
		let (mut picture, mut raw, mut idat) = (false, Vec::new(), None);
		for atom in atoms(bytes.rest()) {
			let atom = atom?;
			match &atom.kind {
				b"hdlr" => picture = handler(atom.body)? == *b"pict",
				b"pitm" => {
					let (version, _, mut bytes) = full(atom.body)?;
					meta.primary = Some(bytes.id(version != 0)?);
				},
				b"iloc" => raw = locations(atom.body)?,
				b"iinf" => meta.items = items(atom.body)?,
				b"iref" => meta.references = references(atom.body)?,
				b"iprp" => meta.read_iprp(atom.body)?,
				b"idat" => idat = Some(atom.body),
				_ => {},
			}
		}
		if !picture {
			return Err(malformed(aiden_i18n::tr!("error.the_avif_metadata_is_not_a_picture_s")));
		}
		for RawLocation { id, method, extents } in raw {
			let source = match method {
				0 => file,
				1 => idat.ok_or_else(|| {
					malformed(aiden_i18n::tr!("error.an_avif_item_lies_in_a_missing_idat"))
				})?,
				_ => {
					tracing::debug!(id, method, "AVIF: unsupported item construction method");
					continue;
				},
			};
			meta.locations.push((id, Location { source, extents }));
		}
		meta.items.sort_by_key(|item| item.id);
		meta.locations.sort_by_key(|&(id, _)| id);
		meta.associations.sort_by_key(|&(id, _)| id);
		if meta.items.array_windows().any(|[a, b]| a.id == b.id) {
			return Err(malformed(aiden_i18n::tr!("error.duplicate_avif_item_ids")));
		}
		Ok(meta)
	}

	/// Reads `iprp`: the property container and its associations.
	fn read_iprp(&mut self, body: &'a [u8]) -> Result<(), Error> {
		for atom in atoms(body) {
			let atom = atom?;
			match &atom.kind {
				b"ipco" => {
					for property in atoms(atom.body) {
						self.properties.push(Property::parse(property?)?);
					}
				},
				b"ipma" => associations(atom.body, &mut self.associations)?,
				_ => {},
			}
		}
		Ok(())
	}

	/// The type of item `id`.
	fn kind(&self, id: u32) -> Option<[u8; 4]> {
		let at = self.items.binary_search_by_key(&id, |item| item.id).ok()?;
		self.items.get(at).map(|item| item.kind)
	}

	/// Where item `id`'s data lies.
	fn location(&self, id: u32) -> Result<Location<'a>, Error> {
		self
			.locations
			.binary_search_by_key(&id, |&(id, _)| id)
			.ok()
			.and_then(|at| self.locations.get(at))
			.map(|(_, location)| location.clone())
			.ok_or_else(|| {
				malformed(aiden_i18n::tr!(
					"error.avif_item_has_no_data_location",
					id = id.to_string()
				))
			})
	}

	/// The first of item `id`'s properties `pick` accepts.
	fn property<T>(&self, id: u32, pick: impl Fn(&Property<'a>) -> Option<T>) -> Option<T> {
		let at = self
			.associations
			.binary_search_by_key(&id, |&(id, _)| id)
			.ok()?;
		let (_, indices) = self.associations.get(at)?;
		indices
			.iter()
			.filter_map(|&index| self.properties.get(usize::from(index).checked_sub(1)?))
			.find_map(pick)
	}

	/// The first property `pick` accepts of `primary`, else of `first` (a
	/// grid's first tile, which carries the AV1 properties).
	fn either<T>(
		&self,
		primary: u32,
		first: u32,
		pick: impl Fn(&Property<'a>) -> Option<T> + Copy,
	) -> Option<T> {
		self
			.property(primary, pick)
			.or_else(|| self.property(first, pick))
	}

	/// The items `from` refers to by `kind` references, in order.
	fn referenced(&self, kind: [u8; 4], from: u32) -> impl Iterator<Item = u32> + '_ {
		self
			.references
			.iter()
			.filter(move |r| r.kind == kind && r.from == from)
			.flat_map(|r| r.to.iter().copied())
	}

	/// The items that refer to `to` by `kind` references.
	fn referring(&self, kind: [u8; 4], to: u32) -> impl Iterator<Item = u32> + '_ {
		self
			.references
			.iter()
			.filter(move |r| r.kind == kind && r.to.contains(&to))
			.map(|r| r.from)
	}

	/// The primary image.
	fn image(&self) -> Result<Image<'a>, Error> {
		let primary = self
			.primary
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_avif_file_has_no_primary_item")))?;
		let (color, first) = self.coded(primary)?;
		let (width, height) = match &color {
			Coded::Grid(grid) => (grid.width, grid.height),
			Coded::Single(_) => self
				.property(primary, |p| match *p {
					Property::Size(width, height) => Some((width, height)),
					_ => None,
				})
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_avif_image_has_no_size_ispe")))?,
		};
		let alpha = self.referring(*b"auxl", primary).find(|&id| {
			matches!(self.kind(id).as_ref(), Some(b"av01" | b"grid"))
				&& self
					.property(id, |p| match *p {
						Property::Auxiliary(urn) => Some(is_alpha_urn(urn)),
						_ => None,
					})
					.unwrap_or(false)
		});
		let premultiplied = alpha.is_some_and(|alpha| {
			self.referenced(*b"prem", primary).any(|id| id == alpha)
				|| self.referenced(*b"prem", alpha).any(|id| id == primary)
		});
		let alpha = alpha
			.map(|id| self.coded(id).map(|(coded, _)| coded))
			.transpose()?;
		let config = self.either(primary, first, |p| match *p {
			Property::Av1(config) => Some(config),
			_ => None,
		});
		let depth = self
			.either(primary, first, pixi)
			.or_else(|| config.map(|config| config.depth));
		let rotation = self.property(primary, |p| match *p {
			Property::Rotation(turns) => Some(turns),
			_ => None,
		});
		let mirror = self.property(primary, |p| match *p {
			Property::Mirror(axis) => Some(axis),
			_ => None,
		});
		let exif = self
			.referring(*b"cdsc", primary)
			.find(|&id| self.kind(id) == Some(*b"Exif"))
			.and_then(|id| self.location(id).ok());
		Ok(Image {
			color,
			alpha,
			premultiplied,
			width,
			height,
			depth,
			monochrome: config.is_some_and(|config| config.monochrome),
			nclx: self.either(primary, first, nclx),
			icc: self.either(primary, first, icc),
			clap: self.property(primary, |p| match *p {
				Property::Clap(clap) => Some(clap),
				_ => None,
			}),
			orientation: orientation(rotation.unwrap_or(0), mirror),
			operating_point: self
				.property(primary, |p| match *p {
					Property::OperatingPoint(point) => Some(point),
					_ => None,
				})
				.unwrap_or(0),
			exif,
		})
	}

	/// Container metadata of the primary HEIF image, regardless of codec.
	#[cfg(target_vendor = "apple")]
	fn heif_info(&self) -> Result<HeifInfo<'a>, Error> {
		let primary = self
			.primary
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_avif_file_has_no_primary_item")))?;
		let (width, height, first) = if self.kind(primary).as_ref() == Some(b"grid") {
			let first = self.referenced(*b"dimg", primary).next().unwrap_or(primary);
			let grid_size = self.location(primary).ok().and_then(|loc| {
				let data = loc.bytes().ok()?;
				let mut bytes = Bytes::new(&data);
				if bytes.u8().ok()? != 0 {
					return None;
				}
				let wide = bytes.u8().ok()? & 1 != 0;
				let _ = (bytes.u8().ok()?, bytes.u8().ok()?);
				let width = if wide {
					bytes.u32().ok()?
				} else {
					u32::from(bytes.u16().ok()?)
				};
				let height = if wide {
					bytes.u32().ok()?
				} else {
					u32::from(bytes.u16().ok()?)
				};
				Some((width, height))
			});
			let (width, height) = match grid_size {
				Some((w, h)) if w > 0 && h > 0 => (w, h),
				_ => self
					.property(primary, |p| match *p {
						Property::Size(width, height) => Some((width, height)),
						_ => None,
					})
					.ok_or_else(|| {
						malformed(aiden_i18n::tr!("error.the_avif_image_has_no_size_ispe"))
					})?,
			};
			(width, height, first)
		} else {
			let (width, height) = self
				.property(primary, |p| match *p {
					Property::Size(width, height) => Some((width, height)),
					_ => None,
				})
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.the_avif_image_has_no_size_ispe")))?;
			(width, height, primary)
		};
		let has_alpha = self.referring(*b"auxl", primary).any(|id| {
			self
				.property(id, |p| match *p {
					Property::Auxiliary(urn) => Some(is_alpha_urn(urn)),
					_ => None,
				})
				.unwrap_or(false)
		});
		let rotation = self.property(primary, |p| match *p {
			Property::Rotation(turns) => Some(turns),
			_ => None,
		});
		let mirror = self.property(primary, |p| match *p {
			Property::Mirror(axis) => Some(axis),
			_ => None,
		});
		let exif = self
			.referring(*b"cdsc", primary)
			.find(|&id| self.kind(id) == Some(*b"Exif"))
			.and_then(|id| self.location(id).ok());
		Ok(HeifInfo {
			width,
			height,
			depth: self.either(primary, first, pixi),
			has_alpha,
			nclx: self.either(primary, first, nclx),
			icc: self.either(primary, first, icc),
			clap: self.property(primary, |p| match *p {
				Property::Clap(clap) => Some(clap),
				_ => None,
			}),
			orientation: orientation(rotation.unwrap_or(0), mirror),
			exif,
		})
	}

	/// Item `id` as a coded image, and the AV1 item carrying its codec
	/// properties (itself, or a grid's first tile).
	fn coded(&self, id: u32) -> Result<(Coded<'a>, u32), Error> {
		match self.kind(id).as_ref() {
			Some(b"av01") => Ok((Coded::Single(self.location(id)?), id)),
			Some(b"grid") => {
				let data = self.location(id)?.bytes()?;
				let mut bytes = Bytes::new(&data);
				if bytes.u8()? != 0 {
					return Err(malformed(aiden_i18n::tr!("error.unsupported_avif_grid_version")));
				}
				let wide = bytes.u8()? & 1 != 0;
				let rows = u32::from(bytes.u8()?) + 1;
				let columns = u32::from(bytes.u8()?) + 1;
				let width = if wide {
					bytes.u32()?
				} else {
					u32::from(bytes.u16()?)
				};
				let height = if wide {
					bytes.u32()?
				} else {
					u32::from(bytes.u16()?)
				};
				let ids: Vec<u32> = self.referenced(*b"dimg", id).collect();
				if ids.len() != (rows * columns) as usize {
					return Err(malformed(aiden_i18n::tr!(
						"error.the_avif_grid_s_tiles_do_not_match"
					)));
				}
				let mut tiles = Vec::with_capacity(ids.len());
				for &tile in &ids {
					if self.kind(tile) != Some(*b"av01") {
						return Err(malformed(aiden_i18n::tr!(
							"error.an_avif_grid_tile_is_not_an_av1"
						)));
					}
					tiles.push(self.location(tile)?);
				}
				let first = ids.first().copied().unwrap_or(id);
				Ok((Coded::Grid(Grid { rows, columns, width, height, tiles }), first))
			},
			Some(kind) => Err(malformed(aiden_i18n::tr!(
				"error.the_avif_image_item_is_of_unsupported_type",
				detail = String::from_utf8_lossy(kind).to_string()
			))),
			None => Err(malformed(aiden_i18n::tr!(
				"error.avif_item_is_not_declared",
				id = id.to_string()
			))),
		}
	}
}

/// A `pixi` depth.
const fn pixi(property: &Property<'_>) -> Option<u8> {
	match *property {
		Property::Depth(depth) => Some(depth),
		_ => None,
	}
}

/// An `nclx` signaling.
const fn nclx(property: &Property<'_>) -> Option<Cicp> {
	match *property {
		Property::Nclx(cicp) => Some(cicp),
		_ => None,
	}
}

/// An ICC profile.
const fn icc<'a>(property: &Property<'a>) -> Option<&'a [u8]> {
	match *property {
		Property::Icc(profile) => Some(profile),
		_ => None,
	}
}

/// The orientation of `turns` counterclockwise quarter turns followed by a
/// mirroring about `axis` (0: top and bottom exchanged, 1: left and right,
/// per ISO/IEC 23008-12:2022 and libavif).
pub const fn orientation(turns: u8, axis: Option<u8>) -> Orientation {
	match (turns & 3, axis) {
		(0, None) => Orientation::Normal,
		(1, None) => Orientation::Rotate270,
		(2, None) => Orientation::Rotate180,
		(_, None) => Orientation::Rotate90,
		(0, Some(0)) | (2, Some(1)) => Orientation::FlipVertical,
		(0 | 2, Some(_)) => Orientation::FlipHorizontal,
		(1, Some(0)) | (3, Some(1)) => Orientation::Transpose,
		(_, Some(_)) => Orientation::Transverse,
	}
}

/// Reads `iloc`: versions 0 to 2, every field size, construction methods.
fn locations(body: &[u8]) -> Result<Vec<RawLocation>, Error> {
	let (version, _, mut bytes) = full(body)?;
	if version > 2 {
		return Err(malformed(aiden_i18n::tr!("error.unsupported_avif_iloc_version")));
	}
	let sizes = bytes.u8()?;
	let (offset_size, length_size) = (sizes >> 4, sizes & 15);
	let sizes = bytes.u8()?;
	let base_size = sizes >> 4;
	let index_size = if version == 0 { 0 } else { sizes & 15 };
	let count = if version < 2 {
		u32::from(bytes.u16()?)
	} else {
		bytes.u32()?
	};
	// Field sizes of 0 make extents free to state: cap them by the box size.
	let mut budget = body.len();
	let mut out = Vec::new();
	for _ in 0..count {
		let id = bytes.id(version == 2)?;
		let method = if version == 0 { 0 } else { bytes.u16()? & 15 };
		let reference = bytes.u16()?;
		let base = bytes.sized(base_size)?;
		let extent_count = bytes.u16()?;
		let mut extents = Vec::new();
		for _ in 0..extent_count {
			budget = budget
				.checked_sub(1)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.too_many_avif_iloc_extents")))?;
			bytes.sized(index_size)?;
			let offset = bytes.sized(offset_size)?;
			let length = bytes.sized(length_size)?;
			let offset = base.checked_add(offset).ok_or_else(|| {
				malformed(aiden_i18n::tr!("error.avif_item_data_lies_outside_the_file"))
			})?;
			extents.push((offset, length));
		}
		if reference == 0 {
			out.push(RawLocation { id, method, extents });
		} else {
			tracing::debug!(id, "AVIF: ignoring an item stored in another file");
		}
	}
	Ok(out)
}

/// Reads `iinf`: every `infe` entry's ID and type.
fn items(body: &[u8]) -> Result<Vec<Item>, Error> {
	let (version, _, mut bytes) = full(body)?;
	bytes.id(version != 0)?;
	let mut items = Vec::new();
	for atom in atoms(bytes.rest()) {
		let atom = atom?;
		if atom.kind != *b"infe" {
			continue;
		}
		let (version, _, mut bytes) = full(atom.body)?;
		let item = match version {
			0 | 1 => Item { id: u32::from(bytes.u16()?), kind: [0; 4] },
			_ => {
				let id = bytes.id(version >= 3)?;
				let protection = bytes.u16()?;
				let kind = bytes.array()?;
				// Protected (encrypted) items cannot be decoded.
				Item { id, kind: if protection == 0 { kind } else { [0; 4] } }
			},
		};
		items.push(item);
	}
	Ok(items)
}

/// Reads `iref`: version 0 (16-bit IDs) or 1 (32-bit).
fn references(body: &[u8]) -> Result<Vec<Reference>, Error> {
	let (version, _, bytes) = full(body)?;
	let wide = version != 0;
	let mut references = Vec::new();
	for atom in atoms(bytes.rest()) {
		let atom = atom?;
		let mut bytes = Bytes::new(atom.body);
		let from = bytes.id(wide)?;
		let count = bytes.u16()?;
		let mut to = Vec::new();
		for _ in 0..count {
			to.push(bytes.id(wide)?);
		}
		references.push(Reference { kind: atom.kind, from, to });
	}
	Ok(references)
}

/// Reads `ipma` into `out`: versions 0 and 1, 7- or 15-bit indices.
fn associations(body: &[u8], out: &mut Vec<(u32, Vec<u16>)>) -> Result<(), Error> {
	let (version, flags, mut bytes) = full(body)?;
	let count = bytes.u32()?;
	for _ in 0..count {
		let id = bytes.id(version != 0)?;
		let n = bytes.u8()?;
		let mut indices = Vec::with_capacity(usize::from(n));
		for _ in 0..n {
			let index = if flags & 1 == 0 {
				u16::from(bytes.u8()? & 0x7f)
			} else {
				bytes.u16()? & 0x7fff
			};
			indices.push(index);
		}
		out.push((id, indices));
	}
	Ok(())
}
