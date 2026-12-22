//! UASTC LDR 4×4 blocks (Basis Universal's ASTC-subset encoding), decoded
//! straight to texels as the reference transcoder unpacks them to RGBA:
//! the 19 modes (one to three partitions, one or two weight planes, RGB,
//! RGBA, luminance + alpha and solid color), endpoints quantized with
//! bits, trits or quints and unquantized as ASTC does, then interpolated
//! with ASTC's linear (UNORM) profile. Blue contraction never applies: a
//! UASTC block's endpoints are stored as they are meant. The BC1, ETC1 and
//! ETC2 transcoding hints a block carries are skipped.

use aiden_color::Rgba8;

/// What an undecodable block shows: opaque magenta, the ASTC error color.
const ERROR: Rgba8 = Rgba8([255, 0, 255, 255]);

/// The solid-color mode.
const SOLID: usize = 8;

/// One UASTC mode's layout.
struct Mode {
	/// The mode's prefix code, read from the block's first bits.
	code:      u8,
	/// The prefix code's length in bits.
	code_bits: u8,
	/// Bits per weight.
	weight:    u8,
	/// The endpoints' quantization range (an index into [`RANGES`]).
	range:     u8,
	/// Partitions (subsets).
	subsets:   u8,
	/// Endpoint components: 2 (luminance + alpha), 3 (RGB) or 4 (RGBA).
	comps:     u8,
	/// Bits of transcoding hints after the prefix code.
	hints:     u8,
}

/// The 19 modes, by number.
#[rustfmt::skip]
const MODES: [Mode; 19] = [
	Mode { code: 0x01, code_bits: 4, weight: 4, range: 19, subsets: 1, comps: 3, hints: 15 },
	Mode { code: 0x35, code_bits: 6, weight: 2, range: 20, subsets: 1, comps: 3, hints: 15 },
	Mode { code: 0x1d, code_bits: 5, weight: 3, range: 8, subsets: 2, comps: 3, hints: 15 },
	Mode { code: 0x03, code_bits: 5, weight: 2, range: 7, subsets: 3, comps: 3, hints: 15 },
	Mode { code: 0x13, code_bits: 5, weight: 2, range: 12, subsets: 2, comps: 3, hints: 15 },
	Mode { code: 0x0b, code_bits: 5, weight: 3, range: 20, subsets: 1, comps: 3, hints: 15 },
	Mode { code: 0x1b, code_bits: 5, weight: 2, range: 18, subsets: 1, comps: 3, hints: 15 },
	Mode { code: 0x07, code_bits: 5, weight: 2, range: 12, subsets: 2, comps: 3, hints: 15 },
	Mode { code: 0x17, code_bits: 5, weight: 0, range: 0, subsets: 1, comps: 4, hints: 0 },
	Mode { code: 0x0f, code_bits: 5, weight: 2, range: 8, subsets: 2, comps: 4, hints: 23 },
	Mode { code: 0x02, code_bits: 3, weight: 4, range: 13, subsets: 1, comps: 4, hints: 17 },
	Mode { code: 0x00, code_bits: 2, weight: 2, range: 13, subsets: 1, comps: 4, hints: 17 },
	Mode { code: 0x06, code_bits: 3, weight: 3, range: 19, subsets: 1, comps: 4, hints: 17 },
	Mode { code: 0x1f, code_bits: 5, weight: 1, range: 20, subsets: 1, comps: 4, hints: 23 },
	Mode { code: 0x0d, code_bits: 5, weight: 2, range: 20, subsets: 1, comps: 4, hints: 23 },
	Mode { code: 0x05, code_bits: 7, weight: 4, range: 20, subsets: 1, comps: 2, hints: 23 },
	Mode { code: 0x15, code_bits: 6, weight: 2, range: 20, subsets: 2, comps: 2, hints: 23 },
	Mode { code: 0x25, code_bits: 6, weight: 2, range: 20, subsets: 1, comps: 2, hints: 23 },
	Mode { code: 0x09, code_bits: 4, weight: 5, range: 11, subsets: 1, comps: 3, hints: 15 },
];

/// ASTC's integer-sequence ranges: `(bits, trits, quints)` per range index.
const RANGES: [(u8, u8, u8); 21] = [
	(1, 0, 0),
	(0, 1, 0),
	(2, 0, 0),
	(0, 0, 1),
	(1, 1, 0),
	(3, 0, 0),
	(1, 0, 1),
	(2, 1, 0),
	(4, 0, 0),
	(2, 0, 1),
	(3, 1, 0),
	(5, 0, 0),
	(3, 0, 1),
	(4, 1, 0),
	(6, 0, 0),
	(4, 0, 1),
	(5, 1, 0),
	(7, 0, 0),
	(5, 0, 1),
	(6, 1, 0),
	(8, 0, 0),
];

/// ASTC's endpoint unquantization of trit and quint ranges: the bit
/// pattern `B` (letters name the value's low bits, `a` the lowest) and the
/// multiplier `C`, per range index (unused for pure-bit ranges).
const UNQUANT: [(&[u8; 9], u32); 21] = [
	(b"000000000", 0),
	(b"000000000", 0),
	(b"000000000", 0),
	(b"000000000", 0),
	(b"000000000", 204),
	(b"000000000", 0),
	(b"000000000", 113),
	(b"b000b0bb0", 93),
	(b"000000000", 0),
	(b"b0000bb00", 54),
	(b"cb000cbcb", 44),
	(b"000000000", 0),
	(b"cb0000cbc", 26),
	(b"dcb000dcb", 22),
	(b"000000000", 0),
	(b"dcb0000dc", 13),
	(b"edcb000ed", 11),
	(b"000000000", 0),
	(b"edcb0000e", 6),
	(b"fedcb000f", 5),
	(b"000000000", 0),
];

/// Every range's unquantized endpoint values, by quantized value (0 past
/// the range's levels, as the reference's zeroed table reads).
const ENDPOINTS: [[u8; 256]; 21] = endpoint_table();

/// ASTC's weight unquantization (0–64) by bits per weight (1–5).
const WEIGHTS: [&[u8]; 6] = [
	&[0],
	&[0, 64],
	&[0, 21, 43, 64],
	&[0, 9, 18, 27, 37, 46, 55, 64],
	&[0, 4, 8, 12, 17, 21, 25, 29, 35, 39, 43, 47, 52, 56, 60, 64],
	&[
		0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 34, 36, 38, 40, 42, 44, 46, 48,
		50, 52, 54, 56, 58, 60, 62, 64,
	],
];

/// The two-partition patterns shared with BC7 (modes 2, 4, 9 and 16): each
/// texel's partition, 2 bits per texel in raster order from the low bits.
#[rustfmt::skip]
const PATTERNS2: [u32; 30] = [
	0x5050_5050, 0x4040_4040, 0x0101_0101, 0x5450_5040, 0x0515_1555, 0x5554_5450, 0x0001_0515,
	0x0105_1555, 0x5040_0000, 0x0000_0105, 0x5554_4000, 0x0115_5555, 0x0000_0115, 0x0000_5555,
	0x5555_5500, 0x0055_5555, 0x5555_1501, 0x4054_5555, 0x0040_5054, 0x0000_4050, 0x1505_0100,
	0x5054_5555, 0x1505_0501, 0x0040_4050, 0x5054_5455, 0x1414_1414, 0x5500_0055, 0x1111_1111,
	0x0055_0055, 0x0514_5041,
];

/// The three-partition patterns shared with BC7 (mode 3), packed like
/// [`PATTERNS2`].
#[rustfmt::skip]
const PATTERNS3: [u32; 11] = [
	0xa5a5_0000, 0xaa00_5555, 0xaa00_0055, 0x0000_aa55, 0x2525_2525, 0x9494_9494, 0x5858_5858,
	0x5656_0202, 0x9292_9292, 0x55aa_0055, 0xa050_50a0,
];

/// The two-partition patterns of mode 7 (ASTC partitions matching BC7
/// three-partition patterns with two subsets merged), packed like
/// [`PATTERNS2`].
#[rustfmt::skip]
const PATTERNS2_MODE7: [u32; 19] = [
	0x0000_5500, 0x1010_1010, 0x0001_0505, 0x5050_4000, 0x5500_5555, 0x0404_0404, 0x5555_5040,
	0x5050_5054, 0x0550_0005, 0x0000_5454, 0x1515_0000, 0x0500_0005, 0x0000_5054, 0x5555_4000,
	0x1455_5555, 0x0105_0505, 0x0101_5555, 0x0105_1450, 0x0000_5455,
];

/// Builds [`ENDPOINTS`] the way the reference transcoder does.
#[expect(clippy::cast_possible_truncation, reason = "values stay below 256")]
const fn endpoint_table() -> [[u8; 256]; 21] {
	let mut table = [[0; 256]; 21];
	let mut range = 0;
	while range < 21 {
		let (bits, trits, quints) = RANGES[range];
		let levels = (1 + 2 * trits as usize + 4 * quints as usize) << bits;
		let mut value = 0;
		while value < levels {
			table[range][value] = unquantize(value as u32, range);
			value += 1;
		}
		range += 1;
	}
	table
}

/// ASTC's unquantization of endpoint `value` (below the range's levels) of
/// `range` to 0–255.
#[expect(clippy::cast_possible_truncation, reason = "the results are below 256")]
const fn unquantize(value: u32, range: usize) -> u8 {
	let (bits, trits, quints) = RANGES[range];
	let bits = bits as u32;
	let low = value & ((1 << bits) - 1);
	if trits == 0 && quints == 0 {
		// Bit replication up to 8 bits (pure-bit ranges have at least one).
		let mut out = 0;
		let mut left = 8;
		while left > 0 {
			let n = if left < bits { left } else { bits };
			out |= (low >> (bits - n)) << (left - n);
			left -= n;
		}
		return out as u8;
	}
	let (pattern, c) = UNQUANT[range];
	let a = if low & 1 == 1 { 0x1ff } else { 0 };
	let d = value >> bits;
	let mut b = 0;
	let mut i = 0;
	while i < 9 {
		b <<= 1;
		if pattern[i] != b'0' {
			b |= (low >> (pattern[i] - b'a')) & 1;
		}
		i += 1;
	}
	let out = (d * c + b) ^ a;
	((a & 0x80) | (out >> 2)) as u8
}

/// A block's bits, read low to high (zero past the end).
struct Bits {
	/// The block, little-endian.
	bits: u128,
	/// The next bit to read.
	pos:  u32,
}

impl Bits {
	/// The next `n` (at most 8) bits.
	#[expect(clippy::cast_possible_truncation, reason = "masked to at most 8 bits")]
	const fn read(&mut self, n: u32) -> u8 {
		let value = self.bits.unbounded_shr(self.pos) & ((1 << n) - 1);
		self.pos += n;
		value as u8
	}
}

/// Decodes one UASTC LDR block into its 4×4 texels (row-major, top row
/// first). An invalid block (the reserved mode 19, an out-of-range
/// partition pattern) shows as opaque magenta.
pub fn uastc(block: &[u8; 16], out: &mut [Rgba8; 16]) {
	if decode(block, out).is_none() {
		*out = [ERROR; 16];
	}
}

/// [`uastc`], `None` for an invalid block.
fn decode(block: &[u8; 16], out: &mut [Rgba8; 16]) -> Option<()> {
	let index = MODES
		.iter()
		.position(|mode| block[0] & ((1 << mode.code_bits) - 1) == mode.code)?;
	let mode = &MODES[index];
	let mut bits = Bits { bits: u128::from_le_bytes(*block), pos: u32::from(mode.code_bits) };
	if index == SOLID {
		let [r, g, b, a] = [(); 4].map(|()| bits.read(8));
		*out = [Rgba8([r, g, b, a]); 16];
		return Some(());
	}
	bits.pos += u32::from(mode.hints);
	let pattern = match index {
		2 | 4 | 9 | 16 => *PATTERNS2.get(usize::from(bits.read(5)))?,
		3 => *PATTERNS3.get(usize::from(bits.read(4)))?,
		7 => *PATTERNS2_MODE7.get(usize::from(bits.read(5)))?,
		_ => 0,
	};
	// The component whose weights come from the second plane.
	let ccs = match index {
		6 | 11 | 13 => Some(usize::from(bits.read(2))),
		17 => Some(3),
		_ => None,
	};
	let endpoints = read_endpoints(&mut bits, mode);
	let planes = if ccs.is_some() { 2 } else { 1 };
	let weights = read_weights(&mut bits, mode, pattern, planes);
	let levels = WEIGHTS[usize::from(mode.weight)];
	let comps = usize::from(mode.comps);
	for (texel, px) in out.iter_mut().enumerate() {
		let subset = (pattern >> (2 * texel)) as usize & 3;
		let ends = endpoints.get(subset * comps * 2..(subset + 1) * comps * 2)?;
		let weight = |plane: usize| {
			u32::from(
				levels
					.get(usize::from(weights[texel * planes + plane]))
					.copied()
					.unwrap_or(0),
			)
		};
		let (w0, w1) = (weight(0), weight(planes - 1));
		let channel = |c: usize, w: u32| interpolate(ends[c * 2], ends[c * 2 + 1], w);
		let pick = |c: usize| if ccs == Some(c) { w1 } else { w0 };
		*px = Rgba8(if comps == 2 {
			let l = channel(0, w0);
			[l, l, l, channel(1, pick(3))]
		} else {
			let mut rgba = [255; 4];
			for (c, value) in rgba.iter_mut().enumerate().take(comps) {
				*value = channel(c, pick(c));
			}
			rgba
		});
	}
	Some(())
}

/// Reads a block's endpoints (components of each subset as low/high
/// pairs), unquantized to 0–255. Trits and quints come first, packed five
/// or three to a base-3 or base-5 number, then each value's low bits.
fn read_endpoints(bits: &mut Bits, mode: &Mode) -> [u8; 18] {
	let range = usize::from(mode.range);
	let (low_bits, trits, quints) = RANGES[range];
	let count = usize::from(mode.comps) * 2 * usize::from(mode.subsets);
	let (bundle, base) = match (trits, quints) {
		(0, 0) => (0, 1),
		(0, _) => (3, 5),
		_ => (5, 3),
	};
	let mut packed = [0u8; 8];
	let groups = if bundle == 0 {
		0
	} else {
		count.div_ceil(bundle)
	};
	for (group, slot) in packed.iter_mut().enumerate().take(groups) {
		let remaining = count - group * bundle;
		*slot = bits.read(match (bundle, remaining) {
			(5, 1) => 2,
			(5, 2) => 4,
			(5, 3) => 5,
			(5, 4) => 7,
			(5, _) => 8,
			(_, 1) => 3,
			(_, 2) => 5,
			_ => 7,
		});
	}
	let mut endpoints = [0; 18];
	let (mut accum, mut left, mut next) = (0, 0, 0);
	for endpoint in endpoints.iter_mut().take(count) {
		let mut value = bits.read(u32::from(low_bits));
		if bundle != 0 {
			if left == 0 {
				accum = packed.get(next).copied().unwrap_or(0);
				next += 1;
				left = bundle;
			}
			value |= (accum % base) << low_bits;
			accum /= base;
			left -= 1;
		}
		*endpoint = ENDPOINTS[range][usize::from(value)];
	}
	endpoints
}

/// Reads a block's weights (`planes` interleaved per texel). The first
/// texel of each subset (an anchor) drops its weight's top bit.
fn read_weights(bits: &mut Bits, mode: &Mode, pattern: u32, planes: usize) -> [u8; 32] {
	let width = u32::from(mode.weight);
	let mut weights = [0; 32];
	let mut seen = 0u8;
	for texel in 0..16 {
		let subset = (pattern >> (2 * texel)) & 3;
		let anchor = seen & (1 << subset) == 0;
		seen |= 1 << subset;
		for plane in 0..planes {
			weights[texel * planes + plane] = bits.read(if anchor { width - 1 } else { width });
		}
	}
	weights
}

/// ASTC's linear (UNORM) interpolation of 8-bit endpoints `low` and `high`
/// by weight `w` (0–64).
#[expect(clippy::cast_possible_truncation, reason = "the result is below 256")]
const fn interpolate(low: u8, high: u8, w: u32) -> u8 {
	let (l, h) = (low as u32 * 257, high as u32 * 257);
	((((l * (64 - w)) + h * w + 32) >> 6) >> 8) as u8
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Reference vectors: blocks of every mode, each followed by its 16
	/// texels as `basisu_transcoder.cpp`'s `unpack_uastc` decodes them
	/// (blocks from the `basisu` encoder plus random field values).
	const VECTORS: &[u8] = include_bytes!("uastc_vectors.bin");

	fn decoded(block: [u8; 16]) -> [Rgba8; 16] {
		let mut out = [Rgba8::TRANSPARENT; 16];
		uastc(&block, &mut out);
		out
	}

	#[test]
	fn matches_the_reference_transcoder_in_every_mode() {
		let mut modes = [0; 19];
		for record in VECTORS.as_chunks::<80>().0 {
			let block: [u8; 16] = record[..16].try_into().unwrap();
			let expected: Vec<Rgba8> = record[16..]
				.as_chunks::<4>()
				.0
				.iter()
				.map(|&px| Rgba8(px))
				.collect();
			let index = MODES
				.iter()
				.position(|mode| block[0] & ((1 << mode.code_bits) - 1) == mode.code)
				.unwrap();
			modes[index] += 1;
			assert_eq!(decoded(block).to_vec(), expected, "mode {index} block {block:02x?}");
		}
		assert!(modes.iter().all(|&n| n >= 2), "{modes:?}");
	}

	#[test]
	fn solid_mode_fills_the_block() {
		// Mode 8's code (0x17, 5 bits), then R, G, B and A.
		let rgba = [0x12, 0x9a, 0xfe, 0x40];
		let mut block = [0u8; 16];
		let value = 0x17u128 | u128::from(u32::from_le_bytes(rgba)) << 5;
		block.copy_from_slice(&value.to_le_bytes());
		assert_eq!(decoded(block), [Rgba8(rgba); 16]);
	}

	#[test]
	fn single_subset_rgb_interpolates_between_endpoints() {
		// Mode 5: 3-bit weights, 8-bit endpoints (range 20).
		let mut value = 0x0bu128;
		let mut pos = 5 + 15;
		let mut put = |v: u128, n: u32| {
			value |= v << pos;
			pos += n;
		};
		for endpoint in [0, 255, 10, 20, 255, 0] {
			put(endpoint, 8);
		}
		// Weights: the anchor has 2 bits (7 is out of reach), the rest
		// count 1..=7 and wrap.
		put(0, 2);
		for texel in 1..16 {
			put(texel % 8, 3);
		}
		let out = decoded(value.to_le_bytes());
		assert_eq!(out[0], Rgba8([0, 10, 255, 255]));
		// Weight 7 → 64: the high endpoint.
		assert_eq!(out[7], Rgba8([255, 20, 0, 255]));
		// Weight 4 → 37: 255·37/64 rounded through ASTC's 16-bit math.
		assert_eq!(out[4], Rgba8([147, 15, 108, 255]));
	}

	#[test]
	fn reserved_and_out_of_range_blocks_show_the_error_color() {
		// Mode 19 (code 0x45, 7 bits) is reserved.
		let mut block = [0u8; 16];
		block[0] = 0x45;
		assert_eq!(decoded(block), [ERROR; 16]);
		// Mode 3 with partition pattern 15 (of 11).
		let value = 0x03u128 | 15 << (5 + 15);
		assert_eq!(decoded(value.to_le_bytes()), [ERROR; 16]);
	}

	#[test]
	fn any_bit_pattern_decodes_without_panicking() {
		let mut state = 0x2545_f491_4f6c_dd1du64;
		for _ in 0..20_000 {
			let mut block = [0u8; 16];
			for byte in &mut block {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				*byte = state.to_le_bytes()[0];
			}
			decoded(block);
		}
	}
}
