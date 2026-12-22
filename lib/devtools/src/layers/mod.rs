//! Layers: the inspected document's compositing layers.
//!
//! As its last display list ([`aiden_ui::paint::PaintState::scene`])
//! recorded them: every offscreen group a stacking context with effects
//! (opacity, a 3D or non-translation transform, a clip with radii, a mask,
//! filters, a backdrop filter, a blend mode) renders into. Each layer comes
//! with its
//! viewport rect (its bounds through every transform above it), so the
//! front-end can highlight it, draw it on the minimap and outline it in the
//! Rendering drawer's layer borders ([`viewport_rects`]).

pub mod view;

use aiden_i18n::tr;
use aiden_math::{Mat4, Vec3};
use aiden_ui::{
	Document,
	gfx::{self, Rect, Vec2},
};

use crate::{agent::Cx, link::Tab};

/// Republish interval while the document repaints, in ms.
const EVERY: f64 = 250.0;

/// One compositing layer.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Layer {
	/// Nesting depth (0: top level).
	pub depth:        usize,
	/// The enclosing layer's index.
	pub parent:       Option<usize>,
	/// Content bounds in the layer's own px.
	pub bounds:       Rect,
	/// Its bounds in viewport CSS px through every transform above it.
	pub rect:         Rect,
	/// Group opacity.
	pub opacity:      f32,
	/// Its transform to the parent's px as CSS (`None`: identity).
	pub transform:    Option<String>,
	/// Rounded clip in the layer's px, with its largest radius.
	pub clip:         Option<(Rect, f32)>,
	/// It clips to an analytic shape.
	pub shape:        bool,
	/// The gradient mask's kind (`Linear`, `Radial`).
	pub mask:         Option<String>,
	/// Filters on its content.
	pub filters:      Vec<String>,
	/// Filters on the backdrop behind it.
	pub backdrop:     Vec<String>,
	/// How it blends into its parent (`Normal`, `Multiply`).
	pub blend:        String,
	/// Texels per px when it sets its own raster density.
	pub raster_scale: Option<f32>,
}

impl Layer {
	/// Why it is a layer, briefly (`opacity · filter`).
	pub fn reasons(&self) -> String {
		let mut out = Vec::new();
		if self.opacity < 1.0 {
			out.push(tr!("layers.reason_opacity"));
		}
		if self.transform.is_some() {
			out.push(tr!("layers.reason_transform"));
		}
		if self.clip.is_some() || self.shape {
			out.push(tr!("layers.reason_clip"));
		}
		if self.mask.is_some() {
			out.push(tr!("layers.reason_mask"));
		}
		if !self.filters.is_empty() {
			out.push(tr!("layers.reason_filter"));
		}
		if !self.backdrop.is_empty() {
			out.push(tr!("layers.reason_backdrop"));
		}
		if self.blend != "Normal" {
			out.push(tr!("layers.reason_blend"));
		}
		if out.is_empty() {
			out.push(tr!("layers.reason_group"));
		}
		out.join(" · ")
	}

	/// `rect` as a highlight label (`Layer 3 · opacity`).
	pub fn label(&self, index: usize) -> String {
		tr!("layers.named_reasons", number = index + 1, reasons = self.reasons())
	}
}

/// What the Layers panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// The layers in paint order.
	pub layers:   Vec<Layer>,
	/// The viewport in CSS px.
	pub viewport: gfx::Size,
	/// Display lists built so far (0: never painted).
	pub painted:  u64,
}

/// What the Layers panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Reads the layers again now.
	Refresh,
}

/// The agent's Layers state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// When the layers were last published.
	last:  f64,
	/// The display list they came from.
	built: Option<u64>,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Refresh => {
			state.built = None;
			read(state, cx, model);
		},
	}
}

/// Brings `model` up to date while the panel shows and the document
/// repainted (at most every [`EVERY`] ms).
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	if cx.view.tab != Tab::Layers {
		return;
	}
	// Paints that change no layout wake no serve: look again soon.
	cx.again(EVERY);
	let built = cx.doc().painted_frames();
	if state.built == Some(built) {
		return;
	}
	if state.built.is_some() && !cx.due(&mut state.last, EVERY) {
		return;
	}
	read(state, cx, model);
}

/// Reads the layers into `model`.
fn read(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let doc = cx.doc();
	let built = doc.painted_frames();
	state.built = Some(built);
	state.last = cx.now;
	let doc = cx.doc();
	let layers = layers(doc);
	let viewport = doc.viewport;
	if model.layers != layers || model.viewport != viewport || model.painted != built {
		model.layers = layers;
		model.viewport = viewport;
		model.painted = built;
		cx.bump(&mut model.version);
	}
}

/// `doc`'s compositing layers in paint order.
pub fn layers(doc: &Document) -> Vec<Layer> {
	let mut out = Vec::new();
	// Per depth: the layer's index and its px → viewport transform.
	let mut stack: Vec<(usize, Mat4)> = Vec::new();
	for (depth, l) in doc.paint().scene.layers() {
		stack.truncate(depth);
		let (parent, outer) = stack
			.last()
			.map_or((None, Mat4::IDENTITY), |(i, m)| (Some(*i), *m));
		let world = outer * l.transform;
		let b = l.bounds;
		let index = out.len();
		out.push(Layer {
			depth,
			parent,
			bounds: b,
			rect: map_rect(&world, &b),
			opacity: l.opacity,
			transform: css_transform(&l.transform),
			clip: l.clip.as_ref().map(|(r, radii)| {
				let largest = [radii.tl, radii.tr, radii.br, radii.bl]
					.into_iter()
					.flat_map(|v| [v.x, v.y])
					.fold(0.0, f32::max);
				(*r, largest)
			}),
			shape: l.shape.is_some(),
			mask: l.mask.as_ref().map(|m| variant(&format!("{m:?}"))),
			filters: l.filters.iter().map(|f| short(&format!("{f:?}"))).collect(),
			backdrop: l
				.backdrop
				.iter()
				.map(|f| short(&format!("{f:?}")))
				.collect(),
			blend: variant(&format!("{:?}", l.blend)),
			raster_scale: l.raster_scale,
		});
		stack.push((index, world));
	}
	out
}

/// Every layer's viewport rect in `doc` (the Rendering drawer's layer
/// borders).
pub fn viewport_rects(doc: &Document) -> Vec<Rect> {
	layers(doc).into_iter().map(|l| l.rect).collect()
}

/// The axis-aligned viewport bounds of `r` through `m` (corners behind the
/// viewer dropped).
fn map_rect(m: &Mat4, r: &gfx::Rect) -> Rect {
	let mut lo = Vec2::splat(f32::INFINITY);
	let mut hi = Vec2::splat(f32::NEG_INFINITY);
	for c in r.corners() {
		let p = *m * c.extend(0.0).extend(1.0);
		if p.w <= 1e-6 {
			continue;
		}
		let q = Vec2::new(p.x, p.y) / p.w;
		lo = lo.min(q);
		hi = hi.max(q);
	}
	if lo.x.is_finite() && hi.x.is_finite() {
		Rect::from_corners(lo, hi)
	} else {
		Rect::ZERO
	}
}

/// `m` as a CSS transform: `None` for identity, `translate(…)` for a pure
/// translation, `matrix(…)` for a 2D affine, else `matrix3d(…)`.
fn css_transform(m: &Mat4) -> Option<String> {
	if *m == Mat4::IDENTITY {
		return None;
	}
	let c = m.to_cols_array();
	let n = |v: f32| {
		let s = format!("{v:.3}");
		s.trim_end_matches('0').trim_end_matches('.').to_owned()
	};
	let affine = c[2] == 0.0
		&& c[3] == 0.0
		&& c[6] == 0.0
		&& c[7] == 0.0
		&& c[8] == 0.0
		&& c[9] == 0.0
		&& c[10] == 1.0
		&& c[11] == 0.0
		&& c[14] == 0.0
		&& c[15] == 1.0;
	if !affine {
		return Some(format!("matrix3d({})", c.map(n).join(", ")));
	}
	if c[0] == 1.0 && c[1] == 0.0 && c[4] == 0.0 && c[5] == 1.0 {
		let t: Vec3 = m.w_axis.truncate();
		return Some(format!("translate({}px, {}px)", n(t.x), n(t.y)));
	}
	Some(format!(
		"matrix({}, {}, {}, {}, {}, {})",
		n(c[0]),
		n(c[1]),
		n(c[4]),
		n(c[5]),
		n(c[12]),
		n(c[13])
	))
}

/// A `Debug` rendering's variant name (`Linear { … }` → `Linear`).
fn variant(debug: &str) -> String {
	debug
		.split([' ', '(', '{'])
		.next()
		.unwrap_or(debug)
		.to_owned()
}

/// A filter's `Debug` rendering, shortened to 64 characters.
fn short(debug: &str) -> String {
	if debug.chars().count() <= 64 {
		return debug.to_owned();
	}
	let cut: String = debug.chars().take(63).collect();
	format!("{cut}…")
}

#[cfg(test)]
mod tests {
	use aiden_math::{Mat4, Vec3};
	use aiden_ui::gfx::Rect;

	use super::{css_transform, map_rect, variant};

	#[test]
	fn rects_follow_the_transforms_above_them() {
		let m = Mat4::from_translation(Vec3::new(10.0, 20.0, 0.0))
			* Mat4::from_scale(Vec3::new(2.0, 2.0, 1.0));
		assert_eq!(map_rect(&m, &Rect::new(1.0, 1.0, 5.0, 5.0)), Rect::new(12.0, 22.0, 10.0, 10.0));
		assert_eq!(css_transform(&Mat4::IDENTITY), None);
		assert_eq!(
			css_transform(&Mat4::from_translation(Vec3::new(4.5, -2.0, 0.0))).as_deref(),
			Some("translate(4.5px, -2px)")
		);
		assert_eq!(css_transform(&m).as_deref(), Some("matrix(2, 0, 0, 2, 10, 20)"));
		assert_eq!(variant("Blur { radius: 4.0 }"), "Blur");
	}
}
