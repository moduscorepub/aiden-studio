//! AVIF tests: container parsing on box trees built here, and real files
//! (encoded by libavif's `avifenc`, with `avifdec`'s PNG output as the
//! expected pixels) decoded end to end.
#![expect(clippy::trivially_copy_pass_by_ref, reason = "box kinds are byte-string literals")]

use super::container::{self, Clap, Coded, Image};
use crate::{ColorType, Error, Format, Limits, Orientation, PixelRect, decode, info};

/// libavif lossless (identity matrix, no `colr`: the sequence header
/// signals it).
const LOSSLESS: &[u8] = include_bytes!("lossless.avif");
/// libavif lossless in `YCgCo-Re` (10-bit samples of 8-bit RGB).
const YCGCO_RE: &[u8] = include_bytes!("ycgco_re.avif");
/// BT.601, limited range, 4:4:4.
const BT601_LIMITED_444: &[u8] = include_bytes!("bt601_limited_444.avif");
/// BT.709, full range, 4:2:0.
const BT709_FULL_420: &[u8] = include_bytes!("bt709_full_420.avif");
/// 4:2:0 with an alpha plane.
const ALPHA_420: &[u8] = include_bytes!("alpha_420.avif");
/// 10-bit 4:4:4.
const TEN_BIT_444: &[u8] = include_bytes!("ten_bit_444.avif");
/// 12-bit 4:2:2.
const TWELVE_BIT_422: &[u8] = include_bytes!("twelve_bit_422.avif");
/// Monochrome (4:0:0).
const MONO: &[u8] = include_bytes!("mono.avif");
/// Premultiplied alpha (`prem`).
const PREMULTIPLIED: &[u8] = include_bytes!("premultiplied.avif");
/// `irot` 1 and `imir` 0.
const ROTATED: &[u8] = include_bytes!("rotated.avif");
/// A 6 × 4 clean aperture of an 8 × 8 image.
const CLAP: &[u8] = include_bytes!("clap.avif");
/// A 2 × 2 grid of 64 × 64 tiles cropped to 128 × 96, with an alpha grid.
const GRID: &[u8] = include_bytes!("grid.avif");
/// A two-frame sequence (`avis`) of solid (200, 30, 30) then (30, 200, 30).
const SEQUENCE: &[u8] = include_bytes!("sequence.avif");

/// A box of `kind` around `body`.
fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
	let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
	out.extend_from_slice(kind);
	out.extend_from_slice(body);
	out
}

/// A full box of `kind`, `version` and `flags` around `body`.
fn full_atom(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
	let mut out = ((u32::from(version) << 24) | flags).to_be_bytes().to_vec();
	out.extend_from_slice(body);
	atom(kind, &out)
}

/// An item ID of 16 or 32 bits.
fn id(id: u32, wide: bool) -> Vec<u8> {
	if wide {
		id.to_be_bytes().to_vec()
	} else {
		(id as u16).to_be_bytes().to_vec()
	}
}

/// An `infe` (version 2, or 3 for wide IDs) of item `id` and `kind`.
fn infe(item: u32, kind: &[u8; 4]) -> Vec<u8> {
	let wide = item > 0xffff;
	let body = [id(item, wide), vec![0, 0], kind.to_vec(), vec![0]].concat();
	full_atom(b"infe", if wide { 3 } else { 2 }, 0, &body)
}

/// An `iinf` of `entries`.
fn iinf(entries: &[Vec<u8>]) -> Vec<u8> {
	let body = [(entries.len() as u16).to_be_bytes().to_vec(), entries.concat()].concat();
	full_atom(b"iinf", 0, 0, &body)
}

/// A `pitm` naming `item`.
fn pitm(item: u32) -> Vec<u8> {
	let wide = item > 0xffff;
	full_atom(b"pitm", u8::from(wide), 0, &id(item, wide))
}

/// `value` in an `iloc` field of `size` bytes.
fn sized(size: u8, value: u64) -> Vec<u8> {
	match size {
		0 => Vec::new(),
		4 => (value as u32).to_be_bytes().to_vec(),
		8 => value.to_be_bytes().to_vec(),
		_ => panic!("bad size"),
	}
}

/// One `iloc` entry: item, construction method, base offset and
/// `(offset, length)` extents.
type Loc<'a> = (u32, u16, u64, &'a [(u64, u64)]);

/// An `iloc` of `version` with field sizes `[offset, length, base, index]`.
fn iloc(version: u8, sizes: [u8; 4], entries: &[Loc<'_>]) -> Vec<u8> {
	let [offset, length, base, index] = sizes;
	let index = if version > 0 { index } else { 0 };
	let mut body = vec![(offset << 4) | length, (base << 4) | index];
	body.extend(id(entries.len() as u32, version == 2));
	for &(item, method, base_offset, extents) in entries {
		body.extend(id(item, version == 2));
		if version > 0 {
			body.extend(method.to_be_bytes());
		}
		body.extend([0, 0]);
		body.extend(sized(base, base_offset));
		body.extend((extents.len() as u16).to_be_bytes());
		for &(at, len) in extents {
			if version > 0 {
				body.extend(sized(index, 1));
			}
			body.extend(sized(offset, at));
			body.extend(sized(length, len));
		}
	}
	full_atom(b"iloc", version, 0, &body)
}

/// An `ispe` of `width × height`.
fn ispe(width: u32, height: u32) -> Vec<u8> {
	full_atom(b"ispe", 0, 0, &[width.to_be_bytes(), height.to_be_bytes()].concat())
}

/// An `iprp` of `properties`, associated by an `ipma` of `version` and
/// `flags` (bit 0: 15-bit indices): each item with its 1-based indices.
fn iprp(properties: &[Vec<u8>], version: u8, flags: u32, map: &[(u32, &[u16])]) -> Vec<u8> {
	let mut body = (map.len() as u32).to_be_bytes().to_vec();
	for &(item, indices) in map {
		body.extend(id(item, version != 0));
		body.push(indices.len() as u8);
		for &index in indices {
			if flags & 1 == 0 {
				body.push(index as u8);
			} else {
				body.extend(index.to_be_bytes());
			}
		}
	}
	let ipco = atom(b"ipco", &properties.concat());
	atom(b"iprp", &[ipco, full_atom(b"ipma", version, flags, &body)].concat())
}

/// An `iref` (version 0) of `(kind, from, to)` references.
fn iref(references: &[(&[u8; 4], u32, &[u32])]) -> Vec<u8> {
	let mut body = Vec::new();
	for &(kind, from, to) in references {
		let mut entry = id(from, false);
		entry.extend((to.len() as u16).to_be_bytes());
		for &to in to {
			entry.extend(id(to, false));
		}
		body.extend(atom(kind, &entry));
	}
	full_atom(b"iref", 0, 0, &body)
}

/// An `auxC` of `urn`.
fn aux_c(urn: &[u8]) -> Vec<u8> {
	full_atom(b"auxC", 0, 0, &[urn, &[0]].concat())
}

/// A file: `ftyp`, a `meta` of a picture handler and the boxes `meta`
/// builds given where `mdat`'s body starts in the file, then `mdat`.
fn file(meta: impl Fn(u64) -> Vec<Vec<u8>>, mdat: &[u8]) -> Vec<u8> {
	let ftyp = atom(b"ftyp", b"avif\0\0\0\0avifmif1miaf");
	let hdlr = full_atom(b"hdlr", 0, 0, b"\0\0\0\0pict\0\0\0\0\0\0\0\0\0\0\0\0\0");
	let build = |data: u64| {
		let children = [vec![hdlr.clone()], meta(data)].concat().concat();
		full_atom(b"meta", 0, 0, &children)
	};
	let data = (ftyp.len() + build(0).len() + 8) as u64;
	[ftyp, build(data), atom(b"mdat", mdat)].concat()
}

/// The bytes of a single coded image.
fn bytes(coded: &Coded<'_>) -> Vec<u8> {
	match coded {
		Coded::Single(location) => location.bytes().unwrap().into_owned(),
		Coded::Grid(_) => panic!("a grid"),
	}
}

/// A file of one 4 × 4 `av01` item 1 located by `iloc`, with `extra` boxes.
fn single(iloc: impl Fn(u64) -> Vec<u8>, extra: Vec<Vec<u8>>, mdat: &[u8]) -> Vec<u8> {
	file(
		|data| {
			let mut boxes = vec![
				pitm(1),
				iloc(data),
				iinf(&[infe(1, b"av01")]),
				iprp(&[ispe(4, 4)], 0, 0, &[(1, &[1])]),
			];
			boxes.extend(extra.iter().cloned());
			boxes
		},
		mdat,
	)
}

/// The primary image of `file`.
fn parse(file: &[u8]) -> Image<'_> {
	container::parse(file).unwrap()
}

#[test]
fn sniff_requires_an_avif_brand() {
	for sample in [LOSSLESS, GRID, SEQUENCE] {
		assert_eq!(Format::sniff(sample), Some(Format::Avif));
	}
	// Major brand or any compatible brand; the minor version is no brand.
	assert_eq!(Format::sniff(&atom(b"ftyp", b"mif1\0\0\0\0miafavis")), Some(Format::Avif));
	assert_ne!(Format::sniff(&atom(b"ftyp", b"mif1avifmiaf")), Some(Format::Avif));
	assert_ne!(Format::sniff(&atom(b"ftyp", b"heic\0\0\0\0mif1heic")), Some(Format::Avif));
	assert_ne!(Format::sniff(b"\0\0\0\x18ftypav"), Some(Format::Avif));
	assert_ne!(Format::sniff(&atom(b"free", b"avif\0\0\0\0avif")), Some(Format::Avif));
}

#[test]
fn iloc_versions_and_construction_methods() {
	let mdat = [10, 11, 12, 13, 14, 15];
	// Version 0: 4-byte offsets and lengths into the file.
	let v0 = single(|data| iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 3)])]), vec![], &mdat);
	assert_eq!(bytes(&parse(&v0).color), [10, 11, 12]);
	// Version 1: the `idat` box, a base offset, two extents (the last to
	// the end), 8-byte bases and 4-byte indices.
	let idat = atom(b"idat", &[9, 8, 7, 6, 5]);
	let v1 = single(|_| iloc(1, [4, 4, 8, 4], &[(1, 1, 1, &[(0, 2), (3, 0)])]), vec![idat], &mdat);
	assert_eq!(bytes(&parse(&v1).color), [8, 7, 5]);
	// Version 2: 32-bit item IDs, 8-byte offsets, no lengths (to the end).
	let wide = 70_000;
	let v2 = file(
		|data| {
			vec![
				pitm(wide),
				iloc(2, [8, 0, 4, 0], &[(wide, 0, data, &[(2, 0)])]),
				iinf(&[infe(wide, b"av01")]),
				iprp(&[ispe(4, 4)], 1, 0, &[(wide, &[1])]),
			]
		},
		&mdat,
	);
	assert_eq!(bytes(&parse(&v2).color), [12, 13, 14, 15]);
	// Data outside the file, an unknown method, odd field sizes and
	// version 3 fail.
	let outside = single(|data| iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 99)])]), vec![], &mdat);
	assert!(parse(&outside).color_bytes().is_err());
	let method = single(|data| iloc(1, [4, 4, 0, 0], &[(1, 2, 0, &[(data, 1)])]), vec![], &mdat);
	assert!(container::parse(&method).is_err());
	let mut odd = single(|data| iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 1)])]), vec![], &mdat);
	let at = odd.array_windows().position(|w| w == b"iloc").unwrap() + 8;
	odd[at] = 0x34;
	assert!(container::parse(&odd).is_err());
	odd[at - 4] = 3;
	assert!(container::parse(&odd).is_err());
	// Overlapping extents may not amplify the file.
	let many = [(0, 0); 8];
	let amplified = single(|_| iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &many[..])]), vec![], &mdat);
	assert!(parse(&amplified).color_bytes().is_err());
}

impl Image<'_> {
	/// The color image's data, as a result.
	fn color_bytes(&self) -> Result<Vec<u8>, Error> {
		match &self.color {
			Coded::Single(location) => location.bytes().map(|bytes| bytes.into_owned()),
			Coded::Grid(_) => Err(Error::TooLarge),
		}
	}
}

#[test]
fn ipma_indices_of_both_widths() {
	let unknown = atom(b"xxxx", &[]);
	let properties =
		[unknown.clone(), unknown.clone(), unknown, ispe(7, 9), full_atom(b"irot", 0, 0, &[])];
	for flags in [0, 1] {
		let file = file(
			|data| {
				vec![
					pitm(1),
					iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 1)])]),
					iinf(&[infe(1, b"av01")]),
					// The essential bit is not part of the index; 0 is none.
					iprp(&properties, 0, flags, &[(1, &[0, 1, if flags == 0 { 0x84 } else { 0x8004 }])]),
				]
			},
			&[0],
		);
		let image = parse(&file);
		assert_eq!((image.width, image.height), (7, 9), "flags {flags}");
	}
}

#[test]
fn grid_items_list_their_tiles_in_reference_order() {
	let grid = |flags: u8, tiles: &'static [u32]| {
		let mut data = vec![0, flags, 1, 0];
		if flags & 1 == 0 {
			data.extend([0, 10, 0, 20]);
		} else {
			data.extend([0, 0, 0, 10, 0, 0, 0, 20]);
		}
		file(
			move |mdat| {
				vec![
					pitm(1),
					atom(b"idat", &data),
					iloc(1, [4, 4, 0, 0], &[
						(1, 1, 0, &[(0, 0)]),
						(2, 0, 0, &[(mdat, 2)]),
						(3, 0, 0, &[(mdat + 2, 2)]),
					]),
					iinf(&[infe(1, b"grid"), infe(2, b"av01"), infe(3, b"av01")]),
					iref(&[(b"dimg", 1, tiles)]),
					iprp(&[ispe(10, 20), ispe(10, 10)], 0, 0, &[(1, &[1]), (2, &[2]), (3, &[2])]),
				]
			},
			&[1, 1, 2, 2],
		)
	};
	for flags in [0, 1] {
		let file = grid(flags, &[3, 2]);
		let image = parse(&file);
		let Coded::Grid(layout) = &image.color else {
			panic!("not a grid")
		};
		assert_eq!((layout.rows, layout.columns, layout.width, layout.height), (2, 1, 10, 20));
		let tiles: Vec<Vec<u8>> = layout
			.tiles
			.iter()
			.map(|t| t.bytes().unwrap().into_owned())
			.collect();
		assert_eq!(tiles, [vec![2, 2], vec![1, 1]]);
		assert_eq!((image.width, image.height), (10, 20));
	}
	// The tiles must fill the rows and columns.
	assert!(container::parse(&grid(0, &[2])).is_err());
	assert!(container::parse(&grid(0, &[2, 3, 2])).is_err());
}

#[test]
fn alpha_auxiliary_images_and_premultiplication() {
	let with = |urn: &[u8], prem: bool| {
		let urn = urn.to_vec();
		file(
			move |data| {
				let mut references = vec![(b"auxl", 2, &[1u32][..])];
				if prem {
					references.push((b"prem", 1, &[2][..]));
				}
				vec![
					pitm(1),
					iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 1)]), (2, 0, 0, &[(data + 1, 1)])]),
					iinf(&[infe(1, b"av01"), infe(2, b"av01")]),
					iref(&references),
					iprp(&[ispe(4, 4), aux_c(&urn)], 0, 0, &[(1, &[1]), (2, &[1, 2])]),
				]
			},
			&[1, 2],
		)
	};
	let file = with(b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha", false);
	let image = parse(&file);
	assert_eq!(image.alpha.as_ref().map(bytes), Some(vec![2]));
	assert!(!image.premultiplied);
	let file = with(b"urn:mpeg:hevc:2015:auxid:1", true);
	let image = parse(&file);
	assert!(image.alpha.is_some() && image.premultiplied);
	// Depth maps and other auxiliary images are not alpha.
	let file = with(b"urn:mpeg:hevc:2015:auxid:2", true);
	assert!(parse(&file).alpha.is_none());
}

#[test]
fn rotation_and_mirroring_become_an_orientation() {
	// Rotate `(x, y)` of a `w × h` image `turns` quarter turns
	// counterclockwise, then mirror (0: top and bottom, 1: left and right).
	let transform = |turns: u8, axis: Option<u8>, (x, y): (u32, u32), (w, h): (u32, u32)| {
		let (mut x, mut y, mut w, mut h) = (x, y, w, h);
		for _ in 0..turns {
			(x, y, w, h) = (y, w - 1 - x, h, w);
		}
		match axis {
			Some(0) => (x, h - 1 - y),
			Some(_) => (w - 1 - x, y),
			None => (x, y),
		}
	};
	for turns in 0..4 {
		for axis in [None, Some(0), Some(1)] {
			let orientation = container::orientation(turns, axis);
			for (x, y) in [(0, 0), (2, 0), (1, 1), (0, 1)] {
				assert_eq!(
					orientation.map(x, y, 3, 2),
					transform(turns, axis, (x, y), (3, 2)),
					"irot {turns} imir {axis:?} = {orientation:?}"
				);
			}
		}
	}
	// The boxes on the primary item.
	let file = single(|data| iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 1)])]), vec![], &[0]);
	assert_eq!(parse(&file).orientation, Orientation::Normal);
	let file = file_with(&[atom(b"irot", &[3]), atom(b"imir", &[1])]);
	assert_eq!(parse(&file).orientation, Orientation::Transpose);
}

/// A file of one 4 × 4 `av01` item with the extra properties `properties`.
fn file_with(properties: &[Vec<u8>]) -> Vec<u8> {
	let properties = [vec![ispe(4, 4)], properties.to_vec()].concat();
	let indices: Vec<u16> = (1..=properties.len() as u16).collect();
	file(
		|data| {
			vec![
				pitm(1),
				iloc(0, [4, 4, 0, 0], &[(1, 0, 0, &[(data, 1)])]),
				iinf(&[infe(1, b"av01")]),
				iprp(&properties, 0, 0, &[(1, indices.as_slice())]),
			]
		},
		&[0],
	)
}

#[test]
fn clean_apertures_crop_whole_pixels_only() {
	let clap = |w: u32, h: u32, x: (i32, u32), y: (i32, u32)| Clap {
		width:      (w, 1),
		height:     (h, 1),
		horizontal: x,
		vertical:   y,
	};
	// libavif's example: 6 × 4 centered one row low.
	assert_eq!(clap(6, 4, (0, 1), (1, 1)).rect(8, 8), Some(PixelRect::new(1, 3, 6, 4)));
	assert_eq!(clap(6, 4, (-1, 1), (-2, 1)).rect(8, 8), Some(PixelRect::new(0, 0, 6, 4)));
	// Half-pixel offsets that land on whole pixels.
	assert_eq!(clap(7, 8, (1, 2), (0, 1)).rect(8, 8), Some(PixelRect::new(1, 0, 7, 8)));
	// Fractional crops, crops outside the image and zero denominators are
	// ignored.
	assert_eq!(clap(7, 8, (0, 1), (0, 1)).rect(8, 8), None);
	assert_eq!(clap(6, 4, (2, 1), (0, 1)).rect(8, 8), None);
	assert_eq!(clap(9, 4, (0, 1), (0, 1)).rect(8, 8), None);
	assert_eq!(clap(6, 4, (0, 0), (0, 1)).rect(8, 8), None);
	let rational = Clap { width: (13, 2), ..clap(6, 4, (0, 1), (0, 1)) };
	assert_eq!(rational.rect(8, 8), None);
	// From the box, with info reporting the cropped size.
	let file = file_with(&[atom(b"clap", &[6, 1, 4, 1, 0, 1, 1, 1].map(u32::to_be_bytes).concat())]);
	let image = parse(&file);
	assert_eq!(image.clap.and_then(|c| c.rect(4, 4)), None);
	assert_eq!(image.clap.map(|c| c.width), Some((6, 1)));
}

#[test]
fn malformed_containers_fail() {
	let good = file_with(&[]);
	assert!(container::parse(&good).is_ok());
	// Every truncation of the metadata fails without a panic.
	for len in 0..good.len() - 9 {
		assert!(container::parse(&good[..len]).is_err(), "prefix of {len} bytes");
	}
	// No picture handler.
	let mut handler = good.clone();
	let at = handler.array_windows().position(|w| w == b"pict").unwrap();
	handler[at..at + 4].copy_from_slice(b"vide");
	assert!(container::parse(&handler).is_err());
	// No primary item, or one of an unknown type.
	let mut primary = good.clone();
	let at = primary.array_windows().position(|w| w == b"pitm").unwrap();
	primary[at..at + 4].copy_from_slice(b"pitn");
	assert!(container::parse(&primary).is_err());
	let mut kind = good.clone();
	let at = kind.array_windows().position(|w| w == b"av01").unwrap();
	kind[at..at + 4].copy_from_slice(b"hvc1");
	assert!(container::parse(&kind).is_err());
	// No size.
	let mut size = good.clone();
	let at = size.array_windows().position(|w| w == b"ispe").unwrap();
	size[at..at + 4].copy_from_slice(b"ispf");
	assert!(container::parse(&size).is_err());
	// A box overrunning its parent.
	let mut overrun = good;
	let at = overrun.array_windows().position(|w| w == b"iinf").unwrap() - 4;
	overrun[at..at + 4].copy_from_slice(&0x1000u32.to_be_bytes());
	assert!(container::parse(&overrun).is_err());
	// Not a box tree at all.
	assert!(container::parse(b"\0\0\0\x01ftyp").is_err());
	assert!(container::parse(&atom(b"ftyp", b"avif")).is_err());
	assert!(decode(Format::Avif, &atom(b"ftyp", b"avif"), Limits::NONE).is_err());
	assert!(info(&atom(b"ftyp", b"avif\0\0\0\0")).is_err());
}

#[test]
fn exif_items_fill_the_metadata_fields() {
	// A TIFF block with one IFD0 entry: Model "X1".
	let tiff = [b"II*\0".as_slice(), &8u32.to_le_bytes(), &1u16.to_le_bytes()].concat();
	let entry =
		[&0x0110u16.to_le_bytes()[..], &2u16.to_le_bytes(), &3u32.to_le_bytes(), b"X1\0\0"].concat();
	let tiff = [tiff, entry, 0u32.to_le_bytes().to_vec()].concat();
	let exif = [&0u32.to_be_bytes()[..], &tiff].concat();
	let file = file(
		|data| {
			vec![
				pitm(1),
				iloc(0, [4, 4, 0, 0], &[
					(1, 0, 0, &[(data, 1)]),
					(2, 0, 0, &[(data + 1, exif.len() as u64)]),
				]),
				iinf(&[infe(1, b"av01"), infe(2, b"Exif")]),
				iref(&[(b"cdsc", 2, &[1])]),
				iprp(&[ispe(4, 4), atom(b"irot", &[1])], 0, 0, &[(1, &[1, 2])]),
			]
		},
		&[vec![0u8], exif.clone()].concat(),
	);
	let info = info(&file).unwrap();
	assert_eq!(info.exif, [("Camera", "X1".to_owned())]);
	// irot alone orients (and turns the reported size).
	assert_eq!(info.orientation, Orientation::Rotate270);
}

/// A minimal image sequence: an AV1 track of one sample at `color` and an
/// alpha track (`auxl` to it) of one at `alpha`, both 4 × 2.
fn sequence_file(color: &[u8], alpha: &[u8]) -> Vec<u8> {
	let ftyp = atom(b"ftyp", b"avis\0\0\0\0avismsf1");
	let trak = |id: u32, offset: u64, size: u32, auxiliary: bool| {
		let tkhd = [[0u8; 8].as_slice(), &id.to_be_bytes(), &[0; 4]].concat();
		let tkhd = full_atom(b"tkhd", 0, 0, &tkhd);
		let handler = if auxiliary { b"auxv" } else { b"pict" };
		let hdlr = full_atom(b"hdlr", 0, 0, &[&[0u8; 4][..], handler, &[0; 13]].concat());
		let mut entry = vec![0; 24];
		entry.extend(4u16.to_be_bytes());
		entry.extend(2u16.to_be_bytes());
		entry.extend([0; 50]);
		entry.extend(atom(b"av1C", &[0x81, 0, 0x0c, 0]));
		if auxiliary {
			entry.extend(full_atom(b"auxi", 0, 0, b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0"));
		}
		let stsd = [&1u32.to_be_bytes()[..], &atom(b"av01", &entry)].concat();
		let stsd = full_atom(b"stsd", 0, 0, &stsd);
		let sizes = if auxiliary {
			// A compact size table of 16-bit fields.
			let fields = [0u8, 0, 0, 16, 0, 0, 0, 1];
			full_atom(b"stz2", 0, 0, &[&fields[..], &(size as u16).to_be_bytes()].concat())
		} else {
			full_atom(b"stsz", 0, 0, &[0u32, 1, size].map(u32::to_be_bytes).concat())
		};
		let stsc = full_atom(b"stsc", 0, 0, &[1u32, 1, 1, 1].map(u32::to_be_bytes).concat());
		let chunks = if auxiliary {
			full_atom(b"co64", 0, 0, &[&1u32.to_be_bytes()[..], &offset.to_be_bytes()].concat())
		} else {
			full_atom(b"stco", 0, 0, &[1u32, offset as u32].map(u32::to_be_bytes).concat())
		};
		let stbl = atom(b"stbl", &[stsd, sizes, stsc, chunks].concat());
		let mdia = atom(b"mdia", &[hdlr, atom(b"minf", &stbl)].concat());
		let tref = if auxiliary {
			atom(b"tref", &atom(b"auxl", &1u32.to_be_bytes()))
		} else {
			Vec::new()
		};
		atom(b"trak", &[tkhd, tref, mdia].concat())
	};
	let moov = |data: u64| {
		let color_trak = trak(1, data, color.len() as u32, false);
		let alpha_trak = trak(2, data + color.len() as u64, alpha.len() as u32, true);
		atom(b"moov", &[alpha_trak, color_trak].concat())
	};
	let data = (ftyp.len() + moov(0).len() + 8) as u64;
	[ftyp, moov(data), atom(b"mdat", &[color, alpha].concat())].concat()
}

#[test]
fn sequences_show_their_first_sample() {
	let file = sequence_file(&[1, 2, 3], &[4, 5]);
	let image = parse(&file);
	assert_eq!(bytes(&image.color), [1, 2, 3]);
	assert_eq!(image.alpha.as_ref().map(bytes), Some(vec![4, 5]));
	assert_eq!((image.width, image.height, image.depth), (4, 2, Some(8)));
	let info = info(&file).unwrap();
	assert_eq!((info.width, info.height, info.color), (4, 2, ColorType::Rgba));
	// Truncations fail without a panic.
	for len in 0..file.len() {
		let _ = container::parse(&file[..len]);
	}
}

#[test]
fn info_reads_the_headers() {
	let check = |file: &[u8], size: (u32, u32), depth: u8, color: ColorType| {
		let info = info(file).unwrap();
		assert_eq!((info.width, info.height, info.depth, info.color), (size.0, size.1, depth, color));
		assert_eq!(info.format, Format::Avif);
		info
	};
	check(BT601_LIMITED_444, (8, 8), 8, ColorType::YCbCr);
	check(BT709_FULL_420, (8, 8), 8, ColorType::YCbCr);
	check(PREMULTIPLIED, (8, 8), 8, ColorType::Rgba);
	check(ALPHA_420, (8, 8), 8, ColorType::Rgba);
	check(TEN_BIT_444, (8, 8), 10, ColorType::YCbCr);
	check(YCGCO_RE, (8, 8), 10, ColorType::YCbCr);
	check(TWELVE_BIT_422, (8, 8), 12, ColorType::YCbCr);
	check(MONO, (8, 8), 8, ColorType::Gray);
	check(GRID, (128, 96), 8, ColorType::Rgba);
	check(CLAP, (6, 4), 8, ColorType::YCbCr);
	check(SEQUENCE, (8, 8), 8, ColorType::YCbCr);
	assert_eq!(check(ROTATED, (8, 8), 8, ColorType::YCbCr).orientation, Orientation::Transpose);
}

/// Decodes `avif` and compares it with `avifdec`'s output `png`, each
/// channel within ±2.
fn assert_matches(avif: &[u8], png: &[u8]) {
	let got = decode(Format::Avif, avif, Limits::NONE).unwrap();
	let want = decode(Format::Png, png, Limits::NONE).unwrap();
	assert_eq!((got.width, got.height), (want.width, want.height));
	for (i, (got, want)) in got.pixels.iter().zip(&want.pixels).enumerate() {
		let close = got.0.iter().zip(want.0).all(|(&a, b)| a.abs_diff(b) <= 2);
		assert!(close, "pixel {i}: {got:?}, avifdec {want:?}");
	}
}

#[test]
fn samples_decode_like_libavif() {
	assert_matches(LOSSLESS, include_bytes!("lossless.png"));
	assert_matches(YCGCO_RE, include_bytes!("lossless.png"));
	assert_matches(BT601_LIMITED_444, include_bytes!("bt601_limited_444.png"));
	assert_matches(BT709_FULL_420, include_bytes!("bt709_full_420.png"));
	assert_matches(TEN_BIT_444, include_bytes!("ten_bit_444.png"));
	assert_matches(TWELVE_BIT_422, include_bytes!("twelve_bit_422.png"));
	assert_matches(MONO, include_bytes!("mono.png"));
}

#[test]
fn alpha_planes_decode_straight() {
	assert_matches(ALPHA_420, include_bytes!("alpha_420.png"));
	assert_matches(PREMULTIPLIED, include_bytes!("premultiplied.png"));
	let bitmap = decode(Format::Avif, ALPHA_420, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixel(0, 0).0[3], 255);
	assert_eq!(bitmap.pixel(7, 7).0[3], 45);
}

#[test]
fn transformations_crop_then_orient() {
	// avifdec applies clap, irot and imir as decode does.
	assert_matches(ROTATED, include_bytes!("rotated.png"));
	assert_matches(CLAP, include_bytes!("clap.png"));
	let (bitmap, orientation) = super::decode(ROTATED, Limits::NONE).unwrap();
	assert_eq!((bitmap.width, orientation), (8, Orientation::Transpose));
}

#[test]
fn grids_compose_their_tiles() {
	let bitmap = decode(Format::Avif, GRID, Limits::NONE).unwrap();
	assert_eq!((bitmap.width, bitmap.height), (128, 96));
	// avifdec's pixels on both sides of the tile seams and in the cropped
	// bottom row of tiles.
	let expected = [
		((0, 0), [1, 1, 99, 254]),
		((63, 0), [124, 0, 99, 254]),
		((64, 0), [127, 1, 99, 254]),
		((127, 0), [252, 2, 99, 254]),
		((0, 63), [3, 124, 98, 193]),
		((0, 64), [3, 128, 99, 190]),
		((64, 64), [129, 128, 100, 190]),
		((127, 95), [253, 189, 101, 161]),
		((100, 30), [200, 60, 102, 225]),
		((30, 80), [60, 160, 99, 175]),
	];
	for ((x, y), want) in expected {
		let got = bitmap.pixel(x, y).0;
		assert!(got.iter().zip(want).all(|(&a, b)| a.abs_diff(b) <= 2), "({x}, {y}): {got:?}");
	}
}

#[test]
fn sequences_decode_their_first_frame() {
	let red = |file: &[u8]| {
		let bitmap = decode(Format::Avif, file, Limits::NONE).unwrap();
		assert_eq!((bitmap.width, bitmap.height), (8, 8));
		for px in &bitmap.pixels {
			assert!(
				px.0
					.iter()
					.zip([200, 30, 30, 255])
					.all(|(&a, b)| a.abs_diff(b) <= 2),
				"{px:?}"
			);
		}
	};
	// The file's primary item, then (without its `meta`) its track.
	red(SEQUENCE);
	let mut tracks = SEQUENCE.to_vec();
	let at = tracks.array_windows().position(|w| w == b"meta").unwrap();
	tracks[at..at + 4].copy_from_slice(b"free");
	assert!(container::parse(&tracks).is_ok_and(|image| image.exif.is_none()));
	red(&tracks);
}

#[test]
fn limits_apply_before_decoding() {
	let small = Limits { side: 4, pixels: 16 };
	assert_eq!(decode(Format::Avif, ALPHA_420, small), Err(Error::TooLarge));
	let narrow = Limits { side: 100, pixels: u64::MAX };
	assert_eq!(decode(Format::Avif, GRID, narrow), Err(Error::TooLarge));
	assert!(decode(Format::Avif, ALPHA_420, Limits { side: 8, pixels: 64 }).is_ok());
}

#[test]
fn damaged_files_fail_without_panic() {
	// Their last bytes are image data: every shorter prefix fails.
	for sample in [ALPHA_420, GRID] {
		for len in 0..sample.len() {
			let prefix = &sample[..len];
			assert!(decode(Format::Avif, prefix, Limits::NONE).is_err(), "prefix of {len} bytes");
			let _ = info(prefix);
		}
	}
	// The sequence ends with its second frame, which a still decode skips.
	for len in 0..SEQUENCE.len() {
		let _ = decode(Format::Avif, &SEQUENCE[..len], Limits::NONE);
		let _ = info(&SEQUENCE[..len]);
	}
	// Flipped bytes anywhere: any result but a panic.
	let mut damaged = ALPHA_420.to_vec();
	for i in 0..damaged.len() {
		damaged[i] ^= 0xa5;
		let _ = decode(Format::Avif, &damaged, Limits::NONE);
		let _ = info(&damaged);
		damaged[i] ^= 0xa5;
	}
}
