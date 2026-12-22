//! The command line's palette: the SGR styles `<app> help` paints its pages
//! in ([`crate::help`]) and an app's own commands share (`aiden docs`), and
//! whether stdout takes them ([`color`]).
//!
//! Styles never change the layout: whoever paints counts the plain text.

use std::{fmt::Write as _, io::IsTerminal as _};

/// Titles and section headers: bold magenta.
pub const ACCENT: &str = "1;35";
/// Literals, what is typed as is (`app`, `shot`): bold.
pub const LITERAL: &str = "1";
/// Flags (`--out`): yellow.
pub const FLAG: &str = "33";
/// Placeholders (`DIR`, `<name>`), `code` and paths: cyan.
pub const PLACEHOLDER: &str = "36";
/// Punctuation and what is there to be skipped: dim.
pub const DIM: &str = "2";
/// What a search matched: bold yellow.
pub const MARK: &str = "1;33";
/// Links: underlined.
pub const LINK: &str = "4";

/// Whether stdout takes styles.
///
/// Never under `NO_COLOR`, always under `CLICOLOR_FORCE` (not `0`), else on
/// a terminal whose `TERM` is not `dumb` (on Windows, one that says it speaks
/// VT: Windows Terminal's `WT_SESSION`, or any `TERM`).
pub fn color() -> bool {
	let set = |key: &str| std::env::var_os(key).is_some_and(|v| !v.is_empty());
	if set("NO_COLOR") {
		return false;
	}
	if std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0") {
		return true;
	}
	std::io::stdout().is_terminal()
		&& std::env::var_os("TERM").is_none_or(|term| term != "dumb")
		&& (cfg!(not(windows)) || set("WT_SESSION") || set("TERM"))
}

/// Appends `text` to `out` in style `sgr` when `color` (and `sgr` is not
/// empty), else as is.
pub fn put(out: &mut String, color: bool, sgr: &str, text: &str) {
	if color && !sgr.is_empty() && !text.is_empty() {
		let _ = write!(out, "\x1b[{sgr}m{text}\x1b[0m");
	} else {
		out.push_str(text);
	}
}
