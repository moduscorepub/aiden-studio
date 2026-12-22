//! Paints an opaque bridge between facing CSS border boxes without changing
//! either box's layout or hit area.
//!
//! The host paints in its own stacking and clipping context; partners may be in
//! separate retained fragments.
//!
//! ```css
//! .dock { -aiden-bridge: bridge(--dock top 22px 16px); }
//! .popup { -aiden-bridge-name: --dock; }
//! ```
//!
//! The last two lengths are the concave fillet radius and maximum edge gap.
//! Both boxes should use the same opaque fill. Hosts require a translation-only
//! transform; partners may carry positive axis-aligned 2D scale, their
//! opacity fades the bridge with them. A top bridge following an island joins
//! its moving contact instead of the whole facing edge. A bridge is not a
//! backdrop-filter or shadow extension.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use smallvec::SmallVec;
use aiden_hash::{HashMap, HashSet};
use aiden_math::{Mat4, Vec2, Vec4};
use aiden_ui::{
	ComputedStyle, Document, ElementExtension, ExtensionDesc, ExtensionId, Interest, NodeId,
	PaintCx,
	css::{
		self, Absolutize, Invalidation, Keyword, Length, Native, NativeValue, PResult, Parser,
		Property, PropertyDesc, Syntax, Value, invalid,
	},
	gfx::{self, BoxBridge, BridgeAxis, Radii, Rect},
	paint, register_extension,
};

use crate::{grammar, island};

static NAME: LazyLock<Property> = LazyLock::new(|| property("-aiden-bridge-name", parse_name));
static BRIDGE: LazyLock<Property> = LazyLock::new(|| property("-aiden-bridge", parse_bridge));
static EXTENSION: LazyLock<ExtensionId> = LazyLock::new(|| {
	register_extension(ExtensionDesc {
		name:       "box-bridge",
		properties: vec![*NAME, *BRIDGE],
		paints:     Some(|style| spec(style).is_some()),
		transforms: None,
		prepare:    None,
		finish:     None,
		create:     |_| Box::<Bridges>::default(),
	})
});

fn property(name: &'static str, parse: fn(&mut Parser<'_>) -> PResult<Value>) -> Property {
	css::register_property(PropertyDesc {
		name,
		syntax: Syntax::Native { parse, interpolate: None },
		initial: "none",
		inherited: false,
		animatable: false,
		invalidation: Invalidation::Paint,
	})
}

pub(crate) fn register() {
	LazyLock::force(&EXTENSION);
}

/// Whether `host` has a painted CSS bridge after the last layout flush.
pub fn is_joined(doc: &Document, host: NodeId) -> bool {
	LazyLock::get(&EXTENSION)
		.and_then(|&id| doc.extension::<Bridges>(id))
		.and_then(|bridges| bridges.hosts.get(&host))
		.is_some_and(|host| host.bridges().next().is_some())
}

/// Finds the island's named top host without consulting its current pose:
/// closed islands have no measurable transformed box yet.
pub(super) fn island_host(doc: &Document, node: NodeId) -> Option<Rect> {
	let bridges = doc.extension::<Bridges>(*LazyLock::get(&EXTENSION)?)?;
	let name = partner(&doc.node(node).style().computed)?;
	bridges.hosts.keys().find_map(|&id| {
		let spec = spec(&doc.node(id).style().computed)?;
		if id == node || spec.side != Side::Top || spec.name != name {
			return None;
		}
		let rect = host_rect(doc, id)?;
		(!rect.is_empty() && visible_opacity(doc, id).is_some()).then_some(rect)
	})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
	Top,
	Right,
	Bottom,
	Left,
}

impl Side {
	const fn name(self) -> &'static str {
		match self {
			Self::Top => "top",
			Self::Right => "right",
			Self::Bottom => "bottom",
			Self::Left => "left",
		}
	}
}

#[derive(Clone, Debug, PartialEq)]
struct Spec {
	name:   String,
	side:   Side,
	fillet: Length,
	reach:  Length,
}

impl Display for Spec {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(f, "bridge({} {} {} {})", self.name, self.side.name(), self.fillet, self.reach)
	}
}

impl Native for Spec {
	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		cx.length(&mut self.fillet);
		cx.length(&mut self.reach);
	}
}

fn name(input: &mut Parser<'_>) -> PResult<String> {
	let name = input.expect_ident_cloned()?;
	if !name.starts_with("--") || name.len() <= 2 {
		return invalid(aiden_i18n::tr!("css.bridge-name"));
	}
	Ok(name.to_string())
}

fn parse_name(input: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(input) {
		Ok(Value::Keyword(Keyword::None))
	} else {
		Ok(Value::Str(name(input)?.into()))
	}
}

fn parse_bridge(input: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(input) {
		return Ok(Value::Keyword(Keyword::None));
	}
	input.expect_function_matching("bridge")?;
	let spec = input.parse_nested_block(|i| {
		let name = name(i)?;
		let word = i.expect_ident()?;
		let side = [Side::Top, Side::Right, Side::Bottom, Side::Left]
			.into_iter()
			.find(|side| word.eq_ignore_ascii_case(side.name()));
		let Some(side) = side else {
			return invalid(aiden_i18n::tr!("css.bridge-side"));
		};
		let fillet = grammar::positive_length(i, false)?;
		let reach = grammar::positive_length(i, false)?;
		Ok(Spec { name, side, fillet, reach })
	})?;
	Ok(Value::Native(NativeValue::new(spec)))
}

fn spec(style: &ComputedStyle) -> Option<&Spec> {
	style.get(*BRIDGE).native()
}

fn partner(style: &ComputedStyle) -> Option<&str> {
	match style.get(*NAME) {
		Value::Str(name) => Some(name),
		_ => None,
	}
}

#[derive(Default)]
struct Bridges {
	hosts:      HashMap<NodeId, Host>,
	partners:   HashSet<NodeId>,
	generation: Option<(u64, u64)>,
}

#[derive(Default)]
struct Host(SmallVec<[Cached; 1]>);

impl Host {
	fn bridges(&self) -> impl Iterator<Item = (&BoxBridge, f32)> {
		self
			.0
			.iter()
			.filter_map(|entry| entry.bridge.as_ref().map(|bridge| (bridge, entry.alpha)))
	}
}

struct Cached {
	input:  Input,
	alpha:  f32,
	bridge: Option<BoxBridge>,
}

#[derive(Clone, Copy, PartialEq)]
struct Input {
	boxes:  [(Rect, Radii); 2],
	axis:   BridgeAxis,
	fillet: f32,
	reach:  f32,
	neck:   Option<([f32; 2], f32)>,
}

impl Input {
	fn build(self) -> Option<BoxBridge> {
		let [first, second] = self.boxes;
		if let Some((centers, span)) = self.neck {
			BoxBridge::top_neck(first, second, centers, span, self.fillet, self.reach)
		} else {
			BoxBridge::new(first, second, self.axis, self.fillet, self.reach)
		}
	}
}

impl ElementExtension for Bridges {
	fn style_changed(&mut self, _: &mut Document, node: NodeId, style: &ComputedStyle) -> Interest {
		let host = spec(style).is_some();
		let named = partner(style).is_some();
		if host {
			self.hosts.entry(node).or_default();
		} else {
			self.hosts.remove(&node);
		}
		if named {
			self.partners.insert(node);
		} else {
			self.partners.remove(&node);
		}
		self.generation = None;
		if host || named {
			Interest::Track
		} else {
			Interest::Ignore
		}
	}

	fn removed(&mut self, _: &mut Document, node: NodeId) {
		self.hosts.remove(&node);
		self.partners.remove(&node);
		self.generation = None;
	}

	fn laid_out(&mut self, _: &mut Document) {
		self.generation = None;
	}

	fn flushed(&mut self, doc: &mut Document) {
		if self.hosts.is_empty() {
			return;
		}
		let generation = (doc.generation(), island::revision(doc));
		if self.generation == Some(generation) {
			return;
		}
		self.generation = Some(generation);
		for (&id, host) in &mut self.hosts {
			let style = &doc.node(id).style().computed;
			let mut taken = 0;
			let mut changed = false;
			if let Some(spec) = spec(style)
				&& style.color(Property::BackgroundColor).a() == 1.0
				&& let Some(rect) = host_rect(doc, id)
			{
				let body = (
					Rect::from_origin_size(Vec2::ZERO, rect.size()),
					paint::radii(style, rect.w, rect.h),
				);
				let horizontal = matches!(spec.side, Side::Left | Side::Right);
				let axis = if horizontal {
					BridgeAxis::Horizontal
				} else {
					BridgeAxis::Vertical
				};
				let cx = style.length_context(if horizontal { body.0.w } else { body.0.h });
				let fillet = spec.fillet.resolve(&cx);
				let reach = spec.reach.resolve(&cx);
				for &peer in &self.partners {
					if peer == id || partner(&doc.node(peer).style().computed) != Some(&spec.name) {
						continue;
					}
					let joint = if spec.side == Side::Top {
						island::joint(doc, peer)
					} else {
						None
					};
					let radius = joint.as_ref().map(|j| j.radius);
					let Some((bounds, radii, alpha)) = partner_box(doc, peer, radius) else {
						continue;
					};
					let other = (bounds.translate(-rect.x, -rect.y), radii);
					let boxes = match spec.side {
						Side::Top | Side::Left => [other, body],
						Side::Bottom | Side::Right => [body, other],
					};
					let neck = joint.map(|j| ([j.panel_x - rect.x, j.dock_x - rect.x], j.span));
					let input = Input { boxes, axis, fillet, reach, neck };
					if let Some(entry) = host.0.get_mut(taken) {
						if input != entry.input {
							let bridge = input.build();
							changed |= entry.bridge.is_some() || bridge.is_some();
							*entry = Cached { input, alpha, bridge };
						} else if alpha != entry.alpha {
							changed |= entry.bridge.is_some();
							entry.alpha = alpha;
						}
					} else {
						let bridge = input.build();
						changed |= bridge.is_some();
						host.0.push(Cached { input, alpha, bridge });
					}
					taken += 1;
				}
			}
			changed |= host.0[taken..].iter().any(|entry| entry.bridge.is_some());
			host.0.truncate(taken);
			if changed && doc.is_attached(id) {
				doc.mark_repaint(id);
			}
		}
	}

	fn paint(&self, cx: &mut PaintCx<'_>) {
		if let Some(host) = self.hosts.get(&cx.node) {
			let base = cx.style.color(Property::BackgroundColor);
			for (bridge, alpha) in host.bridges() {
				let fill = gfx::Paint::Solid(base.fade(alpha));
				bridge.draw(cx.scene, cx.origin, &fill);
			}
		}
	}

	fn ink(&self, _: &Document, node: NodeId, _: &ComputedStyle, _: Rect) -> Option<Rect> {
		self
			.hosts
			.get(&node)?
			.bridges()
			.map(|(bridge, _)| bridge.bounds())
			.reduce(|a, b| a.union(&b))
	}
}

fn host_rect(doc: &Document, id: NodeId) -> Option<Rect> {
	let node = doc.node(id);
	let l = node.layout();
	let style = &node.style().computed;
	if !l.has_box
		|| !doc.is_attached(id)
		|| matches!(style.keyword(Property::Visibility), Some(Keyword::Hidden | Keyword::Collapse))
	{
		return None;
	}
	// A host scaled in place (a hold pressing it in) stands at its box at
	// rest about its center: what rests on it doesn't jump as it springs
	// back, and its own painted bridge scales with it.
	let (parent, own) = paint::to_parent(doc, id);
	let outer = parent.map_or(Mat4::IDENTITY, |p| paint::to_viewport(doc, p));
	let axis_aligned = |m: Mat4| {
		m.x_axis.y == 0.0
			&& m.x_axis.z == 0.0
			&& m.x_axis.w == 0.0
			&& m.y_axis.x == 0.0
			&& m.y_axis.z == 0.0
			&& m.y_axis.w == 0.0
	};
	if outer.x_axis != Vec4::X
		|| outer.y_axis != Vec4::Y
		|| outer.z_axis != Vec4::Z
		|| outer.w_axis.w != 1.0
		|| own.x_axis.x <= 0.0
		|| own.y_axis.y <= 0.0
		|| !axis_aligned(own)
		|| own.z_axis != Vec4::Z
		|| own.w_axis.z != 0.0
		|| own.w_axis.w != 1.0
	{
		return None;
	}
	let half = Vec2::new(l.width, l.height) * 0.5;
	let center = (outer * own).transform_point3(half.extend(0.0)).truncate();
	Some(Rect::from_origin_size(center - half, gfx::Size::new(l.width, l.height)))
}

fn partner_box(doc: &Document, id: NodeId, radius: Option<f32>) -> Option<(Rect, Radii, f32)> {
	let node = doc.node(id);
	let l = node.layout();
	let style = &node.style().computed;
	if !l.has_box
		|| !doc.is_attached(id)
		|| matches!(style.keyword(Property::Visibility), Some(Keyword::Hidden | Keyword::Collapse))
	{
		return None;
	}
	let alpha = visible_opacity(doc, id)?;
	let m = paint::to_viewport(doc, id);
	let (sx, sy) = (m.x_axis.x, m.y_axis.y);
	if sx <= 0.0
		|| sy <= 0.0
		|| m.x_axis.y != 0.0
		|| m.x_axis.z != 0.0
		|| m.x_axis.w != 0.0
		|| m.y_axis.x != 0.0
		|| m.y_axis.z != 0.0
		|| m.y_axis.w != 0.0
		|| m.z_axis != Vec4::Z
		|| m.w_axis.z != 0.0
		|| m.w_axis.w != 1.0
	{
		return None;
	}
	let origin = Vec2::new(m.w_axis.x, m.w_axis.y);
	let radii = if let Some(radius) = radius {
		Radii::all(radius)
	} else {
		let r = paint::radii(style, l.width, l.height);
		let scale = Vec2::new(sx, sy);
		Radii { tl: r.tl * scale, tr: r.tr * scale, br: r.br * scale, bl: r.bl * scale, ..r }
	};
	Some((Rect::from_origin_size(origin, gfx::Size::new(l.width * sx, l.height * sy)), radii, alpha))
}

fn visible_opacity(doc: &Document, id: NodeId) -> Option<f32> {
	let mut alpha = 1.0;
	for ancestor in doc.inclusive_ancestors(id) {
		alpha *= doc
			.node(ancestor)
			.style()
			.computed
			.number(Property::Opacity)
			.unwrap_or(1.0)
			.clamp(0.0, 1.0);
		if alpha <= 0.0 {
			return None;
		}
	}
	Some(alpha)
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Plugin, Tag};

	use super::*;

	#[test]
	fn island_finds_its_visible_named_top_host_even_when_collapsed() {
		crate::Effects::register();
		let mut doc = Document::new();
		doc.set_viewport(300.0, 200.0, 1.0);
		assert!(
			doc.add_sheet(
				"hosts.css",
				"
			.host,.wrong,.side { position:absolute; top:100px; left:30px; width:180px; height:30px; \
				 background:black }
			.host { -aiden-bridge:bridge(--wanted top 12px 12px) }
			.wrong { -aiden-bridge:bridge(--other top 12px 12px) }
			.side { -aiden-bridge:bridge(--wanted left 12px 12px) }
			.panel { -aiden-bridge-name:--wanted; transform:scale(0) }
			.hidden { opacity:0 }
		"
			)
			.is_empty()
		);
		let body = doc.body();
		let mut add = |class| {
			let node = doc.create(Tag::Div);
			doc.add_class(node, class);
			doc.append(body, node);
			node
		};
		let host = add("host");
		add("wrong");
		add("side");
		let panel = add("panel");
		doc.update(doc.now);
		assert_eq!(island_host(&doc, panel), Some(Rect::new(30.0, 100.0, 180.0, 30.0)));
		doc.add_class(host, "hidden");
		doc.update(doc.now);
		assert_eq!(island_host(&doc, panel), None);
	}
}
