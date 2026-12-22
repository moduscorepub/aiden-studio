//! Axis-aligned rectangles and sizes: [`Rect`] and [`Size`] in `f32` logical
//! px (top-left origin, y down), [`DRect`] and [`DSize`] in `f64`. A rectangle
//! computes as one 4-lane vector, `[x, y, w, h]` or its edges
//! `[left, top, right, bottom]`.

use std::simd::{Simd, cmp::SimdPartialOrd, simd_swizzle};

use bytemuck::{Pod, Zeroable};

use crate::{Affine2, DAffine2, DVec2, Vec2};

/// A width and height in logical px.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct Size {
	/// Horizontal extent.
	pub w: f32,
	/// Vertical extent.
	pub h: f32,
}

/// A width and height in `f64` units.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct DSize {
	/// Horizontal extent.
	pub w: f64,
	/// Vertical extent.
	pub h: f64,
}

/// An axis-aligned rectangle in logical px: top-left corner and size.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct Rect {
	/// Left edge.
	pub x: f32,
	/// Top edge.
	pub y: f32,
	/// Width.
	pub w: f32,
	/// Height.
	pub h: f32,
}

/// An axis-aligned rectangle in `f64` units: top-left corner and size.
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
#[repr(C)]
pub struct DRect {
	/// Left edge.
	pub x: f64,
	/// Top edge.
	pub y: f64,
	/// Width.
	pub w: f64,
	/// Height.
	pub h: f64,
}

macro_rules! size {
	($Size:ident, $T:ident, $Vec2:ident) => {
		impl $Size {
			/// No extent.
			pub const ZERO: Self = Self::new(0.0, 0.0);

			/// A size of `w` by `h`.
			#[inline(always)]
			pub const fn new(w: $T, h: $T) -> Self {
				Self { w, h }
			}

			/// A square of side `v`.
			#[inline(always)]
			pub const fn splat(v: $T) -> Self {
				Self { w: v, h: v }
			}

			/// A size from `[w, h]`.
			#[inline(always)]
			pub const fn from_array([w, h]: [$T; 2]) -> Self {
				Self { w, h }
			}

			/// `[w, h]`.
			#[inline(always)]
			pub const fn to_array(&self) -> [$T; 2] {
				[self.w, self.h]
			}

			/// True when the size covers no area (either extent zero or
			/// negative).
			#[inline(always)]
			pub fn is_empty(&self) -> bool {
				$Vec2::from(*self).cmple($Vec2::ZERO).any()
			}
		}

		impl $Size {
			/// The larger of each pair of extents.
			#[inline(always)]
			pub fn max(self, rhs: Self) -> Self {
				$Vec2::from(self).max(rhs.into()).into()
			}

			/// The smaller of each pair of extents.
			#[inline(always)]
			pub fn min(self, rhs: Self) -> Self {
				$Vec2::from(self).min(rhs.into()).into()
			}

			/// Each extent rounded up.
			#[inline(always)]
			pub fn ceil(self) -> Self {
				$Vec2::from(self).ceil().into()
			}

			/// Each extent rounded down.
			#[inline(always)]
			pub fn floor(self) -> Self {
				$Vec2::from(self).floor().into()
			}

			/// Each extent rounded half away from zero.
			#[inline(always)]
			pub fn round(self) -> Self {
				$Vec2::from(self).round().into()
			}
		}

		impl ::std::ops::Add for $Size {
			type Output = Self;

			#[inline(always)]
			fn add(self, rhs: Self) -> Self {
				($Vec2::from(self) + $Vec2::from(rhs)).into()
			}
		}

		impl ::std::ops::Sub for $Size {
			type Output = Self;

			#[inline(always)]
			fn sub(self, rhs: Self) -> Self {
				($Vec2::from(self) - $Vec2::from(rhs)).into()
			}
		}

		impl ::std::ops::Mul for $Size {
			type Output = Self;

			/// Extent by extent (a grid's cells times the cell's size).
			#[inline(always)]
			fn mul(self, rhs: Self) -> Self {
				($Vec2::from(self) * $Vec2::from(rhs)).into()
			}
		}

		impl ::std::ops::Div for $Size {
			type Output = Self;

			/// Extent by extent.
			#[inline(always)]
			fn div(self, rhs: Self) -> Self {
				($Vec2::from(self) / $Vec2::from(rhs)).into()
			}
		}

		impl ::std::ops::Mul<$T> for $Size {
			type Output = Self;

			#[inline(always)]
			fn mul(self, rhs: $T) -> Self {
				($Vec2::from(self) * rhs).into()
			}
		}

		impl ::std::ops::Div<$T> for $Size {
			type Output = Self;

			#[inline(always)]
			fn div(self, rhs: $T) -> Self {
				($Vec2::from(self) / rhs).into()
			}
		}

		impl PartialEq for $Size {
			#[inline(always)]
			fn eq(&self, rhs: &Self) -> bool {
				$Vec2::from(*self) == $Vec2::from(*rhs)
			}
		}

		impl From<$Size> for $Vec2 {
			#[inline(always)]
			fn from(s: $Size) -> Self {
				Self::new(s.w, s.h)
			}
		}

		impl From<$Vec2> for $Size {
			#[inline(always)]
			fn from(v: $Vec2) -> Self {
				Self::new(v.x, v.y)
			}
		}
	};
}

macro_rules! rect {
	($Rect:ident, $T:ident, $Vec2:ident, $Size:ident, $Affine2:ident) => {
		impl $Rect {
			/// The empty rectangle at the origin.
			pub const ZERO: Self = Self::new(0.0, 0.0, 0.0, 0.0);

			/// A rectangle from its top-left corner and size, as given.
			#[inline(always)]
			pub const fn new(x: $T, y: $T, w: $T, h: $T) -> Self {
				Self { x, y, w, h }
			}

			/// A rectangle from `[x, y, w, h]`.
			#[inline(always)]
			pub const fn from_array([x, y, w, h]: [$T; 4]) -> Self {
				Self { x, y, w, h }
			}

			/// `[x, y, w, h]`.
			#[inline(always)]
			pub const fn to_array(&self) -> [$T; 4] {
				[self.x, self.y, self.w, self.h]
			}

			/// A rectangle at `origin` of `size`.
			#[inline(always)]
			pub const fn from_origin_size(origin: $Vec2, size: $Size) -> Self {
				Self::new(origin.x, origin.y, size.w, size.h)
			}

			/// The rectangle of `size` centered on `center`.
			#[inline(always)]
			pub fn from_center_size(center: $Vec2, size: $Size) -> Self {
				Self::from_origin_size(center - $Vec2::from(size) * 0.5, size)
			}

			/// The rectangle spanning two opposite corners, in either order.
			#[inline(always)]
			pub fn from_corners(a: $Vec2, b: $Vec2) -> Self {
				let lo = a.min(b);
				Self::from_origin_size(lo, (a.max(b) - lo).into())
			}

			/// The smallest rectangle holding every point; `None` for none.
			#[inline]
			pub fn from_points(points: impl IntoIterator<Item = $Vec2>) -> Option<Self> {
				let mut points = points.into_iter();
				let first = points.next()?;
				let (lo, hi) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
				Some(Self::from_origin_size(lo, (hi - lo).into()))
			}

			#[inline(always)]
			const fn simd(self) -> Simd<$T, 4> {
				Simd::from_array([self.x, self.y, self.w, self.h])
			}

			#[inline(always)]
			const fn of(v: Simd<$T, 4>) -> Self {
				let [x, y, w, h] = v.to_array();
				Self { x, y, w, h }
			}

			/// `[left, top, right, bottom]`.
			#[inline(always)]
			fn edges(self) -> Simd<$T, 4> {
				let v = self.simd();
				simd_swizzle!(v, [0, 1, 0, 1]) + simd_swizzle!(v, Simd::splat(0.0), [4, 4, 2, 3])
			}

			/// The top-left corner.
			#[inline(always)]
			pub const fn origin(&self) -> $Vec2 {
				$Vec2::new(self.x, self.y)
			}

			/// The bottom-right corner.
			#[inline(always)]
			pub fn max(&self) -> $Vec2 {
				let [_, _, r, b] = self.edges().to_array();
				$Vec2::new(r, b)
			}

			/// The width and height.
			#[inline(always)]
			pub const fn size(&self) -> $Size {
				$Size::new(self.w, self.h)
			}

			/// The center.
			#[inline(always)]
			pub fn center(&self) -> $Vec2 {
				self.origin() + $Vec2::new(self.w, self.h) * 0.5
			}

			/// The right edge.
			#[inline(always)]
			pub fn right(&self) -> $T {
				self.x + self.w
			}

			/// The bottom edge.
			#[inline(always)]
			pub fn bottom(&self) -> $T {
				self.y + self.h
			}

			/// The corners clockwise from the top-left (y down).
			#[inline(always)]
			pub fn corners(&self) -> [$Vec2; 4] {
				let [l, t, r, b] = self.edges().to_array();
				[$Vec2::new(l, t), $Vec2::new(r, t), $Vec2::new(r, b), $Vec2::new(l, b)]
			}

			/// True when the rectangle covers no area (either extent zero or
			/// negative).
			#[inline(always)]
			pub fn is_empty(&self) -> bool {
				self.size().is_empty()
			}

			/// The overlap of two rectangles (zero-sized at the nearer corner when
			/// disjoint).
			#[inline(always)]
			pub fn intersect(&self, o: &Self) -> Self {
				let lo = self.origin().max(o.origin());
				let hi = self.max().min(o.max());
				Self::from_origin_size(lo, (hi - lo).max($Vec2::ZERO).into())
			}

			/// The smallest rectangle containing both.
			#[inline(always)]
			pub fn union(&self, o: &Self) -> Self {
				let lo = self.origin().min(o.origin());
				Self::from_origin_size(lo, (self.max().max(o.max()) - lo).into())
			}

			/// This rectangle grown by `d` on every side (shrunk for a negative
			/// `d`, past zero size into a negative one).
			#[inline(always)]
			pub fn outset(&self, d: $T) -> Self {
				Self::of(self.simd() + Simd::from_array([-d, -d, 2.0 * d, 2.0 * d]))
			}

			/// This rectangle moved by `(dx, dy)`.
			#[inline(always)]
			pub fn translate(&self, dx: $T, dy: $T) -> Self {
				Self::of(self.simd() + Simd::from_array([dx, dy, 0.0, 0.0]))
			}

			/// Whether the rectangles overlap with positive area (shared edges
			/// do not count).
			#[inline(always)]
			pub fn intersects(&self, o: &Self) -> bool {
				let (a, b) = (self.edges(), o.edges());
				simd_swizzle!(a, b, [0, 1, 4, 5])
					.simd_lt(simd_swizzle!(b, a, [2, 3, 6, 7]))
					.all()
			}

			/// Whether the rectangles overlap or share an edge or corner.
			#[inline(always)]
			pub fn touches(&self, o: &Self) -> bool {
				let (a, b) = (self.edges(), o.edges());
				simd_swizzle!(a, b, [0, 1, 4, 5])
					.simd_le(simd_swizzle!(b, a, [2, 3, 6, 7]))
					.all()
			}

			/// Whether `p` lies inside, the left and top edges in, the right and
			/// bottom edges out.
			#[inline(always)]
			pub fn contains(&self, p: $Vec2) -> bool {
				let p = p.simd();
				(p.simd_ge(self.origin().simd()) & p.simd_lt(self.max().simd())).all()
			}

			/// Whether `p` lies inside or on any edge.
			#[inline(always)]
			pub fn contains_inclusive(&self, p: $Vec2) -> bool {
				let p = p.simd();
				(p.simd_ge(self.origin().simd()) & p.simd_le(self.max().simd())).all()
			}

			/// Whether `o` lies entirely inside, edges included.
			#[inline(always)]
			pub fn contains_rect(&self, o: &Self) -> bool {
				let (a, b) = (self.edges(), o.edges());
				(b.simd_ge(simd_swizzle!(a, [0, 1, 0, 1])) & b.simd_le(simd_swizzle!(a, [2, 3, 2, 3])))
					.all()
			}

			/// The bounds of this rectangle's corners under `m`.
			#[inline]
			pub fn transform(&self, m: &$Affine2) -> Self {
				let [a, b, c, d] = self.corners().map(|p| m.transform_point2(p));
				let lo = a.min(b).min(c).min(d);
				Self::from_origin_size(lo, (a.max(b).max(c).max(d) - lo).into())
			}

			/// Each of `x`, `y`, `w`, `h` interpolated: `self` at `t == 0`, `o`
			/// at `t == 1`.
			#[inline(always)]
			pub fn lerp(&self, o: &Self, t: $T) -> Self {
				Self::of(self.simd() * Simd::splat(1.0 - t) + o.simd() * Simd::splat(t))
			}
		}

		impl ::std::ops::Add<$Vec2> for $Rect {
			type Output = Self;

			/// This rectangle moved by `rhs`.
			#[inline(always)]
			fn add(self, rhs: $Vec2) -> Self {
				self.translate(rhs.x, rhs.y)
			}
		}

		impl ::std::ops::Sub<$Vec2> for $Rect {
			type Output = Self;

			/// This rectangle moved by `-rhs`.
			#[inline(always)]
			fn sub(self, rhs: $Vec2) -> Self {
				self.translate(-rhs.x, -rhs.y)
			}
		}

		impl ::std::ops::AddAssign<$Vec2> for $Rect {
			#[inline(always)]
			fn add_assign(&mut self, rhs: $Vec2) {
				*self = *self + rhs;
			}
		}

		impl ::std::ops::SubAssign<$Vec2> for $Rect {
			#[inline(always)]
			fn sub_assign(&mut self, rhs: $Vec2) {
				*self = *self - rhs;
			}
		}

		impl PartialEq for $Rect {
			#[inline(always)]
			fn eq(&self, rhs: &Self) -> bool {
				use ::std::simd::cmp::SimdPartialEq;
				self.simd().simd_eq(rhs.simd()).all()
			}
		}
	};
}

size!(Size, f32, Vec2);
size!(DSize, f64, DVec2);
rect!(Rect, f32, Vec2, Size, Affine2);
rect!(DRect, f64, DVec2, DSize, DAffine2);

impl Size {
	/// This size in `f64`.
	#[inline(always)]
	pub fn as_dsize(self) -> DSize {
		Vec2::from(self).as_dvec2().into()
	}
}

impl DSize {
	/// This size in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_size(self) -> Size {
		DVec2::from(self).as_vec2().into()
	}
}

impl Rect {
	/// This rectangle in `f64`.
	#[inline(always)]
	pub fn as_drect(self) -> DRect {
		use std::simd::num::SimdFloat;
		DRect::of(self.simd().cast())
	}
}

impl DRect {
	/// This rectangle in `f32` (rounded to nearest).
	#[inline(always)]
	pub fn as_rect(self) -> Rect {
		use std::simd::num::SimdFloat;
		Rect::of(self.simd().cast())
	}
}

impl From<Size> for DSize {
	#[inline(always)]
	fn from(s: Size) -> Self {
		s.as_dsize()
	}
}

impl From<Rect> for DRect {
	#[inline(always)]
	fn from(r: Rect) -> Self {
		r.as_drect()
	}
}
