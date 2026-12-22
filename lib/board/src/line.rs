//! Line classification: the few Markdown block starts the board format reads
//! (list items, level-2 headings, fences, thematic breaks), scanned by hand.

/// Columns per tab stop.
const TAB_STOP: usize = 4;

/// The line that marks an Obsidian Kanban lane complete.
pub const COMPLETE: &str = "**Complete**";

/// Whether `line` holds nothing but spaces and tabs.
pub fn is_blank(line: &str) -> bool {
	line.bytes().all(|b| b == b' ' || b == b'\t')
}

/// Whether `line` starts with a space or a tab.
pub const fn is_indented(line: &str) -> bool {
	matches!(line.as_bytes().first(), Some(b' ' | b'\t'))
}

/// Whether `line` is the `**Complete**` marker of a done lane.
pub fn is_complete(line: &str) -> bool {
	line.trim() == COMPLETE
}

/// How many lines at the end of `lines` are blank.
pub fn trailing_blanks<S: AsRef<str>>(lines: &[S]) -> usize {
	lines
		.iter()
		.rev()
		.take_while(|line| is_blank(line.as_ref()))
		.count()
}

/// The columns `s` spans from column 0, tabs advancing to the next stop.
pub fn width(s: &str) -> usize {
	s.bytes().fold(0, |col, b| {
		if b == b'\t' {
			col + TAB_STOP - col % TAB_STOP
		} else {
			col + 1
		}
	})
}

/// `line` without its leading spaces and tabs.
pub fn content(line: &str) -> &str {
	line.trim_start_matches([' ', '\t'])
}

/// `line` past at most three spaces of indentation: where a block may start.
fn block_start(line: &str) -> Option<&str> {
	let spaces = line.bytes().take_while(|&b| b == b' ').count();
	(spaces <= 3 && !line[spaces..].starts_with('\t')).then(|| &line[spaces..])
}

/// A list item's first line.
#[derive(Clone, Copy, Debug)]
pub struct Item<'a> {
	/// The column of the bullet.
	pub indent: usize,
	/// The indentation, the bullet and the spacing after it.
	pub prefix: &'a str,
	/// The checkbox's mark, when the item is a task.
	pub mark:   Option<char>,
	/// The text after the bullet and the checkbox.
	pub text:   &'a str,
}

/// The content column of an item whose first line starts with `prefix`; a
/// bare bullet's content sits one column past it.
pub fn content_column(prefix: &str) -> usize {
	let bare = !prefix.ends_with([' ', '\t']);
	width(prefix) + usize::from(bare)
}

/// Reads `line` as a list item (`-`, `*`, `+`, `1.`, `1)`), with its checkbox
/// when it has one.
pub fn item(line: &str) -> Option<Item<'_>> {
	let lead = line.len() - content(line).len();
	let b = line.as_bytes();
	let mut i = lead;
	match b.get(i)? {
		b'-' | b'*' | b'+' => i += 1,
		b'0'..=b'9' => {
			let digits = b[i..].iter().take_while(|b| b.is_ascii_digit()).count();
			i += digits;
			if digits > 9 || !matches!(b.get(i), Some(b'.' | b')')) {
				return None;
			}
			i += 1;
		},
		_ => return None,
	}
	if i < b.len() && !matches!(b[i], b' ' | b'\t') || thematic_break(line) {
		return None;
	}
	while matches!(b.get(i), Some(b' ' | b'\t')) {
		i += 1;
	}
	let (prefix, rest) = line.split_at(i);
	let (mark, text) = match checkbox(rest) {
		Some((mark, text)) => (Some(mark), text),
		None => (None, rest),
	};
	Some(Item { indent: width(&line[..lead]), prefix, mark, text })
}

/// Splits `[m] text` (or a bare `[m]`) into the mark and the text.
fn checkbox(rest: &str) -> Option<(char, &str)> {
	let mut chars = rest.strip_prefix('[')?.chars();
	let mark = chars.next().filter(|&c| c != ']')?;
	let after = chars.as_str().strip_prefix(']')?;
	if after.is_empty() {
		Some((mark, ""))
	} else {
		after.strip_prefix(' ').map(|text| (mark, text))
	}
}

/// Whether a checkbox mark means done: `x`, `X`, or `-` (cancelled).
pub const fn is_done(mark: Option<char>) -> bool {
	matches!(mark, Some('x' | 'X' | '-'))
}

/// The title of a level-2 heading (`## Title`, closing `#`s dropped).
pub fn lane_heading(line: &str) -> Option<&str> {
	let rest = block_start(line)?.strip_prefix("##")?;
	if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
		return None;
	}
	let title = rest.trim_matches([' ', '\t']);
	let open = title.trim_end_matches('#');
	Some(if open.is_empty() {
		open
	} else if open.len() < title.len() && open.ends_with([' ', '\t']) {
		open.trim_end_matches([' ', '\t'])
	} else {
		title
	})
}

/// Whether `line` is an ATX heading of any level.
fn heading(line: &str) -> bool {
	block_start(line).is_some_and(|rest| {
		let level = rest.bytes().take_while(|&b| b == b'#').count();
		(1..=6).contains(&level) && matches!(rest.as_bytes().get(level), None | Some(b' ' | b'\t'))
	})
}

/// Whether `line` is a thematic break (`***`, `---`, `___`, spaces allowed).
pub fn thematic_break(line: &str) -> bool {
	let Some(rest) = block_start(line) else {
		return false;
	};
	let Some(c @ (b'*' | b'-' | b'_')) = rest.bytes().next() else {
		return false;
	};
	let mut count = 0;
	for b in rest.bytes() {
		match b {
			b' ' | b'\t' => {},
			b if b == c => count += 1,
			_ => return false,
		}
	}
	count >= 3
}

/// Whether `line` may continue the paragraph above it lazily: text that
/// starts no block of its own.
pub fn is_lazy(line: &str) -> bool {
	!is_blank(line)
		&& !is_indented(line)
		&& item(line).is_none()
		&& !heading(line)
		&& Fence::open(line).is_none()
		&& !thematic_break(line)
}

/// An open code fence: everything up to its closing fence is opaque.
#[derive(Clone, Copy, Debug)]
pub struct Fence {
	/// `` ` `` or `~`.
	marker: u8,
	/// How many markers opened it.
	len:    usize,
}

impl Fence {
	/// The fence `line` opens (```` ``` ```` or `~~~`, up to three spaces
	/// in).
	pub fn open(line: &str) -> Option<Self> {
		let rest = block_start(line)?;
		let marker = *rest
			.as_bytes()
			.first()
			.filter(|&&b| b == b'`' || b == b'~')?;
		let len = rest.bytes().take_while(|&b| b == marker).count();
		let backtick_info = marker == b'`' && rest[len..].contains('`');
		(len >= 3 && !backtick_info).then_some(Self { marker, len })
	}

	/// Whether `line` closes this fence.
	pub fn closes(self, line: &str) -> bool {
		block_start(line).is_some_and(|rest| {
			let len = rest.bytes().take_while(|&b| b == self.marker).count();
			len >= self.len && is_blank(&rest[len..])
		})
	}
}

/// The task items of a card's body, by line index, skipping fenced code.
pub fn tasks(body: &[String]) -> impl Iterator<Item = (usize, Item<'_>)> {
	let mut fence: Option<Fence> = None;
	body.iter().enumerate().filter_map(move |(i, line)| {
		let content = content(line);
		if let Some(open) = fence {
			if open.closes(content) {
				fence = None;
			}
			return None;
		}
		fence = Fence::open(content);
		if fence.is_some() {
			return None;
		}
		item(line)
			.filter(|item| item.mark.is_some())
			.map(|item| (i, item))
	})
}

/// The leading whitespace every non-blank line of `lines` shares, or `None`
/// when all are blank.
pub fn common_indent(lines: &[String]) -> Option<&str> {
	let mut common: Option<&str> = None;
	for line in lines.iter().filter(|line| !is_blank(line)) {
		let lead = &line[..line.len() - content(line).len()];
		common = Some(match common {
			None => lead,
			Some(prev) => {
				let shared = prev
					.bytes()
					.zip(lead.bytes())
					.take_while(|(a, b)| a == b)
					.count();
				&prev[..shared]
			},
		});
	}
	common
}
