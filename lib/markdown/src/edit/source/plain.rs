//! Document tree → the text a reader of the rendered document sees
//! ([`write_slice_plain`]): what copying rendered Markdown puts on the
//! clipboard as plain text, without the syntax the view does not draw.

use super::write::is_empty;
use crate::edit::model::{Attrs, Fragment, MarkSet, Node, NodeType, Slice};

/// Writes a slice as the rendered document reads.
///
/// Its text without
/// Markdown syntax (emphasis, code spans, link targets, heading `#`s, quote
/// `>`s, fences), blocks a blank line apart, each list item a line under
/// its drawn marker (`•`, `1.`, `☐`/`☑` for tasks) with its nested content
/// indented past it, a table as its cells' text, tab-separated, a row a
/// line, an image as its alt text and math as its TeX. Inline content is a
/// paragraph, list items a bulleted list, table rows or cells a table.
///
/// The containers a selection lies inside are not drawn around it: the
/// slice's open ancestors holding only it are left out, so a word selected
/// in a list item or a table cell is just that word.
pub fn write_slice_plain(slice: &Slice) -> String {
	let (mut content, mut open) = (&slice.content, slice.open_start.min(slice.open_end));
	while open > 0
		&& let Some(only) = content.first_child().filter(|_| content.child_count() == 1)
		&& (only.is_textblock() || only.child_count() == 1)
	{
		content = only.content();
		open -= 1;
	}
	let Some(first) = content.first_child() else {
		return String::new();
	};
	let wrap = |kind: NodeType, content: Fragment| kind.create(None, content, MarkSet::none());
	let mut w = Plain::default();
	match first.kind() {
		k if k.is_inline() => w.inline(content),
		NodeType::ListItem => w.list(&wrap(NodeType::BulletList, content.clone())),
		NodeType::TableRow => w.table(content),
		NodeType::TableHeader | NodeType::TableCell => w.row(content),
		_ => w.blocks(content, true),
	}
	w.out
}

/// The plain writer's state.
#[derive(Default)]
struct Plain {
	/// The output.
	out:    String,
	/// What every new line starts with once text is written on it: the
	/// marker widths of the list items around.
	indent: String,
	/// A line was started and holds nothing yet (its indent is pending).
	fresh:  bool,
}

impl Plain {
	/// Ends the line.
	fn newline(&mut self) {
		self.out.push('\n');
		self.fresh = true;
	}

	/// Writes `s` (one line) after the line's indent.
	fn put(&mut self, s: &str) {
		if s.is_empty() {
			return;
		}
		if std::mem::take(&mut self.fresh) {
			self.out.push_str(&self.indent);
		}
		self.out.push_str(s);
	}

	/// Writes `text`'s lines.
	fn put_lines(&mut self, text: &str) {
		for (i, line) in text.split('\n').enumerate() {
			if i > 0 {
				self.newline();
			}
			self.put(line);
		}
	}

	/// Writes `kids` as blocks, a blank line between two when `spaced`;
	/// blocks drawing no text (empty paragraphs, rules) are skipped.
	fn blocks(&mut self, kids: &Fragment, spaced: bool) {
		let mut first = true;
		for kid in kids.iter().filter(|kid| !silent(kid)) {
			if !std::mem::take(&mut first) {
				self.newline();
				if spaced {
					self.newline();
				}
			}
			self.block(kid);
		}
	}

	/// Writes block `node`.
	fn block(&mut self, node: &Node) {
		match (node.kind(), node.attrs()) {
			(NodeType::Blockquote | NodeType::Callout, _) => self.blocks(node.content(), true),
			(NodeType::CodeBlock | NodeType::FrontMatter | NodeType::HtmlBlock, _) => {
				self.put_lines(&node.text_content());
			},
			(NodeType::MathBlock, Attrs::Tex(tex)) => self.put_lines(tex.trim()),
			(NodeType::BulletList | NodeType::OrderedList, _) => self.list(node),
			(NodeType::Table, _) => self.table(node.content()),
			// Paragraphs, headings and anything else holding inline content.
			_ => self.inline(node.content()),
		}
	}

	/// Writes list `node`: each item a line under its marker, its blocks
	/// indented past it.
	fn list(&mut self, node: &Node) {
		let (start, delim, tight) = match node.attrs() {
			Attrs::OrderedList { start, delim, tight } => {
				(Some(u64::from(*start)), char::from(*delim), *tight)
			},
			Attrs::BulletList { tight, .. } => (None, '.', *tight),
			_ => (None, '.', true),
		};
		let mut number = start;
		for (i, item) in node.content().iter().enumerate() {
			if i > 0 {
				self.newline();
			}
			let marker = match (item.attrs(), number) {
				(Attrs::ListItem { checked: Some(true) }, _) => String::from("☑"),
				(Attrs::ListItem { checked: Some(false) }, _) => String::from("☐"),
				(_, Some(number)) => format!("{number}{delim}"),
				(_, None) => String::from("•"),
			};
			self.put(&marker);
			self.put(" ");
			let width = self.indent.len();
			self
				.indent
				.extend(std::iter::repeat_n(' ', marker.chars().count() + 1));
			self.blocks(item.content(), !tight);
			self.indent.truncate(width);
			number = number.map(|n| n + 1);
		}
	}

	/// Writes table rows `rows`, a line each.
	fn table(&mut self, rows: &Fragment) {
		for (r, row) in rows.iter().enumerate() {
			if r > 0 {
				self.newline();
			}
			self.row(row.content());
		}
	}

	/// Writes table cells `cells` on one line, tab-separated (tabs and line
	/// breaks inside a cell as spaces).
	fn row(&mut self, cells: &Fragment) {
		for (c, cell) in cells.iter().enumerate() {
			if c > 0 {
				self.put("\t");
			}
			let text = cell.text_content().replace(['\t', '\n'], " ");
			self.put(&text);
		}
	}

	/// Writes inline content `content`: its text (a soft line break as the
	/// space the view draws), hard breaks as line breaks, images as their
	/// alt text, math as its TeX.
	fn inline(&mut self, content: &Fragment) {
		let count = content.child_count();
		for (i, node) in content.iter().enumerate() {
			match (node.kind(), node.attrs()) {
				(NodeType::Text, _) => {
					for (k, part) in node.text().unwrap_or_default().split('\n').enumerate() {
						if k > 0 {
							self.put(" ");
						}
						self.put(part);
					}
				},
				// A break with nothing after it draws nothing.
				(NodeType::HardBreak, _)
					if content
						.iter()
						.skip(i + 1)
						.take(count)
						.any(|n| n.kind() != NodeType::HardBreak) =>
				{
					self.newline();
				},
				(NodeType::Image, Attrs::Image(img)) => self.put(&img.alt.replace('\n', " ")),
				(NodeType::InlineMath, Attrs::Tex(tex)) => self.put(tex),
				_ => {},
			}
		}
	}
}

/// Whether block `node` draws no text to copy: an empty paragraph or a
/// thematic break.
fn silent(node: &Node) -> bool {
	is_empty(node) || node.kind() == NodeType::HorizontalRule
}
