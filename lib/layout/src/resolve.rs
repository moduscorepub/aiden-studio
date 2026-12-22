//! Arithmetic over possibly unknown values, and style lengths resolved
//! against a possibly unknown percentage basis.
//!
//! [`MaybeMath`]: an unknown (`None`) left-hand value stays unknown; an
//! unknown right-hand value leaves the left-hand one as it is.
//! [`MaybeResolve`]: percentages and `calc()` against an unknown basis, and
//! `auto` or keywords, resolve to `None`. [`ResolveOrZero`]: the same with
//! `0` for `None`.

use crate::{
	geometry::{Rect, Size},
	style::{AvailableSpace, Calc, Dimension, Length, LengthAuto},
};

/// `min`, `max`, `clamp`, `+` and `-` where either side may be unknown.
pub trait MaybeMath<In, Out> {
	/// The minimum of `self` and `rhs`.
	fn maybe_min(self, rhs: In) -> Out;
	/// The maximum of `self` and `rhs`.
	fn maybe_max(self, rhs: In) -> Out;
	/// `self` clamped between `min` and `max` (`max` first, so `min` wins).
	fn maybe_clamp(self, min: In, max: In) -> Out;
	/// `self + rhs`.
	fn maybe_add(self, rhs: In) -> Out;
	/// `self - rhs`.
	fn maybe_sub(self, rhs: In) -> Out;
}

impl MaybeMath<Self, Self> for Option<f32> {
	#[inline]
	fn maybe_min(self, rhs: Self) -> Self {
		match (self, rhs) {
			(Some(l), Some(r)) => Some(l.min(r)),
			_ => self,
		}
	}

	#[inline]
	fn maybe_max(self, rhs: Self) -> Self {
		match (self, rhs) {
			(Some(l), Some(r)) => Some(l.max(r)),
			_ => self,
		}
	}

	#[inline]
	fn maybe_clamp(self, min: Self, max: Self) -> Self {
		self.map(|base| base.maybe_clamp(min, max))
	}

	#[inline]
	fn maybe_add(self, rhs: Self) -> Self {
		match (self, rhs) {
			(Some(l), Some(r)) => Some(l + r),
			_ => self,
		}
	}

	#[inline]
	fn maybe_sub(self, rhs: Self) -> Self {
		match (self, rhs) {
			(Some(l), Some(r)) => Some(l - r),
			_ => self,
		}
	}
}

#[expect(clippy::single_option_map, reason = "the trait's operations on an unknown operand")]
impl MaybeMath<f32, Self> for Option<f32> {
	#[inline]
	fn maybe_min(self, rhs: f32) -> Self {
		self.map(|val| val.min(rhs))
	}

	#[inline]
	fn maybe_max(self, rhs: f32) -> Self {
		self.map(|val| val.max(rhs))
	}

	#[inline]
	fn maybe_clamp(self, min: f32, max: f32) -> Self {
		self.map(|val| val.min(max).max(min))
	}

	#[inline]
	fn maybe_add(self, rhs: f32) -> Self {
		self.map(|val| val + rhs)
	}

	#[inline]
	fn maybe_sub(self, rhs: f32) -> Self {
		self.map(|val| val - rhs)
	}
}

impl MaybeMath<Option<Self>, Self> for f32 {
	#[inline]
	fn maybe_min(self, rhs: Option<Self>) -> Self {
		rhs.map_or(self, |val| self.min(val))
	}

	#[inline]
	fn maybe_max(self, rhs: Option<Self>) -> Self {
		rhs.map_or(self, |val| self.max(val))
	}

	#[inline]
	fn maybe_clamp(self, min: Option<Self>, max: Option<Self>) -> Self {
		let capped = max.map_or(self, |max| self.min(max));
		min.map_or(capped, |min| capped.max(min))
	}

	#[inline]
	fn maybe_add(self, rhs: Option<Self>) -> Self {
		rhs.map_or(self, |val| self + val)
	}

	#[inline]
	fn maybe_sub(self, rhs: Option<Self>) -> Self {
		rhs.map_or(self, |val| self - val)
	}
}

impl MaybeMath<f32, Self> for AvailableSpace {
	/// A constraint under a definite limit becomes the limit.
	#[inline]
	fn maybe_min(self, rhs: f32) -> Self {
		match self {
			Self::Definite(val) => Self::Definite(val.min(rhs)),
			Self::MinContent | Self::MaxContent => Self::Definite(rhs),
		}
	}

	#[inline]
	fn maybe_max(self, rhs: f32) -> Self {
		self.map_definite_value(|val| val.max(rhs))
	}

	#[inline]
	fn maybe_clamp(self, min: f32, max: f32) -> Self {
		self.map_definite_value(|val| val.min(max).max(min))
	}

	#[inline]
	fn maybe_add(self, rhs: f32) -> Self {
		self.map_definite_value(|val| val + rhs)
	}

	#[inline]
	fn maybe_sub(self, rhs: f32) -> Self {
		self.map_definite_value(|val| val - rhs)
	}
}

impl MaybeMath<Option<f32>, Self> for AvailableSpace {
	/// A constraint under a definite limit becomes the limit.
	#[inline]
	fn maybe_min(self, rhs: Option<f32>) -> Self {
		match (self, rhs) {
			(_, Some(rhs)) => self.maybe_min(rhs),
			(_, None) => self,
		}
	}

	#[inline]
	fn maybe_max(self, rhs: Option<f32>) -> Self {
		rhs.map_or(self, |rhs| self.maybe_max(rhs))
	}

	#[inline]
	fn maybe_clamp(self, min: Option<f32>, max: Option<f32>) -> Self {
		self.map_definite_value(|val| val.maybe_clamp(min, max))
	}

	#[inline]
	fn maybe_add(self, rhs: Option<f32>) -> Self {
		rhs.map_or(self, |rhs| self.maybe_add(rhs))
	}

	#[inline]
	fn maybe_sub(self, rhs: Option<f32>) -> Self {
		rhs.map_or(self, |rhs| self.maybe_sub(rhs))
	}
}

impl<In, Out, T: MaybeMath<In, Out>> MaybeMath<Size<In>, Size<Out>> for Size<T> {
	#[inline]
	fn maybe_min(self, rhs: Size<In>) -> Size<Out> {
		Size { width: self.width.maybe_min(rhs.width), height: self.height.maybe_min(rhs.height) }
	}

	#[inline]
	fn maybe_max(self, rhs: Size<In>) -> Size<Out> {
		Size { width: self.width.maybe_max(rhs.width), height: self.height.maybe_max(rhs.height) }
	}

	#[inline]
	fn maybe_clamp(self, min: Size<In>, max: Size<In>) -> Size<Out> {
		Size {
			width:  self.width.maybe_clamp(min.width, max.width),
			height: self.height.maybe_clamp(min.height, max.height),
		}
	}

	#[inline]
	fn maybe_add(self, rhs: Size<In>) -> Size<Out> {
		Size { width: self.width.maybe_add(rhs.width), height: self.height.maybe_add(rhs.height) }
	}

	#[inline]
	fn maybe_sub(self, rhs: Size<In>) -> Size<Out> {
		Size { width: self.width.maybe_sub(rhs.width), height: self.height.maybe_sub(rhs.height) }
	}
}

/// Resolves a style length against a percentage basis; `None` when it
/// cannot (an unknown basis, `auto`, a keyword).
pub trait MaybeResolve<In, Out> {
	/// The value in CSS px, `calc()` resolved through `calc`.
	fn maybe_resolve(self, basis: In, calc: impl Fn(Calc, f32) -> f32) -> Out;
}

impl MaybeResolve<Option<f32>, Option<f32>> for Length {
	#[inline]
	fn maybe_resolve(self, basis: Option<f32>, calc: impl Fn(Calc, f32) -> f32) -> Option<f32> {
		match self {
			Self::Px(v) => Some(v),
			Self::Percent(p) => basis.map(|b| b * p),
			Self::Calc(c) => basis.map(|b| calc(c, b)),
		}
	}
}

impl MaybeResolve<Option<f32>, Option<f32>> for LengthAuto {
	#[inline]
	fn maybe_resolve(self, basis: Option<f32>, calc: impl Fn(Calc, f32) -> f32) -> Option<f32> {
		match self {
			Self::Px(v) => Some(v),
			Self::Percent(p) => basis.map(|b| b * p),
			Self::Calc(c) => basis.map(|b| calc(c, b)),
			Self::Auto => None,
		}
	}
}

impl MaybeResolve<Option<f32>, Option<f32>> for Dimension {
	/// Sizing keywords resolve to `None`: the algorithms that support them
	/// measure the box instead.
	#[inline]
	fn maybe_resolve(self, basis: Option<f32>, calc: impl Fn(Calc, f32) -> f32) -> Option<f32> {
		match self {
			Self::Px(v) => Some(v),
			Self::Percent(p) => basis.map(|b| b * p),
			Self::Calc(c) => basis.map(|b| calc(c, b)),
			Self::Auto | Self::MinContent | Self::MaxContent | Self::Content => None,
		}
	}
}

impl<T: MaybeResolve<Option<f32>, Option<f32>>> MaybeResolve<f32, Option<f32>> for T {
	#[inline]
	fn maybe_resolve(self, basis: f32, calc: impl Fn(Calc, f32) -> f32) -> Option<f32> {
		self.maybe_resolve(Some(basis), calc)
	}
}

impl<In, Out, T: MaybeResolve<In, Out>> MaybeResolve<Size<In>, Size<Out>> for Size<T> {
	/// Widths against the basis' width, heights against its height.
	#[inline]
	fn maybe_resolve(self, basis: Size<In>, calc: impl Fn(Calc, f32) -> f32) -> Size<Out> {
		Size {
			width:  self.width.maybe_resolve(basis.width, &calc),
			height: self.height.maybe_resolve(basis.height, &calc),
		}
	}
}

/// [`MaybeResolve`] with `0` where it cannot resolve.
pub trait ResolveOrZero<In, Out> {
	/// The value in CSS px, or `0`.
	fn resolve_or_zero(self, basis: In, calc: impl Fn(Calc, f32) -> f32) -> Out;
}

impl<T: MaybeResolve<Option<f32>, Option<f32>>> ResolveOrZero<Option<f32>, f32> for T {
	#[inline]
	fn resolve_or_zero(self, basis: Option<f32>, calc: impl Fn(Calc, f32) -> f32) -> f32 {
		self.maybe_resolve(basis, calc).unwrap_or(0.0)
	}
}

impl<In, T: ResolveOrZero<In, f32>> ResolveOrZero<Size<In>, Size<f32>> for Size<T> {
	/// Widths against the basis' width, heights against its height.
	#[inline]
	fn resolve_or_zero(self, basis: Size<In>, calc: impl Fn(Calc, f32) -> f32) -> Size<f32> {
		Size {
			width:  self.width.resolve_or_zero(basis.width, &calc),
			height: self.height.resolve_or_zero(basis.height, &calc),
		}
	}
}

impl<In: Copy, T: ResolveOrZero<In, f32>> ResolveOrZero<Size<In>, Rect<f32>> for Rect<T> {
	/// Horizontal sides against the basis' width, vertical ones against its
	/// height.
	#[inline]
	fn resolve_or_zero(self, basis: Size<In>, calc: impl Fn(Calc, f32) -> f32) -> Rect<f32> {
		Rect {
			left:   self.left.resolve_or_zero(basis.width, &calc),
			right:  self.right.resolve_or_zero(basis.width, &calc),
			top:    self.top.resolve_or_zero(basis.height, &calc),
			bottom: self.bottom.resolve_or_zero(basis.height, &calc),
		}
	}
}

impl<T: ResolveOrZero<Option<f32>, f32>> ResolveOrZero<Option<f32>, Rect<f32>> for Rect<T> {
	/// Every side against one basis (margins and padding: the containing
	/// block's width).
	#[inline]
	fn resolve_or_zero(self, basis: Option<f32>, calc: impl Fn(Calc, f32) -> f32) -> Rect<f32> {
		Rect {
			left:   self.left.resolve_or_zero(basis, &calc),
			right:  self.right.resolve_or_zero(basis, &calc),
			top:    self.top.resolve_or_zero(basis, &calc),
			bottom: self.bottom.resolve_or_zero(basis, &calc),
		}
	}
}
