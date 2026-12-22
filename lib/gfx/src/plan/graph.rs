//! Lower ordered filter graphs to passes. A per-pass subregion bounds reads
//! and writes in the pass's texel plane.

use super::{
	graph_spatial::{MORPHOLOGY, MorphologyGrid, morphology_axes, morphology_sweep},
	*,
};
use crate::{
	FilterColorSpace, FilterComposite, FilterGraph, FilterInput, FilterMorphology, FilterNode,
	FilterOp, FilterTransfer, filter_graph::map_rect, limits::MAX_OCTAVES,
};

// Mode numbers and uniform slots are shared with filter_graph.wgsl.
const COPY: u32 = 0;
const MATRIX: u32 = 1;
const TRANSFER: u32 = 2;
const FLOOD: u32 = 3;
const BLEND: u32 = 4;
const COMPOSITE: u32 = 5;
const IMAGE: u32 = 6;
const DISPLACEMENT: u32 = 7;
const OFFSET: u32 = 12;
const BLUR: u32 = 13;
const TILE: u32 = 14;
const TURBULENCE: u32 = 15;
const DROP_SHADOW: u32 = 16;
const DOWNSAMPLE: u32 = 17;
const UPSAMPLE: u32 = 18;
const CLIP_OUTPUT: u32 = 1 << 7;
const MERGE_SHADOW: u32 = 1 << 8;

#[derive(Copy, Clone)]
struct Pixels {
	tex:    Tex,
	region: Rect,
	alpha:  bool,
}

impl Pixels {
	const EMPTY: Self =
		Self { tex: Tex::Dummy, region: Rect::new(0.0, 0.0, 0.0, 0.0), alpha: false };

	const fn image(tex: Tex, region: Rect) -> Self {
		Self { tex, region, alpha: false }
	}
}

/// The merge that consumes the last full-resolution alpha pass.
#[derive(Copy, Clone)]
struct ShadowMerge {
	foreground: Pixels,
	region:     Rect,
	flags:      u32,
	integral:   bool,
}

struct GraphPasses<'a> {
	device:     &'a gpu::Device,
	sh:         &'a Shared,
	frags:      &'a FragViews,
	me:         Option<FragmentId>,
	ops:        &'a mut Vec<Op>,
	extent:     [u32; 2],
	/// Target texel coordinates to layer-local coordinates, and the graph clip.
	local_clip: Option<(Affine2, Rect)>,
	/// Available for reuse *within this pass stream*, even when the stream
	/// itself will be buffered and cannot return textures to the outer pool.
	free:       Vec<(Tex, [u32; 2])>,
}

impl GraphPasses<'_> {
	fn clip_output(&self, params: &mut FParams, subregion: Rect) {
		if let Some((to_local, filter)) = self.local_clip {
			let rect = subregion.intersect(&filter);
			params.flags |= CLIP_OUTPUT;
			params.v[12] = to_local.matrix2.to_cols_array();
			params.v[13] = [to_local.translation.x, to_local.translation.y, 0.0, 0.0];
			params.v[14] = [rect.x, rect.y, rect.right(), rect.bottom()];
		}
	}

	fn emit(
		&mut self,
		canvas: &mut Canvas,
		params: FParams,
		src: Pixels,
		aux: Pixels,
		region: Rect,
	) -> Pixels {
		self.emit_at(canvas, params, src, aux, region, self.extent)
	}

	fn emit_at(
		&mut self,
		canvas: &mut Canvas,
		mut params: FParams,
		src: Pixels,
		aux: Pixels,
		region: Rect,
		extent: [u32; 2],
	) -> Pixels {
		let target = if let Some(i) = self.free.iter().rposition(|&(_, size)| size == extent) {
			self.free.swap_remove(i).0
		} else {
			Tex::Pool(canvas.acquire(self.sh, self.device, extent[0], extent[1]))
		};
		let rect = |r: Rect| [r.x, r.y, r.right(), r.bottom()];
		params.flags |= u32::from(src.alpha) << 1 | u32::from(aux.alpha) << 2;
		params.v[0] = rect(region);
		params.v[1] = rect(src.region);
		params.v[2] = rect(aux.region);
		let [x, y, w, h] = rect(region);
		let (x, y) = (x.floor() as u32, y.floor() as u32);
		let scissor =
			[x, y, (w.ceil() as u32).saturating_sub(x), (h.ceil() as u32).saturating_sub(y)];
		let scissor = if region.is_empty() { [0; 4] } else { scissor };
		let params = canvas.push_fparams(params);
		self
			.ops
			.push(Op::Graph { target, extent, scissor, params, src: src.tex, aux: aux.tex });
		Pixels::image(target, region)
	}

	fn recycle(&mut self, pixels: Pixels) {
		self.recycle_at(pixels, self.extent);
	}

	fn recycle_at(&mut self, pixels: Pixels, extent: [u32; 2]) {
		if matches!(pixels.tex, Tex::Pool(_)) {
			self.free.push((pixels.tex, extent));
		}
	}

	fn morphology(
		&mut self,
		canvas: &mut Canvas,
		params: FParams,
		src: Pixels,
		region: Rect,
		mapping: Affine2,
		radius: Vec2,
		erode: bool,
	) -> Pixels {
		if src.region.is_empty() {
			return Pixels::EMPTY;
		}
		let (axes, radius) = morphology_axes(mapping, radius);
		let mut device_radius = radius
			.round()
			.min(aiden_math::DVec2::splat(f64::from(f32::MAX)))
			.as_vec2();
		if device_radius == Vec2::ZERO {
			return self.emit(canvas, params, src, Pixels::EMPTY, region);
		}
		let linear = params.flags & 1 != 0;
		if (axes.x_axis.y == 0.0 && axes.y_axis.x == 0.0)
			|| (axes.x_axis.x == 0.0 && axes.y_axis.y == 0.0)
		{
			// Reflections do not change a centered window. A quarter turn
			// exchanges the two radii without needing an intermediate warp.
			if axes.x_axis.x == 0.0 {
				device_radius = Vec2::new(device_radius.y, device_radius.x);
			}
			return self.morphology_reduce(
				canvas,
				params,
				src,
				region,
				self.extent,
				device_radius,
				erode,
				linear,
			);
		}

		// For a non-cardinal basis, perform both reductions on a primitive-
		// oriented lattice. Bilinear interpolation between the reductions
		// would not commute with the first min/max.
		let grid = MorphologyGrid::new(
			axes,
			mapping.translation,
			src.region,
			region,
			radius,
			self.sh.max_dim,
		);
		let mut import = FParams::new(MORPHOLOGY);
		import.n = 1;
		import.v[3] = grid.to_device.matrix2.to_cols_array();
		import.v[4][2] = if linear { 1.0 } else { 0.0 };
		import.v[5] = [grid.to_device.translation.x, grid.to_device.translation.y, 0.0, 0.0];
		let input = self.emit_at(canvas, import, src, Pixels::EMPTY, grid.input, grid.extent);
		let mut reduce = FParams::new(MORPHOLOGY);
		reduce.flags = u32::from(linear);
		let filtered = self.morphology_reduce(
			canvas,
			reduce,
			input,
			grid.output,
			grid.extent,
			grid.radius,
			erode,
			false,
		);
		self.recycle_at(input, grid.extent);
		if filtered.tex == Tex::Dummy {
			return filtered;
		}
		let mut export = params;
		export.mode = MORPHOLOGY;
		export.n = 1;
		export.flags &= !1;
		export.v[3] = grid.from_device.matrix2.to_cols_array();
		export.v[5] = [grid.from_device.translation.x, grid.from_device.translation.y, 0.0, 0.0];
		let out = self.emit(canvas, export, filtered, Pixels::EMPTY, region);
		self.recycle_at(filtered, grid.extent);
		out
	}

	fn morphology_reduce(
		&mut self,
		canvas: &mut Canvas,
		params: FParams,
		src: Pixels,
		region: Rect,
		extent: [u32; 2],
		radius: Vec2,
		erode: bool,
		mut decode: bool,
	) -> Pixels {
		let [w, h] = extent.map(|v| v as f32);
		if erode && (radius.x * 2.0 >= src.region.w || radius.y * 2.0 >= src.region.h) {
			return Pixels::EMPTY;
		}
		let plane = Rect::new(0.0, 0.0, w, h);
		let rx = (radius.x as u32).min(extent[0].saturating_sub(1));
		let ry = (radius.y as u32).min(extent[1].saturating_sub(1));
		let horizontal = morphology_sweep(region, Vec2::new(0.0, ry as f32)).intersect(&plane);
		let mut cur = src;
		let mut temporary = false;
		for (axis, radius, output) in [(Vec2::X, rx, horizontal), (Vec2::Y, ry, region)] {
			if radius == 0 && (axis == Vec2::X || rx != 0) {
				continue;
			}
			let mut reached = 0;
			loop {
				// The three radius-r windows centered at 0 and ±step cover
				// the entire radius-(r + step) window when step <= 2r + 1.
				let step = (radius - reached).min(2 * reached + 1);
				reached += step;
				let last = reached == radius && (axis == Vec2::Y || ry == 0);
				let mut p = if last {
					params
				} else {
					FParams::new(MORPHOLOGY)
				};
				p.mode = MORPHOLOGY;
				p.v[3] = [axis.x * step as f32, axis.y * step as f32, 0.0, 0.0];
				p.v[4] = [if erode { 1.0 } else { 0.0 }, 0.0, if decode { 1.0 } else { 0.0 }, 0.0];
				p.v[5] = [w, h, 0.0, 0.0];
				let demand =
					morphology_sweep(output, axis * (radius - reached) as f32).intersect(&plane);
				let next = self.emit_at(canvas, p, cur, Pixels::EMPTY, demand, extent);
				if temporary {
					self.recycle_at(cur, extent);
				}
				cur = next;
				temporary = true;
				decode = false;
				if reached == radius {
					break;
				}
			}
		}
		cur
	}

	/// Gaussian blur along the primitive axes of `mapping` (`sigma` in
	/// primitive units). Where a pass would take more than [`MAX_TAPS`] taps
	/// per side, it runs on `src` box-filtered down by powers of two and is
	/// sampled back up bilinearly.
	fn blur(
		&mut self,
		canvas: &mut Canvas,
		mut params: FParams,
		src: Pixels,
		mapping: Affine2,
		sigma: Vec2,
		region: Rect,
		work: Rect,
		shadow: Option<ShadowMerge>,
	) -> Pixels {
		let steps = [mapping.matrix2.x_axis * sigma.x, mapping.matrix2.y_axis * sigma.y];
		let active = steps.map(|step| step.length() >= 0.2);
		let empty = region.is_empty() || src.tex == Tex::Dummy;
		if empty || active == [false; 2] {
			if let Some(merge) = shadow {
				// No intermediate copy: the merge reads only the source alpha.
				let alpha = if empty { Pixels::EMPTY } else { src };
				return self.emit(canvas, params, merge.foreground, alpha, merge.region);
			}
			if empty {
				return Pixels::EMPTY;
			}
			return self.emit(canvas, params, src, Pixels::EMPTY, region);
		}
		if shadow.is_some() {
			// Only the merge clips the output and processes foreground RGB.
			params.flags = 0;
		} else if src.alpha {
			// Alpha-only intermediates stay black in either working space.
			params.flags &= !1;
		}
		let factor = blur_factor(steps, active, self.extent);
		if factor == Vec2::ONE {
			return self.blur_passes(
				canvas,
				params,
				src,
				steps,
				active,
				region,
				work,
				self.extent,
				shadow,
			);
		}
		let extent = coarse_extent(self.extent, factor);
		let plane = Rect::new(0.0, 0.0, extent[0] as f32, extent[1] as f32);
		let steps = steps.map(|step| step / factor);
		// Upsampling interpolates between the coarse texels either side.
		let out = coarsen(region, factor).outset(1.0).intersect(&plane);
		let reach = steps
			.into_iter()
			.zip(active)
			.filter(|&(_, on)| on)
			.fold(Vec2::ZERO, |sum, (step, _)| sum + step.abs() * 3.0 + Vec2::splat(2.0));
		let need =
			Rect::new(out.x - reach.x, out.y - reach.y, out.w + 2.0 * reach.x, out.h + 2.0 * reach.y);
		let flags = params.flags & !CLIP_OUTPUT;
		let input = self.downsample(canvas, flags, src, factor, need);
		let bound = coarsen(work, factor).outset(1.0).intersect(&plane);
		let coarse = FParams { flags, ..params };
		let blurred =
			self.blur_passes(canvas, coarse, input, steps, active, out, bound, extent, None);
		self.recycle_at(input, extent);
		let mut up = params;
		up.mode = UPSAMPLE;
		up.v[3] = [factor.x, factor.y, plane.w, plane.h];
		let result = self.emit_blur(canvas, up, blurred, region, self.extent, shadow);
		self.recycle_at(blurred, extent);
		result
	}

	fn emit_blur(
		&mut self,
		canvas: &mut Canvas,
		mut params: FParams,
		src: Pixels,
		region: Rect,
		extent: [u32; 2],
		shadow: Option<ShadowMerge>,
	) -> Pixels {
		let Some(merge) = shadow else {
			return self.emit_at(canvas, params, src, Pixels::EMPTY, region, extent);
		};
		if merge.integral {
			// Shift the last pass's evaluation point, not the foreground or
			// output clip. Preserve the unshifted blur's transparent bounds.
			params.flags = merge.flags | MERGE_SHADOW;
			params.v[6] = [region.x, region.y, region.right(), region.bottom()];
			let alpha = Pixels { alpha: true, ..src };
			return self.emit(canvas, params, alpha, merge.foreground, merge.region);
		}
		// Fractional offsets interpolate *after* blurring and quantization.
		let blurred = self.emit(canvas, params, src, Pixels::EMPTY, region);
		params.mode = DROP_SHADOW;
		params.flags = merge.flags;
		let result = self.emit(canvas, params, merge.foreground, blurred, merge.region);
		self.recycle(blurred);
		result
	}

	/// One Gaussian pass per `active` axis over `src` in a plane of `extent`
	/// texels; `steps` are the axes' vectors in that plane, one standard
	/// deviation long. The first of two passes also covers what the second
	/// reads, within `work`.
	fn blur_passes(
		&mut self,
		canvas: &mut Canvas,
		params: FParams,
		src: Pixels,
		steps: [Vec2; 2],
		active: [bool; 2],
		region: Rect,
		work: Rect,
		extent: [u32; 2],
		shadow: Option<ShadowMerge>,
	) -> Pixels {
		let mut cur = src;
		for (i, on) in active.into_iter().enumerate() {
			if !on {
				continue;
			}
			let s = steps[i].length();
			let intermediate = i == 0 && active[1];
			let swept = if intermediate {
				let delta = steps[1].abs() * 3.0 + Vec2::ONE;
				pixel_region(Rect::new(
					region.x - delta.x,
					region.y - delta.y,
					region.w + 2.0 * delta.x,
					region.h + 2.0 * delta.y,
				))
				.intersect(&work)
			} else {
				region
			};
			let mut p = blur_params(&mut canvas.bufs.data, params, steps[i] / s, s, extent);
			let next = if intermediate {
				// The second axis still needs samples outside the output clip.
				p.flags &= !CLIP_OUTPUT;
				self.emit_at(canvas, p, cur, Pixels::EMPTY, swept, extent)
			} else {
				self.emit_blur(canvas, p, cur, swept, extent, shadow)
			};
			if i == 1 && active[0] {
				self.recycle_at(cur, extent);
			}
			cur = next;
		}
		cur
	}

	/// `src` box-filtered down by `factor` (powers of two per axis), one
	/// halving per pass, over the coarse texels in `need`.
	fn downsample(
		&mut self,
		canvas: &mut Canvas,
		flags: u32,
		src: Pixels,
		factor: Vec2,
		need: Rect,
	) -> Pixels {
		let wanted =
			Rect::new(need.x * factor.x, need.y * factor.y, need.w * factor.x, need.h * factor.y)
				.intersect(&src.region);
		let mut cur = src;
		let mut done = Vec2::ONE;
		let mut temporary = false;
		while done != factor {
			let step = Vec2::new(
				if done.x < factor.x { 2.0 } else { 1.0 },
				if done.y < factor.y { 2.0 } else { 1.0 },
			);
			let from = coarse_extent(self.extent, done);
			done *= step;
			let mut p = FParams::new(DOWNSAMPLE);
			p.flags = flags;
			p.v[3] = [step.x, step.y, 0.0, 0.0];
			let extent = coarse_extent(self.extent, done);
			let next = self.emit_at(canvas, p, cur, Pixels::EMPTY, coarsen(wanted, done), extent);
			if temporary {
				self.recycle_at(cur, from);
			}
			cur = next;
			temporary = true;
		}
		cur
	}

	fn node(
		&mut self,
		canvas: &mut Canvas,
		node: &FilterNode,
		inputs: impl Iterator<Item = Pixels>,
		mapping: Affine2,
		region: Rect,
		work: Rect,
		filter_region: Rect,
	) -> Pixels {
		use FilterOp::*;
		let mut p = FParams::new(COPY);
		p.flags = u32::from(node.space == FilterColorSpace::LinearRgb);
		let mut inputs = inputs;
		let mut src = inputs.next().unwrap_or(Pixels::EMPTY);
		let mut aux = inputs.next().unwrap_or(Pixels::EMPTY);
		if region.is_empty() {
			return Pixels::EMPTY;
		}
		self.clip_output(&mut p, node.region);
		match &node.op {
			Copy { .. } if src.tex == Tex::Dummy => return Pixels::EMPTY,
			Copy { .. } => {},
			ColorMatrix { rows, .. } => {
				p.mode = MATRIX;
				for c in 0..5 {
					p.v[3 + c] = rows.map(|row| row[c]);
				}
			},
			ComponentTransfer { channels, .. } => {
				p.mode = TRANSFER;
				p.row = canvas.bufs.data.len() as u32;
				canvas
					.bufs
					.data
					.extend((0..256).map(|i| std::array::from_fn(|c| transfer(&channels[c], i))));
			},
			Flood { color } => {
				p.mode = FLOOD;
				p.v[3] = color.clamp().0;
			},
			Blend { mode, .. } => {
				p.mode = BLEND;
				p.n = i32::from(*mode as u8);
			},
			Composite { operator, .. } => {
				p.mode = COMPOSITE;
				p.n = match operator {
					FilterComposite::Over => 0,
					FilterComposite::In => 1,
					FilterComposite::Out => 2,
					FilterComposite::Atop => 3,
					FilterComposite::Xor => 4,
					FilterComposite::Lighter => 5,
					FilterComposite::Arithmetic(values) => {
						p.v[3] = *values;
						6
					},
				};
			},
			Image { image, rect } => {
				if rect.is_empty() {
					return Pixels::EMPTY;
				}
				let Some(image_entry) = self.sh.images.get(&image.0) else {
					return Pixels::EMPTY;
				};
				aux.tex = Tex::Image(image.0);
				p.flags |= u32::from(image_entry.a8) << 3;
				image_params(&mut p, mapping, rect, Vec2::ONE, Vec2::ZERO, Vec2::ONE);
			},
			Content { fragment, rect } => {
				if rect.is_empty() || self.me == Some(fragment.id) {
					return Pixels::EMPTY;
				}
				let Some(view) = self.frags.get(fragment.id) else {
					return Pixels::EMPTY;
				};
				if view.blank {
					return Pixels::EMPTY;
				}
				aux.tex = Tex::Fragment(fragment.id);
				let dims = Vec2::from(view.dims.map(|v| v as f32));
				let used = Vec2::from(view.px.map(|v| v as f32));
				let size = Vec2::new(view.size.w, view.size.h);
				let at = Vec2::from(view.at.map(|v| v as f32));
				image_params(&mut p, mapping, rect, size * view.scale / dims, -at / dims, used / dims);
			},
			Displacement { scale, x, y, .. } => {
				p.mode = DISPLACEMENT;
				p.v[3] = (mapping.matrix2 * *scale).to_cols_array();
				p.v[4] = [f32::from(*x as u8), f32::from(*y as u8), 0.0, 0.0];
			},
			Offset { offset, .. } => {
				p.mode = OFFSET;
				let d = mapping.transform_vector2(*offset);
				p.v[3] = [d.x, d.y, 0.0, 0.0];
			},
			GaussianBlur { sigma, .. } => {
				return self.blur(canvas, p, src, mapping, *sigma, region, work, None);
			},
			DropShadow { sigma, offset, color, .. } => {
				let d = mapping.transform_vector2(*offset);
				let needed = pixel_region((region - d).outset(1.0)).intersect(&work);
				p.mode = DROP_SHADOW;
				p.v[4] = color.clamp().0;
				p.v[5] = [d.x, d.y, 0.0, 0.0];
				return self.blur(
					canvas,
					p,
					Pixels { alpha: true, ..src },
					mapping,
					*sigma,
					needed,
					work,
					Some(ShadowMerge {
						foreground: src,
						region,
						flags: p.flags,
						integral: d == d.round(),
					}),
				);
			},
			Tile { .. } => p.mode = TILE,
			Turbulence { frequency, octaves, seed, stitch, fractal, stitch_rect } => {
				p.mode = TURBULENCE;
				p.n = (*octaves).min(MAX_OCTAVES) as i32;
				let tile = (*stitch && !stitch_rect.is_empty())
					.then_some(Vec2::new(stitch_rect.w, stitch_rect.h));
				let (frequency, period, rows) =
					crate::turbulence::graph_noise(*frequency, *seed as i32, tile);
				p.flags |= u32::from(*fractal) << 5 | u32::from(tile.is_some()) << 6;
				let inv = mapping.inverse();
				p.v[3] = inv.matrix2.to_cols_array();
				p.v[4] = [frequency.x, frequency.y, period.x, period.y];
				p.v[5] = [inv.translation.x, inv.translation.y, 0.0, 0.0];
				p.row = canvas.bufs.data.len() as u32;
				canvas.bufs.data.extend(rows);
			},
			Merge { .. } => {
				p.mode = COMPOSITE;
				let mut cur = src;
				let mut temporary = false;
				for above in [aux]
					.into_iter()
					.chain(inputs)
					.filter(|read| read.tex != Tex::Dummy)
				{
					let next = self.emit(canvas, p, above, cur, region);
					if temporary {
						self.recycle(cur);
					}
					cur = next;
					temporary = true;
				}
				if temporary {
					return cur;
				}
				src = cur;
				aux = Pixels::EMPTY;
				p.mode = COPY;
			},
			Morphology { radius, operator, .. } => {
				return self.morphology(
					canvas,
					p,
					src,
					region,
					mapping,
					*radius,
					*operator == FilterMorphology::Erode,
				);
			},
			ConvolveMatrix { .. } | DiffuseLighting { .. } | SpecularLighting { .. } => {
				super::graph_spatial::spatial_params(
					&node.op,
					mapping,
					filter_region,
					&mut p,
					&mut canvas.bufs.data,
				);
			},
		}
		self.emit(canvas, p, src, aux, region)
	}
}

impl Canvas {
	pub(super) fn plan_filter_graph(
		&mut self,
		cx: &Cx<'_>,
		sh: &Shared,
		graph: &FilterGraph,
		input: Tex,
		extent: [u32; 2],
		space: &DispSpace,
		scale: f32,
		ops: &mut Vec<Op>,
		release: bool,
	) -> Tex {
		let local = Affine2 {
			matrix2:     space.fwd * scale,
			translation: (-space.fwd * space.t - space.origin) * scale - space.tex_origin,
		};
		let raster = Rect::new(0.0, 0.0, extent[0] as f32, extent[1] as f32);
		let graph_region = graph.region();
		let filter_region = pixel_region(map_rect(local, &graph_region));
		let region = filter_region.intersect(&raster);
		// A rotated or skewed subregion occupies only part of its raster AABB.
		// Use the inverse of the same plane mapping that produced the AABB.
		let to_local = if local.matrix2.x_axis.y != 0.0 || local.matrix2.y_axis.x != 0.0 {
			let det = local.matrix2.determinant();
			(det.is_finite() && det != 0.0)
				.then(|| local.inverse())
				.filter(|inverse| inverse.is_finite())
		} else {
			None
		};
		if graph.output() == FilterInput::SourceGraphic
			&& to_local.is_none()
			&& filter_region.contains_rect(&raster)
		{
			return input;
		}
		let source = Pixels::image(input, region);
		let read = |input, results: &[Pixels]| match input {
			FilterInput::SourceGraphic => source,
			FilterInput::SourceAlpha => Pixels { alpha: true, ..source },
			FilterInput::Transparent => Pixels::EMPTY,
			FilterInput::Node(i) => results[i],
		};
		let mut passes = GraphPasses {
			device: cx.device,
			sh,
			frags: cx.frags,
			me: cx.me,
			ops,
			extent,
			local_clip: to_local.map(|inverse| (inverse, graph_region)),
			free: Vec::new(),
		};
		let last = graph.last_readers();
		let mut results = vec![Pixels::EMPTY; last.len()];
		for (i, node) in graph.live_nodes() {
			let clip = pixel_region(map_rect(local, &node.region)).intersect(&region);
			let pixels = passes.node(
				self,
				node,
				node.op.inputs().map(|input| read(input, &results)),
				local * node.transform,
				clip,
				region,
				filter_region,
			);
			results[i] = pixels;
			for input in node.op.inputs() {
				if let FilterInput::Node(at) = input
					&& last[at] == i
				{
					passes.recycle(std::mem::replace(&mut results[at], Pixels::EMPTY));
				}
			}
		}
		let output = graph.output();
		let chosen = read(output, &results);
		let result = if matches!(output, FilterInput::Node(_)) && chosen.tex != Tex::Dummy {
			chosen.tex
		} else {
			// Keep the full layer extent even for transparent results, so the
			// caller never scales Dummy's single texel as a layer raster.
			let clip = if chosen.tex == Tex::Dummy {
				Rect::ZERO
			} else {
				region
			};
			let mut params = FParams::new(COPY);
			passes.clip_output(&mut params, graph_region);
			passes.emit(self, params, chosen, Pixels::EMPTY, clip).tex
		};
		if release {
			for (free, _) in passes.free {
				self.release(free);
			}
		}
		result
	}
}

/// The graph kernels index texels at their centers and use integer half-open
/// regions.
fn pixel_region(rect: Rect) -> Rect {
	if rect.is_empty() {
		return Rect::ZERO;
	}
	let snap = |p: f32| (p - 0.5).ceil();
	let (x, y) = (snap(rect.x), snap(rect.y));
	Rect::new(x, y, snap(rect.right()) - x, snap(rect.bottom()) - y)
}

/// Power-of-two downsampling per plane axis that brings every pass of a blur
/// within [`MAX_TAPS`] taps per side, or until one coarse texel spans the
/// plane, past which further taps miss it. `steps` are the passes' vectors,
/// one standard deviation long: a pass along a plane axis scales that axis
/// alone, an oblique one both.
fn blur_factor(steps: [Vec2; 2], active: [bool; 2], extent: [u32; 2]) -> Vec2 {
	let fit = |sigma: f32, span: u32| {
		let mut f = 1;
		while f < span && (3.0 * sigma / f as f32).ceil() > MAX_TAPS as f32 {
			f *= 2;
		}
		f as f32
	};
	let [w, h] = extent;
	let mut factor = Vec2::ONE;
	for (step, on) in steps.into_iter().zip(active) {
		if !on {
			continue;
		}
		let sigma = step.length();
		if step.y == 0.0 {
			factor.x = factor.x.max(fit(sigma, w));
		} else if step.x == 0.0 {
			factor.y = factor.y.max(fit(sigma, h));
		} else {
			factor = factor.max(Vec2::splat(fit(sigma, w.max(h))));
		}
	}
	factor
}

/// `extent` texels in a plane `factor` times coarser per axis.
const fn coarse_extent(extent: [u32; 2], factor: Vec2) -> [u32; 2] {
	[extent[0].div_ceil(factor.x as u32), extent[1].div_ceil(factor.y as u32)]
}

/// `rect` in a plane `factor` times coarser per axis, rounded out to whole
/// texels.
fn coarsen(rect: Rect, factor: Vec2) -> Rect {
	if rect.is_empty() {
		return Rect::ZERO;
	}
	Rect::from_corners((rect.origin() / factor).floor(), (rect.max() / factor).ceil())
}

fn image_params(
	p: &mut FParams,
	mapping: Affine2,
	rect: &Rect,
	scale: Vec2,
	offset: Vec2,
	limit: Vec2,
) {
	let inv = mapping.inverse();
	let to_uv = scale / Vec2::new(rect.w, rect.h);
	let linear = Mat2::from_diagonal(to_uv) * inv.matrix2;
	let bias = (inv.translation - rect.origin()) * to_uv + offset;
	p.mode = IMAGE;
	p.v[3] = linear.to_cols_array();
	p.v[4] = [bias.x, bias.y, limit.x, limit.y];
}

fn transfer(channel: &FilterTransfer, i: usize) -> f32 {
	let x = i as f32 / 255.0;
	let value = match channel {
		FilterTransfer::Identity => return x,
		FilterTransfer::Table(table) => match table.as_slice() {
			[] => return x,
			[v] => *v,
			_ => {
				let pos = f64::from(x) * (table.len() - 1) as f64;
				let at = (pos as usize).min(table.len() - 2);
				table[at] + (table[at + 1] - table[at]) * (pos - at as f64) as f32
			},
		},
		FilterTransfer::Discrete(table) => {
			if table.is_empty() {
				return x;
			}
			table[((i as u128 * table.len() as u128 / 255) as usize).min(table.len() - 1)]
		},
		FilterTransfer::Linear { slope, intercept } => slope * x + intercept,
		FilterTransfer::Gamma { amplitude, exponent, offset } => {
			amplitude * x.powf(*exponent) + offset
		},
	};
	(value.clamp(0.0, 1.0) * 255.0).round() / 255.0
}

fn blur_params(
	data: &mut Vec<[f32; 4]>,
	mut p: FParams,
	step: Vec2,
	sigma: f32,
	extent: [u32; 2],
) -> FParams {
	let full = (3.0 * sigma).ceil();
	let distance = (extent[0] as f32).hypot(extent[1] as f32).ceil();
	let reach = full.min(distance) as usize;
	let span = 2.0 * sigma * sigma;
	let weight = |i: usize| {
		let x = i as f32;
		(-x * x / span).exp()
	};
	let norm = if full <= distance {
		1.0 + 2.0 * (1..=reach).map(weight).sum::<f32>()
	} else {
		// Truncated normal normalization over [-3σ, 3σ]. Samples whose
		// offsets exceed the entire image are transparent, not renormalized.
		2.500_16 * sigma
	};
	// Only a blur wider than its whole plane passes MAX_TAPS (`blur_factor`):
	// the taps past it miss the plane.
	let radius = reach.min(MAX_TAPS as usize);
	p.mode = BLUR;
	p.n = radius as i32;
	p.row = data.len() as u32;
	p.v[3] = [step.x, step.y, 0.0, 0.0];
	data.extend((0..=radius / 4).map(|row| std::array::from_fn(|i| weight(row * 4 + i) / norm)));
	p
}
