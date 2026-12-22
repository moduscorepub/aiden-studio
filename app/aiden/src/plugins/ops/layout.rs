//! Arrangement helpers shared by Companion's `arrange` and `open` tools and
//! `cx.layout`/`cx:open`.

use std::path::{Path, PathBuf};

use super::Caller;
use crate::{
	layout::{Corner, Dir, Side},
	session::{Grouping, TabColor, file, hosts},
	view::Aiden,
};

/// The user's home on `host` for an explicit `~` path.
#[cfg(native)]
fn home(host: hosts::HostId) -> PathBuf {
	crate::session::Session::shell_home(host)
}

/// `~`: every host is remote to the web client, and its daemon expands it.
#[cfg(wasm)]
fn home(_: hosts::HostId) -> PathBuf {
	PathBuf::from("~")
}

/// Expands a launch directory using the target host's shell home.
pub fn launch_dir(host: hosts::HostId, cwd: Option<&Path>, fallback: &Path) -> PathBuf {
	match cwd {
		Some(path) if path == "~" => home(host),
		Some(path) => match path.strip_prefix("~") {
			Ok(rest) => home(host).join(rest),
			Err(_) => path.to_path_buf(),
		},
		None => fallback.to_path_buf(),
	}
}

/// Opens a path or URL as the window plugin API does: with a placement
/// (`how`, [`crate::plugins::how`]) a file link opens in a file block on the
/// focused block's host; anything else opens as a link.
///
/// # Errors
///
/// An unknown placement.
pub fn open(app: &mut Aiden, target: &str, how: Option<&str>) -> Result<(), String> {
	let focus = app.session.focus_id();
	if let Some(name) = how {
		let how = crate::plugins::how(name, focus).ok_or_else(|| {
			aiden_i18n::tr!(
				"cli.plugins_ops_layout.unknown_how",
				name = aiden_i18n::Arg::display(&name),
			)
		})?;
		let host = focus.map_or(hosts::LOCAL, hosts::host_of);
		let dir = focus.map_or_else(|| Path::new(""), |id| crate::view::file::pane_dir(app, id));
		let path = crate::view::file::file_url(target, host, dir).or_else(|| match focus {
			Some(id) => crate::view::file::link_path(app, id, target),
			None => Path::new(target)
				.is_absolute()
				.then(|| (PathBuf::from(target), None, None)),
		});
		if let Some((path, line, col)) = path {
			crate::view::file::open(app, file::Open {
				file: file::FileRef { host, path },
				line,
				col,
				how,
			});
			return Ok(());
		}
	}
	crate::view::open_url(app, focus.unwrap_or_default(), target, aiden_ui::Modifiers::default());
	Ok(())
}

/// Shows tab `id`, switching to its session.
///
/// # Errors
///
/// No such tab.
pub fn select_tab(app: &mut Aiden, id: u64) -> Result<(), String> {
	let index = app.session.tab_index(id).ok_or_else(|| {
		aiden_i18n::tr!("cli.plugins_ops_layout.no_tab", id = aiden_i18n::Arg::display(&id),)
	})?;
	app.session.select_tab(index);
	Ok(())
}

/// Groups arrangement edits from one Companion turn into a single Undo snapshot.
pub fn begin(app: &mut Aiden, caller: &Caller) {
	if let Caller::Companion { origin, turn } = caller
		&& app
			.companion
			.arrangement
			.as_ref()
			.is_none_or(|(old, ..)| old != turn)
	{
		app.companion.arrangement = Some((*turn, *origin, app.session.snapshot()));
	}
}

/// Parses the tab menu's color labels.
pub fn parse_color(name: &str) -> Result<TabColor, String> {
	TabColor::ALL
		.into_iter()
		.find(|c| c.key() == name)
		.ok_or_else(|| {
			aiden_i18n::tr!(
				"cli.plugins_ops_layout.unknown_tab_color",
				name = aiden_i18n::Arg::display(&name),
			)
		})
}

/// The plugin API's compact `PiP` corner key.
pub const fn corner_name(corner: Corner) -> &'static str {
	match corner {
		Corner::TopLeft => "tl",
		Corner::TopRight => "tr",
		Corner::BottomLeft => "bl",
		Corner::BottomRight => "br",
	}
}

/// The plugin API's name for the side of its frame a `PiP` stashed against.
pub const fn side_name(side: Side) -> &'static str {
	match side {
		Side::Left => "left",
		Side::Right => "right",
	}
}

/// The plugin API's name for a direction (`Dir` in `aiden.d.luau`).
pub const fn dir_name(dir: Dir) -> &'static str {
	match dir {
		Dir::Right => "right",
		Dir::Down => "down",
		Dir::Left => "left",
		Dir::Up => "up",
	}
}

/// Parses a declarative group's layout name.
pub fn grouping(name: &str) -> Result<Grouping, String> {
	match name {
		"columns" => Ok(Grouping::Columns),
		"rows" => Ok(Grouping::Rows),
		"grid" => Ok(Grouping::Grid),
		_ => Err(aiden_i18n::tr!(
			"cli.plugins_ops_layout.unknown_grouping",
			name = aiden_i18n::Arg::display(&name),
		)),
	}
}
