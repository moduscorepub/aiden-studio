//! Hover aim: the safe triangle (menu aim) of hover-revealed UI.
//!
//! Hover often reveals something the pointer then goes to — a × beside a
//! pill, a submenu, a tray over a bar, a hover card — and the way there
//! leaves what is hovered first: across a gap, or over other elements on a
//! diagonal. Hover holds where it was while the pointer travels inside the
//! triangle from where it left to the target's far corners and keeps
//! closing in: the elements on the way get no `:hover`, `PointerEnter` or
//! `PointerMove` (those go to the held element), so what the hover revealed
//! stays and a submenu does not switch. The hold lets go when the pointer
//! arrives (hover moves onto the target), comes back, turns out of the
//! triangle, or makes no headway for
//! [`InputTuning::aim_ms`](crate::InputTuning::aim_ms) (its frame is a
//! timer: [`super::InputState::aim_due`]). A press or the pointer leaving the
//! window ends it.
//!
//! An element is a target while it takes the pointer (laid out, visible,
//! not `pointer-events: none` or `inert`, not behind a modal layer) and its
//! host is on the hovered chain the pointer leaves. Content beside or inside
//! what reveals it declares `-aiden-aim: auto`, and its host is its parent
//! element: the × whose sibling's hover shows it, the submenu inside its
//! menu, the tray inside its bar. An overlay drawn away from what reveals it
//! (a hover card, a flyout) is linked to its host by the view that shows it
//! ([`Document::set_aim_host`]).
//!
//! ```css
//! .pill:hover + .close, .close:hover { opacity: 1; pointer-events: auto; }
//! .close { -aiden-aim: auto; opacity: 0; pointer-events: none; }
//! ```

use crate::{
	Document, NodeId,
	css::{Keyword, Property},
	gfx::{Rect, Vec2},
	paint,
};

/// How far (CSS px) the triangle's apex sits behind where the pointer left,
/// so a first step that wobbles sideways still counts as heading there.
const SLACK: f32 = 4.0;

/// Hover held on an element while the pointer heads for a target.
#[derive(Clone, Copy, Debug)]
pub(super) struct Aim {
	/// The hovered element hover stays on.
	held:           NodeId,
	/// Where the pointer heads.
	target:         NodeId,
	/// The triangle's apex: where the pointer left, [`SLACK`] behind.
	apex:           Vec2,
	/// The pointer's nearest approach to the target so far (CSS px).
	near:           f32,
	/// Document time the hold lets go unless the pointer closes in.
	pub(super) due: f64,
}

/// The element the pointer at `pos` hovers when the hit test found `hit`:
/// `hit`, or the held element while the pointer heads for a target. `from`
/// is where the move started (`None` for a still pointer, which starts no
/// hold).
pub(super) fn steer(
	doc: &mut Document,
	hit: Option<NodeId>,
	from: Option<Vec2>,
	pos: Vec2,
) -> Option<NodeId> {
	let aim = match doc.input.aim {
		Some(aim) => follow(doc, aim, hit, pos),
		None => from.and_then(|from| start(doc, hit, from, pos)),
	};
	doc.input.aim = aim;
	aim.map_or(hit, |aim| Some(aim.held))
}

/// The hold after the pointer moved to `pos` over `hit`; `None` once it
/// lets go.
fn follow(doc: &Document, aim: Aim, hit: Option<NodeId>, pos: Vec2) -> Option<Aim> {
	if doc.now >= aim.due || !doc.contains(aim.held) || !doc.is_attached(aim.held) {
		return None;
	}
	// Arrived, or back over the held element.
	if hit.is_some_and(|h| {
		doc.inclusive_ancestors(h)
			.any(|n| n == aim.target || n == aim.held)
	}) {
		return None;
	}
	let rect = target_rect(doc, aim.target)?;
	if !within(aim.apex, rect, pos) {
		return None;
	}
	let near = distance(rect, pos);
	Some(if near < aim.near {
		Aim { near, due: doc.now + doc.host.tuning.aim_ms, ..aim }
	} else {
		aim
	})
}

/// A hold for the pointer moving from `from` to `pos`, off the hovered
/// element onto `hit` (or nothing), toward a target of the hovered chain:
/// the nearest one it heads for. A linked target whose host the pointer
/// stays inside starts none.
fn start(doc: &Document, hit: Option<NodeId>, from: Vec2, pos: Vec2) -> Option<Aim> {
	let held = doc.input.hovered.filter(|&h| doc.contains(h))?;
	if hit.is_some_and(|h| doc.inclusive_ancestors(h).any(|n| n == held)) {
		// Deeper into it: nothing leaves.
		return None;
	}
	let chain = &doc.input.hover_chain;
	let declared = chain
		.iter()
		.flat_map(|&host| doc.children(host))
		.copied()
		.filter(|&n| {
			doc.node(n)
				.style
				.computed
				.is(Property::AidenAim, Keyword::Auto)
		});
	// A linked overlay's host is what reveals it: while the pointer stays
	// inside the host, hover keeps it revealed and nothing needs holding
	// (a nested element under the pointer may reveal its own).
	let linked = doc
		.input
		.aim_links
		.iter()
		.filter(|&&(_, host)| {
			chain.contains(&host)
				&& !hit.is_some_and(|h| doc.inclusive_ancestors(h).any(|n| n == host))
		})
		.map(|&(target, _)| target);
	let mut best: Option<Aim> = None;
	for target in declared.chain(linked) {
		// Leaving the target itself, or arriving at it already.
		let inside = |n: NodeId| doc.inclusive_ancestors(n).any(|a| a == target);
		if inside(held) || hit.is_some_and(inside) {
			continue;
		}
		let Some(rect) = target_rect(doc, target) else {
			continue;
		};
		let near = distance(rect, pos);
		if near >= distance(rect, from) || best.is_some_and(|b| b.near <= near) {
			continue;
		}
		let apex = from - (rect.center() - from).normalize_or_zero() * SLACK;
		if within(apex, rect, pos) {
			best = Some(Aim { held, target, apex, near, due: doc.now + doc.host.tuning.aim_ms });
		}
	}
	best
}

/// `target`'s border box in viewport px, while it takes the pointer.
fn target_rect(doc: &Document, target: NodeId) -> Option<Rect> {
	if !doc.contains(target) || !doc.layer_allows(target) || !paint::takes_pointer(doc, target) {
		return None;
	}
	Some(paint::client_rect(doc, target)).filter(|r| !r.is_empty())
}

/// Whether `p` lies in the convex hull of `apex` and `rect`: inside `rect`,
/// or in the triangle from `apex` to one of its edges.
fn within(apex: Vec2, rect: Rect, p: Vec2) -> bool {
	let [a, b, c, d] = rect.corners();
	rect.contains_inclusive(p)
		|| [(a, b), (b, c), (c, d), (d, a)]
			.into_iter()
			.any(|(u, v)| in_triangle(apex, u, v, p))
}

/// Whether `p` lies in triangle `a b c`, edges included.
fn in_triangle(a: Vec2, b: Vec2, c: Vec2, p: Vec2) -> bool {
	let sides = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
	!(sides.iter().any(|&s| s < 0.0) && sides.iter().any(|&s| s > 0.0))
}

/// How far `p` is from `rect` (0 inside).
fn distance(rect: Rect, p: Vec2) -> f32 {
	p.distance(p.clamp(rect.origin(), rect.max()))
}

impl Document {
	/// Links overlay `target` to `host`, the element whose hover revealed it
	/// (`None` unlinks): while the pointer heads from `host` to `target`,
	/// hover holds on `host` (the safe triangle, or menu aim), so crossing
	/// the gap or other elements on the way keeps it open. For overlays
	/// drawn away from what reveals them (hover cards, flyouts); content
	/// beside its host declares `-aiden-aim: auto` instead. Links of
	/// removed nodes drop on the next call.
	pub fn set_aim_host(&mut self, target: NodeId, host: Option<NodeId>) {
		let mut links = std::mem::take(&mut self.input.aim_links);
		links.retain(|&(t, h)| t != target && self.contains(t) && self.contains(h));
		links.extend(host.map(|host| (target, host)));
		self.input.aim_links = links;
	}
}
