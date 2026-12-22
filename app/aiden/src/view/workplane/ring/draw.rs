//! What a ring draws on the plane, under every card (`view.world`, plane
//! px): the two rails its cards ride, a bead on each rail for each card,
//! brighter toward the front, and the threads from each subagent's row in
//! its sheet's transcript to its card's edge, drawn on as it comes and
//! pulsing while it runs (the agent canvas page's `drawRails`, `drawBeads`
//! and `drawThreads`). And the ghost of a row flying along a new thread, in
//! the layer above the cards.

use aiden_kit::motion::{
	Keyframe,
	ring::{self as kit, DEG, Geom, smooth},
	timing,
};
use aiden_math::{Size, Vec2};
use aiden_ui::{
	Document, NodeId, SvgElement, Tag,
	anim::Fill,
	css::{Keyword, Length, Property, TimingFunction, Transform, Value},
};

/// Segments per rail (`RAIL_N`).
const RAIL_N: u32 = 72;
/// Easing of the ghost's flight.
const GHOST_EASE: TimingFunction = TimingFunction::CubicBezier(0.45, 0.0, 0.25, 1.0);
/// How long the ghost flies (ms).
const GHOST_MS: f64 = 1150.0;
/// How long after its card comes a thread starts drawing on (ms).
const THREAD_DELAY: f64 = 120.0;
/// How long a thread takes to draw on (ms).
const THREAD_MS: f64 = 900.0;

/// The SVG a ring draws into `view.world`.
#[derive(Debug)]
pub(super) struct Draw {
	/// `svg.wp-ring-draw`.
	svg:   NodeId,
	/// `g.wp-rails`: the rails and beads (fades in once mounted).
	rails: NodeId,
	/// The rails' segments, both sides.
	lines: Vec<NodeId>,
	/// The sheet's center and size the rails were drawn for.
	drawn: Option<(Vec2, Size)>,
	/// Each card's two beads: `None` for the sheet's own.
	beads: Vec<(Option<String>, [NodeId; 2])>,
	/// Each subagent's thread.
	links: Vec<Link>,
}

/// A thread from a subagent's row to its card.
#[derive(Debug)]
struct Link {
	/// The subagent.
	agent: String,
	/// `g.wp-link`.
	g:     NodeId,
	/// Its `linearGradient`, along the thread.
	grad:  NodeId,
	/// `path.glow`, `path.core` and `path.pulse`.
	paths: [NodeId; 3],
	/// `circle.halo` and `circle.end` at the card's edge.
	ends:  [NodeId; 2],
	/// What was written last: path, draw-on progress, opacity, shown,
	/// end dot on, pulse on.
	cache: (String, f64, f64, bool, bool, bool),
}

/// Where one thread runs and how it shows ([`Draw::link`]).
pub(super) struct Thread {
	/// Its start on the sheet (plane px): the row's edge facing the card.
	pub from: Vec2,
	/// Its end: the card's edge (plane px).
	pub to:   Vec2,
	/// The card's side of the sheet: 1 right, -1 left.
	pub side: f32,
	/// The card's distance from the front in slots.
	pub d:    f64,
	/// How visible it is (0 to 1).
	pub vis:  f64,
	/// How far it drew on (0 to 1).
	pub prog: f64,
	/// Its subagent runs: the pulse flows.
	pub live: bool,
}

/// `tag.class` created in `parent`.
fn el(ui: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let n = ui.create(tag);
	if !class.is_empty() {
		ui.add_class(n, class);
	}
	ui.append(parent, n);
	n
}

/// `v` to a tenth, as SVG takes it.
fn tenth(v: f32) -> String {
	format!("{v:.1}")
}

impl Draw {
	/// Mounts a ring's drawing into `world`; its rails fade in.
	pub fn mount(ui: &mut Document, world: NodeId) -> Self {
		let svg = el(ui, world, Tag::Svg, "wp-ring-draw");
		ui.set_attr(svg, "aria-hidden", "true");
		let rails = el(ui, svg, Tag::SvgElement(SvgElement::G), "wp-rails");
		Self { svg, rails, lines: Vec::new(), drawn: None, beads: Vec::new(), links: Vec::new() }
	}

	/// Takes it off the plane.
	pub fn remove(&self, ui: &mut Document) {
		if ui.contains(self.svg) {
			ui.remove(self.svg);
		}
	}

	/// Shows its rails (they fade in once they show).
	pub fn show(&self, ui: &mut Document) {
		ui.add_class(self.rails, "on");
	}

	/// Draws the two rails of `ring` about a sheet centered on `at` of
	/// `size` (`drawRails`): [`RAIL_N`] segments a side around the ring,
	/// fading with depth; only when the sheet moved or changed size.
	pub fn rails(&mut self, ui: &mut Document, ring: &kit::Ring, at: Vec2, size: Size) {
		if self.drawn == Some((at, size)) {
			return;
		}
		self.drawn = Some((at, size));
		if self.lines.is_empty() {
			for _ in 0..RAIL_N * 2 {
				let l = el(ui, self.rails, Tag::SvgElement(SvgElement::Line), "");
				self.lines.push(l);
			}
		}
		let mut lines = self.lines.iter();
		let n = f64::from(RAIL_N);
		for side in [-1.0, 1.0] {
			let mut prev: Option<Vec2> = None;
			for i in 0..=RAIL_N {
				let a = -180.0 + f64::from(i) * 360.0 / n;
				let g = ring.geom(a);
				let p = at + point(kit::proj3(side * ring.rail, g.y, g.z, None));
				if let Some(q) = prev
					&& let Some(&l) = lines.next()
				{
					let depth = f64::midpoint(((a - 180.0 / n) * DEG).cos(), 1.0);
					ui.set_attr(l, "x1", tenth(q.x));
					ui.set_attr(l, "y1", tenth(q.y));
					ui.set_attr(l, "x2", tenth(p.x));
					ui.set_attr(l, "y2", tenth(p.y));
					ui.set_attr(l, "stroke-opacity", format!("{:.3}", 0.05 + 0.38 * depth.powf(1.8)));
				}
				prev = Some(p);
			}
		}
	}

	/// Draws card `key`'s two beads on the rails of `ring` about a sheet
	/// centered on `at` (`drawBeads`): where the card rides (`g`), brighter
	/// the nearer its angle `alpha` is to the front, faded in with its
	/// arrival `appear`.
	pub fn bead(
		&mut self,
		ui: &mut Document,
		key: Option<&str>,
		ring: &kit::Ring,
		at: Vec2,
		(g, alpha, appear): (&Geom, f64, f64),
	) {
		let b = if let Some(&(_, b)) = self.beads.iter().find(|(k, _)| k.as_deref() == key) {
			b
		} else {
			let rails = self.rails;
			let b = [(); 2].map(|()| {
				let n = el(ui, rails, Tag::SvgElement(SvgElement::Circle), "bead");
				ui.set_attr(n, "r", "2.4");
				n
			});
			self.beads.push((key.map(str::to_owned), b));
			b
		};
		let o =
			appear.clamp(0.0, 1.0) * (0.12 + 0.6 * f64::midpoint((alpha * DEG).cos(), 1.0).powf(1.5));
		for (side, n) in [-1.0, 1.0].into_iter().zip(b) {
			let p = at + point(kit::proj3(side * ring.rail, g.y, g.z, None));
			ui.set_attr(n, "cx", tenth(p.x));
			ui.set_attr(n, "cy", tenth(p.y));
			ui.set_attr(n, "fill-opacity", format!("{o:.3}"));
		}
	}

	/// Draws subagent `agent`'s thread as `t` says (`drawThreads`), or
	/// hides it (`None`).
	pub fn link(&mut self, ui: &mut Document, pane: u64, agent: &str, t: Option<&Thread>) {
		let at = match self.links.iter().position(|l| l.agent == agent) {
			Some(at) => at,
			None if t.is_none() => return,
			None => {
				let link = Link::mount(ui, self.svg, pane, agent, self.links.len());
				self.links.push(link);
				self.links.len() - 1
			},
		};
		let link = &mut self.links[at];
		let Some(t) = t.filter(|t| t.vis >= 0.01) else {
			if link.cache.3 {
				ui.style(link.g).set(Property::Display, Keyword::None);
				link.cache.3 = false;
			}
			return;
		};
		if !link.cache.3 {
			ui.style(link.g).clear(Property::Display);
			link.cache.3 = true;
		}
		link.draw(ui, t);
	}

	/// Takes away the beads and thread of every subagent `keep` does not
	/// hold.
	pub fn retain(&mut self, ui: &mut Document, keep: impl Fn(&str) -> bool) {
		self.beads.retain(|(key, b)| {
			let kept = key.as_deref().is_none_or(&keep);
			if !kept {
				for n in b {
					ui.remove(*n);
				}
			}
			kept
		});
		self.links.retain(|l| {
			let kept = keep(&l.agent);
			if !kept {
				ui.remove(l.g);
			}
			kept
		});
	}
}

impl Link {
	/// Builds a thread's SVG in `svg`: `g.wp-link > defs >
	/// linearGradient` (stops `.tg0`, `.tg1`), `path.glow`, `path.core`
	/// stroked with the gradient, `path.pulse`, `circle.halo`, `circle.end`.
	fn mount(ui: &mut Document, svg: NodeId, pane: u64, agent: &str, nth: usize) -> Self {
		let g = el(ui, svg, Tag::SvgElement(SvgElement::G), "wp-link");
		let defs = el(ui, g, Tag::SvgElement(SvgElement::Defs), "");
		let grad = el(ui, defs, Tag::SvgElement(SvgElement::LinearGradient), "");
		let id = format!("wp-tg-{pane}-{nth}");
		ui.set_attr(grad, "id", id.clone());
		ui.set_attr(grad, "gradientUnits", "userSpaceOnUse");
		for (offset, class) in [("0", "tg0"), ("1", "tg1")] {
			let stop = el(ui, grad, Tag::SvgElement(SvgElement::Stop), class);
			ui.set_attr(stop, "offset", offset);
		}
		let paths = ["glow", "core", "pulse"].map(|class| {
			let p = el(ui, g, Tag::SvgElement(SvgElement::Path), class);
			ui.set_attr(p, "pathLength", "1");
			p
		});
		ui.set_attr(paths[1], "stroke", format!("url(#{id})"));
		let ends = [("halo", "7"), ("end", "2.6")].map(|(class, r)| {
			let c = el(ui, g, Tag::SvgElement(SvgElement::Circle), class);
			ui.set_attr(c, "r", r);
			ui.style(c).set(Property::Opacity, 0.0);
			c
		});
		Self {
			agent: agent.to_owned(),
			g,
			grad,
			paths,
			ends,
			cache: (String::new(), -1.0, -1.0, true, false, false),
		}
	}

	/// Writes what changed of thread `t`.
	fn draw(&mut self, ui: &mut Document, t: &Thread) {
		let (from, to) = (t.from, t.to);
		let dy = to.y - from.y;
		#[expect(clippy::cast_possible_truncation, reason = "px")]
		let bulge = t.side * (40.0 + (dy.abs() * 0.16).min(70.0) + (t.d * 10.0) as f32);
		let d = format!(
			"M{:.1},{:.1} C{:.1},{:.1} {:.1},{:.1} {:.1},{:.1}",
			from.x,
			from.y,
			from.x + bulge,
			from.y + dy * 0.06,
			to.x + bulge * 1.25,
			to.y,
			to.x,
			to.y,
		);
		if self.cache.0 != d {
			for p in self.paths {
				ui.set_attr(p, "d", d.clone());
			}
			for (name, v) in [("x1", from.x), ("y1", from.y), ("x2", to.x), ("y2", to.y)] {
				ui.set_attr(self.grad, name, tenth(v));
			}
			for c in self.ends {
				ui.set_attr(c, "cx", tenth(to.x));
				ui.set_attr(c, "cy", tenth(to.y));
			}
			self.cache.0 = d;
		}
		let prog = (t.prog * 1000.0).round() / 1000.0;
		if self.cache.1 != prog {
			self.cache.1 = prog;
			#[expect(clippy::cast_possible_truncation, reason = "a fraction")]
			let dash = Value::Dashes([Length::Px(prog as f32), Length::Px(1.0)].into());
			for p in &self.paths[..2] {
				ui.style(*p).set(Property::StrokeDasharray, dash.clone());
			}
		}
		let op = (t.vis * (1.15 - t.d * 0.22).clamp(0.35, 1.0) * 1000.0).round() / 1000.0;
		if self.cache.2 != op {
			self.cache.2 = op;
			ui.style(self.g).set(Property::Opacity, op);
		}
		let end_on = prog >= 0.999;
		if self.cache.4 != end_on {
			self.cache.4 = end_on;
			for c in self.ends {
				ui.style(c)
					.set(Property::Opacity, if end_on { 1.0 } else { 0.0 });
			}
		}
		let pulse = end_on && t.live;
		if self.cache.5 != pulse {
			self.cache.5 = pulse;
			ui.toggle_class(self.paths[2], "on", pulse);
		}
	}
}

/// How far a thread made `born` ms of app time ago at `now` drew on.
pub(super) fn progress(now: f64, born: f64) -> f64 {
	smooth(((now - born - THREAD_DELAY) / THREAD_MS).clamp(0.0, 1.0))
}

/// A projected point as plane px.
#[expect(clippy::cast_possible_truncation, reason = "plane px")]
pub(super) const fn point(p: kit::Projected) -> Vec2 {
	Vec2::new(p.x as f32, p.y as f32)
}

/// Flies a ghost of a subagent's row from `from` (its box in `over`'s px)
/// to its card's center `to` (`over`'s px), turned and scaled as the card
/// sits (`g`, seen at zoom `k`), then takes it away (`spawn`'s ghost).
pub(super) fn ghost(
	ui: &mut Document,
	over: NodeId,
	(name, task): (&str, &str),
	from: aiden_math::Rect,
	to: Vec2,
	g: &Geom,
	k: f32,
) {
	let ghost = el(ui, over, Tag::Div, "wp-ghost");
	el(ui, ghost, Tag::I, "dot");
	let n = el(ui, ghost, Tag::Span, "name");
	ui.append_text(n, name);
	let t = el(ui, ghost, Tag::Span, "task");
	ui.append_text(t, task);
	ui.style(ghost)
		.set(Property::Left, Length::Px(from.x))
		.set(Property::Top, Length::Px(from.y))
		.set(Property::Width, Length::Px(from.w))
		.set(Property::Height, Length::Px(from.h));
	let (dx, dy) = (to.x - (from.x + from.w / 2.0), to.y - (from.y + from.h / 2.0));
	let up = if dy < 0.0 { 1.0 } else { -1.0 };
	let (mx, my) = (dx * 0.35 + up * 90.0, dy * 0.45);
	#[expect(clippy::cast_possible_truncation, reason = "a scale")]
	let s = g.s as f32 * k;
	let tf = |x: f32, y: f32, z: f32, rx: f64, s: f32| {
		[
			Transform::perspective(900.0),
			Transform::translate3d(x, y, z),
			Transform::rotate_x(rx as f32),
			Transform::scale(s),
		]
	};
	let kf = vec![
		Keyframe::new()
			.at(0.0)
			.set(Property::Transform, tf(0.0, 0.0, 0.0, 0.0, 1.0))
			.set(Property::Opacity, 1.0_f32),
		Keyframe::new()
			.at(0.18)
			.set(Property::Transform, tf(0.0, -6.0 * up, 70.0, -14.0 * f64::from(up), 1.02))
			.set(Property::Opacity, 1.0_f32),
		Keyframe::new()
			.at(0.55)
			.set(Property::Transform, tf(mx, my, -40.0, g.tilt * 0.6, f32::midpoint(1.0, s)))
			.set(Property::Opacity, 0.96_f32),
		Keyframe::new().at(0.8).set(Property::Opacity, 0.7_f32),
		Keyframe::new()
			.at(1.0)
			.set(Property::Transform, tf(dx, dy, -160.0, g.tilt, (s * 0.9).max(0.3)))
			.set(Property::Opacity, 0.0_f32),
	];
	let anim = ui.animate(ghost, kf, timing(GHOST_MS, GHOST_EASE, Fill::None));
	ui.on_finish(anim, move |doc| {
		if doc.contains(ghost) {
			doc.remove(ghost);
		}
	});
}
