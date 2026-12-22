//! ASTC (Adaptive Scalable Texture Compression) block decoding.
//!
//! Follows the Khronos Data Format Specification's ASTC chapter and matches
//! ARM's `astcenc` reference decoder with `decode_unorm8` output: every 2D
//! footprint from 4×4 to 12×12, void-extent blocks, all weight grid layouts,
//! dual weight planes, 1–4 partitions, all 16 color endpoint modes and the
//! integer sequence encoding with bits, trits and quints.
//!
//! LDR data decodes exactly as a GPU samples it. HDR endpoints (modes 2, 3,
//! 7, 11, 14 and 15) and HDR void-extent colors decode to their half-float
//! values clamped to 0..=1, so such blocks show rather than error. Illegal
//! encodings (reserved block modes, weight grids larger than the block, too
//! many weight or color bits, …) decode to the error color, opaque magenta.

use aiden_color::Rgba8;

use crate::texture::{half, unit8};

/// The color of texels in illegal blocks.
const ERROR: Rgba8 = Rgba8([255, 0, 255, 255]);

/// Bit count and trit (3) or quint (5) factor (1: bits only) of each
/// quantization level, from range 2 (level 0) to range 256 (level 20).
const LEVELS: [(u32, u32); 21] = [
	(1, 1),
	(0, 3),
	(2, 1),
	(0, 5),
	(1, 3),
	(3, 1),
	(1, 5),
	(2, 3),
	(4, 1),
	(2, 5),
	(3, 3),
	(5, 1),
	(3, 5),
	(4, 3),
	(6, 1),
	(4, 5),
	(5, 3),
	(7, 1),
	(5, 5),
	(6, 3),
	(8, 1),
];

/// The lowest level color endpoints may use (range 6).
const MIN_COLOR_LEVEL: usize = 4;

/// The most weights a block may hold.
const MAX_WEIGHTS: usize = 64;

/// Weight grid storage per plane: the largest grid plus the row and column
/// the bilinear infill may address past it with a zero factor.
const GRID: usize = MAX_WEIGHTS + 13 + 1;

/// Repeats the low `bits` bits of `value` from the top of a `to`-bit value.
const fn replicate(value: u32, bits: u32, to: u32) -> u32 {
	let mut result = 0;
	let mut shift = to as i32;
	while shift > 0 {
		shift -= bits as i32;
		result |= if shift >= 0 {
			value << shift
		} else {
			value >> -shift
		};
	}
	result & ((1 << to) - 1)
}

/// The unquantized weight (0..=64) of the integer sequence value `raw` at
/// weight `level` (0..=11).
const fn weight_value(level: usize, raw: u32) -> u32 {
	let (bits, factor) = LEVELS[level];
	let value = if factor == 1 {
		replicate(raw, bits, 6)
	} else if bits == 0 {
		if factor == 3 {
			[0, 32, 63][raw as usize]
		} else {
			[0, 16, 32, 47, 63][raw as usize]
		}
	} else {
		let d = raw >> bits;
		let m = raw & ((1 << bits) - 1);
		let a = if m & 1 == 1 { 0x7f } else { 0 };
		let b = (m >> 1) & 1;
		let c = (m >> 2) & 1;
		let (scale, offset) = match (factor, bits) {
			(3, 1) => (50, 0),
			(3, 2) => (23, b * 0b100_0101),
			(3, _) => (11, (c << 6) | (b << 5) | (c << 1) | b),
			(_, 1) => (28, 0),
			_ => (13, b * 0b100_0010),
		};
		(a & 0x20) | (((d * scale + offset) ^ a) >> 2)
	};
	if value > 32 { value + 1 } else { value }
}

/// The unquantized color endpoint value (0..=255) of the integer sequence
/// value `raw` at color `level` (4..=20).
const fn color_value(level: usize, raw: u32) -> u32 {
	let (bits, factor) = LEVELS[level];
	if factor == 1 {
		return replicate(raw, bits, 8);
	}
	let d = raw >> bits;
	let m = raw & ((1 << bits) - 1);
	let a = if m & 1 == 1 { 0x1ff } else { 0 };
	let b = (m >> 1) & 1;
	let c = (m >> 2) & 1;
	let dd = (m >> 3) & 1;
	let e = (m >> 4) & 1;
	let f = (m >> 5) & 1;
	let (scale, offset) = if factor == 3 {
		match bits {
			1 => (204, 0),
			2 => (93, (b << 8) | (b << 4) | (b << 2) | (b << 1)),
			3 => (44, (c << 8) | (b << 7) | (c << 3) | (b << 2) | (c << 1) | b),
			4 => (22, (dd << 8) | (c << 7) | (b << 6) | (dd << 2) | (c << 1) | b),
			5 => (11, (e << 8) | (dd << 7) | (c << 6) | (b << 5) | (e << 1) | dd),
			_ => (5, (f << 8) | (e << 7) | (dd << 6) | (c << 5) | (b << 4) | f),
		}
	} else {
		match bits {
			1 => (113, 0),
			2 => (54, (b << 8) | (b << 3) | (b << 2)),
			3 => (26, (c << 8) | (b << 7) | (c << 2) | (b << 1) | c),
			4 => (13, (dd << 8) | (c << 7) | (b << 6) | (dd << 1) | c),
			_ => (6, (e << 8) | (dd << 7) | (c << 6) | (b << 5) | e),
		}
	};
	(a & 0x80) | (((d * scale + offset) ^ a) >> 2)
}

/// Unquantized weights by weight level and integer sequence value.
const WEIGHTS: [[u8; 32]; 12] = {
	let mut table = [[0; 32]; 12];
	let mut level = 0;
	while level < 12 {
		let (bits, factor) = LEVELS[level];
		let mut raw = 0;
		while raw < factor << bits {
			table[level][raw as usize] = weight_value(level, raw) as u8;
			raw += 1;
		}
		level += 1;
	}
	table
};

/// Unquantized color endpoint values by level and integer sequence value
/// (levels below [`MIN_COLOR_LEVEL`] stay zero).
const COLORS: [[u8; 256]; 21] = {
	let mut table = [[0; 256]; 21];
	let mut level = MIN_COLOR_LEVEL;
	while level < 21 {
		let (bits, factor) = LEVELS[level];
		let mut raw = 0;
		while raw < factor << bits {
			table[level][raw as usize] = color_value(level, raw) as u8;
			raw += 1;
		}
		level += 1;
	}
	table
};

/// Bit `n` of `value`.
const fn bit(value: u32, n: u32) -> u32 {
	(value >> n) & 1
}

/// The five trits each 8-bit packed trit block encodes.
const TRITS: [[u8; 5]; 256] = {
	let mut table = [[0; 5]; 256];
	let mut t = 0;
	while t < 256 {
		let (c, t4, t3) = if (t >> 2) & 7 == 7 {
			((((t >> 5) & 7) << 2) | (t & 3), 2, 2)
		} else if (t >> 5) & 3 == 3 {
			(t & 0x1f, 2, bit(t, 7))
		} else {
			(t & 0x1f, bit(t, 7), (t >> 5) & 3)
		};
		let (t2, t1, t0) = if c & 3 == 3 {
			(2, bit(c, 4), (bit(c, 3) << 1) | (bit(c, 2) & !bit(c, 3) & 1))
		} else if (c >> 2) & 3 == 3 {
			(2, 2, c & 3)
		} else {
			(bit(c, 4), (c >> 2) & 3, (bit(c, 1) << 1) | (bit(c, 0) & !bit(c, 1) & 1))
		};
		table[t as usize] = [t0 as u8, t1 as u8, t2 as u8, t3 as u8, t4 as u8];
		t += 1;
	}
	table
};

/// The three quints each 7-bit packed quint block encodes.
const QUINTS: [[u8; 3]; 128] = {
	let mut table = [[0; 3]; 128];
	let mut q = 0;
	while q < 128 {
		let entry = if (q >> 1) & 3 == 3 && (q >> 5) & 3 == 0 {
			let low = !bit(q, 0) & 1;
			[4, 4, (bit(q, 0) << 2) | ((bit(q, 4) & low) << 1) | (bit(q, 3) & low)]
		} else {
			let (q2, c) = if (q >> 1) & 3 == 3 {
				(4, (((q >> 3) & 3) << 3) | ((!(q >> 5) & 3) << 1) | bit(q, 0))
			} else {
				((q >> 5) & 3, q & 0x1f)
			};
			if c & 7 == 5 {
				[(c >> 3) & 3, 4, q2]
			} else {
				[c & 7, (c >> 3) & 3, q2]
			}
		};
		table[q as usize] = [entry[0] as u8, entry[1] as u8, entry[2] as u8];
		q += 1;
	}
	table
};

/// `count` bits of `value` from bit `start` (zero past the block's end).
const fn bits(value: u128, start: u32, count: u32) -> u32 {
	if start >= 128 {
		0
	} else {
		(value >> start) as u32 & ((1 << count) - 1)
	}
}

/// The bit length of `count` integers at `level`.
const fn sequence_bits(count: u32, level: usize) -> u32 {
	let (bits, factor) = LEVELS[level];
	count * bits
		+ match factor {
			3 => (8 * count).div_ceil(5),
			5 => (7 * count).div_ceil(3),
			_ => 0,
		}
}

/// Decodes `out.len()` (at most 64) integers at `level` from the integer
/// sequence starting at bit `start` of `source`.
fn sequence(source: u128, mut start: u32, level: usize, out: &mut [u8]) {
	/// Packed block bits read after each trit's value bits, and their shift.
	const TRIT_SPLIT: [(u32, u32); 5] = [(2, 0), (2, 2), (1, 4), (2, 5), (1, 7)];
	/// Packed block bits read after each quint's value bits, and their shift.
	const QUINT_SPLIT: [(u32, u32); 3] = [(3, 0), (2, 3), (2, 5)];
	let (bits, factor) = LEVELS[level];
	let split: &[(u32, u32)] = match factor {
		3 => &TRIT_SPLIT,
		5 => &QUINT_SPLIT,
		_ => &[],
	};
	let mut packed = [0u32; 22];
	for (i, value) in out.iter_mut().enumerate() {
		*value = self::bits(source, start, bits) as u8;
		start += bits;
		if let Some(&(count, shift)) = split.get(i % split.len().max(1)) {
			if let Some(block) = packed.get_mut(i / split.len()) {
				*block |= self::bits(source, start, count) << shift;
			}
			start += count;
		}
	}
	for (i, value) in out.iter_mut().enumerate() {
		let Some(&block) = packed.get(i / split.len().max(1)) else {
			continue;
		};
		let high = match factor {
			3 => TRITS[block as usize & 0xff][i % 5],
			5 => QUINTS[block as usize & 0x7f][i % 3],
			_ => continue,
		};
		*value |= high << bits;
	}
}

/// A block mode's weight grid and quantization.
#[derive(Clone, Copy, Debug)]
struct Mode {
	/// Grid columns.
	width:  usize,
	/// Grid rows.
	height: usize,
	/// Whether a second weight plane serves one channel.
	dual:   bool,
	/// Weight quantization level (0..=11).
	level:  usize,
	/// Bit length of the weights.
	bits:   u32,
}

impl Mode {
	/// Reads the 11-bit block mode, `None` when reserved or out of bounds.
	fn parse(mode: u32) -> Option<Self> {
		let a = ((mode >> 5) & 3) as usize;
		let mut high = (mode >> 9) & 1 == 1;
		let mut dual = (mode >> 10) & 1 == 1;
		let mut quant = (mode >> 4) & 1;
		let (width, height) = if mode & 3 != 0 {
			quant |= (mode & 3) << 1;
			let b = ((mode >> 7) & 3) as usize;
			match (mode >> 2) & 3 {
				0 => (b + 4, a + 2),
				1 => (b + 8, a + 2),
				2 => (a + 2, b + 8),
				_ if mode & 0x100 != 0 => ((b & 1) + 2, a + 2),
				_ => (a + 2, (b & 1) + 6),
			}
		} else {
			quant |= ((mode >> 2) & 3) << 1;
			if (mode >> 2) & 3 == 0 {
				return None;
			}
			let b = ((mode >> 9) & 3) as usize;
			match (mode >> 7) & 3 {
				0 => (12, a + 2),
				1 => (a + 2, 12),
				2 => {
					high = false;
					dual = false;
					(a + 6, b + 6)
				},
				_ => match a {
					0 => (6, 10),
					1 => (10, 6),
					_ => return None,
				},
			}
		};
		let level = (quant - 2) as usize + if high { 6 } else { 0 };
		let count = width * height * (usize::from(dual) + 1);
		if count > MAX_WEIGHTS {
			return None;
		}
		let bits = sequence_bits(count as u32, level);
		(24..=96)
			.contains(&bits)
			.then_some(Self { width, height, dual, level, bits })
	}
}

/// A partition's two endpoints, 16 bits per channel: UNORM16 for LDR
/// channels, the 16-bit logarithmic encoding for HDR ones.
#[derive(Clone, Copy, Debug, Default)]
struct Endpoints {
	/// Endpoint 0.
	low:       [i32; 4],
	/// Endpoint 1.
	high:      [i32; 4],
	/// Whether the color (RGB) channels are HDR.
	hdr:       bool,
	/// Whether alpha is HDR.
	hdr_alpha: bool,
}

/// Mode 5's bit transfer: a 9-bit base and a 7-bit signed offset, both
/// halved, as clamped endpoints.
fn transfer(base: i32, delta: i32) -> (i32, i32) {
	let low = (base | ((delta & 0x80) << 1)) >> 1;
	let delta = delta & 0x7f;
	let delta = if delta & 0x40 != 0 {
		delta - 0x80
	} else {
		delta
	};
	(low, (low + (delta >> 1)).clamp(0, 255))
}

/// Undoes blue contraction: red and green averaged with blue.
const fn uncontract(c: [i32; 4]) -> [i32; 4] {
	[(c[0] + c[2]) >> 1, (c[1] + c[2]) >> 1, c[2], c[3]]
}

/// Mode 12 (RGBA direct), also 8 with alpha ignored.
const fn rgba(low: [i32; 4], high: [i32; 4]) -> ([i32; 4], [i32; 4]) {
	if low[0] + low[1] + low[2] > high[0] + high[1] + high[2] {
		(uncontract(high), uncontract(low))
	} else {
		(low, high)
	}
}

/// Mode 13 (RGBA base + offset), also 9 with alpha ignored.
fn rgba_delta(base: [i32; 4], delta: [i32; 4]) -> ([i32; 4], [i32; 4]) {
	let mut low = [0; 4];
	let mut offset = [0; 4];
	for ((l, o), (&b, &d)) in low.iter_mut().zip(&mut offset).zip(base.iter().zip(&delta)) {
		*l = (b >> 1) | (d & 0x80);
		*o = (d >> 1) & 0x3f;
		if *o & 0x20 != 0 {
			*o -= 0x40;
		}
	}
	let mut high = [0; 4];
	for ((h, &l), &o) in high.iter_mut().zip(&low).zip(&offset) {
		*h = l + o;
	}
	let (low, high) = if offset[0] + offset[1] + offset[2] < 0 {
		(uncontract(high), uncontract(low))
	} else {
		(low, high)
	};
	(low.map(|c| c.clamp(0, 255)), high.map(|c| c.clamp(0, 255)))
}

/// Mode 7 (HDR RGB base + scale), 12-bit logarithmic values.
fn hdr_rgbo(v: &[i32; 8]) -> ([i32; 3], [i32; 3]) {
	let [v0, v1, v2, v3, ..] = *v;
	let modeval = ((v0 & 0xc0) >> 6) | (((v1 & 0x80) >> 7) << 2) | (((v2 & 0x80) >> 7) << 3);
	let (major, mode) = if modeval & 0xc != 0xc {
		(modeval >> 2, modeval & 3)
	} else if modeval != 0xf {
		(modeval & 3, 4)
	} else {
		(0, 5)
	};
	let mut red = v0 & 0x3f;
	let mut green = v1 & 0x1f;
	let mut blue = v2 & 0x1f;
	let mut scale = v3 & 0x1f;
	let bit = |value: i32, n: u32| (value >> n) & 1;
	let (b0, b1, b2, b3) = (bit(v1, 6), bit(v1, 5), bit(v2, 6), bit(v2, 5));
	let (b4, b5, b6) = (bit(v3, 7), bit(v3, 6), bit(v3, 5));
	let one = 1 << mode;
	let set = |value: &mut i32, mask: i32, b: i32, shift: u32| {
		if one & mask != 0 {
			*value |= b << shift;
		}
	};
	set(&mut green, 0x30, b0, 6);
	set(&mut green, 0x3a, b1, 5);
	set(&mut blue, 0x30, b2, 6);
	set(&mut blue, 0x3a, b3, 5);
	set(&mut scale, 0x3d, b6, 5);
	set(&mut scale, 0x2d, b5, 6);
	set(&mut scale, 0x04, b4, 7);
	set(&mut red, 0x3b, b4, 6);
	set(&mut red, 0x04, b3, 6);
	set(&mut red, 0x10, b5, 7);
	set(&mut red, 0x0f, b2, 7);
	set(&mut red, 0x05, b1, 8);
	set(&mut red, 0x0a, b0, 8);
	set(&mut red, 0x05, b0, 9);
	set(&mut red, 0x02, b6, 9);
	set(&mut red, 0x01, b3, 10);
	set(&mut red, 0x02, b5, 10);
	let shift = [1, 1, 2, 3, 4, 5].get(mode as usize).copied().unwrap_or(5);
	red <<= shift;
	green <<= shift;
	blue <<= shift;
	scale <<= shift;
	if mode != 5 {
		green = red - green;
		blue = red - blue;
	}
	match major {
		1 => std::mem::swap(&mut red, &mut green),
		2 => std::mem::swap(&mut red, &mut blue),
		_ => {},
	}
	let high = [red.max(0), green.max(0), blue.max(0)];
	let low = [(red - scale).max(0), (green - scale).max(0), (blue - scale).max(0)];
	(low, high)
}

/// Mode 11 (HDR RGB), 12-bit logarithmic values.
fn hdr_rgb(v: &[i32; 8]) -> ([i32; 3], [i32; 3]) {
	let [v0, v1, v2, v3, v4, v5, ..] = *v;
	let modeval = ((v1 & 0x80) >> 7) | (((v2 & 0x80) >> 7) << 1) | (((v3 & 0x80) >> 7) << 2);
	let major = ((v4 & 0x80) >> 7) | (((v5 & 0x80) >> 7) << 1);
	if major == 3 {
		// Direct: 8.8 values for red and green, 7.9 for blue, as 12-bit.
		return ([v0 << 4, v2 << 4, (v4 & 0x7f) << 5], [v1 << 4, v3 << 4, (v5 & 0x7f) << 5]);
	}
	let mut a = v0 | ((v1 & 0x40) << 2);
	let mut b0 = v2 & 0x3f;
	let mut b1 = v3 & 0x3f;
	let mut c = v1 & 0x3f;
	let mut d0 = v4 & 0x7f;
	let mut d1 = v5 & 0x7f;
	let dbits = [7, 6, 7, 6, 5, 6, 5, 6][modeval as usize & 7];
	let bit = |value: i32, n: u32| (value >> n) & 1;
	let (x0, x1, x2, x3) = (bit(v2, 6), bit(v3, 6), bit(v4, 6), bit(v5, 6));
	let (x4, x5) = (bit(v4, 5), bit(v5, 5));
	let one = 1 << modeval;
	let on = |mask: i32| one & mask != 0;
	if on(0xa4) {
		a |= x0 << 9;
	}
	if on(0x8) {
		a |= x2 << 9;
	}
	if on(0x50) {
		a |= x4 << 9;
		a |= x5 << 10;
	}
	if on(0xa0) {
		a |= x1 << 10;
	}
	if on(0xc0) {
		a |= x2 << 11;
	}
	if on(0x4) {
		c |= x1 << 6;
	}
	if on(0xe8) {
		c |= x3 << 6;
	}
	if on(0x20) {
		c |= x2 << 7;
	}
	if on(0x5b) {
		b0 |= x0 << 6;
		b1 |= x1 << 6;
	}
	if on(0x12) {
		b0 |= x2 << 7;
		b1 |= x3 << 7;
	}
	if on(0xaf) {
		d0 |= x4 << 5;
		d1 |= x5 << 5;
	}
	if on(0x5) {
		d0 |= x2 << 6;
		d1 |= x3 << 6;
	}
	let extend = 32 - dbits;
	d0 = (d0 << extend) >> extend;
	d1 = (d1 << extend) >> extend;
	let shift = (modeval >> 1) ^ 3;
	let [a, b0, b1, c, d0, d1] = [a, b0, b1, c, d0, d1].map(|value| value << shift);
	let mut high = [a, a - b0, a - b1].map(|value| value.clamp(0, 4095));
	let mut low = [a - c, a - b0 - c - d0, a - b1 - c - d1].map(|value| value.clamp(0, 4095));
	match major {
		1 => {
			low.swap(0, 1);
			high.swap(0, 1);
		},
		2 => {
			low.swap(0, 2);
			high.swap(0, 2);
		},
		_ => {},
	}
	(low, high)
}

/// Mode 15's HDR alpha, 12-bit logarithmic values.
fn hdr_alpha(v6: i32, v7: i32) -> (i32, i32) {
	let mode = ((v6 >> 7) & 1) | ((v7 >> 6) & 2);
	let (mut v6, mut v7) = (v6 & 0x7f, v7 & 0x7f);
	if mode == 3 {
		return (v6 << 5, v7 << 5);
	}
	v6 |= (v7 << (mode + 1)) & 0x780;
	v7 &= 0x3f >> mode;
	v7 ^= 32 >> mode;
	v7 -= 32 >> mode;
	v6 <<= 4 - mode;
	v7 <<= 4 - mode;
	(v6, (v6 + v7).clamp(0, 0xfff))
}

impl Endpoints {
	/// Decodes color endpoint mode `cem` from its unquantized values;
	/// `srgb` picks the sRGB expansion of 8-bit values to 16 bits.
	fn new(cem: u32, v: &[i32; 8], srgb: bool) -> Self {
		/// HDR color from 12-bit values, with 8-bit (LDR) alpha.
		const fn hdr(low: [i32; 3], high: [i32; 3], alpha: (i32, i32)) -> Endpoints {
			Endpoints {
				low:       [low[0] << 4, low[1] << 4, low[2] << 4, alpha.0],
				high:      [high[0] << 4, high[1] << 4, high[2] << 4, alpha.1],
				hdr:       true,
				hdr_alpha: false,
			}
		}
		let [v0, v1, v2, v3, v4, v5, v6, v7] = *v;
		let mut out = match cem {
			0 => Self::from(([v0, v0, v0, 255], [v1, v1, v1, 255])),
			1 => {
				let l0 = (v0 >> 2) | (v1 & 0xc0);
				let l1 = (l0 + (v1 & 0x3f)).min(255);
				Self::from(([l0, l0, l0, 255], [l1, l1, l1, 255]))
			},
			2 => {
				let (y0, y1) = if v1 >= v0 {
					(v0 << 4, v1 << 4)
				} else {
					((v1 << 4) + 8, (v0 << 4) - 8)
				};
				hdr([y0; 3], [y1; 3], (255, 255))
			},
			3 => {
				let (y0, y1) = if v0 & 0x80 != 0 {
					(((v1 & 0xe0) << 4) | ((v0 & 0x7f) << 2), (v1 & 0x1f) << 2)
				} else {
					(((v1 & 0xf0) << 4) | ((v0 & 0x7f) << 1), (v1 & 0xf) << 1)
				};
				let y1 = (y1 + y0).min(0xfff);
				hdr([y0; 3], [y1; 3], (255, 255))
			},
			4 => Self::from(([v0, v0, v0, v2], [v1, v1, v1, v3])),
			5 => {
				let (l0, l1) = transfer(v0, v1);
				let (a0, a1) = transfer(v2, v3);
				Self::from(([l0, l0, l0, a0], [l1, l1, l1, a1]))
			},
			6 => {
				Self::from(([(v0 * v3) >> 8, (v1 * v3) >> 8, (v2 * v3) >> 8, 255], [v0, v1, v2, 255]))
			},
			7 => {
				let (low, high) = hdr_rgbo(v);
				hdr(low, high, (255, 255))
			},
			8 => Self::from(rgba([v0, v2, v4, 255], [v1, v3, v5, 255])),
			9 => {
				let (mut low, mut high) = rgba_delta([v0, v2, v4, 0], [v1, v3, v5, 0]);
				low[3] = 255;
				high[3] = 255;
				Self::from((low, high))
			},
			10 => Self::from(([(v0 * v3) >> 8, (v1 * v3) >> 8, (v2 * v3) >> 8, v4], [v0, v1, v2, v5])),
			11 => {
				let (low, high) = hdr_rgb(v);
				hdr(low, high, (255, 255))
			},
			12 => Self::from(rgba([v0, v2, v4, v6], [v1, v3, v5, v7])),
			13 => Self::from(rgba_delta([v0, v2, v4, v6], [v1, v3, v5, v7])),
			14 => {
				let (low, high) = hdr_rgb(v);
				hdr(low, high, (v6, v7))
			},
			_ => {
				let (low, high) = hdr_rgb(v);
				let (a0, a1) = hdr_alpha(v6, v7);
				let mut out = hdr(low, high, (a0 << 4, a1 << 4));
				out.hdr_alpha = true;
				out
			},
		};
		let expand = |value: &mut i32| {
			*value = if srgb {
				(*value << 8) | 0x80
			} else {
				*value * 257
			};
		};
		let ldr = if out.hdr { 3 } else { 0 }..if out.hdr_alpha { 3 } else { 4 };
		for c in ldr {
			if let (Some(low), Some(high)) = (out.low.get_mut(c), out.high.get_mut(c)) {
				expand(low);
				expand(high);
			}
		}
		out
	}
}

impl From<([i32; 4], [i32; 4])> for Endpoints {
	fn from((low, high): ([i32; 4], [i32; 4])) -> Self {
		Self { low, high, hdr: false, hdr_alpha: false }
	}
}

/// The 8-bit value of a 16-bit logarithmic HDR value, clamped to 0..=1.
fn lns8(value: i32) -> u8 {
	let value = value.clamp(0, 0xffff) as u32;
	let exponent = value >> 11;
	let mantissa = value & 0x7ff;
	let mantissa = if mantissa < 512 {
		mantissa * 3
	} else if mantissa < 1536 {
		mantissa * 4 - 512
	} else {
		mantissa * 5 - 2048
	};
	unit8(half(((exponent << 10) | (mantissa >> 3)).min(0x7bff) as u16))
}

/// The per-block constants of the partition hash.
#[derive(Clone, Copy, Debug)]
struct Partitioning {
	/// Partition count (2..=4).
	count:  u32,
	/// Whether the block has fewer than 31 texels (coordinates doubled).
	small:  bool,
	/// The hash's x and y multipliers per partition.
	slopes: [(u32, u32); 4],
	/// The hash's offsets per partition.
	offset: [u32; 4],
}

impl Partitioning {
	/// The hash for partition pattern `seed` (10 bits) of `count` partitions.
	fn new(seed: u32, count: u32, small: bool) -> Self {
		let seed = seed + (count - 1) * 1024;
		let mut r = seed;
		r ^= r >> 15;
		r = r.wrapping_mul(0xeede_0891);
		r ^= r >> 5;
		r = r.wrapping_add(r << 16);
		r ^= r >> 7;
		r ^= r >> 3;
		r ^= r << 6;
		r ^= r >> 17;
		let nibble = |shift: u32| {
			let n = (r >> shift) & 0xf;
			n * n
		};
		let (sh1, sh2) = if seed & 1 != 0 {
			(if seed & 2 != 0 { 4 } else { 5 }, if count == 3 { 6 } else { 5 })
		} else {
			(if count == 3 { 6 } else { 5 }, if seed & 2 != 0 { 4 } else { 5 })
		};
		let slopes = [
			(nibble(0) >> sh1, nibble(4) >> sh2),
			(nibble(8) >> sh1, nibble(12) >> sh2),
			(nibble(16) >> sh1, nibble(20) >> sh2),
			(nibble(24) >> sh1, nibble(28) >> sh2),
		];
		Self { count, small, slopes, offset: [r >> 14, r >> 10, r >> 6, r >> 2] }
	}

	/// The partition of texel (`x`, `y`).
	fn select(&self, x: u32, y: u32) -> usize {
		let (x, y) = if self.small { (x << 1, y << 1) } else { (x, y) };
		let mut value = [0; 4];
		for (i, (v, (&(sx, sy), &offset))) in value
			.iter_mut()
			.zip(self.slopes.iter().zip(&self.offset))
			.enumerate()
		{
			if i < self.count as usize {
				*v = (sx * x + sy * y).wrapping_add(offset) & 0x3f;
			}
		}
		let [a, b, c, d] = value;
		if a >= b && a >= c && a >= d {
			0
		} else if b >= c && b >= d {
			1
		} else if c >= d {
			2
		} else {
			3
		}
	}
}

/// Decodes one `width`×`height` ASTC block into `out` (row-major, top row
/// first; `width * height` texels). Illegal blocks and footprints outside
/// 4..=12 decode to opaque magenta.
pub fn decode(block: &[u8; 16], width: u8, height: u8, srgb: bool, out: &mut [Rgba8]) {
	let (w, h) = (usize::from(width), usize::from(height));
	let count = (w * h).min(out.len());
	let Some(out) = out.get_mut(..count) else {
		return;
	};
	if !(4..=12).contains(&w) || !(4..=12).contains(&h) || texels(block, w, h, srgb, out).is_none() {
		out.fill(ERROR);
	}
}

/// Decodes a void-extent block, `None` when illegal.
fn void_extent(block: u128, out: &mut [Rgba8]) -> Option<()> {
	if bits(block, 10, 2) != 3 {
		return None;
	}
	let (s0, s1) = (bits(block, 12, 13), bits(block, 25, 13));
	let (t0, t1) = (bits(block, 38, 13), bits(block, 51, 13));
	let all_ones = s0 == 0x1fff && s1 == 0x1fff && t0 == 0x1fff && t1 == 0x1fff;
	if (s0 >= s1 || t0 >= t1) && !all_ones {
		return None;
	}
	let hdr = bits(block, 9, 1) == 1;
	let mut color = [0; 4];
	for (i, c) in color.iter_mut().enumerate() {
		let value = bits(block, 64 + 16 * i as u32, 16) as u16;
		*c = if hdr {
			unit8(half(value))
		} else {
			(value >> 8) as u8
		};
	}
	out.fill(Rgba8(color));
	Some(())
}

/// The unquantized weights of each plane (0..=64), stored from the top of
/// the block bit-reversed.
fn grid_weights(value: u128, mode: Mode) -> Option<[[u8; GRID]; 2]> {
	let planes = usize::from(mode.dual) + 1;
	let mut raw = [0; MAX_WEIGHTS];
	let raw = raw.get_mut(..mode.width * mode.height * planes)?;
	sequence(value.reverse_bits(), 0, mode.level, raw);
	let table = WEIGHTS.get(mode.level)?;
	let mut weights = [[0; GRID]; 2];
	for (i, &q) in raw.iter().enumerate() {
		let plane = weights.get_mut(i % planes)?;
		*plane.get_mut(i / planes)? = *table.get(usize::from(q))?;
	}
	Some(weights)
}

/// The weights of each texel of a `w`×`h` block (row-major) and plane,
/// bilinearly infilled from the weight grids.
fn infill(mode: Mode, grids: &[[u8; GRID]; 2], w: usize, h: usize) -> [[u8; 2]; 144] {
	let planes = usize::from(mode.dual) + 1;
	let (gw, gh) = (mode.width as u32, mode.height as u32);
	let ds = (1024 + w as u32 / 2) / (w as u32 - 1);
	let dt = (1024 + h as u32 / 2) / (h as u32 - 1);
	let mut out = [[0; 2]; 144];
	for (i, texel) in out.iter_mut().take(w * h).enumerate() {
		let (s, t) = ((i % w) as u32, (i / w) as u32);
		let gs = (ds * s * (gw - 1) + 32) >> 6;
		let gt = (dt * t * (gh - 1) + 32) >> 6;
		let (fs, ft) = (gs & 0xf, gt & 0xf);
		let v0 = ((gs >> 4) + (gt >> 4) * gw) as usize;
		let w11 = (fs * ft + 8) >> 4;
		let factors = [16 + w11 - fs - ft, fs - w11, ft - w11, w11];
		let taps = [v0, v0 + 1, v0 + gw as usize, v0 + gw as usize + 1];
		for (weight, grid) in texel.iter_mut().zip(grids).take(planes) {
			let total: u32 = taps
				.iter()
				.zip(&factors)
				.map(|(&tap, &f)| u32::from(grid.get(tap).copied().unwrap_or(0)) * f)
				.sum();
			*weight = ((total + 8) >> 4) as u8;
		}
	}
	out
}

/// Decodes a block into `out`, `None` when the encoding is illegal.
fn texels(block: &[u8; 16], w: usize, h: usize, srgb: bool, out: &mut [Rgba8]) -> Option<()> {
	let value = u128::from_le_bytes(*block);
	let mode_bits = bits(value, 0, 11);
	if mode_bits & 0x1ff == 0x1fc {
		return void_extent(value, out);
	}
	let mode = Mode::parse(mode_bits)?;
	if mode.width > w || mode.height > h {
		return None;
	}
	let partitions = bits(value, 11, 2) + 1;
	if mode.dual && partitions == 4 {
		return None;
	}

	let weights = grid_weights(value, mode)?;

	// Color endpoint modes.
	let mut cems = [0u32; 4];
	let mut below = 128 - mode.bits;
	let mut extra = 0;
	if partitions == 1 {
		cems[0] = bits(value, 13, 4);
	} else {
		extra = 3 * partitions - 4;
		below -= extra;
		let encoded = bits(value, 23, 6) | (bits(value, below, extra) << 6);
		let class = encoded & 3;
		if class == 0 {
			cems.fill((encoded >> 2) & 0xf);
			below += extra;
			extra = 0;
		} else {
			for (i, cem) in cems.iter_mut().take(partitions as usize).enumerate() {
				let i = i as u32;
				let high = ((encoded >> (2 + i)) & 1) + class - 1;
				*cem = (high << 2) | ((encoded >> (2 + partitions + 2 * i)) & 3);
			}
		}
	}
	let cems = cems.get(..partitions as usize)?;
	let integers: u32 = cems.iter().map(|cem| ((cem >> 2) + 1) * 2).sum();
	if integers > 18 {
		return None;
	}
	let used = mode.bits + extra + if mode.dual { 2 } else { 0 };
	let space: u32 = if partitions == 1 { 111 } else { 99 };
	let available = space.saturating_sub(used);
	let level = (MIN_COLOR_LEVEL..LEVELS.len())
		.rev()
		.find(|&l| sequence_bits(integers, l) <= available)?;
	let mut colors = [0; 18];
	let colors = colors.get_mut(..integers as usize)?;
	sequence(value, if partitions == 1 { 17 } else { 29 }, level, colors);
	let table = COLORS.get(level)?;
	let mut endpoints = [Endpoints::default(); 4];
	let mut next = colors.iter();
	for (e, &cem) in endpoints.iter_mut().zip(cems) {
		let mut v = [0; 8];
		for slot in v.iter_mut().take((((cem >> 2) + 1) * 2) as usize) {
			*slot = i32::from(*table.get(usize::from(*next.next()?))?);
		}
		*e = Endpoints::new(cem, &v, srgb);
	}
	let second = if mode.dual {
		bits(value, below - 2, 2) as usize
	} else {
		4
	};

	// Texels.
	let partitioning = Partitioning::new(bits(value, 13, 10), partitions, w * h < 31);
	let infill = infill(mode, &weights, w, h);
	for (i, (texel, infill)) in out.iter_mut().zip(&infill).enumerate() {
		let p = if partitions == 1 {
			0
		} else {
			partitioning.select((i % w) as u32, (i / w) as u32)
		};
		let e = endpoints.get(p)?;
		let mut color = [0; 4];
		for (c, out) in color.iter_mut().enumerate() {
			let weight = i32::from(infill[usize::from(c == second)]);
			let (low, high) = (e.low[c], e.high[c]);
			let mixed = (low * (64 - weight) + high * weight + 32) >> 6;
			let hdr = if c == 3 { e.hdr_alpha } else { e.hdr };
			*out = if hdr { lns8(mixed) } else { (mixed >> 8) as u8 };
		}
		*texel = Rgba8(color);
	}
	Some(())
}

#[cfg(test)]
mod tests;
