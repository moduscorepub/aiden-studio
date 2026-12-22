//! Samples encoded by `basisu` 2.50 (from generated test images), each
//! with the RGBA image `basisu_transcoder.cpp` transcodes it to (as a PNG).

use super::*;

/// ETC1S with alpha slices and mipmaps, 46×30.
const ETC1S: &[u8] = include_bytes!("etc1s.basis");
/// [`ETC1S`] as the reference transcoder decodes it.
const ETC1S_PNG: &[u8] = include_bytes!("etc1s_basis.png");
/// Opaque grayscale ETC1S (a grayscale endpoint codebook), 46×30.
const GRAY: &[u8] = include_bytes!("etc1s_gray.basis");
/// [`GRAY`] as the reference transcoder decodes it.
const GRAY_PNG: &[u8] = include_bytes!("etc1s_gray_basis.png");
/// The image of [`ETC1S`] as KTX2 with `BasisLZ` supercompression.
const KTX2: &[u8] = include_bytes!("etc1s.ktx2");
/// [`KTX2`] as the reference transcoder decodes it.
const KTX2_PNG: &[u8] = include_bytes!("etc1s_ktx2.png");
/// UASTC LDR 4×4 with alpha, 13×9.
const UASTC: &[u8] = include_bytes!("uastc.basis");
/// [`UASTC`] as the reference transcoder decodes it.
const UASTC_PNG: &[u8] = include_bytes!("uastc_basis.png");
/// The image of [`UASTC`] encoded flipped (the y-flipped header flag).
const FLIPPED: &[u8] = include_bytes!("uastc_flip.basis");
/// [`FLIPPED`] as the reference transcoder decodes it, flipped upright.
const FLIPPED_PNG: &[u8] = include_bytes!("uastc_flip_basis.png");
/// Plain ASTC LDR 6×6 blocks (sRGB), 13×9.
const ASTC: &[u8] = include_bytes!("astc.basis");
/// [`ASTC`] as the reference transcoder decodes it.
const ASTC_PNG: &[u8] = include_bytes!("astc_basis.png");

fn png(bytes: &[u8]) -> Bitmap {
	crate::decode(Format::Png, bytes, Limits::NONE).unwrap()
}

fn assert_same(actual: &Bitmap, expected: &Bitmap) {
	assert_eq!((actual.width, actual.height), (expected.width, expected.height));
	for (index, (a, e)) in actual.pixels.iter().zip(&expected.pixels).enumerate() {
		let (x, y) = (index % actual.width as usize, index / actual.width as usize);
		assert_eq!(a, e, "pixel ({x}, {y})");
	}
}

/// `bytes` with the header CRC recomputed after `edit`.
fn patched(bytes: &[u8], edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
	let mut bytes = bytes.to_vec();
	edit(&mut bytes);
	let crc = crc16(&bytes[8..HEADER]);
	bytes[6..8].copy_from_slice(&crc.to_le_bytes());
	bytes
}

/// The supercompression global data and level 0 of a KTX2 file.
fn ktx2_parts(bytes: &[u8]) -> (&[u8], &[u8]) {
	let u64_at = |at: usize| {
		usize::try_from(u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())).unwrap()
	};
	let (sgd, sgd_len) = (u64_at(64), u64_at(72));
	let (level, level_len) = (u64_at(80), u64_at(88));
	(&bytes[sgd..sgd + sgd_len], &bytes[level..level + level_len])
}

#[test]
fn etc1s_with_alpha_matches_the_reference_transcoder() {
	assert!(sniff(ETC1S));
	let bitmap = decode(ETC1S, Limits::NONE).unwrap();
	assert_same(&bitmap, &png(ETC1S_PNG));
	// The source fades to transparent towards the right.
	assert!(bitmap.pixels.iter().any(|px| px.a() < 128));
}

#[test]
fn grayscale_etc1s_matches_the_reference_transcoder() {
	let bitmap = decode(GRAY, Limits::NONE).unwrap();
	assert_same(&bitmap, &png(GRAY_PNG));
	assert!(
		bitmap
			.pixels
			.iter()
			.all(|px| px.0[0] == px.0[1] && px.0[1] == px.0[2])
	);
	assert!(bitmap.pixels.iter().all(|px| px.a() == 255));
}

#[test]
fn ktx2_basislz_matches_the_reference_transcoder() {
	let (global, level) = ktx2_parts(KTX2);
	let pixels = ktx2_etc1s(global, level, 46, 30).unwrap();
	assert_same(&Bitmap { width: 46, height: 30, pixels }, &png(KTX2_PNG));
}

#[test]
fn uastc_matches_the_reference_transcoder() {
	let bitmap = decode(UASTC, Limits::NONE).unwrap();
	assert_same(&bitmap, &png(UASTC_PNG));
}

#[test]
fn plain_astc_matches_the_reference_transcoder() {
	assert_eq!(uint(ASTC, 20, 1), Some(23));
	let bitmap = decode(ASTC, Limits::NONE).unwrap();
	assert_same(&bitmap, &png(ASTC_PNG));
}

#[test]
fn y_flipped_files_come_out_upright() {
	assert_eq!(uint(FLIPPED, 21, 2).map(|flags| flags & FLAG_Y_FLIPPED), Some(FLAG_Y_FLIPPED));
	assert_same(&decode(FLIPPED, Limits::NONE).unwrap(), &png(FLIPPED_PNG));
	// The flipped encoding of the same image decodes to about the upright
	// picture, far from its mirror image.
	let (upright, flipped) = (png(UASTC_PNG), decode(FLIPPED, Limits::NONE).unwrap());
	let distance = |rows: &mut dyn Iterator<Item = &[Rgba8; 13]>| -> u32 {
		upright
			.pixels
			.as_chunks::<13>()
			.0
			.iter()
			.zip(rows)
			.flat_map(|(a, b)| a.iter().zip(b))
			.flat_map(|(a, b)| a.0.iter().zip(b.0).map(|(&a, b)| u32::from(a.abs_diff(b))))
			.sum()
	};
	let same = distance(&mut flipped.pixels.as_chunks::<13>().0.iter());
	let mirrored = distance(&mut flipped.pixels.as_chunks::<13>().0.iter().rev());
	assert!(same * 4 < mirrored, "{same} vs {mirrored}");
}

#[test]
fn info_reads_the_first_image() {
	let info = info(ETC1S).unwrap();
	assert_eq!((info.format, info.width, info.height), (Format::Basis, 46, 30));
	assert_eq!((info.depth, info.color), (8, ColorType::Rgba));
	assert_eq!(super::info(GRAY).unwrap().color, ColorType::Rgb);
	let info = super::info(UASTC).unwrap();
	assert_eq!((info.width, info.height, info.color), (13, 9, ColorType::Rgba));
}

#[test]
fn limits_are_checked_before_decoding() {
	let limits = Limits { side: 45, pixels: u64::MAX };
	assert_eq!(decode(ETC1S, limits), Err(Error::TooLarge));
	let limits = Limits { side: 64, pixels: 46 * 30 - 1 };
	assert_eq!(decode(UASTC, limits).map(|_| ()), Ok(()));
	assert_eq!(decode(ETC1S, limits), Err(Error::TooLarge));
}

#[test]
fn sniff_needs_a_valid_header() {
	assert!(sniff(UASTC));
	let mut junk = UASTC.to_vec();
	junk[30] ^= 1;
	assert!(!sniff(&junk));
	assert!(decode(&junk, Limits::NONE).is_err());
	assert!(!sniff(&patched(UASTC, |b| b[2] = 0x14)));
	assert!(!sniff(b"sB"));
	assert!(!sniff(&[]));
}

#[test]
fn unsupported_formats_are_errors() {
	for (format, message) in [(2, "UASTC HDR"), (3, "ASTC HDR"), (9, "XUASTC"), (33, "XUBC7")] {
		let file = patched(UASTC, |b| b[20] = format);
		let Err(Error::Malformed(error)) = decode(&file, Limits::NONE) else {
			panic!("format {format} decoded");
		};
		assert!(error.contains(message), "{error}");
	}
	// The ETC1S flag must match the format.
	assert!(decode(&patched(UASTC, |b| b[21] |= 1), Limits::NONE).is_err());
	// External codebooks are not in the file.
	assert!(decode(&patched(ETC1S, |b| b[21] |= 8), Limits::NONE).is_err());
}

#[test]
fn every_truncation_fails_cleanly() {
	for file in [ETC1S, GRAY, UASTC, FLIPPED] {
		for len in 0..file.len() {
			assert!(decode(&file[..len], Limits::NONE).is_err(), "{len} bytes");
			assert!(info(&file[..len]).is_err(), "{len} bytes");
		}
	}
	let (global, level) = ktx2_parts(KTX2);
	for len in 0..global.len() {
		assert!(ktx2_etc1s(&global[..len], level, 46, 30).is_err(), "{len} global bytes");
	}
	for len in 0..level.len() {
		assert!(ktx2_etc1s(global, &level[..len], 46, 30).is_err(), "{len} level bytes");
	}
}

#[test]
fn corrupt_data_never_panics() {
	// Flipping any bit past the header (which its CRC guards) decodes or
	// fails, but never panics.
	for file in [ETC1S, GRAY, UASTC] {
		for at in HEADER..file.len() {
			for bit in [0x01, 0x10, 0x80] {
				let mut bytes = file.to_vec();
				bytes[at] ^= bit;
				let _ = decode(&bytes, Limits::NONE);
			}
		}
	}
	let (global, level) = ktx2_parts(KTX2);
	for at in 0..global.len() {
		let mut bytes = global.to_vec();
		bytes[at] ^= 0x24;
		let _ = ktx2_etc1s(&bytes, level, 46, 30);
	}
	for at in 0..level.len() {
		let mut bytes = level.to_vec();
		bytes[at] ^= 0x24;
		let _ = ktx2_etc1s(global, &bytes, 46, 30);
	}
}
