//! The Directory widget in the bar: where the focused pane is, in the
//! window's own words (dim parents, a strong leaf, as the pane headers and
//! the status line name a place).
//!
//! - **Place** (`place`, the default): the place's icon (a folder, home, a
//!   linked worktree's tree, a scratch directory's trash, a remote host's
//!   server) and the place as the window names it (`aiden`, `scratch-1/logs`,
//!   `~/notes`), long ones folded in the middle (`aiden-files/…/src/view`). It
//!   is what the pane headers say, so the widget reads as their stand-in while
//!   they are off.
//! - **Repository** (`repo`): inside a git checkout, the repository and where
//!   in it the pane is (`aiden › app/aiden`); elsewhere, the place.
//! - **Folder** (`leaf`): the icon and the folder's name alone, the narrowest.
//! - **Full path** (`path`): the whole `~`-abbreviated path, folded in the
//!   middle past three parents (`~/…/crates/aiden/src`).
//!
//! A pane on another machine leads with that machine's name in a small tag.
//! Each style keeps one shape of elements whatever the folder (parts it
//! doesn't need are empty or `.off`), so moving about updates the text in
//! place. A focused image or 3D model block shows its file's facts instead
//! (the generic face).
//!
//! Styles: `styles/skins/cwd.css`.

use std::path::Path;

use aiden_i18n::tr;
use aiden_studio_icons::Icon;

use super::{Cx, Face, StyleDef};
use crate::{
	view::widgets::{
		draw::{Glyph, Tree},
		tree::El,
	},
	widgets::Builtin,
};

/// Its styles, the default first.
pub const STYLES: &[StyleDef] = &[
	StyleDef { word: "place", label: "widgets.skins_cwd.place" },
	StyleDef { word: "repo", label: "widgets.skins_cwd.repository" },
	StyleDef { word: "leaf", label: "widgets.skins_cwd.folder" },
	StyleDef { word: "path", label: "widgets.skins_cwd.full_path" },
];

/// What it shows in style `style` (a word of [`STYLES`]).
pub fn face(cx: &Cx<'_>, style: &str) -> Face {
	let s = &cx.app.session;
	let Some(pane) = s.focused().filter(|p| !p.is_companion()) else {
		return Face::Tree(Tree::default());
	};
	let ui = &cx.app.ui;
	let file = cx
		.app
		.stage
		.registered::<aiden_editor::FileHandle>(pane.id)
		.and_then(|handle| handle.view(ui))
		.is_some_and(|v| v.image_facts(ui).is_some() || v.model_facts(ui).is_some());
	if file {
		return super::generic(cx, Builtin::Cwd, "text");
	}
	let place = s.place(pane);
	if place.path.is_empty() {
		return Face::Tree(Tree::default());
	}
	let host = s
		.remote_host_of(pane.id)
		.map(|h| h.name.clone())
		.or_else(|| pane.dir.host.clone());
	let icon = if host.is_some() {
		Icon::Server
	} else if place.path == "~" {
		Icon::Home
	} else {
		place.icon
	};
	let title = match &host {
		Some(host) => tr!(
			"widgets.skins_cwd.on",
			value = aiden_i18n::Arg::display(&place.path),
			host = aiden_i18n::Arg::display(&host),
		),
		None => place.path.clone(),
	};
	let tag = El::span("wg-cwd-host")
		.class_if("off", host.is_none())
		.text(host.unwrap_or_default());
	let ico = El::icon("wg-ico wg-cwd-ico", Glyph::Icon(icon));
	let els = match style {
		"repo" => match repo(cx, &pane.dir.path) {
			Some((name, at)) => vec![
				ico,
				tag,
				El::span("wg-cwd-p").kids([
					El::span("wg-cwd-repo").text(name),
					El::span("wg-cwd-sep")
						.class_if("off", at.is_empty())
						.text("›"),
					El::span("wg-cwd-in").text(at),
				]),
			],
			None => vec![ico, tag, crumbs(&place.label, 1)],
		},
		"leaf" => vec![ico, tag, El::span("wg-cwd-leaf").text(leaf(&place.path))],
		"path" => vec![tag, crumbs(&place.path, 3)],
		_ => vec![ico, tag, crumbs(&place.label, 1)],
	};
	Face::Tree(Tree { els, title, ..Tree::default() })
}

/// `path` as dim parents and a strong leaf, folded in the middle when it
/// has more than `keep` + 1 parents (the first kept, `…/`, the last
/// `keep`): `.wg-cwd-p` > head · gap · mid · leaf, one shape for any path.
fn crumbs(path: &str, keep: usize) -> El {
	let (dir, leaf) = match path.rfind('/') {
		Some(i) if i + 1 < path.len() => path.split_at(i + 1),
		_ => ("", path),
	};
	let parts: Vec<&str> = dir.split_inclusive('/').collect();
	let (head, mid, folded) = if parts.len() > keep + 1 {
		(parts[0].to_owned(), parts[parts.len() - keep..].concat(), true)
	} else {
		(dir.to_owned(), String::new(), false)
	};
	El::span("wg-cwd-p").kids([
		El::span("wg-cwd-dim wg-cwd-head").text(head),
		El::span("wg-cwd-dim wg-cwd-gap")
			.class_if("off", !folded)
			.text("…/"),
		El::span("wg-cwd-dim").text(mid),
		El::span("wg-cwd-leaf").text(leaf),
	])
}

/// The last folder of `path` (`~` and `/` are their own).
fn leaf(path: &str) -> &str {
	match path.rfind('/') {
		Some(i) if i + 1 < path.len() => &path[i + 1..],
		_ => path,
	}
}

/// The git checkout folder `dir` is in, when the focused pane is in one:
/// its name and where in it `dir` is (`app/aiden`, empty at its root).
fn repo(cx: &Cx<'_>, dir: &Path) -> Option<(String, String)> {
	let root = crate::view::git::focused_root(cx.app)?.root;
	let name = root.file_name()?.to_string_lossy().into_owned();
	// The root is spelled with symlinks followed; the pane's directory may
	// not be: past an exact prefix, the nearest folder of the root's name.
	let base = if dir.starts_with(&root) {
		root.as_path()
	} else {
		dir.ancestors()
			.find(|a| a.file_name().is_some_and(|n| n.to_string_lossy() == name))?
	};
	let at = dir.strip_prefix(base).ok()?.to_string_lossy().into_owned();
	Some((name, at))
}
