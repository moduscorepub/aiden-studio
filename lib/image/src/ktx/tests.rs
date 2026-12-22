//! KTX 1.1 and KTX 2.0 decoding tests.

use aiden_color::{Rgba, Rgba8};

use super::{KTX1_MAGIC, KTX2_MAGIC, decode_ktx, decode_ktx2, info_ktx, info_ktx2, parse_ktx2};
use crate::{ColorType, Error, Limits, texture};

/// A BasisLZ/ETC1S 8×8 texture with alpha from KTX-Software's test images.
const ETC1S_SAMPLE: &[u8] = include_bytes!("alpha_simple_blze.ktx2");
/// A BC1 block: color 0 pure red, every index 0.
const BC1_RED: [u8; 8] = [0x00, 0xf8, 0x1f, 0x00, 0, 0, 0, 0];
/// A BC7 mode 6 block with every endpoint component and p-bit set (opaque
/// white whatever the indices).
const BC7_WHITE: [u8; 16] =
	[0xc0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0];

/// One KTX 1.1 file to build.
#[derive(Default)]
struct Ktx1File<'a> {
	big:      bool,
	gl_type:  u32,
	format:   u32,
	internal: u32,
	width:    u32,
	height:   u32,
	kvd:      &'a [u8],
	image:    &'a [u8],
}

impl Ktx1File<'_> {
	/// The file's bytes.
	fn build(&self) -> Vec<u8> {
		let mut out = KTX1_MAGIC.to_vec();
		let mut put = |v: u32| {
			out.extend(if self.big {
				v.to_be_bytes()
			} else {
				v.to_le_bytes()
			});
		};
		for v in [
			0x0403_0201,
			self.gl_type,
			1,
			self.format,
			self.internal,
			self.format,
			self.width,
			self.height,
			0,
			0,
			1,
			1,
			u32::try_from(self.kvd.len()).unwrap(),
		] {
			put(v);
		}
		out.extend(self.kvd);
		let len = u32::try_from(self.image.len()).unwrap();
		out.extend(if self.big {
			len.to_be_bytes()
		} else {
			len.to_le_bytes()
		});
		out.extend(self.image);
		out
	}
}

/// One KTX 2.0 file to build.
#[derive(Default)]
struct Ktx2File<'a> {
	vk:           u32,
	width:        u32,
	height:       u32,
	scheme:       u32,
	dfd:          &'a [u8],
	kvd:          &'a [u8],
	level:        &'a [u8],
	uncompressed: u64,
}

impl Ktx2File<'_> {
	/// The file's bytes.
	fn build(&self) -> Vec<u8> {
		let len = |s: &[u8]| u32::try_from(s.len()).unwrap();
		let dfd_at = 104u32;
		let kvd_at = dfd_at + len(self.dfd);
		let level_at = kvd_at + len(self.kvd);
		let mut out = KTX2_MAGIC.to_vec();
		for v in [self.vk, 1, self.width, self.height, 0, 0, 1, 1, self.scheme] {
			out.extend(v.to_le_bytes());
		}
		for v in [dfd_at, len(self.dfd), kvd_at, len(self.kvd)] {
			out.extend(v.to_le_bytes());
		}
		let level = [0, 0, u64::from(level_at), u64::from(len(self.level)), self.uncompressed];
		for v in level {
			out.extend(v.to_le_bytes());
		}
		out.extend(self.dfd);
		out.extend(self.kvd);
		out.extend(self.level);
		out
	}
}

/// A key/value entry (length, bytes, padding).
fn entry(key_value: &[u8]) -> Vec<u8> {
	let mut out = u32::try_from(key_value.len())
		.unwrap()
		.to_le_bytes()
		.to_vec();
	out.extend(key_value);
	out.resize(out.len().next_multiple_of(4), 0);
	out
}

/// A data format descriptor with one basic block of `model` and one sample
/// per channel id.
fn dfd(model: u8, channels: &[u8]) -> Vec<u8> {
	let block = 24 + 16 * channels.len();
	let mut out = u32::try_from(block + 4).unwrap().to_le_bytes().to_vec();
	out.extend([0, 0, 0, 0, 2, 0]);
	out.extend(u16::try_from(block).unwrap().to_le_bytes());
	out.extend([model, 1, 2, 0, 3, 3, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0]);
	for &id in channels {
		out.extend([0, 0, 127, id]);
		out.extend([0; 12]);
	}
	out
}

/// Pixels from RGBA tuples.
fn px(colors: &[[u8; 4]]) -> Vec<Rgba8> {
	colors.iter().map(|&c| Rgba8(c)).collect()
}

/// Every proper prefix of `file` fails to decode (and never panics).
fn prefixes_fail(file: &[u8], decode: fn(&[u8], Limits) -> Result<crate::Bitmap, Error>) {
	for len in 0..file.len() {
		assert!(decode(&file[..len], Limits::NONE).is_err(), "prefix {len} decoded");
	}
}

#[test]
fn ktx1_rgba8() {
	let file = Ktx1File {
		gl_type: 0x1401,
		format: 0x1908,
		width: 2,
		height: 1,
		image: &[1, 2, 3, 4, 5, 6, 7, 8],
		..Ktx1File::default()
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!((bitmap.width, bitmap.height), (2, 1));
	assert_eq!(bitmap.pixels, px(&[[1, 2, 3, 4], [5, 6, 7, 8]]));
	let info = info_ktx(&file).unwrap();
	assert_eq!((info.width, info.height, info.depth, info.color), (2, 1, 8, ColorType::Rgba));
	prefixes_fail(&file, decode_ktx);
	assert_eq!(decode_ktx(&file, Limits { side: 1, ..Limits::NONE }), Err(Error::TooLarge));
}

#[test]
fn ktx1_rgb_rows_pad_to_four_bytes() {
	let image = [
		10, 11, 12, 20, 21, 22, 30, 31, 32, 0, 0, 0, //
		40, 41, 42, 50, 51, 52, 60, 61, 62, 0, 0, 0,
	];
	let file = Ktx1File {
		gl_type: 0x1401,
		format: 0x1907,
		width: 3,
		height: 2,
		image: &image,
		..Ktx1File::default()
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	let expected = px(&[
		[10, 11, 12, 255],
		[20, 21, 22, 255],
		[30, 31, 32, 255],
		[40, 41, 42, 255],
		[50, 51, 52, 255],
		[60, 61, 62, 255],
	]);
	assert_eq!(bitmap.pixels, expected);
}

#[test]
fn ktx1_big_endian_rgb565_and_bgra16() {
	let file = Ktx1File {
		big: true,
		gl_type: 0x8363,
		format: 0x1907,
		width: 2,
		height: 1,
		image: &[0xf8, 0x00, 0x07, 0xe0],
		..Ktx1File::default()
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[255, 0, 0, 255], [0, 255, 0, 255]]));
	let file = Ktx1File {
		big: true,
		gl_type: 0x1403,
		format: 0x80e1,
		width: 1,
		height: 1,
		image: &[0xff, 0xff, 0x80, 0x00, 0x00, 0x00, 0xff, 0xff],
		..Ktx1File::default()
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[0, texture::unorm16(0x8000), 255, 255]]));
	assert_eq!(info_ktx(&file).unwrap().depth, 16);
}

#[test]
fn ktx1_orientation_up_flips_rows() {
	let kvd = entry(b"KTXorientation\0S=r,T=u\0");
	let file = Ktx1File {
		gl_type: 0x1401,
		format: 0x1908,
		width: 1,
		height: 2,
		kvd: &kvd,
		image: &[1, 1, 1, 1, 2, 2, 2, 2],
		..Ktx1File::default()
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[2, 2, 2, 2], [1, 1, 1, 1]]));
	let kvd = entry(b"KTXorientation\0S=r,T=d\0");
	let file = Ktx1File { kvd: &kvd, ..Ktx1File::default() };
	let file = Ktx1File {
		gl_type: 0x1401,
		format: 0x1908,
		width: 1,
		height: 2,
		image: &[1, 1, 1, 1, 2, 2, 2, 2],
		..file
	}
	.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[1, 1, 1, 1], [2, 2, 2, 2]]));
}

#[test]
fn ktx1_bc1_and_etc1_blocks() {
	let bc1 = Ktx1File { internal: 0x83f0, width: 2, height: 2, ..Ktx1File::default() };
	let file = Ktx1File { image: &BC1_RED, ..bc1 }.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, vec![Rgba8([255, 0, 0, 255]); 4]);
	assert_eq!(info_ktx(&file).unwrap().color, ColorType::Rgb);
	prefixes_fail(&file, decode_ktx);
	// ETC1, individual mode, base colors 0, table 0, indices 0: +2.
	let etc1 = Ktx1File { internal: 0x8d64, width: 4, height: 4, ..Ktx1File::default() };
	let file = Ktx1File { image: &[0; 8], ..etc1 }.build();
	let bitmap = decode_ktx(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, vec![Rgba8([2, 2, 2, 255]); 16]);
}

#[test]
fn ktx1_malformed() {
	let pvrtc = Ktx1File { internal: 0x8c00, width: 4, height: 4, ..Ktx1File::default() };
	let pvrtc = Ktx1File { image: &[0; 32], ..pvrtc };
	assert!(matches!(decode_ktx(&pvrtc.build(), Limits::NONE), Err(Error::Malformed(_))));
	let mut file = Ktx1File {
		gl_type: 0x1401,
		format: 0x1908,
		width: 1,
		height: 1,
		image: &[0; 4],
		..Ktx1File::default()
	}
	.build();
	file[12] = 9;
	assert!(decode_ktx(&file, Limits::NONE).is_err());
	let huge = Ktx1File {
		gl_type: 0x1401,
		format: 0x1908,
		width: 0xffff,
		height: 0xffff,
		..Ktx1File::default()
	};
	assert!(decode_ktx(&huge.build(), Limits::NONE).is_err());
}

#[test]
fn ktx2_rgba8_srgb() {
	let file = Ktx2File {
		vk: 43,
		width: 2,
		height: 1,
		level: &[1, 2, 3, 4, 5, 6, 7, 8],
		..Ktx2File::default()
	}
	.build();
	let bitmap = decode_ktx2(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[1, 2, 3, 4], [5, 6, 7, 8]]));
	assert_eq!(info_ktx2(&file).unwrap().color, ColorType::Rgba);
	prefixes_fail(&file, decode_ktx2);
	assert_eq!(decode_ktx2(&file, Limits { side: 1, ..Limits::NONE }), Err(Error::TooLarge));
}

#[test]
fn ktx2_orientation_up_flips_rows() {
	let kvd = entry(b"KTXorientation\0rd\0");
	let file = Ktx2File {
		vk: 37,
		width: 1,
		height: 2,
		kvd: &kvd,
		level: &[1, 1, 1, 1, 2, 2, 2, 2],
		..Ktx2File::default()
	};
	let bitmap = decode_ktx2(&file.build(), Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[1, 1, 1, 1], [2, 2, 2, 2]]));
	let kvd = entry(b"KTXorientation\0S=r,T=u\0");
	let bitmap = decode_ktx2(&Ktx2File { kvd: &kvd, ..file }.build(), Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, px(&[[2, 2, 2, 2], [1, 1, 1, 1]]));
}

#[test]
fn ktx2_half_float_tone_maps() {
	// (0.5, 0.25, 0, 1) as halves.
	let file = Ktx2File {
		vk: 97,
		width: 1,
		height: 1,
		level: &[0x00, 0x38, 0x00, 0x34, 0x00, 0x00, 0x00, 0x3c],
		..Ktx2File::default()
	}
	.build();
	let bitmap = decode_ktx2(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, texture::tonemap(&[Rgba([0.5, 0.25, 0.0, 1.0])]));
	assert_eq!(info_ktx2(&file).unwrap().depth, 16);
}

#[test]
fn ktx2_bc7_zstd() {
	let mut frame = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, 16, 0x81, 0x00, 0x00];
	frame.extend(BC7_WHITE);
	let spec = Ktx2File {
		vk: 145,
		width: 4,
		height: 4,
		scheme: 2,
		level: &frame,
		uncompressed: 16,
		..Ktx2File::default()
	};
	let file = spec.build();
	let bitmap = decode_ktx2(&file, Limits::NONE).unwrap();
	assert_eq!(bitmap.pixels, vec![Rgba8([255; 4]); 16]);
	prefixes_fail(&file, decode_ktx2);
	let short = Ktx2File { uncompressed: 8, ..spec };
	assert!(decode_ktx2(&short.build(), Limits::NONE).is_err());
}

#[test]
fn ktx2_rgba8_zlib() {
	let pixels: Vec<u8> = (0..64).collect();
	let level = miniz_oxide::deflate::compress_to_vec_zlib(&pixels, 6);
	let file = Ktx2File {
		vk: 37,
		width: 4,
		height: 4,
		scheme: 3,
		level: &level,
		uncompressed: 64,
		..Ktx2File::default()
	}
	.build();
	let bitmap = decode_ktx2(&file, Limits::NONE).unwrap();
	let expected: Vec<Rgba8> = pixels
		.as_chunks::<4>()
		.0
		.iter()
		.map(|&c| Rgba8(c))
		.collect();
	assert_eq!(bitmap.pixels, expected);
	prefixes_fail(&file, decode_ktx2);
}

#[test]
fn ktx2_uastc() {
	let block: [u8; 16] = core::array::from_fn(|i| u8::try_from(i * 17).unwrap());
	let dfd = dfd(166, &[3]);
	let uastc = Ktx2File { vk: 0, width: 4, height: 4, level: &block, ..Ktx2File::default() };
	let file = Ktx2File { dfd: &dfd, ..uastc }.build();
	let mut expected = [Rgba8::TRANSPARENT; 16];
	crate::basis::uastc(&block, &mut expected);
	assert_eq!(decode_ktx2(&file, Limits::NONE).unwrap().pixels, expected.to_vec());
	let info = info_ktx2(&file).unwrap();
	assert_eq!((info.width, info.height, info.color), (4, 4, ColorType::Rgba));
	prefixes_fail(&file, decode_ktx2);
	let no_dfd = Ktx2File { vk: 0, width: 4, height: 4, level: &block, ..Ktx2File::default() };
	assert!(decode_ktx2(&no_dfd.build(), Limits::NONE).is_err());
}

#[test]
fn ktx2_basislz_calls_through_to_basis() {
	let ktx = parse_ktx2(ETC1S_SAMPLE).unwrap();
	let expected = crate::basis::ktx2_etc1s(ktx.sgd, ktx.level, 8, 8).unwrap();
	let bitmap = decode_ktx2(ETC1S_SAMPLE, Limits::NONE).unwrap();
	assert_eq!((bitmap.width, bitmap.height), (8, 8));
	assert_eq!(bitmap.pixels, expected);
	let info = info_ktx2(ETC1S_SAMPLE).unwrap();
	assert_eq!((info.width, info.height, info.color), (8, 8, ColorType::Rgba));
	prefixes_fail(ETC1S_SAMPLE, decode_ktx2);
}

#[test]
fn ktx2_malformed() {
	let pvrtc = Ktx2File { vk: 1_000_054_000, width: 4, height: 4, ..Ktx2File::default() };
	let pvrtc = Ktx2File { level: &[0; 8], ..pvrtc };
	assert!(matches!(decode_ktx2(&pvrtc.build(), Limits::NONE), Err(Error::Malformed(_))));
	let scheme = Ktx2File { vk: 37, width: 1, height: 1, scheme: 7, ..Ktx2File::default() };
	let scheme = Ktx2File { level: &[0; 4], ..scheme };
	assert!(decode_ktx2(&scheme.build(), Limits::NONE).is_err());
	let huge = Ktx2File { vk: 37, width: 0xffff, height: 0xffff, ..Ktx2File::default() };
	assert!(decode_ktx2(&huge.build(), Limits::NONE).is_err());
	let unknown = Ktx2File { vk: 110, width: 1, height: 1, level: &[0; 8], ..Ktx2File::default() };
	assert!(decode_ktx2(&unknown.build(), Limits::NONE).is_err());
}
