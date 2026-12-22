//! The block compressions BC1–BC7 (S3TC/DXTn, RGTC, BPTC).
//!
//! BC1 with its 3-color punch-through mode, BC2 explicit alpha, BC3
//! interpolated alpha, BC4/BC5 one- and two-channel (unsigned and signed), BC6H
//! HDR (all 14 modes, unsigned and signed) and BC7 (all 8 modes). Each function
//! decodes one block into its 4×4 texels, row-major from the top. Interpolation
//! follows the D3D11 functional specification (BC6H/BC7 bit-exact with its
//! 64-scale weights; BC1–BC5 rounded to nearest). Every bit pattern decodes:
//! the reserved BC6H modes give black and the reserved BC7 mode transparent
//! black, as D3D specifies.

use aiden_color::{Rgba, Rgba8};

use crate::texture::{half, snorm8};

/// Subset of each texel (bit `i`) for the 64 two-subset partitions (BC6H
/// uses the first 32).
const P2: [u16; 64] = [
	0xcccc, 0x8888, 0xeeee, 0xecc8, 0xc880, 0xfeec, 0xfec8, 0xec80, 0xc800, 0xffec, 0xfe80, 0xe800,
	0xffe8, 0xff00, 0xfff0, 0xf000, 0xf710, 0x008e, 0x7100, 0x08ce, 0x008c, 0x7310, 0x3100, 0x8cce,
	0x088c, 0x3110, 0x6666, 0x366c, 0x17e8, 0x0ff0, 0x718e, 0x399c, 0xaaaa, 0xf0f0, 0x5a5a, 0x33cc,
	0x3c3c, 0x55aa, 0x9696, 0xa55a, 0x73ce, 0x13c8, 0x324c, 0x3bdc, 0x6996, 0xc33c, 0x9966, 0x0660,
	0x0272, 0x04e4, 0x4e40, 0x2720, 0xc936, 0x936c, 0x39c6, 0x639c, 0x9336, 0x9cc6, 0x817e, 0xe718,
	0xccf0, 0x0fcc, 0x7744, 0xee22,
];

/// The anchor texel of subset 1 for each two-subset partition.
const A2: [u8; 64] = [
	15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
	2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
	2, 15, 15, 15, 15, 15, 2, 2, 15,
];

/// Subset of each texel (bits `2i..2i+2`) for the 64 three-subset
/// partitions.
const P3: [u32; 64] = [
	0xaa685050, 0x6a5a5040, 0x5a5a4200, 0x5450a0a8, 0xa5a50000, 0xa0a05050, 0x5555a0a0, 0x5a5a5050,
	0xaa550000, 0xaa555500, 0xaaaa5500, 0x90909090, 0x94949494, 0xa4a4a4a4, 0xa9a59450, 0x2a0a4250,
	0xa5945040, 0x0a425054, 0xa5a5a500, 0x55a0a0a0, 0xa8a85454, 0x6a6a4040, 0xa4a45000, 0x1a1a0500,
	0x0050a4a4, 0xaaa59090, 0x14696914, 0x69691400, 0xa08585a0, 0xaa821414, 0x50a4a450, 0x6a5a0200,
	0xa9a58000, 0x5090a0a8, 0xa8a09050, 0x24242424, 0x00aa5500, 0x24924924, 0x24499224, 0x50a50a50,
	0x500aa550, 0xaaaa4444, 0x66660000, 0xa5a0a5a0, 0x50a050a0, 0x69286928, 0x44aaaa44, 0x66666600,
	0xaa444444, 0x54a854a8, 0x95809580, 0x96969600, 0xa85454a8, 0x80959580, 0xaa141414, 0x96960000,
	0xaaaa1414, 0xa05050a0, 0xa0a5a5a0, 0x96000000, 0x40804080, 0xa9a8a9a8, 0xaaaaaa44, 0x2a4a5254,
];

/// The anchor texels of subsets 1 and 2 for each three-subset partition.
const A3: [[u8; 2]; 64] = [
	[3, 15],
	[3, 8],
	[15, 8],
	[15, 3],
	[8, 15],
	[3, 15],
	[15, 3],
	[15, 8],
	[8, 15],
	[8, 15],
	[6, 15],
	[6, 15],
	[6, 15],
	[5, 15],
	[3, 15],
	[3, 8],
	[3, 15],
	[3, 8],
	[8, 15],
	[15, 3],
	[3, 15],
	[3, 8],
	[6, 15],
	[10, 8],
	[5, 3],
	[8, 15],
	[8, 6],
	[6, 10],
	[8, 15],
	[5, 15],
	[15, 10],
	[15, 8],
	[8, 15],
	[15, 3],
	[3, 15],
	[5, 10],
	[6, 10],
	[10, 8],
	[8, 9],
	[15, 10],
	[15, 6],
	[3, 15],
	[15, 8],
	[5, 15],
	[15, 3],
	[15, 6],
	[15, 6],
	[15, 8],
	[3, 15],
	[15, 3],
	[5, 15],
	[5, 15],
	[5, 15],
	[8, 15],
	[5, 15],
	[10, 15],
	[5, 15],
	[10, 15],
	[8, 15],
	[13, 15],
	[15, 3],
	[12, 15],
	[3, 15],
	[3, 8],
];

/// 2-bit index weights (of 64).
const W2: [i32; 4] = [0, 21, 43, 64];
/// 3-bit index weights (of 64).
const W3: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
/// 4-bit index weights (of 64).
const W4: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// A little-endian bit stream over one 128-bit block.
struct Bits(u128);

impl Bits {
	/// The next `count` (at most 16) bits.
	#[expect(clippy::cast_possible_truncation, reason = "masked to at most 16 bits")]
	const fn take(&mut self, count: u32) -> i32 {
		let value = (self.0 & ((1 << count) - 1)) as i32;
		self.0 >>= count;
		value
	}
}

/// Interpolates `a` toward `b` by `weight` of 64, rounded.
const fn lerp(a: i32, b: i32, weight: i32) -> i32 {
	(a * (64 - weight) + b * weight + 32) >> 6
}

/// A channel value clamped into a byte.
fn byte(value: i32) -> u8 {
	u8::try_from(value.clamp(0, 255)).unwrap_or(0)
}

/// The two 8-byte halves of a 16-byte block.
const fn halves(block: &[u8; 16]) -> ([u8; 8], [u8; 8]) {
	let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = *block;
	([a, b, c, d, e, f, g, h], [i, j, k, l, m, n, o, p])
}

/// The four colors of a BC1-style color block. `four` forces the 4-color
/// mode (BC2/BC3); otherwise `c0 <= c1` selects the 3-color mode, whose
/// fourth color is transparent black when `alpha` and opaque black when
/// not.
fn palette(block: [u8; 8], four: bool, alpha: bool) -> [Rgba8; 4] {
	let [a, b, c, d, ..] = block;
	let (c0, c1) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
	let split = |c: u16| {
		let c = i32::from(c);
		[(c >> 11) & 31, (c >> 5) & 63, c & 31]
	};
	let (p, q) = (split(c0), split(c1));
	// 5- and 6-bit values widened to 8 bits with rounding (`v · 255 / 31`,
	// `v · 255 / 63`), and the interpolated colors computed from the
	// unwidened values so they round once.
	let wide = |[r, g, b]: [i32; 3]| {
		Rgba8([byte((r * 527 + 23) >> 6), byte((g * 259 + 33) >> 6), byte((b * 527 + 23) >> 6), 255])
	};
	let third = |x: [i32; 3], y: [i32; 3]| {
		let [r, g, b] = [2 * x[0] + y[0], 2 * x[1] + y[1], 2 * x[2] + y[2]];
		Rgba8([
			byte((r * 351 + 61) >> 7),
			byte((g * 2763 + 1039) >> 11),
			byte((b * 351 + 61) >> 7),
			255,
		])
	};
	if four || c0 > c1 {
		[wide(p), wide(q), third(p, q), third(q, p)]
	} else {
		let [r, g, b] = [p[0] + q[0], p[1] + q[1], p[2] + q[2]];
		let mid = Rgba8([
			byte((r * 1053 + 125) >> 8),
			byte((g * 4145 + 1019) >> 11),
			byte((b * 1053 + 125) >> 8),
			255,
		]);
		let last = if alpha {
			Rgba8([0, 0, 0, 0])
		} else {
			Rgba8([0, 0, 0, 255])
		};
		[wide(p), wide(q), mid, last]
	}
}

/// Decodes a BC1-style color block into `out`.
fn color(block: [u8; 8], four: bool, alpha: bool, out: &mut [Rgba8; 16]) {
	let colors = palette(block, four, alpha);
	let [.., a, b, c, d] = block;
	let indices = u32::from_le_bytes([a, b, c, d]);
	for (i, texel) in out.iter_mut().enumerate() {
		*texel = colors[(indices >> (2 * i) & 3) as usize];
	}
}

/// The eight values of a BC3 alpha / BC4 channel block from its endpoints;
/// `low` and `high` are the 6-value mode's extremes.
fn ramp(e0: i32, e1: i32, low: i32, high: i32) -> [i32; 8] {
	// Rounds to nearest (halves away from −∞), exact for signed values too.
	let mix = |a: i32, b: i32, d: i32| (2 * (a * e0 + b * e1) + d).div_euclid(2 * d);
	if e0 > e1 {
		[e0, e1, mix(6, 1, 7), mix(5, 2, 7), mix(4, 3, 7), mix(3, 4, 7), mix(2, 5, 7), mix(1, 6, 7)]
	} else {
		[e0, e1, mix(4, 1, 5), mix(3, 2, 5), mix(2, 3, 5), mix(1, 4, 5), low, high]
	}
}

/// The 16 values of a BC3 alpha / BC4 channel block, as bytes (signed
/// values mapped through [`snorm8`]).
fn channel(block: [u8; 8], signed: bool) -> [u8; 16] {
	let [a, b, ..] = block;
	let values = if signed {
		let end = |v: u8| i32::from(v.cast_signed()).max(-127);
		ramp(end(a), end(b), -127, 127).map(|v| snorm8(v as f32 / 127.0))
	} else {
		ramp(i32::from(a), i32::from(b), 0, 255).map(byte)
	};
	let indices = u64::from_le_bytes(block) >> 16;
	let mut out = [0; 16];
	for (i, value) in out.iter_mut().enumerate() {
		*value = values[(indices >> (3 * i) & 7) as usize];
	}
	out
}

/// Decodes a BC1 block; `alpha` makes the 3-color mode's fourth color
/// transparent black rather than opaque black.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn bc1(block: &[u8; 8], alpha: bool, out: &mut [Rgba8; 16]) {
	color(*block, false, alpha, out);
}

/// Decodes a BC2 block (4-bit explicit alpha, then a 4-color BC1 block).
pub fn bc2(block: &[u8; 16], out: &mut [Rgba8; 16]) {
	let (alpha, rgb) = halves(block);
	color(rgb, true, false, out);
	let alpha = u64::from_le_bytes(alpha);
	for (i, texel) in out.iter_mut().enumerate() {
		texel.0[3] = (alpha >> (4 * i) & 15) as u8 * 17;
	}
}

/// Decodes a BC3 block (a BC4 alpha block, then a 4-color BC1 block).
pub fn bc3(block: &[u8; 16], out: &mut [Rgba8; 16]) {
	let (alpha, rgb) = halves(block);
	color(rgb, true, false, out);
	for (texel, a) in out.iter_mut().zip(channel(alpha, false)) {
		texel.0[3] = a;
	}
}

/// Decodes a BC4 block into `(r, 0, 0, 255)` texels.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn bc4(block: &[u8; 8], signed: bool, out: &mut [Rgba8; 16]) {
	for (texel, r) in out.iter_mut().zip(channel(*block, signed)) {
		*texel = Rgba8([r, 0, 0, 255]);
	}
}

/// Decodes a BC5 block (red then green BC4 blocks) into `(r, g, 0, 255)`
/// texels.
pub fn bc5(block: &[u8; 16], signed: bool, out: &mut [Rgba8; 16]) {
	let (red, green) = halves(block);
	let (red, green) = (channel(red, signed), channel(green, signed));
	for ((texel, r), g) in out.iter_mut().zip(red).zip(green) {
		*texel = Rgba8([r, g, 0, 255]);
	}
}

/// The BC6H mode codes (2 bits, or 5 when the low two are `1x`), in the
/// order of [`BC6H_LAYOUT`] (D3D modes 1–14).
const BC6H_MODES: [i32; 14] = [
	0b00, 0b01, 0b00010, 0b00110, 0b01010, 0b01110, 0b10010, 0b10110, 0b11010, 0b11110, 0b00011,
	0b00111, 0b01011, 0b01111,
];

/// Endpoint base bits per mode.
const BC6H_BASE: [u32; 14] = [10, 7, 11, 11, 11, 9, 8, 8, 8, 6, 10, 11, 12, 16];

/// Red, green and blue delta bits per mode.
const BC6H_DELTA: [[u32; 3]; 14] = [
	[5, 5, 5],
	[6, 6, 6],
	[5, 4, 4],
	[4, 5, 4],
	[4, 4, 5],
	[5, 5, 5],
	[6, 5, 5],
	[5, 6, 5],
	[5, 5, 6],
	[6, 6, 6],
	[10, 10, 10],
	[9, 9, 9],
	[8, 8, 8],
	[4, 4, 4],
];

/// Each mode's header fields after the mode code, in stream order:
/// `(field, shift, bits)`, where fields 0–3 are the red endpoints
/// w, x, y, z, 4–7 green, 8–11 blue and 12 the partition.
const BC6H_LAYOUT: [&[(u8, u8, u8)]; 14] = [
	// Code 0b00000
	&[
		(6, 4, 1),
		(10, 4, 1),
		(11, 4, 1),
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 5),
		(7, 4, 1),
		(6, 0, 4),
		(5, 0, 5),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 5),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 5),
		(11, 2, 1),
		(3, 0, 5),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b00001
	&[
		(6, 5, 1),
		(7, 4, 1),
		(7, 5, 1),
		(0, 0, 7),
		(11, 0, 1),
		(11, 1, 1),
		(10, 4, 1),
		(4, 0, 7),
		(10, 5, 1),
		(11, 2, 1),
		(6, 4, 1),
		(8, 0, 7),
		(11, 3, 1),
		(11, 5, 1),
		(11, 4, 1),
		(1, 0, 6),
		(6, 0, 4),
		(5, 0, 6),
		(7, 0, 4),
		(9, 0, 6),
		(10, 0, 4),
		(2, 0, 6),
		(3, 0, 6),
		(12, 0, 5),
	],
	// Code 0b00010
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 5),
		(0, 10, 1),
		(6, 0, 4),
		(5, 0, 4),
		(4, 10, 1),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 4),
		(8, 10, 1),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 5),
		(11, 2, 1),
		(3, 0, 5),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b00110
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 4),
		(0, 10, 1),
		(7, 4, 1),
		(6, 0, 4),
		(5, 0, 5),
		(4, 10, 1),
		(7, 0, 4),
		(9, 0, 4),
		(8, 10, 1),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 4),
		(11, 0, 1),
		(11, 2, 1),
		(3, 0, 4),
		(6, 4, 1),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b01010
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 4),
		(0, 10, 1),
		(10, 4, 1),
		(6, 0, 4),
		(5, 0, 4),
		(4, 10, 1),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 5),
		(8, 10, 1),
		(10, 0, 4),
		(2, 0, 4),
		(11, 1, 1),
		(11, 2, 1),
		(3, 0, 4),
		(11, 4, 1),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b01110
	&[
		(0, 0, 9),
		(10, 4, 1),
		(4, 0, 9),
		(6, 4, 1),
		(8, 0, 9),
		(11, 4, 1),
		(1, 0, 5),
		(7, 4, 1),
		(6, 0, 4),
		(5, 0, 5),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 5),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 5),
		(11, 2, 1),
		(3, 0, 5),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b10010
	&[
		(0, 0, 8),
		(7, 4, 1),
		(10, 4, 1),
		(4, 0, 8),
		(11, 2, 1),
		(6, 4, 1),
		(8, 0, 8),
		(11, 3, 1),
		(11, 4, 1),
		(1, 0, 6),
		(6, 0, 4),
		(5, 0, 5),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 5),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 6),
		(3, 0, 6),
		(12, 0, 5),
	],
	// Code 0b10110
	&[
		(0, 0, 8),
		(11, 0, 1),
		(10, 4, 1),
		(4, 0, 8),
		(6, 5, 1),
		(6, 4, 1),
		(8, 0, 8),
		(7, 5, 1),
		(11, 4, 1),
		(1, 0, 5),
		(7, 4, 1),
		(6, 0, 4),
		(5, 0, 6),
		(7, 0, 4),
		(9, 0, 5),
		(11, 1, 1),
		(10, 0, 4),
		(2, 0, 5),
		(11, 2, 1),
		(3, 0, 5),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b11010
	&[
		(0, 0, 8),
		(11, 1, 1),
		(10, 4, 1),
		(4, 0, 8),
		(10, 5, 1),
		(6, 4, 1),
		(8, 0, 8),
		(11, 5, 1),
		(11, 4, 1),
		(1, 0, 5),
		(7, 4, 1),
		(6, 0, 4),
		(5, 0, 5),
		(11, 0, 1),
		(7, 0, 4),
		(9, 0, 6),
		(10, 0, 4),
		(2, 0, 5),
		(11, 2, 1),
		(3, 0, 5),
		(11, 3, 1),
		(12, 0, 5),
	],
	// Code 0b11110
	&[
		(0, 0, 6),
		(7, 4, 1),
		(11, 0, 1),
		(11, 1, 1),
		(10, 4, 1),
		(4, 0, 6),
		(6, 5, 1),
		(10, 5, 1),
		(11, 2, 1),
		(6, 4, 1),
		(8, 0, 6),
		(7, 5, 1),
		(11, 3, 1),
		(11, 5, 1),
		(11, 4, 1),
		(1, 0, 6),
		(6, 0, 4),
		(5, 0, 6),
		(7, 0, 4),
		(9, 0, 6),
		(10, 0, 4),
		(2, 0, 6),
		(3, 0, 6),
		(12, 0, 5),
	],
	// Code 0b00011
	&[(0, 0, 10), (4, 0, 10), (8, 0, 10), (1, 0, 10), (5, 0, 10), (9, 0, 10)],
	// Code 0b00111
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 9),
		(0, 10, 1),
		(5, 0, 9),
		(4, 10, 1),
		(9, 0, 9),
		(8, 10, 1),
	],
	// Code 0b01011
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 8),
		(0, 11, 1),
		(0, 10, 1),
		(5, 0, 8),
		(4, 11, 1),
		(4, 10, 1),
		(9, 0, 8),
		(8, 11, 1),
		(8, 10, 1),
	],
	// Code 0b01111
	&[
		(0, 0, 10),
		(4, 0, 10),
		(8, 0, 10),
		(1, 0, 4),
		(0, 15, 1),
		(0, 14, 1),
		(0, 13, 1),
		(0, 12, 1),
		(0, 11, 1),
		(0, 10, 1),
		(5, 0, 4),
		(4, 15, 1),
		(4, 14, 1),
		(4, 13, 1),
		(4, 12, 1),
		(4, 11, 1),
		(4, 10, 1),
		(9, 0, 4),
		(8, 15, 1),
		(8, 14, 1),
		(8, 13, 1),
		(8, 12, 1),
		(8, 11, 1),
		(8, 10, 1),
	],
];

/// Sign-extends the low `bits` of `value`.
const fn extend(value: i32, bits: u32) -> i32 {
	let shift = 32 - bits;
	(value << shift) >> shift
}

/// A BC6H endpoint widened to 16 bits (17 signed).
const fn unquantize(value: i32, bits: u32, signed: bool) -> i32 {
	if signed {
		if bits >= 16 {
			return value;
		}
		let magnitude = value.abs();
		let unq = if magnitude == 0 {
			0
		} else if magnitude >= (1 << (bits - 1)) - 1 {
			0x7fff
		} else {
			((magnitude << 15) + 0x4000) >> (bits - 1)
		};
		if value < 0 { -unq } else { unq }
	} else if bits >= 15 {
		value
	} else if value == 0 {
		0
	} else if value == (1 << bits) - 1 {
		0xffff
	} else {
		((value << 16) + 0x8000) >> bits
	}
}

/// An interpolated BC6H value as a half float's bits.
fn finish(value: i32, signed: bool) -> f32 {
	let bits = if signed {
		let magnitude = (value.abs() * 31) >> 5;
		if value < 0 && magnitude > 0 {
			magnitude | 0x8000
		} else {
			magnitude
		}
	} else {
		(value * 31) >> 6
	};
	half(u16::try_from(bits).unwrap_or(0))
}

/// Decodes a BC6H block into linear `[r, g, b, 1]` texels (reserved modes
/// give black).
pub fn bc6h(block: &[u8; 16], signed: bool, out: &mut [Rgba; 16]) {
	let mut bits = Bits(u128::from_le_bytes(*block));
	let mut code = bits.take(2);
	if code > 1 {
		code |= bits.take(3) << 2;
	}
	let Some(mode) = BC6H_MODES.iter().position(|&c| c == code) else {
		*out = [Rgba([0.0, 0.0, 0.0, 1.0]); 16];
		return;
	};
	let mut fields = [0; 13];
	for &(field, shift, count) in BC6H_LAYOUT[mode] {
		if let Some(slot) = fields.get_mut(usize::from(field)) {
			*slot |= bits.take(u32::from(count)) << shift;
		}
	}
	let two = mode < 10;
	let ends = if two { 4 } else { 2 };
	let base = BC6H_BASE[mode];
	let delta = BC6H_DELTA[mode];
	let transformed = mode != 9 && mode != 10;
	// Endpoints per channel: w, x (subset 0), y, z (subset 1).
	let mut endpoints = [[0; 4]; 3];
	for (c, ends_c) in endpoints.iter_mut().enumerate() {
		let fields = &fields[c * 4..c * 4 + 4];
		ends_c.copy_from_slice(fields);
		if signed {
			ends_c[0] = extend(ends_c[0], base);
		}
		let w = ends_c[0];
		for e in &mut ends_c[1..ends] {
			if transformed || signed {
				*e = extend(*e, delta[c]);
			}
			if transformed {
				*e = (*e + w) & ((1 << base) - 1);
				if signed {
					*e = extend(*e, base);
				}
			}
		}
		for e in &mut ends_c[..ends] {
			*e = unquantize(*e, base, signed);
		}
	}
	let partition = fields[12] as usize & 31;
	let (weights, index_bits): (&[i32], u32) = if two { (&W3, 3) } else { (&W4, 4) };
	for (i, texel) in out.iter_mut().enumerate() {
		let subset = if two {
			usize::from(P2[partition] >> i & 1)
		} else {
			0
		};
		let anchor = i == 0 || (subset == 1 && i == usize::from(A2[partition]));
		let index = bits.take(index_bits - u32::from(anchor)) as usize;
		let weight = weights.get(index).copied().unwrap_or(0);
		let mut rgb = [0.0; 3];
		for (value, e) in rgb.iter_mut().zip(&endpoints) {
			*value = finish(lerp(e[subset * 2], e[subset * 2 + 1], weight), signed);
		}
		*texel = Rgba([rgb[0], rgb[1], rgb[2], 1.0]);
	}
}

/// Reads the `ends` endpoints of a BC7 block of `mode` (after its partition,
/// rotation and index selection) with their p-bits, widened to 8 bits
/// (alpha 255 when the mode has none).
fn bc7_endpoints(bits: &mut Bits, mode: usize, ends: usize) -> [[i32; 4]; 6] {
	let color_bits = [4, 6, 5, 7, 5, 7, 7, 5][mode];
	let alpha_bits = [0, 0, 0, 0, 6, 8, 7, 5][mode];
	let mut endpoints = [[0i32; 4]; 6];
	for c in 0..3 {
		for e in &mut endpoints[..ends] {
			e[c] = bits.take(color_bits);
		}
	}
	if alpha_bits > 0 {
		for e in &mut endpoints[..ends] {
			e[3] = bits.take(alpha_bits);
		}
	}
	let pbit = u32::from(matches!(mode, 0 | 1 | 3 | 6 | 7));
	if mode == 1 {
		let shared = [bits.take(1), bits.take(1)];
		for (i, e) in endpoints[..ends].iter_mut().enumerate() {
			for c in &mut e[..3] {
				*c = *c << 1 | shared[i / 2];
			}
		}
	} else if pbit == 1 {
		for e in &mut endpoints[..ends] {
			let p = bits.take(1);
			for c in e.iter_mut() {
				*c = *c << 1 | p;
			}
		}
	}
	for e in &mut endpoints[..ends] {
		for (c, value) in e.iter_mut().enumerate() {
			let precision = if c < 3 { color_bits } else { alpha_bits } + pbit;
			if c == 3 && alpha_bits == 0 {
				*value = 255;
			} else {
				*value <<= 8 - precision;
				*value |= *value >> precision;
			}
		}
	}
	endpoints
}

/// Decodes a BC7 block (the reserved mode 8 gives transparent black).
pub fn bc7(block: &[u8; 16], out: &mut [Rgba8; 16]) {
	let value = u128::from_le_bytes(*block);
	let mode = value.trailing_zeros();
	if mode >= 8 {
		*out = [Rgba8([0; 4]); 16];
		return;
	}
	let mut bits = Bits(value >> (mode + 1));
	let mode = mode as usize;
	let subsets = match mode {
		0 | 2 => 3,
		1 | 3 | 7 => 2,
		_ => 1,
	};
	let partition = match mode {
		0 => bits.take(4),
		1 | 2 | 3 | 7 => bits.take(6),
		_ => 0,
	} as usize;
	let (rotation, selection) = match mode {
		4 => (bits.take(2), bits.take(1)),
		5 => (bits.take(2), 0),
		_ => (0, 0),
	};
	let endpoints = bc7_endpoints(&mut bits, mode, subsets * 2);
	let subset_of = |i: usize| match subsets {
		3 => (P3[partition] >> (2 * i) & 3) as usize,
		2 => usize::from(P2[partition] >> i & 1),
		_ => 0,
	};
	let anchor = |i: usize| {
		i == 0
			|| match subsets {
				3 => A3[partition].contains(&(i as u8)),
				2 => i == usize::from(A2[partition]),
				_ => false,
			}
	};
	let index_bits = match mode {
		0 | 1 => 3,
		6 => 4,
		_ => 2,
	};
	let mut primary = [0; 16];
	for (i, index) in primary.iter_mut().enumerate() {
		*index = bits.take(index_bits - u32::from(anchor(i)));
	}
	let secondary_bits = match mode {
		4 => 3,
		5 => 2,
		_ => 0,
	};
	let weights = |count: u32| -> &'static [i32] {
		match count {
			2 => &W2,
			3 => &W3,
			_ => &W4,
		}
	};
	for (i, texel) in out.iter_mut().enumerate() {
		let s = subset_of(i);
		let (e0, e1) = (endpoints[s * 2], endpoints[s * 2 + 1]);
		let primary_weight = weights(index_bits)
			.get(primary[i] as usize)
			.copied()
			.unwrap_or(0);
		let (color_weight, alpha_weight) = if secondary_bits == 0 {
			(primary_weight, primary_weight)
		} else {
			let index = bits.take(secondary_bits - u32::from(i == 0)) as usize;
			let secondary = weights(secondary_bits).get(index).copied().unwrap_or(0);
			if selection == 0 {
				(primary_weight, secondary)
			} else {
				(secondary, primary_weight)
			}
		};
		let mut px = [0; 4];
		for (c, value) in px.iter_mut().enumerate() {
			let weight = if c < 3 { color_weight } else { alpha_weight };
			*value = lerp(e0[c], e1[c], weight);
		}
		match rotation {
			1 => px.swap(0, 3),
			2 => px.swap(1, 3),
			3 => px.swap(2, 3),
			_ => {},
		}
		*texel = Rgba8(px.map(byte));
	}
}

#[cfg(test)]
mod tests {
	use aiden_color::{Rgba, Rgba8};

	use super::*;

	/// A block's texels as RGBA bytes.
	fn bytes(texels: &[Rgba8; 16]) -> Vec<u8> {
		texels.iter().flat_map(|t| t.0).collect()
	}

	/// A BC1 block of two RGB565 endpoints and 2-bit indices, texel 0 first.
	fn bc1_block(c0: u16, c1: u16, indices: [u32; 16]) -> [u8; 8] {
		let bits = indices
			.iter()
			.enumerate()
			.fold(0u32, |acc, (i, &v)| acc | v << (2 * i));
		let mut block = [0; 8];
		block[..2].copy_from_slice(&c0.to_le_bytes());
		block[2..4].copy_from_slice(&c1.to_le_bytes());
		block[4..].copy_from_slice(&bits.to_le_bytes());
		block
	}

	/// A BC4 block of two endpoints and 3-bit indices, texel 0 first.
	fn bc4_block(e0: u8, e1: u8, indices: [u64; 16]) -> [u8; 8] {
		let bits = indices
			.iter()
			.enumerate()
			.fold(0u64, |acc, (i, &v)| acc | v << (3 * i));
		let mut block = (bits << 16).to_le_bytes();
		block[0] = e0;
		block[1] = e1;
		block
	}

	/// Indices `0, 1, 2, 3, 0, 1, …`.
	const RAMP4: [u32; 16] = [0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3];
	/// Indices `0..8` twice.
	const RAMP8: [u64; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7];

	#[test]
	fn bc1_four_color_mode_interpolates_thirds() {
		let block = bc1_block(0xf800, 0x001f, RAMP4);
		let colors = [[255, 0, 0, 255], [0, 0, 255, 255], [170, 0, 85, 255], [85, 0, 170, 255]];
		for alpha in [false, true] {
			let mut out = [Rgba8::default(); 16];
			bc1(&block, alpha, &mut out);
			for (i, texel) in out.iter().enumerate() {
				assert_eq!(texel.0, colors[i % 4]);
			}
		}
	}

	#[test]
	fn bc1_three_color_mode_halves_and_black() {
		let block = bc1_block(0x001f, 0xf800, RAMP4);
		for (alpha, black) in [(false, [0, 0, 0, 255]), (true, [0, 0, 0, 0])] {
			let mut out = [Rgba8::default(); 16];
			bc1(&block, alpha, &mut out);
			let colors = [[0, 0, 255, 255], [255, 0, 0, 255], [128, 0, 128, 255], black];
			for (i, texel) in out.iter().enumerate() {
				assert_eq!(texel.0, colors[i % 4]);
			}
		}
	}

	#[test]
	fn bc2_explicit_alpha_and_four_color_mode() {
		let mut block = [0; 16];
		block[..8].copy_from_slice(&0xfedc_ba98_7654_3210u64.to_le_bytes());
		// c0 <= c1 would be 3-color mode in BC1; BC2 always uses four colors.
		block[8..].copy_from_slice(&bc1_block(0x001f, 0xf800, RAMP4));
		let mut out = [Rgba8::default(); 16];
		bc2(&block, &mut out);
		let colors = [[0, 0, 255], [255, 0, 0], [85, 0, 170], [170, 0, 85]];
		for (i, texel) in out.iter().enumerate() {
			let [r, g, b] = colors[i % 4];
			assert_eq!(texel.0, [r, g, b, i as u8 * 17]);
		}
	}

	#[test]
	fn bc3_alpha_eight_and_six_value_modes() {
		let color = bc1_block(0xffff, 0xffff, [0; 16]);
		for (e0, e1, expected) in [
			(255, 0, [255, 0, 219, 182, 146, 109, 73, 36]),
			(0, 255, [0, 255, 51, 102, 153, 204, 0, 255]),
		] {
			let mut block = [0; 16];
			block[..8].copy_from_slice(&bc4_block(e0, e1, RAMP8));
			block[8..].copy_from_slice(&color);
			let mut out = [Rgba8::default(); 16];
			bc3(&block, &mut out);
			for (i, texel) in out.iter().enumerate() {
				assert_eq!(texel.0, [255, 255, 255, expected[i % 8]]);
			}
		}
	}

	#[test]
	fn bc4_unsigned_and_signed() {
		let mut out = [Rgba8::default(); 16];
		bc4(&bc4_block(255, 0, RAMP8), false, &mut out);
		let expected = [255, 0, 219, 182, 146, 109, 73, 36];
		for (i, texel) in out.iter().enumerate() {
			assert_eq!(texel.0, [expected[i % 8], 0, 0, 255]);
		}
		// 127 and -128 (read as -127): -127..=127 maps onto 0..=255.
		bc4(&bc4_block(0x7f, 0x80, RAMP8), true, &mut out);
		let expected = [255, 0, 219, 182, 146, 109, 73, 36];
		for (i, texel) in out.iter().enumerate() {
			assert_eq!(texel.0, [expected[i % 8], 0, 0, 255]);
		}
		// Six-value mode: index 6 and 7 are -1 and +1; 0 is mid-gray.
		let mut indices = [0; 16];
		indices[..2].copy_from_slice(&[6, 7]);
		bc4(&bc4_block(0x00, 0x00, indices), true, &mut out);
		assert_eq!([out[0].0[0], out[1].0[0], out[2].0[0]], [0, 255, 128]);
	}

	#[test]
	fn bc5_unsigned_and_signed() {
		let mut block = [0; 16];
		block[..8].copy_from_slice(&bc4_block(200, 100, [0; 16]));
		block[8..].copy_from_slice(&bc4_block(100, 200, [5; 16]));
		let mut out = [Rgba8::default(); 16];
		bc5(&block, false, &mut out);
		// 6-value mode index 5: (100 + 4 · 200) / 5 = 180.
		assert!(out.iter().all(|t| t.0 == [200, 180, 0, 255]));
		let mut block = [0; 16];
		block[..8].copy_from_slice(&bc4_block(0x81, 0x7f, [0; 16]));
		block[8..].copy_from_slice(&bc4_block(0x00, 0x7f, [1; 16]));
		bc5(&block, true, &mut out);
		assert!(out.iter().all(|t| t.0 == [0, 255, 0, 255]));
	}

	/// Decodes a BC6H block and checks every texel's RGB bits.
	fn check_bc6h(block: [u8; 16], signed: bool, expected: [u32; 48]) {
		let mut out = [Rgba::default(); 16];
		bc6h(&block, signed, &mut out);
		for (i, texel) in out.iter().enumerate() {
			assert_eq!(texel.0[3], 1.0);
			for (c, value) in texel.0[..3].iter().enumerate() {
				assert_eq!(value.to_bits(), expected[i * 3 + c], "texel {i} channel {c}");
			}
		}
	}

	// Vectors from the bcdec reference decoder (`bcdec_bc6h_float`).

	#[test]
	fn bc6h_mode1() {
		// mode 1 (two subsets, 10.555 deltas).
		check_bc6h(
			[
				0x50, 0xf2, 0x26, 0x65, 0xa6, 0x0c, 0x12, 0xd2, 0x89, 0x18, 0x5d, 0x95, 0x0e, 0xe8,
				0x81, 0x36,
			],
			false,
			[
				0x45c40000, 0x40d22000, 0x446a2000, 0x45b64000, 0x40bfc000, 0x446ec000, 0x45ca8000,
				0x40dae000, 0x44680000, 0x45b64000, 0x40bfc000, 0x446ec000, 0x45bcc000, 0x40c86000,
				0x446ca000, 0x45afa000, 0x40b70000, 0x44710000, 0x45d12000, 0x40e38000, 0x4465c000,
				0x45d7a000, 0x40ec4000, 0x4463a000, 0x45bcc000, 0x40c86000, 0x446ca000, 0x45afa000,
				0x40b70000, 0x44710000, 0x45c40000, 0x40d22000, 0x446a2000, 0x45e72000, 0x41038000,
				0x4499e000, 0x45bcc000, 0x40c86000, 0x446ca000, 0x45afa000, 0x40b70000, 0x44710000,
				0x45a7e000, 0x40f62000, 0x44574000, 0x45e72000, 0x41038000, 0x4499e000,
			],
		);
	}

	#[test]
	fn bc6h_mode11() {
		// mode 11 (one subset, 10-bit endpoints).
		check_bc6h(
			[
				0x03, 0x16, 0x6f, 0x6b, 0x11, 0x3d, 0x17, 0x8d, 0x6c, 0x0f, 0xd3, 0x90, 0x1f, 0xf2,
				0x39, 0xa1,
			],
			false,
			[
				0x3f4ee000, 0x3fbde000, 0x3b5e4000, 0x3f4ee000, 0x3fbde000, 0x3b5e4000, 0x4615a000,
				0x3acec000, 0x3c46a000, 0x3aabe000, 0x431e2000, 0x3abf4000, 0x3cfd6000, 0x416e0000,
				0x3b0ec000, 0x447ac000, 0x3bf9e000, 0x3c0fa000, 0x3aabe000, 0x431e2000, 0x3abf4000,
				0x4172a000, 0x3e2f0000, 0x3ba7a000, 0x4615a000, 0x3acec000, 0x3c46a000, 0x3b628000,
				0x42992000, 0x3ad7c000, 0x3c46c000, 0x41f30000, 0x3af64000, 0x4615a000, 0x3acec000,
				0x3c46a000, 0x4172a000, 0x3e2f0000, 0x3ba7a000, 0x3cfd6000, 0x416e0000, 0x3b0ec000,
				0x3b628000, 0x42992000, 0x3ad7c000, 0x4256e000, 0x3d88c000, 0x3bc64000,
			],
		);
	}

	#[test]
	fn bc6h_signed() {
		// signed mode 13 (12.8 endpoints).
		check_bc6h(
			[
				0xab, 0x95, 0xf2, 0x0f, 0x93, 0x95, 0x65, 0x0c, 0xf9, 0x38, 0x0b, 0x8e, 0xdb, 0x22,
				0x4a, 0x6b,
			],
			true,
			[
				0x40e80000, 0xb7710000, 0x42c2e000, 0x40790000, 0x37878000, 0x42e50000, 0x40bfc000,
				0xb65c0000, 0x42cf2000, 0x40f18000, 0xb78e0000, 0x42bfe000, 0x40a12000, 0x36ac0000,
				0x42d8a000, 0x41102000, 0xb7d50000, 0x42b68000, 0x40826000, 0x37630000, 0x42e22000,
				0x40bfc000, 0xb65c0000, 0x42cf2000, 0x40a12000, 0x36ac0000, 0x42d8a000, 0x408e4000,
				0x372d0000, 0x42de6000, 0x40fae000, 0xb7a40000, 0x42bd0000, 0x40fae000, 0xb7a40000,
				0x42bd0000, 0x40aaa000, 0x36280000, 0x42d5c000, 0x40e80000, 0xb7710000, 0x42c2e000,
				0x40a12000, 0x36ac0000, 0x42d8a000, 0x40d2c000, 0xb70e0000, 0x42c96000,
			],
		);
	}

	#[test]
	fn bc6h_reserved_mode_is_black() {
		let mut out = [Rgba([9.0; 4]); 16];
		bc6h(&[0b10011; 16], false, &mut out);
		assert!(out.iter().all(|t| *t == Rgba::BLACK));
	}

	/// BC7 blocks of each mode 0–7 with texels from the bcdec reference
	/// decoder.
	const BC7: [([u8; 16], [u8; 64]); 8] = [
		(
			[
				0x25, 0x8a, 0x1e, 0x92, 0x4e, 0x8f, 0xd0, 0xae, 0x2e, 0x1a, 0x94, 0x92, 0xa3, 0x30,
				0x5f, 0x18,
			],
			[
				0x23, 0x50, 0x68, 0xff, 0x36, 0x5e, 0x6c, 0xff, 0x23, 0x50, 0x68, 0xff, 0x23, 0x50,
				0x68, 0xff, 0x86, 0x82, 0xc1, 0xff, 0x19, 0x49, 0x65, 0xff, 0x23, 0x50, 0x68, 0xff,
				0x5b, 0x9e, 0x57, 0xff, 0x00, 0x42, 0x10, 0xff, 0x42, 0x61, 0x67, 0xff, 0xde, 0x7a,
				0x6e, 0xff, 0xf7, 0x73, 0x73, 0xff, 0x2c, 0x57, 0x4a, 0xff, 0x00, 0x42, 0x10, 0xff,
				0x8e, 0x90, 0x60, 0xff, 0x42, 0xa5, 0x52, 0xff,
			],
		),
		(
			[
				0x8e, 0xb6, 0x10, 0x90, 0x0f, 0x9e, 0x34, 0x7f, 0xae, 0x88, 0x6d, 0xc6, 0x50, 0x77,
				0x95, 0xec,
			],
			[
				0x83, 0x84, 0xf5, 0xff, 0x27, 0xcc, 0xea, 0xff, 0x56, 0x2d, 0x60, 0xff, 0x18, 0x26,
				0x36, 0xff, 0x27, 0xcc, 0xea, 0xff, 0xdb, 0x3e, 0xff, 0xff, 0x2c, 0x29, 0x43, 0xff,
				0x69, 0x30, 0x6e, 0xff, 0x3f, 0x2b, 0x51, 0xff, 0x7d, 0x32, 0x7b, 0xff, 0x45, 0xb5,
				0xee, 0xff, 0xa0, 0x6c, 0xf8, 0xff, 0x18, 0x26, 0x36, 0xff, 0x18, 0x26, 0x36, 0xff,
				0x83, 0x84, 0xf5, 0xff, 0x0a, 0xe3, 0xe7, 0xff,
			],
		),
		(
			[
				0x74, 0x5c, 0x4c, 0x3f, 0xcb, 0x2e, 0xb2, 0xc7, 0x3e, 0x14, 0x93, 0x4c, 0x86, 0x7e,
				0xe0, 0x57,
			],
			[
				0x73, 0xef, 0x08, 0xff, 0x73, 0xef, 0x08, 0xff, 0xc4, 0xea, 0x42, 0xff, 0x4a, 0xce,
				0x31, 0xff, 0x8c, 0x10, 0x29, 0xff, 0xff, 0xf7, 0x4a, 0xff, 0xff, 0xf7, 0x4a, 0xff,
				0xce, 0xc6, 0x31, 0xff, 0x4a, 0xce, 0x31, 0xff, 0x4a, 0xce, 0x31, 0xff, 0x94, 0xf7,
				0xce, 0xff, 0x94, 0xf7, 0xce, 0xff, 0xff, 0xf7, 0x4a, 0xff, 0xa7, 0xe7, 0x9a, 0xff,
				0xa7, 0xe7, 0x9a, 0xff, 0xce, 0xc6, 0x31, 0xff,
			],
		),
		(
			[
				0xb8, 0x72, 0x49, 0x9b, 0xfa, 0x12, 0x1e, 0x83, 0x6b, 0x2a, 0xc1, 0x57, 0x26, 0xee,
				0x7d, 0x6b,
			],
			[
				0x94, 0xaf, 0x31, 0xff, 0xb9, 0x97, 0x35, 0xff, 0x71, 0x8c, 0x77, 0xff, 0x36, 0x62,
				0x82, 0xff, 0xb0, 0xb7, 0x6a, 0xff, 0x48, 0xe0, 0x2a, 0xff, 0xb0, 0xb7, 0x6a, 0xff,
				0xeb, 0xe1, 0x5f, 0xff, 0x71, 0x8c, 0x77, 0xff, 0xeb, 0xe1, 0x5f, 0xff, 0x48, 0xe0,
				0x2a, 0xff, 0x71, 0x8c, 0x77, 0xff, 0xeb, 0xe1, 0x5f, 0xff, 0xb0, 0xb7, 0x6a, 0xff,
				0x6d, 0xc8, 0x2e, 0xff, 0x94, 0xaf, 0x31, 0xff,
			],
		),
		(
			[
				0x10, 0xf6, 0xab, 0x13, 0xc3, 0x8e, 0x92, 0xca, 0xe0, 0xd1, 0x50, 0x57, 0xb1, 0x59,
				0x98, 0x7f,
			],
			[
				0xb5, 0x52, 0x8c, 0xef, 0xe7, 0x41, 0x33, 0xd9, 0xb5, 0x52, 0x8c, 0xb8, 0xcd, 0x4a,
				0x61, 0xcf, 0xcd, 0x4a, 0x61, 0xb8, 0xcd, 0x4a, 0x61, 0xd9, 0xe7, 0x41, 0x33, 0xc2,
				0xcd, 0x4a, 0x61, 0xb8, 0xb5, 0x52, 0x8c, 0xe4, 0xb5, 0x52, 0x8c, 0xcf, 0xff, 0x39,
				0x08, 0xe4, 0xff, 0x39, 0x08, 0xc2, 0xb5, 0x52, 0x8c, 0xe4, 0xe7, 0x41, 0x33, 0xa2,
				0xe7, 0x41, 0x33, 0xa2, 0xcd, 0x4a, 0x61, 0xcf,
			],
		),
		(
			[
				0xa0, 0xcc, 0x74, 0x11, 0xd7, 0x17, 0xf1, 0x45, 0x79, 0xb2, 0xaa, 0x10, 0x0f, 0xbb,
				0xb3, 0x4f,
			],
			[
				0x99, 0x6e, 0xfb, 0x8b, 0xd3, 0x51, 0x44, 0x70, 0xd3, 0x7c, 0x44, 0x70, 0x99, 0x7c,
				0xfb, 0x8b, 0xac, 0x51, 0xbf, 0x82, 0xc0, 0x5f, 0x80, 0x79, 0xac, 0x51, 0xbf, 0x82,
				0xac, 0x5f, 0xbf, 0x82, 0xac, 0x51, 0xbf, 0x82, 0xac, 0x7c, 0xbf, 0x82, 0xac, 0x51,
				0xbf, 0x82, 0xac, 0x5f, 0xbf, 0x82, 0x99, 0x51, 0xfb, 0x8b, 0xc0, 0x51, 0x80, 0x79,
				0x99, 0x7c, 0xfb, 0x8b, 0xc0, 0x6e, 0x80, 0x79,
			],
		),
		(
			[
				0xc0, 0x93, 0xfe, 0xae, 0xd2, 0x72, 0x48, 0xb7, 0x62, 0xe3, 0xab, 0x58, 0x05, 0xf0,
				0x76, 0x5a,
			],
			[
				0x59, 0xe5, 0xad, 0x4b, 0x92, 0xb0, 0x82, 0x58, 0x71, 0xd0, 0x9c, 0x51, 0xea, 0x5e,
				0x40, 0x6c, 0xc8, 0x7d, 0x59, 0x64, 0xbe, 0x87, 0x61, 0x62, 0xa7, 0x9d, 0x73, 0x5d,
				0x85, 0xbc, 0x8c, 0x55, 0x85, 0xbc, 0x8c, 0x55, 0x4f, 0xef, 0xb5, 0x49, 0x4f, 0xef,
				0xb5, 0x49, 0xf4, 0x54, 0x38, 0x6e, 0x92, 0xb0, 0x82, 0x58, 0x9c, 0xa6, 0x7a, 0x5a,
				0xbe, 0x87, 0x61, 0x62, 0x85, 0xbc, 0x8c, 0x55,
			],
		),
		(
			[
				0x80, 0x9c, 0x1d, 0x7e, 0x0f, 0x37, 0xc4, 0x49, 0x21, 0xbd, 0x3f, 0x65, 0x64, 0xea,
				0xdf, 0x7f,
			],
			[
				0x82, 0x38, 0x40, 0xa6, 0xb6, 0x1c, 0x3c, 0x7d, 0x18, 0x71, 0x49, 0xfb, 0xf3, 0x18,
				0x08, 0x9a, 0x82, 0x38, 0x40, 0xa6, 0xeb, 0x15, 0x1d, 0x97, 0xdb, 0x10, 0x49, 0x92,
				0xdb, 0x10, 0x49, 0x92, 0xeb, 0x15, 0x1d, 0x97, 0xdb, 0x10, 0x49, 0x92, 0xeb, 0x15,
				0x1d, 0x97, 0x18, 0x71, 0x49, 0xfb, 0xdb, 0x10, 0x49, 0x92, 0x18, 0x71, 0x49, 0xfb,
				0x18, 0x71, 0x49, 0xfb, 0x82, 0x38, 0x40, 0xa6,
			],
		),
	];

	#[test]
	fn bc7_every_mode() {
		for (mode, (block, expected)) in BC7.iter().enumerate() {
			assert_eq!(block[0].trailing_zeros() as usize, mode);
			let mut out = [Rgba8::default(); 16];
			bc7(block, &mut out);
			assert_eq!(bytes(&out), expected.to_vec(), "mode {mode}");
		}
	}

	#[test]
	fn bc7_reserved_mode_is_transparent_black() {
		let mut out = [Rgba8([9; 4]); 16];
		bc7(&[0; 16], &mut out);
		assert!(out.iter().all(|t| t.0 == [0; 4]));
	}

	#[test]
	fn arbitrary_blocks_never_panic() {
		let mut state = 0x9e37_79b9_7f4a_7c15u64;
		let mut texels = [Rgba8::default(); 16];
		let mut linear = [Rgba::default(); 16];
		for _ in 0..4096 {
			let mut block = [0; 16];
			for byte in &mut block {
				state ^= state << 13;
				state ^= state >> 7;
				state ^= state << 17;
				*byte = state as u8;
			}
			bc7(&block, &mut texels);
			bc6h(&block, false, &mut linear);
			bc6h(&block, true, &mut linear);
			bc5(&block, true, &mut texels);
			bc3(&block, &mut texels);
		}
	}
}
