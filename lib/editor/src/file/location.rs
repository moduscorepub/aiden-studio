//! The location field and the paths, positions and links it reads.

use super::*;

/// Leaves the location field: the location shows as text again.
pub(super) fn close_location(ui: &mut UiDocument, root: NodeId) {
	FileHandle::from_root(root).with_view(ui, |ui, view| {
		ui.remove_class(view.head.bar, "loc-edit");
	});
}

/// The location field's keys: ⏎ opens the typed path in this block, or
/// goes to `:line[:col]`; Esc puts the path back. Either way the text takes
/// focus again.
pub(super) fn location_key(ui: &mut UiDocument, root: NodeId, ev: &mut Event) {
	let key = ev.key;
	let Some((bar, field)) =
		FileHandle::from_root(root).with_view(ui, |_, view| (view.head.bar, view.head.loc_in))
	else {
		return;
	};
	match key {
		Some(Key::Enter) => {
			ev.prevent();
			let text = ui.input_value(field).to_owned();
			ui.remove_class(bar, "loc-edit");
			FileHandle::from_root(root).with_view(ui, |ui, view| {
				view.focus(ui);
			});
			if let Some(target) = location_target(&text) {
				ui.emit(root, EditorAction::Open { target, mods: aiden_ui::Modifiers::default() });
			}
		},
		Some(Key::Escape) => {
			ev.prevent();
			ev.stop();
			ui.remove_class(bar, "loc-edit");
			FileHandle::from_root(root).with_view(ui, |ui, view| {
				view.focus(ui);
			});
		},
		_ => {},
	}
}

/// What the location field's text asks for: `:line[:col]` in this file,
/// else a path (with an optional `:line[:col]` suffix).
pub fn location_target(text: &str) -> Option<OpenTarget> {
	let text = text.trim();
	if text.is_empty() {
		return None;
	}
	let (path, line, col) = split_position(text);
	Some(OpenTarget::Path { path: path.to_owned(), line, col, fragment: None })
}

/// Splits `path[:line[:col]]` or `path:start-end` (a range names its first
/// line; a bare `:line[:col]` has an empty path).
pub fn split_position(text: &str) -> (&str, Option<u32>, Option<u32>) {
	let mut parts = text.rsplitn(3, ':');
	let last = parts.next().unwrap_or_default();
	let mid = parts.next();
	let first = parts.next();
	let number = last.parse::<u32>().ok();
	match (first, mid, number) {
		(Some(path), Some(line), Some(col)) if line.parse::<u32>().is_ok() => {
			(path, line.parse().ok(), Some(col))
		},
		(_, Some(_), _) if let Some(line) = number.or_else(|| range_start(last)) => {
			let cut = text.len() - last.len() - 1;
			(&text[..cut], Some(line), None)
		},
		_ => (text, None, None),
	}
}

/// Whether `target` starts with a URL scheme.
///
/// A scheme (RFC 3986) is a letter, then letters, digits, `+`, `-` or `.`,
/// then `:`. A single letter is a
/// Windows drive (`C:\x`, `C:/x`), so a path; so is a file name with an
/// extension and only a position after the colon (`notes.md:3`,
/// `a.rs:10:5`, `a.rs:10-20`, see [`split_position`]): it reads like a
/// scheme, but no URL is a dotted scheme followed by nothing but numbers.
pub fn has_scheme(target: &str) -> bool {
	target.split_once(':').is_some_and(|(scheme, _)| {
		scheme.len() > 1
			&& scheme.starts_with(|c: char| c.is_ascii_alphabetic())
			&& scheme
				.chars()
				.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
			&& !(scheme.contains('.') && file_position(target, scheme))
	})
}

/// Whether `target` is the file name `name` then only a `:line[:col]` or
/// `:start-end` position (and maybe a `#fragment`).
fn file_position(target: &str, name: &str) -> bool {
	let target = target.split_once('#').map_or(target, |(t, _)| t);
	let (path, line, _) = split_position(target);
	line.is_some() && path == name
}

/// The path, line and column a link `href` without a scheme names: the path
/// is `%XX`-decoded, its `:line[:col]` suffix or else the `#L12`, `#L12C4`
/// or `#12` fragment gives the position.
pub fn path_link(href: &str) -> (String, Option<u32>, Option<u32>) {
	let (path, fragment) = href
		.split_once('#')
		.map_or((href, None), |(p, f)| (p, Some(f)));
	let decoded = aiden_encoding::percent::decode_str(path).unwrap_or(Cow::Borrowed(path));
	let (path, line, col) = split_position(&decoded);
	if line.is_some() {
		return (path.to_owned(), line, col);
	}
	let (line, col) = fragment.map_or_default(fragment_position);
	(decoded.into_owned(), line, col)
}

/// The first line of a `start-end` range (`10-20`).
fn range_start(range: &str) -> Option<u32> {
	let (start, end) = range.split_once('-')?;
	end.parse::<u32>().ok()?;
	start.parse().ok()
}

/// The line and column a URL fragment names (`L12`, `L12C4`, `12`, `L12:4`;
/// a range `L10-L20` or `L10-20` names its first line); none for any other
/// fragment.
pub fn fragment_position(fragment: &str) -> (Option<u32>, Option<u32>) {
	let f = fragment.trim_start_matches(['L', 'l']);
	let f = f.split_once('-').map_or(f, |(start, _)| start);
	let (line, col) = f
		.split_once(['C', 'c', ':'])
		.map_or((f, None), |(l, c)| (l, Some(c)));
	(line.parse().ok(), col.and_then(|c| c.parse().ok()))
}

/// A `file://` URL's path as a local path: on Windows `/C:/x` (or `/C:\x`)
/// names the drive's `C:/x`.
pub fn drive_path(path: &str) -> &str {
	let bytes = path.as_bytes();
	if bytes.len() >= 3
		&& bytes[0] == b'/'
		&& bytes[1].is_ascii_alphabetic()
		&& bytes[2] == b':'
		&& bytes.get(3).is_none_or(|&b| b == b'/' || b == b'\\')
	{
		&path[1..]
	} else {
		path
	}
}
