use std::sync::Arc;

use aiden_math::Affine2;

use crate::{Stop, Tile, Vec2};

/// How a gradient extends past its nominal interval.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Spread {
	/// Extend with the nearest endpoint color.
	#[default]
	Pad,
	/// Repeat the unit interval.
	Repeat,
	/// Repeat the unit interval, alternating forward and backward.
	Reflect,
	/// Repeat from the first to the last stop (CSS repeating gradients).
	RepeatStops,
}

/// Whether stop colors are multiplied by alpha before interpolation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlphaInterpolation {
	/// Interpolate alpha and unassociated color separately.
	Straight,
	/// Interpolate associated color and alpha.
	#[default]
	Premultiplied,
}

/// Color space in which gradient stops are interpolated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GradientColorSpace {
	/// Gamma-encoded sRGB.
	#[default]
	Srgb,
	/// Linear-light sRGB (SVG `linearRGB`, CSS `srgb-linear`).
	LinearSrgb,
}

/// A gradient's shape in its own coordinate system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradientGeometry {
	/// The projection from start (offset 0) to end (offset 1).
	Linear {
		/// The point at offset 0.
		start: Vec2,
		/// The point at offset 1.
		end:   Vec2,
	},
	/// Distance from the center, normalized by the ellipse's two radii.
	Elliptical {
		/// The common center of the ellipses.
		center: Vec2,
		/// The ellipse radii at offset 1.
		radius: Vec2,
	},
	/// Two circles, at offset 0 (focus) and 1 (center), in the radial family.
	Focal {
		/// Center of the circle at offset 1.
		center:       Vec2,
		/// Radius at offset 1.
		radius:       f32,
		/// Center of the circle at offset 0.
		focus:        Vec2,
		/// Radius at offset 0.
		focus_radius: f32,
	},
	/// A turn around the center.
	Conic {
		/// The center of the sweep.
		center: Vec2,
		/// The direction at offset 0, in radians clockwise from up.
		angle:  f32,
	},
}

/// A gradient relative to the primitive's origin, or to the tile's origin
/// when tiled. Input stops always contain straight sRGB colors.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
	pub(crate) geometry:         GradientGeometry,
	pub(crate) transform:        Affine2,
	pub(crate) stops:            Arc<[Stop]>,
	pub(crate) tile:             Option<Tile>,
	pub(crate) spread:           Spread,
	pub(crate) alpha:            AlphaInterpolation,
	pub(crate) color_space:      GradientColorSpace,
	pub(crate) later_hard_stops: bool,
}

impl Gradient {
	/// Constructs an untiled, untransformed gradient using padded,
	/// premultiplied sRGB interpolation.
	pub fn new(geometry: GradientGeometry, stops: impl Into<Arc<[Stop]>>) -> Self {
		Self {
			geometry,
			transform: Affine2::IDENTITY,
			stops: stops.into(),
			tile: None,
			spread: Spread::Pad,
			alpha: AlphaInterpolation::Premultiplied,
			color_space: GradientColorSpace::Srgb,
			later_hard_stops: false,
		}
	}

	/// Sets the map from gradient coordinates into the primitive or tile.
	pub const fn with_transform(mut self, transform: Affine2) -> Self {
		self.transform = transform;
		self
	}

	/// Prepends a map in the primitive or tile coordinate space.
	pub fn pre_transform(&mut self, transform: Affine2) {
		self.transform = transform * self.transform;
	}

	/// Sets how the gradient extends past its nominal interval.
	pub const fn with_spread(mut self, spread: Spread) -> Self {
		self.spread = spread;
		self
	}

	/// Sets the tile grid within which to evaluate the gradient.
	pub const fn with_tile(mut self, tile: Tile) -> Self {
		self.tile = Some(tile);
		self
	}

	/// Sets the alpha and color space rules for interpolating stops.
	pub const fn with_interpolation(
		mut self,
		alpha: AlphaInterpolation,
		color_space: GradientColorSpace,
	) -> Self {
		self.alpha = alpha;
		self.color_space = color_space;
		self
	}

	/// At a shared offset, selects the last rather than the first stop (SVG).
	pub const fn with_later_hard_stops(mut self) -> Self {
		self.later_hard_stops = true;
		self
	}

	/// Returns the geometry before applying the gradient transform.
	pub const fn geometry(&self) -> GradientGeometry {
		self.geometry
	}

	/// Returns the gradient's extend mode.
	pub const fn spread(&self) -> Spread {
		self.spread
	}

	/// Returns the ordered straight-alpha color stops.
	pub fn stops(&self) -> &[Stop] {
		&self.stops
	}

	/// Multiplies every stop's alpha by `opacity` while preserving geometry.
	pub fn faded(&self, opacity: f32) -> Self {
		if opacity == 1.0 {
			return self.clone();
		}
		let stops = self
			.stops
			.iter()
			.map(|&stop| Stop { color: stop.color.fade(opacity), ..stop })
			.collect();
		let Self { geometry, transform, tile, spread, alpha, color_space, later_hard_stops, .. } =
			*self;
		Self { geometry, transform, stops, tile, spread, alpha, color_space, later_hard_stops }
	}

	/// Moves the gradient relative to the primitive or its tile.
	pub fn translate(&mut self, dx: f32, dy: f32) {
		self.transform.translation += Vec2::new(dx, dy);
	}
}
