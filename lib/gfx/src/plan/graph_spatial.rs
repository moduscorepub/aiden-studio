use aiden_color::Rgba;
use aiden_math::{Affine2, DAffine2, DMat2, DRect, DVec2, Mat2, Rect, Vec2, Vec3};

use crate::{FilterEdge, FilterLight, FilterOp, gpu_types::FParams};

const fn basis(x: Vec2, y: Vec2) -> [f32; 4] {
	[x.x, x.y, y.x, y.y]
}

pub(super) const MORPHOLOGY: u32 = 8;

pub(super) fn morphology_axes(mapping: Affine2, radius: Vec2) -> (DMat2, DVec2) {
	let x = mapping.matrix2.x_axis.as_dvec2();
	let y = mapping.matrix2.y_axis.as_dvec2();
	let (sx, sy) = (x.length(), y.length());
	(DMat2::from_cols(x / sx, y / sy), radius.as_dvec2() * DVec2::new(sx, sy))
}

pub(super) fn morphology_sweep(r: Rect, d: Vec2) -> Rect {
	Rect::new(r.x - d.x, r.y - d.y, r.w + 2.0 * d.x, r.h + 2.0 * d.y)
}

pub(super) struct MorphologyGrid {
	pub to_device:   Affine2,
	pub from_device: Affine2,
	pub input:       Rect,
	pub output:      Rect,
	pub extent:      [u32; 2],
	pub radius:      Vec2,
}

impl MorphologyGrid {
	pub fn new(
		mut axes: DMat2,
		origin: Vec2,
		input: Rect,
		output: Rect,
		radius: DVec2,
		limit: u32,
	) -> Self {
		let input = input.outset(0.5).as_drect();
		let output = output.as_drect();
		let inv = DAffine2 { matrix2: axes.inverse(), translation: DVec2::ZERO };
		let bounds = input.union(&output).transform(&inv);
		// As with a layer raster, the maximum texture dimension bounds its
		// sample density. Choose the pitch before either min/max, never
		// resample an intermediate, and preserve the ratio of both axes.
		let pitch = (bounds.w.max(bounds.h) / f64::from(limit - 4)).max(1.0);
		axes.x_axis *= pitch;
		axes.y_axis *= pitch;
		let inverse = axes.inverse();
		// Retain the primitive origin's phase without subtracting large
		// absolute lattice coordinates when building the scratch window.
		let anchor = inverse * -origin.as_dvec2();
		let mut lattice =
			DAffine2 { matrix2: axes, translation: -(axes * (anchor - anchor.floor())) };
		let inv = lattice.inverse();
		let output = output.transform(&inv).outset(0.5);
		let radius = (radius / pitch).round();
		let fetch = DRect::new(
			output.x - radius.x,
			output.y - radius.y,
			output.w + 2.0 * radius.x,
			output.h + 2.0 * radius.y,
		);
		let input = input.transform(&inv).intersect(&fetch);
		let bounds = if input.is_empty() {
			output
		} else {
			output.union(&input)
		};
		let origin = bounds.origin().floor();
		lattice.translation = lattice.transform_point2(origin);
		let cover = |r: DRect| {
			if r.is_empty() {
				return Rect::ZERO;
			}
			let lo = r.origin().floor() - origin;
			let hi = DVec2::new(r.right(), r.bottom()).ceil() - origin;
			Rect::from_corners(lo.as_vec2(), hi.as_vec2())
		};
		let input = cover(input);
		let output = cover(output);
		Self {
			to_device: lattice.as_affine2(),
			from_device: lattice.inverse().as_affine2(),
			input,
			output,
			extent: [
				input.right().max(output.right()) as u32,
				input.bottom().max(output.bottom()) as u32,
			],
			radius: radius.min(DVec2::splat(f64::from(f32::MAX))).as_vec2(),
		}
	}
}

/// Encode the spatial operations implemented by `filter_graph_spatial.wgsl`.
pub(super) fn spatial_params(
	op: &FilterOp,
	mapping: Affine2,
	filter_region: Rect,
	params: &mut FParams,
	data: &mut Vec<[f32; 4]>,
) -> bool {
	match op {
		FilterOp::ConvolveMatrix { kernel, .. } => {
			params.mode = 9;
			let [cols, rows] = kernel.order;
			let [tx, ty] = kernel.target;
			let x = mapping.matrix2.x_axis;
			let y = mapping.matrix2.y_axis;
			params.v[3] = match kernel.unit {
				Some(unit) => basis(x * unit.x, y * unit.y),
				None => basis(x.normalize_or_zero(), y.normalize_or_zero()),
			};
			let edge = match kernel.edge {
				FilterEdge::None => 0.0,
				FilterEdge::Duplicate => 1.0,
				FilterEdge::Wrap => 2.0,
				FilterEdge::Mirror => 3.0,
			};
			params.v[4] = [cols as f32, rows as f32, tx as f32, ty as f32];
			params.v[5] = [kernel.divisor, kernel.bias, edge, u8::from(kernel.preserve_alpha) as f32];
			params.row = data.len() as u32;
			data.extend(kernel.values.chunks(4).map(|values| {
				let mut row = [0.0; 4];
				row[..values.len()].copy_from_slice(values);
				row
			}));
		},
		FilterOp::DiffuseLighting { surface_scale, constant, color, unit, light, .. } => {
			params.mode = 10;
			lighting_params(
				mapping,
				filter_region,
				params,
				[*surface_scale, *constant, 0.0],
				*color,
				*unit,
				*light,
			);
		},
		FilterOp::SpecularLighting {
			surface_scale, constant, exponent, color, unit, light, ..
		} => {
			params.mode = 11;
			lighting_params(
				mapping,
				filter_region,
				params,
				[*surface_scale, *constant, *exponent],
				*color,
				*unit,
				*light,
			);
		},
		_ => return false,
	}
	true
}

fn lighting_params(
	mapping: Affine2,
	region: Rect,
	params: &mut FParams,
	[surface, constant, exponent]: [f32; 3],
	color: Rgba,
	unit: Option<Vec2>,
	light: FilterLight,
) {
	let x = mapping.matrix2.x_axis;
	let y = mapping.matrix2.y_axis;
	let (sx, sy) = (x.length(), y.length());
	let sz = sx.hypot(sy) / std::f32::consts::SQRT_2;
	let axis = Mat2::from_cols(x / sx, y / sy);
	let step = unit.map_or(Vec2::ONE, |u| Vec2::new(sx * u.x, sy * u.y));
	params.v[3] = basis(axis.x_axis * step.x, axis.y_axis * step.y);
	let [r, g, b, _] = color.0;
	params.v[4] = [surface, constant, exponent, 0.0];
	params.v[5] = [r, g, b, 0.0];
	params.v[8] = [region.x, region.y, region.right(), region.bottom()];
	// Positional lights use scaled local coordinates, like the Sobel normal.
	params.v[9] = axis.inverse().to_cols_array();
	params.v[10] = [mapping.translation.x, mapping.translation.y, step.x, step.y];
	match light {
		FilterLight::Distant { azimuth, elevation } => {
			let (sa, ca) = azimuth.sin_cos();
			let (se, ce) = elevation.sin_cos();
			params.v[6] = [ca * ce, sa * ce, se, 0.0];
		},
		FilterLight::Point { position: [x, y, z] } => {
			params.v[4][3] = 1.0;
			params.v[6] = [x * sx, y * sy, z * sz, 0.0];
		},
		FilterLight::Spot { position: [x, y, z], points_at: [px, py, pz], exponent, cone_angle } => {
			let direction = Vec3::new((px - x) * sx, (py - y) * sy, (pz - z) * sz).normalize_or_zero();
			params.v[4][3] = 2.0;
			params.v[5][3] = exponent;
			params.v[6] = [x * sx, y * sy, z * sz, cone_angle.map_or(0.0, f32::cos)];
			params.v[7] = [direction.x, direction.y, direction.z, 0.0];
		},
	}
}
