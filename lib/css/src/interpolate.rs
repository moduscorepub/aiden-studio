//! Value interpolation for transitions and animations, plus transform-list
//! matrix resolution and CSS Transforms 2 decomposition.

use std::{borrow::Cow, iter};

use aiden_color::{PremulRgba, Rgba};
use aiden_math::{DMat4, DQuat, DVec3, DVec4, Mat4, Vec2, Vec3};

use crate::{
	CssBox, CssList, CssShared, Property, Syntax, Transform,
	transform::Op,
	values::{
		BgSize, Calc, FilterFn, InsetRect, Length, LengthContext, Position, Shadow, TrackList,
		TrackSize, Value, lerp,
	},
};

fn lerp_clip(a: &crate::ClipShape, b: &crate::ClipShape, t: f32) -> Option<crate::ClipShape> {
	use crate::{ClipShape as S, ShapeRadius as R};

	let radius = |a: &R, b: &R| match (a, b) {
		(R::Length(a), R::Length(b)) => Some(R::Length(lerp_length(a, b, t))),
		_ if a == b => Some(a.clone()),
		_ => None,
	};
	Some(match (a, b) {
		(S::Inset(x), S::Inset(y)) => S::Inset(InsetRect {
			top:    lerp_length(&x.top, &y.top, t),
			right:  lerp_length(&x.right, &y.right, t),
			bottom: lerp_length(&x.bottom, &y.bottom, t),
			left:   lerp_length(&x.left, &y.left, t),
			radii:  std::array::from_fn(|i| {
				let ((ah, av), (bh, bv)) = (&x.radii[i], &y.radii[i]);
				(lerp_length(ah, bh, t), lerp_length(av, bv, t))
			}),
		}),
		(S::Circle(x, ap), S::Circle(y, bp)) => S::Circle(radius(x, y)?, lerp_position(ap, bp, t)),
		(S::Ellipse(ax, ay, ap), S::Ellipse(bx, by, bp)) => {
			S::Ellipse(radius(ax, bx)?, radius(ay, by)?, lerp_position(ap, bp, t))
		},
		(S::Polygon(ar, a), S::Polygon(br, b)) if ar == br && a.len() == b.len() => S::Polygon(
			*ar,
			a.iter()
				.zip(b)
				.map(|((ax, ay), (bx, by))| (lerp_length(ax, bx, t), lerp_length(ay, by, t)))
				.collect(),
		),
		(S::Path(ar, a), S::Path(br, b)) if ar == br => S::Path(*ar, a.interpolate(b, t)?),
		_ => return None,
	})
}

/// The identity matrix.
pub const IDENTITY: Mat4 = Mat4::IDENTITY;

/// Interpolates `a` → `b` at progress `t` (may overshoot for back-easing).
///
/// Returns `None` when the pair is not interpolable (discrete animation).
/// Equal values interpolate to themselves.
#[must_use]
pub fn interpolate(a: &Value, b: &Value, t: f32) -> Option<Value> {
	use Value as V;
	Some(match (a, b) {
		(V::Length(x), V::Length(y)) => V::Length(lerp_length(x, y, t)),
		(V::SvgPath(x), V::SvgPath(y)) => V::SvgPath(x.interpolate(y, t)?),
		(V::Number(x), V::Number(y)) => V::Number(lerp(*x, *y, t)),
		(V::Integer(x), V::Integer(y)) => V::Integer(lerp_integer(*x, *y, t)),
		(V::Percentage(x), V::Percentage(y)) => V::Percentage(lerp(*x, *y, t)),
		(V::Color(x), V::Color(y)) => V::Color(lerp_color(*x, *y, t)),
		(V::Radius(ax, ay), V::Radius(bx, by)) => {
			V::Radius(lerp_length(ax, bx, t), lerp_length(ay, by, t))
		},
		(V::Position(x), V::Position(y)) => V::Position(lerp_position(x, y, t)),
		(V::Positions(x), V::Positions(y)) if x.len() == y.len() => V::Positions(
			x.iter()
				.zip(y.iter())
				.map(|(p, q)| lerp_position(p, q, t))
				.collect(),
		),
		(V::Sizes(x), V::Sizes(y)) if x.len() == y.len() => V::Sizes(
			x.iter()
				.zip(y.iter())
				.map(|(p, q)| lerp_bg_size(p, q, t))
				.collect::<Option<_>>()?,
		),
		(V::Shadows(x), V::Shadows(y)) => V::Shadows(lerp_shadows(x, y, t)?),
		(V::Transforms(x), V::Transforms(y)) => V::Transforms(lerp_transforms(x, y, t)),
		(V::Filters(x), V::Filters(y)) => V::Filters(lerp_filters(x, y, t)?),
		(V::ClipPath(x), V::ClipPath(y)) if x.reference == y.reference => {
			if x == y {
				return Some(a.clone());
			}
			V::ClipPath(CssBox::new(crate::ClipPath {
				reference: x.reference,
				shape:     Some(lerp_clip(x.shape.as_ref()?, y.shape.as_ref()?, t)?),
			}))
		},
		(V::GridTracks(x), V::GridTracks(y))
			if x.tracks.len() == y.tracks.len() && x.repeat == y.repeat =>
		{
			V::GridTracks(TrackList {
				tracks: x
					.tracks
					.iter()
					.zip(&y.tracks)
					.map(|(p, q)| lerp_track(p, q, t))
					.collect::<Option<_>>()?,
				repeat: x.repeat,
			})
		},
		(V::Dashes(x), V::Dashes(y)) if !x.is_empty() && !y.is_empty() => {
			V::Dashes(lerp_dashes(x, y, t))
		},
		// Paint server references, including their fallbacks, are discrete.
		(V::Url(_) | V::PaintUrl(_), _) | (_, V::Url(_) | V::PaintUrl(_)) => {
			return (a == b).then(|| a.clone());
		},
		(V::Native(x), V::Native(y)) => match x.interpolate(y, t) {
			Some(v) => V::Native(v),
			None => return (x == y).then(|| a.clone()),
		},
		_ => return crate::native_interpolate::value(a, b, t),
	})
}

/// The longhands whose values [`interpolate`] could blend but Chrome flips at
/// 50%, as it animates them discretely: `grid-auto-rows` and
/// `grid-auto-columns` (unlike `grid-template-rows`/`-columns`, whose track
/// lists Chrome interpolates; fixture `animation.html`).
const DISCRETE: &[Property] = &[Property::GridAutoRows, Property::GridAutoColumns];

/// [`interpolate`] for values of `property`.
///
/// A registered [`Syntax::Native`] property's own interpolation when it has
/// one, else by value kind; `None` (discrete) for the [`DISCRETE`] longhands.
/// Transitions and animations call this per animated property.
#[must_use]
pub fn interpolate_property(property: Property, a: &Value, b: &Value, t: f32) -> Option<Value> {
	if DISCRETE.contains(&property) {
		return None;
	}
	if let Some(Syntax::Native { interpolate: Some(own), .. }) = property.syntax() {
		return Some(own(a, b, t));
	}
	interpolate(a, b, t)
}

/// Rounds an interpolated integer.
fn lerp_integer(a: i32, b: i32, t: f32) -> i32 {
	lerp(a as f32, b as f32, t).round() as i32
}

/// Interpolates lengths: same unit directly, otherwise as `calc()`.
#[must_use]
pub fn lerp_length(a: &Length, b: &Length, t: f32) -> Length {
	if let (Some((ua, va)), Some((ub, vb))) = (a.split(), b.split()) {
		if ua == ub {
			return ua.make(lerp(va, vb, t));
		}
		if a.is_zero() {
			return ub.make(vb * t);
		}
		if b.is_zero() {
			return ua.make(va * (1.0 - t));
		}
	}
	Length::from_calc(Calc::Sum(
		CssBox::new(Calc::Product(
			CssBox::new(a.clone().into_calc()),
			CssBox::new(Calc::Number(1.0 - t)),
		)),
		CssBox::new(Calc::Product(CssBox::new(b.clone().into_calc()), CssBox::new(Calc::Number(t)))),
	))
}

/// Interpolates colors in premultiplied sRGB.
#[must_use]
pub fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
	let PremulRgba([r, g, b, alpha]) = a.premultiply().lerp(b.premultiply(), t);
	PremulRgba([r, g, b, alpha.clamp(0.0, 1.0)])
		.unpremultiply()
		.clamp()
}

/// Interpolates positions component-wise.
pub fn lerp_position(a: &Position, b: &Position, t: f32) -> Position {
	Position { x: lerp_length(&a.x, &b.x, t), y: lerp_length(&a.y, &b.y, t) }
}

/// Interpolates explicit background sizes.
fn lerp_bg_size(a: &BgSize, b: &BgSize, t: f32) -> Option<BgSize> {
	match (a, b) {
		(BgSize::Explicit(aw, ah), BgSize::Explicit(bw, bh)) => {
			let axis = |p: &Option<Length>, q: &Option<Length>| match (p, q) {
				(Some(p), Some(q)) => Some(Some(lerp_length(p, q, t))),
				(None, None) => Some(None),
				_ => None,
			};
			Some(BgSize::Explicit(axis(aw, bw)?, axis(ah, bh)?))
		},
		_ => (a == b).then(|| a.clone()),
	}
}

/// Interpolates one shadow; `None` if inset flags or currentColor-ness differ.
fn lerp_shadow(a: &Shadow, b: &Shadow, t: f32) -> Option<Shadow> {
	if a.inset != b.inset {
		return None;
	}
	let color = match (a.color, b.color) {
		(Some(x), Some(y)) => Some(lerp_color(x, y, t)),
		(None, None) => None,
		_ => return None,
	};
	Some(Shadow {
		inset: a.inset,
		x: lerp_length(&a.x, &b.x, t),
		y: lerp_length(&a.y, &b.y, t),
		blur: lerp_length(&a.blur, &b.blur, t),
		spread: lerp_length(&a.spread, &b.spread, t),
		color,
	})
}

/// Interpolates shadow lists, padding the shorter with transparent zero
/// shadows.
fn lerp_shadows(a: &[Shadow], b: &[Shadow], t: f32) -> Option<CssList<Shadow>> {
	let n = a.len().max(b.len());
	(0..n)
		.map(|i| {
			let x = a
				.get(i)
				.cloned()
				.unwrap_or_else(|| Shadow::transparent(b[i].inset));
			let y = b
				.get(i)
				.cloned()
				.unwrap_or_else(|| Shadow::transparent(a[i].inset));
			lerp_shadow(&x, &y, t)
		})
		.collect()
}

/// Interpolates grid tracks (`fr` with `fr`, lengths with lengths).
fn lerp_track(a: &TrackSize, b: &TrackSize, t: f32) -> Option<TrackSize> {
	Some(match (a, b) {
		(TrackSize::Fr(x), TrackSize::Fr(y)) => TrackSize::Fr(lerp(*x, *y, t).max(0.0)),
		(TrackSize::Length(x), TrackSize::Length(y)) => TrackSize::Length(lerp_length(x, y, t)),
		(TrackSize::FitContent(x), TrackSize::FitContent(y)) => {
			TrackSize::FitContent(lerp_length(x, y, t))
		},
		(TrackSize::MinMax(a0, a1), TrackSize::MinMax(b0, b1)) => {
			TrackSize::MinMax(CssBox::new(lerp_track(a0, b0, t)?), CssBox::new(lerp_track(a1, b1, t)?))
		},
		_ => return (a == b).then(|| a.clone()),
	})
}

/// Greatest common divisor.
const fn gcd(a: usize, b: usize) -> usize {
	if b == 0 { a } else { gcd(b, a % b) }
}

/// Interpolates dash arrays after repeating both to their least common multiple
/// length.
fn lerp_dashes(a: &[Length], b: &[Length], t: f32) -> CssList<Length> {
	let n = a.len() / gcd(a.len(), b.len()) * b.len();
	(0..n)
		.map(|i| lerp_length(&a[i % a.len()], &b[i % b.len()], t))
		.collect()
}

/// The identity filter of the same kind as `f` (a registered function's
/// from its [`crate::FilterIdentity`]); `None` for `url()` and registered
/// functions without one.
fn filter_identity(f: &FilterFn) -> Option<FilterFn> {
	Some(match f {
		FilterFn::Blur(_) => FilterFn::Blur(Length::ZERO),
		FilterFn::Brightness(_) => FilterFn::Brightness(1.0),
		FilterFn::Contrast(_) => FilterFn::Contrast(1.0),
		FilterFn::Grayscale(_) => FilterFn::Grayscale(0.0),
		FilterFn::HueRotate(_) => FilterFn::HueRotate(0.0),
		FilterFn::Invert(_) => FilterFn::Invert(0.0),
		FilterFn::Opacity(_) => FilterFn::Opacity(1.0),
		FilterFn::Saturate(_) => FilterFn::Saturate(1.0),
		FilterFn::Sepia(_) => FilterFn::Sepia(0.0),
		FilterFn::DropShadow(_) => FilterFn::DropShadow(Shadow::transparent(false)),
		FilterFn::Registered { id, args } => {
			FilterFn::Registered { id: *id, args: id.identity(args)?.into() }
		},
		FilterFn::Url(_) => return None,
		FilterFn::Glass(glass) => FilterFn::Glass(crate::values::Glass { formed: 0.0, ..*glass }),
	})
}

/// Interpolates two filter functions of the same kind.
fn lerp_filter(a: &FilterFn, b: &FilterFn, t: f32) -> Option<FilterFn> {
	use FilterFn as F;
	Some(match (a, b) {
		(F::Blur(x), F::Blur(y)) => F::Blur(lerp_length(x, y, t)),
		(F::Brightness(x), F::Brightness(y)) => F::Brightness(lerp(*x, *y, t).max(0.0)),
		(F::Contrast(x), F::Contrast(y)) => F::Contrast(lerp(*x, *y, t).max(0.0)),
		(F::Grayscale(x), F::Grayscale(y)) => F::Grayscale(lerp(*x, *y, t).clamp(0.0, 1.0)),
		(F::HueRotate(x), F::HueRotate(y)) => F::HueRotate(lerp(*x, *y, t)),
		(F::Invert(x), F::Invert(y)) => F::Invert(lerp(*x, *y, t).clamp(0.0, 1.0)),
		(F::Opacity(x), F::Opacity(y)) => F::Opacity(lerp(*x, *y, t).clamp(0.0, 1.0)),
		(F::Saturate(x), F::Saturate(y)) => F::Saturate(lerp(*x, *y, t).max(0.0)),
		(F::Sepia(x), F::Sepia(y)) => F::Sepia(lerp(*x, *y, t).clamp(0.0, 1.0)),
		(F::DropShadow(x), F::DropShadow(y)) => F::DropShadow(lerp_shadow(x, y, t)?),
		(F::Registered { id: x, args: p }, F::Registered { id: y, args: q }) if x == y => {
			F::Registered { id: *x, args: lerp_args(p, q, t)? }
		},
		// Frost and formation interpolate; a tint against none is discrete.
		(F::Glass(x), F::Glass(y)) => F::Glass(crate::values::Glass {
			frost:  lerp(x.frost, y.frost, t),
			formed: lerp(x.formed, y.formed, t),
			tint:   match (x.tint, y.tint) {
				(Some(p), Some(q)) => Some(lerp_color(p, q, t)),
				(p, q) if p == q => p,
				_ => return None,
			},
		}),
		_ => return (a == b).then(|| a.clone()),
	})
}

/// Interpolates a registered function's arguments pairwise by value kind;
/// `None` (discrete) when their counts differ or a pair does not
/// interpolate.
pub fn lerp_args(a: &[Value], b: &[Value], t: f32) -> Option<CssShared<Value>> {
	if a.len() != b.len() {
		return None;
	}
	a.iter().zip(b).map(|(a, b)| interpolate(a, b, t)).collect()
}

/// Interpolates filter lists (Filter Effects 1 §"Interpolation of Filters"):
/// functions pair up by position and must match by kind; the shorter list
/// (`none` is empty) is padded with the identity of the longer one's
/// functions. Any mismatch or a function without an identity animates the
/// whole list discretely.
fn lerp_filters(a: &[FilterFn], b: &[FilterFn], t: f32) -> Option<CssList<FilterFn>> {
	let n = a.len().max(b.len());
	(0..n)
		.map(|i| {
			let x = match a.get(i) {
				Some(f) => f.clone(),
				None => filter_identity(&b[i])?,
			};
			let y = match b.get(i) {
				Some(f) => f.clone(),
				None => filter_identity(&a[i])?,
			};
			lerp_filter(&x, &y, t)
		})
		.collect()
}

// ---------------------------------------------------------------------------
// Transforms
// ---------------------------------------------------------------------------

/// The identity function of the same primitive as `f`.
const fn transform_identity(f: &Op) -> Op {
	match f {
		Op::Translate(..) => Op::Translate(Length::ZERO, Length::ZERO, Length::ZERO),
		Op::Scale(..) => Op::Scale(1.0, 1.0, 1.0),
		Op::Rotate { x, y, z, .. } => Op::Rotate { x: *x, y: *y, z: *z, angle: 0.0 },
		Op::Skew(..) => Op::Skew(Vec2::ZERO),
		Op::Perspective(_) => Op::Perspective(None),
		Op::Matrix(_) | Op::Interpolated { .. } => Op::Matrix(IDENTITY),
	}
}

/// Normalizes a rotation axis (zero axes become z).
fn unit_axis(x: f32, y: f32, z: f32) -> Vec3 {
	let axis = Vec3::new(x, y, z);
	if axis.length() <= f32::EPSILON {
		Vec3::Z
	} else {
		axis.normalize()
	}
}

/// CSS Transforms 2 §12.2 clamps a numeric depth at use, never in the authored
/// value.
const fn inverse_depth(depth: f32) -> f32 {
	depth.max(1.0).recip()
}

/// Inverse perspective depth (`0` for `none`), if absolute.
fn perspective_inverse(p: Option<&Length>) -> Option<f32> {
	match p {
		None => Some(0.0),
		Some(l) => l.as_px().map(inverse_depth),
	}
}

/// Interpolates two primitives of the same kind; `None` if they need matrices.
fn lerp_primitive(a: &Op, b: &Op, t: f32) -> Option<Op> {
	use Op as T;
	Some(match (a, b) {
		(T::Translate(ax, ay, az), T::Translate(bx, by, bz)) => {
			T::Translate(lerp_length(ax, bx, t), lerp_length(ay, by, t), lerp_length(az, bz, t))
		},
		(T::Scale(ax, ay, az), T::Scale(bx, by, bz)) => {
			T::Scale(lerp(*ax, *bx, t), lerp(*ay, *by, t), lerp(*az, *bz, t))
		},
		(
			T::Rotate { x: ax, y: ay, z: az, angle: aa },
			T::Rotate { x: bx, y: by, z: bz, angle: ba },
		) => {
			let (ua, ub) = (unit_axis(*ax, *ay, *az), unit_axis(*bx, *by, *bz));
			let same = ua.abs_diff_eq(ub, 1e-5);
			if same || aa.abs() < f32::EPSILON || ba.abs() < f32::EPSILON {
				let axis = if aa.abs() < f32::EPSILON && !same {
					ub
				} else {
					ua
				};
				T::Rotate { x: axis.x, y: axis.y, z: axis.z, angle: lerp(*aa, *ba, t) }
			} else {
				return None;
			}
		},
		(T::Skew(a), T::Skew(b)) => T::Skew(a + (b - a) * t),
		(T::Perspective(pa), T::Perspective(pb)) => {
			let (ia, ib) = (perspective_inverse(pa.as_ref())?, perspective_inverse(pb.as_ref())?);
			let inv = lerp(ia, ib, t).max(0.0);
			T::Perspective((inv > 0.0).then_some(Length::Px(1.0 / inv)))
		},
		_ => return None,
	})
}

/// Only the suffix starting at the first mismatch needs matrix interpolation.
/// Defer it when the box is unknown; a singular matrix selects a discrete
/// suffix.
fn lerp_suffix(a: &Transform, b: &Transform, start: usize, t: f32) -> Option<Op> {
	let relative = |l: &Length| l.as_px().is_none();
	if a.any_length(start, &relative) || b.any_length(start, &relative) {
		return Some(Op::Interpolated { from: a.clone(), to: b.clone(), start, progress: t });
	}
	let cx = LengthContext::default();
	let ma = suffix_matrix(a, start, &cx, 0.0, 0.0);
	let mb = suffix_matrix(b, start, &cx, 0.0, 0.0);
	interpolate_matrices(&ma, &mb, t).map(Op::Matrix)
}

/// Interpolates CSS transform lists, padding the shorter list with identities.
/// Matching primitives keep their authored angles even if a later pair requires
/// matrix decomposition.
#[must_use]
pub fn lerp_transforms(a: &Transform, b: &Transform, t: f32) -> Transform {
	let mut indices = 0..a.len().max(b.len());
	let mut discrete: Option<&Transform> = None;
	iter::from_fn(|| {
		let i = indices.next()?;
		if let Some(list) = discrete {
			return list.get(i).map(Cow::into_owned);
		}
		let pair = match (a.get(i), b.get(i)) {
			(Some(x), Some(y)) => lerp_primitive(&x, &y, t),
			(Some(x), None) => lerp_primitive(&x, &transform_identity(&x), t),
			(None, Some(y)) => lerp_primitive(&transform_identity(&y), &y, t),
			(None, None) => unreachable!(),
		};
		if pair.is_some() {
			return pair;
		}
		if let Some(suffix) = lerp_suffix(a, b, i, t) {
			indices = 0..0;
			return Some(suffix);
		}
		let side = if t < 0.5 { a } else { b };
		discrete = Some(side);
		side.get(i).map(Cow::into_owned)
	})
	.collect()
}

fn function_matrix(f: &Op, cx: &LengthContext, width: f32, height: f32) -> Mat4 {
	let mut m = Mat4::IDENTITY;
	match f {
		Op::Translate(x, y, z) => {
			m.w_axis.x = x.resolve(&LengthContext { percent_base: width, ..*cx });
			m.w_axis.y = y.resolve(&LengthContext { percent_base: height, ..*cx });
			m.w_axis.z = z.resolve(&LengthContext { percent_base: 0.0, ..*cx });
		},
		Op::Scale(x, y, z) => {
			m.x_axis.x = *x;
			m.y_axis.y = *y;
			m.z_axis.z = *z;
		},
		Op::Rotate { x, y, z, angle } => {
			let Vec3 { x, y, z } = unit_axis(*x, *y, *z);
			let half = angle.to_radians() / 2.0;
			let sc = half.sin() * half.cos();
			let sq = half.sin() * half.sin();
			// Row-major rotation R; each column is an axis: axis[col][row] =
			// R[row][col].
			m.x_axis.x = 1.0 - 2.0 * (y * y + z * z) * sq;
			m.y_axis.x = 2.0 * (x * y * sq - z * sc);
			m.z_axis.x = 2.0 * (x * z * sq + y * sc);
			m.x_axis.y = 2.0 * (x * y * sq + z * sc);
			m.y_axis.y = 1.0 - 2.0 * (x * x + z * z) * sq;
			m.z_axis.y = 2.0 * (y * z * sq - x * sc);
			m.x_axis.z = 2.0 * (x * z * sq - y * sc);
			m.y_axis.z = 2.0 * (y * z * sq + x * sc);
			m.z_axis.z = 1.0 - 2.0 * (x * x + y * y) * sq;
		},
		Op::Skew(skew) => {
			m.y_axis.x = skew.x.to_radians().tan();
			m.x_axis.y = skew.y.to_radians().tan();
		},
		Op::Perspective(None) => {},
		Op::Perspective(Some(l)) => m.z_axis.w = -inverse_depth(l.resolve(cx)),
		Op::Matrix(matrix) => m = *matrix,
		Op::Interpolated { from, to, start, progress } => {
			let ma = suffix_matrix(from, *start, cx, width, height);
			let mb = suffix_matrix(to, *start, cx, width, height);
			m = interpolate_matrices(&ma, &mb, *progress).unwrap_or(if *progress < 0.5 {
				ma
			} else {
				mb
			});
		},
	}
	m
}

/// The combined matrix of a transform list for a `width` × `height` reference
/// box (origin handling is the caller's).
#[must_use]
pub fn transform_matrix(list: &Transform, cx: &LengthContext, width: f32, height: f32) -> Mat4 {
	suffix_matrix(list, 0, cx, width, height)
}

fn suffix_matrix(
	list: &Transform,
	start: usize,
	cx: &LengthContext,
	width: f32,
	height: f32,
) -> Mat4 {
	list
		.iter()
		.skip(start)
		.map(|op| function_matrix(&op, cx, width, height))
		.reduce(|a, b| a * b)
		.unwrap_or(Mat4::IDENTITY)
}

/// A decomposed 3D matrix (CSS Transforms 2 §"Decomposing a 3D matrix").
#[derive(Clone, Copy, Debug)]
struct Decomposed {
	/// Translation.
	translate:   DVec3,
	/// Scale.
	scale:       DVec3,
	/// Skew (xy, xz, yz).
	skew:        DVec3,
	/// Perspective.
	perspective: DVec4,
	/// Rotation quaternion (x, y, z, w).
	quaternion:  DQuat,
}

/// Decomposes a matrix; `None` if singular.
fn decompose(matrix: &Mat4) -> Option<Decomposed> {
	let mut m = matrix.as_dmat4();
	if m.w_axis.w.abs() < 1e-12 {
		return None;
	}
	m /= m.w_axis.w;
	let mut pm = m;
	pm.x_axis.w = 0.0;
	pm.y_axis.w = 0.0;
	pm.z_axis.w = 0.0;
	pm.w_axis.w = 1.0;
	if pm.determinant().abs() < 1e-12 {
		return None;
	}
	let inverse = pm.inverse();
	let perspective =
		if m.x_axis.w.abs() > 1e-12 || m.y_axis.w.abs() > 1e-12 || m.z_axis.w.abs() > 1e-12 {
			// perspective = transpose(inverse) · rhs.
			let rhs = DVec4::new(m.x_axis.w, m.y_axis.w, m.z_axis.w, m.w_axis.w);
			inverse.transpose() * rhs
		} else {
			DVec4::new(0.0, 0.0, 0.0, 1.0)
		};
	let translate = m.w_axis.truncate();
	let mut row = [m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate()];
	let mut scale = DVec3::ZERO;
	let mut skew = DVec3::ZERO;
	scale.x = row[0].length();
	row[0] = row[0].normalize_or_zero();
	skew.x = row[0].dot(row[1]);
	row[1] += row[0] * -skew.x;
	scale.y = row[1].length();
	row[1] = row[1].normalize_or_zero();
	if scale.y.abs() > 0.0 {
		skew.x /= scale.y;
	}
	skew.y = row[0].dot(row[2]);
	row[2] += row[0] * -skew.y;
	skew.z = row[1].dot(row[2]);
	row[2] += row[1] * -skew.z;
	scale.z = row[2].length();
	row[2] = row[2].normalize_or_zero();
	if scale.z.abs() > 0.0 {
		skew.y /= scale.z;
		skew.z /= scale.z;
	}
	if row[0].dot(row[1].cross(row[2])) < 0.0 {
		scale = -scale;
		for r in &mut row {
			*r = -*r;
		}
	}
	let mut q = DVec4::new(
		0.5 * (1.0 + row[0].x - row[1].y - row[2].z).max(0.0).sqrt(),
		0.5 * (1.0 - row[0].x + row[1].y - row[2].z).max(0.0).sqrt(),
		0.5 * (1.0 - row[0].x - row[1].y + row[2].z).max(0.0).sqrt(),
		0.5 * (1.0 + row[0].x + row[1].y + row[2].z).max(0.0).sqrt(),
	);
	if row[2].y > row[1].z {
		q.x = -q.x;
	}
	if row[0].z > row[2].x {
		q.y = -q.y;
	}
	if row[1].x > row[0].y {
		q.z = -q.z;
	}
	Some(Decomposed { translate, scale, skew, perspective, quaternion: DQuat::from_vec4(q) })
}

/// Recomposes a decomposed matrix.
fn recompose(d: &Decomposed) -> Mat4 {
	let mut m = DMat4::IDENTITY;
	m.x_axis.w = d.perspective.x;
	m.y_axis.w = d.perspective.y;
	m.z_axis.w = d.perspective.z;
	m.w_axis.w = d.perspective.w;
	for (axis, s) in
		[(m.x_axis, d.translate.x), (m.y_axis, d.translate.y), (m.z_axis, d.translate.z)]
	{
		m.w_axis += axis * s;
	}
	m *= DMat4::from_quat(d.quaternion);
	if d.skew.z.abs() > 0.0 {
		let mut tmp = DMat4::IDENTITY;
		tmp.z_axis.y = d.skew.z;
		m *= tmp;
	}
	if d.skew.y.abs() > 0.0 {
		let mut tmp = DMat4::IDENTITY;
		tmp.z_axis.x = d.skew.y;
		m *= tmp;
	}
	if d.skew.x.abs() > 0.0 {
		let mut tmp = DMat4::IDENTITY;
		tmp.y_axis.x = d.skew.x;
		m *= tmp;
	}
	m.x_axis *= d.scale.x;
	m.y_axis *= d.scale.y;
	m.z_axis *= d.scale.z;
	m.as_mat4()
}

/// Interpolates two matrices by decomposition; `None` if either is singular.
#[must_use]
pub fn interpolate_matrices(a: &Mat4, b: &Mat4, t: f32) -> Option<Mat4> {
	let da = decompose(a)?;
	let db = decompose(b)?;
	let t = f64::from(t);
	let lerp = |x: DVec3, y: DVec3| x + (y - x) * t;
	Some(recompose(&Decomposed {
		translate:   lerp(da.translate, db.translate),
		scale:       lerp(da.scale, db.scale),
		skew:        lerp(da.skew, db.skew),
		perspective: da.perspective + (db.perspective - da.perspective) * t,
		quaternion:  da.quaternion.slerp(db.quaternion, t),
	}))
}
