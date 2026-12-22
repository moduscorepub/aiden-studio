//! CSS Scroll Snap 1: snap positions of a scroll container
//! (`scroll-snap-type`) from its snap areas (`scroll-snap-align`,
//! `scroll-snap-stop`), the choice of a snap position for a scroll's landing
//! offset, and settling onto it after a user scroll ends.
//!
//! Like Chrome, each axis is snapped independently; `block` / `inline` map to
//! y / x (horizontal writing mode). Snap positions come from the areas' layout
//! border boxes (transforms and `scroll-margin` are not applied).

use smallvec::SmallVec;

use super::{
	scroll::programmatic_scroller,
	smooth::{self, Curve},
};
use crate::{
	Document, NodeId,
	css::{Keyword, Property, Value},
	gfx,
};

/// Discrete mouse-wheel ticks carry no end phase: a scroll made of them ends
/// after this long without another tick (ms of frames). Chrome ends a
/// non-phased wheel scroll after a similar idle.
pub(super) const WHEEL_IDLE_MS: f64 = 200.0;

/// After the fingers lift, how long to wait for momentum to begin before the
/// gesture counts as ended (ms of frames; Chrome's `MouseWheelPhaseHandler`
/// `max_time_between_phase_ended_and_momentum_phase_began_`).
pub(super) const MOMENTUM_WAIT_MS: f64 = 100.0;

/// `proximity` snaps only when the landing offset is within this fraction of
/// the scrollport size of a snap position (Blink `kProximityRatio`).
const PROXIMITY_RATIO: f32 = 1.0 / 3.0;

/// A container's `scroll-snap-type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SnapType {
	/// Whether the x / y axis snaps.
	axes:      [bool; 2],
	/// `mandatory` (else `proximity`).
	mandatory: bool,
}

/// `node`'s computed `scroll-snap-type`, unless `none`.
fn snap_type(doc: &Document, node: NodeId) -> Option<SnapType> {
	let Value::Keywords(ks) = doc.node(node).style.computed.get(Property::ScrollSnapType) else {
		return None;
	};
	let axes = match ks.first()? {
		Keyword::X | Keyword::Inline => [true, false],
		Keyword::Y | Keyword::Block => [false, true],
		Keyword::Both => [true, true],
		_ => return None,
	};
	Some(SnapType { axes, mandatory: ks.get(1) == Some(&Keyword::Mandatory) })
}

/// `scroll-snap-align` of `node` per physical axis `[x, y]`.
fn snap_align(doc: &Document, node: NodeId) -> [Keyword; 2] {
	match doc.node(node).style.computed.get(Property::ScrollSnapAlign) {
		// `[block, inline]`: inline is x, block is y.
		Value::Keywords(ks) => {
			let block = ks.first().copied().unwrap_or(Keyword::None);
			[ks.get(1).copied().unwrap_or(block), block]
		},
		Value::Keyword(k) => [*k; 2],
		_ => [Keyword::None; 2],
	}
}

/// A snap position on one axis: the offset and whether its area has
/// `scroll-snap-stop: always`.
type Position = (f32, bool);

/// Snap positions of `container` per axis `[x, y]` for the axes in `axes`,
/// clamped to the scrollable extent. Snap areas are descendants whose nearest
/// scroll container is `container`, aligned in the scrollport inset by
/// `scroll-padding`.
fn positions(doc: &Document, container: NodeId, axes: [bool; 2]) -> [SmallVec<[Position; 16]>; 2] {
	let n = doc.node(container);
	let border = n.layout.border;
	let client = doc.client_size(container);
	let style = &n.style.computed;
	// Snapport `[start, end]` per axis in visible padding-box coordinates.
	let port = [
		[
			style.px(Property::ScrollPaddingLeft, client.w),
			client.w - style.px(Property::ScrollPaddingRight, client.w),
		],
		[
			style.px(Property::ScrollPaddingTop, client.h),
			client.h - style.px(Property::ScrollPaddingBottom, client.h),
		],
	];
	let max = doc.max_scroll(container);
	let mut out: [SmallVec<[Position; 16]>; 2] = Default::default();
	let mut stack: SmallVec<[NodeId; 32]> = doc.children(container).iter().rev().copied().collect();
	while let Some(node) = stack.pop() {
		let el = doc.node(node);
		if el.is_text() {
			continue;
		}
		if el.layout.has_box {
			let align = snap_align(doc, node);
			if align.iter().any(|&a| a != Keyword::None) {
				// Border box in the container's scrolled content (padding-box
				// origin at offset 0).
				let offset = doc.offset_in(node, container);
				let start = gfx::Vec2::new(offset.x - border.left, offset.y - border.top);
				let size = doc.box_size(node);
				let size = gfx::Vec2::from(size);
				let always =
					el.style.computed.keyword(Property::ScrollSnapStop) == Some(Keyword::Always);
				for axis in 0..2 {
					let [view_start, view_end] = port[axis];
					let (a0, a1) = (start[axis], start[axis] + size[axis]);
					let at = match align[axis] {
						Keyword::Start => a0 - view_start,
						Keyword::End => a1 - view_end,
						Keyword::Center => f32::midpoint(a0, a1) - f32::midpoint(view_start, view_end),
						_ => continue,
					};
					if axes[axis] {
						out[axis].push((at.clamp(0.0, max[axis]), always));
					}
				}
			}
			if programmatic_scroller(doc, node) {
				// Its descendants snap in it, not here.
				continue;
			}
		}
		stack.extend(doc.children(node).iter().rev().copied());
	}
	out
}

/// A position counts as ahead of an offset when it lies more than this far
/// (px) past it in the direction of travel (so the position the scroll
/// starts on is not "ahead").
const AHEAD_EPSILON: f32 = 0.5;

/// How a snap position is chosen (after Chrome's `SnapSelectionStrategy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Strategy {
	/// Programmatic scrolls: the position closest to the landing offset;
	/// `scroll-snap-stop` does not apply.
	EndPosition,
	/// A user scroll without momentum: the closest position, but not past a
	/// `scroll-snap-stop: always` area.
	End,
	/// A fling (`CreateForEndAndDirection`): like [`Strategy::End`] but
	/// preferring positions ahead of the start in the direction of travel.
	EndAndDirection,
}

/// Whether `at` lies ahead of `from` in the direction of `dir`.
fn ahead(at: f32, from: f32, dir: f32) -> bool {
	dir != 0.0 && (at - from) * dir.signum() > AHEAD_EPSILON
}

/// The position closest to `to` among those `keep` accepts.
fn closest(positions: &[Position], to: f32, keep: impl Fn(f32) -> bool) -> Option<f32> {
	positions
		.iter()
		.map(|&(at, _)| at)
		.filter(|&at| keep(at))
		.min_by(|a, b| (a - to).abs().total_cmp(&(b - to).abs()))
}

/// The first `scroll-snap-stop: always` position a scroll from `from` to
/// `end` would pass (both ends excluded).
fn first_stop(positions: &[Position], from: f32, end: f32) -> Option<f32> {
	let dir = end - from;
	positions
		.iter()
		.filter(|&&(at, always)| always && ahead(at, from, dir) && (end - at) * dir > 0.0)
		.map(|&(at, _)| at)
		.min_by(|a, b| (a - from).abs().total_cmp(&(b - from).abs()))
}

/// The snap position for a scroll on one axis that started at `start` and
/// would land at `landing`, per `strategy`, within `range` of the landing
/// when set (`proximity`). A passed `always` position wins regardless of
/// `range`.
fn pick(
	positions: &[Position],
	start: f32,
	landing: f32,
	range: Option<f32>,
	strategy: Strategy,
) -> Option<f32> {
	let dir = landing - start;
	let preferred = (strategy == Strategy::EndAndDirection)
		.then(|| closest(positions, landing, |at| ahead(at, start, dir)))
		.flatten();
	let chosen = preferred
		.or_else(|| closest(positions, landing, |_| true))
		.filter(|at| range.is_none_or(|r| (at - landing).abs() <= r));
	if strategy == Strategy::EndPosition {
		return chosen;
	}
	first_stop(positions, start, chosen.unwrap_or(landing)).or(chosen)
}

/// The proximity range of `ty` on each axis of a `client`-sized scrollport.
fn ranges(ty: SnapType, client: gfx::Size) -> [Option<f32>; 2] {
	[client.w, client.h].map(|size| (!ty.mandatory).then_some(size * PROXIMITY_RATIO))
}

/// Where a scroll of snap container `node` from `start` that would land at
/// `landing` ends after snapping the axes in `axes` with `strategy` (the
/// other axes keep `landing`). `None` when `node` is not a snap container.
/// Reads current layout.
pub(super) fn target(
	doc: &Document,
	node: NodeId,
	start: gfx::Vec2,
	landing: gfx::Vec2,
	axes: [bool; 2],
	strategy: Strategy,
) -> Option<gfx::Vec2> {
	let ty = snap_type(doc, node)?;
	let axes = [axes[0] && ty.axes[0], axes[1] && ty.axes[1]];
	if axes == [false; 2] {
		return None;
	}
	let range = ranges(ty, doc.client_size(node));
	let all = positions(doc, node, axes);
	let mut out = landing;
	for axis in 0..2 {
		if !axes[axis] {
			continue;
		}
		if let Some(at) = pick(&all[axis], start[axis], landing[axis], range[axis], strategy) {
			out[axis] = at;
		}
	}
	Some(out)
}

/// Where a discrete mouse-wheel tick of `delta` on snap container `node`,
/// scrolling from `base` (its offset, or the target of its running
/// animation), goes (Chrome `CreateForEndAndDirection` per tick): on each
/// axis the tick moves, the position ahead of `base` closest to
/// `base + delta`, not past a `scroll-snap-stop: always` area. `None` — plain
/// scrolling — when `node` is not a snap container on every axis the tick
/// can move (`user`), no position lies ahead, or (`proximity`) the position
/// is out of range of `base + delta`. Reads current layout.
pub(super) fn wheel_tick(
	doc: &Document,
	node: NodeId,
	base: gfx::Vec2,
	delta: gfx::Vec2,
	user: [bool; 2],
) -> Option<gfx::Vec2> {
	let ty = snap_type(doc, node)?;
	let moves = [user[0] && delta[0] != 0.0, user[1] && delta[1] != 0.0];
	if moves == [false; 2] || (0..2).any(|axis| moves[axis] && !ty.axes[axis]) {
		return None;
	}
	let range = ranges(ty, doc.client_size(node));
	let max = doc.max_scroll(node);
	let all = positions(doc, node, moves);
	let mut out = base;
	for axis in (0..2).filter(|&axis| moves[axis]) {
		let (from, dir) = (base[axis], delta[axis]);
		let intended = (from + dir).clamp(0.0, max[axis]);
		let at = closest(&all[axis], intended, |at| ahead(at, from, dir))?;
		if range[axis].is_some_and(|r| (at - intended).abs() > r) {
			return None;
		}
		out[axis] = first_stop(&all[axis], from, at).unwrap_or(at);
	}
	Some(out)
}

/// A user scroll of a snap container awaiting its end.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pending {
	/// The snap container.
	pub(super) node: NodeId,
	/// Offset when the scroll began.
	start:           gfx::Vec2,
	/// How long the scroll must stay idle before it counts as ended (ms);
	/// `None` while fingers are down or momentum runs.
	wait:            Option<f64>,
	/// Frame time the idle wait started (set on the first tick after the last
	/// scroll input, so a stale clock cannot end it early).
	since:           Option<f64>,
	/// Momentum followed the gesture: settle with a direction preference.
	fling:           bool,
}

/// Records a user scroll of `node` from `old`: starts tracking the scroll
/// when `node` is a snap container, or restarts its idle wait.
pub(super) fn scrolled(doc: &mut Document, node: NodeId, old: gfx::Vec2) {
	if let Some(p) = doc.input.snaps.iter_mut().find(|p| p.node == node) {
		p.since = None;
	} else if snap_type(doc, node).is_some() {
		doc.input
			.snaps
			.push(Pending { node, start: old, wait: None, since: None, fling: false });
	}
}

/// Sets the end condition of the tracked scrolls of the containers in
/// `path` (see [`Pending::wait`]); `fling` marks them as having momentum.
pub(super) fn set_wait(doc: &mut Document, path: &[NodeId], wait: Option<f64>, fling: bool) {
	for p in doc
		.input
		.snaps
		.iter_mut()
		.filter(|p| path.contains(&p.node))
	{
		p.wait = wait;
		p.since = None;
		p.fling |= fling;
	}
}

/// Moves the start of `node`'s tracked user scroll by `delta`, as its
/// content moved.
pub(super) fn shift(doc: &mut Document, node: NodeId, delta: gfx::Vec2) {
	for p in doc.input.snaps.iter_mut().filter(|p| p.node == node) {
		p.start += delta;
	}
}

/// Stops tracking a user scroll of `node` (a new gesture or a programmatic
/// scroll takes over).
pub(super) fn forget(doc: &mut Document, node: NodeId) {
	doc.input.snaps.retain(|p| p.node != node);
}

/// Settles tracked scrolls that ended onto their snap positions (a smooth
/// [`Curve::Snap`] animation). Returns whether any is still waiting on the
/// clock.
pub(super) fn tick(doc: &mut Document) -> bool {
	if doc.input.snaps.is_empty() {
		return false;
	}
	let now = doc.now;
	let mut ended: SmallVec<[Pending; 2]> = SmallVec::new();
	let wheels = &doc.input.wheels;
	doc.input.snaps.retain(|p| {
		let Some(wait) = p.wait else {
			return true;
		};
		let since = *p.since.get_or_insert(now);
		if now - since >= wait && !wheels.iter().any(|a| a.node == p.node && a.active()) {
			ended.push(*p);
			false
		} else {
			true
		}
	});
	if !ended.is_empty() {
		doc.flush();
	}
	for p in ended {
		if !doc.contains(p.node) || !doc.is_attached(p.node) {
			continue;
		}
		let current = doc.node(p.node).scroll;
		let moved = [current[0] != p.start[0], current[1] != p.start[1]];
		let strategy = if p.fling {
			Strategy::EndAndDirection
		} else {
			Strategy::End
		};
		if let Some(to) = target(doc, p.node, p.start, current, moved, strategy)
			&& to != current
		{
			smooth::start(doc, p.node, to, Curve::Snap);
		}
	}
	doc.input.snaps.iter().any(|p| p.wait.is_some())
}
