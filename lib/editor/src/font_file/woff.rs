//! Pure-Rust WOFF 1.0 (`wOFF`) and WOFF 2.0 (`wOF2`) font container decoder.
//!
//! Unpacks web font containers into standard SFNT (`.ttf`/`.otf`) or OpenType
//! collection (`ttcf`) bytes that `skrifa::raw::FileRef` parses directly,
//! including WOFF 2.0's transformed `glyf`, `loca`, and `hmtx` tables per the
//! W3C WOFF File Format 2.0 specification. All untrusted inputs are
//! bounds-checked and capped at [`MAX_DECOMPRESSED_BYTES`] (64 MiB).

use std::io::Read as _;

/// Maximum decompressed font size accepted from WOFF/WOFF2 containers (64 MiB).
pub const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
/// Maximum number of tables accepted in a single font or container.
const MAX_TABLES: usize = 512;
/// Maximum number of faces accepted in a font collection.
const MAX_FACES: usize = 256;
/// Maximum number of glyphs accepted when reconstructing a transformed `glyf`.
const MAX_GLYPHS: usize = 65_536;
/// Maximum points accepted in a single simple glyph.
const MAX_GLYPH_POINTS: usize = 65_536;
/// Maximum components accepted in a single composite glyph.
const MAX_COMPOSITE_COMPONENTS: usize = 4_096;

/// Recognized container format of a font file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerFormat {
	/// TrueType SFNT (`\x00\x01\x00\x00`, `true`, `typ1`).
	TrueType,
	/// OpenType with CFF/CFF2 outlines (`OTTO`).
	OpenTypeCff,
	/// TrueType / OpenType collection (`ttcf`).
	Collection,
	/// WOFF 1.0 web font (`wOFF`).
	Woff,
	/// WOFF 2.0 web font (`wOF2`).
	Woff2,
}

impl ContainerFormat {
	/// Human-readable format name.
	pub const fn label(self) -> &'static str {
		match self {
			Self::TrueType => "TrueType",
			Self::OpenTypeCff => "OpenType CFF",
			Self::Collection => "Collection",
			Self::Woff => "WOFF",
			Self::Woff2 => "WOFF2",
		}
	}
}

/// Unpacked font payload ready for `skrifa::raw::FileRef::new`.
#[derive(Clone, Debug)]
pub struct DecodedFont {
	/// Original container format before unpacking.
	pub format: ContainerFormat,
	/// Standard SFNT or TTC (`ttcf`) bytes.
	pub sfnt:   Vec<u8>,
}

/// Errors produced while decoding a font container.
#[derive(Debug, thiserror::Error)]
pub enum FontDecodeError {
	/// Input ended unexpectedly.
	#[error("truncated font data")]
	Truncated,
	/// Leading bytes do not match any supported font container signature.
	#[error("unsupported font signature")]
	UnsupportedSignature,
	/// Declared or actual decompressed size exceeds [`MAX_DECOMPRESSED_BYTES`].
	#[error("font exceeds maximum decompressed size ({0} bytes)")]
	TooLarge(usize),
	/// Header field failed validation.
	#[error("invalid font header: {0}")]
	InvalidHeader(&'static str),
	/// Table directory entry failed validation.
	#[error("invalid font table: {0}")]
	InvalidTable(&'static str),
	/// Zlib or Brotli decompression failed.
	#[error("decompression failed: {0}")]
	Decompress(String),
	/// WOFF2 table transform reconstruction failed.
	#[error("invalid WOFF2 table transform: {0}")]
	Transform(&'static str),
}

/// Returns whether `head` starts with a valid SFNT (`\x00\x01\x00\x00` /
/// `true`) header whose table directory parameters are self-consistent.
pub fn is_valid_truetype_header(head: &[u8]) -> bool {
	if head.len() < 12 {
		return false;
	}
	if !matches!(&head[..4], b"\x00\x01\x00\x00" | b"true") {
		return false;
	}
	let num_tables = u16::from_be_bytes([head[4], head[5]]);
	if num_tables == 0 || usize::from(num_tables) > MAX_TABLES {
		return false;
	}
	let search_range = u16::from_be_bytes([head[6], head[7]]);
	let entry_selector = u16::from_be_bytes([head[8], head[9]]);
	let range_shift = u16::from_be_bytes([head[10], head[11]]);
	let (exp_sr, exp_es, exp_rs) = sfnt_search_params(num_tables);
	if search_range != exp_sr || entry_selector != exp_es || range_shift != exp_rs {
		return false;
	}
	if head.len() >= 16 {
		let tag = &head[12..16];
		if !tag.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
			return false;
		}
	}
	true
}

/// Decodes raw TTF, OTF, TTC, OTC, WOFF 1.0, or WOFF 2.0 bytes into a
/// [`DecodedFont`] containing standard SFNT/TTC bytes.
pub fn decode_font(bytes: &[u8]) -> Result<DecodedFont, FontDecodeError> {
	if bytes.len() < 12 {
		return Err(FontDecodeError::Truncated);
	}
	match &bytes[..4] {
		b"wOFF" => decode_woff1(bytes),
		b"wOF2" => decode_woff2(bytes),
		b"ttcf" => Ok(DecodedFont { format: ContainerFormat::Collection, sfnt: bytes.to_vec() }),
		b"OTTO" => Ok(DecodedFont { format: ContainerFormat::OpenTypeCff, sfnt: bytes.to_vec() }),
		b"\x00\x01\x00\x00" | b"true" | b"typ1" => {
			Ok(DecodedFont { format: ContainerFormat::TrueType, sfnt: bytes.to_vec() })
		},
		_ => Err(FontDecodeError::UnsupportedSignature),
	}
}

// ------------------------------------------------------------------ WOFF 1.0

/// Decodes a WOFF 1.0 container into an SFNT byte vector.
pub fn decode_woff1(bytes: &[u8]) -> Result<DecodedFont, FontDecodeError> {
	if bytes.len() < 44 {
		return Err(FontDecodeError::Truncated);
	}
	if &bytes[..4] != b"wOFF" {
		return Err(FontDecodeError::UnsupportedSignature);
	}
	let flavor = read_u32_be(bytes, 4)?;
	let num_tables = usize::from(read_u16_be(bytes, 12)?);
	let total_sfnt_size = read_u32_be(bytes, 16)? as usize;
	if num_tables == 0 || num_tables > MAX_TABLES {
		return Err(FontDecodeError::InvalidHeader("invalid table count"));
	}
	if total_sfnt_size > MAX_DECOMPRESSED_BYTES {
		return Err(FontDecodeError::TooLarge(total_sfnt_size));
	}
	let dir_end = 44usize
		.checked_add(
			num_tables
				.checked_mul(20)
				.ok_or(FontDecodeError::InvalidHeader("table directory overflow"))?,
		)
		.ok_or(FontDecodeError::InvalidHeader("table directory overflow"))?;
	if dir_end > bytes.len() {
		return Err(FontDecodeError::Truncated);
	}

	let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(num_tables);
	let mut total_unpacked: usize = 12 + num_tables * 16;

	for i in 0..num_tables {
		let base = 44 + i * 20;
		let tag: [u8; 4] = bytes[base..base + 4]
			.try_into()
			.map_err(|_| FontDecodeError::Truncated)?;
		let offset = read_u32_be(bytes, base + 4)? as usize;
		let comp_len = read_u32_be(bytes, base + 8)? as usize;
		let orig_len = read_u32_be(bytes, base + 12)? as usize;

		if comp_len > orig_len {
			return Err(FontDecodeError::InvalidTable("compressed length exceeds original length"));
		}
		if orig_len > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(orig_len));
		}
		let padded = align4(orig_len).ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		total_unpacked = total_unpacked
			.checked_add(padded)
			.ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		if total_unpacked > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(total_unpacked));
		}

		let comp_end = offset
			.checked_add(comp_len)
			.ok_or(FontDecodeError::InvalidTable("table offset overflow"))?;
		let src = bytes
			.get(offset..comp_end)
			.ok_or(FontDecodeError::Truncated)?;

		let data = if comp_len == orig_len {
			src.to_vec()
		} else {
			let inflated = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(src, orig_len)
				.map_err(|err| FontDecodeError::Decompress(format!("{err:?}")))?;
			if inflated.len() != orig_len {
				return Err(FontDecodeError::InvalidTable("inflated length mismatch"));
			}
			inflated
		};
		tables.push((tag, data));
	}

	let sfnt = assemble_sfnt(flavor, tables)?;
	Ok(DecodedFont { format: ContainerFormat::Woff, sfnt })
}

// ------------------------------------------------------------------ WOFF 2.0

/// W3C WOFF2 Table 1: known table tags indexed 0..=62 (63 means explicit tag).
const WOFF2_KNOWN_TAGS: [[u8; 4]; 63] = [
	*b"cmap", *b"head", *b"hhea", *b"hmtx", *b"maxp", *b"name", *b"OS/2", *b"post", *b"cvt ",
	*b"fpgm", *b"glyf", *b"loca", *b"prep", *b"CFF ", *b"VORG", *b"EBDT", *b"EBLC", *b"gasp",
	*b"hdmx", *b"kern", *b"LTSH", *b"PCLT", *b"VDMX", *b"vhea", *b"vmtx", *b"BASE", *b"GDEF",
	*b"GPOS", *b"GSUB", *b"EBSC", *b"JSTF", *b"MATH", *b"CBDT", *b"CBLC", *b"COLR", *b"CPAL",
	*b"SVG ", *b"sbix", *b"acnt", *b"avar", *b"bdat", *b"bloc", *b"bsln", *b"cvar", *b"fdsc",
	*b"feat", *b"fmtx", *b"fvar", *b"gvar", *b"hsty", *b"just", *b"lcar", *b"mort", *b"morx",
	*b"opbd", *b"prop", *b"trak", *b"Zapf", *b"Silf", *b"Glat", *b"Gloc", *b"Feat", *b"Sill",
];

/// Parsed WOFF2 table directory entry.
#[derive(Clone, Debug)]
struct Woff2TableEntry {
	tag:               [u8; 4],
	transform_version: u8,
	is_transformed:    bool,
	orig_length:       usize,
	transform_length:  usize,
}

/// Parsed WOFF2 collection font entry.
#[derive(Clone, Debug)]
struct Woff2CollectionFace {
	flavor:        u32,
	table_indices: Vec<usize>,
}

/// Decodes a WOFF 2.0 container into an SFNT (or TTC collection) byte vector.
pub fn decode_woff2(bytes: &[u8]) -> Result<DecodedFont, FontDecodeError> {
	if bytes.len() < 48 {
		return Err(FontDecodeError::Truncated);
	}
	if &bytes[..4] != b"wOF2" {
		return Err(FontDecodeError::UnsupportedSignature);
	}
	let flavor = read_u32_be(bytes, 4)?;
	let num_tables = usize::from(read_u16_be(bytes, 12)?);
	let total_sfnt_size = read_u32_be(bytes, 16)? as usize;
	let total_compressed_size = read_u32_be(bytes, 20)? as usize;

	if num_tables == 0 || num_tables > MAX_TABLES {
		return Err(FontDecodeError::InvalidHeader("invalid table count"));
	}
	if total_sfnt_size > MAX_DECOMPRESSED_BYTES {
		return Err(FontDecodeError::TooLarge(total_sfnt_size));
	}

	let mut cursor = Cursor::new(&bytes[48..]);
	let mut entries = Vec::with_capacity(num_tables);

	for _ in 0..num_tables {
		let flags = cursor.read_u8()?;
		let tag_idx = usize::from(flags & 0x3f);
		let transform_version = (flags >> 6) & 0x03;
		let tag = if tag_idx == 63 {
			cursor.read_array::<4>()?
		} else {
			*WOFF2_KNOWN_TAGS
				.get(tag_idx)
				.ok_or(FontDecodeError::InvalidTable("unknown WOFF2 table tag index"))?
		};
		let orig_length = cursor.read_uint_base128()? as usize;
		if orig_length > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(orig_length));
		}
		let is_transformed = match &tag {
			b"glyf" | b"loca" => transform_version == 0,
			b"hmtx" => transform_version == 1,
			_ => transform_version != 0,
		};
		let transform_length = if is_transformed {
			let len = cursor.read_uint_base128()? as usize;
			if len > MAX_DECOMPRESSED_BYTES {
				return Err(FontDecodeError::TooLarge(len));
			}
			len
		} else {
			orig_length
		};
		if &tag == b"loca" && is_transformed && transform_length != 0 {
			return Err(FontDecodeError::Transform("transformed loca must have zero length"));
		}
		entries.push(Woff2TableEntry {
			tag,
			transform_version,
			is_transformed,
			orig_length,
			transform_length,
		});
	}

	// Optional collection header when flavor == `ttcf`.
	let collection = if flavor == u32::from_be_bytes(*b"ttcf") {
		let _ttc_version = cursor.read_u32_be()?;
		let num_fonts = usize::from(cursor.read_255uint16()?);
		if num_fonts == 0 || num_fonts > MAX_FACES {
			return Err(FontDecodeError::InvalidHeader("invalid collection face count"));
		}
		let mut faces = Vec::with_capacity(num_fonts);
		for _ in 0..num_fonts {
			let face_tables = usize::from(cursor.read_255uint16()?);
			if face_tables == 0 || face_tables > MAX_TABLES {
				return Err(FontDecodeError::InvalidHeader("invalid collection face table count"));
			}
			let face_flavor = cursor.read_u32_be()?;
			let mut indices = Vec::with_capacity(face_tables);
			for _ in 0..face_tables {
				let idx = usize::from(cursor.read_255uint16()?);
				if idx >= num_tables {
					return Err(FontDecodeError::InvalidTable("collection table index out of range"));
				}
				indices.push(idx);
			}
			faces.push(Woff2CollectionFace { flavor: face_flavor, table_indices: indices });
		}
		Some(faces)
	} else {
		None
	};

	let compressed = cursor.read_bytes(total_compressed_size)?;
	let decompressed = brotli_decompress_bounded(compressed, MAX_DECOMPRESSED_BYTES)?;

	// Slice each table's stream out of the decompressed Brotli payload.
	let mut raw_tables: Vec<Vec<u8>> = Vec::with_capacity(num_tables);
	let mut pos = 0usize;
	for entry in &entries {
		let stream_len = if entry.is_transformed {
			entry.transform_length
		} else {
			entry.orig_length
		};
		let end = pos
			.checked_add(stream_len)
			.ok_or(FontDecodeError::InvalidTable("decompressed stream offset overflow"))?;
		let slice = decompressed
			.get(pos..end)
			.ok_or(FontDecodeError::Truncated)?;
		raw_tables.push(slice.to_vec());
		pos = end;
	}

	// Reconstruct transformed tables per face (or for the single font).
	let face_groups: Vec<(u32, Vec<usize>)> = match collection {
		Some(faces) => faces
			.into_iter()
			.map(|f| (f.flavor, f.table_indices))
			.collect(),
		None => vec![(flavor, (0..num_tables).collect())],
	};

	let mut reconstructed_glyf: Vec<Option<ReconstructedGlyf>> =
		std::iter::repeat_with(|| None).take(num_tables).collect();

	for (_, indices) in &face_groups {
		let find_tag = |tag: &[u8; 4]| {
			indices
				.iter()
				.copied()
				.find(|&idx| entries[idx].tag == *tag)
		};

		let glyf_idx = find_tag(b"glyf");
		let loca_idx = find_tag(b"loca");
		let head_idx = find_tag(b"head");
		let maxp_idx = find_tag(b"maxp");
		let hhea_idx = find_tag(b"hhea");
		let hmtx_idx = find_tag(b"hmtx");

		if let Some(g_idx) = glyf_idx
			&& entries[g_idx].is_transformed
		{
			if reconstructed_glyf[g_idx].is_none() {
				let recon = reconstruct_glyf(&raw_tables[g_idx])?;
				if let Some(l_idx) = loca_idx {
					if !entries[l_idx].is_transformed {
						return Err(FontDecodeError::Transform("glyf is transformed but loca is not"));
					}
					raw_tables[l_idx].clone_from(&recon.loca);
				}
				if let Some(h_idx) = head_idx
					&& raw_tables[h_idx].len() >= 52
				{
					let fmt = recon.index_format as i16;
					raw_tables[h_idx][50..52].copy_from_slice(&fmt.to_be_bytes());
				}
				raw_tables[g_idx].clone_from(&recon.glyf);
				reconstructed_glyf[g_idx] = Some(recon);
			}
		} else if let Some(l_idx) = loca_idx
			&& entries[l_idx].is_transformed
		{
			return Err(FontDecodeError::Transform("loca is transformed without transformed glyf"));
		}

		if let Some(hm_idx) = hmtx_idx
			&& entries[hm_idx].is_transformed
		{
			if entries[hm_idx].transform_version != 1 {
				return Err(FontDecodeError::Transform("unsupported hmtx transform version"));
			}
			let num_glyphs = maxp_idx
				.and_then(|idx| raw_tables[idx].get(4..6))
				.map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
				.ok_or(FontDecodeError::Transform("hmtx transform requires maxp"))?;
			let num_hmetrics = hhea_idx
				.and_then(|idx| raw_tables[idx].get(34..36))
				.map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
				.ok_or(FontDecodeError::Transform("hmtx transform requires hhea"))?;
			let xmins = glyf_idx
				.and_then(|g_idx| reconstructed_glyf[g_idx].as_ref())
				.map(|r| r.glyph_xmin.as_slice());
			let hmtx_bytes = reconstruct_hmtx(&raw_tables[hm_idx], num_glyphs, num_hmetrics, xmins)?;
			raw_tables[hm_idx] = hmtx_bytes;
		}
	}

	let sfnt = if face_groups.len() == 1 {
		let tables: Vec<([u8; 4], Vec<u8>)> = entries
			.into_iter()
			.zip(raw_tables)
			.map(|(e, data)| (e.tag, data))
			.collect();
		assemble_sfnt(face_groups[0].0, tables)?
	} else {
		let all_tables: Vec<([u8; 4], Vec<u8>)> = entries
			.into_iter()
			.zip(raw_tables)
			.map(|(e, data)| (e.tag, data))
			.collect();
		assemble_ttc(&face_groups, &all_tables)?
	};

	Ok(DecodedFont { format: ContainerFormat::Woff2, sfnt })
}

/// Decompresses a Brotli stream with a strict upper bound on output size.
fn brotli_decompress_bounded(input: &[u8], limit: usize) -> Result<Vec<u8>, FontDecodeError> {
	let mut decoder = brotli::Decompressor::new(input, 4096);
	let mut out = Vec::new();
	let mut buf = [0u8; 16 * 1024];
	loop {
		let n = decoder
			.read(&mut buf)
			.map_err(|err| FontDecodeError::Decompress(err.to_string()))?;
		if n == 0 {
			break;
		}
		if out.len().saturating_add(n) > limit {
			return Err(FontDecodeError::TooLarge(out.len().saturating_add(n)));
		}
		out.extend_from_slice(&buf[..n]);
	}
	Ok(out)
}

// --------------------------------------------------- WOFF2 glyf/loca/hmtx

/// Output of reconstructing a WOFF2 transformed `glyf` table.
struct ReconstructedGlyf {
	glyf:         Vec<u8>,
	loca:         Vec<u8>,
	index_format: u16,
	glyph_xmin:   Vec<i16>,
}

/// Decoded point in a TrueType simple glyph.
#[derive(Clone, Copy)]
struct Point {
	x:        i32,
	y:        i32,
	on_curve: bool,
}

/// Reconstructs standard TrueType `glyf` and `loca` tables from a WOFF2
/// transformed `glyf` stream (W3C WOFF2 §5.1–§5.2).
fn reconstruct_glyf(data: &[u8]) -> Result<ReconstructedGlyf, FontDecodeError> {
	let mut hdr = Cursor::new(data);
	let _reserved = hdr.read_u16_be()?;
	let option_flags = hdr.read_u16_be()?;
	let num_glyphs = usize::from(hdr.read_u16_be()?);
	let index_format = hdr.read_u16_be()?;
	if num_glyphs > MAX_GLYPHS {
		return Err(FontDecodeError::Transform("too many glyphs"));
	}
	if index_format > 1 {
		return Err(FontDecodeError::Transform("invalid loca indexFormat"));
	}
	let n_contour_size = hdr.read_u32_be()? as usize;
	let n_points_size = hdr.read_u32_be()? as usize;
	let flag_size = hdr.read_u32_be()? as usize;
	let glyph_size = hdr.read_u32_be()? as usize;
	let composite_size = hdr.read_u32_be()? as usize;
	let bbox_size = hdr.read_u32_be()? as usize;
	let instruction_size = hdr.read_u32_be()? as usize;

	let mut n_contour_stream = Cursor::new(hdr.read_bytes(n_contour_size)?);
	let mut n_points_stream = Cursor::new(hdr.read_bytes(n_points_size)?);
	let mut flag_stream = Cursor::new(hdr.read_bytes(flag_size)?);
	let mut glyph_stream = Cursor::new(hdr.read_bytes(glyph_size)?);
	let mut composite_stream = Cursor::new(hdr.read_bytes(composite_size)?);
	let bbox_bytes = hdr.read_bytes(bbox_size)?;
	let mut instruction_stream = Cursor::new(hdr.read_bytes(instruction_size)?);

	let has_overlap_bitmap = (option_flags & 0x0001) != 0;
	let overlap_bitmap = if has_overlap_bitmap {
		Some(hdr.read_bytes(num_glyphs.div_ceil(8))?)
	} else {
		None
	};

	let bbox_bitmap_len = ((num_glyphs + 31) >> 5) * 4;
	if bbox_bytes.len() < bbox_bitmap_len {
		return Err(FontDecodeError::Transform("truncated bbox bitmap"));
	}
	let bbox_bitmap = &bbox_bytes[..bbox_bitmap_len];
	let mut bbox_stream = Cursor::new(&bbox_bytes[bbox_bitmap_len..]);

	let mut glyf_out = Vec::new();
	let mut loca_offsets: Vec<u32> = Vec::with_capacity(num_glyphs + 1);
	let mut glyph_xmin: Vec<i16> = Vec::with_capacity(num_glyphs);

	let mut end_pts: Vec<u16> = Vec::new();
	let mut points: Vec<Point> = Vec::new();
	let mut tt_flags: Vec<u8> = Vec::new();
	let mut x_coords: Vec<u8> = Vec::new();
	let mut y_coords: Vec<u8> = Vec::new();

	for g in 0..num_glyphs {
		if glyf_out.len() > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(glyf_out.len()));
		}
		loca_offsets.push(
			u32::try_from(glyf_out.len()).map_err(|_| FontDecodeError::TooLarge(glyf_out.len()))?,
		);
		let has_bbox = (bbox_bitmap[g >> 3] & (0x80u8 >> (g & 7))) != 0;
		let n_contours = n_contour_stream.read_i16_be()?;

		if n_contours == 0 {
			if has_bbox {
				return Err(FontDecodeError::Transform("empty glyph has explicit bbox"));
			}
			glyph_xmin.push(0);
			continue;
		}

		if n_contours == -1 {
			if !has_bbox {
				return Err(FontDecodeError::Transform("composite glyph missing explicit bbox"));
			}
			let x_min = bbox_stream.read_i16_be()?;
			let y_min = bbox_stream.read_i16_be()?;
			let x_max = bbox_stream.read_i16_be()?;
			let y_max = bbox_stream.read_i16_be()?;
			glyph_xmin.push(x_min);

			glyf_out.extend_from_slice(&(-1i16).to_be_bytes());
			glyf_out.extend_from_slice(&x_min.to_be_bytes());
			glyf_out.extend_from_slice(&y_min.to_be_bytes());
			glyf_out.extend_from_slice(&x_max.to_be_bytes());
			glyf_out.extend_from_slice(&y_max.to_be_bytes());

			let mut have_instructions = false;
			let mut components = 0usize;
			loop {
				components += 1;
				if components > MAX_COMPOSITE_COMPONENTS {
					return Err(FontDecodeError::Transform("too many composite components"));
				}
				let flags = composite_stream.read_u16_be()?;
				let glyph_index = composite_stream.read_u16_be()?;
				have_instructions |= (flags & 0x0100) != 0;

				let mut arg_bytes = if (flags & 0x0001) != 0 {
					4usize
				} else {
					2usize
				};
				if (flags & 0x0008) != 0 {
					arg_bytes += 2;
				} else if (flags & 0x0040) != 0 {
					arg_bytes += 4;
				} else if (flags & 0x0080) != 0 {
					arg_bytes += 8;
				}
				let args = composite_stream.read_bytes(arg_bytes)?;
				glyf_out.extend_from_slice(&flags.to_be_bytes());
				glyf_out.extend_from_slice(&glyph_index.to_be_bytes());
				glyf_out.extend_from_slice(args);

				if (flags & 0x0020) == 0 {
					break;
				}
			}

			if have_instructions {
				let inst_len = glyph_stream.read_255uint16()?;
				let inst = instruction_stream.read_bytes(usize::from(inst_len))?;
				glyf_out.extend_from_slice(&inst_len.to_be_bytes());
				glyf_out.extend_from_slice(inst);
			}
			pad4(&mut glyf_out);
			continue;
		}

		if n_contours < -1 {
			return Err(FontDecodeError::Transform("invalid negative contour count"));
		}

		// Simple glyph (`n_contours > 0`).
		let contour_count = usize::try_from(n_contours)
			.map_err(|_| FontDecodeError::Transform("invalid contour count"))?;
		end_pts.clear();
		end_pts.reserve(contour_count);
		let mut total_points = 0usize;
		for _ in 0..contour_count {
			let count = usize::from(n_points_stream.read_255uint16()?);
			if count == 0 {
				return Err(FontDecodeError::Transform("contour with zero points"));
			}
			total_points = total_points
				.checked_add(count)
				.ok_or(FontDecodeError::Transform("point count overflow"))?;
			if total_points > MAX_GLYPH_POINTS {
				return Err(FontDecodeError::Transform("too many points in glyph"));
			}
			let end_pt = u16::try_from(total_points - 1)
				.map_err(|_| FontDecodeError::Transform("point index exceeds u16"))?;
			end_pts.push(end_pt);
		}

		points.clear();
		points.reserve(total_points);
		let mut cur_x = 0i32;
		let mut cur_y = 0i32;
		let mut min_x = i32::MAX;
		let mut min_y = i32::MAX;
		let mut max_x = i32::MIN;
		let mut max_y = i32::MIN;

		for _ in 0..total_points {
			let flag = flag_stream.read_u8()?;
			let (dx, dy, on_curve) = decode_triplet(flag, &mut glyph_stream)?;
			cur_x = cur_x.wrapping_add(dx);
			cur_y = cur_y.wrapping_add(dy);
			min_x = min_x.min(cur_x);
			min_y = min_y.min(cur_y);
			max_x = max_x.max(cur_x);
			max_y = max_y.max(cur_y);
			points.push(Point { x: cur_x, y: cur_y, on_curve });
		}

		let inst_len = glyph_stream.read_255uint16()?;
		let instructions = instruction_stream.read_bytes(usize::from(inst_len))?;

		let (x_min, y_min, x_max, y_max) = if has_bbox {
			(
				bbox_stream.read_i16_be()?,
				bbox_stream.read_i16_be()?,
				bbox_stream.read_i16_be()?,
				bbox_stream.read_i16_be()?,
			)
		} else if points.is_empty() {
			(0, 0, 0, 0)
		} else {
			(clamp_i16(min_x), clamp_i16(min_y), clamp_i16(max_x), clamp_i16(max_y))
		};
		glyph_xmin.push(x_min);

		let overlap_simple = overlap_bitmap.is_some_and(|bm| (bm[g >> 3] & (0x80u8 >> (g & 7))) != 0);

		tt_flags.clear();
		x_coords.clear();
		y_coords.clear();
		let mut prev_x = 0i32;
		let mut prev_y = 0i32;
		for (pt_idx, pt) in points.iter().enumerate() {
			let dx = pt.x.wrapping_sub(prev_x);
			let dy = pt.y.wrapping_sub(prev_y);
			prev_x = pt.x;
			prev_y = pt.y;

			let mut flag = u8::from(pt.on_curve);
			if pt_idx == 0 && overlap_simple {
				flag |= 0x40;
			}
			if dx == 0 {
				flag |= 0x10;
			} else if (-255..=255).contains(&dx) {
				flag |= 0x02;
				if dx > 0 {
					flag |= 0x10;
				}
				x_coords.push(dx.unsigned_abs() as u8);
			} else {
				x_coords.extend_from_slice(&clamp_i16(dx).to_be_bytes());
			}
			if dy == 0 {
				flag |= 0x20;
			} else if (-255..=255).contains(&dy) {
				flag |= 0x04;
				if dy > 0 {
					flag |= 0x20;
				}
				y_coords.push(dy.unsigned_abs() as u8);
			} else {
				y_coords.extend_from_slice(&clamp_i16(dy).to_be_bytes());
			}
			tt_flags.push(flag);
		}

		glyf_out.extend_from_slice(&n_contours.to_be_bytes());
		glyf_out.extend_from_slice(&x_min.to_be_bytes());
		glyf_out.extend_from_slice(&y_min.to_be_bytes());
		glyf_out.extend_from_slice(&x_max.to_be_bytes());
		glyf_out.extend_from_slice(&y_max.to_be_bytes());
		for &ep in &end_pts {
			glyf_out.extend_from_slice(&ep.to_be_bytes());
		}
		glyf_out.extend_from_slice(&inst_len.to_be_bytes());
		glyf_out.extend_from_slice(instructions);
		glyf_out.extend_from_slice(&tt_flags);
		glyf_out.extend_from_slice(&x_coords);
		glyf_out.extend_from_slice(&y_coords);
		pad4(&mut glyf_out);
	}

	loca_offsets
		.push(u32::try_from(glyf_out.len()).map_err(|_| FontDecodeError::TooLarge(glyf_out.len()))?);

	let mut loca_out =
		Vec::with_capacity(loca_offsets.len() * if index_format == 0 { 2 } else { 4 });
	if index_format == 0 {
		for off in loca_offsets {
			if (off & 1) != 0 || (off >> 1) > u32::from(u16::MAX) {
				return Err(FontDecodeError::Transform("loca offset exceeds short format range"));
			}
			loca_out.extend_from_slice(&((off >> 1) as u16).to_be_bytes());
		}
	} else {
		for off in loca_offsets {
			loca_out.extend_from_slice(&off.to_be_bytes());
		}
	}

	Ok(ReconstructedGlyf { glyf: glyf_out, loca: loca_out, index_format, glyph_xmin })
}

/// Decodes one WOFF2 triplet-encoded coordinate delta (W3C WOFF2 §5.2).
fn decode_triplet(
	flag: u8,
	glyph_stream: &mut Cursor<'_>,
) -> Result<(i32, i32, bool), FontDecodeError> {
	let on_curve = (flag & 0x80) == 0;
	let code = flag & 0x7f;
	let with_sign = |positive: bool, mag: i32| if positive { mag } else { -mag };

	if code < 10 {
		let b = i32::from(glyph_stream.read_u8()?);
		let mag = ((i32::from(code) >> 1) << 8) + b;
		Ok((0, with_sign((code & 1) != 0, mag), on_curve))
	} else if code < 20 {
		let c = code - 10;
		let b = i32::from(glyph_stream.read_u8()?);
		let mag = ((i32::from(c) >> 1) << 8) + b;
		Ok((with_sign((c & 1) != 0, mag), 0, on_curve))
	} else if code < 84 {
		let c = code - 20;
		let b = glyph_stream.read_u8()?;
		let dx_mag = 1 + (i32::from((c >> 4) & 3) << 4) + i32::from(b >> 4);
		let dy_mag = 1 + (i32::from((c >> 2) & 3) << 4) + i32::from(b & 0x0f);
		Ok((with_sign((c & 1) != 0, dx_mag), with_sign((c & 2) != 0, dy_mag), on_curve))
	} else if code < 120 {
		let c = code - 84;
		let b0 = i32::from(glyph_stream.read_u8()?);
		let b1 = i32::from(glyph_stream.read_u8()?);
		let dx_mag = 1 + (i32::from(c / 12) << 8) + b0;
		let dy_mag = 1 + (i32::from((c % 12) / 4) << 8) + b1;
		Ok((with_sign((c & 1) != 0, dx_mag), with_sign((c & 2) != 0, dy_mag), on_curve))
	} else if code < 124 {
		let c = code - 120;
		let b0 = i32::from(glyph_stream.read_u8()?);
		let b1 = i32::from(glyph_stream.read_u8()?);
		let b2 = i32::from(glyph_stream.read_u8()?);
		let dx_mag = (b0 << 4) | (b1 >> 4);
		let dy_mag = ((b1 & 0x0f) << 8) | b2;
		Ok((with_sign((c & 1) != 0, dx_mag), with_sign((c & 2) != 0, dy_mag), on_curve))
	} else {
		let c = code - 124;
		let b0 = i32::from(glyph_stream.read_u8()?);
		let b1 = i32::from(glyph_stream.read_u8()?);
		let b2 = i32::from(glyph_stream.read_u8()?);
		let b3 = i32::from(glyph_stream.read_u8()?);
		let dx_mag = (b0 << 8) | b1;
		let dy_mag = (b2 << 8) | b3;
		Ok((with_sign((c & 1) != 0, dx_mag), with_sign((c & 2) != 0, dy_mag), on_curve))
	}
}

/// Reconstructs a standard `hmtx` table from a WOFF2 transformed `hmtx` stream
/// (W3C WOFF2 §5.4).
fn reconstruct_hmtx(
	data: &[u8],
	num_glyphs: usize,
	num_hmetrics: usize,
	glyph_xmin: Option<&[i16]>,
) -> Result<Vec<u8>, FontDecodeError> {
	if num_hmetrics == 0 || num_hmetrics > num_glyphs || num_glyphs > MAX_GLYPHS {
		return Err(FontDecodeError::Transform("invalid hmtx glyph metrics counts"));
	}
	let mut cursor = Cursor::new(data);
	let flags = cursor.read_u8()?;
	if (flags & 0xfc) != 0 || (flags & 0x03) == 0 {
		return Err(FontDecodeError::Transform("invalid hmtx transform flags"));
	}
	let prop_omitted = (flags & 0x01) != 0;
	let mono_omitted = (flags & 0x02) != 0;

	let mut advances = Vec::with_capacity(num_hmetrics);
	for _ in 0..num_hmetrics {
		advances.push(cursor.read_u16_be()?);
	}

	let mut lsbs = Vec::with_capacity(num_glyphs);
	if prop_omitted {
		let xmins =
			glyph_xmin.ok_or(FontDecodeError::Transform("hmtx transform needs glyf xMin values"))?;
		for g in 0..num_hmetrics {
			lsbs.push(*xmins.get(g).unwrap_or(&0));
		}
	} else {
		for _ in 0..num_hmetrics {
			lsbs.push(cursor.read_i16_be()?);
		}
	}

	let mono_count = num_glyphs - num_hmetrics;
	if mono_omitted {
		let xmins =
			glyph_xmin.ok_or(FontDecodeError::Transform("hmtx transform needs glyf xMin values"))?;
		for g in num_hmetrics..num_glyphs {
			lsbs.push(*xmins.get(g).unwrap_or(&0));
		}
	} else {
		for _ in 0..mono_count {
			lsbs.push(cursor.read_i16_be()?);
		}
	}

	let mut out = Vec::with_capacity(num_hmetrics * 4 + mono_count * 2);
	for g in 0..num_hmetrics {
		out.extend_from_slice(&advances[g].to_be_bytes());
		out.extend_from_slice(&lsbs[g].to_be_bytes());
	}
	for &lsb in &lsbs[num_hmetrics..num_glyphs] {
		out.extend_from_slice(&lsb.to_be_bytes());
	}
	Ok(out)
}

// -------------------------------------------------------- SFNT / TTC assembly

/// Computes SFNT header `(searchRange, entrySelector, rangeShift)`.
const fn sfnt_search_params(num_tables: u16) -> (u16, u16, u16) {
	let entry_selector = num_tables.ilog2() as u16;
	let max_pow2 = 1u16 << entry_selector;
	let search_range = max_pow2 * 16;
	let range_shift = num_tables * 16 - search_range;
	(search_range, entry_selector, range_shift)
}

/// Computes the OpenType table checksum over `data` (zero-padded to 4 bytes).
fn sfnt_checksum(data: &[u8]) -> u32 {
	let mut sum = 0u32;
	let (chunks, rem) = data.as_chunks::<4>();
	for &chunk in chunks {
		sum = sum.wrapping_add(u32::from_be_bytes(chunk));
	}
	if !rem.is_empty() {
		let mut tail = [0u8; 4];
		tail[..rem.len()].copy_from_slice(rem);
		sum = sum.wrapping_add(u32::from_be_bytes(tail));
	}
	sum
}

/// Assembles a standard SFNT binary with sorted table directory and valid
/// `head.checkSumAdjustment`.
fn assemble_sfnt(
	flavor: u32,
	mut tables: Vec<([u8; 4], Vec<u8>)>,
) -> Result<Vec<u8>, FontDecodeError> {
	if tables.is_empty() || tables.len() > MAX_TABLES {
		return Err(FontDecodeError::InvalidHeader("invalid table count"));
	}
	tables.sort_by_key(|(tag, _)| *tag);

	let num_tables = tables.len() as u16;
	let (search_range, entry_selector, range_shift) = sfnt_search_params(num_tables);
	let header_size = 12 + tables.len() * 16;

	let mut total = header_size;
	for (_, data) in &tables {
		let padded = align4(data.len()).ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		total = total
			.checked_add(padded)
			.ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		if total > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(total));
		}
	}

	let mut out = Vec::with_capacity(total);
	out.extend_from_slice(&flavor.to_be_bytes());
	out.extend_from_slice(&num_tables.to_be_bytes());
	out.extend_from_slice(&search_range.to_be_bytes());
	out.extend_from_slice(&entry_selector.to_be_bytes());
	out.extend_from_slice(&range_shift.to_be_bytes());

	let mut offset = header_size;
	let mut head_offset = None;

	for (tag, data) in &mut tables {
		if tag == b"head" && data.len() >= 12 {
			data[8..12].fill(0);
			head_offset = Some(offset);
		}
		let checksum = sfnt_checksum(data);
		out.extend_from_slice(tag);
		out.extend_from_slice(&checksum.to_be_bytes());
		out.extend_from_slice(&(offset as u32).to_be_bytes());
		out.extend_from_slice(&(data.len() as u32).to_be_bytes());
		offset += align4(data.len()).ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
	}

	for (_, data) in &tables {
		out.extend_from_slice(data);
		pad4(&mut out);
	}

	if let Some(h_off) = head_offset
		&& h_off + 12 <= out.len()
	{
		let adjustment = 0xb1b0_afbau32.wrapping_sub(sfnt_checksum(&out));
		out[h_off + 8..h_off + 12].copy_from_slice(&adjustment.to_be_bytes());
	}

	Ok(out)
}

/// Assembles an OpenType font collection (`ttcf`) sharing deduplicated tables.
fn assemble_ttc(
	faces: &[(u32, Vec<usize>)],
	all_tables: &[([u8; 4], Vec<u8>)],
) -> Result<Vec<u8>, FontDecodeError> {
	let num_fonts = faces.len();
	let ttc_header_size = 12 + num_fonts * 4;
	let mut face_offsets = Vec::with_capacity(num_fonts);
	let mut cursor = ttc_header_size;
	for (_, indices) in faces {
		face_offsets.push(cursor);
		cursor = cursor
			.checked_add(12 + indices.len() * 16)
			.ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
	}

	let mut table_offsets = Vec::with_capacity(all_tables.len());
	let mut table_checksums = Vec::with_capacity(all_tables.len());
	for (tag, data) in all_tables {
		table_offsets.push(cursor);
		let checksum = if tag == b"head" && data.len() >= 12 {
			let mut copy = data.clone();
			copy[8..12].fill(0);
			sfnt_checksum(&copy)
		} else {
			sfnt_checksum(data)
		};
		table_checksums.push(checksum);
		let padded = align4(data.len()).ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		cursor = cursor
			.checked_add(padded)
			.ok_or(FontDecodeError::TooLarge(MAX_DECOMPRESSED_BYTES))?;
		if cursor > MAX_DECOMPRESSED_BYTES {
			return Err(FontDecodeError::TooLarge(cursor));
		}
	}

	let mut out = Vec::with_capacity(cursor);
	out.extend_from_slice(b"ttcf");
	out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
	out.extend_from_slice(&(num_fonts as u32).to_be_bytes());
	for &off in &face_offsets {
		out.extend_from_slice(&(off as u32).to_be_bytes());
	}

	for (flavor, indices) in faces {
		let mut sorted: Vec<usize> = indices.clone();
		sorted.sort_by_key(|&idx| all_tables[idx].0);
		let num_tables = sorted.len() as u16;
		let (search_range, entry_selector, range_shift) = sfnt_search_params(num_tables);
		out.extend_from_slice(&flavor.to_be_bytes());
		out.extend_from_slice(&num_tables.to_be_bytes());
		out.extend_from_slice(&search_range.to_be_bytes());
		out.extend_from_slice(&entry_selector.to_be_bytes());
		out.extend_from_slice(&range_shift.to_be_bytes());
		for idx in sorted {
			let (tag, ref data) = all_tables[idx];
			out.extend_from_slice(&tag);
			out.extend_from_slice(&table_checksums[idx].to_be_bytes());
			out.extend_from_slice(&(table_offsets[idx] as u32).to_be_bytes());
			out.extend_from_slice(&(data.len() as u32).to_be_bytes());
		}
	}

	for (_, data) in all_tables {
		out.extend_from_slice(data);
		pad4(&mut out);
	}

	Ok(out)
}

// ------------------------------------------------------------ binary helpers

/// Bounds-checked big-endian reader over a byte slice.
struct Cursor<'a> {
	data: &'a [u8],
	pos:  usize,
}

impl<'a> Cursor<'a> {
	const fn new(data: &'a [u8]) -> Self {
		Self { data, pos: 0 }
	}

	fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], FontDecodeError> {
		let end = self
			.pos
			.checked_add(len)
			.ok_or(FontDecodeError::Truncated)?;
		let slice = self
			.data
			.get(self.pos..end)
			.ok_or(FontDecodeError::Truncated)?;
		self.pos = end;
		Ok(slice)
	}

	fn read_array<const N: usize>(&mut self) -> Result<[u8; N], FontDecodeError> {
		let slice = self.read_bytes(N)?;
		slice.try_into().map_err(|_| FontDecodeError::Truncated)
	}

	fn read_u8(&mut self) -> Result<u8, FontDecodeError> {
		Ok(self.read_array::<1>()?[0])
	}

	fn read_u16_be(&mut self) -> Result<u16, FontDecodeError> {
		Ok(u16::from_be_bytes(self.read_array::<2>()?))
	}

	fn read_i16_be(&mut self) -> Result<i16, FontDecodeError> {
		Ok(i16::from_be_bytes(self.read_array::<2>()?))
	}

	fn read_u32_be(&mut self) -> Result<u32, FontDecodeError> {
		Ok(u32::from_be_bytes(self.read_array::<4>()?))
	}

	/// Reads a WOFF2 `UIntBase128` (1..=5 bytes, rejecting leading zeros and
	/// 32-bit overflow).
	fn read_uint_base128(&mut self) -> Result<u32, FontDecodeError> {
		let mut accum = 0u32;
		for i in 0..5 {
			let b = self.read_u8()?;
			if i == 0 && b == 0x80 {
				return Err(FontDecodeError::InvalidHeader("UIntBase128 leading zero"));
			}
			if (accum & 0xfe00_0000) != 0 {
				return Err(FontDecodeError::InvalidHeader("UIntBase128 overflow"));
			}
			accum = (accum << 7) | u32::from(b & 0x7f);
			if (b & 0x80) == 0 {
				return Ok(accum);
			}
		}
		Err(FontDecodeError::InvalidHeader("UIntBase128 exceeds 5 bytes"))
	}

	/// Reads a WOFF2 `255UInt16`.
	fn read_255uint16(&mut self) -> Result<u16, FontDecodeError> {
		let code = self.read_u8()?;
		match code {
			253 => self.read_u16_be(),
			255 => Ok(u16::from(self.read_u8()?) + 253),
			254 => Ok(u16::from(self.read_u8()?) + 506),
			v => Ok(u16::from(v)),
		}
	}
}

fn read_u16_be(bytes: &[u8], at: usize) -> Result<u16, FontDecodeError> {
	let slice = bytes.get(at..at + 2).ok_or(FontDecodeError::Truncated)?;
	Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(bytes: &[u8], at: usize) -> Result<u32, FontDecodeError> {
	let slice = bytes.get(at..at + 4).ok_or(FontDecodeError::Truncated)?;
	Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

const fn align4(n: usize) -> Option<usize> {
	let rem = n & 3;
	if rem == 0 {
		Some(n)
	} else {
		n.checked_add(4 - rem)
	}
}

fn pad4(buf: &mut Vec<u8>) {
	let rem = buf.len() & 3;
	if rem != 0 {
		buf.resize(buf.len() + (4 - rem), 0);
	}
}

const fn clamp_i16(v: i32) -> i16 {
	if v < i16::MIN as i32 {
		i16::MIN
	} else if v > i16::MAX as i32 {
		i16::MAX
	} else {
		v as i16
	}
}

#[cfg(test)]
pub(crate) mod test_util {
	use std::io::Write as _;

	use super::*;

	/// Packs a valid SFNT byte slice into a WOFF 1.0 container (zlib-compressing
	/// tables whenever compression shrinks them).
	pub fn pack_woff1(sfnt: &[u8]) -> Vec<u8> {
		let flavor = u32::from_be_bytes(sfnt[0..4].try_into().unwrap());
		let num_tables = u16::from_be_bytes(sfnt[4..6].try_into().unwrap()) as usize;

		let mut entries = Vec::with_capacity(num_tables);
		let mut body = Vec::new();
		let data_start = 44 + num_tables * 20;

		for i in 0..num_tables {
			let rec = 12 + i * 16;
			let tag: [u8; 4] = sfnt[rec..rec + 4].try_into().unwrap();
			let checksum = u32::from_be_bytes(sfnt[rec + 4..rec + 8].try_into().unwrap());
			let offset = u32::from_be_bytes(sfnt[rec + 8..rec + 12].try_into().unwrap()) as usize;
			let length = u32::from_be_bytes(sfnt[rec + 12..rec + 16].try_into().unwrap()) as usize;
			let raw = &sfnt[offset..offset + length];

			let compressed = miniz_oxide::deflate::compress_to_vec_zlib(raw, 6);
			let payload = if compressed.len() < raw.len() {
				compressed
			} else {
				raw.to_vec()
			};
			let woff_off = (data_start + body.len()) as u32;
			let comp_len = payload.len() as u32;
			body.extend_from_slice(&payload);
			pad4(&mut body);
			entries.push((tag, woff_off, comp_len, length as u32, checksum));
		}

		let total_len = (data_start + body.len()) as u32;
		let mut out = Vec::with_capacity(total_len as usize);
		out.extend_from_slice(b"wOFF");
		out.extend_from_slice(&flavor.to_be_bytes());
		out.extend_from_slice(&total_len.to_be_bytes());
		out.extend_from_slice(&(num_tables as u16).to_be_bytes());
		out.extend_from_slice(&0u16.to_be_bytes()); // reserved
		out.extend_from_slice(&(sfnt.len() as u32).to_be_bytes());
		out.extend_from_slice(&1u16.to_be_bytes()); // major
		out.extend_from_slice(&0u16.to_be_bytes()); // minor
		out.extend_from_slice(&[0u8; 20]); // meta + priv
		for (tag, off, comp, orig, chk) in entries {
			out.extend_from_slice(&tag);
			out.extend_from_slice(&off.to_be_bytes());
			out.extend_from_slice(&comp.to_be_bytes());
			out.extend_from_slice(&orig.to_be_bytes());
			out.extend_from_slice(&chk.to_be_bytes());
		}
		out.extend_from_slice(&body);
		out
	}

	/// Encodes a `u32` as WOFF2 `UIntBase128`.
	fn write_uint_base128(out: &mut Vec<u8>, mut val: u32) {
		let mut buf = [0u8; 5];
		let mut len = 0;
		loop {
			buf[len] = (val & 0x7f) as u8;
			val >>= 7;
			len += 1;
			if val == 0 {
				break;
			}
		}
		for i in (0..len).rev() {
			let b = buf[i] | if i > 0 { 0x80 } else { 0 };
			out.push(b);
		}
	}

	/// Packs a valid SFNT byte slice into a WOFF 2.0 container (with null
	/// transforms on `glyf`/`loca`, or optionally with a synthetic transformed
	/// `glyf`/`loca` stream for tests).
	pub fn pack_woff2_untransformed(sfnt: &[u8]) -> Vec<u8> {
		let flavor = u32::from_be_bytes(sfnt[0..4].try_into().unwrap());
		let num_tables = u16::from_be_bytes(sfnt[4..6].try_into().unwrap()) as usize;

		let mut dir = Vec::new();
		let mut stream = Vec::new();

		for i in 0..num_tables {
			let rec = 12 + i * 16;
			let tag: [u8; 4] = sfnt[rec..rec + 4].try_into().unwrap();
			let offset = u32::from_be_bytes(sfnt[rec + 8..rec + 12].try_into().unwrap()) as usize;
			let length = u32::from_be_bytes(sfnt[rec + 12..rec + 16].try_into().unwrap()) as usize;
			let raw = &sfnt[offset..offset + length];

			let known = WOFF2_KNOWN_TAGS.iter().position(|t| t == &tag);
			let transform_ver: u8 = if &tag == b"glyf" || &tag == b"loca" {
				3
			} else {
				0
			};
			let flags = (transform_ver << 6) | (known.unwrap_or(63) as u8);
			dir.push(flags);
			if known.is_none() {
				dir.extend_from_slice(&tag);
			}
			write_uint_base128(&mut dir, length as u32);
			stream.extend_from_slice(raw);
		}

		let mut compressed = Vec::new();
		{
			let mut enc = brotli::CompressorWriter::new(&mut compressed, 4096, 4, 22);
			enc.write_all(&stream).unwrap();
		}

		let total_len = (48 + dir.len() + compressed.len()) as u32;
		let mut out = Vec::with_capacity(total_len as usize);
		out.extend_from_slice(b"wOF2");
		out.extend_from_slice(&flavor.to_be_bytes());
		out.extend_from_slice(&total_len.to_be_bytes());
		out.extend_from_slice(&(num_tables as u16).to_be_bytes());
		out.extend_from_slice(&0u16.to_be_bytes());
		out.extend_from_slice(&(sfnt.len() as u32).to_be_bytes());
		out.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
		out.extend_from_slice(&1u16.to_be_bytes());
		out.extend_from_slice(&0u16.to_be_bytes());
		out.extend_from_slice(&[0u8; 20]);
		out.extend_from_slice(&dir);
		out.extend_from_slice(&compressed);
		out
	}

	/// Builds a minimal WOFF2 container with transformed `glyf`, `loca`, and
	/// `hmtx` tables containing 2 glyphs (`.notdef` empty + glyph 1 simple
	/// triangle) so tests exercise full WOFF2 glyf/loca/hmtx reconstruction.
	pub fn synthetic_transformed_woff2() -> Vec<u8> {
		// Build minimal SFNT tables: head, hhea, maxp, name, cmap, post, glyf,
		// loca, hmtx.
		let mut head = vec![0u8; 54];
		head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // major/minor
		head[12..16].copy_from_slice(&0x5f0f_3cf5u32.to_be_bytes()); // magicNumber
		head[18..20].copy_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
		head[36..38].copy_from_slice(&100i16.to_be_bytes()); // xMin
		head[38..40].copy_from_slice(&0i16.to_be_bytes()); // yMin
		head[40..42].copy_from_slice(&600i16.to_be_bytes()); // xMax
		head[42..44].copy_from_slice(&700i16.to_be_bytes()); // yMax
		head[50..52].copy_from_slice(&0i16.to_be_bytes()); // indexToLocFormat = short

		let mut hhea = vec![0u8; 36];
		hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
		hhea[4..6].copy_from_slice(&800i16.to_be_bytes()); // ascender
		hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes()); // descender
		hhea[34..36].copy_from_slice(&2u16.to_be_bytes()); // numberOfHMetrics

		let mut maxp = vec![0u8; 32];
		maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
		maxp[4..6].copy_from_slice(&2u16.to_be_bytes()); // numGlyphs = 2

		let mut post = vec![0u8; 32];
		post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

		// Minimal cmap format 4 mapping 'A' (0x41) -> glyph 1.
		let mut cmap = Vec::new();
		cmap.extend_from_slice(&0u16.to_be_bytes()); // version
		cmap.extend_from_slice(&1u16.to_be_bytes()); // numTables
		cmap.extend_from_slice(&3u16.to_be_bytes()); // platformID = Windows
		cmap.extend_from_slice(&1u16.to_be_bytes()); // encodingID = Unicode BMP
		cmap.extend_from_slice(&12u32.to_be_bytes()); // offset
		// Format 4 subtable (2 segments: 'A'..'A' and 0xFFFF..0xFFFF)
		cmap.extend_from_slice(&4u16.to_be_bytes()); // format
		cmap.extend_from_slice(&32u16.to_be_bytes()); // length
		cmap.extend_from_slice(&0u16.to_be_bytes()); // language
		cmap.extend_from_slice(&4u16.to_be_bytes()); // segCountX2 = 4
		cmap.extend_from_slice(&4u16.to_be_bytes()); // searchRange
		cmap.extend_from_slice(&1u16.to_be_bytes()); // entrySelector
		cmap.extend_from_slice(&0u16.to_be_bytes()); // rangeShift
		cmap.extend_from_slice(&[0x00, 0x41, 0xff, 0xff]); // endCode
		cmap.extend_from_slice(&0u16.to_be_bytes()); // reservedPad
		cmap.extend_from_slice(&[0x00, 0x41, 0xff, 0xff]); // startCode
		// idDelta: 0x41 + (-0x40) = 1, 0xFFFF + 1 = 0
		cmap.extend_from_slice(&(-0x40i16).to_be_bytes());
		cmap.extend_from_slice(&1i16.to_be_bytes());
		cmap.extend_from_slice(&[0, 0, 0, 0]); // idRangeOffset

		// Minimal name table with Family = "SynthWoff2".
		let family_utf16: Vec<u8> = "SynthWoff2"
			.encode_utf16()
			.flat_map(u16::to_be_bytes)
			.collect();
		let mut name = Vec::new();
		name.extend_from_slice(&0u16.to_be_bytes()); // format
		name.extend_from_slice(&1u16.to_be_bytes()); // count
		name.extend_from_slice(&18u16.to_be_bytes()); // stringOffset = 6 + 12
		name.extend_from_slice(&3u16.to_be_bytes()); // platformID
		name.extend_from_slice(&1u16.to_be_bytes()); // encodingID
		name.extend_from_slice(&0x0409u16.to_be_bytes()); // en-US
		name.extend_from_slice(&1u16.to_be_bytes()); // nameID = Family
		name.extend_from_slice(&(family_utf16.len() as u16).to_be_bytes());
		name.extend_from_slice(&0u16.to_be_bytes()); // offset
		name.extend_from_slice(&family_utf16);

		// Transformed glyf stream:
		// Glyph 0: empty (n_contours = 0)
		// Glyph 1: 1 contour, 3 on-curve points: (100, 0) -> (350, 700) -> (600,
		// 0)
		let mut n_contour = Vec::new();
		n_contour.extend_from_slice(&0i16.to_be_bytes());
		n_contour.extend_from_slice(&1i16.to_be_bytes());
		let n_points = vec![3u8]; // 255UInt16(3)
		// Triplets:
		// pt0: dx=+100, dy=0 -> code 11 (10 + 1, dy=0, dx=+b), on_curve (bit 7 =
		// 0), b=100 pt1: dx=+250, dy=+700 -> code 84 + 0*12 + 2*4 + 3 = 95 (dx in
		// 1..256, dy in 513..768, +,+), b0=249, b1=187 pt2: dx=+250, dy=-700 ->
		// code 84 + 0*12 + 2*4 + 1 = 93 (dx in 1..256, dy in 513..768, +,-),
		// b0=249, b1=187
		let flags = vec![11u8, 95u8, 93u8];
		let glyph_stream = vec![
			100u8, // pt0
			249u8, 187u8, // pt1
			249u8, 187u8, // pt2
			0u8,   // inst_len = 0
		];
		let bbox_stream = vec![0u8; 4]; // 4-byte bitmap, all 0 (implicit bbox)
		let mut x_glyf = Vec::new();
		x_glyf.extend_from_slice(&0u16.to_be_bytes()); // reserved
		x_glyf.extend_from_slice(&0u16.to_be_bytes()); // optionFlags
		x_glyf.extend_from_slice(&2u16.to_be_bytes()); // numGlyphs
		x_glyf.extend_from_slice(&0u16.to_be_bytes()); // indexFormat = short
		x_glyf.extend_from_slice(&(n_contour.len() as u32).to_be_bytes());
		x_glyf.extend_from_slice(&(n_points.len() as u32).to_be_bytes());
		x_glyf.extend_from_slice(&(flags.len() as u32).to_be_bytes());
		x_glyf.extend_from_slice(&(glyph_stream.len() as u32).to_be_bytes());
		x_glyf.extend_from_slice(&0u32.to_be_bytes()); // composite
		x_glyf.extend_from_slice(&(bbox_stream.len() as u32).to_be_bytes());
		x_glyf.extend_from_slice(&0u32.to_be_bytes()); // instructions
		x_glyf.extend_from_slice(&n_contour);
		x_glyf.extend_from_slice(&n_points);
		x_glyf.extend_from_slice(&flags);
		x_glyf.extend_from_slice(&glyph_stream);
		x_glyf.extend_from_slice(&bbox_stream);

		// Transformed hmtx stream (flags = 0x01: proportional lsb omitted ->
		// derived from glyf xMin!).
		let mut x_hmtx = Vec::new();
		x_hmtx.push(0x01);
		x_hmtx.extend_from_slice(&500u16.to_be_bytes()); // advance 0
		x_hmtx.extend_from_slice(&700u16.to_be_bytes()); // advance 1

		type SyntheticTable<'a> = ([u8; 4], u8, bool, u32, &'a [u8]);
		let entries: &[SyntheticTable<'_>] = &[
			(*b"cmap", 0, false, cmap.len() as u32, &cmap),
			(*b"glyf", 0, true, 64, &x_glyf),
			(*b"head", 0, false, head.len() as u32, &head),
			(*b"hhea", 0, false, hhea.len() as u32, &hhea),
			(*b"hmtx", 1, true, 8, &x_hmtx),
			(*b"loca", 0, true, 6, &[]),
			(*b"maxp", 0, false, maxp.len() as u32, &maxp),
			(*b"name", 0, false, name.len() as u32, &name),
			(*b"post", 0, false, post.len() as u32, &post),
		];

		let mut dir = Vec::new();
		let mut stream = Vec::new();
		for &(tag, tver, transformed, orig_len, payload) in entries {
			let known = WOFF2_KNOWN_TAGS.iter().position(|t| t == &tag).unwrap() as u8;
			dir.push((tver << 6) | known);
			write_uint_base128(&mut dir, orig_len);
			if transformed {
				write_uint_base128(&mut dir, payload.len() as u32);
			}
			stream.extend_from_slice(payload);
		}

		let mut compressed = Vec::new();
		{
			let mut enc = brotli::CompressorWriter::new(&mut compressed, 4096, 4, 22);
			enc.write_all(&stream).unwrap();
		}

		let total_len = (48 + dir.len() + compressed.len()) as u32;
		let mut out = Vec::with_capacity(total_len as usize);
		out.extend_from_slice(b"wOF2");
		out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
		out.extend_from_slice(&total_len.to_be_bytes());
		out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
		out.extend_from_slice(&0u16.to_be_bytes());
		out.extend_from_slice(&4096u32.to_be_bytes());
		out.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
		out.extend_from_slice(&1u16.to_be_bytes());
		out.extend_from_slice(&0u16.to_be_bytes());
		out.extend_from_slice(&[0u8; 20]);
		out.extend_from_slice(&dir);
		out.extend_from_slice(&compressed);
		out
	}

	/// Builds a minimal 2-face TrueType collection (`ttcf`) from two SFNT byte
	/// slices by wrapping both faces with distinct offsets.
	pub fn pack_ttc(sfnt_a: &[u8], sfnt_b: &[u8]) -> Vec<u8> {
		let faces = [sfnt_a, sfnt_b];
		let mut parsed = Vec::new();
		for sfnt in faces {
			let flavor = u32::from_be_bytes(sfnt[0..4].try_into().unwrap());
			let num_tables = u16::from_be_bytes(sfnt[4..6].try_into().unwrap()) as usize;
			let mut tables = Vec::with_capacity(num_tables);
			for i in 0..num_tables {
				let rec = 12 + i * 16;
				let tag: [u8; 4] = sfnt[rec..rec + 4].try_into().unwrap();
				let offset = u32::from_be_bytes(sfnt[rec + 8..rec + 12].try_into().unwrap()) as usize;
				let length = u32::from_be_bytes(sfnt[rec + 12..rec + 16].try_into().unwrap()) as usize;
				tables.push((tag, sfnt[offset..offset + length].to_vec()));
			}
			parsed.push((flavor, tables));
		}

		let mut all_tables = Vec::new();
		let mut face_groups = Vec::new();
		for (flavor, tables) in parsed {
			let start = all_tables.len();
			let count = tables.len();
			all_tables.extend(tables);
			face_groups.push((flavor, (start..start + count).collect()));
		}
		assemble_ttc(&face_groups, &all_tables).unwrap()
	}
}
