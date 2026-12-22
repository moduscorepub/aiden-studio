//! Process list/tree arrangement shared by `cx.procs` and standalone
//! `procs` capability handles; UI block sorting, filtering, selection, and
//! cell formatting live in `ui.luau`.

use std::{
	cmp::Ordering,
	collections::{HashMap, HashSet},
};

use aiden_procs::Proc;

use crate::session::procs::{Column, ProcsBlock};

/// One shown row: a process and where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
	/// The process's index in the snapshot.
	pub at:      usize,
	/// Its depth in the tree (0 in a flat list).
	pub depth:   u16,
	/// It has children shown (or folded away) under it.
	pub kids:    bool,
	/// How many children it has (the phone says so under a folded parent).
	pub helpers: u32,
	/// It shows only as the ancestor of a match of the filter.
	pub context: bool,
}

/// The rows `procs` shows as `block` arranges them, keeping those that
/// match `filter` (lowercase; empty keeps all): a flat list sorted by the
/// block's column, or a tree whose siblings sort among themselves, folded
/// under the parents in `shut`. Filtering a tree keeps each match's
/// ancestors (as context) and unfolds everything.
pub fn arrange(procs: &[Proc], block: ProcsBlock, filter: &str, shut: &HashSet<u32>) -> Vec<Row> {
	arrange_selected(
		procs,
		block,
		Selection {
			matched:  procs.iter().map(|p| matches(p, filter)).collect(),
			filtered: !filter.is_empty(),
		},
		shut,
	)
}

/// A process selection, whether filtered (to retain and unfold matching
/// ancestors).
pub struct Selection {
	/// Which process indices match.
	pub matched:  Vec<bool>,
	/// A filter is active.
	pub filtered: bool,
}

/// Arranges a checked selection with the same column order and tree as the
/// process table.
pub fn arrange_selected(
	procs: &[Proc],
	block: ProcsBlock,
	selection: Selection,
	shut: &HashSet<u32>,
) -> Vec<Row> {
	// Names fold case once per arrangement, not once per comparison.
	let names: Vec<String> = if block.sort == Column::Name {
		procs.iter().map(|p| p.name.to_lowercase()).collect()
	} else {
		Vec::new()
	};
	let order = |&a: &usize, &b: &usize| compare(procs, &names, a, b, block);
	let matched = selection.matched;
	if !block.tree {
		let mut at: Vec<usize> = (0..procs.len()).filter(|&i| matched[i]).collect();
		at.sort_by(order);
		return at
			.into_iter()
			.map(|at| Row { at, depth: 0, kids: false, helpers: 0, context: false })
			.collect();
	}
	let index: HashMap<u32, usize> = procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
	let parent = |i: usize| {
		procs[i]
			.parent
			.filter(|&pp| pp != procs[i].pid)
			.and_then(|pp| index.get(&pp).copied())
	};
	// Kept: every match and, while filtering, its ancestors.
	let mut kept = matched.clone();
	if selection.filtered {
		for i in (0..procs.len()).filter(|&i| matched[i]) {
			let mut at = parent(i);
			let mut steps = 0;
			while let Some(p) = at.filter(|&p| !kept[p] && steps < procs.len()) {
				kept[p] = true;
				at = parent(p);
				steps += 1;
			}
		}
	}
	let mut kids: Vec<Vec<usize>> = vec![Vec::new(); procs.len()];
	let mut roots = Vec::new();
	for i in (0..procs.len()).filter(|&i| kept[i]) {
		match parent(i) {
			Some(p) if kept[p] => kids[p].push(i),
			_ => roots.push(i),
		}
	}
	roots.sort_by(order);
	for list in &mut kids {
		list.sort_by(order);
	}
	let mut rows = Vec::with_capacity(roots.len());
	let mut seen = vec![false; procs.len()];
	// Folded subtrees are walked too (unshown), so only a loop no root
	// reaches is left unseen.
	let mut walk = |root: usize, rows: &mut Vec<Row>| {
		let mut stack = vec![(root, 0_u16, true)];
		while let Some((i, depth, shown)) = stack.pop() {
			if std::mem::replace(&mut seen[i], true) {
				continue;
			}
			if shown {
				rows.push(Row {
					at: i,
					depth,
					kids: !kids[i].is_empty(),
					helpers: u32::try_from(kids[i].len()).unwrap_or(u32::MAX),
					context: !matched[i],
				});
			}
			let open = shown && (selection.filtered || !shut.contains(&procs[i].pid));
			stack.extend(
				kids[i]
					.iter()
					.rev()
					.map(|&k| (k, depth.saturating_add(1), open)),
			);
		}
	};
	for root in roots {
		walk(root, &mut rows);
	}
	// Parents naming each other (a pid reused mid-sample) leave a loop no
	// root reaches: it hangs at the top level.
	let mut stray: Vec<usize> = (0..procs.len()).filter(|&i| kept[i]).collect();
	stray.sort_by(order);
	for i in stray {
		walk(i, &mut rows);
	}
	rows
}

/// Whether `p` matches `filter` (lowercase): in its name, user or command
/// line, or as the start of its id.
fn matches(p: &Proc, filter: &str) -> bool {
	if filter.is_empty() {
		return true;
	}
	let has = |text: &str| text.to_lowercase().contains(filter);
	(filter.bytes().all(|b| b.is_ascii_digit()) && p.pid.to_string().starts_with(filter))
		|| has(&p.name)
		|| p.user.as_deref().is_some_and(has)
		|| p.cmd.iter().any(|arg| has(arg))
}

/// Process `i` against `j` in `block`'s order (`names`: the lowercase
/// names when it sorts by name); ties go by id either way, so rows keep
/// their places between samples.
fn compare(procs: &[Proc], names: &[String], i: usize, j: usize, block: ProcsBlock) -> Ordering {
	let (a, b) = (&procs[i], &procs[j]);
	let key = match block.sort {
		Column::Name => names[i].cmp(&names[j]),
		Column::Pid => a.pid.cmp(&b.pid),
		Column::User => a.user.cmp(&b.user),
		Column::Cpu => a.cpu.total_cmp(&b.cpu),
		Column::Memory => a.memory.cmp(&b.memory),
		Column::Gpu => a.gpu.unwrap_or(-1.0).total_cmp(&b.gpu.unwrap_or(-1.0)),
		Column::Threads => a.threads.cmp(&b.threads),
		Column::Disk => (a.disk_read + a.disk_write).cmp(&(b.disk_read + b.disk_write)),
	};
	let key = if block.descending { key.reverse() } else { key };
	key.then(a.pid.cmp(&b.pid))
}

#[cfg(test)]
mod tests {
	use std::collections::HashSet;

	use aiden_procs::{Proc, State};

	use super::{Row, arrange};
	use crate::session::procs::{Column, ProcsBlock};

	fn proc(pid: u32, parent: u32, name: &str, cpu: f32) -> Proc {
		Proc {
			pid,
			parent: Some(parent),
			name: name.to_owned(),
			exe: None,
			cwd: None,
			cmd: vec![name.to_owned(), format!("--id={pid}")],
			user: Some(String::from("can")),
			state: State::Sleeping,
			cpu,
			memory: 0,
			gpu: None,
			gpu_memory: None,
			disk_read: 0,
			disk_write: 0,
			threads: None,
			started: 0,
			born: 0,
		}
	}

	/// launchd(1) ─ zsh(10) ─ cargo(11) ─ rustc(12); launchd ─ node(20).
	fn family() -> Vec<Proc> {
		vec![
			proc(12, 11, "rustc", 90.0),
			proc(1, 0, "launchd", 0.5),
			proc(20, 1, "node", 40.0),
			proc(10, 1, "zsh", 0.0),
			proc(11, 10, "cargo", 1.0),
		]
	}

	fn pids(procs: &[Proc], rows: &[Row]) -> Vec<(u32, u16)> {
		rows.iter().map(|r| (procs[r.at].pid, r.depth)).collect()
	}

	const BUSIEST: ProcsBlock =
		ProcsBlock { sort: Column::Cpu, descending: true, tree: false };

	#[test]
	fn a_flat_list_sorts_by_the_column_with_ties_by_id() {
		let mut procs = family();
		procs.push(proc(5, 1, "idle", 0.0));
		let rows = arrange(&procs, BUSIEST, "", &HashSet::new());
		let order: Vec<u32> = rows.iter().map(|r| procs[r.at].pid).collect();
		assert_eq!(order, [12, 20, 11, 1, 5, 10], "busiest first; 0% ties by id");
		let up = ProcsBlock { descending: false, ..BUSIEST };
		let rows = arrange(&procs, up, "", &HashSet::new());
		assert_eq!(procs[rows[0].at].pid, 5, "ascending: the idle tie still goes by id");
	}

	#[test]
	fn a_tree_nests_children_and_sorts_siblings() {
		let procs = family();
		let tree = ProcsBlock { tree: true, ..BUSIEST };
		let rows = arrange(&procs, tree, "", &HashSet::new());
		assert_eq!(pids(&procs, &rows), [(1, 0), (20, 1), (10, 1), (11, 2), (12, 3)]);
		assert!(rows[0].kids && !rows[1].kids);
	}

	#[test]
	fn a_folded_parent_hides_its_subtree_but_still_has_kids() {
		let procs = family();
		let tree = ProcsBlock { tree: true, ..BUSIEST };
		let rows = arrange(&procs, tree, "", &HashSet::from([10]));
		assert_eq!(pids(&procs, &rows), [(1, 0), (20, 1), (10, 1)]);
		assert!(rows[2].kids, "the fold keeps its chevron");
	}

	#[test]
	fn filtering_a_tree_keeps_ancestors_as_context_and_unfolds() {
		let procs = family();
		let tree = ProcsBlock { tree: true, ..BUSIEST };
		let rows = arrange(&procs, tree, "rustc", &HashSet::from([10]));
		assert_eq!(pids(&procs, &rows), [(1, 0), (10, 1), (11, 2), (12, 3)]);
		let context: Vec<bool> = rows.iter().map(|r| r.context).collect();
		assert_eq!(context, [true, true, true, false]);
	}

	#[test]
	fn the_filter_matches_names_arguments_users_and_id_prefixes() {
		let procs = family();
		let hits = |q: &str| {
			let rows = arrange(&procs, BUSIEST, q, &HashSet::new());
			let mut p: Vec<u32> = rows.iter().map(|r| procs[r.at].pid).collect();
			p.sort_unstable();
			p
		};
		assert_eq!(hits("car"), [11]);
		assert_eq!(hits("--id=2"), [20]);
		assert_eq!(hits("1"), [1, 10, 11, 12], "digits match ids by their start");
		assert_eq!(hits("can").len(), 5, "the user");
	}

	#[test]
	fn a_parent_cycle_or_self_parent_still_lists_every_process_once() {
		let procs = vec![proc(1, 1, "kernel", 0.0), proc(2, 3, "a", 0.0), proc(3, 2, "b", 0.0)];
		let tree = ProcsBlock { tree: true, ..BUSIEST };
		let rows = arrange(&procs, tree, "", &HashSet::new());
		let mut seen: Vec<u32> = rows.iter().map(|r| procs[r.at].pid).collect();
		seen.sort_unstable();
		assert_eq!(seen, [1, 2, 3]);
	}
}
