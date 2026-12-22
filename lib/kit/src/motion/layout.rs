//! Layout transitions: keyed boxes travel from where they showed to where a
//! new layout puts them.
//!
//! Boxes share one coordinate space, their transition container's px. A key
//! is a box's visual identity, not its place in the tree: a box rebuilt
//! under another parent is the same box and travels there. Every box of a
//! run shares one clock and the [`OUT`] curve, so where a box shows at any
//! instant is its two boxes mixed by the run's eased progress
//! ([`LayoutRun::current`]), which is where an update landing mid-run
//! starts it again.
//!
//! A box travels on `transform` alone (top-left origin): a translation and a
//! scale from its new layout box to the box it shows ([`place`]), its
//! content counter-scaled so text keeps its size.

use std::{
	collections::{HashMap, HashSet},
	hash::{BuildHasher, Hash},
};

use aiden_math::DVec2;
use aiden_ui::gfx::Rect;

use super::{OUT, SAMPLE_HZ};

/// A layout transition's duration when its container names none (ms).
pub const LAYOUT_MS: f64 = 200.0;
/// The longest layout transition (ms).
pub const LAYOUT_MS_MAX: f64 = 1000.0;

/// The keys listed more than once in `keys`.
pub fn duplicates<K: Eq + Hash + Clone>(keys: impl IntoIterator<Item = K>) -> HashSet<K> {
	let mut seen = HashSet::new();
	let mut twice = HashSet::new();
	for key in keys {
		if !seen.insert(key.clone()) {
			twice.insert(key);
		}
	}
	twice
}

/// One keyed box's travel, in its container's px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travel {
	/// The box it showed.
	pub from: Rect,
	/// Its new layout box.
	pub to:   Rect,
}

impl Travel {
	/// A box that stays where it is laid out.
	pub const fn still(at: Rect) -> Self {
		Self { from: at, to: at }
	}

	/// The box it shows at eased progress `e`.
	#[expect(clippy::cast_possible_truncation, reason = "px, back to the rect's f32")]
	pub fn at(self, e: f64) -> Rect {
		let mix = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * e) as f32;
		Rect::new(
			mix(self.from.x, self.to.x),
			mix(self.from.y, self.to.y),
			mix(self.from.w, self.to.w),
			mix(self.from.h, self.to.h),
		)
	}

	/// Its scale at eased progress `e`: the size it shows over its layout
	/// size, per axis. The layout box must have a size.
	pub fn scale(self, e: f64) -> DVec2 {
		let shown = self.at(e);
		DVec2::new(
			f64::from(shown.w) / f64::from(self.to.w),
			f64::from(shown.h) / f64::from(self.to.h),
		)
	}

	/// Whether its size changes (by half a px or more).
	pub fn resizes(self) -> bool {
		(self.from.w - self.to.w).abs() >= 0.5 || (self.from.h - self.to.h).abs() >= 0.5
	}

	/// Whether it neither moves nor resizes (within half a px).
	pub fn is_still(self) -> bool {
		let near = |a: f32, b: f32| (a - b).abs() < 0.5;
		near(self.from.x, self.to.x) && near(self.from.y, self.to.y) && !self.resizes()
	}
}

/// What carries a keyed box besides its own transform ([`place`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Carrier {
	/// Nothing: no keyed box of its container holds it.
	Still,
	/// It is a direct child of this travelling keyed box, inside its scale.
	Child(Travel),
	/// It is inside `wrapper` (a layout box), a direct child of this
	/// travelling keyed box that counter-scales: unscaled, moved along.
	Below(Travel, Rect),
}

/// The transform (top-left origin) showing `own` at eased progress `e`
/// under `carrier`: its translation (px) and scale.
pub fn place(own: Travel, carrier: Carrier, e: f64) -> (DVec2, DVec2) {
	let shown = own.at(e);
	let scale = own.scale(e);
	let (base, parent) = match carrier {
		Carrier::Still => (own.to.origin().as_dvec2(), DVec2::ONE),
		Carrier::Child(p) => {
			let (at, s) = (p.at(e), p.scale(e));
			(at.origin().as_dvec2() + s * (own.to.origin() - p.to.origin()).as_dvec2(), s)
		},
		Carrier::Below(p, wrapper) => {
			let (at, s) = (p.at(e), p.scale(e));
			(
				at.origin().as_dvec2()
					+ s * (wrapper.origin() - p.to.origin()).as_dvec2()
					+ (own.to.origin() - wrapper.origin()).as_dvec2(),
				DVec2::ONE,
			)
		},
	};
	((shown.origin().as_dvec2() - base) / parent, scale / parent)
}

/// Keyed boxes before and after a change, matched by key ([`plan`]).
#[derive(Debug, PartialEq)]
pub struct LayoutPlan<K: Eq + Hash> {
	/// Keys in both layouts, in the new layout's order: each travels.
	pub moves:      Vec<(K, Travel)>,
	/// Keys only in the new layout, in its order: each fades in where it is.
	pub enters:     Vec<(K, Rect)>,
	/// Keys the new layout lists more than once: none of them animates.
	pub duplicates: HashSet<K>,
}

/// Matches the boxes keys showed `before` a change to their new layout
/// boxes `after` it, whatever parent each sits under now.
pub fn plan<K, S>(before: &HashMap<K, Rect, S>, after: &[(K, Rect)]) -> LayoutPlan<K>
where
	K: Eq + Hash + Clone,
	S: BuildHasher,
{
	let duplicates = duplicates(after.iter().map(|(key, _)| key.clone()));
	let mut moves = Vec::new();
	let mut enters = Vec::new();
	for (key, to) in after {
		if duplicates.contains(key) {
			continue;
		}
		match before.get(key) {
			Some(&from) => moves.push((key.clone(), Travel { from, to: *to })),
			None => enters.push((key.clone(), *to)),
		}
	}
	LayoutPlan { moves, enters, duplicates }
}

/// `t` (0 to 1) on a layout transition's curve, exactly 0 and 1 at its
/// ends.
pub fn eased(t: f64) -> f64 {
	if t <= 0.0 {
		return 0.0;
	}
	if t >= 1.0 {
		return 1.0;
	}
	#[expect(clippy::cast_possible_truncation, reason = "a progress in 0..1")]
	let t = t as f32;
	f64::from(OUT.evaluate(t))
}

/// The eased progress of a run of `ms` sampled at [`SAMPLE_HZ`], first 0
/// and last 1: one keyframe each, played on a linear timing.
pub fn samples(ms: f64) -> Vec<f64> {
	#[expect(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a small frame count"
	)]
	let n = ((ms / 1000.0 * SAMPLE_HZ).ceil() as usize).max(1);
	#[expect(clippy::cast_precision_loss, reason = "a small frame count")]
	let at = |i: usize| eased(i as f64 / n as f64);
	(0..=n).map(at).collect()
}

/// A layout transition under way: its keys' travels on one clock.
#[derive(Clone, Debug)]
pub struct LayoutRun<K> {
	/// When it started (document ms).
	start:   f64,
	/// How long it plays (ms).
	ms:      f64,
	/// Every keyed box of the container, still ones included.
	travels: HashMap<K, Travel>,
}

impl<K: Eq + Hash> LayoutRun<K> {
	/// A run of `ms` starting at `start` (document ms).
	pub const fn new(start: f64, ms: f64, travels: HashMap<K, Travel>) -> Self {
		Self { start, ms, travels }
	}

	/// Its eased progress at `now`.
	pub fn progress(&self, now: f64) -> f64 {
		if self.ms <= 0.0 {
			return 1.0;
		}
		eased((now - self.start) / self.ms)
	}

	/// Whether it still plays at `now`.
	pub fn active(&self, now: f64) -> bool {
		now < self.start + self.ms
	}

	/// The box `key` shows at `now`; `None` when the run has no such key.
	pub fn current(&self, key: &K, now: f64) -> Option<Rect> {
		let e = self.progress(now);
		self.travels.get(key).map(|travel| travel.at(e))
	}
}

#[cfg(test)]
mod tests {
	use aiden_math::{DRect, DSize};

	use super::*;

	fn rect(r: Rect) -> DRect {
		DRect::from(r)
	}

	/// Asserts `a` and `b` agree to 1/1000 px.
	fn near(a: DRect, b: DRect) {
		assert!(
			(a.x - b.x).abs() < 1e-3
				&& (a.y - b.y).abs() < 1e-3
				&& (a.w - b.w).abs() < 1e-3
				&& (a.h - b.h).abs() < 1e-3,
			"{a:?} vs {b:?}"
		);
	}

	fn travel(from: Rect, to: Rect) -> Travel {
		Travel { from, to }
	}

	#[test]
	fn a_key_rebuilt_under_another_parent_travels_and_new_keys_enter() {
		// Card c7 leaves "Working" (top) for "Attention" (below it): another
		// parent, another id, the same key. The heads it displaces travel too.
		let before = HashMap::from([
			("working", Rect::new(0.0, 0.0, 300.0, 24.0)),
			("c7", Rect::new(0.0, 24.0, 300.0, 60.0)),
			("attention", Rect::new(0.0, 84.0, 300.0, 24.0)),
		]);
		let after = [
			("working", Rect::new(0.0, 0.0, 300.0, 24.0)),
			("attention", Rect::new(0.0, 24.0, 300.0, 24.0)),
			("c7", Rect::new(0.0, 48.0, 300.0, 72.0)),
			("c9", Rect::new(0.0, 120.0, 300.0, 60.0)),
		];
		let plan = plan(&before, &after);
		assert_eq!(plan.moves.len(), 3);
		let c7 = plan.moves.iter().find(|(k, _)| *k == "c7").unwrap().1;
		assert_eq!(c7.from, before["c7"]);
		assert_eq!(c7.to, after[2].1);
		assert!(!c7.is_still());
		assert!(
			plan
				.moves
				.iter()
				.any(|(k, t)| *k == "working" && t.is_still())
		);
		assert_eq!(plan.enters, vec![("c9", after[3].1)]);
		assert!(plan.duplicates.is_empty());
		// At the start it shows exactly where it was, at the end where it is.
		let (shift, scale) = place(c7, Carrier::Still, 0.0);
		let start = DRect::new(0.0, -24.0, 1.0, 60.0 / 72.0);
		near(DRect::from_origin_size(shift, DSize::from(scale)), start);
		let (shift, scale) = place(c7, Carrier::Still, 1.0);
		near(DRect::from_origin_size(shift, DSize::from(scale)), DRect::new(0.0, 0.0, 1.0, 1.0));
	}

	#[test]
	fn duplicate_keys_animate_none_of_them() {
		let before = HashMap::from([
			("a", Rect::new(0.0, 0.0, 10.0, 10.0)),
			("b", Rect::new(0.0, 10.0, 10.0, 10.0)),
		]);
		let after = [
			("a", Rect::new(0.0, 20.0, 10.0, 10.0)),
			("b", Rect::new(0.0, 0.0, 10.0, 10.0)),
			("a", Rect::new(0.0, 40.0, 10.0, 10.0)),
		];
		let plan = plan(&before, &after);
		assert_eq!(plan.duplicates, HashSet::from(["a"]));
		assert_eq!(plan.moves.len(), 1);
		assert_eq!(plan.moves[0].0, "b");
		assert!(plan.enters.is_empty());
	}

	#[test]
	fn an_update_mid_run_starts_from_the_box_shown_then() {
		let travel = travel(Rect::new(0.0, 0.0, 100.0, 40.0), Rect::new(0.0, 200.0, 140.0, 60.0));
		let run = LayoutRun::new(1000.0, 200.0, HashMap::from([("c7", travel)]));
		assert!(run.active(1080.0));
		let shown = run.current(&"c7", 1080.0).unwrap();
		let e = eased(0.4);
		assert_eq!(shown, travel.at(e));
		assert!(shown.y > 0.0 && shown.y < 200.0, "mid-way: {shown:?}");
		// The next update moves it back up: it starts where it shows, not
		// where either layout put it.
		let back = Rect::new(0.0, 0.0, 100.0, 40.0);
		let next = plan(&HashMap::from([("c7", shown)]), &[("c7", back)]);
		assert_eq!(next.moves[0].1.from, shown);
		let (shift, scale) = place(next.moves[0].1, Carrier::Still, 0.0);
		near(
			DRect::new(shift.x, shift.y, scale.x * 100.0, scale.y * 40.0),
			DRect::new(0.0, f64::from(shown.y), f64::from(shown.w), f64::from(shown.h)),
		);
		assert!(!run.active(1200.0));
		assert_eq!(run.current(&"c7", 1300.0), Some(travel.to));
	}

	#[test]
	fn boxes_inside_a_scaling_box_show_their_own_travel() {
		// A section grows and moves down; a head inside it (a direct child)
		// and a card in its counter-scaled body each land where their own
		// travel says, whatever the section's scale does to them.
		let section = travel(Rect::new(0.0, 0.0, 300.0, 100.0), Rect::new(0.0, 50.0, 320.0, 200.0));
		let head = travel(Rect::new(10.0, 4.0, 200.0, 20.0), Rect::new(12.0, 54.0, 220.0, 20.0));
		let body = Rect::new(0.0, 80.0, 320.0, 170.0);
		let card = travel(Rect::new(300.0, 300.0, 280.0, 60.0), Rect::new(20.0, 90.0, 280.0, 60.0));
		for e in [0.0, 0.3, 0.75, 1.0] {
			let (p_at, p_s) = (section.at(e), section.scale(e));
			let (shift, scale) = place(head, Carrier::Child(section), e);
			let shown = DRect::new(
				f64::from(p_at.x) + p_s.x * (f64::from(head.to.x - section.to.x) + shift.x),
				f64::from(p_at.y) + p_s.y * (f64::from(head.to.y - section.to.y) + shift.y),
				p_s.x * scale.x * f64::from(head.to.w),
				p_s.y * scale.y * f64::from(head.to.h),
			);
			near(shown, rect(head.at(e)));
			let (shift, scale) = place(card, Carrier::Below(section, body), e);
			let shown = DRect::new(
				f64::from(p_at.x)
					+ p_s.x * f64::from(body.x - section.to.x)
					+ f64::from(card.to.x - body.x)
					+ shift.x,
				f64::from(p_at.y)
					+ p_s.y * f64::from(body.y - section.to.y)
					+ f64::from(card.to.y - body.y)
					+ shift.y,
				scale.x * f64::from(card.to.w),
				scale.y * f64::from(card.to.h),
			);
			near(shown, rect(card.at(e)));
		}
	}

	#[test]
	fn samples_run_from_zero_to_one_on_the_curve() {
		let s = samples(LAYOUT_MS);
		assert_eq!(s.len(), 25);
		assert_eq!((s[0], s[24]), (0.0, 1.0));
		assert!(s.windows(2).all(|w| w[0] <= w[1]));
		assert!(s[6] > 0.5, "OUT is most of the way in its first third: {}", s[6]);
	}
}
