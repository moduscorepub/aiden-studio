//! `UsdGeomModelAPI` draw modes: a model whose `model:drawMode` is `origin`,
//! `bounds` or `cards` (applied by `model:applyDrawMode`, or by being a
//! component, as usdview does) draws a stand-in instead of its geometry —
//! its axes, its bounding box's edges, or quads around its bounds textured
//! with `model:cardTexture*` (`cross` through the center or `box` on the
//! bounds; `fromTexture` needs the images' projection and draws as `box`),
//! in `model:drawModeColor` where no texture applies.

use aiden_math::{DMat4, DVec3, Vec2, Vec3};

use super::{Ctx, DrawMode, Geo, Level, MatKey, Scene};
use crate::{
	Map, MapSource, Material, Primitive,
	usd::{
		compose::Index,
		layer::{Name, Value},
		shade::{candidates, srgb3},
	},
};

/// `UsdGeomModelAPI`'s `model:drawModeColor` fallback.
const DRAW_MODE_COLOR: [f64; 3] = [0.18; 3];

/// One card face: the axis it faces along, its sign and texture suffix.
const FACES: [(usize, f64, &str); 6] = [
	(0, 1.0, "XPos"),
	(0, -1.0, "XNeg"),
	(1, 1.0, "YPos"),
	(1, -1.0, "YNeg"),
	(2, 1.0, "ZPos"),
	(2, -1.0, "ZNeg"),
];

impl Scene<'_, '_, '_> {
	/// Draws the model `index` (of type `ty`) as its draw mode's stand-in.
	pub(super) fn standin(
		&mut self,
		ty: &str,
		index: &Index,
		path: &mut Vec<Name>,
		ctx: &Ctx,
		levels: &mut Vec<Level>,
	) {
		let color = self
			.doubles(index, "model:drawModeColor")
			.and_then(|c| c.first_chunk().copied())
			.unwrap_or(DRAW_MODE_COLOR);
		let plain = Some(self.standin_material(color, false));
		match ctx.draw_mode {
			DrawMode::Origin => {
				let o = DVec3::ZERO;
				let lines = [(o, DVec3::X), (o, DVec3::Y), (o, DVec3::Z)];
				self.lines(&lines, ctx.world, plain);
			},
			DrawMode::Bounds => {
				if let Some((min, max)) = self.model_bounds(ty, index, path, ctx, levels) {
					let corner = |k: usize| {
						DVec3::new(
							if k & 1 == 0 { min.x } else { max.x },
							if k & 2 == 0 { min.y } else { max.y },
							if k & 4 == 0 { min.z } else { max.z },
						)
					};
					let edges: Vec<(DVec3, DVec3)> = (0..8usize)
						.flat_map(|k| [1usize, 2, 4].map(|bit| (k, k | bit)))
						.filter(|&(a, b)| a != b)
						.map(|(a, b)| (corner(a), corner(b)))
						.collect();
					self.lines(&edges, ctx.world, plain);
				}
			},
			DrawMode::Cards => {
				if let Some(bounds) = self.model_bounds(ty, index, path, ctx, levels) {
					self.cards(index, bounds, ctx.world, color);
				}
			},
			DrawMode::Default => {},
		}
	}

	/// An unlit material of linear `color` (cards: one-sided).
	fn standin_material(&mut self, color: [f64; 3], one_sided: bool) -> usize {
		let bits = color.map(|c| (c as f32).to_bits());
		self.slot(MatKey::Standin(bits, one_sided), || {
			let mut m = Material::defined("drawMode".into());
			m.diffuse = Some(srgb3(color));
			m.unlit = true;
			m.one_sided = one_sided;
			m
		})
	}

	/// Line segments in model space under `world`.
	fn lines(&mut self, segments: &[(DVec3, DVec3)], world: DMat4, material: Option<usize>) {
		if !self.room(segments.len() * 2) {
			return;
		}
		for &(a, b) in segments {
			let a = self.geo.place(world.transform_point3(a));
			let b = self.geo.place(world.transform_point3(b));
			let a = self.geo.vertex(a, Vec3::ZERO, None, None, None);
			let b = self.geo.vertex(b, Vec3::ZERO, None, None, None);
			self
				.geo
				.target(Primitive::Lines, material, false)
				.extend([a, b]);
		}
		self.geo.stats.lines += segments.len();
	}

	/// The model's bounds in its own space: `extentsHint` (its default
	/// purpose box), else the box of the geometry it would draw.
	fn model_bounds(
		&mut self,
		ty: &str,
		index: &Index,
		path: &mut Vec<Name>,
		ctx: &Ctx,
		levels: &mut Vec<Level>,
	) -> Option<(DVec3, DVec3)> {
		if let Some(hint) = self.doubles(index, "extentsHint").filter(|h| h.len() >= 6) {
			let min = DVec3::new(hint[0], hint[1], hint[2]);
			let max = DVec3::new(hint[3], hint[4], hint[5]);
			if min.cmple(max).all() {
				return Some((min, max));
			}
		}
		let saved_geo = std::mem::replace(&mut self.geo, Geo::new(Some(DVec3::ZERO)));
		let (materials, skipped) = (self.materials.len(), self.skipped);
		let local = Ctx { world: DMat4::IDENTITY, draw_mode: DrawMode::Default, ..ctx.clone() };
		if self.stage.is_complete(index) {
			self.draw(ty, index, path, &local, levels);
		}
		self.walk(index, path, &local, levels);
		let geo = std::mem::replace(&mut self.geo, saved_geo);
		// Only the box was wanted: forget the materials and counts drawn.
		self.materials.truncate(materials);
		self.keys.retain(|_, &mut at| at < materials);
		self.skipped = skipped;
		let mut points = geo.positions.iter().map(|p| p.as_dvec3());
		let first = points.next()?;
		Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
	}

	/// The cards around `bounds`: each face with its texture (a missing
	/// negative one mirrors the positive one), axes without either left out
	/// unless no face has a texture, then all drawn in `color`.
	fn cards(&mut self, index: &Index, (min, max): (DVec3, DVec3), world: DMat4, color: [f64; 3]) {
		let geometry = self
			.token(index, "model:cardGeometry")
			.unwrap_or_else(|| "cross".into());
		let cross = geometry == "cross";
		let root = self.stage.layers[0].id.clone();
		let mut textures: [Option<Vec<String>>; 6] = Default::default();
		for (k, &(_, _, suffix)) in FACES.iter().enumerate() {
			let Some(attr) = self
				.stage
				.attr(index, &format!("model:cardTexture{suffix}"))
			else {
				continue;
			};
			let Value::Asset(path) = &*attr.value else {
				continue;
			};
			let layer = &self.stage.layers[attr.layer as usize].id;
			textures[k] = Some(candidates(layer, &root, path)).filter(|c| !c.is_empty());
		}
		let any = textures.iter().any(Option::is_some);
		let center = (min + max) * 0.5;
		for (k, &(axis, sign, _)) in FACES.iter().enumerate() {
			let (own, mirrored) = match (&textures[k], &textures[k ^ 1]) {
				(Some(own), _) => (Some(own.clone()), false),
				(None, Some(other)) if sign < 0.0 => (Some(other.clone()), true),
				_ => (None, false),
			};
			if any && own.is_none() {
				continue;
			}
			let material = match own {
				Some(files) => {
					let key = MatKey::Card(files.clone(), mirrored);
					Some(self.slot(key, || {
						let mut m = Material::defined("drawMode card".into());
						m.diffuse = Some([1.0; 3]);
						m.unlit = true;
						m.one_sided = true;
						let mut map = Map::new(MapSource::Files(files));
						if mirrored {
							map.scale = Vec2::new(-1.0, 1.0);
							map.offset = Vec2::new(1.0, 0.0);
						}
						m.diffuse_map = Some(map);
						m
					}))
				},
				None => Some(self.standin_material(color, true)),
			};
			// The plane: through the center (cross) or on the box's side.
			let along = if cross {
				center[axis]
			} else if sign > 0.0 {
				max[axis]
			} else {
				min[axis]
			};
			self.card(axis, sign, along, min, max, world, material);
		}
	}

	/// One card facing `sign` along `axis` at `along`, spanning the bounds
	/// on the other axes; texture right and up as a camera looking back
	/// along the axis sees them.
	#[expect(clippy::too_many_arguments, reason = "a card's whole placement")]
	fn card(
		&mut self,
		axis: usize,
		sign: f64,
		along: f64,
		min: DVec3,
		max: DVec3,
		world: DMat4,
		material: Option<usize>,
	) {
		if !self.room(4) {
			return;
		}
		let normal = {
			let mut n = DVec3::ZERO;
			n[axis] = sign;
			n
		};
		// Image up: +Y, or ∓Z looking along Y; right = forward × up with
		// forward = −normal.
		let up = if axis == 1 {
			DVec3::new(0.0, 0.0, -sign)
		} else {
			DVec3::Y
		};
		let right = (-normal).cross(up);
		let span = |dir: DVec3| -> (f64, f64) {
			let lo = min.dot(dir.abs());
			let hi = max.dot(dir.abs());
			if dir.max_element() > 0.0 {
				(lo, hi)
			} else {
				(-hi, -lo)
			}
		};
		let (r0, r1) = span(right);
		let (u0, u1) = span(up);
		let place = |r: f64, u: f64| {
			let mut p = right * r + up * u;
			p[axis] = along;
			p
		};
		let linear = aiden_math::DMat3::from_mat4(world);
		let n = if linear.determinant() == 0.0 {
			DVec3::ZERO
		} else {
			(linear.inverse().transpose() * normal).normalize_or_zero()
		};
		let n = n.as_vec3();
		let first = self.geo.positions.len() as u32;
		for (r, u, uv) in [
			(r0, u0, Vec2::new(0.0, 0.0)),
			(r1, u0, Vec2::new(1.0, 0.0)),
			(r1, u1, Vec2::new(1.0, 1.0)),
			(r0, u1, Vec2::new(0.0, 1.0)),
		] {
			let p = self.geo.place(world.transform_point3(place(r, u)));
			self.geo.vertex(p, n, None, Some(uv), None);
		}
		let flip = linear.determinant() < 0.0;
		let quad = if flip {
			[first, first + 2, first + 1, first, first + 3, first + 2]
		} else {
			[first, first + 1, first + 2, first, first + 2, first + 3]
		};
		self
			.geo
			.target(Primitive::Triangles, material, true)
			.extend(quad);
		self.geo.stats.faces += 1;
		self.geo.stats.triangles += 2;
	}
}
