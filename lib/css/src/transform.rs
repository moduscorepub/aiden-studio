//! Compact storage for an ordered CSS transform list. A primitive keeps the
//! unit tags together so even three independent lengths fit beside the tag.

use std::{borrow::Cow, iter};

use servo_arc::ThinArc;
use smallvec::SmallVec;
use aiden_math::{Mat4, Vec2, Vec3};

use crate::{Length, Unit};

/// Unpacked input to the CSS parser, serializer and interpolation algorithm.
/// Only lists that cannot be packed store these, never nested transform lists.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
	/// Translation along the three axes.
	Translate(Length, Length, Length),
	/// Independent scale factors along the three axes.
	Scale(f32, f32, f32),
	/// Axis-angle rotation, preserving whole turns.
	Rotate {
		/// Rotation axis x component.
		x:     f32,
		/// Rotation axis y component.
		y:     f32,
		/// Rotation axis z component.
		z:     f32,
		/// Rotation in degrees.
		angle: f32,
	},
	/// Skew angles in degrees.
	Skew(Vec2),
	/// Perspective depth, or `none` for infinite depth.
	Perspective(Option<Length>),
	/// Authored transform matrix in column-major order.
	Matrix(Mat4),
	/// Endpoints share their original storage; only the suffix needs a reference
	/// box.
	Interpolated {
		/// Initial transform list.
		from:     Transform,
		/// Final transform list.
		to:       Transform,
		/// First operation requiring matrix interpolation.
		start:    usize,
		/// Eased progress between the two lists.
		progress: f32,
	},
}

/// The ordered functions of `transform` or an individual transform property.
///
/// Empty means `none`, distinct from a nonempty identity transform. Clones
/// share longer lists, matrices and expression trees.
#[derive(Clone, Debug, Default)]
pub struct Transform(Storage);

impl PartialEq for Transform {
	fn eq(&self, other: &Self) -> bool {
		match (&self.0, &other.0) {
			(Storage::Static(a), Storage::Static(b)) => a == b,
			(Storage::Static(_), _) | (_, Storage::Static(_)) => {
				self.len() == other.len() && self.iter().eq(other.iter())
			},
			(a, b) => a == b,
		}
	}
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Storage {
	#[default]
	None,
	One(Primitive),
	/// An ordered pair, not a matrix: interpolation must still see both
	/// functions.
	TranslateScale {
		offset: Vec2,
		scale:  f32,
	},
	Many(ThinArc<(), Primitive>),
	Complex(ThinArc<(), Op>),
	// Keep the slice descriptor in read-only storage, not in every inline slot.
	Static(&'static &'static [Op]),
}

/// All non-calc lengths are a magnitude and one byte of unit. Group the
/// three units before the floats to avoid padding each component separately.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
enum Primitive {
	Translate { units: [Unit; 3], xyz: Vec3 },
	Scale(Vec3),
	RotateX(f32),
	RotateY(f32),
	RotateZ(f32),
	Skew(Vec2),
	Perspective(Option<(Unit, f32)>),
}

// The inline style's transform slot also has to distinguish an absent
// declaration.
const _: () = {
	assert!(size_of::<Primitive>() == 16);
	assert!(size_of::<Option<Transform>>() == 16);
};

impl Primitive {
	fn pack(op: &Op) -> Option<Self> {
		Some(match op {
			Op::Translate(x, y, z) => {
				let (ux, x) = x.split()?;
				let (uy, y) = y.split()?;
				let (uz, z) = z.split()?;
				Self::Translate { units: [ux, uy, uz], xyz: Vec3::new(x, y, z) }
			},
			&Op::Scale(x, y, z) => Self::Scale(Vec3::new(x, y, z)),
			&Op::Rotate { x: 1.0, y: 0.0, z: 0.0, angle } => Self::RotateX(angle),
			&Op::Rotate { x: 0.0, y: 1.0, z: 0.0, angle } => Self::RotateY(angle),
			&Op::Rotate { x: 0.0, y: 0.0, z: 1.0, angle } => Self::RotateZ(angle),
			&Op::Skew(v) => Self::Skew(v),
			Op::Perspective(None) => Self::Perspective(None),
			Op::Perspective(Some(depth)) => Self::Perspective(Some(depth.split()?)),
			_ => return None,
		})
	}

	fn expand(self) -> Op {
		match self {
			Self::Translate { units: [x, y, z], xyz } => {
				Op::Translate(x.make(xyz.x), y.make(xyz.y), z.make(xyz.z))
			},
			Self::Scale(v) => Op::Scale(v.x, v.y, v.z),
			Self::RotateX(angle) => Op::Rotate { x: 1.0, y: 0.0, z: 0.0, angle },
			Self::RotateY(angle) => Op::Rotate { x: 0.0, y: 1.0, z: 0.0, angle },
			Self::RotateZ(angle) => Op::Rotate { x: 0.0, y: 0.0, z: 1.0, angle },
			Self::Skew(v) => Op::Skew(v),
			Self::Perspective(depth) => Op::Perspective(depth.map(|(u, d)| u.make(d))),
		}
	}
}

impl Transform {
	/// Borrow a compiled list of transform functions directly.
	#[must_use]
	pub const fn from_static(operations: &'static &'static [Op]) -> Self {
		if operations.is_empty() {
			Self(Storage::None)
		} else {
			Self(Storage::Static(operations))
		}
	}

	/// `translate(x, y)`. Bare numbers are CSS pixels.
	pub fn translate(x: impl Into<Length>, y: impl Into<Length>) -> Self {
		Self::translate3d(x, y, Length::ZERO)
	}

	/// `translateX(x)`.
	pub fn translate_x(x: impl Into<Length>) -> Self {
		Self::translate(x, Length::ZERO)
	}

	/// `translateY(y)`.
	pub fn translate_y(y: impl Into<Length>) -> Self {
		Self::translate(Length::ZERO, y)
	}

	/// `translate3d(x, y, z)`. The z component must be a length, not a
	/// percentage.
	pub fn translate3d(x: impl Into<Length>, y: impl Into<Length>, z: impl Into<Length>) -> Self {
		Op::Translate(x.into(), y.into(), z.into()).into()
	}

	/// Uniform two-dimensional `scale(s)`.
	#[must_use]
	pub const fn scale(s: f32) -> Self {
		Self::scale3d(s, s, 1.0)
	}

	/// `scale3d(x, y, z)`.
	#[must_use]
	pub const fn scale3d(x: f32, y: f32, z: f32) -> Self {
		Self(Storage::One(Primitive::Scale(Vec3::new(x, y, z))))
	}

	/// `rotate()` in degrees, preserving whole turns for interpolation.
	#[must_use]
	pub const fn rotate(degrees: f32) -> Self {
		Self(Storage::One(Primitive::RotateZ(degrees)))
	}

	/// `rotateX()` in degrees.
	#[must_use]
	pub const fn rotate_x(degrees: f32) -> Self {
		Self(Storage::One(Primitive::RotateX(degrees)))
	}

	/// `rotateY()` in degrees.
	#[must_use]
	pub const fn rotate_y(degrees: f32) -> Self {
		Self(Storage::One(Primitive::RotateY(degrees)))
	}

	/// `rotate3d()` about the given axis, in degrees.
	#[must_use]
	pub fn rotate3d(x: f32, y: f32, z: f32, degrees: f32) -> Self {
		Op::Rotate { x, y, z, angle: degrees }.into()
	}

	/// `skew()` in degrees.
	#[must_use]
	pub const fn skew(x: f32, y: f32) -> Self {
		Self(Storage::One(Primitive::Skew(Vec2::new(x, y))))
	}

	/// `perspective(depth)`, retaining the authored depth until projection.
	pub fn perspective(depth: impl Into<Length>) -> Self {
		Op::Perspective(Some(depth.into())).into()
	}

	/// `perspective(none)`: infinite depth, distinct from both zero and an empty
	/// list.
	#[must_use]
	pub const fn perspective_none() -> Self {
		Self(Storage::One(Primitive::Perspective(None)))
	}

	/// A single `matrix()` or `matrix3d()` operation.
	#[must_use]
	pub fn matrix(m: Mat4) -> Self {
		Op::Matrix(m).into()
	}

	/// Store a sequence of matrices directly in one flat list, without
	/// allocating per matrix.
	pub fn matrices(matrices: impl IntoIterator<Item = Mat4>) -> Self {
		matrices.into_iter().map(Op::Matrix).collect()
	}

	/// The units and components of a single translation without calculations.
	#[must_use]
	pub const fn as_translation(&self) -> Option<([Unit; 3], Vec3)> {
		match self.0 {
			Storage::One(Primitive::Translate { units, xyz }) => Some((units, xyz)),
			Storage::Static([Op::Translate(x, y, z)]) => {
				let (Some((ux, x)), Some((uy, y)), Some((uz, z))) = (x.split(), y.split(), z.split())
				else {
					return None;
				};
				Some(([ux, uy, uz], Vec3::new(x, y, z)))
			},
			_ => None,
		}
	}

	/// The factors of a single scale operation.
	#[must_use]
	pub const fn as_scale(&self) -> Option<Vec3> {
		match self.0 {
			Storage::One(Primitive::Scale(v)) => Some(v),
			Storage::Static([Op::Scale(x, y, z)]) => Some(Vec3::new(*x, *y, *z)),
			_ => None,
		}
	}

	/// The angle of a single rotation about the positive z axis, in degrees.
	#[must_use]
	pub const fn as_rotate_z(&self) -> Option<f32> {
		match self.0 {
			Storage::One(Primitive::RotateZ(angle)) => Some(angle),
			Storage::Static([Op::Rotate { x: 0.0, y: 0.0, z: 1.0, angle }]) => Some(*angle),
			_ => None,
		}
	}

	/// Number of functions, including identities.
	#[must_use]
	pub fn len(&self) -> usize {
		match &self.0 {
			Storage::None => 0,
			Storage::One(_) => 1,
			Storage::TranslateScale { .. } => 2,
			Storage::Many(ops) => ops.len(),
			Storage::Complex(ops) => ops.len(),
			Storage::Static(ops) => ops.len(),
		}
	}

	/// Whether the property is `none`.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		matches!(self.0, Storage::None)
	}

	/// The sole operation for individual properties and single-function fast
	/// paths.
	#[must_use]
	pub(crate) fn single(&self) -> Option<Cow<'_, Op>> {
		if self.len() == 1 { self.get(0) } else { None }
	}

	pub(crate) fn get(&self, index: usize) -> Option<Cow<'_, Op>> {
		Some(Cow::Owned(match &self.0 {
			Storage::One(op) if index == 0 => op.expand(),
			Storage::TranslateScale { offset, scale } => match index {
				0 => Op::Translate(Length::Px(offset.x), Length::Px(offset.y), Length::ZERO),
				1 => Op::Scale(*scale, *scale, 1.0),
				_ => return None,
			},
			Storage::Many(ops) => ops.slice().get(index)?.expand(),
			Storage::Complex(ops) => return ops.slice().get(index).map(Cow::Borrowed),
			Storage::Static(ops) => return ops.get(index).map(Cow::Borrowed),
			_ => return None,
		}))
	}

	/// Functions in CSS order. Complex functions are borrowed, not deep-cloned.
	pub fn iter(&self) -> impl ExactSizeIterator<Item = Cow<'_, Op>> + DoubleEndedIterator {
		(0..self.len()).map(|i| self.get(i).unwrap())
	}

	/// Whether a length needs font or viewport metrics rather than just the box.
	#[must_use]
	pub fn needs_length_context(&self) -> bool {
		self.any_length(0, &|l| l.any_unit(|u| !matches!(u, Unit::Px | Unit::Percent)))
	}

	pub(crate) fn any_length(&self, start: usize, test: &impl Fn(&Length) -> bool) -> bool {
		self.iter().skip(start).any(|op| match op.as_ref() {
			Op::Translate(x, y, z) => test(x) || test(y) || test(z),
			Op::Perspective(Some(l)) => test(l),
			Op::Interpolated { from, to, start, .. } => {
				from.any_length(*start, test) || to.any_length(*start, test)
			},
			_ => false,
		})
	}

	/// Resolve lengths in the UI or SVG cascade. Leave unchanged lists shared
	/// when no contextual lengths, calculations or pixel zoom are involved.
	pub fn absolutize(&mut self, zoom: f32, mut resolve: impl FnMut(&mut Length)) {
		self.resolve_from(0, zoom, &mut resolve);
	}

	fn resolve_from(&mut self, start: usize, zoom: f32, resolve: &mut impl FnMut(&mut Length)) {
		let needs = |l: &Length| match l {
			Length::Px(_) => zoom != 1.0,
			Length::Percent(_) => false,
			_ => true,
		};
		if !self.any_length(start, &needs) {
			return;
		}
		*self = self
			.iter()
			.enumerate()
			.map(|(i, op)| {
				let mut op = op.into_owned();
				if i >= start {
					match &mut op {
						Op::Translate(x, y, z) => {
							for l in [x, y, z] {
								if needs(l) {
									resolve(l);
								}
							}
						},
						Op::Perspective(Some(l)) if needs(l) => resolve(l),
						Op::Interpolated { from, to, start, .. } => {
							from.resolve_from(*start, zoom, resolve);
							to.resolve_from(*start, zoom, resolve);
						},
						_ => {},
					}
				}
				op
			})
			.collect();
	}
}

impl From<Op> for Transform {
	fn from(op: Op) -> Self {
		Self(match Primitive::pack(&op) {
			Some(p) => Storage::One(p),
			None => Storage::Complex(ThinArc::from_header_and_iter((), iter::once(op))),
		})
	}
}

impl<const N: usize> From<[Self; N]> for Transform {
	fn from(ops: [Self; N]) -> Self {
		ops.into_iter().collect()
	}
}

impl FromIterator<Self> for Transform {
	fn from_iter<I: IntoIterator<Item = Self>>(items: I) -> Self {
		let mut items = items.into_iter().filter(|t| !t.is_empty());
		let Some(first) = items.next() else {
			return Self::default();
		};
		let Some(second) = items.next() else {
			return first;
		};
		[first, second]
			.into_iter()
			.chain(items)
			.flat_map(|t| (0..t.len()).map(move |i| t.get(i).unwrap().into_owned()))
			.collect()
	}
}

impl FromIterator<Op> for Transform {
	fn from_iter<I: IntoIterator<Item = Op>>(ops: I) -> Self {
		let mut ops = ops.into_iter();
		let mut packed = SmallVec::<[Primitive; 8]>::new();
		while let Some(op) = ops.next() {
			let Some(p) = Primitive::pack(&op) else {
				// One flat allocation even for mixed lists containing several
				// matrices.
				let full = packed
					.into_iter()
					.map(Primitive::expand)
					.chain([op])
					.chain(ops);
				return Self(Storage::Complex(full_list(full)));
			};
			packed.push(p);
		}
		Self(match *packed {
			[] => Storage::None,
			[op] => Storage::One(op),
			[
				Primitive::Translate {
					units: [Unit::Px, Unit::Px, Unit::Px],
					xyz: Vec3 { x, y, z: 0.0 },
				},
				Primitive::Scale(Vec3 { x: sx, y: sy, z: 1.0 }),
			] if sx == sy => Storage::TranslateScale { offset: Vec2::new(x, y), scale: sx },
			_ => Storage::Many(ThinArc::from_header_and_iter((), packed.into_iter())),
		})
	}
}

fn full_list(ops: impl Iterator<Item = Op>) -> ThinArc<(), Op> {
	let (n, upper) = ops.size_hint();
	if upper == Some(n) {
		return ThinArc::from_header_and_iter_with_size((), ops, n);
	}
	// Parsing and matrix fallback don't know the final length up front.
	let ops: SmallVec<[_; 5]> = ops.collect();
	ThinArc::from_header_and_iter((), ops.into_iter())
}
