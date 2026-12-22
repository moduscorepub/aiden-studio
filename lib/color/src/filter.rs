//! Row-major color matrices for CSS and SVG filter operations.
//!
//! Each row transforms straight RGBA and ends with a bias. Apply and clamp
//! each operation separately before premultiplying again.

/// Four RGBA output rows, each with a bias in the last column.
pub type Matrix = [[f32; 5]; 4];

/// Leaves all four channels unchanged.
pub const IDENTITY: Matrix =
	[[1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0, 0.0], [
		0.0, 0.0, 0.0, 1.0, 0.0,
	]];

/// Luminance weights for CSS grayscale and SVG masks. Masks apply them to
/// premultiplied RGB to retain opacity.
pub const SRGB_LUMINANCE: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// `feColorMatrix` luminance-to-alpha on straight RGB. Chrome matches the
/// SVG 1.1 weights rather than the weights published in Filter Effects 1.
pub const LUMINANCE_TO_ALPHA: Matrix =
	[[0.0; 5], [0.0; 5], [0.0; 5], [0.2125, 0.7154, 0.0721, 0.0, 0.0]];

/// Scales RGB by `amount` without changing alpha.
pub const fn brightness(amount: f32) -> Matrix {
	rgb_linear(amount, 0.0)
}

/// Scales the distance of each RGB channel from middle gray (0.5).
pub const fn contrast(amount: f32) -> Matrix {
	rgb_linear(amount, 0.5 * (1.0 - amount))
}

/// Mixes RGB with its inverse: 0 leaves it unchanged and 1 fully inverts it.
pub const fn invert(amount: f32) -> Matrix {
	rgb_linear(1.0 - 2.0 * amount, amount)
}

/// Scales alpha by `amount` without changing straight RGB.
pub const fn opacity(amount: f32) -> Matrix {
	let mut matrix = IDENTITY;
	matrix[3][3] = amount;
	matrix
}

/// Mixes RGB with its CSS luminance: 0 leaves it unchanged and 1 is grayscale.
pub fn grayscale(amount: f32) -> Matrix {
	mix_rgb(amount, [SRGB_LUMINANCE; 3])
}

/// Mixes RGB with the CSS sepia transform: 0 leaves it unchanged and 1 is full
/// sepia.
pub fn sepia(amount: f32) -> Matrix {
	mix_rgb(amount, [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]])
}

/// Saturation per the SVG `feColorMatrix` formula, also used by CSS.
pub const fn saturate(s: f32) -> Matrix {
	[
		[0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.0, 0.0],
		[0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.0, 0.0],
		[0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s, 0.0, 0.0],
		IDENTITY[3],
	]
}

/// Hue rotation per the SVG `feColorMatrix` formula, also used by CSS.
pub fn hue_rotate(degrees: f32) -> Matrix {
	let (s, c) = degrees.to_radians().sin_cos();
	[
		[
			0.213 + 0.787 * c - 0.213 * s,
			0.715 - 0.715 * c - 0.715 * s,
			0.072 - 0.072 * c + 0.928 * s,
			0.0,
			0.0,
		],
		[
			0.213 - 0.213 * c + 0.143 * s,
			0.715 + 0.285 * c + 0.140 * s,
			0.072 - 0.072 * c - 0.283 * s,
			0.0,
			0.0,
		],
		[
			0.213 - 0.213 * c - 0.787 * s,
			0.715 - 0.715 * c + 0.715 * s,
			0.072 + 0.928 * c + 0.072 * s,
			0.0,
			0.0,
		],
		IDENTITY[3],
	]
}

const fn rgb_linear(slope: f32, bias: f32) -> Matrix {
	[
		[slope, 0.0, 0.0, 0.0, bias],
		[0.0, slope, 0.0, 0.0, bias],
		[0.0, 0.0, slope, 0.0, bias],
		IDENTITY[3],
	]
}

fn mix_rgb(amount: f32, rgb: [[f32; 3]; 3]) -> Matrix {
	let mut matrix = IDENTITY;
	for (row, target) in matrix.iter_mut().zip(rgb) {
		for (value, target) in row.iter_mut().zip(target) {
			*value = (target - *value).mul_add(amount, *value);
		}
	}
	matrix
}
