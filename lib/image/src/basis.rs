//! Basis Universal: the `.basis` container and the two codecs KTX2 files
//! share with it, UASTC LDR 4×4 ([`uastc`]) and ETC1S/BasisLZ
//! ([`ktx2_etc1s`]).
//!
//! A `.basis` file is a 77-byte header (signature `sB`, versions 0x10 to
//! 0x13, a CRC-16 of its own fields, which [`sniff`] checks), slice
//! descriptors and the slices' data. [`decode`] reads the first image's
//! largest mip level: an ETC1S color slice (plus the alpha slice after it
//! when the file has alpha), a UASTC LDR 4×4 slice, or plain ASTC LDR
//! blocks, cropped to the slice's original size and flipped back upright
//! when the encoder flipped it. ASTC blocks decode exactly as stored: the
//! reference transcoder's optional deblocking filter for footprints of 80
//! texels or more is a post-process, not applied here. The data CRC is not
//! checked. Files using an external (global) ETC1S codebook, and the HDR,
//! XUASTC and XUBC7 formats newer encoders write, are reported as
//! unsupported.

mod etc1s;
mod uastc;

pub use etc1s::ktx2_etc1s;
use aiden_color::Rgba8;
pub use uastc::uastc;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits,
	decode::admit,
	info::still,
	malformed,
	texture::{self, Block},
};

/// Header bytes.
const HEADER: usize = 77;
/// Slice descriptor bytes.
const SLICE: usize = 23;
/// The largest width or height the format allows.
const MAX_SIDE: usize = 16384;
/// Header flag: ETC1S data (set exactly when the format is ETC1S).
const FLAG_ETC1S: usize = 1;
/// Header flag: the encoder flipped the images vertically.
const FLAG_Y_FLIPPED: usize = 2;
/// Header flag: the images have alpha (ETC1S: every color slice is followed
/// by an alpha slice).
const FLAG_ALPHA: usize = 4;
/// Header flag: ETC1S codebooks live in another file.
const FLAG_GLOBAL_CODEBOOK: usize = 8;
/// Header flag: the texels are sRGB.
const FLAG_SRGB: usize = 16;
/// Slice flag: the slice holds alpha.
const SLICE_ALPHA: usize = 1;

/// The `.basis` texture formats this module decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Codec {
	/// ETC1S, supercompressed with the file's codebooks.
	Etc1s,
	/// UASTC LDR 4×4 blocks.
	Uastc,
	/// Plain ASTC LDR blocks of a footprint.
	Astc { width: u8, height: u8 },
}

impl Codec {
	/// The codec of header texture format `format`.
	fn new(format: usize) -> Result<Self, Error> {
		/// The footprints of formats 19 to 32 (plain ASTC LDR).
		const ASTC: [(u8, u8); 14] = [
			(4, 4),
			(5, 4),
			(5, 5),
			(6, 5),
			(6, 6),
			(8, 5),
			(8, 6),
			(10, 5),
			(10, 6),
			(8, 8),
			(10, 8),
			(10, 10),
			(12, 10),
			(12, 12),
		];
		match format {
			0 => Ok(Self::Etc1s),
			1 => Ok(Self::Uastc),
			19..=32 => {
				let (width, height) = ASTC[format - 19];
				Ok(Self::Astc { width, height })
			},
			2 => Err(malformed(aiden_i18n::tr!("error.uastc_hdr_4_4_basis_files_are_not"))),
			3 | 4 => Err(malformed(aiden_i18n::tr!("error.astc_hdr_6_6_basis_files_are_not"))),
			5..=18 => Err(malformed(aiden_i18n::tr!("error.xuastc_basis_files_are_not_supported"))),
			33 => Err(malformed(aiden_i18n::tr!("error.xubc7_basis_files_are_not_supported"))),
			_ => Err(malformed(aiden_i18n::tr!(
				"error.unknown_basis_texture_format",
				format = format.to_string()
			))),
		}
	}

	/// The texels one block covers.
	fn footprint(self) -> (usize, usize) {
		match self {
			Self::Etc1s | Self::Uastc => (4, 4),
			Self::Astc { width, height } => (usize::from(width), usize::from(height)),
		}
	}
}

/// The little-endian unsigned integer of `n` bytes at `at`.
fn uint(bytes: &[u8], at: usize, n: usize) -> Option<usize> {
	let field = bytes.get(at..at.checked_add(n)?)?;
	Some(
		field
			.iter()
			.rev()
			.fold(0, |value, &byte| value << 8 | usize::from(byte)),
	)
}

/// The CRC-16 (CCITT polynomial, inverted) the format uses.
fn crc16(data: &[u8]) -> u16 {
	let mut crc = !0u16;
	for &byte in data {
		let q = u16::from(byte) ^ (crc >> 8);
		let k = (q >> 4) ^ q;
		crc = (crc << 8) ^ k ^ (k << 5) ^ (k << 12);
	}
	!crc
}

/// Whether `bytes` start with a `.basis` header: the signature, a known
/// version, the header size and a matching header CRC.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= HEADER
		&& bytes.starts_with(b"sB")
		&& matches!(uint(bytes, 2, 2), Some(0x10..=0x13))
		&& uint(bytes, 4, 2) == Some(HEADER)
		&& uint(bytes, 6, 2) == Some(usize::from(crc16(&bytes[8..HEADER])))
}

/// One slice descriptor.
#[derive(Clone, Copy, Debug)]
struct Slice {
	/// Slice flags.
	flags:  usize,
	/// The image's width before padding to whole blocks.
	width:  usize,
	/// The image's height before padding to whole blocks.
	height: usize,
	/// Blocks across.
	across: usize,
	/// Blocks down.
	down:   usize,
	/// Where the slice's data starts in the file.
	offset: usize,
	/// The slice's data length.
	len:    usize,
}

impl Slice {
	/// The slice's data, within `bytes`.
	fn data(self, bytes: &[u8]) -> Result<&[u8], Error> {
		self
			.offset
			.checked_add(self.len)
			.and_then(|end| bytes.get(self.offset..end))
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.basis_slice_data_is_truncated")))
	}
}

/// What [`decode`] and [`info`] need from a file's headers.
struct File {
	/// The texture format.
	codec: Codec,
	/// Header flags.
	flags: usize,
	/// The first image's largest mip level.
	color: Slice,
	/// Its ETC1S alpha slice.
	alpha: Option<Slice>,
}

/// Reads and checks the header and the slice descriptors of the first
/// image's largest mip level.
fn read(bytes: &[u8]) -> Result<File, Error> {
	if !sniff(bytes) {
		return Err(malformed(aiden_i18n::tr!("error.not_a_basis_file")));
	}
	let short = || malformed(aiden_i18n::tr!("error.truncated_basis_header"));
	let field = |at: usize, n: usize| uint(bytes, at, n).ok_or_else(short);
	let data_size = field(8, 4)?;
	if bytes.len() - HEADER < data_size {
		return Err(malformed(aiden_i18n::tr!("error.basis_file_is_truncated")));
	}
	let (slices, images) = (field(14, 3)?, field(17, 3)?);
	if slices == 0 || images == 0 || images > slices {
		return Err(malformed(aiden_i18n::tr!("error.basis_file_has_no_images")));
	}
	let codec = Codec::new(field(20, 1)?)?;
	let flags = field(21, 2)?;
	if (codec == Codec::Etc1s) != (flags & FLAG_ETC1S != 0) {
		return Err(malformed(aiden_i18n::tr!("error.basis_header_flags_contradict_its_format")));
	}
	let descs = field(65, 4)?;
	let slice = |index: usize| -> Result<Slice, Error> {
		let at = descs.checked_add(index * SLICE).ok_or_else(short)?;
		let get = |offset: usize, n: usize| {
			uint(bytes, at + offset, n)
				.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_basis_slice_table")))
		};
		Ok(Slice {
			flags:  get(4, 1)?,
			width:  get(5, 2)?,
			height: get(7, 2)?,
			across: get(9, 2)?,
			down:   get(11, 2)?,
			offset: get(13, 4)?,
			len:    get(17, 4)?,
		})
	};
	// The first slice of image 0, level 0.
	let index = (0..slices)
		.find(|&index| {
			let at = descs.saturating_add(index * SLICE);
			uint(bytes, at, 3) == Some(0) && uint(bytes, at + 3, 1) == Some(0)
		})
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.basis_file_lacks_its_first_image")))?;
	let color = slice(index)?;
	let (bw, bh) = codec.footprint();
	if !(1..=MAX_SIDE).contains(&color.width)
		|| !(1..=MAX_SIDE).contains(&color.height)
		|| color.across != color.width.div_ceil(bw)
		|| color.down != color.height.div_ceil(bh)
	{
		return Err(malformed(aiden_i18n::tr!("error.invalid_basis_slice_size")));
	}
	let alpha = if codec == Codec::Etc1s && flags & FLAG_ALPHA != 0 {
		if index + 1 >= slices {
			return Err(malformed(aiden_i18n::tr!("error.basis_alpha_slice_is_missing")));
		}
		let alpha = slice(index + 1)?;
		if color.flags & SLICE_ALPHA != 0
			|| alpha.flags & SLICE_ALPHA == 0
			|| (alpha.across, alpha.down) != (color.across, color.down)
		{
			return Err(malformed(aiden_i18n::tr!("error.basis_alpha_slice_is_missing")));
		}
		Some(alpha)
	} else {
		None
	};
	Ok(File { codec, flags, color, alpha })
}

/// Decodes the first image's largest mip level of a `.basis` file.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let file = read(bytes)?;
	let (width, height) = admit(file.color.width, file.color.height, limits)?;
	let (w, h) = (file.color.width, file.color.height);
	let mut pixels = match file.codec {
		Codec::Etc1s => {
			if file.flags & FLAG_GLOBAL_CODEBOOK != 0 {
				return Err(malformed(aiden_i18n::tr!(
					"error.basis_files_with_global_codebooks_are_not_supported"
				)));
			}
			let section = |at: usize, len_bytes: usize| -> Result<&[u8], Error> {
				let field = |at: usize, n: usize| {
					uint(bytes, at, n)
						.ok_or_else(|| malformed(aiden_i18n::tr!("error.truncated_basis_header")))
				};
				let (offset, len) = (field(at, 4)?, field(at + 4, len_bytes)?);
				offset
					.checked_add(len)
					.and_then(|end| bytes.get(offset..end))
					.ok_or_else(|| malformed(aiden_i18n::tr!("error.basis_codebook_is_truncated")))
			};
			let codebooks = etc1s::Codebooks::new(
				uint(bytes, 39, 2).unwrap_or(0),
				section(41, 3)?,
				uint(bytes, 48, 2).unwrap_or(0),
				section(50, 3)?,
				section(57, 4)?,
			)?;
			let blocks = (file.color.across, file.color.down);
			let mut pixels = vec![Rgba8::TRANSPARENT; w * h];
			codebooks.slice(file.color.data(bytes)?, blocks, w, false, &mut pixels)?;
			if let Some(alpha) = file.alpha {
				codebooks.slice(alpha.data(bytes)?, blocks, w, true, &mut pixels)?;
			}
			pixels
		},
		Codec::Uastc => texture::blocks(Block::Uastc, width, height, file.color.data(bytes)?)?,
		Codec::Astc { width: bw, height: bh } => {
			let block = Block::Astc { width: bw, height: bh, srgb: file.flags & FLAG_SRGB != 0 };
			texture::blocks(block, width, height, file.color.data(bytes)?)?
		},
	};
	if file.flags & FLAG_Y_FLIPPED != 0 {
		let rows = pixels.as_mut_slice();
		for y in 0..h / 2 {
			let (top, bottom) = rows.split_at_mut((h - 1 - y) * w);
			top[y * w..(y + 1) * w].swap_with_slice(&mut bottom[..w]);
		}
	}
	Ok(Bitmap { width, height, pixels })
}

/// Reads a `.basis` file's first image's size and whether it has alpha.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let file = read(bytes)?;
	let alpha = match file.codec {
		Codec::Etc1s => file.alpha.is_some(),
		Codec::Uastc | Codec::Astc { .. } => file.color.flags & SLICE_ALPHA != 0,
	};
	let color = if alpha {
		ColorType::Rgba
	} else {
		ColorType::Rgb
	};
	let (width, height) = (u32::try_from(file.color.width), u32::try_from(file.color.height));
	let (Ok(width), Ok(height)) = (width, height) else {
		return Err(Error::TooLarge);
	};
	Ok(still(Format::Basis, width, height, 8, color))
}

#[cfg(test)]
mod tests;
