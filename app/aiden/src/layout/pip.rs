//! Pictures in picture: blocks floating over their tab, each bound to an
//! owner (a leaf of the tab's split tree) and snapped to one of the
//! owner's corners.
//!
//! The pure rules live here so the window's
//! [`Session`](crate::session::Session) and the daemon's script edits apply
//! them identically: which leaf takes a closed pane's area over
//! ([`Node::heir`]), how a closed owner's `PiPs` rebind or land
//! ([`on_leaf_removed`]), the stacking order of a corner ([`stack`]), and how a
//! pane lifts out of the tree and back into exactly the split it left
//! ([`Node::lift`], [`Node::restore`]).

use aiden_math::Size;
use aiden_window::grammar::Grammar;

use super::{Axis, Dir, Floor, Node, Split};

/// A corner of a `PiP`'s frame, spelled by its short name in world commands
/// (`pip corner br`).
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Grammar,
)]
pub enum Corner {
	/// Top left.
	#[op("tl")]
	TopLeft,
	/// Top right.
	#[op("tr")]
	TopRight,
	/// Bottom left.
	#[op("bl")]
	BottomLeft,
	/// Bottom right.
	#[op("br")]
	BottomRight,
}

impl Corner {
	/// Every corner, in reading order.
	pub const ALL: [Self; 4] = [Self::TopLeft, Self::TopRight, Self::BottomLeft, Self::BottomRight];

	/// The corner on these sides.
	pub const fn of(right: bool, bottom: bool) -> Self {
		match (right, bottom) {
			(false, false) => Self::TopLeft,
			(true, false) => Self::TopRight,
			(false, true) => Self::BottomLeft,
			(true, true) => Self::BottomRight,
		}
	}

	/// Whether it is on the right edge.
	pub const fn right(self) -> bool {
		matches!(self, Self::TopRight | Self::BottomRight)
	}

	/// Whether it is on the bottom edge.
	pub const fn bottom(self) -> bool {
		matches!(self, Self::BottomLeft | Self::BottomRight)
	}

	/// The side of the frame it is on horizontally.
	pub const fn side(self) -> Side {
		if self.right() {
			Side::Right
		} else {
			Side::Left
		}
	}

	/// The corner next to it in direction `dir`; `None` when it already is
	/// on that edge.
	pub const fn toward(self, dir: Dir) -> Option<Self> {
		let (right, bottom) = (self.right(), self.bottom());
		match dir {
			Dir::Left if right => Some(Self::of(false, bottom)),
			Dir::Right if !right => Some(Self::of(true, bottom)),
			Dir::Up if bottom => Some(Self::of(right, false)),
			Dir::Down if !bottom => Some(Self::of(right, true)),
			_ => None,
		}
	}

	/// Its short name: `tl`, `tr`, `bl`, `br`.
	pub const fn code(self) -> &'static str {
		match self {
			Self::TopLeft => "tl",
			Self::TopRight => "tr",
			Self::BottomLeft => "bl",
			Self::BottomRight => "br",
		}
	}

	/// What people call it: `top left` ….
	pub const fn label(self) -> &'static str {
		match self {
			Self::TopLeft => "top left",
			Self::TopRight => "top right",
			Self::BottomLeft => "bottom left",
			Self::BottomRight => "bottom right",
		}
	}

	/// The corner a short name or label names (`br`, `bottom-right`,
	/// `bottom right`).
	pub fn parse(text: &str) -> Option<Self> {
		let t = text.trim().to_ascii_lowercase().replace(['-', '_'], " ");
		Self::ALL
			.into_iter()
			.find(|c| t == c.code() || t == c.label() || t == c.label().replace(' ', ""))
	}
}

/// A side of a `PiP`'s frame a `PiP` stashes against.
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, Grammar,
)]
pub enum Side {
	/// The left edge.
	#[op("left")]
	Left,
	/// The right edge.
	#[op("right")]
	Right,
}

/// Where a floated pane sat in the split tree, to go back there: the
/// split it left (same id and ratio) beside the same siblings.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Home {
	/// The split it left.
	pub split:    u64,
	/// The side of its siblings it was on.
	pub dir:      Dir,
	/// The split's ratio (its first child's share).
	pub ratio:    f32,
	/// The panes of its sibling subtree, in reading order.
	pub siblings: Vec<u64>,
}

/// A block floating over its tab, bound to `owner` (a leaf of the tab's
/// tree).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pip {
	/// The floating pane.
	pub pane:       u64,
	/// The leaf it is bound to.
	pub owner:      u64,
	/// The owner-frame corner it snaps to.
	pub corner:     Corner,
	/// Outer size in CSS px while glancing (clamped to the frame at layout).
	pub size:       Size,
	/// Outer size in CSS px while focused (`None`: [`FOCUS_GROWTH`] × `size`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub focus_size: Option<Size>,
	/// Slid off this edge of its frame, leaving an edge tab.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub stashed:    Option<Side>,
	/// Stacking recency: bigger is nearer its corner (from the id counter).
	pub raised:     u64,
	/// Where it sat before it floated, while it still sits where it popped
	/// out ([`Node::pop`], [`Pip::place`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub home:       Option<Home>,
	/// A browser `PiP`'s page layout size (CSS px): the size it had as a
	/// split block, kept while it floats (the page is scaled, never
	/// reflowed) and restored when it docks.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub natural:    Option<Size>,
}

/// Smallest `PiP` (outer CSS px).
pub const MIN_SIZE: Size = Size::new(240.0, 150.0);
/// How much a focused `PiP` grows over its glance size by default.
pub const FOCUS_GROWTH: f32 = 1.5;

impl Pip {
	/// Renames its pane ids (and its home split's) through `f`, as
	/// [`Node::map_ids`] does for the tree.
	pub fn map_ids(&mut self, f: impl Fn(u64) -> u64 + Copy) {
		self.pane = f(self.pane);
		self.owner = f(self.owner);
		self.raised = f(self.raised);
		if let Some(home) = &mut self.home {
			home.split = f(home.split);
			for id in &mut home.siblings {
				*id = f(*id);
			}
		}
	}

	/// Lands it over leaf `owner` in `corner`, shown, with stacking recency
	/// `raised`. Moved to another owner or corner, it forgets its home: an
	/// undirected [`dock`] then puts it beside its owner on the side it
	/// sits, never back where it popped out of on the far side.
	pub fn place(&mut self, owner: u64, corner: Corner, raised: u64) {
		if (owner, corner) != (self.owner, self.corner) {
			self.home = None;
		}
		self.owner = owner;
		self.corner = corner;
		self.stashed = None;
		self.raised = raised;
	}

	/// Its size while focused.
	pub fn focused_size(&self) -> Size {
		self.focus_size.unwrap_or(self.size * FOCUS_GROWTH)
	}
}

/// What [`on_leaf_removed`] did to a tab's `PiPs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
	/// The gone leaf owned none.
	Nothing,
	/// They follow the heir.
	Rebound,
	/// The gone leaf was the tab's last: this `PiP` (the front one) lands as
	/// the tab's pane and the others follow it.
	Land(u64),
}

/// Leaf `gone` leaves its tab: its `PiPs` rebind to `heir`, or with none
/// (it was the last leaf) the front one lands and the others bind to it.
pub fn on_leaf_removed(pips: &mut Vec<Pip>, gone: u64, heir: Option<u64>) -> Removed {
	if !pips.iter().any(|p| p.owner == gone) {
		return Removed::Nothing;
	}
	if let Some(heir) = heir {
		rebind(pips, gone, heir);
		return Removed::Rebound;
	}
	let front = pips
		.iter()
		.filter(|p| p.owner == gone)
		.max_by_key(|p| (p.stashed.is_none(), p.raised))
		.map(|p| p.pane);
	let Some(front) = front else {
		return Removed::Nothing;
	};
	pips.retain(|p| p.pane != front);
	rebind(pips, gone, front);
	Removed::Land(front)
}

/// Binds every `PiP` of `from` to `to`.
pub fn rebind(pips: &mut [Pip], from: u64, to: u64) {
	for pip in pips.iter_mut().filter(|p| p.owner == from) {
		pip.owner = to;
	}
}

/// The `PiPs` in `owner`'s `corner` (stashed ones aside), the corner slot
/// first: most recently raised first.
pub fn stack(pips: &[Pip], owner: u64, corner: Corner) -> Vec<u64> {
	let mut on: Vec<&Pip> = pips
		.iter()
		.filter(|p| p.owner == owner && p.corner == corner && p.stashed.is_none())
		.collect();
	on.sort_by_key(|p| std::cmp::Reverse(p.raised));
	on.into_iter().map(|p| p.pane).collect()
}

/// Owner `owner`'s `PiPs` in cycling order: corner by corner in reading
/// order, each corner's slot first, then the stashed ones.
pub fn owned(pips: &[Pip], owner: u64) -> Vec<u64> {
	Corner::ALL
		.into_iter()
		.flat_map(|c| stack(pips, owner, c))
		.chain(
			pips
				.iter()
				.filter(|p| p.owner == owner && p.stashed.is_some())
				.map(|p| p.pane),
		)
		.collect()
}

/// Docks `PiP` `pip` (one of `pips`) back into `root`.
///
/// With no `dir`, exactly where it floated from when it still has its
/// [`Pip::home`] and those siblings are still together, else beside
/// `target` (default its owner) on the side its corner faces (or on
/// `dir`), as split `split` taking `share` of the target's area (clamped to
/// a quarter…half; default half). False, untouched, when `pip` is not among
/// `pips` or `target` is no leaf of `root`.
pub fn dock(
	root: &mut Node,
	pips: &mut Vec<Pip>,
	pip: u64,
	target: Option<u64>,
	dir: Option<Dir>,
	share: Option<f32>,
	split: u64,
) -> bool {
	let Some(at) = pips.iter().position(|p| p.pane == pip) else {
		return false;
	};
	let target = target.unwrap_or(pips[at].owner);
	if !root.contains(target) {
		return false;
	}
	let p = pips.remove(at);
	let restored = dir.is_none() && p.home.as_ref().is_some_and(|h| root.restore(pip, h));
	if !restored {
		let dir = dir.unwrap_or_else(|| {
			if p.corner.right() {
				Dir::Right
			} else {
				Dir::Left
			}
		});
		root.insert(target, pip, split, dir);
		let share = share.unwrap_or(0.5).clamp(0.25, 0.5);
		let ratio = if matches!(dir, Dir::Right | Dir::Down) {
			1.0 - share
		} else {
			share
		};
		// The view fits the tab to its floor at the next sync.
		root.set_ratio(split, ratio, Floor::NONE);
	}
	true
}

impl Node {
	/// Lifts pane `pane` out of the tree to float over leaf `owner`
	/// (default: the leaf taking its area over) in `corner` (default: the
	/// owner's corner nearest the pane's old center): that owner and
	/// corner, and where the pane sat when it floats in those defaults
	/// (placed elsewhere, docking puts it beside its owner on the side it
	/// sits instead, [`dock`]). `None`, untouched, for the root leaf, an
	/// unknown pane, or an owner that is no other leaf.
	pub fn pop(
		&mut self,
		pane: u64,
		owner: Option<u64>,
		corner: Option<Corner>,
	) -> Option<(u64, Corner, Option<Home>)> {
		let heir = self.heir(pane);
		let owner = match owner {
			Some(o) => Some(o).filter(|&o| o != pane && self.contains(o))?,
			None => heir?,
		};
		let center = |root: &Self, id: u64| {
			let (panes, _) = root.layout(crate::layout::FULL);
			panes.into_iter().find(|(p, _)| *p == id).map(|(_, r)| {
				let c = r.center();
				(c.x, c.y)
			})
		};
		let from = center(self, pane);
		let home = self.lift(pane)?;
		let nearest = match (from, center(self, owner)) {
			(Some((px, py)), Some((ox, oy))) => Corner::of(px >= ox, py >= oy),
			_ => Corner::BottomRight,
		};
		let corner = corner.unwrap_or(nearest);
		let home = (heir == Some(owner) && corner == nearest).then_some(home);
		Some((owner, corner, home))
	}

	/// The leaf that takes pane `pane`'s area over when it leaves: of its
	/// sibling's leaves, the neighbor on that side overlapping it most.
	/// `None` for the root leaf or an unknown pane.
	pub fn heir(&self, pane: u64) -> Option<u64> {
		let dir = self.sibling_side(pane)?;
		self
			.neighbor(pane, dir)
			.or_else(|| self.cycle(pane, -1).filter(|&p| p != pane))
	}

	/// The direction from pane `pane` towards its sibling in its parent
	/// split.
	fn sibling_side(&self, pane: u64) -> Option<Dir> {
		let Self::Split(s) = self else {
			return None;
		};
		let forward = if *s.a == Self::Leaf(pane) {
			true
		} else if *s.b == Self::Leaf(pane) {
			false
		} else {
			return s.a.sibling_side(pane).or_else(|| s.b.sibling_side(pane));
		};
		Some(match (s.axis, forward) {
			(Axis::Row, true) => Dir::Right,
			(Axis::Row, false) => Dir::Left,
			(Axis::Column, true) => Dir::Down,
			(Axis::Column, false) => Dir::Up,
		})
	}

	/// Takes pane `pane` out of the tree (its sibling takes the split's
	/// place) and says where it was; `None`, untouched, for the root leaf or
	/// an unknown pane.
	pub fn lift(&mut self, pane: u64) -> Option<Home> {
		let home = self.home_of(pane)?;
		self.remove(pane).then_some(home)
	}

	/// Where pane `pane` sits: its parent split and sibling subtree.
	fn home_of(&self, pane: u64) -> Option<Home> {
		let Self::Split(s) = self else {
			return None;
		};
		let (first, sibling) = if *s.a == Self::Leaf(pane) {
			(true, &s.b)
		} else if *s.b == Self::Leaf(pane) {
			(false, &s.a)
		} else {
			return s.a.home_of(pane).or_else(|| s.b.home_of(pane));
		};
		let dir = match (s.axis, first) {
			(Axis::Row, true) => Dir::Left,
			(Axis::Row, false) => Dir::Right,
			(Axis::Column, true) => Dir::Up,
			(Axis::Column, false) => Dir::Down,
		};
		Some(Home { split: s.id, dir, ratio: s.ratio, siblings: sibling.leaves() })
	}

	/// Puts pane `pane` back where `home` says: its old split around the
	/// subtree holding exactly its old siblings. False, untouched, when no
	/// subtree holds exactly those panes any more (or `pane` is in the tree).
	pub fn restore(&mut self, pane: u64, home: &Home) -> bool {
		if self.contains(pane) {
			return false;
		}
		let Some(node) = self.find_leaves(&home.siblings) else {
			return false;
		};
		let rest = std::mem::replace(node, Self::Leaf(pane));
		let lone = Box::new(Self::Leaf(pane));
		let (a, b) = if matches!(home.dir, Dir::Left | Dir::Up) {
			(lone, Box::new(rest))
		} else {
			(Box::new(rest), lone)
		};
		*node = Self::Split(Split { id: home.split, axis: home.dir.axis(), ratio: home.ratio, a, b });
		true
	}

	/// The subtree whose leaves are exactly `leaves`, in that order.
	fn find_leaves(&mut self, leaves: &[u64]) -> Option<&mut Self> {
		if self.leaves() == leaves {
			return Some(self);
		}
		match self {
			Self::Leaf(_) => None,
			Self::Split(s) => {
				// A saved home may name no siblings: no subtree holds them.
				let &first = leaves.first()?;
				if s.a.contains(first) {
					s.a.find_leaves(leaves)
				} else {
					s.b.find_leaves(leaves)
				}
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 1 | (2 / 3): pane 1 left, 2 over 3 on the right.
	fn tree() -> Node {
		let mut root = Node::Leaf(1);
		assert!(root.split(1, 2, 10, Axis::Row));
		assert!(root.split(2, 3, 11, Axis::Column));
		root
	}

	fn pip(pane: u64, owner: u64, corner: Corner, raised: u64) -> Pip {
		Pip {
			pane,
			owner,
			corner,
			size: Size::new(420.0, 260.0),
			focus_size: None,
			stashed: None,
			raised,
			home: None,
			natural: None,
		}
	}

	#[test]
	fn the_heir_is_the_sibling_side_neighbor_that_overlaps_most() {
		let mut root = tree();
		// Pane 1's sibling is the 2 / 3 column: its right neighbor with the
		// most overlap. Equal halves tie: the first in reading order.
		assert_eq!(root.heir(1), Some(2));
		root.set_ratio(11, 0.3, Floor::NONE);
		assert_eq!(root.heir(1), Some(3));
		// Pane 3's sibling is pane 2, above it.
		assert_eq!(root.heir(3), Some(2));
		assert_eq!(root.heir(2), Some(3));
		assert_eq!(Node::Leaf(1).heir(1), None);
		assert_eq!(root.heir(9), None);
	}

	#[test]
	fn a_removed_owner_hands_its_pips_to_the_heir() {
		let mut pips = vec![pip(5, 1, Corner::BottomRight, 1), pip(6, 2, Corner::TopLeft, 2)];
		assert_eq!(on_leaf_removed(&mut pips, 1, Some(2)), Removed::Rebound);
		assert!(pips.iter().all(|p| p.owner == 2));
		assert_eq!(on_leaf_removed(&mut pips, 7, Some(2)), Removed::Nothing);
	}

	#[test]
	fn the_last_leaf_leaving_lands_its_front_pip_and_binds_the_rest_to_it() {
		let mut pips = vec![pip(5, 1, Corner::BottomRight, 1), pip(6, 1, Corner::TopLeft, 3), Pip {
			stashed: Some(Side::Left),
			..pip(7, 1, Corner::TopLeft, 9)
		}];
		// The stashed one is newest but out of sight: the newest shown lands.
		assert_eq!(on_leaf_removed(&mut pips, 1, None), Removed::Land(6));
		assert_eq!(pips.len(), 2);
		assert!(pips.iter().all(|p| p.owner == 6));
	}

	#[test]
	fn a_corner_stacks_newest_first_and_skips_stashed_and_other_corners() {
		let pips = vec![
			pip(5, 1, Corner::BottomRight, 1),
			pip(6, 1, Corner::BottomRight, 4),
			pip(7, 1, Corner::TopRight, 5),
			Pip { stashed: Some(Side::Right), ..pip(8, 1, Corner::BottomRight, 6) },
			pip(9, 2, Corner::BottomRight, 7),
		];
		assert_eq!(stack(&pips, 1, Corner::BottomRight), [6, 5]);
		assert_eq!(stack(&pips, 1, Corner::TopRight), [7]);
		assert!(stack(&pips, 3, Corner::TopLeft).is_empty());
	}

	#[test]
	fn lifting_then_restoring_gives_back_the_identical_tree() {
		for pane in [1, 2, 3] {
			let mut root = tree();
			root.set_ratio(10, 0.3, Floor::NONE);
			root.set_ratio(11, 0.7, Floor::NONE);
			let before = root.clone();
			let home = root.lift(pane).expect("a split pane lifts");
			assert!(!root.contains(pane));
			assert!(root.restore(pane, &home));
			assert_eq!(root, before, "pane {pane}");
		}
		assert_eq!(Node::Leaf(1).lift(1), None);
	}

	#[test]
	fn restoring_fails_once_the_siblings_changed() {
		let mut root = tree();
		let home = root.lift(3).expect("lifts");
		// Pane 2 (its old sibling) closed: no subtree holds exactly [2].
		assert!(root.remove(2));
		let before = root.clone();
		assert!(!root.restore(3, &home));
		assert_eq!(root, before);
		let (panes, _) = root.layout(crate::layout::FULL);
		assert_eq!(panes.len(), 1);
		// A saved home naming no siblings (a hand-edited structure) fits
		// nowhere either, in a split tree too.
		let mut root = tree();
		let home = Home { siblings: Vec::new(), ..root.lift(3).expect("lifts") };
		let before = root.clone();
		assert!(!root.restore(3, &home));
		assert_eq!(root, before);
	}

	#[test]
	fn an_undirected_dock_returns_home_only_while_the_pip_sits_where_it_popped_out() {
		let left = |root: &Node, pane: u64| {
			let (panes, _) = root.layout(crate::layout::FULL);
			panes
				.into_iter()
				.find(|(p, _)| *p == pane)
				.map(|(_, r)| r.x)
		};
		// Pane 1 pops out of 1 | (2 / 3) over pane 2's bottom-left corner,
		// nearest where it sat, and docks straight back.
		let before = tree();
		let mut root = before.clone();
		let (owner, corner, home) = root.pop(1, None, None).expect("pops");
		assert_eq!((owner, corner), (2, Corner::BottomLeft));
		let popped = Pip { home, ..pip(1, owner, corner, 1) };
		assert!(dock(&mut root, &mut vec![popped.clone()], 1, None, None, None, 12));
		assert_eq!(root, before);

		// Thrown to a right corner, it docks on the right, where it sits.
		let mut root = before.clone();
		root.lift(1).expect("lifts");
		let mut thrown = popped.clone();
		thrown.place(2, Corner::TopRight, 2);
		assert!(dock(&mut root, &mut vec![thrown], 1, None, None, None, 12));
		assert!(left(&root, 1) > left(&root, 2));

		// Landing back in its own corner keeps the way home.
		let mut kept = popped;
		kept.place(2, Corner::BottomLeft, 3);
		assert!(kept.home.is_some());

		// Dropped straight into a right corner, it never had a way home.
		let mut root = before;
		let (_, corner, home) = root
			.pop(1, Some(2), Some(Corner::BottomRight))
			.expect("pops");
		assert_eq!(home, None);
		let mut pips = vec![Pip { home, ..pip(1, 2, corner, 4) }];
		assert!(dock(&mut root, &mut pips, 1, None, None, None, 12));
		assert!(left(&root, 1) > left(&root, 2));
	}

	#[test]
	fn corners_step_to_their_neighbors_and_stop_at_the_edges() {
		assert_eq!(Corner::BottomRight.toward(Dir::Left), Some(Corner::BottomLeft));
		assert_eq!(Corner::BottomRight.toward(Dir::Up), Some(Corner::TopRight));
		assert_eq!(Corner::BottomRight.toward(Dir::Right), None);
		assert_eq!(Corner::TopLeft.toward(Dir::Up), None);
		assert_eq!(Corner::parse("bottom-right"), Some(Corner::BottomRight));
		assert_eq!(Corner::parse("tl"), Some(Corner::TopLeft));
		assert_eq!(Corner::parse("middle"), None);
	}
}
