//! Prepares the gradient lattice and folded color transform of the GPU noise
//! shader.

use std::fmt;

use crate::{
	Rect, Vec2,
	gpu_types::{TurbulenceParams, turbulence::*},
};

const RAND_M: i32 = 2_147_483_647;
const RAND_A: i32 = 16807;
const RAND_Q: i32 = 127_773;
const RAND_R: i32 = 2836;
const BLOCK: usize = 256;
/// The most octaves 8-bit output can show, plus one.
const SHOWN_OCTAVES: u32 = 9;

/// The color transform folded into a noise draw after the noise is quantized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurbulenceColorMatrix {
	/// Columns multiplying straight RGBA.
	pub matrix: [[f32; 4]; 4],
	/// Offsets added after multiplication.
	pub bias:   [f32; 4],
	/// Whether the transform operates in linear RGB.
	pub linear: bool,
}

/// Source-local geometry and color settings for a noise draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurbulenceDesc {
	/// The area within the raster tile to fill, in user units.
	pub crop:         Rect,
	/// The base noise frequency in each axis, in cycles per user unit.
	pub frequency:    Vec2,
	/// How many octaves of noise to sum.
	pub octaves:      u32,
	/// The lattice's pseudorandom seed.
	pub seed:         i32,
	/// The optional tile size in whole user units, when the noise must repeat
	/// seamlessly.
	pub stitch_tile:  Option<[u32; 2]>,
	/// Whether to sum signed noise rather than turbulence from absolute values.
	pub fractal:      bool,
	/// Whether the noise produces linear RGB instead of sRGB.
	pub linear:       bool,
	/// An optional color transform folded into the same draw.
	pub color_matrix: Option<TurbulenceColorMatrix>,
}

/// A prepared noise source with a reusable shader lattice and source-local
/// crop.
pub struct Turbulence {
	crop:   Rect,
	params: TurbulenceParams,
}

impl fmt::Debug for Turbulence {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Turbulence")
			.field("crop", &self.crop)
			.field("freq", &self.params.freq)
			.field("octaves", &self.params.octaves)
			.field("flags", &self.params.flags)
			.finish_non_exhaustive()
	}
}

impl Turbulence {
	/// Builds a noise lattice and folds any color transform into its shader
	/// parameters.
	pub fn new(desc: TurbulenceDesc) -> Self {
		let mut flags = 0;
		if desc.fractal {
			flags |= FRACTAL;
		}
		if desc.linear {
			flags |= LINEAR;
		}
		let (matrix, bias) = if let Some(color_matrix) = desc.color_matrix {
			flags |= MATRIX;
			if color_matrix.linear {
				flags |= MATRIX_LINEAR;
			}
			(color_matrix.matrix, color_matrix.bias)
		} else {
			([[0.0; 4]; 4], [0.0; 4])
		};
		let tile = desc.stitch_tile.map(|[w, h]| Vec2::new(w as f32, h as f32));
		let (freq, stitch, stitched) = stitch_parameters(desc.frequency, tile);
		if stitched {
			flags |= STITCH;
		}
		let (selector, gradients) = lattice(desc.seed);
		Self {
			crop:   desc.crop,
			params: TurbulenceParams {
				offset: Vec2::ZERO,
				scale: 1.0,
				octaves: desc.octaves.min(SHOWN_OCTAVES),
				freq,
				stitch,
				flags,
				pad: [0; 3],
				matrix,
				bias,
				selector: bytemuck::cast(selector),
				gradients: bytemuck::cast(gradients),
			},
		}
	}

	/// Returns the source-local crop of the noise.
	pub const fn crop(&self) -> Rect {
		self.crop
	}

	/// Returns the base frequency after adjustment for a seamless tile, if
	/// specified.
	pub const fn frequency(&self) -> Vec2 {
		self.params.freq
	}

	/// Returns the stitch tile's dimensions in lattice cells, or zero without
	/// stitching.
	pub const fn stitch(&self) -> Vec2 {
		self.params.stitch
	}

	/// The shader parameters for a target whose top-left corner is `offset`
	/// device pixels from the source origin.
	pub(crate) const fn params(&self, offset: Vec2, scale: f32) -> TurbulenceParams {
		TurbulenceParams { offset, scale, ..self.params }
	}

	/// Returns the crop rounded out to full texels within the given device grid,
	/// or `None` when it is outside.
	pub fn scissor(&self, offset: Vec2, scale: f32, size: [u32; 2]) -> Option<[u32; 4]> {
		let c = self.crop;
		let x0 = ((c.x * scale).floor() - offset.x).max(0.0);
		let y0 = ((c.y * scale).floor() - offset.y).max(0.0);
		let x1 = ((c.right() * scale).ceil() - offset.x).min(size[0] as f32);
		let y1 = ((c.bottom() * scale).ceil() - offset.y).min(size[1] as f32);
		(x0 < x1 && y0 < y1).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
	}
}

fn stitch_parameters(frequency: Vec2, tile: Option<Vec2>) -> (Vec2, Vec2, bool) {
	let Some(tile) = tile.filter(|tile| tile.x > 0.0 && tile.y > 0.0) else {
		return (frequency, Vec2::ZERO, false);
	};
	let mut freq = frequency.to_array();
	let mut period = [0.0; 2];
	for ((f, p), tile) in freq.iter_mut().zip(&mut period).zip(tile.to_array()) {
		*f = stitch_frequency(*f, tile);
		*p = (tile * *f + 0.5).floor();
	}
	(Vec2::from(freq), Vec2::from(period), true)
}

/// The graph's storage buffer carries the same packed lattice as the deferred
/// draw's uniform. It is read as raw bits by the graph noise accessors.
pub fn graph_noise(
	frequency: Vec2,
	seed: i32,
	stitch_tile: Option<Vec2>,
) -> (Vec2, Vec2, [[f32; 4]; 272]) {
	let (freq, period, _) = stitch_parameters(frequency, stitch_tile);
	let (selector, gradients) = lattice(seed);
	let mut data = [[0.0; 4]; 272];
	data[..16].copy_from_slice(&bytemuck::cast::<_, [[f32; 4]; 16]>(selector));
	data[16..].copy_from_slice(&bytemuck::cast::<_, [[f32; 4]; 256]>(gradients));
	(freq, period, data)
}

/// Selects the nearer frequency (by ratio) fitting a whole number of lattice
/// cells into the tile.
fn stitch_frequency(freq: f32, tile: f32) -> f32 {
	if freq == 0.0 {
		return freq;
	}
	let lo = (tile * freq).floor() / tile;
	let hi = (tile * freq).ceil() / tile;
	if freq / lo < hi / freq { lo } else { hi }
}

/// The Park–Miller step used to populate the noise lattice.
const fn random(seed: i32) -> i32 {
	let r = RAND_A * (seed % RAND_Q) - RAND_R * (seed / RAND_Q);
	if r <= 0 { r + RAND_M } else { r }
}

/// SVG's lattice permutation and normalized gradients before shader packing.
fn init(mut seed: i32) -> ([u8; BLOCK], [[[f64; 2]; BLOCK]; 4]) {
	if seed <= 0 {
		seed = -(seed % (RAND_M - 1)) + 1;
	}
	if seed > RAND_M - 1 {
		seed = RAND_M - 1;
	}
	let mut selector = std::array::from_fn(|i| i as u8);
	let mut gradients = [[[0.0; 2]; BLOCK]; 4];
	for channel in &mut gradients {
		for gradient in channel {
			let mut coord = || {
				seed = random(seed);
				(f64::from(seed % (2 * BLOCK as i32)) - BLOCK as f64) / BLOCK as f64
			};
			let (x, y) = (coord(), coord());
			let length = (x * x + y * y).sqrt();
			*gradient = [x / length, y / length];
		}
	}
	for i in (1..BLOCK).rev() {
		seed = random(seed);
		selector.swap(i, (seed % BLOCK as i32) as usize);
	}
	(selector, gradients)
}

fn lattice(seed: i32) -> ([u8; BLOCK], [[[u16; 2]; BLOCK]; 4]) {
	let (selector, noise) = init(seed);
	// The shader masks the lookup index instead of duplicating the table.
	// Fold its second selector lookup into the packed gradient table.
	let mut gradients = [[[0u16; 2]; BLOCK]; 4];
	for (out, noise) in gradients.iter_mut().zip(&noise) {
		for (g, &s) in out.iter_mut().zip(&selector) {
			*g = noise[usize::from(s)].map(|v| ((v + 1.0) * 32_767.5).round() as u16);
		}
	}
	(selector, gradients)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lattice_matches_svg_reference_before_and_after_packing() {
		let cases = [
			(0, [190, 142, 200, 122, 63, 159, 188, 173], 240, [
				[0.9959903964832638, -0.08946021525298777],
				[0.18226100971715328, -0.9832501840004322],
				[-0.8298136384319196, -0.5580406127446097],
			]),
			(20, [0, 96, 157, 7, 237, 138, 81, 28], 16, [
				[0.27472112789737807, -0.9615239476408232],
				[0.003921538473484071, 0.9999923107384381],
				[-0.6559562201683535, -0.7547989382759137],
			]),
			(-20, [0, 172, 231, 49, 221, 101, 114, 177], 190, [
				[-0.3608626217264398, 0.932618983422877],
				[-0.7252497186667073, -0.6884859080430493],
				[-0.7884622658209867, -0.6150831288341728],
			]),
		];
		for (seed, head, last, expected) in cases {
			let (selector, gradients) = init(seed);
			assert_eq!(selector[..8], head);
			assert_eq!(selector[255], last);
			let (packed_selector, packed) = lattice(seed);
			assert_eq!(packed_selector, selector);
			for ((channel, index), expected) in [(0, 0), (3, 255), (1, 0)].into_iter().zip(expected) {
				let slot = selector
					.iter()
					.position(|&s| usize::from(s) == index)
					.unwrap();
				for (component, expected) in expected.into_iter().enumerate() {
					assert!((gradients[channel][index][component] - expected).abs() < 1e-15);
					let decoded = f64::from(packed[channel][slot][component]) * (2.0 / 65_535.0) - 1.0;
					assert!((decoded - expected).abs() <= 1.0 / 65_535.0);
				}
			}
		}
	}
}
