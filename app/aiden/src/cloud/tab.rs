//! The tab a Send carries: its panes in reading order, the checkouts they
//! work in, where each starts on the machine and the shape of its splits.
//!
//! [`plan`] reads what the window sees of a tab ([`Seen`] for each leaf of
//! its split tree): every distinct git root becomes a checkout (a root
//! inside another travels with the outer one), sent to the root's
//! home-relative path on the machine (`~/<name>` outside home, made unique);
//! a pane in a checkout starts at the same place inside it there, one
//! outside any at its home-relative directory (else at home). [`Layout`]
//! keeps the splits, their ratios and the leaves' order, which the machine
//! window rebuilds with [`Layout::spec`]. [`size_for`] picks the machine size
//! a tab's resource ceilings need.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{destination, project_name};
use crate::{
	layout::{Axis, Dir, Node},
	limits::Limits,
	session::{Launch, TabColor, TabSpec},
	settings::cloud::MachineSize,
};

/// A tab's split tree, its leaves numbered in reading order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
	/// Leaf `n` (the `n`-th pane in reading order).
	Pane(usize),
	/// Two subtrees sharing an area.
	Split {
		/// Side by side or stacked.
		axis:  Axis,
		/// The first (left or top) subtree's share.
		ratio: f32,
		/// The left or top subtree.
		a:     Box<Self>,
		/// The right or bottom subtree.
		b:     Box<Self>,
	},
}

impl Layout {
	/// The layout of `node` and its pane ids in reading order (leaf `n` is
	/// the `n`-th id).
	pub fn of(node: &Node) -> (Self, Vec<u64>) {
		let mut ids = Vec::new();
		let layout = Self::numbered(node, &mut ids);
		(layout, ids)
	}

	fn numbered(node: &Node, ids: &mut Vec<u64>) -> Self {
		match node {
			Node::Leaf(id) => {
				ids.push(*id);
				Self::Pane(ids.len() - 1)
			},
			Node::Split(split) => Self::Split {
				axis:  split.axis,
				ratio: split.ratio,
				a:     Box::new(Self::numbered(&split.a, ids)),
				b:     Box::new(Self::numbered(&split.b, ids)),
			},
		}
	}

	/// The tab specification that builds this layout
	/// ([`crate::session::Session::build_tab`]), leaf `n` running
	/// `launch(n)`: its panes come out in the same reading order.
	pub fn spec(&self, name: Option<String>, launch: &mut impl FnMut(usize) -> Launch) -> TabSpec {
		let mut spec = self.spec_of(launch);
		spec.name = name;
		spec
	}

	fn spec_of(&self, launch: &mut impl FnMut(usize) -> Launch) -> TabSpec {
		match self {
			Self::Pane(n) => TabSpec { launch: launch(*n), ..TabSpec::default() },
			Self::Split { axis, ratio, a, b } => {
				let first = a.spec_of(launch);
				let second = b.spec_of(launch);
				TabSpec {
					split: Some(match axis {
						Axis::Row => Dir::Right,
						Axis::Column => Dir::Down,
					}),
					ratio: Some(*ratio),
					sides: Some(Box::new((first, second))),
					..TabSpec::default()
				}
			},
		}
	}
}

/// What the window sees of one pane of the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
	/// The pane.
	pub id:      u64,
	/// Its working directory here.
	pub cwd:     PathBuf,
	/// The git checkout `cwd` is in.
	pub root:    Option<PathBuf>,
	/// What runs in it besides its shell (a dev server, an editor), as a
	/// command line; `None` at a shell prompt or for an agent (its
	/// conversation travels).
	pub program: Option<String>,
}

/// A checkout of the tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
	/// Its root here.
	pub path: PathBuf,
	/// Its destination on the machine, home-relative (`~/work/pi`).
	pub dir:  String,
}

/// A pane of the tab, in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanPane {
	/// The pane here.
	pub id:   u64,
	/// Its working directory here.
	pub cwd:  PathBuf,
	/// Its checkout, an index into [`Plan::roots`].
	pub root: Option<usize>,
	/// Where it starts on the machine, home-relative (`~/work/pi/src`, `~`).
	pub dir:  String,
}

/// The tab to send.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
	/// Its name.
	pub name:     Option<String>,
	/// Its color.
	pub color:    Option<TabColor>,
	/// Its resource ceilings ([`size_for`]).
	pub limits:   Limits,
	/// Its splits.
	pub layout:   Layout,
	/// Which pane (reading order) has focus.
	pub focus:    usize,
	/// Its checkouts, outermost first in the order panes reach them.
	pub roots:    Vec<Root>,
	/// Its panes in reading order.
	pub panes:    Vec<PlanPane>,
	/// The programs that stop here and start fresh on the machine
	/// ([`Seen::program`]), in reading order.
	pub programs: Vec<String>,
}

impl Plan {
	/// The session's name on the machine: the first checkout's project name.
	pub fn name(&self) -> String {
		self
			.roots
			.first()
			.map_or_else(|| String::from("cloud"), |root| project_name(&root.path))
	}
}

/// What a tab sends; `None` when no pane is in a git checkout.
///
/// The tab has the tree `root`, focus `focus`, `name`, `color` and ceilings
/// `limits`; `look` tells about each pane (`None`: a pane the window doesn't
/// know, which starts at home). `home` is this machine's home folder.
pub fn plan(
	root: &Node,
	focus: u64,
	name: Option<String>,
	color: Option<TabColor>,
	limits: Limits,
	home: Option<&Path>,
	look: impl Fn(u64) -> Option<Seen>,
) -> Option<Plan> {
	let (layout, ids) = Layout::of(root);
	let seen: Vec<Seen> = ids
		.iter()
		.map(|&id| {
			look(id).unwrap_or_else(|| Seen {
				id,
				cwd: home.map_or_default(Path::to_path_buf),
				root: None,
				program: None,
			})
		})
		.collect();
	// Outermost first, so a root inside another one joins it.
	let mut found: Vec<&Path> = seen.iter().filter_map(|s| s.root.as_deref()).collect();
	found.sort_by_key(|path| path.components().count());
	let mut outer: Vec<&Path> = Vec::new();
	for path in found {
		if !outer.iter().any(|o| path.starts_with(o)) {
			outer.push(path);
		}
	}
	if outer.is_empty() {
		return None;
	}
	// In the order the panes reach them.
	let mut roots: Vec<Root> = Vec::new();
	let mut panes = Vec::with_capacity(seen.len());
	for pane in &seen {
		let checkout = pane
			.root
			.as_deref()
			.and_then(|r| outer.iter().find(|o| r.starts_with(o)).copied());
		let root = checkout.map(|path| {
			roots
				.iter()
				.position(|r| r.path == path)
				.unwrap_or_else(|| {
					let dir = unique(destination(path, home), &roots);
					roots.push(Root { path: path.to_path_buf(), dir });
					roots.len() - 1
				})
		});
		let dir = match root {
			Some(at) => under(&roots[at].dir, pane.cwd.strip_prefix(&roots[at].path).ok()),
			None => match home.and_then(|home| pane.cwd.strip_prefix(home).ok()) {
				Some(relative) => under("~", Some(relative)),
				None => String::from("~"),
			},
		};
		panes.push(PlanPane { id: pane.id, cwd: pane.cwd.clone(), root, dir });
	}
	let programs = seen.iter().filter_map(|s| s.program.clone()).collect();
	Some(Plan {
		name,
		color,
		limits,
		focus: ids.iter().position(|&id| id == focus).unwrap_or(0),
		layout,
		roots,
		panes,
		programs,
	})
}

/// `dir` unless an earlier checkout has it or nests with it, else `dir-2`,
/// `dir-3`…
fn unique(dir: String, roots: &[Root]) -> String {
	let taken = |dir: &str| {
		roots.iter().any(|r| {
			let (a, b) = (Path::new(&r.dir), Path::new(dir));
			a.starts_with(b) || b.starts_with(a)
		})
	};
	if !taken(&dir) {
		return dir;
	}
	// Every earlier checkout takes at most one of these names (its own
	// folder, or the one it is inside), so one of `roots.len() + 1` is free.
	(2..=roots.len() + 2)
		.map(|n| format!("{dir}-{n}"))
		.find(|dir| !taken(dir))
		.expect("one suffix more than there are checkouts is free")
}

/// `base` (`~`, `~/work/pi`) with `relative`'s plain components after it;
/// `base` itself when there are none or any isn't plain UTF-8.
fn under(base: &str, relative: Option<&Path>) -> String {
	let Some(relative) = relative else {
		return base.to_owned();
	};
	let mut out = base.to_owned();
	for component in relative.components() {
		match component {
			Component::Normal(part)
				if let Some(part) = part.to_str()
					&& !part.is_empty() =>
			{
				out.push('/');
				out.push_str(part);
			},
			Component::CurDir => {},
			_ => return base.to_owned(),
		}
	}
	out
}

/// The smallest machine whose vCPUs and memory cover `limits`, the largest
/// when none does; `default` for a tab without ceilings.
pub fn size_for(limits: Limits, default: MachineSize) -> MachineSize {
	if limits.is_none() {
		return default;
	}
	let cpus = limits.cpus.map_or_default(|c| c.get());
	let memory = limits.memory_mib.map_or_default(|m| m.get());
	MachineSize::ALL
		.into_iter()
		.find(|size| cpus <= size.vcpus() && memory <= size.memory_mib())
		.unwrap_or(MachineSize::Large)
}

#[cfg(test)]
mod tests {
	use std::num::{NonZeroU16, NonZeroU32};

	use super::*;
	use crate::layout::Split;

	fn split(id: u64, axis: Axis, ratio: f32, a: Node, b: Node) -> Node {
		Node::Split(Split { id, axis, ratio, a: Box::new(a), b: Box::new(b) })
	}

	fn seen(id: u64, cwd: &str, root: Option<&str>, program: Option<&str>) -> Seen {
		Seen {
			id,
			cwd: PathBuf::from(cwd),
			root: root.map(PathBuf::from),
			program: program.map(str::to_owned),
		}
	}

	#[test]
	fn a_tab_gathers_its_checkouts_panes_and_programs() {
		// pi editor | (web server / (notes shell | pi agent in a subfolder))
		let tree = split(
			100,
			Axis::Row,
			0.4,
			Node::Leaf(1),
			split(
				101,
				Axis::Column,
				0.7,
				Node::Leaf(2),
				split(102, Axis::Row, 0.5, Node::Leaf(3), Node::Leaf(4)),
			),
		);
		let panes = [
			seen(1, "/home/ada/work/pi", Some("/home/ada/work/pi"), Some("hx src/main.rs")),
			seen(2, "/home/ada/src/web/app", Some("/home/ada/src/web"), Some("npm run dev")),
			seen(3, "/home/ada/notes", None, None),
			seen(4, "/home/ada/work/pi/packages/agent", Some("/home/ada/work/pi"), None),
		];
		let plan = plan(
			&tree,
			4,
			Some(String::from("pi")),
			Some(TabColor::Teal),
			Limits::NONE,
			Some(Path::new("/home/ada")),
			|id| panes.iter().find(|p| p.id == id).cloned(),
		)
		.unwrap();
		assert_eq!(plan.roots, [
			Root { path: PathBuf::from("/home/ada/work/pi"), dir: String::from("~/work/pi") },
			Root { path: PathBuf::from("/home/ada/src/web"), dir: String::from("~/src/web") },
		]);
		let dirs: Vec<(u64, Option<usize>, &str)> = plan
			.panes
			.iter()
			.map(|p| (p.id, p.root, p.dir.as_str()))
			.collect();
		assert_eq!(dirs, [
			(1, Some(0), "~/work/pi"),
			(2, Some(1), "~/src/web/app"),
			(3, None, "~/notes"),
			(4, Some(0), "~/work/pi/packages/agent"),
		]);
		assert_eq!(plan.programs, ["hx src/main.rs", "npm run dev"]);
		assert_eq!(plan.focus, 3);
		assert_eq!(plan.name(), "pi");
		assert_eq!(Layout::of(&tree).0, plan.layout);
		assert_eq!(plan.color, Some(TabColor::Teal));
	}

	#[test]
	fn nested_roots_travel_with_the_outer_checkout() {
		let tree = split(9, Axis::Row, 0.5, Node::Leaf(1), Node::Leaf(2));
		let panes = [
			seen(1, "/w/app/vendor/lib/src", Some("/w/app/vendor/lib"), None),
			seen(2, "/w/app", Some("/w/app"), None),
		];
		let plan = plan(&tree, 1, None, None, Limits::NONE, Some(Path::new("/home/ada")), |id| {
			panes.iter().find(|p| p.id == id).cloned()
		})
		.unwrap();
		assert_eq!(plan.roots, [Root { path: PathBuf::from("/w/app"), dir: String::from("~/app") }]);
		assert_eq!(plan.panes[0].dir, "~/app/vendor/lib/src");
		assert_eq!(plan.panes[1].dir, "~/app");
	}

	#[test]
	fn checkouts_outside_home_with_one_name_get_distinct_folders() {
		let tree = split(9, Axis::Column, 0.5, Node::Leaf(1), Node::Leaf(2));
		let panes =
			[seen(1, "/a/repo", Some("/a/repo"), None), seen(2, "/b/repo", Some("/b/repo"), None)];
		let plan = plan(&tree, 1, None, None, Limits::NONE, Some(Path::new("/home/ada")), |id| {
			panes.iter().find(|p| p.id == id).cloned()
		})
		.unwrap();
		let dirs: Vec<&str> = plan.roots.iter().map(|r| r.dir.as_str()).collect();
		assert_eq!(dirs, ["~/repo", "~/repo-2"]);
		assert_eq!(plan.panes[1].dir, "~/repo-2");
	}

	#[test]
	fn panes_outside_home_start_at_home_and_a_tab_without_checkouts_has_no_plan() {
		let tree = split(9, Axis::Row, 0.5, Node::Leaf(1), Node::Leaf(2));
		let panes =
			[seen(1, "/tmp/x", None, None), seen(2, "/home/ada/w", Some("/home/ada/w"), None)];
		let home = Some(Path::new("/home/ada"));
		let plan = plan(&tree, 2, None, None, Limits::NONE, home, |id| {
			panes.iter().find(|p| p.id == id).cloned()
		})
		.unwrap();
		assert_eq!(plan.panes[0].dir, "~");
		assert_eq!(plan.panes[1].dir, "~/w");
		let lone = [seen(1, "/home/ada/notes", None, Some("vim"))];
		assert!(
			super::plan(&Node::Leaf(1), 1, None, None, Limits::NONE, home, |id| {
				lone.iter().find(|p| p.id == id).cloned()
			})
			.is_none()
		);
	}

	#[test]
	fn a_layout_numbers_its_leaves_and_rebuilds_as_a_spec_in_order() {
		let tree = split(
			7,
			Axis::Row,
			0.3,
			split(8, Axis::Column, 0.6, Node::Leaf(11), Node::Leaf(12)),
			Node::Leaf(13),
		);
		let (layout, ids) = Layout::of(&tree);
		assert_eq!(ids, [11, 12, 13]);
		let json = serde_json::to_string(&layout).unwrap();
		assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), layout);
		let spec = layout.spec(Some(String::from("tab")), &mut |n| Launch {
			cwd: Some(PathBuf::from(format!("/m/{n}"))),
			..Launch::default()
		});
		assert_eq!(spec.name.as_deref(), Some("tab"));
		assert_eq!(spec.split, Some(Dir::Right));
		assert_eq!(spec.ratio, Some(0.3));
		let (left, right) = *spec.sides.unwrap();
		assert_eq!(left.split, Some(Dir::Down));
		assert_eq!(left.ratio, Some(0.6));
		let (top, bottom) = *left.sides.unwrap();
		let cwd = |s: &TabSpec| s.launch.cwd.clone().unwrap();
		assert_eq!([cwd(&top), cwd(&bottom), cwd(&right)], [
			PathBuf::from("/m/0"),
			PathBuf::from("/m/1"),
			PathBuf::from("/m/2")
		]);
	}

	#[test]
	fn a_tabs_ceilings_pick_the_smallest_machine_that_holds_them() {
		let limits = |cpus: Option<u16>, mib: Option<u32>| Limits {
			cpus:       cpus.and_then(NonZeroU16::new),
			memory_mib: mib.and_then(NonZeroU32::new),
		};
		assert_eq!(size_for(Limits::NONE, MachineSize::Large), MachineSize::Large);
		assert_eq!(size_for(limits(Some(1), None), MachineSize::Large), MachineSize::Small);
		assert_eq!(size_for(limits(Some(2), Some(4096)), MachineSize::Default), MachineSize::Small);
		assert_eq!(size_for(limits(Some(3), None), MachineSize::Small), MachineSize::Default);
		assert_eq!(size_for(limits(None, Some(4097)), MachineSize::Small), MachineSize::Default);
		assert_eq!(size_for(limits(Some(2), Some(9000)), MachineSize::Small), MachineSize::Large);
		assert_eq!(size_for(limits(Some(64), None), MachineSize::Small), MachineSize::Large);
	}
}
