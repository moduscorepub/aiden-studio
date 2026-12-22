//! Display formatting shared by the views: relative and absolute dates,
//! path splitting and counts (initials and mark colors are kit's
//! [`aiden_kit::initials`] / [`aiden_kit::avatar_background`]).

use jiff::{Timestamp, tz::TimeZone};

/// Uppercases a label's first character, if present.
pub(super) fn capitalize(s: &str) -> String {
	let mut chars = s.chars();
	chars
		.next()
		.map_or_default(|c| c.to_uppercase().chain(chars).collect())
}

/// Unix time `secs` in the local zone: `Mar 4, 2026 · 14:07`.
pub fn date(secs: i64) -> String {
	let Ok(ts) = Timestamp::from_second(secs) else {
		return String::new();
	};
	ts.to_zoned(zone())
		.strftime("%b %-d, %Y · %H:%M")
		.to_string()
}

/// Unix time `secs` compactly for graph rows: `14:07` today, `Mar 4` this
/// year, `Mar 4, 2024` before.
pub fn short_date(secs: i64, now: i64) -> String {
	let (Ok(ts), Ok(now)) = (Timestamp::from_second(secs), Timestamp::from_second(now)) else {
		return String::new();
	};
	let zone = zone();
	let (at, today) = (ts.to_zoned(zone.clone()), now.to_zoned(zone));
	if at.date() == today.date() {
		at.strftime("%H:%M").to_string()
	} else if at.year() == today.year() {
		at.strftime("%b %-d").to_string()
	} else {
		at.strftime("%b %-d, %Y").to_string()
	}
}

/// The zone dates show in: UTC while the harness pins the clock, so shots
/// match everywhere, as the Clock widget tells it; else the system's.
fn zone() -> TimeZone {
	if aiden_time::clock::pinned().is_some() {
		TimeZone::UTC
	} else {
		TimeZone::system()
	}
}

/// Repository root `root` for display: on this machine with the home
/// directory shortened to `~` ([`crate::session::display_path`]), as the
/// headless session's private home shows the same in every run.
pub fn root(root: &aiden_git::repos::Place) -> String {
	if crate::session::hosts::on_this_machine(root.host) {
		crate::session::display_path(&root.root)
	} else {
		root.root.display().to_string()
	}
}

/// Now as Unix seconds ([`aiden_time::clock::now`]: pinned in headless runs).
pub fn now() -> i64 {
	aiden_time::clock::now().as_second()
}

/// `path` split into its directory (with the trailing `/`, empty at the
/// root) and file name.
pub fn split_path(path: &str) -> (&str, &str) {
	match path.rfind('/') {
		Some(at) => (&path[..=at], &path[at + 1..]),
		None => ("", path),
	}
}

/// `n` with `one` or `many` (`1 file`, `3 files`).
pub fn count(n: usize, one: &str, many: &str) -> String {
	format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
	use super::{count, split_path};

	#[test]
	fn paths_split_at_the_last_slash() {
		assert_eq!(split_path("src/ui/app.rs"), ("src/ui/", "app.rs"));
		assert_eq!(split_path("README.md"), ("", "README.md"));
	}

	#[test]
	fn counts_pick_singular_or_plural() {
		assert_eq!(count(1, "file", "files"), "1 file");
		assert_eq!(count(2, "file", "files"), "2 files");
	}
}
