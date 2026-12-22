//! AVIF image sequences (`avis`) without a usable primary item: the first
//! sample of the first AV1 video track (`moov/trak/mdia/minf/stbl`), with
//! the alpha track that refers to it (`auxl`).

use super::{
	container::{
		Av1Config, Bytes, Coded, Image, Location, atoms, colour_parts, full, handler, is_alpha_urn,
	},
	yuv::Cicp,
};
use crate::{Error, Orientation, malformed};

/// The parts of a track this decoder reads.
#[derive(Debug, Default)]
struct Track<'a> {
	/// The track ID (`tkhd`).
	id:         u32,
	/// The media handler (`pict`, `vide`, `auxv`, …).
	handler:    [u8; 4],
	/// Track references (`tref`): type and referenced track IDs.
	references: Vec<([u8; 4], Vec<u32>)>,
	/// The first sample description, when it is AV1.
	entry:      Option<Entry<'a>>,
	/// Where the first sample lies.
	sample:     Option<Location<'a>>,
}

impl Track<'_> {
	/// Whether the track has `kind` references to track `id`.
	fn refers_to(&self, kind: [u8; 4], id: u32) -> bool {
		self
			.references
			.iter()
			.any(|(k, ids)| *k == kind && ids.contains(&id))
	}

	/// Whether the track has any `kind` reference.
	fn refers(&self, kind: [u8; 4]) -> bool {
		self.references.iter().any(|(k, _)| *k == kind)
	}

	/// Whether the track has an AV1 sample to decode.
	const fn usable(&self) -> bool {
		self.entry.is_some() && self.sample.is_some()
	}
}

/// An AV1 sample entry (`av01`).
#[derive(Debug, Default)]
struct Entry<'a> {
	/// Width in px.
	width:     u32,
	/// Height in px.
	height:    u32,
	/// The codec configuration (`av1C`).
	config:    Option<Av1Config>,
	/// Color signaling (`colr` `nclx`).
	nclx:      Option<Cicp>,
	/// The ICC profile (`colr` `prof` or `rICC`).
	icc:       Option<&'a [u8]>,
	/// The auxiliary type of an auxiliary track (`auxi`).
	auxiliary: Option<&'a [u8]>,
}

/// The first frame of the sequence in `moov` (with its alpha track's),
/// samples addressed in `file`.
pub fn image<'a>(file: &'a [u8], moov: &'a [u8]) -> Result<Image<'a>, Error> {
	let mut tracks = Vec::new();
	for atom in atoms(moov) {
		let atom = atom?;
		if atom.kind == *b"trak" {
			match track(file, atom.body) {
				Ok(track) => tracks.push(track),
				Err(error) => tracing::debug!(%error, "AVIF: skipping a broken track"),
			}
		}
	}
	let color = tracks
		.iter()
		.find(|t| t.usable() && matches!(&t.handler, b"pict" | b"vide") && !t.refers(*b"auxl"))
		.ok_or_else(|| {
			malformed(aiden_i18n::tr!("error.the_avif_sequence_has_no_av1_video_track"))
		})?;
	let alpha = tracks.iter().find(|t| {
		t.usable()
			&& t.refers_to(*b"auxl", color.id)
			&& t
				.entry
				.as_ref()
				.and_then(|entry| entry.auxiliary)
				.is_none_or(is_alpha_urn)
	});
	let (Some(entry), Some(sample)) = (&color.entry, &color.sample) else {
		return Err(malformed(aiden_i18n::tr!("error.the_avif_sequence_has_no_av1_video_track")));
	};
	let premultiplied = alpha.is_some_and(|alpha| {
		color.refers_to(*b"prem", alpha.id) || alpha.refers_to(*b"prem", color.id)
	});
	Ok(Image {
		color: Coded::Single(sample.clone()),
		alpha: alpha
			.and_then(|alpha| alpha.sample.clone())
			.map(Coded::Single),
		premultiplied,
		width: entry.width,
		height: entry.height,
		depth: entry.config.map(|config| config.depth),
		monochrome: entry.config.is_some_and(|config| config.monochrome),
		nclx: entry.nclx,
		icc: entry.icc,
		clap: None,
		orientation: Orientation::Normal,
		operating_point: 0,
		exif: None,
	})
}

/// Reads a `trak` box.
fn track<'a>(file: &'a [u8], body: &'a [u8]) -> Result<Track<'a>, Error> {
	let mut track = Track::default();
	for atom in atoms(body) {
		let atom = atom?;
		match &atom.kind {
			b"tkhd" => {
				let (version, _, mut bytes) = full(atom.body)?;
				// Creation and modification times precede the ID.
				bytes.take(if version == 1 { 16 } else { 8 })?;
				track.id = bytes.u32()?;
			},
			b"tref" => {
				for reference in atoms(atom.body) {
					let reference = reference?;
					let mut bytes = Bytes::new(reference.body);
					let mut ids = Vec::new();
					while let Ok(id) = bytes.u32() {
						ids.push(id);
					}
					track.references.push((reference.kind, ids));
				}
			},
			b"mdia" => {
				for atom in atoms(atom.body) {
					let atom = atom?;
					match &atom.kind {
						b"hdlr" => track.handler = handler(atom.body)?,
						b"minf" => {
							for atom in atoms(atom.body) {
								let atom = atom?;
								if atom.kind == *b"stbl" {
									samples(file, atom.body, &mut track)?;
								}
							}
						},
						_ => {},
					}
				}
			},
			_ => {},
		}
	}
	Ok(track)
}

/// Reads a sample table (`stbl`): the sample description and where the
/// first sample lies.
fn samples<'a>(file: &'a [u8], body: &'a [u8], track: &mut Track<'a>) -> Result<(), Error> {
	let (mut size, mut chunk, mut offsets) = (None, None, None);
	for atom in atoms(body) {
		let atom = atom?;
		match &atom.kind {
			b"stsd" => track.entry = entry(atom.body)?,
			b"stsz" => size = first_size(atom.body)?,
			b"stz2" => size = first_compact_size(atom.body)?,
			b"stsc" => chunk = first_chunk(atom.body)?,
			b"stco" => offsets = Some((atom.body, 4)),
			b"co64" => offsets = Some((atom.body, 8)),
			_ => {},
		}
	}
	if let (Some(size), Some(chunk), Some((body, width))) = (size, chunk, offsets) {
		let offset = chunk_offset(body, width, chunk)?;
		track.sample = Some(Location::new(file, offset, u64::from(size)));
	}
	Ok(())
}

/// The first sample description (`stsd`), when it is AV1 (`av01`).
fn entry(body: &[u8]) -> Result<Option<Entry<'_>>, Error> {
	let (_, _, mut bytes) = full(body)?;
	bytes.u32()?;
	let Some(atom) = atoms(bytes.rest()).next().transpose()? else {
		return Ok(None);
	};
	if atom.kind != *b"av01" {
		return Ok(None);
	}
	// The sample entry and visual sample entry fields before the size.
	let mut bytes = Bytes::new(atom.body);
	bytes.take(24)?;
	let width = u32::from(bytes.u16()?);
	let height = u32::from(bytes.u16()?);
	// Resolutions, frame count, compressor name, depth.
	bytes.take(50)?;
	let mut entry = Entry { width, height, ..Entry::default() };
	for atom in atoms(bytes.rest()) {
		let atom = atom?;
		match &atom.kind {
			b"av1C" => entry.config = Some(Av1Config::parse(atom.body)?),
			b"colr" => {
				let (nclx, icc) = colour_parts(atom.body)?;
				entry.nclx = entry.nclx.or(nclx);
				entry.icc = entry.icc.or(icc);
			},
			b"auxi" => {
				let (_, _, mut bytes) = full(atom.body)?;
				entry.auxiliary = Some(bytes.string());
			},
			_ => {},
		}
	}
	Ok(Some(entry))
}

/// The first sample's size (`stsz`), when there is a nonempty one.
fn first_size(body: &[u8]) -> Result<Option<u32>, Error> {
	let (_, _, mut bytes) = full(body)?;
	let size = bytes.u32()?;
	if bytes.u32()? == 0 {
		return Ok(None);
	}
	let size = if size == 0 { bytes.u32()? } else { size };
	Ok((size != 0).then_some(size))
}

/// The first sample's size in a compact table (`stz2`).
fn first_compact_size(body: &[u8]) -> Result<Option<u32>, Error> {
	let (_, _, mut bytes) = full(body)?;
	bytes.take(3)?;
	let field = bytes.u8()?;
	if bytes.u32()? == 0 {
		return Ok(None);
	}
	let size = match field {
		4 => u32::from(bytes.u8()? >> 4),
		8 => u32::from(bytes.u8()?),
		16 => u32::from(bytes.u16()?),
		_ => return Err(malformed(aiden_i18n::tr!("error.invalid_avif_stz2_field_size"))),
	};
	Ok((size != 0).then_some(size))
}

/// The (1-based) chunk holding the first sample (`stsc`): the first run of
/// chunks that holds any.
fn first_chunk(body: &[u8]) -> Result<Option<u32>, Error> {
	let (_, _, mut bytes) = full(body)?;
	let count = bytes.u32()?;
	for _ in 0..count {
		let first = bytes.u32()?;
		let samples = bytes.u32()?;
		bytes.u32()?;
		if samples > 0 {
			return Ok(Some(first));
		}
	}
	Ok(None)
}

/// The file offset of the (1-based) `chunk` in a chunk offset table of
/// `width`-byte entries (`stco`: 4, `co64`: 8).
fn chunk_offset(body: &[u8], width: usize, chunk: u32) -> Result<u64, Error> {
	let (_, _, mut bytes) = full(body)?;
	let count = bytes.u32()?;
	if chunk == 0 || chunk > count {
		return Err(malformed(aiden_i18n::tr!("error.an_avif_sample_lies_in_a_missing_chunk")));
	}
	let skip = usize::try_from(chunk - 1)
		.ok()
		.and_then(|skip| skip.checked_mul(width))
		.ok_or_else(|| {
			malformed(aiden_i18n::tr!("error.an_avif_sample_lies_in_a_missing_chunk"))
		})?;
	bytes.take(skip)?;
	if width == 8 {
		bytes.u64()
	} else {
		bytes.u32().map(u64::from)
	}
}
