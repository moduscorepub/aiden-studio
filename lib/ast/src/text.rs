//! Abstraction over contiguous strings and [`aiden_textbuf::Rope`]s so every
//! structural query works without copying whole files.

use std::{borrow::Cow, ops::Range};

use aiden_textbuf::Rope;

/// Read-only source text backing a syntax tree.
pub trait SourceText {
	/// Total length in UTF-8 bytes.
	fn len_bytes(&self) -> usize;

	/// Total number of lines (at least 1).
	fn len_lines(&self) -> usize;

	/// Text slice for byte range `range` (clamped to valid char boundaries).
	fn slice(&self, range: Range<usize>) -> Cow<'_, str>;

	/// Text of 0-based `line`, without its trailing line ending.
	fn line_text(&self, line: usize) -> Cow<'_, str>;

	/// Byte offset where 0-based `line` starts.
	fn line_start_byte(&self, line: usize) -> usize;
}

impl SourceText for str {
	fn len_bytes(&self) -> usize {
		self.len()
	}

	fn len_lines(&self) -> usize {
		self.bytes().filter(|&b| b == b'\n').count() + 1
	}

	fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
		let start = self.floor_char_boundary(range.start.min(self.len()));
		let end = self
			.floor_char_boundary(range.end.min(self.len()))
			.max(start);
		Cow::Borrowed(&self[start..end])
	}

	fn line_text(&self, line: usize) -> Cow<'_, str> {
		let start = self.line_start_byte(line);
		let rest = &self[start..];
		let end = rest.find('\n').unwrap_or(rest.len());
		let line = rest[..end].strip_suffix('\r').unwrap_or(&rest[..end]);
		Cow::Borrowed(line)
	}

	fn line_start_byte(&self, line: usize) -> usize {
		if line == 0 {
			return 0;
		}
		let mut row = 0;
		for (i, b) in self.bytes().enumerate() {
			if b == b'\n' {
				row += 1;
				if row == line {
					return i + 1;
				}
			}
		}
		self.len()
	}
}

impl SourceText for String {
	fn len_bytes(&self) -> usize {
		self.as_str().len_bytes()
	}

	fn len_lines(&self) -> usize {
		self.as_str().len_lines()
	}

	fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
		self.as_str().slice(range)
	}

	fn line_text(&self, line: usize) -> Cow<'_, str> {
		self.as_str().line_text(line)
	}

	fn line_start_byte(&self, line: usize) -> usize {
		self.as_str().line_start_byte(line)
	}
}

impl SourceText for Rope {
	fn len_bytes(&self) -> usize {
		self.len()
	}

	fn len_lines(&self) -> usize {
		self.len_lines()
	}

	fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
		let len = self.len();
		let start = self.floor_char(range.start.min(len));
		let end = self.floor_char(range.end.min(len)).max(start);
		self.text(start..end)
	}

	fn line_text(&self, line: usize) -> Cow<'_, str> {
		if line >= self.len_lines() {
			return Cow::Borrowed("");
		}
		let range = self.line_range(line);
		self.text(range)
	}

	fn line_start_byte(&self, line: usize) -> usize {
		if line >= self.len_lines() {
			return self.len();
		}
		self.line_to_byte(line)
	}
}

impl<T: SourceText + ?Sized> SourceText for &T {
	fn len_bytes(&self) -> usize {
		(**self).len_bytes()
	}

	fn len_lines(&self) -> usize {
		(**self).len_lines()
	}

	fn slice(&self, range: Range<usize>) -> Cow<'_, str> {
		(**self).slice(range)
	}

	fn line_text(&self, line: usize) -> Cow<'_, str> {
		(**self).line_text(line)
	}

	fn line_start_byte(&self, line: usize) -> usize {
		(**self).line_start_byte(line)
	}
}
