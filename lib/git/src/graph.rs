//! Commit-graph lanes: which column each commit sits in and the line
//! segments each row draws.
//!
//! Rules: the checked-out commit's first-parent chain keeps lane 0; a
//! commit takes the leftmost lane expecting it (other lanes expecting it end
//! with an elbow into its node); a commit's first parent continues its lane,
//! further parents (merges) take the leftmost free lane to the right; freed
//! lanes are reused. Colors follow lanes and cycle through
//! [`PALETTE_LEN`] entries.
//!
//! Every row carries all the segments crossing its band, so a painter draws
//! any row on its own: lanes passing by run `Top → Bottom`, lanes ending in
//! the node run `Top → Mid` (an elbow when they come from another lane), and
//! the node's parents leave `Mid → Bottom`. A parent missing from the list
//! (history cut at a limit) keeps its lane down to the bottom edge.
//!
//! [`layout`] is one pass over the rows, O(rows × lanes): 100 000 commits of
//! a busy synthetic history (12 lanes) lay out in about 10 ms in release
//! builds (`cargo test -p aiden-git --release -- --ignored graph`).

use serde::{Deserialize, Serialize};
use aiden_hash::HashMap;

use crate::model::Commit;

/// Distinct lane colors (`--lane-0` … in the stylesheet).
pub const PALETTE_LEN: u8 = 10;

/// Lane geometry for a list of commits, row for row.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
	/// One entry per commit.
	pub rows:  Vec<Row>,
	/// The widest row's lane count (the graph column width in lanes).
	pub width: u16,
}

/// One row's node and segments.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
	/// The commit's lane.
	pub lane:     u16,
	/// The commit node's color index (`0..PALETTE_LEN`).
	pub color:    u8,
	/// Lines drawn in this row's band.
	pub segments: Vec<Segment>,
	/// First commit of a same-author run in its lane: draws the author
	/// avatar instead of a plain dot.
	pub avatar:   bool,
	/// More than one parent.
	pub merge:    bool,
}

/// A line within a row band from one lane point to another; between
/// different lanes it runs level at the node's height ([`Y::Mid`]) and turns
/// into the other lane with a rounded corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
	/// Start lane.
	pub from:   u16,
	/// Start height.
	pub from_y: Y,
	/// End lane.
	pub to:     u16,
	/// End height.
	pub to_y:   Y,
	/// Color index.
	pub color:  u8,
}

/// A height within a row band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Y {
	/// The band's top edge.
	Top,
	/// The node's center.
	Mid,
	/// The band's bottom edge.
	Bottom,
}

/// A lane while walking the rows: the commit it runs down to.
#[derive(Clone, Copy, Debug)]
struct Lane<'a> {
	/// The id the lane expects next.
	target: &'a str,
	/// Identity of the last commit drawn in the lane (avatar runs); `None`
	/// for a lane opened by a merge.
	author: Option<&'a str>,
}

/// Lays out `commits` (children before parents, as `git log` lists them);
/// `head` is the checked-out commit id, whose first-parent chain is pinned
/// to lane 0 even when other branches have newer commits.
pub fn layout(commits: &[Commit], head: Option<&str>) -> Layout {
	let _span = tracing::debug_span!("graph_layout", commits = commits.len()).entered();
	let trunk = trunk(commits, head);
	let trunk_end = trunk.iter().rposition(|&on| on);
	let mut lanes: Vec<Option<Lane<'_>>> = Vec::new();
	let mut rows = Vec::with_capacity(commits.len());
	let mut width = 0;
	for (r, commit) in commits.iter().enumerate() {
		let reserved = usize::from(trunk_end.is_some_and(|end| r <= end));
		let above = lanes.len();
		let row = place(&mut lanes, commit, trunk[r], reserved);
		width = width
			.max(above)
			.max(lanes.len())
			.max(usize::from(row.lane) + 1);
		rows.push(row);
	}
	Layout { rows, width: lane_index(width) }
}

/// Lays out one row: picks the node's lane, collects the segments crossing
/// the band and updates `lanes` to what the next row sees.
fn place<'a>(
	lanes: &mut Vec<Option<Lane<'a>>>,
	commit: &'a Commit,
	pinned: bool,
	reserved: usize,
) -> Row {
	let id = commit.id.as_str();
	let lane = node_lane(lanes, id, pinned, reserved);
	if lanes.len() <= lane {
		lanes.resize(lane + 1, None);
	}
	let mut segments = Vec::with_capacity(lanes.len() + commit.parents.len());
	let mut previous = None;
	for (i, slot) in lanes.iter_mut().enumerate() {
		let Some(l) = slot else { continue };
		if l.target == id {
			segments.push(segment(i, Y::Top, lane, Y::Mid, i));
			if i == lane {
				previous = l.author;
			}
			*slot = None;
		} else {
			segments.push(segment(i, Y::Top, i, Y::Bottom, i));
		}
	}
	let author = identity(commit);
	if let Some((first, rest)) = commit.parents.split_first() {
		lanes[lane] = Some(Lane { target: first, author: Some(author) });
		segments.push(segment(lane, Y::Mid, lane, Y::Bottom, lane));
		for parent in rest {
			let to = lanes
				.iter()
				.position(|l| l.is_some_and(|l| l.target == parent))
				.unwrap_or_else(|| {
					let to = free_lane(lanes, lane + 1);
					lanes[to] = Some(Lane { target: parent, author: None });
					to
				});
			let out = segment(lane, Y::Mid, to, Y::Bottom, to);
			if !segments.contains(&out) {
				segments.push(out);
			}
		}
	}
	while lanes.pop_if(|l| l.is_none()).is_some() {}
	Row {
		lane: lane_index(lane),
		color: color(lane),
		segments,
		avatar: previous != Some(author),
		merge: commit.parents.len() > 1,
	}
}

/// The node's lane: lane 0 for a trunk commit (unless lane 0 is busy with
/// another commit, which only a list out of topological order causes), else
/// the leftmost lane expecting it, else the leftmost free lane from
/// `reserved`.
fn node_lane(lanes: &mut Vec<Option<Lane<'_>>>, id: &str, pinned: bool, reserved: usize) -> usize {
	if pinned
		&& lanes
			.first()
			.is_none_or(|l| l.is_none_or(|l| l.target == id))
	{
		return 0;
	}
	lanes
		.iter()
		.position(|l| l.is_some_and(|l| l.target == id))
		.unwrap_or_else(|| free_lane(lanes, reserved))
}

/// The leftmost free lane at or after `start`, growing `lanes` to hold it.
fn free_lane(lanes: &mut Vec<Option<Lane<'_>>>, start: usize) -> usize {
	let at = (start..lanes.len())
		.find(|&i| lanes[i].is_none())
		.unwrap_or_else(|| lanes.len().max(start));
	if lanes.len() <= at {
		lanes.resize(at + 1, None);
	}
	at
}

/// Which rows are on `head`'s first-parent chain (within the list).
fn trunk(commits: &[Commit], head: Option<&str>) -> Vec<bool> {
	let mut on = vec![false; commits.len()];
	let Some(head) = head else { return on };
	let index: HashMap<&str, usize> = commits
		.iter()
		.enumerate()
		.map(|(i, c)| (c.id.as_str(), i))
		.collect();
	let mut next = index.get(head).copied();
	while let Some(i) = next.filter(|&i| !on[i]) {
		on[i] = true;
		next = commits[i]
			.parents
			.first()
			.and_then(|p| index.get(p.as_str()))
			.copied();
	}
	on
}

/// Who a commit counts as for avatar runs: the email, or the name without
/// one.
fn identity(commit: &Commit) -> &str {
	if commit.email.is_empty() {
		&commit.author
	} else {
		&commit.email
	}
}

/// A segment between two lane points, colored like lane `color_of`.
fn segment(from: usize, from_y: Y, to: usize, to_y: Y, color_of: usize) -> Segment {
	Segment { from: lane_index(from), from_y, to: lane_index(to), to_y, color: color(color_of) }
}

/// The palette index of `lane`.
fn color(lane: usize) -> u8 {
	u8::try_from(lane % usize::from(PALETTE_LEN)).unwrap_or(0)
}

/// `lane` as stored in a [`Row`] (saturating; no real graph is that wide).
fn lane_index(lane: usize) -> u16 {
	u16::try_from(lane).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use super::*;

	/// A commit by `a@x` with `parents`.
	fn c(id: &str, parents: &[&str]) -> Commit {
		by(id, parents, "a@x")
	}

	/// A commit by `email` with `parents`.
	fn by(id: &str, parents: &[&str], email: &str) -> Commit {
		Commit {
			id:      id.to_owned(),
			subject: String::new(),
			summary: String::new(),
			author:  email.to_owned(),
			email:   email.to_owned(),
			time:    0,
			parents: parents.iter().map(|&p| p.to_owned()).collect(),
			refs:    Vec::new(),
			local:   false,
		}
	}

	/// Shorthand segment.
	fn s(from: u16, from_y: Y, to: u16, to_y: Y, color: u8) -> Segment {
		Segment { from, from_y, to, to_y, color }
	}

	/// The node lane of every row.
	fn lanes(layout: &Layout) -> Vec<u16> {
		layout.rows.iter().map(|r| r.lane).collect()
	}

	/// Checks that each row's bottom edge meets the next row's top edge in
	/// the same lanes, and that everything fits `width`.
	fn assert_continuous(layout: &Layout) {
		let edge = |row: &Row, y: Y| {
			let mut v: Vec<u16> = row
				.segments
				.iter()
				.filter_map(|s| {
					if y == Y::Top && s.from_y == Y::Top {
						Some(s.from)
					} else if y == Y::Bottom && s.to_y == Y::Bottom {
						Some(s.to)
					} else {
						None
					}
				})
				.collect();
			v.sort_unstable();
			v.dedup();
			v
		};
		assert!(edge(&layout.rows[0], Y::Top).is_empty());
		for [a, b] in layout.rows.array_windows() {
			assert_eq!(edge(a, Y::Bottom), edge(b, Y::Top));
		}
		for row in &layout.rows {
			assert!(row.lane < layout.width);
			assert!(
				row.segments
					.iter()
					.all(|s| s.from < layout.width && s.to < layout.width)
			);
		}
	}

	#[test]
	fn linear_chain_stays_in_lane_zero() {
		let commits = [c("c", &["b"]), c("b", &["a"]), c("a", &[])];
		for head in [Some("c"), None] {
			let l = layout(&commits, head);
			assert_eq!(lanes(&l), [0, 0, 0]);
			assert_eq!(l.width, 1);
			assert_eq!(l.rows[0].segments, [s(0, Y::Mid, 0, Y::Bottom, 0)]);
			assert_eq!(l.rows[1].segments, [
				s(0, Y::Top, 0, Y::Mid, 0),
				s(0, Y::Mid, 0, Y::Bottom, 0)
			]);
			assert_eq!(l.rows[2].segments, [s(0, Y::Top, 0, Y::Mid, 0)]);
			assert_eq!(l.rows.iter().map(|r| r.avatar).collect::<Vec<_>>(), [true, false, false]);
			assert!(l.rows.iter().all(|r| !r.merge));
		}
	}

	#[test]
	fn merge_opens_a_lane_to_the_right_that_rejoins() {
		let commits = [c("m", &["a", "b"]), c("b", &["r"]), c("a", &["r"]), c("r", &[])];
		let l = layout(&commits, Some("m"));
		assert_eq!(lanes(&l), [0, 1, 0, 0]);
		assert_eq!(l.width, 2);
		assert!(l.rows[0].merge);
		assert_eq!(l.rows[0].segments, [
			s(0, Y::Mid, 0, Y::Bottom, 0),
			s(0, Y::Mid, 1, Y::Bottom, 1)
		]);
		assert_eq!(l.rows[1].segments, [
			s(0, Y::Top, 0, Y::Bottom, 0),
			s(1, Y::Top, 1, Y::Mid, 1),
			s(1, Y::Mid, 1, Y::Bottom, 1),
		]);
		assert_eq!(l.rows[1].color, 1);
		// The merge lane opened without an author: its first commit shows one.
		assert!(l.rows[1].avatar);
		assert_eq!(l.rows[3].segments, [s(0, Y::Top, 0, Y::Mid, 0), s(1, Y::Top, 0, Y::Mid, 1)]);
		assert_continuous(&l);
	}

	#[test]
	fn head_trunk_keeps_lane_zero_under_newer_branches() {
		let commits = [c("f2", &["f1"]), c("f1", &["r"]), c("h", &["r"]), c("r", &[])];
		let pinned = layout(&commits, Some("h"));
		assert_eq!(lanes(&pinned), [1, 1, 0, 0]);
		assert_eq!(pinned.rows[3].segments, [s(0, Y::Top, 0, Y::Mid, 0), s(1, Y::Top, 0, Y::Mid, 1)]);
		assert_continuous(&pinned);
		let free = layout(&commits, None);
		assert_eq!(lanes(&free), [0, 0, 1, 0]);
		assert_continuous(&free);
	}

	#[test]
	fn branches_sharing_a_parent_elbow_into_its_node() {
		let commits = [c("x", &["p"]), c("y", &["p"]), c("z", &["p"]), c("p", &[])];
		let l = layout(&commits, Some("x"));
		assert_eq!(lanes(&l), [0, 1, 2, 0]);
		assert_eq!(l.rows[3].segments, [
			s(0, Y::Top, 0, Y::Mid, 0),
			s(1, Y::Top, 0, Y::Mid, 1),
			s(2, Y::Top, 0, Y::Mid, 2),
		]);
		assert_eq!(l.width, 3);
		assert_continuous(&l);
	}

	#[test]
	fn octopus_merge_fans_out_one_lane_per_parent() {
		let commits =
			[c("m", &["a", "b", "c"]), c("c", &["r"]), c("b", &["r"]), c("a", &["r"]), c("r", &[])];
		let l = layout(&commits, Some("m"));
		assert_eq!(lanes(&l), [0, 2, 1, 0, 0]);
		assert!(l.rows[0].merge);
		assert_eq!(l.rows[0].segments, [
			s(0, Y::Mid, 0, Y::Bottom, 0),
			s(0, Y::Mid, 1, Y::Bottom, 1),
			s(0, Y::Mid, 2, Y::Bottom, 2),
		]);
		assert_eq!(l.width, 3);
		assert_continuous(&l);
	}

	#[test]
	fn merge_parent_already_expected_joins_that_lane() {
		// `b` is expected by lane 1 (tip `t`) when `m` merges it.
		let commits = [c("t", &["b"]), c("m", &["a", "b"]), c("b", &["a"]), c("a", &[])];
		let l = layout(&commits, Some("m"));
		assert_eq!(lanes(&l), [1, 0, 1, 0]);
		assert_eq!(l.rows[1].segments, [
			s(1, Y::Top, 1, Y::Bottom, 1),
			s(0, Y::Mid, 0, Y::Bottom, 0),
			s(0, Y::Mid, 1, Y::Bottom, 1),
		]);
		assert_eq!(l.width, 2);
		assert_continuous(&l);
	}

	#[test]
	fn missing_parents_run_to_the_bottom_edge() {
		let commits = [c("m", &["gone1", "gone2"]), c("d", &["gone3"])];
		let l = layout(&commits, Some("m"));
		assert_eq!(lanes(&l), [0, 2]);
		assert_eq!(l.rows[1].segments, [
			s(0, Y::Top, 0, Y::Bottom, 0),
			s(1, Y::Top, 1, Y::Bottom, 1),
			s(2, Y::Mid, 2, Y::Bottom, 2),
		]);
		assert_eq!(l.width, 3);
		assert_continuous(&l);
	}

	#[test]
	fn freed_lanes_are_reused() {
		let commits = [
			c("m2", &["m1", "f2"]),
			c("f2", &["m1"]),
			c("m1", &["a", "f1"]),
			c("f1", &["a"]),
			c("a", &[]),
			c("orphan", &[]),
		];
		let l = layout(&commits, Some("m2"));
		assert_eq!(lanes(&l), [0, 1, 0, 1, 0, 0]);
		// `f2`'s lane ends in `m1`, whose merge reopens lane 1 for `f1`.
		assert_eq!(l.rows[2].segments, [
			s(0, Y::Top, 0, Y::Mid, 0),
			s(1, Y::Top, 0, Y::Mid, 1),
			s(0, Y::Mid, 0, Y::Bottom, 0),
			s(0, Y::Mid, 1, Y::Bottom, 1),
		]);
		assert_eq!(l.rows[5].segments, []);
		assert_eq!(l.width, 2);
		assert_continuous(&l);
	}

	#[test]
	fn avatars_mark_same_author_runs_per_lane() {
		let commits = [
			by("c3", &["c2"], "ann"),
			by("c2", &["c1"], "ann"),
			by("c1", &["c0"], "bob"),
			by("c0", &[], "ann"),
		];
		let l = layout(&commits, Some("c3"));
		assert_eq!(l.rows.iter().map(|r| r.avatar).collect::<Vec<_>>(), [true, false, true, true]);
	}

	/// A branchy history, newest first: `branches` concurrent branches
	/// with a merge every few commits; HEAD is branch 0's tip.
	fn synthetic(n: usize, branches: usize) -> (Vec<Commit>, String) {
		let mut heads: Vec<Option<String>> = vec![None; branches];
		let mut commits = Vec::with_capacity(n);
		let mut seed = 0x2545_f491_u64;
		for i in 0..n {
			seed = seed
				.wrapping_mul(6_364_136_223_846_793_005)
				.wrapping_add(1_442_695_040_888_963_407);
			let pick = usize::try_from(seed >> 33).unwrap_or(0);
			let b = pick % branches;
			let id = format!("{i:040x}");
			let mut parents: Vec<&str> = heads[b].as_deref().into_iter().collect();
			let other = (pick / branches) % branches;
			if pick % 7 == 0 && other != b {
				parents.extend(heads[other].as_deref());
			}
			let email = if pick % 3 == 0 { "ann" } else { "bob" };
			commits.push(by(&id, &parents, email));
			heads[b] = Some(id);
		}
		commits.reverse();
		let head = heads[0].clone().unwrap_or_default();
		(commits, head)
	}

	#[test]
	fn synthetic_history_stays_continuous() {
		let (commits, head) = synthetic(5_000, 8);
		let l = layout(&commits, Some(&head));
		assert_continuous(&l);
		let pinned = l.rows.iter().zip(&commits).filter(|(_, c)| c.id == head);
		assert!(pinned.into_iter().all(|(r, _)| r.lane == 0));
		assert!(l.width >= 8 && l.width < 64, "{}", l.width);
	}

	#[test]
	#[ignore = "timing: run with --release"]
	fn hundred_thousand_commits_under_a_second() {
		let (commits, head) = synthetic(100_000, 12);
		let start = Instant::now();
		let l = layout(&commits, Some(&head));
		let took = start.elapsed();
		assert_eq!(l.rows.len(), 100_000);
		assert!(took.as_secs_f64() < 1.0, "{took:?}");
		eprintln!("100k commits laid out in {took:?}, width {}", l.width);
	}
}
