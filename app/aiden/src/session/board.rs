//! Board blocks: panes holding a Markdown task file (a repo's `TODO.md`, an
//! Obsidian Kanban board, any `.md` with `- [ ]` items) as a kanban board or
//! a todo list, among the terminals.
//!
//! The session keeps only what a block is and how it is shown
//! ([`BoardBlock`]: the file, the view and whether done cards hide), which
//! every window shows the same and the published structure of the block's
//! host restores. The file is on that host. The loaded board, selection,
//! filter and undo history are each window's (`crate::view::board`), which
//! reads and writes the file through the host's file hub. The file is the
//! source of truth: every edit is saved at once.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use aiden_window::grammar::Grammar;

use super::{
	Body, Pane, Session,
	file::Where,
	hosts::{self, HostId},
};

/// What a board block whose path has no file name calls itself.
pub const TITLE: &str = "Board";

/// How a board block shows its file (`board view list`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Grammar)]
#[serde(rename_all = "lowercase")]
pub enum View {
	/// Lanes as columns of cards.
	#[default]
	#[op("board")]
	Board,
	/// A checklist grouped by lane.
	#[op("list")]
	List,
}

impl View {
	/// Every view, in the switch's order.
	pub const ALL: [Self; 2] = [Self::Board, Self::List];

	/// Its label.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Board => "Board",
			Self::List => "List",
		}
	}

	/// Its name in world commands and `state`.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Board => "board",
			Self::List => "list",
		}
	}

	/// The view [`View::code`] names.
	pub fn from_code(code: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|v| v.code() == code)
	}
}

/// A board block: its Markdown file and how it is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardBlock {
	/// The Markdown file.
	pub path:      PathBuf,
	/// Board or list.
	#[serde(default)]
	pub view:      View,
	/// Whether done cards are hidden.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub hide_done: bool,
}

impl BoardBlock {
	/// A block showing the board at `path`.
	pub const fn new(path: PathBuf) -> Self {
		Self { path, view: View::Board, hide_done: false }
	}

	/// What it calls itself: the file's name.
	pub fn name(&self) -> &str {
		self
			.path
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or(TITLE)
	}
}

impl Pane {
	/// A board block in `cwd` (the file's folder).
	pub(super) fn board_block(id: u64, cwd: PathBuf, block: BoardBlock) -> Self {
		Self { body: Body::Board(Box::new(block)), ..Self::new(id, cwd, None) }
	}

	/// A board block's file and view.
	pub fn board(&self) -> Option<&BoardBlock> {
		match &self.body {
			Body::Board(block) => Some(block),
			_ => None,
		}
	}

	/// A board block's file and view, mutably.
	pub fn board_mut(&mut self) -> Option<&mut BoardBlock> {
		match &mut self.body {
			Body::Board(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Opens a board block showing `path` on host `host` where `how` says
	/// (switching the window to that host); it takes focus. A board already
	/// open in a block of that host is focused instead ([`Where::Default`]).
	/// Returns the block's id, `None` when the host is not attached.
	pub fn new_board(&mut self, host: HostId, path: PathBuf, how: Where) -> Option<u64> {
		self.host(host)?;
		if self.current_host() != host {
			self.switch_host(host);
		}
		if how == Where::Default
			&& let Some(id) = self.board_showing(host, &path)
		{
			self.focus(id);
			return Some(id);
		}
		let cwd = path
			.parent()
			.filter(|p| !p.is_empty())
			.map_or_else(|| self.start_dir(), Path::to_path_buf);
		let focus = self.focus_id();
		let id = self.id_on(host);
		self.push_pane(Pane::board_block(id, cwd, BoardBlock::new(path)));
		self.put(focus, id, how);
		Some(id)
	}

	/// Host `host`'s board block in a tab showing `path`.
	fn board_showing(&self, host: HostId, path: &Path) -> Option<u64> {
		self
			.tabs
			.iter()
			.flat_map(super::Tab::blocks)
			.filter(|&id| hosts::host_of(id) == host)
			.find(|&id| {
				self
					.pane(id)
					.and_then(Pane::board)
					.is_some_and(|b| b.path == path)
			})
	}

	/// Changes board block `id` with `f`, then marks the session changed
	/// when it did.
	fn edit_board(&mut self, id: u64, f: impl FnOnce(&mut BoardBlock)) {
		let Some(block) = self.pane_mut(id).and_then(Pane::board_mut) else {
			return;
		};
		let before = block.clone();
		f(block);
		if *block != before {
			self.touch();
		}
	}

	/// Shows board block `id` as `view`.
	pub fn set_board_view(&mut self, id: u64, view: View) {
		self.edit_board(id, |b| b.view = view);
	}

	/// Hides (or shows) board block `id`'s done cards.
	pub fn set_board_hide_done(&mut self, id: u64, hide: bool) {
		self.edit_board(id, |b| b.hide_done = hide);
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{BoardBlock, TITLE, View};
	use crate::session::{
		Pane, Session,
		file::Where,
		hosts::{self, LOCAL},
	};

	#[test]
	fn blocks_round_trip_and_minimal_ones_take_defaults() {
		let block = BoardBlock {
			view: View::List,
			hide_done: true,
			..BoardBlock::new(PathBuf::from("/work/TODO.md"))
		};
		assert_eq!(block.name(), "TODO.md");
		let back: BoardBlock =
			serde_json::from_str(&serde_json::to_string(&block).expect("save")).expect("load");
		assert_eq!(back, block);
		let old: BoardBlock = serde_json::from_str(r#"{"path":"/a.md"}"#).expect("minimal");
		assert_eq!(old, BoardBlock::new(PathBuf::from("/a.md")));
		assert_eq!(BoardBlock::new(PathBuf::from("/")).name(), TITLE);
		for view in View::ALL {
			assert_eq!(View::from_code(view.code()), Some(view));
		}
	}

	#[test]
	fn opening_a_board_again_focuses_its_block_unless_asked_for_another() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let path = PathBuf::from("/work/TODO.md");
		let first = s
			.new_board(LOCAL, path.clone(), Where::Default)
			.expect("a block");
		assert_eq!(s.pane(first).map(|p| p.dir.path.clone()), Some(PathBuf::from("/work")));
		let other = s.new_board(LOCAL, PathBuf::from("/work/b.md"), Where::Default);
		assert_ne!(other, Some(first));
		assert_eq!(s.new_board(LOCAL, path.clone(), Where::Default), Some(first));
		assert_eq!(s.focus_id(), Some(first));
		let second = s.new_board(LOCAL, path, Where::Beside).expect("a block");
		assert_ne!(second, first, "an explicit placement opens another block");
		assert!(s.pane(second).and_then(Pane::board).is_some());
	}

	#[test]
	fn a_host_not_attached_opens_no_board() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let panes = s.panes.len();
		assert_eq!(s.new_board(3, PathBuf::from("/work/TODO.md"), Where::Default), None);
		assert_eq!(s.panes.len(), panes);
		assert_eq!(s.current_host(), LOCAL);
	}

	#[cfg(native)]
	#[test]
	fn each_host_finds_only_its_own_board_on_a_path() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let path = PathBuf::from("/work/TODO.md");
		let here = s
			.new_board(LOCAL, path.clone(), Where::Default)
			.expect("this machine");
		let host = s.stage_host("me@example.com").expect("a host");
		let there = s
			.new_board(host, path.clone(), Where::Default)
			.expect("the host's block");
		assert_ne!(there, here, "the same path on another host is another file");
		assert_eq!((hosts::host_of(there), s.current_host()), (host, host));
		assert_eq!(s.new_board(host, path.clone(), Where::Default), Some(there));
		assert_eq!(s.new_board(LOCAL, path, Where::Default), Some(here));
		assert_eq!(s.current_host(), LOCAL);
	}

	#[test]
	fn setters_change_the_block() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let id = s
			.new_board(LOCAL, PathBuf::from("/work/TODO.md"), Where::Default)
			.expect("a block");
		s.set_board_view(id, View::List);
		s.set_board_hide_done(id, true);
		let block = s.pane(id).and_then(Pane::board).expect("block");
		assert_eq!((block.view, block.hide_done), (View::List, true));
	}
}
