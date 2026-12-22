//! A document's Markdown conventions: the syntax the writer uses where the
//! tree does not record it (emphasis delimiters, hard breaks, line endings)
//! and the bullet new lists get, read off the document itself so new
//! syntax looks like the old.

use crate::{BlockKind, Marks, RunKind, SourceMap};

/// The conventions new syntax follows (the old editor's `ops::Style`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
	/// Emphasis delimiter (`*` or `_`): the document's first emphasis.
	pub em:         &'static str,
	/// Strong delimiter (`**` or `__`): the document's first strong.
	pub strong:     &'static str,
	/// Bullet for new lists (`-`, `*` or `+`): the document's first bullet
	/// list's (written lists keep their own, [`crate::edit::Attrs`]).
	pub bullet:     u8,
	/// Hard break before the line ending (`\` or two spaces): the
	/// document's first.
	pub hard_break: &'static str,
	/// Line ending (`\n` or `\r\n`): the document's dominant one.
	pub eol:        &'static str,
	/// Whether the document ends with a line ending.
	pub final_eol:  bool,
}

impl Default for Style {
	fn default() -> Self {
		Self {
			em:         "*",
			strong:     "**",
			bullet:     b'-',
			hard_break: "\\",
			eol:        "\n",
			final_eol:  true,
		}
	}
}

impl Style {
	/// The conventions `src` uses (`map` is the source map of a parse of
	/// `src`, offsets relative to it); defaults for what it never uses.
	pub fn scan(src: &str, map: &SourceMap) -> Self {
		let mut style = Self::default();
		let text = |r: &std::ops::Range<u32>| &src[r.start as usize..r.end as usize];
		let (mut em, mut strong) = (false, false);
		for pair in &map.pairs {
			if em && strong {
				break;
			}
			let open = text(&map.runs[pair.open as usize].src);
			if pair.mark == Marks::EM && !em {
				style.em = if open.starts_with('_') { "_" } else { "*" };
				em = true;
			}
			if pair.mark == Marks::STRONG && !strong {
				style.strong = if open.starts_with('_') { "__" } else { "**" };
				strong = true;
			}
		}
		if let Some(bullet) = map.blocks.iter().find_map(|b| match &b.kind {
			BlockKind::ListItem { marker, .. } => match text(marker) {
				"-" => Some(b'-'),
				"*" => Some(b'*'),
				"+" => Some(b'+'),
				_ => None,
			},
			_ => None,
		}) {
			style.bullet = bullet;
		}
		if let Some(brk) = map
			.runs
			.iter()
			.filter(|r| r.kind == RunKind::Break)
			.find_map(|r| match text(&r.src).as_bytes().first() {
				Some(b'\\') => Some("\\"),
				Some(b' ') => Some("  "),
				_ => None,
			}) {
			style.hard_break = brk;
		}
		style.endings(src);
		style
	}

	/// Reads the line-ending conventions ([`Self::eol`],
	/// [`Self::final_eol`]) off `src`.
	pub(super) fn endings(&mut self, src: &str) {
		let crlf = memchr::memmem::find_iter(src.as_bytes(), b"\r\n").count();
		let lf = memchr::memchr_iter(b'\n', src.as_bytes()).count() - crlf;
		self.eol = if crlf > lf { "\r\n" } else { "\n" };
		self.final_eol = src.ends_with(['\n', '\r']);
	}
}
