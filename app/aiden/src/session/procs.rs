//! Task-manager blocks: panes listing the processes of their host's machine.
//!
//! This machine or a remote host's, with their CPU, memory and GPU use
//! (Activity Monitor or Task Manager as a block among the terminals).
//!
//! The session keeps only how a block arranges its table ([`ProcsBlock`]:
//! the sort and the tree mode), which every window shows the same and the
//! published structure restores; the samples, the filter and the selection
//! are each window's ([`crate::view::procs`]).

use serde::{Deserialize, Serialize};
use aiden_window::grammar::Grammar;

use super::{Body, Pane, Session};

/// What a task-manager block calls itself (its header, tab and palette rows).
pub const TITLE: &str = "Processes";

/// A column of the process table, the one it sorts by (`procs sort
/// memory`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Grammar)]
#[serde(rename_all = "lowercase")]
pub enum Column {
	/// The process name.
	#[op("name")]
	Name,
	/// The process id.
	#[op("pid")]
	Pid,
	/// The user it runs as.
	#[op("user")]
	User,
	/// CPU use.
	#[default]
	#[op("cpu")]
	Cpu,
	/// Resident memory.
	#[op("memory")]
	Memory,
	/// GPU use.
	#[op("gpu")]
	Gpu,
	/// Threads.
	#[op("threads")]
	Threads,
	/// Disk reads and writes per second.
	#[op("disk")]
	Disk,
}

impl Column {
	/// Every column, in table order.
	pub const ALL: [Self; 8] = [
		Self::Name,
		Self::Pid,
		Self::User,
		Self::Cpu,
		Self::Memory,
		Self::Gpu,
		Self::Threads,
		Self::Disk,
	];

	/// Its header label.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Name => "Name",
			Self::Pid => "PID",
			Self::User => "User",
			Self::Cpu => "% CPU",
			Self::Memory => "Memory",
			Self::Gpu => "% GPU",
			Self::Threads => "Threads",
			Self::Disk => "Disk",
		}
	}

	/// Its name in `state` and its header's class (`cpu`, `memory`, …), as
	/// world commands spell it.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Name => "name",
			Self::Pid => "pid",
			Self::User => "user",
			Self::Cpu => "cpu",
			Self::Memory => "memory",
			Self::Gpu => "gpu",
			Self::Threads => "threads",
			Self::Disk => "disk",
		}
	}

	/// The column [`Column::code`] names.
	pub fn from_code(code: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|c| c.code() == code)
	}

	/// Whether it sorts biggest first when picked: amounts do, names and
	/// ids read in order.
	pub const fn descends(self) -> bool {
		!matches!(self, Self::Name | Self::Pid | Self::User)
	}
}

/// How a task-manager block arranges its table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcsBlock {
	/// The column it sorts by.
	pub sort:       Column,
	/// Biggest (or last) first.
	#[serde(default)]
	pub descending: bool,
	/// Children nest under their parents (siblings sorted among
	/// themselves) instead of one flat list.
	#[serde(default)]
	pub tree:       bool,
}

impl ProcsBlock {
	/// A new block's arrangement: the busiest processes first.
	pub const fn new() -> Self {
		Self { sort: Column::Cpu, descending: true, tree: false }
	}

	/// Sorts by `column`: again on the sorted column flips the order,
	/// another starts in its natural order ([`Column::descends`]).
	pub fn sort_by(&mut self, column: Column) {
		if self.sort == column {
			self.descending = !self.descending;
		} else {
			self.sort = column;
			self.descending = column.descends();
		}
	}
}

impl Pane {
	/// A task-manager block in `cwd` (the directory of the pane it opened
	/// beside).
	pub(super) fn procs_block(id: u64, cwd: std::path::PathBuf, block: ProcsBlock) -> Self {
		Self { body: Body::Procs(block), ..Self::new(id, cwd, None) }
	}

	/// A task-manager block's arrangement.
	pub const fn procs(&self) -> Option<&ProcsBlock> {
		match &self.body {
			Body::Procs(block) => Some(block),
			_ => None,
		}
	}

	/// A task-manager block's arrangement, mutably.
	pub const fn procs_mut(&mut self) -> Option<&mut ProcsBlock> {
		match &mut self.body {
			Body::Procs(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Opens a task-manager block beside the focused pane, in its directory (no
	/// tab open: a tab of its own), on the current session's host, whose
	/// processes it lists; it takes focus. Returns its id.
	pub fn new_procs(&mut self) -> u64 {
		tracing::debug!(kind = "procs", "task-manager block requested");
		let cwd = self.start_dir();
		let focus = self.focus_id();
		let id = self.id();
		self.push_pane(Pane::procs_block(id, cwd, ProcsBlock::new()));
		self.open_beside(focus, id);
		id
	}

	/// Sorts task-manager block `id` by `column` ([`ProcsBlock::sort_by`]).
	pub fn sort_procs(&mut self, id: u64, column: Column) {
		if let Some(block) = self.pane_mut(id).and_then(Pane::procs_mut) {
			block.sort_by(column);
			self.touch();
		}
	}

	/// Shows task-manager block `id`'s processes as a tree or a flat list.
	pub fn set_procs_tree(&mut self, id: u64, tree: bool) {
		if let Some(block) = self.pane_mut(id).and_then(Pane::procs_mut)
			&& block.tree != tree
		{
			block.tree = tree;
			self.touch();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{Column, ProcsBlock};

	#[test]
	fn sorting_again_flips_and_a_new_column_starts_in_its_natural_order() {
		let mut block = ProcsBlock::new();
		block.sort_by(Column::Cpu);
		assert!(!block.descending, "the sorted column flips");
		block.sort_by(Column::Name);
		assert_eq!((block.sort, block.descending), (Column::Name, false), "names read A to Z");
		block.sort_by(Column::Memory);
		assert_eq!((block.sort, block.descending), (Column::Memory, true), "amounts biggest first");
	}
}
