//! A toolbar's panels share one moving box and one attachment. A panel declares
//! `-aiden-island: open <anchor-x> <control-width> <time>` and its bridge
//! host name; `close` returns it to that control. A second open panel takes the
//! live box and velocity from the first instead of playing a second entrance.
//! The UI transform moves the actual controls, their pointer targets and
//! accessibility bounds. Direct children marked `content` travel together at
//! natural size.

use std::{fmt, sync::LazyLock};

use smallvec::SmallVec;
use aiden_math::{Mat4, Vec2, Vec3, Vec4};
use aiden_ui::{
	ComputedStyle, Document, ElementExtension, ExtensionDesc, ExtensionId, Interest, NodeId,
	css::{
		self, Absolutize, Invalidation, Keyword, Length, Native, NativeValue, PResult, Parser,
		Property, PropertyDesc, Syntax, Value,
	},
	gfx::{Radii, Rect},
	paint, register_extension,
};

use crate::{bridge, grammar};

#[derive(Clone, Debug, PartialEq)]
struct Panel {
	closing: bool,
	anchor:  Length,
	width:   Length,
	seconds: f32,
}

impl fmt::Display for Panel {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"{} {} {} {}s",
			if self.closing { "close" } else { "open" },
			self.anchor,
			self.width,
			self.seconds
		)
	}
}

impl Native for Panel {
	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		cx.length(&mut self.anchor);
		cx.length(&mut self.width);
	}
}

fn parse(i: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(i) {
		return Ok(Value::Keyword(Keyword::None));
	}
	if i.try_parse(|i| i.expect_ident_matching("content")).is_ok() {
		return Ok(Value::Ident("content"));
	}
	let closing = i.try_parse(|i| i.expect_ident_matching("close")).is_ok();
	if !closing {
		i.expect_ident_matching("open")?;
	}
	Ok(Value::Native(NativeValue::new(Panel {
		closing,
		anchor: grammar::length(i)?,
		width: grammar::positive_length(i, true)?,
		seconds: grammar::time(i, false)?,
	})))
}

static ROLE: LazyLock<Property> = LazyLock::new(|| {
	css::register_property(PropertyDesc {
		name:         "-aiden-island",
		syntax:       Syntax::Native { parse, interpolate: None },
		initial:      "none",
		inherited:    false,
		animatable:   false,
		invalidation: Invalidation::Composite,
	})
});
static ID: LazyLock<ExtensionId> = LazyLock::new(|| {
	register_extension(ExtensionDesc {
		name:       "toolbar-island",
		properties: vec![*ROLE],
		paints:     None,
		transforms: Some(|s| !matches!(s.get(*ROLE), Value::Keyword(Keyword::None))),
		prepare:    None,
		finish:     None,
		create:     |_| Box::<Island>::default(),
	})
});

pub fn register() {
	LazyLock::force(&ID);
}

/// Viewport-space contacts of a single, visible surface.
pub struct Joint {
	pub panel_x: f32,
	pub dock_x:  f32,
	pub span:    f32,
	pub radius:  f32,
}

pub fn joint(doc: &Document, node: NodeId) -> Option<Joint> {
	let state = doc.extension::<Island>(*LazyLock::get(&ID)?)?;
	let live = state.live.filter(|v| v.node == node)?;
	let pose = live.pose;
	let span = pose.join.z.min(pose.body.z).max(0.0);
	// A long jump should pull the foot around, not draw a hairline from
	// one end of the toolbar to the other across a shallow gap.
	let gap = (live.target.seed.body.y - pose.body.y).max(0.0);
	let slack = (2.0 * gap + span * 0.25).max(1.0);
	let lead = pose.join.y - pose.join.x;
	Some(Joint {
		panel_x: pose.join.x,
		dock_x: pose.join.x + lead / (1.0 + lead.abs() / slack),
		span,
		radius: pose.radius(),
	})
}

pub fn revision(doc: &Document) -> u64 {
	LazyLock::get(&ID)
		.and_then(|&id| doc.extension::<Island>(id))
		.map_or(0, |s| s.revision)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Pose {
	// Horizontal center, bottom edge, width and height in viewport px.
	body: Vec4,
	// Panel-side contact, dock-side contact, contact width and corner radius.
	join: Vec4,
}

impl Pose {
	fn rect(self) -> Rect {
		Rect::new(
			self.body.x - self.body.z * 0.5,
			self.body.y - self.body.w,
			self.body.z,
			self.body.w,
		)
	}

	fn radius(self) -> f32 {
		self
			.join
			.w
			.max(0.0)
			.min(self.body.z.min(self.body.w).max(0.0) * 0.5)
	}
}

#[derive(Clone, Copy, Debug)]
struct Flight {
	start:    f64,
	duration: f32,
	from:     Pose,
	velocity: Pose,
	to:       Pose,
}

impl Flight {
	/// Finite ease with both endpoint velocities specified. The lower contact
	/// reaches the next tool before the upper one; the panel follows with its
	/// existing velocity, including when a third tool interrupts the journey.
	fn sample(self, now: f64) -> (Pose, Pose) {
		let ms = (now - self.start).max(0.0) as f32;
		if self.duration <= 0.0 || ms >= self.duration {
			return (self.to, Pose::default());
		}
		if ms == 0.0 {
			return (self.from, self.velocity);
		}
		let sample = |a: Vec4, b: Vec4, v: Vec4, d: f32| {
			let t = (ms / d).clamp(0.0, 1.0);
			let r = 1.0 - t;
			let r2 = r * r;
			let r3 = r2 * r;
			// 1-(1-t)^3(1+3t), and t(1-t)^3 for the incoming tangent.
			(
				b + (a - b) * (r3 * (1.0 + 3.0 * t)) + v * (d * t * r3),
				(b - a) * (12.0 * t * r2 / d) + v * (r2 * (1.0 - 4.0 * t)),
			)
		};
		let (body, bv) = sample(self.from.body, self.to.body, self.velocity.body, self.duration);
		let (mut join, mut jv) =
			sample(self.from.join, self.to.join, self.velocity.join, self.duration);
		let (lead, lv) =
			sample(self.from.join, self.to.join, self.velocity.join, self.duration * 0.68);
		join.y = lead.y;
		jv.y = lv.y;
		(Pose { body, join }, Pose { body: bv, join: jv })
	}
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
	layout:   Rect,
	base:     Vec2,
	pose:     Pose,
	seed:     Pose,
	closing:  bool,
	duration: f32,
}

impl Target {
	fn of(doc: &Document, node: NodeId) -> Option<Self> {
		if !doc.rendered(node) || !doc.is_attached(node) {
			return None;
		}
		let n = doc.node(node);
		let s = &n.style().computed;
		let spec = s.get(*ROLE).native::<Panel>()?;
		let dock = bridge::island_host(doc, node)?;
		let size = doc.box_size(node);
		// This extension is out of the document during flushed(), so this is
		// the authored transform, not the previous sample of our own motion.
		let m = paint::to_viewport(doc, node);
		let base = Vec2::new(m.x_axis.x, m.y_axis.y);
		if size.w <= 0.0
			|| size.h <= 0.0
			|| base.x <= 0.0
			|| base.y <= 0.0
			|| m.x_axis.y != 0.0
			|| m.y_axis.x != 0.0
		{
			return None;
		}
		let layout = Rect::new(m.w_axis.x, m.w_axis.y, size.w * base.x, size.h * base.y);
		let zoom = s.zoom() * base.y;
		if (layout.bottom() - dock.y).abs() > 25.0 * zoom
			|| layout.right() <= dock.x
			|| layout.x >= dock.right()
		{
			return None;
		}
		let c = s.length_context(size.w);
		let anchor = (layout.x + spec.anchor.resolve(&c) * base.x).clamp(dock.x, dock.right());
		let width = (spec.width.resolve(&c) * base.x).clamp(1.0, layout.w.max(1.0));
		// Keep the resting content inside the window even on a short display.
		let gap = (10.0 * zoom).min((dock.y - layout.h).max(0.0));
		let bottom = layout.bottom().min(dock.y - gap);
		let radius = paint::radii(s, size.w, size.h).round_equivalent().tl.x * base.x;
		let pose = Pose {
			body: Vec4::new(layout.center().x, bottom, layout.w, layout.h),
			join: Vec4::new(anchor, anchor, (1.5 * width).clamp(44.0 * zoom, 72.0 * zoom), radius),
		};
		let seed = Pose {
			body: Vec4::new(anchor, dock.y, width, 0.0),
			join: Vec4::new(anchor, anchor, width.min(34.0 * zoom), dock.h * 0.5),
		};
		Some(Self {
			layout,
			base,
			pose,
			seed,
			closing: spec.closing,
			duration: spec.seconds * 1000.0,
		})
	}
}

#[derive(Clone, Copy, PartialEq)]
struct Live {
	node:   NodeId,
	target: Target,
	pose:   Pose,
}

impl Live {
	fn scale(self) -> Vec2 {
		Vec2::new(self.pose.body.z / self.target.layout.w, self.pose.body.w / self.target.layout.h)
	}
}

/// One candidate per styled panel, including the palette while hidden. Rank
/// records an actual opening, not incidental restyles of an older surface.
struct Member {
	node:     NodeId,
	rank:     u64,
	open:     bool,
	eligible: bool,
}

#[derive(Default)]
struct Island {
	members:  SmallVec<[Member; 6]>,
	live:     Option<Live>,
	flight:   Option<Flight>,
	rank:     u64,
	revision: u64,
	dirty:    bool,
	moving:   bool,
	reduced:  bool,
}

fn hidden() -> Mat4 {
	Mat4::from_scale(Vec3::new(0.0, 0.0, 1.0))
}

impl Island {
	fn refresh(&mut self, doc: &mut Document) {
		let was = self.live;
		if self.dirty || self.reduced != doc.reduced_motion {
			self.dirty = false;
			self.reduced = doc.reduced_motion;
			let mut winner: Option<(u64, NodeId, Target)> = None;
			let mut closing = None;
			for member in &mut self.members {
				let target = Target::of(doc, member.node);
				let eligible = target.is_some();
				let open = target.is_some_and(|t| !t.closing);
				if eligible != member.eligible {
					doc.extension_transform_changed(member.node);
				}
				if open && !member.open {
					self.rank += 1;
					member.rank = self.rank;
				}
				member.eligible = eligible;
				member.open = open;
				if let Some(t) = target {
					if open && winner.is_none_or(|(r, ..)| r < member.rank) {
						winner = Some((member.rank, member.node, t));
					}
					if t.closing && was.is_some_and(|v| v.node == member.node) {
						closing = Some((member.node, t));
					}
				}
			}
			if let Some((node, target)) = winner.map(|(_, n, t)| (n, t)).or(closing) {
				let destination = if target.closing {
					target.seed
				} else {
					target.pose
				};
				if was.is_none_or(|l| l.node != node || l.target != target)
					|| (self.reduced && self.moving)
				{
					let (pose, velocity) = self
						.flight
						.map_or_else(|| (target.seed, Pose::default()), |f| f.sample(doc.now));
					self.flight = Some(Flight {
						start: doc.now,
						duration: if self.reduced { 0.0 } else { target.duration },
						from: pose,
						velocity,
						to: destination,
					});
					self.live = Some(Live { node, target, pose });
				}
			} else {
				self.live = None;
				self.flight = None;
			}
		}
		self.moving = false;
		if let (Some(l), Some(f)) = (&mut self.live, self.flight) {
			l.pose = f.sample(doc.now).0;
			self.moving = doc.now < f.start + f64::from(f.duration);
		}
		if was != self.live {
			self.revision = self.revision.wrapping_add(1);
			if let Some(old) = was
				&& self.live.is_none_or(|v| v.node != old.node)
				&& doc.contains(old.node)
			{
				invalidate(doc, old.node);
			}
			if let Some(l) = self.live {
				// Translation alone reuses the panel raster and the children's
				// local transforms. A resize changes the corners and their pivots.
				if was.is_some_and(|old| {
					old.node == l.node
						&& old.target.base == l.target.base
						&& old.scale() == l.scale()
						&& old.pose.radius() == l.pose.radius()
				}) {
					doc.extension_transform_changed(l.node);
				} else {
					invalidate(doc, l.node);
				}
			}
		}
		if self.moving {
			doc.wake_at(doc.now + 1000.0 / 120.0);
		}
	}
}

fn invalidate(doc: &mut Document, node: NodeId) {
	doc.extension_transform_changed(node);
	doc.mark_repaint(node); // corrected corners and counter-transformed children in retained fragments
	for i in 0..doc.children(node).len() {
		let child = doc.children(node)[i];
		if matches!(doc.node(child).style().computed.get(*ROLE), Value::Ident("content")) {
			doc.extension_transform_changed(child);
		}
	}
}

impl ElementExtension for Island {
	fn style_changed(&mut self, _: &mut Document, node: NodeId, style: &ComputedStyle) -> Interest {
		let is_panel = style.get(*ROLE).native::<Panel>().is_some();
		if is_panel {
			if !self.members.iter().any(|m| m.node == node) {
				self
					.members
					.push(Member { node, rank: 0, open: false, eligible: false });
			}
			self.dirty = true;
			Interest::Track
		} else {
			if let Some(i) = self.members.iter().position(|m| m.node == node) {
				self.members.remove(i);
				self.dirty = true;
			}
			Interest::Ignore
		}
	}

	fn removed(&mut self, _: &mut Document, node: NodeId) {
		if let Some(i) = self.members.iter().position(|m| m.node == node) {
			self.members.remove(i);
			self.dirty = true;
		}
	}

	fn laid_out(&mut self, _: &mut Document) {
		self.dirty = true;
	}

	#[expect(
		clippy::suspicious_operation_groupings,
		reason = "`reduced` caches `doc.reduced_motion`; the names differ on purpose"
	)]
	fn flushed(&mut self, doc: &mut Document) {
		if self.dirty || self.moving || self.reduced != doc.reduced_motion {
			self.refresh(doc);
		}
	}

	fn active(&self, _: &Document) -> bool {
		self.moving
	}

	fn seek(&mut self, doc: &mut Document, ms: f64) {
		if let Some(f) = &mut self.flight
			&& ms.is_finite()
		{
			f.start = doc.now - ms.max(0.0);
			self.refresh(doc);
		}
	}

	fn transform(&self, doc: &Document, node: NodeId, _: Vec2) -> Option<Mat4> {
		if matches!(doc.node(node).style().computed.get(*ROLE), Value::Ident("content")) {
			let l = self.live.filter(|v| doc.parent(node) == Some(v.node))?;
			let s = l.scale();
			if s == Vec2::ONE {
				return None;
			}
			if l.pose.body.w < 8.0 || l.pose.body.z < 8.0 {
				return Some(hidden());
			}
			let inverse = Vec2::ONE / s;
			// Pin the incoming layout to the moving leading corner: a taller
			// or wider successor must not crop the top of its own title.
			let delta = doc.offset_in(node, l.node) * (inverse - Vec2::ONE);
			return Some(
				Mat4::from_translation(delta.extend(0.0)) * Mat4::from_scale(inverse.extend(1.0)),
			);
		}
		let Some(l) = self.live.filter(|v| v.node == node) else {
			return self
				.members
				.iter()
				.any(|m| m.node == node && m.eligible)
				.then(hidden);
		};
		let s = l.scale();
		if s.x <= 0.0001 || s.y <= 0.0001 {
			return Some(hidden());
		}
		let delta = (l.pose.rect().origin() - l.target.layout.origin()) / l.target.base;
		Some(Mat4::from_translation(delta.extend(0.0)) * Mat4::from_scale(s.extend(1.0)))
	}

	fn local_radii(&self, _: &Document, node: NodeId) -> Option<Radii> {
		let l = self.live.filter(|v| v.node == node)?;
		let scale = l.scale() * l.target.base;
		if scale.x <= 0.0001 || scale.y <= 0.0001 {
			return None;
		}
		let r = Vec2::splat(l.pose.radius()) / scale;
		Some(Radii { tl: r, tr: r, br: r, bl: r, exponent: 2.0 })
	}
}
