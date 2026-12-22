//! Retained draw lists: a script describes rectangles, paths, text and
//! host-approved images in the node's box, grouped under clips and affine
//! transforms; the native painter records them into the scene and the same
//! geometry, mapped back through every group around an item, answers hit
//! tests. Colors come from the theme's tokens, so a drawing follows
//! light/dark and contrast changes without a new list.

use std::{cell::RefCell, rc::Rc};

use serde::{Deserialize, Serialize};
use aiden_math::{Affine2, Mat4, Vec4};
use aiden_path::Polylines;
use aiden_ui::{
	PaintCx, Painted,
	color::{Rgba, Rgba8},
	css::Property,
	gfx::{self, FillRule, Path, PathBuilder, Rect, StrokeStyle, Vec2},
	style::{font_smoothing, text_snap, text_style},
	text::{self, GlyphMask, InlineItem, Paragraph, ParagraphStyle, WhiteSpace},
};

use super::leases::ImageGrants;

/// Most items in one list, groups and their contents counted alike.
pub const MAX_ITEMS: usize = 4096;
/// Deepest nesting of clips and transforms.
pub const MAX_DEPTH: usize = 8;
/// Most transform groups (each composites as its own layer) in one list.
pub const MAX_TRANSFORMS: usize = 256;
/// Most distinct images one list draws.
pub const MAX_IMAGES: usize = 32;
/// Hundredths of a CSS px per wire unit.
const UNIT: f32 = 100.0;
/// Ten-thousandths per unit of a transform's linear part.
const LINEAR: f32 = 10_000.0;

/// A theme token (`--accent`; empty for the node's `color`) or literal RGBA.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ink {
	/// Custom property resolved on the drawing node.
	Token(String),
	/// `0xRRGGBBAA`.
	Rgba(u32),
}
impl Ink {
	/// `--token`, `currentColor`, or CSS hex (`#rgb`, `#rgba`, `#rrggbb`,
	/// `#rrggbbaa`).
	pub fn parse(s: &str) -> Result<Self, String> {
		if s.starts_with("--") && s.len() <= 64 {
			return Ok(Self::Token(s.into()));
		}
		if s.eq_ignore_ascii_case("currentColor") {
			return Ok(Self::Token(String::new()));
		}
		if s.starts_with('#')
			&& let Some(color) = Rgba8::parse_hex(s)
		{
			return Ok(Self::Rgba(u32::from_be_bytes(color.0)));
		}
		Err(format!("invalid ink: {s}"))
	}

	fn resolve(&self, cx: &PaintCx<'_>) -> Rgba {
		match self {
			Self::Token(name) if name.is_empty() => cx.style.color(Property::Color),
			Self::Token(name) => cx
				.style
				.var_color(name)
				.unwrap_or_else(|| cx.style.color(Property::Color)),
			Self::Rgba(v) => Rgba8::from_u32(*v).into(),
		}
	}
}

/// An outline: ink and width in wire units.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stroke {
	/// Line color.
	pub ink:   Ink,
	/// Line width.
	pub width: i32,
}

/// One retained drawing command. Coordinates are hundredths of a CSS px from
/// the border box's top-left corner (inside a transform, from its origin); a
/// non-empty `hit` makes the item a hit region reported as the `hit` event's
/// value and as the value of pointer and wheel events over it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Draw {
	/// A rectangle with optional rounded corners.
	Rect {
		/// Bounds `[x, y, width, height]` in wire units.
		rect:   [i32; 4],
		/// Corner radius in wire units; zero leaves square corners.
		radius: i32,
		/// Interior paint, or `None` for an unfilled box.
		fill:   Option<Ink>,
		/// Outline paint and thickness, if drawn.
		stroke: Option<Stroke>,
		/// Region name returned to the script, or empty to ignore hits.
		hit:    String,
	},
	/// A vector outline in the local coordinate system.
	Path {
		/// SVG path commands, with coordinates in CSS pixels.
		d:      String,
		/// Interior paint, or `None` to leave the path unfilled.
		fill:   Option<Ink>,
		/// Outline paint and thickness, if drawn.
		stroke: Option<Stroke>,
		/// Region name returned to the script, or empty to ignore hits.
		hit:    String,
	},
	/// One line of text.
	Text {
		/// Start of the baseline `[x, y]` in wire units.
		at:     [i32; 2],
		/// Text to shape using the canvas element's font.
		text:   String,
		/// Font size in hundredths of a CSS pixel.
		size:   i32,
		/// Numeric CSS font weight.
		weight: u16,
		/// Glyph color.
		ink:    Ink,
		/// Region name returned to the script, or empty to ignore hits.
		hit:    String,
	},
	/// Items clipped to a (rounded) rectangle: outside it they neither paint
	/// nor hit.
	Clip {
		/// Clip bounds `[x, y, width, height]` in wire units.
		rect:   [i32; 4],
		/// Corner radius in wire units, shared by painting and hit testing.
		radius: i32,
		/// Commands inside this clip, in paint order.
		items:  Vec<Draw>,
	},
	/// Items mapped by the affine `[a, b, c, d, e, f]` (`x' = a·x + c·y + e`,
	/// `y' = b·x + d·y + f`): `a`–`d` in ten-thousandths, `e` and `f` in wire
	/// units. It must be invertible; hits map back through it.
	Transform {
		/// Invertible local-to-parent transform, linear terms first and
		/// translation last.
		matrix: [i32; 6],
		/// Commands in the transformed coordinate system, in paint order.
		items:  Vec<Draw>,
	},
	/// The image the host granted the instance under token `image`,
	/// stretched over `rect` with rounded corners. A token never granted
	/// faults; a revoked one draws nothing. There are no URLs.
	Image {
		/// Destination `[x, y, width, height]` in wire units.
		rect:   [i32; 4],
		/// Corner radius of the image mask in wire units.
		radius: i32,
		/// Image token granted to this UI instance.
		image:  String,
		/// Region name returned to the script, or empty to ignore hits.
		hit:    String,
	},
}

/// An ordered drawing; later items paint over and hit before earlier ones.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawList {
	/// Items in paint order.
	pub items: Vec<Draw>,
}

/// What [`DrawList::validate`] counts across nesting.
#[derive(Default)]
struct Tally<'a> {
	items:      usize,
	transforms: usize,
	images:     Vec<&'a str>,
}

fn check<'a>(items: &'a [Draw], depth: usize, tally: &mut Tally<'a>) -> Result<(), String> {
	if depth > MAX_DEPTH {
		return Err("draw list nests too deep".into());
	}
	for item in items {
		tally.items += 1;
		if tally.items > MAX_ITEMS {
			return Err("draw list exceeds item limit".into());
		}
		let (hit, ok) = match item {
			Draw::Rect { rect, radius, hit, .. } => {
				(hit, rect[2] >= 0 && rect[3] >= 0 && *radius >= 0)
			},
			Draw::Path { d, hit, .. } => (hit, d.len() <= 16 << 10 && parse(d, 1.0).is_some()),
			Draw::Text { text, size, hit, .. } => {
				(hit, text.len() <= 1024 && (1..=50_000).contains(size))
			},
			Draw::Image { rect, radius, image, hit } => {
				if !tally.images.contains(&image.as_str()) {
					if tally.images.len() == MAX_IMAGES {
						return Err("draw list exceeds image limit".into());
					}
					tally.images.push(image);
				}
				let named =
					!image.is_empty() && image.len() <= 128 && !image.chars().any(char::is_control);
				(hit, named && rect[2] >= 0 && rect[3] >= 0 && *radius >= 0)
			},
			Draw::Clip { rect, radius, items } => {
				if rect[2] < 0 || rect[3] < 0 || *radius < 0 {
					return Err("invalid draw clip".into());
				}
				check(items, depth + 1, tally)?;
				continue;
			},
			Draw::Transform { matrix, items } => {
				tally.transforms += 1;
				if tally.transforms > MAX_TRANSFORMS {
					return Err("draw list exceeds transform limit".into());
				}
				let det = affine(matrix).matrix2.determinant();
				if !det.is_finite() || det.abs() < 1e-6 {
					return Err("draw transform is not invertible".into());
				}
				check(items, depth + 1, tally)?;
				continue;
			},
		};
		if !ok || hit.len() > 128 {
			return Err("invalid draw item".into());
		}
	}
	Ok(())
}

fn weigh(items: &[Draw]) -> usize {
	items
		.iter()
		.map(|i| {
			48 + match i {
				Draw::Rect { hit, .. } => hit.len(),
				Draw::Path { d, hit, .. } => d.len() + hit.len(),
				Draw::Text { text, hit, .. } => text.len() + hit.len(),
				Draw::Image { image, hit, .. } => image.len() + hit.len(),
				Draw::Clip { items, .. } | Draw::Transform { items, .. } => weigh(items),
			}
		})
		.sum()
}

impl DrawList {
	/// Reject lists the painter would not draw.
	pub fn validate(&self) -> Result<(), String> {
		check(&self.items, 0, &mut Tally::default())
	}

	/// Byte charge for the retained budget.
	pub fn weight(&self) -> usize {
		weigh(&self.items)
	}
}

fn px(v: i32) -> f32 {
	v as f32 / UNIT
}

fn rect(r: [i32; 4]) -> Rect {
	let [x, y, w, h] = r.map(px);
	Rect::new(x, y, w, h)
}

/// The group transform of wire `matrix`, in CSS px.
fn affine(m: &[i32; 6]) -> Affine2 {
	let [a, b, c, d] = [m[0], m[1], m[2], m[3]].map(|v| v as f32 / LINEAR);
	Affine2::from_cols_array(&[a, b, c, d, px(m[4]), px(m[5])])
}

/// Whether `p` lies in `r` rounded by `radius`.
fn inside(r: Rect, radius: f32, p: Vec2) -> bool {
	if p.x < r.x || p.y < r.y || p.x > r.x + r.w || p.y > r.y + r.h {
		return false;
	}
	let radius = radius.min(r.w * 0.5).min(r.h * 0.5);
	if radius <= 0.0 {
		return true;
	}
	let near = Vec2::new(
		p.x.clamp(r.x + radius, r.x + r.w - radius),
		p.y.clamp(r.y + radius, r.y + r.h - radius),
	);
	(p - near).length_squared() <= radius * radius
}

/// Path data in wire units scaled to CSS px.
fn parse(d: &str, scale: f32) -> Option<Path> {
	let mut b = PathBuilder::default();
	b.parse(d);
	b.finish().map(|p| {
		if scale == 1.0 {
			p
		} else {
			let mut out = PathBuilder::default();
			for seg in p.segs() {
				use aiden_path::Seg;
				match *seg {
					Seg::Move(a) => out.move_to(a * scale),
					Seg::Line(a) => out.line_to(a * scale),
					Seg::Quad(c, a) => out.quad_to(c * scale, a * scale),
					Seg::Cubic(c1, c2, a) => out.cubic_to(c1 * scale, c2 * scale, a * scale),
					Seg::Close => out.close(),
				}
			}
			out.finish().unwrap_or(p)
		}
	})
}

fn rounded(box_: [i32; 4], radius: i32) -> Option<Path> {
	let b = rect(box_);
	let (x, y, w, h) = (b.x, b.y, b.w, b.h);
	let r = px(radius).min(w * 0.5).min(h * 0.5);
	let mut b = PathBuilder::default();
	if r <= 0.0 {
		return PathBuilder::from_rect(gfx::Rect::new(x, y, w, h));
	}
	b.parse(&format!(
		"M{a},{y}H{c}A{r},{r} 0 0 1 {r2},{b2}V{d}A{r},{r} 0 0 1 {c},{e}H{a}A{r},{r} 0 0 1 \
		 {x},{d}V{b2}A{r},{r} 0 0 1 {a},{y}Z",
		a = x + r,
		c = x + w - r,
		r2 = x + w,
		b2 = y + r,
		d = y + h - r,
		e = y + h,
	));
	b.finish()
}

/// Geometry prepared from one item: its outline for fill, stroke and hits.
struct Shape {
	path:  Option<Path>,
	flat:  Polylines,
	width: f32,
}

/// A drawing item (never a group) with what painting and hits need.
struct Leaf {
	item:    Draw,
	shape:   Option<Shape>,
	text:    Option<(Paragraph, f32)>,
	/// Canvas px to the item's own space (through every transform around it).
	inverse: Affine2,
	/// The clips around it ([`Drawn::clips`]).
	clips:   Vec<usize>,
}

/// A clip in its own space and the way there from canvas px.
struct Area {
	inverse: Affine2,
	rect:    Rect,
	radius:  f32,
}

/// One painter step, the list flattened in paint order.
enum Step {
	Leaf(usize),
	Clip(usize),
	Unclip,
	/// Push a transform group: its map to the parent space and its content
	/// bounds in its own space.
	Group(Affine2, Rect),
	Ungroup,
}

/// The list plus what painting learned (text advances) and parsed outlines.
#[derive(Default)]
pub(super) struct Drawn {
	list:   DrawList,
	steps:  Vec<Step>,
	leaves: Vec<Leaf>,
	clips:  Vec<Area>,
	/// The instance's image grants, read as each image paints.
	images: ImageGrants,
}

/// A canvas node's drawing for routing pointer and wheel events by hit
/// region (document state on the node).
pub(super) struct Hits(pub(super) Rc<RefCell<Drawn>>);

/// Content bounds of `items` in their own space (text over-estimated: its
/// advance is known only once painted).
fn bounds(items: &[Draw]) -> Option<Rect> {
	let mut out: Option<Rect> = None;
	let mut add = |r: Rect| out = Some(out.map_or(r, |o| o.union(&r)));
	for item in items {
		match item {
			Draw::Rect { rect: r, stroke, .. } => {
				add(rect(*r).outset(stroke.as_ref().map_or(0.0, |s| px(s.width))));
			},
			Draw::Image { rect: r, .. } => add(rect(*r)),
			Draw::Path { d, stroke, .. } => {
				if let Some(p) = parse(d, 1.0 / UNIT) {
					add(
						p.bounds()
							.outset(stroke.as_ref().map_or(0.0, |s| px(s.width))),
					);
				}
			},
			Draw::Text { at, text, size, .. } => {
				let s = px(*size);
				let w = s * text.chars().count() as f32;
				add(Rect::new(px(at[0]), px(at[1]) - s, w, s * 1.4));
			},
			Draw::Clip { rect: r, items, .. } => {
				if let Some(inner) = bounds(items) {
					add(inner.intersect(&rect(*r)));
				}
			},
			Draw::Transform { matrix, items } => {
				if let Some(inner) = bounds(items) {
					let m = affine(matrix);
					let corners = [
						Vec2::new(inner.x, inner.y),
						Vec2::new(inner.x + inner.w, inner.y),
						Vec2::new(inner.x, inner.y + inner.h),
						Vec2::new(inner.x + inner.w, inner.y + inner.h),
					];
					if let Some(r) = Rect::from_points(corners.map(|c| m.transform_point2(c))) {
						add(r);
					}
				}
			},
		}
	}
	out
}

impl Drawn {
	/// Take `list`, whose images must be granted to the instance now.
	/// Returns whether anything changed.
	pub(super) fn set(&mut self, list: &DrawList, images: &ImageGrants) -> Result<bool, String> {
		// A grant can change without a new list. Validate before the
		// equality shortcut and before changing any of the live geometry.
		let mut tally = Tally::default();
		check(&list.items, 0, &mut tally)?;
		if !tally.images.is_empty() {
			let grants = images.borrow();
			for image in tally.images {
				if !grants.contains_key(image) {
					return Err(format!("image not granted to instance: {image}"));
				}
			}
		}
		if self.list == *list {
			return Ok(false);
		}
		self.list.clone_from(list);
		self.images.clone_from(images);
		self.steps.clear();
		self.leaves.clear();
		self.clips.clear();
		self.flatten(&list.items, Affine2::IDENTITY, &mut Vec::new());
		Ok(true)
	}

	fn flatten(&mut self, items: &[Draw], to: Affine2, clips: &mut Vec<usize>) {
		for item in items {
			match item {
				Draw::Clip { rect: r, radius, items } => {
					self.clips.push(Area {
						inverse: to.inverse(),
						rect:    rect(*r),
						radius:  px(*radius),
					});
					let at = self.clips.len() - 1;
					self.steps.push(Step::Clip(at));
					clips.push(at);
					self.flatten(items, to, clips);
					clips.pop();
					self.steps.push(Step::Unclip);
				},
				Draw::Transform { matrix, items } => {
					let m = affine(matrix);
					let Some(b) = bounds(items) else {
						continue;
					};
					self.steps.push(Step::Group(m, b.outset(2.0)));
					self.flatten(items, to * m, clips);
					self.steps.push(Step::Ungroup);
				},
				leaf => {
					let shape = match leaf {
						Draw::Rect { rect, radius, stroke, .. } => {
							Some((rounded(*rect, *radius), stroke))
						},
						Draw::Path { d, stroke, .. } => Some((parse(d, 1.0 / UNIT), stroke)),
						_ => None,
					}
					.map(|(path, stroke)| {
						let mut flat = Polylines::default();
						if let Some(p) = &path {
							p.flatten(0.25, &mut flat);
						}
						Shape { path, flat, width: stroke.as_ref().map_or(0.0, |s| px(s.width)) }
					});
					self.leaves.push(Leaf {
						item: leaf.clone(),
						shape,
						text: None,
						inverse: to.inverse(),
						clips: clips.clone(),
					});
					self.steps.push(Step::Leaf(self.leaves.len() - 1));
				},
			}
		}
	}

	/// The topmost hit region at `p`, border-box CSS px.
	pub(super) fn hit(&self, p: Vec2) -> Option<&str> {
		self.leaves.iter().rev().find_map(|leaf| {
			let hit = match &leaf.item {
				Draw::Rect { hit, .. }
				| Draw::Path { hit, .. }
				| Draw::Text { hit, .. }
				| Draw::Image { hit, .. } => hit,
				Draw::Clip { .. } | Draw::Transform { .. } => return None,
			};
			if hit.is_empty() {
				return None;
			}
			let clipped = leaf.clips.iter().any(|&c| {
				let a = &self.clips[c];
				!inside(a.rect, a.radius, a.inverse.transform_point2(p))
			});
			if clipped {
				return None;
			}
			let q = leaf.inverse.transform_point2(p);
			let over = match &leaf.item {
				Draw::Rect { .. } | Draw::Path { .. } => leaf.shape.as_ref().is_some_and(|s| {
					s.flat.contains(q, false)
						|| s.width > 0.0
							&& s.path.as_ref().is_some_and(|path| {
								let b = path.bounds();
								let pad = s.width * 0.5;
								q.x >= b.x - pad
									&& q.y >= b.y - pad
									&& q.x <= b.x + b.w + pad
									&& q.y <= b.y + b.h + pad
							})
				}),
				Draw::Image { rect: r, radius, .. } => inside(rect(*r), px(*radius), q),
				Draw::Text { at, size, text, .. } => {
					let w = leaf
						.text
						.as_ref()
						.map_or(px(*size) * 0.6 * text.chars().count() as f32, |t| t.1);
					let (x, y, s) = (px(at[0]), px(at[1]), px(*size));
					q.x >= x && q.x <= x + w && q.y >= y - s && q.y <= y + s * 0.3
				},
				Draw::Clip { .. } | Draw::Transform { .. } => false,
			};
			over.then_some(hit.as_str())
		})
	}
}

/// Painter installed on a canvas node; shares the list with its hit handler.
pub(super) struct Canvas(pub(super) Rc<RefCell<Drawn>>);
impl Painted for Canvas {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let mut d = self.0.borrow_mut();
		let Drawn { steps, leaves, clips, images, .. } = &mut *d;
		let images = images.borrow();
		cx.scene.push_clip(cx.content.raw(), gfx::Radii::ZERO);
		let smoothing = font_smoothing(cx.style);
		let snapping = text_snap(cx.style);
		let scale = cx.scale;
		// Where the current space's origin lies: the border box's corner at
		// the top, a group's own origin inside its layer.
		let mut bases = vec![cx.origin];
		for step in steps.iter() {
			let base = *bases.last().unwrap();
			match step {
				Step::Clip(c) => {
					let a = &clips[*c];
					let r = Rect::new(a.rect.x + base.x, a.rect.y + base.y, a.rect.w, a.rect.h);
					cx.scene
						.push_clip(r, gfx::Radii::all(a.radius.min(r.w * 0.5).min(r.h * 0.5)));
				},
				Step::Unclip => cx.scene.pop_clip(),
				Step::Group(m, b) => {
					let mut layer = gfx::Layer::new(*b);
					let (x, y, t) = (m.matrix2.x_axis, m.matrix2.y_axis, m.translation + base);
					layer.transform = Mat4::from_cols(
						Vec4::new(x.x, x.y, 0.0, 0.0),
						Vec4::new(y.x, y.y, 0.0, 0.0),
						Vec4::Z,
						Vec4::new(t.x, t.y, 0.0, 1.0),
					);
					cx.scene.push_layer(layer);
					bases.push(Vec2::ZERO);
				},
				Step::Ungroup => {
					cx.scene.pop_layer();
					bases.pop();
				},
				Step::Leaf(i) => {
					let leaf = &mut leaves[*i];
					let at = Affine2::from_translation(base);
					match &leaf.item {
						Draw::Rect { fill, stroke, .. } | Draw::Path { fill, stroke, .. } => {
							let Some(Shape { path: Some(path), .. }) = &leaf.shape else {
								continue;
							};
							if let Some(fill) = fill {
								let paint = gfx::Paint::Solid(fill.resolve(cx));
								cx.scene.fill_path(path, FillRule::NonZero, at, &paint);
							}
							if let Some(s) = stroke {
								let style = StrokeStyle { width: px(s.width), ..StrokeStyle::default() };
								cx.scene.stroke_path(
									path,
									&style,
									at,
									&gfx::Paint::Solid(s.ink.resolve(cx)),
								);
							}
						},
						Draw::Image { rect: r, radius, image, .. } => {
							let Some(id) = images.get(image).and_then(|&key| cx.image(key)) else {
								continue;
							};
							let r = rect(*r);
							let r = Rect::new(r.x + base.x, r.y + base.y, r.w, r.h);
							let radius = px(*radius).min(r.w * 0.5).min(r.h * 0.5);
							cx.scene
								.image(r, gfx::Radii::all(radius), id, 1.0, cx.image_sampling());
						},
						Draw::Text { at: pos, text: label, size, weight, ink, .. } => {
							let color = ink.resolve(cx);
							let para = leaf.text.get_or_insert_with(|| {
								let mut style = text_style(cx.style);
								style.size = px(*size);
								style.weight = f32::from(*weight);
								let item = InlineItem::Text { text: label.clone(), style, span: 0 };
								let para = text::layout(cx.fonts, &[item], None, &ParagraphStyle {
									white_space: WhiteSpace::Pre,
									..ParagraphStyle::default()
								});
								let width = para.lines.first().map_or(0.0, |l| l.width);
								(para, width)
							});
							let Some(line) = para.0.lines.first() else {
								continue;
							};
							let mask = GlyphMask::new(smoothing, color.to_rgba8().rgb());
							let (x, y) = (base.x + px(pos[0]), base.y + px(pos[1]));
							let mut glyphs = Vec::new();
							for run in &line.runs {
								let run_glyphs = para.0.run_glyphs(cx.fonts, run, mask, snapping, scale);
								for g in &run.glyphs {
									let (key, pen) = run_glyphs.key(g, (x + run.x + g.x) * scale);
									glyphs.push(gfx::GlyphInstance {
										key: gfx::GlyphKey(key.0),
										x:   pen / scale,
										y:   y + g.y,
									});
								}
							}
							cx.scene.glyphs(&glyphs, &gfx::Paint::Solid(color));
						},
						Draw::Clip { .. } | Draw::Transform { .. } => {},
					}
				},
			}
		}
		cx.scene.pop_clip();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rect_item(r: [i32; 4], hit: &str) -> Draw {
		Draw::Rect {
			rect:   r,
			radius: 0,
			fill:   Some(Ink::parse("--bg-4").unwrap()),
			stroke: None,
			hit:    hit.into(),
		}
	}

	#[test]
	fn hit_regions_follow_paint_order_and_path_outlines() {
		let mut d = Drawn::default();
		d.set(
			&DrawList {
				items: vec![
					rect_item([0, 0, 10_000, 10_000], "bg"),
					// The triangle fills x + y < 100 in its 100×100 bounding box.
					Draw::Path {
						d:      "M0,0 L10000,0 L0,10000 Z".into(),
						fill:   Some(Ink::parse("#f00").unwrap()),
						stroke: None,
						hit:    "tri".into(),
					},
					Draw::Rect {
						rect:   [4_000, 4_000, 2_000, 2_000],
						radius: 200,
						fill:   None,
						stroke: None,
						hit:    String::new(),
					},
				],
			},
			&ImageGrants::default(),
		)
		.unwrap();
		assert_eq!(d.hit(Vec2::new(10.0, 10.0)), Some("tri"));
		assert_eq!(d.hit(Vec2::new(80.0, 70.0)), Some("bg"));
		// The unnamed rectangle straddles the diagonal; both regions still
		// answer.
		assert_eq!(d.hit(Vec2::new(45.0, 45.0)), Some("tri"));
		assert_eq!(d.hit(Vec2::new(55.0, 55.0)), Some("bg"));
		assert_eq!(d.hit(Vec2::new(150.0, 10.0)), None);
	}

	#[test]
	fn hits_map_through_nested_transforms_and_stop_at_clips() {
		let mut d = Drawn::default();
		// A 20×20 knob, moved right 100 px, scaled ×2 and clipped (in the
		// scaled space) to its left half.
		let list = DrawList {
			items: vec![Draw::Transform {
				matrix: [10_000, 0, 0, 10_000, 10_000, 0],
				items:  vec![Draw::Transform {
					matrix: [20_000, 0, 0, 20_000, 0, 0],
					items:  vec![Draw::Clip {
						rect:   [0, 0, 1_000, 2_000],
						radius: 0,
						items:  vec![rect_item([0, 0, 2_000, 2_000], "knob")],
					}],
				}],
			}],
		};
		list.validate().unwrap();
		d.set(&list, &ImageGrants::default()).unwrap();
		// Canvas (110, 30) is knob-local (5, 15): inside the clip.
		assert_eq!(d.hit(Vec2::new(110.0, 30.0)), Some("knob"));
		// Canvas (130, 30) is knob-local (15, 15): drawn, but clipped away.
		assert_eq!(d.hit(Vec2::new(130.0, 30.0)), None);
		// Where the untransformed knob would be, nothing answers.
		assert_eq!(d.hit(Vec2::new(5.0, 5.0)), None);
		// A quarter turn about (50, 50): group (x, y) lands at (50 − y, 50 + x).
		let mut r = Drawn::default();
		r.set(
			&DrawList {
				items: vec![Draw::Transform {
					matrix: [0, 10_000, -10_000, 0, 5_000, 5_000],
					items:  vec![rect_item([0, 0, 2_000, 500], "bar")],
				}],
			},
			&ImageGrants::default(),
		)
		.unwrap();
		assert_eq!(r.hit(Vec2::new(48.0, 60.0)), Some("bar"));
		assert_eq!(r.hit(Vec2::new(60.0, 48.0)), None);
	}

	#[test]
	fn images_draw_only_tokens_granted_to_the_instance() {
		let item = |name: &str| DrawList {
			items: vec![Draw::Image {
				rect:   [0, 0, 3_200, 3_200],
				radius: 1_600,
				image:  name.into(),
				hit:    "av".into(),
			}],
		};
		let mut doc = aiden_ui::Document::new();
		let canvas = doc.create(aiden_ui::Tag::Div);
		doc.append(doc.body(), canvas);
		let key = doc.add_image_for(canvas, gfx::ImageData {
			width:  1,
			height: 1,
			format: gfx::ImageFormat::Rgba8Premul,
			bytes:  vec![0, 0, 0, 255],
		});
		let granted = ImageGrants::default();
		granted.borrow_mut().insert("logo".into(), key);
		let drawing = Rc::new(RefCell::new(Drawn::default()));
		doc.set_painted(canvas, Canvas(drawing.clone()));
		let mut d = drawing.borrow_mut();
		assert!(d.set(&item("logo"), &granted).unwrap());
		// The round image hits inside its circle only.
		assert_eq!(d.hit(Vec2::new(16.0, 16.0)), Some("av"));
		assert_eq!(d.hit(Vec2::new(1.0, 1.0)), None);
		assert!(
			Drawn::default()
				.set(&item("https://example.com/x.png"), &granted)
				.is_err()
		);
		assert!(
			Drawn::default()
				.set(&item("logo"), &ImageGrants::default())
				.is_err()
		);
	}

	#[test]
	fn lists_bound_nesting_and_reject_singular_transforms() {
		let mut deep = rect_item([0, 0, 100, 100], "");
		for _ in 0..=MAX_DEPTH {
			deep = Draw::Clip { rect: [0, 0, 100, 100], radius: 0, items: vec![deep] };
		}
		assert!(DrawList { items: vec![deep] }.validate().is_err());
		let flat = Draw::Transform { matrix: [10_000, 0, 20_000, 0, 0, 0], items: vec![] };
		assert!(DrawList { items: vec![flat] }.validate().is_err());
	}

	#[test]
	fn inks_accept_tokens_and_hex_only() {
		assert_eq!(Ink::parse("--accent").unwrap(), Ink::Token("--accent".into()));
		assert_eq!(Ink::parse("#0f08").unwrap(), Ink::Rgba(0x00ff_0088));
		assert!(Ink::parse("0f08").is_err());
		assert!(Ink::parse("##fff").is_err());
		assert!(Ink::parse("url(x)").is_err());
		assert!(
			DrawList {
				items: vec![Draw::Path {
					d:      "not a path".into(),
					fill:   None,
					stroke: None,
					hit:    String::new(),
				}],
			}
			.validate()
			.is_err()
		);
	}
}
