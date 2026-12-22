//! ETC1, ETC2 and EAC block decoding (Khronos Data Format Specification,
//! sections "ETC1" and "ETC2/EAC").
//!
//! Every function decodes one 4×4 block into texels in row-major order, top row
//! first. Blocks are big-endian 64-bit words; texel selectors are stored
//! column-major (texel `x * 4 + y`). Every bit pattern decodes to some texels;
//! nothing here panics.

use aiden_color::Rgba8;

use crate::texture::snorm8;

/// ETC1 / ETC2 intensity modifier tables: per table `[+a, +b, -a, -b]` indexed
/// by the 2-bit selector `msb << 1 | lsb`.
const MODIFIERS: [[i32; 4]; 8] = [
	[2, 8, -2, -8],
	[5, 17, -5, -17],
	[9, 29, -9, -29],
	[13, 42, -13, -42],
	[18, 60, -18, -60],
	[24, 80, -24, -80],
	[33, 106, -33, -106],
	[47, 183, -47, -183],
];

/// ETC2 T and H mode distances.
const DISTANCES: [i32; 8] = [3, 6, 11, 16, 23, 32, 41, 64];

/// EAC modifier tables, indexed by the 3-bit texel index.
const EAC: [[i32; 8]; 16] = [
	[-3, -6, -9, -15, 2, 5, 8, 14],
	[-3, -7, -10, -13, 2, 6, 9, 12],
	[-2, -5, -8, -13, 1, 4, 7, 12],
	[-2, -4, -6, -13, 1, 3, 5, 12],
	[-3, -6, -8, -12, 2, 5, 7, 11],
	[-3, -7, -9, -11, 2, 6, 8, 10],
	[-4, -7, -8, -11, 3, 6, 7, 10],
	[-3, -5, -8, -11, 2, 4, 7, 10],
	[-2, -6, -8, -10, 1, 5, 7, 9],
	[-2, -5, -8, -10, 1, 4, 7, 9],
	[-2, -4, -8, -10, 1, 3, 7, 9],
	[-2, -5, -7, -10, 1, 4, 6, 9],
	[-3, -4, -7, -10, 2, 3, 6, 9],
	[-1, -2, -3, -10, 0, 1, 2, 9],
	[-4, -6, -8, -9, 3, 5, 7, 8],
	[-3, -5, -7, -9, 2, 4, 6, 8],
];

/// Which color codec a block belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
	/// ETC1: individual and differential modes only.
	Etc1,
	/// ETC2 RGB: adds T, H and planar modes.
	Etc2,
	/// ETC2 RGB with punch-through alpha: bit 33 is the opaque flag.
	Punch,
}

/// Decodes an ETC1 block.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn etc1(block: &[u8; 8], out: &mut [Rgba8; 16]) {
	color(*block, Mode::Etc1, out);
}

/// Decodes an ETC2 RGB block.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn etc2_rgb(block: &[u8; 8], out: &mut [Rgba8; 16]) {
	color(*block, Mode::Etc2, out);
}

/// Decodes an ETC2 RGB block with punch-through alpha.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn etc2_rgba1(block: &[u8; 8], out: &mut [Rgba8; 16]) {
	color(*block, Mode::Punch, out);
}

/// Decodes an ETC2 RGBA8 block: an EAC alpha block followed by an ETC2 RGB
/// block.
pub fn etc2_rgba(block: &[u8; 16], out: &mut [Rgba8; 16]) {
	let (Some(alpha), Some(rgb)) = (block.first_chunk::<8>(), block.last_chunk::<8>()) else {
		return;
	};
	color(*rgb, Mode::Etc2, out);
	let (base, multiplier, table, bits) = eac_header(*alpha);
	for ((x, y), px) in texels().zip(out.iter_mut()) {
		let value = base + eac_modifier(table, eac_index(bits, x, y)) * multiplier;
		px.0[3] = byte(value);
	}
}

/// Decodes an EAC R11 block as `(r, 0, 0, 255)`.
#[cfg_attr(
	target_pointer_width = "64",
	expect(clippy::trivially_copy_pass_by_ref, reason = "the shared block decoder signature")
)]
pub fn eac_r11(block: &[u8; 8], signed: bool, out: &mut [Rgba8; 16]) {
	let red = r11(*block, signed);
	for (px, r) in out.iter_mut().zip(red) {
		*px = Rgba8([r, 0, 0, 255]);
	}
}

/// Decodes an EAC RG11 block (red block, then green block) as `(r, g, 0, 255)`.
pub fn eac_rg11(block: &[u8; 16], signed: bool, out: &mut [Rgba8; 16]) {
	let (Some(r), Some(g)) = (block.first_chunk::<8>(), block.last_chunk::<8>()) else {
		return;
	};
	let (red, green) = (r11(*r, signed), r11(*g, signed));
	for ((px, r), g) in out.iter_mut().zip(red).zip(green) {
		*px = Rgba8([r, g, 0, 255]);
	}
}

/// Texel coordinates `(x, y)` in output (row-major) order.
fn texels() -> impl Iterator<Item = (u32, u32)> {
	(0..16u32).map(|i| (i % 4, i / 4))
}

/// `width` (≤ 8) bits of `bits` starting at bit `shift`.
fn field(bits: u64, shift: u32, width: u32) -> i32 {
	u32::try_from((bits >> shift) & ((1 << width) - 1))
		.unwrap_or(0)
		.cast_signed()
}

/// Bit `n` of `bits` as 0 or 1.
fn bit(bits: u64, n: u32) -> usize {
	usize::from((bits >> n) & 1 == 1)
}

/// Clamps to `0..=255`.
fn byte(value: i32) -> u8 {
	u8::try_from(value.clamp(0, 255)).unwrap_or(0)
}

/// Extends a 4-bit component to 8 bits.
const fn e4(v: i32) -> i32 {
	v * 17
}

/// Extends a 5-bit component to 8 bits.
const fn e5(v: i32) -> i32 {
	(v << 3) | (v >> 2)
}

/// Extends a 6-bit component to 8 bits.
const fn e6(v: i32) -> i32 {
	(v << 2) | (v >> 4)
}

/// Extends a 7-bit component to 8 bits.
const fn e7(v: i32) -> i32 {
	(v << 1) | (v >> 6)
}

/// Sign-extends a 3-bit two's complement delta.
const fn delta(v: i32) -> i32 {
	if v >= 4 { v - 8 } else { v }
}

/// The 2-bit selector of texel `(x, y)`.
fn selector(bits: u64, x: u32, y: u32) -> usize {
	let i = x * 4 + y;
	(bit(bits, i + 16) << 1) | bit(bits, i)
}

/// An opaque texel from unclamped components.
fn rgb([r, g, b]: [i32; 3]) -> Rgba8 {
	Rgba8([byte(r), byte(g), byte(b), 255])
}

/// Decodes the color part of an ETC1 / ETC2 / punch-through block.
fn color(block: [u8; 8], mode: Mode, out: &mut [Rgba8; 16]) {
	let bits = u64::from_be_bytes(block);
	let flag = bit(bits, 33) == 1;
	let opaque = mode != Mode::Punch || flag;
	let differential = mode == Mode::Punch || flag;
	let flip = bit(bits, 32) == 1;
	let tables = [field(bits, 37, 3), field(bits, 34, 3)];
	if !differential {
		let base = [[e4(field(bits, 60, 4)), e4(field(bits, 52, 4)), e4(field(bits, 44, 4))], [
			e4(field(bits, 56, 4)),
			e4(field(bits, 48, 4)),
			e4(field(bits, 40, 4)),
		]];
		subblocks(bits, base, tables, flip, true, out);
		return;
	}
	let (r, g, b) = (field(bits, 59, 5), field(bits, 51, 5), field(bits, 43, 5));
	let r2 = r + delta(field(bits, 56, 3));
	let g2 = g + delta(field(bits, 48, 3));
	let b2 = b + delta(field(bits, 40, 3));
	if mode != Mode::Etc1 {
		if !(0..32).contains(&r2) {
			t_mode(bits, opaque, out);
			return;
		}
		if !(0..32).contains(&g2) {
			h_mode(bits, opaque, out);
			return;
		}
		if !(0..32).contains(&b2) {
			planar(bits, out);
			return;
		}
	}
	let base = [[e5(r), e5(g), e5(b)], [e5(r2 & 31), e5(g2 & 31), e5(b2 & 31)]];
	subblocks(bits, base, tables, flip, opaque, out);
}

/// Paints the two sub-blocks of individual / differential mode.
fn subblocks(
	bits: u64,
	base: [[i32; 3]; 2],
	tables: [i32; 2],
	flip: bool,
	opaque: bool,
	out: &mut [Rgba8; 16],
) {
	for ((x, y), px) in texels().zip(out.iter_mut()) {
		let second = if flip { y >= 2 } else { x >= 2 };
		let (base, table) = if second {
			(base[1], tables[1])
		} else {
			(base[0], tables[0])
		};
		let s = selector(bits, x, y);
		*px = if !opaque && s == 2 {
			Rgba8([0; 4])
		} else if !opaque && s == 0 {
			rgb(base)
		} else {
			let m = usize::try_from(table)
				.ok()
				.and_then(|t| MODIFIERS.get(t))
				.and_then(|row| row.get(s))
				.copied()
				.unwrap_or(0);
			rgb(base.map(|c| c + m))
		};
	}
}

/// Paints T / H mode texels from their four paint colors.
fn paint(bits: u64, colors: [[i32; 3]; 4], opaque: bool, out: &mut [Rgba8; 16]) {
	for ((x, y), px) in texels().zip(out.iter_mut()) {
		let s = selector(bits, x, y);
		*px = if !opaque && s == 2 {
			Rgba8([0; 4])
		} else {
			colors.get(s).map_or(Rgba8([0, 0, 0, 255]), |&c| rgb(c))
		};
	}
}

/// The distance of distance index `index`.
fn distance(index: i32) -> i32 {
	usize::try_from(index)
		.ok()
		.and_then(|i| DISTANCES.get(i))
		.copied()
		.unwrap_or(0)
}

/// ETC2 T mode.
fn t_mode(bits: u64, opaque: bool, out: &mut [Rgba8; 16]) {
	let r1 = (field(bits, 59, 2) << 2) | field(bits, 56, 2);
	let c1 = [e4(r1), e4(field(bits, 52, 4)), e4(field(bits, 48, 4))];
	let c2 = [e4(field(bits, 44, 4)), e4(field(bits, 40, 4)), e4(field(bits, 36, 4))];
	let d = distance((field(bits, 34, 2) << 1) | field(bits, 32, 1));
	paint(bits, [c1, c2.map(|c| c + d), c2, c2.map(|c| c - d)], opaque, out);
}

/// ETC2 H mode.
fn h_mode(bits: u64, opaque: bool, out: &mut [Rgba8; 16]) {
	let r1 = field(bits, 59, 4);
	let g1 = (field(bits, 56, 3) << 1) | field(bits, 52, 1);
	let b1 = (field(bits, 51, 1) << 3) | field(bits, 47, 3);
	let (r2, g2, b2) = (field(bits, 43, 4), field(bits, 39, 4), field(bits, 35, 4));
	let order = i32::from(((r1 << 8) | (g1 << 4) | b1) >= ((r2 << 8) | (g2 << 4) | b2));
	let d = distance((field(bits, 34, 1) << 2) | (field(bits, 32, 1) << 1) | order);
	let c1 = [e4(r1), e4(g1), e4(b1)];
	let c2 = [e4(r2), e4(g2), e4(b2)];
	paint(
		bits,
		[c1.map(|c| c + d), c1.map(|c| c - d), c2.map(|c| c + d), c2.map(|c| c - d)],
		opaque,
		out,
	);
}

/// ETC2 planar mode (always opaque).
fn planar(bits: u64, out: &mut [Rgba8; 16]) {
	let o = [
		e6(field(bits, 57, 6)),
		e7((field(bits, 56, 1) << 6) | field(bits, 49, 6)),
		e6((field(bits, 48, 1) << 5) | (field(bits, 43, 2) << 3) | field(bits, 39, 3)),
	];
	let h = [
		e6((field(bits, 34, 5) << 1) | field(bits, 32, 1)),
		e7(field(bits, 25, 7)),
		e6(field(bits, 19, 6)),
	];
	let v = [e6(field(bits, 13, 6)), e7(field(bits, 6, 7)), e6(field(bits, 0, 6))];
	for ((x, y), px) in texels().zip(out.iter_mut()) {
		let (x, y) = (x.cast_signed(), y.cast_signed());
		let mut c = [0; 3];
		for (((c, o), h), v) in c.iter_mut().zip(o).zip(h).zip(v) {
			*c = (x * (h - o) + y * (v - o) + 4 * o + 2) >> 2;
		}
		*px = rgb(c);
	}
}

/// EAC header: (base byte, multiplier, table, whole block word).
fn eac_header(block: [u8; 8]) -> (i32, i32, i32, u64) {
	let bits = u64::from_be_bytes(block);
	(field(bits, 56, 8), field(bits, 52, 4), field(bits, 48, 4), bits)
}

/// The 3-bit EAC index of texel `(x, y)`.
fn eac_index(bits: u64, x: u32, y: u32) -> i32 {
	field(bits, 45 - 3 * (x * 4 + y), 3)
}

/// The EAC modifier for `table` and `index`.
fn eac_modifier(table: i32, index: i32) -> i32 {
	usize::try_from(table)
		.ok()
		.and_then(|t| EAC.get(t))
		.and_then(|row| usize::try_from(index).ok().and_then(|i| row.get(i)))
		.copied()
		.unwrap_or(0)
}

/// Decodes one EAC R11 channel to 8-bit values in output order.
fn r11(block: [u8; 8], signed: bool) -> [u8; 16] {
	let (base, multiplier, table, bits) = eac_header(block);
	let mut values = [0; 16];
	for ((x, y), value) in texels().zip(values.iter_mut()) {
		let m = eac_modifier(table, eac_index(bits, x, y));
		let offset = if multiplier == 0 {
			m
		} else {
			m * multiplier * 8
		};
		*value = if signed {
			let base = i32::from(i8::from_be_bytes([block[0]])).max(-127);
			let v = (base * 8 + offset).clamp(-1023, 1023);
			snorm8(f32::from(i16::try_from(v).unwrap_or(0)) / 1023.0)
		} else {
			let v = (base * 8 + 4 + offset).clamp(0, 2047);
			byte((v * 255 + 1023) / 2047)
		};
	}
	values
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Packs `(lowest bit, width, value)` fields into a big-endian 64-bit block.
	fn pack(fields: &[(u32, u32, u64)]) -> u64 {
		fields.iter().fold(0, |acc, &(shift, width, value)| {
			assert!(value < 1 << width);
			acc | value << shift
		})
	}

	/// ETC selector bits for selectors given in row-major order.
	fn selectors(f: impl Fn(u32, u32) -> u64) -> u64 {
		let mut bits = 0;
		for (x, y) in texels() {
			let s = f(x, y);
			let i = x * 4 + y;
			bits |= (s >> 1) << (i + 16) | (s & 1) << i;
		}
		bits
	}

	/// EAC index bits for indices given in row-major order.
	fn indices(f: impl Fn(u32, u32) -> u64) -> u64 {
		texels().fold(0, |acc, (x, y)| acc | f(x, y) << (45 - 3 * (x * 4 + y)))
	}

	fn run(f: fn(&[u8; 8], &mut [Rgba8; 16]), bits: u64) -> [Rgba8; 16] {
		let mut out = [Rgba8([9; 4]); 16];
		f(&bits.to_be_bytes(), &mut out);
		out
	}

	fn at(out: &[Rgba8; 16], x: usize, y: usize) -> [u8; 4] {
		out[y * 4 + x].0
	}

	fn individual() -> u64 {
		pack(&[(60, 4, 0xa), (56, 4, 0x3), (52, 4, 0x5), (48, 4, 0xc), (44, 4, 0), (40, 4, 0xf)])
			| pack(&[(37, 3, 1), (34, 3, 7)])
			| selectors(|x, y| u64::from((x + y) % 4))
	}

	#[test]
	fn etc1_individual_flip_off() {
		let out = run(etc1, individual());
		assert_eq!(at(&out, 0, 0), [175, 90, 5, 255]);
		assert_eq!(at(&out, 1, 0), [187, 102, 17, 255]);
		assert_eq!(at(&out, 2, 0), [4, 157, 208, 255]);
		assert_eq!(at(&out, 3, 0), [0, 21, 72, 255]);
		assert_eq!(at(&out, 0, 1), [187, 102, 17, 255]);
		assert_eq!(at(&out, 3, 1), [98, 251, 255, 255]);
		assert_eq!(run(etc2_rgb, individual()), out);
	}

	fn differential(flip: u64, flag: u64) -> u64 {
		pack(&[(59, 5, 20), (56, 3, 0b101), (51, 5, 10), (48, 3, 3), (43, 5, 31), (40, 3, 0b100)])
			| pack(&[(37, 3, 0), (34, 3, 4), (33, 1, flag), (32, 1, flip)])
			| selectors(|_, y| u64::from(y))
	}

	#[test]
	fn etc1_differential_flip_on_and_off() {
		let out = run(etc1, differential(1, 1));
		for x in 0..4 {
			assert_eq!(at(&out, x, 0), [167, 84, 255, 255]);
			assert_eq!(at(&out, x, 1), [173, 90, 255, 255]);
			assert_eq!(at(&out, x, 2), [122, 89, 204, 255]);
			assert_eq!(at(&out, x, 3), [80, 47, 162, 255]);
		}
		let out = run(etc1, differential(0, 1));
		assert_eq!(at(&out, 0, 2), [163, 80, 253, 255]);
		assert_eq!(at(&out, 1, 2), [163, 80, 253, 255]);
		assert_eq!(at(&out, 2, 2), [122, 89, 204, 255]);
		assert_eq!(at(&out, 3, 3), [80, 47, 162, 255]);
	}

	fn t_block(flag: u64) -> u64 {
		pack(&[(61, 3, 0b111), (59, 2, 0b11), (58, 1, 0), (56, 2, 0b10), (52, 4, 3), (48, 4, 9)])
			| pack(&[(44, 4, 1), (40, 4, 8), (36, 4, 15), (34, 2, 2), (33, 1, flag), (32, 1, 1)])
			| selectors(|x, y| u64::from((x + y) % 4))
	}

	#[test]
	fn etc2_t_mode() {
		let out = run(etc2_rgb, t_block(1));
		assert_eq!(at(&out, 0, 0), [238, 51, 153, 255]);
		assert_eq!(at(&out, 1, 0), [49, 168, 255, 255]);
		assert_eq!(at(&out, 2, 0), [17, 136, 255, 255]);
		assert_eq!(at(&out, 3, 0), [0, 104, 223, 255]);
	}

	#[test]
	fn etc2_h_mode() {
		let bits = pack(&[(59, 4, 8), (56, 3, 0b011), (53, 3, 0b111), (52, 1, 1), (51, 1, 1)])
			| pack(&[(47, 3, 0b011), (43, 4, 2), (39, 4, 5), (35, 4, 12), (34, 1, 1), (33, 1, 1)])
			| selectors(|x, y| u64::from((x + y) % 4));
		let out = run(etc2_rgb, bits);
		assert_eq!(at(&out, 0, 0), [168, 151, 219, 255]);
		assert_eq!(at(&out, 1, 0), [104, 87, 155, 255]);
		assert_eq!(at(&out, 2, 0), [66, 117, 236, 255]);
		assert_eq!(at(&out, 3, 0), [2, 53, 172, 255]);
	}

	fn planar_block(flag: u64) -> u64 {
		pack(&[(57, 6, 32), (56, 1, 0), (49, 6, 32), (48, 1, 0), (45, 3, 0b111), (43, 2, 0b10)])
			| pack(&[(39, 3, 0b101), (34, 5, 20), (33, 1, flag), (32, 1, 0), (25, 7, 100)])
			| pack(&[(19, 6, 10), (13, 6, 63), (6, 7, 0), (0, 6, 50)])
	}

	#[test]
	fn etc2_planar_mode() {
		let out = run(etc2_rgb, planar_block(1));
		assert_eq!(at(&out, 0, 0), [130, 64, 85, 255]);
		assert_eq!(at(&out, 3, 0), [154, 167, 51, 255]);
		assert_eq!(at(&out, 0, 3), [224, 16, 174, 255]);
		assert_eq!(at(&out, 3, 3), [248, 119, 140, 255]);
		assert_eq!(run(etc2_rgba1, planar_block(0)), out);
	}

	#[test]
	fn punch_through() {
		let out = run(etc2_rgba1, differential(1, 0));
		assert_eq!(at(&out, 0, 0), [165, 82, 255, 255]);
		assert_eq!(at(&out, 0, 1), [173, 90, 255, 255]);
		assert_eq!(at(&out, 0, 2), [0, 0, 0, 0]);
		assert_eq!(at(&out, 0, 3), [80, 47, 162, 255]);
		assert_eq!(run(etc2_rgba1, differential(1, 1)), run(etc1, differential(1, 1)));
		let out = run(etc2_rgba1, t_block(0));
		assert_eq!(at(&out, 0, 0), [238, 51, 153, 255]);
		assert_eq!(at(&out, 1, 0), [49, 168, 255, 255]);
		assert_eq!(at(&out, 2, 0), [0, 0, 0, 0]);
		assert_eq!(run(etc2_rgba1, t_block(1)), run(etc2_rgb, t_block(1)));
	}

	fn eac(base: u64, multiplier: u64, table: u64, f: impl Fn(u32, u32) -> u64) -> [u8; 8] {
		(pack(&[(56, 8, base), (52, 4, multiplier), (48, 4, table)]) | indices(f)).to_be_bytes()
	}

	fn rgba(alpha: [u8; 8]) -> [Rgba8; 16] {
		let mut block = [0; 16];
		block[..8].copy_from_slice(&alpha);
		block[8..].copy_from_slice(&individual().to_be_bytes());
		let mut out = [Rgba8([9; 4]); 16];
		etc2_rgba(&block, &mut out);
		out
	}

	#[test]
	fn eac_alpha() {
		let out = rgba(eac(100, 3, 13, |x, y| u64::from((x * 4 + y) % 8)));
		assert_eq!(at(&out, 0, 0), [175, 90, 5, 97]);
		assert_eq!(at(&out, 0, 1)[3], 94);
		assert_eq!(at(&out, 0, 3)[3], 70);
		assert_eq!(at(&out, 1, 0)[3], 100);
		assert_eq!(at(&out, 1, 3)[3], 127);
		assert!(
			rgba(eac(250, 15, 15, |_, _| 7))
				.iter()
				.all(|p| p.0[3] == 255)
		);
		assert!(rgba(eac(5, 15, 15, |_, _| 3)).iter().all(|p| p.0[3] == 0));
		assert!(rgba(eac(77, 0, 0, |_, _| 7)).iter().all(|p| p.0[3] == 77));
	}

	fn red(block: [u8; 8], signed: bool) -> u8 {
		let mut out = [Rgba8([9; 4]); 16];
		eac_r11(&block, signed, &mut out);
		assert!(out.iter().all(|p| p.0[1..] == [0, 0, 255]));
		out[0].0[0]
	}

	#[test]
	fn r11_unsigned() {
		assert_eq!(red(eac(128, 2, 0, |_, _| 0), false), 122);
		assert_eq!(red(eac(128, 2, 0, |_, _| 7), false), 156);
		assert_eq!(red(eac(128, 0, 0, |_, _| 7), false), 130);
		assert_eq!(red(eac(255, 15, 0, |_, _| 7), false), 255);
		assert_eq!(red(eac(0, 15, 0, |_, _| 3), false), 0);
	}

	#[test]
	fn r11_signed() {
		assert_eq!(red(eac(0x80, 0, 0, |_, _| 4), true), 1);
		assert_eq!(red(eac(10, 4, 0, |_, _| 1), true), 114);
		assert_eq!(red(eac(127, 15, 0, |_, _| 7), true), 255);
		assert_eq!(red(eac(0x80, 15, 0, |_, _| 3), true), 0);
		assert_eq!(red(eac(0x9c, 0, 0, |_, _| 3), true), 26);
	}

	#[test]
	fn rg11() {
		let mut block = [0; 16];
		block[..8].copy_from_slice(&eac(128, 2, 0, |_, _| 0));
		block[8..].copy_from_slice(&eac(128, 0, 0, |_, _| 7));
		let mut out = [Rgba8([9; 4]); 16];
		eac_rg11(&block, false, &mut out);
		assert!(out.iter().all(|p| p.0 == [122, 130, 0, 255]));
		block[..8].copy_from_slice(&eac(10, 4, 0, |_, _| 1));
		block[8..].copy_from_slice(&eac(0x9c, 0, 0, |_, _| 3));
		eac_rg11(&block, true, &mut out);
		assert!(out.iter().all(|p| p.0 == [114, 26, 0, 255]));
	}

	#[test]
	fn any_bits_decode() {
		let mut state = 0x9e37_79b9_7f4a_7c15_u64;
		let mut out = [Rgba8::default(); 16];
		for _ in 0..20_000 {
			state ^= state << 13;
			state ^= state >> 7;
			state ^= state << 17;
			let half = state.to_be_bytes();
			let mut whole = [0; 16];
			whole[..8].copy_from_slice(&half);
			whole[8..].copy_from_slice(&state.rotate_left(29).to_be_bytes());
			etc1(&half, &mut out);
			etc2_rgb(&half, &mut out);
			etc2_rgba1(&half, &mut out);
			etc2_rgba(&whole, &mut out);
			eac_r11(&half, false, &mut out);
			eac_r11(&half, true, &mut out);
			eac_rg11(&whole, false, &mut out);
			eac_rg11(&whole, true, &mut out);
		}
	}
}
