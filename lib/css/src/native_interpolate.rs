//! Component interpolation for vendor longhand payloads, pairs and image
//! layers; topology changes are discrete.

use crate::{
	ColorStop, CssList, Image, Value,
	interpolate::{lerp_color, lerp_length, lerp_position},
	values::lerp,
};

fn lengths<const N: usize>(
	a: &[crate::Length; N],
	b: &[crate::Length; N],
	t: f32,
) -> [crate::Length; N] {
	std::array::from_fn(|i| lerp_length(&a[i], &b[i], t))
}
fn numbers<const N: usize>(a: &[f32; N], b: &[f32; N], t: f32) -> [f32; N] {
	std::array::from_fn(|i| lerp(a[i], b[i], t))
}
/// Interpolates native longhand payloads.
pub fn value(a: &Value, b: &Value, t: f32) -> Option<Value> {
	use Value as V;
	Some(match (a, b) {
		(V::CaretAnimation(Some(a)), V::CaretAnimation(Some(b))) => {
			V::CaretAnimation(Some(numbers(a, b, t)))
		},
		(V::Time(a), V::Time(b)) => V::Time(lerp(*a, *b, t)),
		(V::LengthPair(a), V::LengthPair(b)) => V::LengthPair(lengths(a, b, t)),
		(V::NumberPair(a), V::NumberPair(b)) => V::NumberPair(a + (b - a) * t),
		(V::Images(a), V::Images(b)) if a.len() == b.len() => V::Images(
			a.iter()
				.zip(b.iter())
				.map(|(a, b)| image(a, b, t))
				.collect::<Option<_>>()?,
		),
		_ => return (a == b).then(|| a.clone()),
	})
}
fn stops(a: &[ColorStop], b: &[ColorStop], t: f32) -> Option<CssList<ColorStop>> {
	if a.len() != b.len() {
		return None;
	}
	a.iter()
		.zip(b)
		.map(|(a, b)| {
			Some(ColorStop {
				color:    lerp_color(a.color, b.color, t),
				position: match (&a.position, &b.position) {
					(Some(a), Some(b)) => Some(lerp_length(a, b, t)),
					(None, None) => None,
					_ => return None,
				},
			})
		})
		.collect()
}
/// Interpolates compatible image topology, including variable-blur gradient
/// masks.
pub fn image(a: &Image, b: &Image, t: f32) -> Option<Image> {
	Some(match (a, b) {
		(Image::Registered { id: x, args: a }, Image::Registered { id: y, args: b }) if x == y => {
			Image::Registered { id: *x, args: crate::interpolate::lerp_args(a, b, t)? }
		},
		(Image::Paint { source: x, args: a }, Image::Paint { source: y, args: b }) if x == y => {
			Image::Paint { source: *x, args: crate::interpolate::lerp_args(a, b, t)? }
		},
		(Image::Linear(a), Image::Linear(b))
			if a.repeating == b.repeating && a.interpolation == b.interpolation =>
		{
			Image::Linear(crate::LinearGradient {
				interpolation: a.interpolation,
				direction:     match (a.direction, b.direction) {
					(crate::LinearDirection::Angle(a), crate::LinearDirection::Angle(b)) => {
						crate::LinearDirection::Angle(lerp(a, b, t))
					},
					(a, b) if a == b => a,
					_ => return None,
				},
				stops:         stops(&a.stops, &b.stops, t)?,
				repeating:     a.repeating,
			})
		},
		(Image::Radial(a), Image::Radial(b))
			if a.repeating == b.repeating
				&& a.shape == b.shape
				&& a.interpolation == b.interpolation =>
		{
			Image::Radial(crate::RadialGradient {
				interpolation: a.interpolation,
				shape:         a.shape,
				repeating:     a.repeating,
				stops:         stops(&a.stops, &b.stops, t)?,
				position:      lerp_position(&a.position, &b.position, t),
				size:          match (&a.size, &b.size) {
					(crate::RadialSize::Circle(a), crate::RadialSize::Circle(b)) => {
						crate::RadialSize::Circle(lerp_length(a, b, t))
					},
					(crate::RadialSize::Ellipse(ax, ay), crate::RadialSize::Ellipse(bx, by)) => {
						crate::RadialSize::Ellipse(lerp_length(ax, bx, t), lerp_length(ay, by, t))
					},
					(a, b) if a == b => a.clone(),
					_ => return None,
				},
			})
		},
		(Image::Conic(a), Image::Conic(b))
			if a.repeating == b.repeating && a.interpolation == b.interpolation =>
		{
			Image::Conic(crate::ConicGradient {
				interpolation: a.interpolation,
				from:          lerp(a.from, b.from, t),
				position:      lerp_position(&a.position, &b.position, t),
				stops:         stops(&a.stops, &b.stops, t)?,
				repeating:     a.repeating,
			})
		},
		_ => return (a == b).then(|| a.clone()),
	})
}
