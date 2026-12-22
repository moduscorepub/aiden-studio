//! `color-matrix(<20 numbers>)` (`filter`, `backdrop-filter`): four rows of
//! a straight-RGBA affine matrix (each row four weights and a bias).
//!
//! This is gfx's [`gfx::Filter::ColorMatrix`], which the standard color filters
//! fold into too. Matrices interpolate entry by entry.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_ui::{
	ComputedStyle, FilterCx, FilterFnDesc, FilterFnId,
	css::{Native, NativeValue, PResult, Parser, Value, grammar},
	gfx,
};

/// `color-matrix()`'s arguments: four rows of four weights and a bias.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorMatrix(pub [[f32; 5]; 4]);

/// The identity matrix.
const IDENTITY: [[f32; 5]; 4] =
	[[1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0, 0.0], [
		0.0, 0.0, 0.0, 1.0, 0.0,
	]];

/// The 20 entries, row by row, space-separated.
impl Display for ColorMatrix {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		for (i, entry) in self.0.iter().flatten().enumerate() {
			if i > 0 {
				f.write_str(" ")?;
			}
			write!(f, "{entry}")?;
		}
		Ok(())
	}
}

impl Native for ColorMatrix {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self(std::array::from_fn(|i| crate::numbers(&self.0[i], &other.0[i], t))))
	}
}

/// `color-matrix()`.
static ID: LazyLock<FilterFnId> = LazyLock::new(|| {
	aiden_ui::register_filter_fn(FilterFnDesc {
		name: "color-matrix",
		parse,
		identity: Some(identity),
		to_gfx,
		active: Some(active),
		spatial: false,
		reach: None,
		escapes: false,
	})
});

/// Registers `color-matrix()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the 20 entries.
fn parse(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	let mut rows = [[0.0; 5]; 4];
	for row in &mut rows {
		for entry in row {
			*entry = grammar::number(i)?;
		}
	}
	Ok(vec![Value::Native(NativeValue::new(ColorMatrix(rows)))])
}

/// The identity matrix, which `none` and shorter lists ramp from.
#[expect(clippy::unnecessary_wraps, reason = "the `FilterIdentity` hook's signature")]
fn identity(_: &[Value]) -> Option<Vec<Value>> {
	Some(vec![Value::Native(NativeValue::new(ColorMatrix(IDENTITY)))])
}

/// The matrix `args` hold, unless it is the identity.
fn matrix(args: &[Value]) -> Option<&[[f32; 5]; 4]> {
	let ColorMatrix(rows) = args.first()?.native()?;
	(*rows != IDENTITY).then_some(rows)
}

/// Whether the matrix changes colors.
fn active(_: &ComputedStyle, args: &[Value]) -> bool {
	matrix(args).is_some()
}

/// The matrix as gfx's color matrix filter.
fn to_gfx(_: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	out.extend(matrix(args).map(|rows| gfx::Filter::ColorMatrix(*rows)));
}
