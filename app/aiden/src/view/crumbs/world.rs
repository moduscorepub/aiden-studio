//! World commands for the breadcrumb picker (see `super::super::world`).
//!
//! `crumbs open` acts on the focused file block, else the newest file block
//! of the current tab, as the `file` commands do.

use std::path::{Path, PathBuf};

use aiden_editor::Crumb;
use aiden_harness::{CommandError, Settle};
use aiden_window::grammar::Grammar;

use super::super::{
	Aiden,
	file::{self, FileRef, Open, Where},
	fileworld::FIXTURES,
};
use crate::session::Pane;

/// Settle after a command (ms): the card's arrival.
const SETTLED_MS: f64 = 350.0;

/// A `crumbs` world command.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Script {
	/// Opens `lib/editor/src/file.rs` of a fresh git checkout in a split
	/// and waits for it to load.
	///
	/// The checkout (in the temp directory, made anew) holds a few crates,
	/// docs and dotfiles, so its crumbs read `crates › editor › src`.
	#[op("crumbs fixture")]
	Fixture,
	/// Opens the picker on a crumb of the file block's toolbar: the `n`th
	/// folder crumb (0: the outermost) or the file's name.
	///
	/// As a click on it does; a crumb the toolbar left out anchors at the
	/// name.
	#[op("crumbs open {at}")]
	Open(At),
}

/// Which crumb `crumbs open` opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Grammar)]
pub enum At {
	/// The file's own name.
	#[op("file")]
	File,
	/// The `n`th folder, outermost first, from 0.
	#[op("{n}")]
	Folder(usize),
}

impl Script {
	/// Runs the command.
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		let fail = CommandError::Failed;
		match self {
			Self::Fixture => {
				let path = checkout().map_err(|e| fail(format!("crumbs fixture: {e}")))?;
				let open = Open::new(FileRef::local(&path), Where::Beside);
				if file::open_from(app, open, crate::plugins::Origin::Palette) == file::Opened::Failed {
					return Err(fail(format!("{} did not open", path.display())));
				}
				app.render();
				Ok(Settle::Until { done: settled, then: SETTLED_MS })
			},
			Self::Open(at) => {
				let block = target(app).ok_or_else(|| fail(String::from("no file block")))?;
				let at = match at {
					At::File => Crumb::File,
					At::Folder(i) => Crumb::Folder(*i),
				};
				let file = app
					.session
					.pane(block)
					.and_then(Pane::file)
					.map(|b| b.file.clone())
					.ok_or_else(|| fail(String::from("no file block")))?;
				if let Crumb::Folder(i) = at
					&& i >= app.crumbs.trail(&file).len()
				{
					return Err(fail(format!("the file has no folder crumb {i}")));
				}
				let view = app
					.stage
					.registered::<aiden_editor::FileHandle>(block)
					.and_then(|handle| handle.view(&app.ui));
				let node = view
					.and_then(|v| v.crumb(at))
					.or_else(|| view.and_then(|v| v.crumb(Crumb::File)))
					.ok_or_else(|| fail(String::from("the toolbar shows no crumbs")))?;
				super::open(app, block, at, node);
				app.render();
				Ok(Settle::Until { done: super::is_open, then: SETTLED_MS })
			},
		}
	}
}

/// The file block commands act on: the focused one, else the newest file
/// block of the current tab.
fn target(app: &Aiden) -> Option<u64> {
	file::focused(app).or_else(|| {
		blocks(app)
			.into_iter()
			.max_by_key(|&(_, at)| at)
			.map(|(id, _)| id)
	})
}

/// The current tab's file blocks, with when each was focused.
fn blocks(app: &Aiden) -> Vec<(u64, u64)> {
	let s = &app.session;
	s.tabs.get(s.nav.active).map_or_default(|tab| {
		tab.root
			.leaves()
			.into_iter()
			.filter_map(|id| s.pane(id).and_then(Pane::file).map(|b| (id, b.focused_at)))
			.collect()
	})
}

/// Whether every file block of the current tab loaded and highlighted.
fn settled(app: &Aiden) -> bool {
	blocks(app).iter().all(|&(id, _)| file::settled(app, id))
}

/// Makes the fixture checkout anew; returns the file to open.
fn checkout() -> std::io::Result<PathBuf> {
	let dir = std::env::temp_dir()
		.join("aiden-scratch")
		.join(format!("{}-crumbs", std::process::id()));
	if dir.exists() {
		std::fs::remove_dir_all(&dir)?;
	}
	let sample = aiden_harness::fixture_root!()?
		.join(FIXTURES)
		.join("sample.rs");
	let text = std::fs::read_to_string(sample)?;
	let files: [(&str, &str); 16] = [
		(".gitignore", "/target\n"),
		(".editorconfig", "root = true\n"),
		("Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
		("README.md", "# Aiden\n"),
		("docs/crumbs.md", "# Crumbs\n"),
		("crates/editor/Cargo.toml", "[package]\nname = \"editor\"\n"),
		("crates/editor/README.md", "# Editor\n"),
		("crates/editor/src/file.rs", text.as_str()),
		("crates/editor/src/host.rs", "pub trait EditorHost {}\n"),
		("crates/editor/src/lib.rs", "pub mod file;\npub mod host;\n"),
		("crates/editor/src/code/mod.rs", "//! The code view.\n"),
		("crates/editor/src/code/highlight.rs", "//! Highlighting.\n"),
		("crates/editor/src/markdown/mod.rs", "//! The Markdown view.\n"),
		("crates/editor/tests/file.rs", "#[test]\nfn opens() {}\n"),
		("crates/ui/Cargo.toml", "[package]\nname = \"ui\"\n"),
		("crates/ui/src/lib.rs", "//! The UI.\n"),
	];
	for (rel, body) in files {
		let path = dir.join(rel);
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)?;
		}
		std::fs::write(path, body)?;
	}
	git(&dir, &["init", "-q"])?;
	git(&dir, &["add", "."])?;
	git(&dir, &["commit", "-q", "-m", "fixture"])?;
	Ok(dir.join("crates/editor/src/file.rs"))
}

/// Runs git with `args` in `dir`, quietly, as a fixed user.
fn git(dir: &Path, args: &[&str]) -> std::io::Result<()> {
	let ok = std::process::Command::new("git")
		.args(["-c", "user.name=Aiden", "-c", "user.email=aiden@example.com"])
		.args(["-c", "commit.gpgsign=false"])
		.args(args)
		.current_dir(dir)
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.status()?
		.success();
	ok.ok_or_else(|| std::io::Error::other(format!("git {}", args.join(" "))))
}
