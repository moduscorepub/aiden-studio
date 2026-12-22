//! `AsciiDoc` (`.adoc`, `.asciidoc`, and non-PGP `.asc`) to GFM Markdown
//! converter for [`crate::markup::MarkupView`].
//!
//! Converts document headers (title, author and revision lines), attribute
//! definitions and substitutions, section headings, inline formatting, links,
//! cross-references, images, delimited listing/source/literal/quote/example/
//! sidebar/open/passthrough/comment blocks, admonitions, unordered/ordered/
//! checklist/description lists, `|===` tables and thematic breaks into pure
//! CommonMark + GFM Markdown (no raw HTML) rendered natively by
//! `aiden-markdown-view`.

use std::{fmt::Write as _, path::Path};

use aiden_hash::HashMap;
use aiden_markdown::anchor::{Slugger, slug};

use crate::markup::MarkupConverter;

/// PGP ASCII-armor prefix that disambiguates `.asc` signatures and keys from
/// `AsciiDoc` documents.
const PGP_PREFIX: &[u8] = b"-----BEGIN PGP";

/// Maximum nesting depth for recursive block conversion (quotes, examples,
/// sidebars, open blocks).
const MAX_BLOCK_DEPTH: usize = 16;

/// Maximum nesting depth for recursive inline formatting.
const MAX_INLINE_DEPTH: usize = 16;

/// Maximum recursion depth for attribute value expansion (breaks cycles).
const MAX_ATTR_DEPTH: usize = 8;

/// Maximum byte length of a single attribute-expanded string (guards against
/// exponential expansion on untrusted input).
const MAX_EXPANDED_BYTES: usize = 64 * 1024;

/// Maximum number of columns parsed from a table `cols` specification.
const MAX_TABLE_COLS: usize = 64;

/// `AsciiDoc` (`.adoc`, `.asciidoc`, and non-PGP `.asc`) markup converter.
pub const ASCIIDOC_CONVERTER: MarkupConverter = MarkupConverter {
	name:        "asciidoc",
	matches:     matches_asciidoc,
	to_markdown: convert_asciidoc,
};

/// Recognizes `.adoc`, `.asciidoc`, and non-PGP `.asc` text files.
fn matches_asciidoc(path: &Path, head: &[u8]) -> bool {
	let window = &head[..head.len().min(crate::SNIFF_LEN)];
	if window.contains(&0) {
		return false;
	}
	if aiden_filetype::FileType::from_path(path) == Some(aiden_filetype::FileType::AsciiDoc) {
		return true;
	}
	if path
		.extension()
		.is_some_and(|e| e.eq_ignore_ascii_case("asc"))
	{
		let trimmed = window
			.strip_prefix(b"\xef\xbb\xbf")
			.unwrap_or(window)
			.trim_ascii_start();
		let is_pgp = trimmed
			.get(..PGP_PREFIX.len())
			.is_some_and(|prefix| prefix.eq_ignore_ascii_case(PGP_PREFIX));
		return !is_pgp;
	}
	false
}

/// Converts `AsciiDoc` source `bytes` into GFM Markdown.
#[expect(clippy::unnecessary_wraps, reason = "matches `MarkupConverter::to_markdown` signature")]
fn convert_asciidoc(_path: &Path, bytes: &[u8]) -> Result<String, String> {
	let decoded = String::from_utf8_lossy(bytes);
	let src = decoded.strip_prefix('\u{feff}').unwrap_or(&decoded);
	let lines: Vec<&str> = src.lines().collect();
	let mut conv = Converter::new(&lines);
	conv.convert_document(&lines);
	Ok(conv.finish())
}

/// Resolved target of an `AsciiDoc` anchor (`[[id]]`, `[#id]`, or auto section
/// ID) for `<<anchor,label>>` cross-references.
#[derive(Clone, Debug)]
struct AnchorTarget {
	/// GitHub-compatible heading slug (`aiden_markdown::anchor::slug`).
	slug:  String,
	/// Default display text when `<<anchor>>` omits an explicit label.
	label: String,
}

/// Pending block metadata collected from lines immediately preceding a block.
#[derive(Default)]
struct BlockMeta {
	/// `.Block Title`.
	title: Option<String>,
	/// First positional style (e.g. `"source"`, `"NOTE"`, `"quote"`).
	style: Option<String>,
	/// Language for `[source,rust]` or `[,rust]`.
	lang:  Option<String>,
	/// Extra positional arguments (e.g. attribution and citation on `[quote]`).
	args:  Vec<String>,
	/// Named attributes (e.g. `cols="..."`, `options="..."`).
	named: HashMap<String, String>,
	/// Shorthand `%option` flags (e.g. `%header`, `%noheader`).
	opts:  Vec<String>,
}

impl BlockMeta {
	/// Clears all pending metadata.
	fn clear(&mut self) {
		self.title = None;
		self.style = None;
		self.lang = None;
		self.args.clear();
		self.named.clear();
		self.opts.clear();
	}

	/// Takes the pending block title, if any.
	const fn take_title(&mut self) -> Option<String> {
		self.title.take()
	}

	/// Returns the admonition callout kind if `style` names one.
	fn admonition(&self) -> Option<&'static str> {
		self.style.as_deref().and_then(admonition_kind)
	}

	/// Whether `%opt` or `options="...opt..."` is set.
	fn has_option(&self, opt: &str) -> bool {
		if self.opts.iter().any(|o| o.eq_ignore_ascii_case(opt)) {
			return true;
		}
		for key in ["options", "opts"] {
			if let Some(val) = self.named.get(key)
				&& val
					.split(',')
					.any(|item| item.trim().eq_ignore_ascii_case(opt))
			{
				return true;
			}
		}
		false
	}
}

/// Delimited block fence kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DelimKind {
	/// `----` (4+ hyphens): listing or source code block.
	Listing,
	/// `....` (4+ dots): literal block.
	Literal,
	/// `____` (4+ underscores): quote or verse block.
	Quote,
	/// `====` (4+ equals): example or admonition block.
	Example,
	/// `****` (4+ asterisks): sidebar block.
	Sidebar,
	/// `++++` (4+ pluses): passthrough or stem math block.
	Passthrough,
	/// `////` (4+ slashes): comment block.
	Comment,
	/// `--` (exactly two hyphens): open block.
	Open,
	/// `|===` (`|` followed by 3+ equals): table block.
	Table,
}

/// Column alignment in a GFM Markdown table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TableAlign {
	/// Left-aligned (`---`).
	#[default]
	Left,
	/// Center-aligned (`:---:`).
	Center,
	/// Right-aligned (`---:`).
	Right,
}

impl TableAlign {
	/// GFM delimiter cell for this alignment.
	const fn delimiter(self) -> &'static str {
		match self {
			Self::Left => "---",
			Self::Center => ":---:",
			Self::Right => "---:",
		}
	}
}

/// Active list item metadata for nested list indentation tracking.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
	/// Unordered bullet (`*`, `-`) or description list.
	Unordered,
	/// Ordered list (`.`, `1.`).
	Ordered,
}

/// Stateful `AsciiDoc` to GFM Markdown converter.
struct Converter {
	/// Document attribute map (lowercased keys).
	attrs:   HashMap<String, String>,
	/// Known section/block anchors mapped to Markdown heading slugs.
	anchors: HashMap<String, AnchorTarget>,
	/// Accumulated Markdown output.
	out:     String,
}

impl Converter {
	/// Creates a converter initialized with built-in attributes and pre-scanned
	/// section anchors from `lines`.
	fn new(lines: &[&str]) -> Self {
		let attrs = builtin_attrs();
		let anchors = prescan_anchors(lines);
		Self { attrs, anchors, out: String::new() }
	}

	/// Consumes the converter and returns normalized Markdown output.
	fn finish(mut self) -> String {
		while self.out.ends_with("\n\n") {
			self.out.pop();
		}
		self.out
	}

	/// Ensures a blank line separates blocks in `self.out` when non-empty.
	fn ensure_blank_line(&mut self) {
		if self.out.is_empty() {
			return;
		}
		if !self.out.ends_with('\n') {
			self.out.push('\n');
		}
		if !self.out.ends_with("\n\n") {
			self.out.push('\n');
		}
	}

	/// Converts a full `AsciiDoc` document (optional header + body blocks).
	fn convert_document(&mut self, lines: &[&str]) {
		let start = self.parse_header(lines);
		if start < lines.len() {
			self.convert_blocks(&lines[start..], 0);
		}
	}

	/// Parses the optional `AsciiDoc` document header (leading comments/attrs,
	/// `= Title`, author line, revision line, header attributes). Returns the
	/// line index where body content begins.
	fn parse_header(&mut self, lines: &[&str]) -> usize {
		let mut i = 0;

		// Leading blank lines, comments, attribute entries and anchor before `=
		// Title`.
		while i < lines.len() {
			let line = lines[i];
			let trimmed = line.trim();
			if trimmed.is_empty() {
				i += 1;
				continue;
			}
			if let Some((DelimKind::Comment, delim_len)) = parse_delimiter(trimmed) {
				i = skip_delimited(lines, i + 1, DelimKind::Comment, delim_len);
				continue;
			}
			if is_line_comment(trimmed) {
				i += 1;
				continue;
			}
			if let Some(next) = self.try_parse_attribute(lines, i) {
				i = next;
				continue;
			}
			if parse_anchor_line(trimmed).is_some() {
				i += 1;
				continue;
			}
			break;
		}

		// Check for level-1 document title `= Title`.
		let Some((1, raw_title)) = lines.get(i).and_then(|l| parse_heading(l)) else {
			return i;
		};
		let expanded_title = self.expand_attrs(raw_title);
		self
			.attrs
			.insert(String::from("doctitle"), expanded_title.clone());
		let rendered_title = self.format_inline_expanded(&expanded_title, 0);
		let _ = writeln!(self.out, "# {rendered_title}");
		i += 1;

		let mut author_display: Option<String> = None;
		let mut revision_display: Option<String> = None;

		// Optional author line (immediately after `= Title`, skipping comments).
		while i < lines.len() && is_line_comment(lines[i].trim()) {
			i += 1;
		}
		if let Some(&line) = lines.get(i)
			&& is_header_author_line(line)
		{
			let expanded = self.expand_attrs(line.trim());
			self.record_author_attrs(&expanded);
			author_display = Some(expanded);
			i += 1;

			// Optional revision line (immediately after author line).
			while i < lines.len() && is_line_comment(lines[i].trim()) {
				i += 1;
			}
			if let Some(&rev_line) = lines.get(i)
				&& is_header_revision_line(rev_line)
			{
				let expanded_rev = self.expand_attrs(rev_line.trim());
				self.record_revision_attrs(&expanded_rev);
				revision_display = Some(expanded_rev);
				i += 1;
			}
		}

		// Trailing header attributes & comments before the first blank line.
		while i < lines.len() {
			let trimmed = lines[i].trim();
			if trimmed.is_empty() {
				i += 1;
				break;
			}
			if let Some((DelimKind::Comment, delim_len)) = parse_delimiter(trimmed) {
				i = skip_delimited(lines, i + 1, DelimKind::Comment, delim_len);
				continue;
			}
			if is_line_comment(trimmed) {
				i += 1;
				continue;
			}
			if let Some(next) = self.try_parse_attribute(lines, i) {
				i = next;
				continue;
			}
			break;
		}

		// Render author / revision metadata byline if present.
		match (author_display, revision_display) {
			(Some(author), Some(rev)) => {
				self.ensure_blank_line();
				let _ = writeln!(self.out, "*{author} — {rev}*");
			},
			(Some(author), None) => {
				self.ensure_blank_line();
				let _ = writeln!(self.out, "*{author}*");
			},
			_ => {},
		}

		i
	}

	/// Populates `{author}`, `{email}` and `{authors}` from an author line.
	fn record_author_attrs(&mut self, line: &str) {
		self.attrs.insert(String::from("authors"), line.to_owned());
		let first = line.split(';').next().unwrap_or(line).trim();
		if let Some(lt) = first.find('<')
			&& let Some(gt) = first[lt + 1..].find('>')
		{
			let name = first[..lt].trim();
			let email = first[lt + 1..lt + 1 + gt].trim();
			if !name.is_empty() {
				self.attrs.insert(String::from("author"), name.to_owned());
			}
			if !email.is_empty() {
				self.attrs.insert(String::from("email"), email.to_owned());
			}
		} else if !first.is_empty() {
			self.attrs.insert(String::from("author"), first.to_owned());
		}
	}

	/// Populates `{revnumber}`, `{revdate}` and `{revremark}` from a revision
	/// line (`[v]number[, date][: remark]`).
	fn record_revision_attrs(&mut self, line: &str) {
		let (before_remark, remark) = match line.find(':') {
			Some(pos) => (line[..pos].trim(), Some(line[pos + 1..].trim())),
			None => (line.trim(), None),
		};
		let (number, date) = match before_remark.find(',') {
			Some(pos) => (before_remark[..pos].trim(), Some(before_remark[pos + 1..].trim())),
			None => (before_remark.trim(), None),
		};
		let num = number
			.strip_prefix('v')
			.or_else(|| number.strip_prefix('V'))
			.unwrap_or(number);
		if !num.is_empty() {
			self.attrs.insert(String::from("revnumber"), num.to_owned());
		}
		if let Some(d) = date
			&& !d.is_empty()
		{
			self.attrs.insert(String::from("revdate"), d.to_owned());
		}
		if let Some(r) = remark
			&& !r.is_empty()
		{
			self.attrs.insert(String::from("revremark"), r.to_owned());
		}
	}

	/// Converts a slice of `AsciiDoc` block lines into `self.out`.
	fn convert_blocks(&mut self, lines: &[&str], depth: usize) {
		let mut meta = BlockMeta::default();
		let mut i = 0;

		while i < lines.len() {
			let line = lines[i];
			let trimmed = line.trim();

			// Blank line resets pending block metadata.
			if trimmed.is_empty() {
				meta.clear();
				i += 1;
				continue;
			}

			// Multi-line comment block `////`.
			if let Some((DelimKind::Comment, delim_len)) = parse_delimiter(trimmed) {
				i = skip_delimited(lines, i + 1, DelimKind::Comment, delim_len);
				continue;
			}

			// Single-line comment `//`.
			if is_line_comment(trimmed) {
				i += 1;
				continue;
			}

			// Attribute definition or unset `:name: value` / `:!name:`.
			if let Some(next) = self.try_parse_attribute(lines, i) {
				i = next;
				continue;
			}

			// Conditional directives (`ifdef::`, `ifndef::`, `ifeval::`,
			// `endif::`).
			if let Some(next) = self.try_handle_directive(lines, i) {
				i = next;
				continue;
			}

			// Block anchor `[[id]]` or `[#id]` (already recorded during prescan).
			if parse_anchor_line(trimmed).is_some() {
				i += 1;
				continue;
			}

			// Block attribute list `[source,rust]`, `[NOTE]`, `[cols="1,2"]`, etc.
			if is_block_attr_line(lines, i) {
				parse_block_attr_list(trimmed, &mut meta);
				i += 1;
				continue;
			}

			// Block title `.Title` (not `. item` list or `..` / `....`).
			if let Some(title) = parse_block_title(trimmed) {
				meta.title = Some(title.to_owned());
				i += 1;
				continue;
			}

			// Thematic break `'''` or page break `<<<`.
			if is_thematic_break(trimmed) {
				self.ensure_blank_line();
				self.out.push_str("---\n");
				meta.clear();
				i += 1;
				continue;
			}

			// Section heading `=` .. `======`.
			if let Some((level, raw_title)) = parse_heading(line) {
				self.ensure_blank_line();
				for _ in 0..level {
					self.out.push('#');
				}
				self.out.push(' ');
				let formatted = self.format_inline(raw_title, 0);
				self.out.push_str(&formatted);
				self.out.push('\n');
				meta.clear();
				i += 1;
				continue;
			}

			// Block image macro `image::path[alt]`.
			if let Some((target, attrs)) = parse_block_image(trimmed) {
				self.emit_block_image(target, attrs, &mut meta);
				meta.clear();
				i += 1;
				continue;
			}

			// Delimited blocks (`----`, `....`, `____`, `====`, `****`, `++++`,
			// `--`, `|===`).
			if let Some((kind, delim_len)) = parse_delimiter(trimmed) {
				i = self.convert_delimited(lines, i + 1, kind, delim_len, &mut meta, depth);
				meta.clear();
				continue;
			}

			// Paragraph-style admonition (`NOTE: ...`, `WARNING: ...`, etc.).
			if let Some((admon, rest)) = parse_admonition_prefix(trimmed) {
				i = self.convert_admonition_paragraph(lines, i, admon, rest, &mut meta);
				meta.clear();
				continue;
			}

			// Block-style paragraph overrides (e.g. `[NOTE]` or `[source,rust]`
			// directly before an undelimited paragraph).
			if let Some(next) = self.try_convert_styled_paragraph(lines, i, &mut meta) {
				meta.clear();
				i = next;
				continue;
			}

			// Lists (unordered, checklist, ordered, description).
			if is_list_line(line) {
				i = self.convert_list(lines, i, &mut meta, depth);
				meta.clear();
				continue;
			}

			// Indented literal paragraph (starts with leading space/tab).
			if line.starts_with(' ') || line.starts_with('\t') {
				i = self.convert_literal_paragraph(lines, i, &mut meta);
				meta.clear();
				continue;
			}

			// Standard paragraph.
			i = self.convert_paragraph(lines, i, &mut meta);
			meta.clear();
		}
	}

	/// Parses an attribute entry at `lines[idx]`, updating `self.attrs` and
	/// returning the next line index.
	fn try_parse_attribute(&mut self, lines: &[&str], idx: usize) -> Option<usize> {
		let line = lines[idx].trim_end();
		let rest = line.strip_prefix(':')?;
		if rest.is_empty() || rest.starts_with(':') || rest.starts_with(' ') {
			return None;
		}
		let colon = rest.find(':')?;
		let raw_name = &rest[..colon];
		let after_colon = &rest[colon + 1..];
		// After closing `:`, must be EOL or whitespace.
		if !after_colon.is_empty() && !after_colon.starts_with([' ', '\t']) {
			return None;
		}
		let (unset, name) = if let Some(n) = raw_name.strip_prefix('!') {
			(true, n)
		} else if let Some(n) = raw_name.strip_suffix('!') {
			(true, n)
		} else {
			(false, raw_name)
		};
		if !is_valid_attr_name(name) {
			return None;
		}
		let key = name.to_ascii_lowercase();
		let mut next = idx + 1;
		if unset {
			self.attrs.remove(&key);
			return Some(next);
		}
		let mut value = after_colon.trim().to_owned();
		// Soft-wrapped attribute continuation (` \` at end of line).
		while value.ends_with(" \\") && next < lines.len() {
			value.truncate(value.len() - 2);
			let cont = lines[next].trim();
			if !value.is_empty() && !cont.is_empty() {
				value.push(' ');
			}
			value.push_str(cont);
			next += 1;
		}
		self.attrs.insert(key, value);
		Some(next)
	}

	/// Handles `ifdef::`, `ifndef::`, `ifeval::`, and `endif::` directives so
	/// raw preprocessor lines do not leak into rendered Markdown.
	fn try_handle_directive(&mut self, lines: &[&str], idx: usize) -> Option<usize> {
		let trimmed = lines[idx].trim();
		if trimmed.starts_with("endif::") && trimmed.ends_with(']') {
			return Some(idx + 1);
		}
		if trimmed.starts_with("ifeval::[") && trimmed.ends_with(']') {
			return Some(idx + 1);
		}
		let (negate, rest) = if let Some(r) = trimmed.strip_prefix("ifdef::") {
			(false, r)
		} else {
			(true, trimmed.strip_prefix("ifndef::")?)
		};
		let bracket = rest.find('[')?;
		if !rest.ends_with(']') {
			return None;
		}
		let expr = &rest[..bracket];
		let inline_body = &rest[bracket + 1..rest.len() - 1];
		let defined = self.eval_attr_condition(expr);
		let active = if negate { !defined } else { defined };
		if !inline_body.is_empty() {
			if active {
				self.ensure_blank_line();
				let rendered = self.format_inline(inline_body, 0);
				self.out.push_str(&rendered);
				self.out.push('\n');
			}
			return Some(idx + 1);
		}
		if active {
			return Some(idx + 1);
		}
		// Skip inactive block until matching `endif::`.
		let mut depth = 1_usize;
		let mut j = idx + 1;
		while j < lines.len() && depth > 0 {
			let t = lines[j].trim();
			if (t.starts_with("ifdef::") || t.starts_with("ifndef::")) && t.ends_with("[]") {
				depth += 1;
			} else if t.starts_with("endif::") && t.ends_with(']') {
				depth -= 1;
			}
			j += 1;
		}
		Some(j)
	}

	/// Evaluates an `ifdef::` / `ifndef::` attribute expression (`a,b` = OR,
	/// `a+b` = AND).
	fn eval_attr_condition(&self, expr: &str) -> bool {
		if expr.contains('+') {
			expr
				.split('+')
				.all(|a| self.attrs.contains_key(&a.trim().to_ascii_lowercase()))
		} else {
			expr
				.split(',')
				.any(|a| self.attrs.contains_key(&a.trim().to_ascii_lowercase()))
		}
	}

	/// Emits a block image `image::target[attrs]`.
	fn emit_block_image(&mut self, raw_target: &str, raw_attrs: &str, meta: &mut BlockMeta) {
		let target = self.resolve_image_path(&self.expand_attrs(raw_target));
		let expanded_attrs = self.expand_attrs(raw_attrs);
		let alt = extract_image_alt(&expanded_attrs);
		self.ensure_blank_line();
		if let Some(title) = meta.take_title() {
			let formatted = self.format_inline(&title, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}
		let _ = writeln!(self.out, "![{alt}]({target})");
	}

	/// Converts a delimited block starting at `body_start` (the line after the
	/// opening delimiter) and returns the index of the first line after the
	/// closing delimiter.
	fn convert_delimited(
		&mut self,
		lines: &[&str],
		body_start: usize,
		kind: DelimKind,
		delim_len: usize,
		meta: &mut BlockMeta,
		depth: usize,
	) -> usize {
		let mut end = body_start;
		while end < lines.len() {
			if let Some((k, len)) = parse_delimiter(lines[end].trim())
				&& k == kind
				&& len == delim_len
			{
				break;
			}
			end += 1;
		}
		let body = &lines[body_start..end];
		let next = if end < lines.len() {
			end + 1
		} else {
			lines.len()
		};

		match kind {
			DelimKind::Comment => {},
			DelimKind::Listing | DelimKind::Literal => {
				let title = meta.take_title();
				let lang = meta.lang.as_deref().unwrap_or("");
				self.emit_code_block(body, lang, title.as_deref());
			},
			DelimKind::Quote => {
				self.emit_quote_block(body, meta, depth);
			},
			DelimKind::Example => {
				if let Some(admon) = meta.admonition() {
					self.emit_callout_block(admon, body, meta.take_title().as_deref(), depth);
				} else {
					self.emit_boxed_block(body, meta.take_title().as_deref(), depth);
				}
			},
			DelimKind::Sidebar => {
				self.emit_boxed_block(body, meta.take_title().as_deref(), depth);
			},
			DelimKind::Passthrough => {
				self.emit_passthrough_block(body, meta);
			},
			DelimKind::Open => {
				self.emit_open_block(body, meta, depth);
			},
			DelimKind::Table => {
				self.emit_table(body, meta);
			},
		}

		next
	}

	/// Emits a fenced code block (choosing a backtick fence longer than any
	/// backtick run inside `body`).
	fn emit_code_block(&mut self, body: &[&str], lang: &str, title: Option<&str>) {
		self.ensure_blank_line();
		if let Some(t) = title {
			let formatted = self.format_inline(t, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}
		let fence = code_fence_for(body);
		let _ = writeln!(self.out, "{fence}{lang}");
		for line in body {
			self.out.push_str(line);
			self.out.push('\n');
		}
		let _ = writeln!(self.out, "{fence}");
	}

	/// Emits a quote or verse block (`____` or `[quote]` / `[verse]`).
	fn emit_quote_block(&mut self, body: &[&str], meta: &mut BlockMeta, depth: usize) {
		let is_verse = meta
			.style
			.as_deref()
			.is_some_and(|s| s.eq_ignore_ascii_case("verse"));
		let inner = if is_verse {
			let mut buf = String::new();
			for (idx, line) in body.iter().enumerate() {
				if !line.trim().is_empty() {
					buf.push_str(&self.format_inline(line, 0));
					if idx + 1 < body.len() && !body[idx + 1].trim().is_empty() {
						buf.push_str("  ");
					}
				}
				buf.push('\n');
			}
			buf
		} else {
			self.render_nested(body, depth)
		};

		let title = meta.take_title();
		let attribution = meta
			.args
			.first()
			.map(String::as_str)
			.filter(|s| !s.is_empty());
		let cite = meta
			.args
			.get(1)
			.map(String::as_str)
			.filter(|s| !s.is_empty());

		self.ensure_blank_line();
		if let Some(t) = title {
			let formatted = self.format_inline(&t, 0);
			let _ = writeln!(self.out, "> **{formatted}**\n>");
		}
		write_quoted(&mut self.out, inner.trim_end_matches('\n'));
		if attribution.is_some() || cite.is_some() {
			self.out.push_str(">\n> — ");
			if let Some(attr) = attribution {
				let formatted = self.format_inline(attr, 0);
				self.out.push_str(&formatted);
			}
			if let Some(c) = cite {
				if attribution.is_some() {
					self.out.push_str(", ");
				}
				let formatted = self.format_inline(c, 0);
				let _ = write!(self.out, "*{formatted}*");
			}
			self.out.push('\n');
		}
	}

	/// Emits a GFM callout (`> [!NOTE]`, `> [!WARNING]`, …) from block lines.
	fn emit_callout_block(&mut self, admon: &str, body: &[&str], title: Option<&str>, depth: usize) {
		let inner = self.render_nested(body, depth);
		self.ensure_blank_line();
		let _ = writeln!(self.out, "> [!{admon}]");
		if let Some(t) = title {
			let formatted = self.format_inline(t, 0);
			let _ = writeln!(self.out, "> **{formatted}**");
			if !inner.trim().is_empty() {
				self.out.push_str(">\n");
			}
		}
		if !inner.trim().is_empty() {
			write_quoted(&mut self.out, inner.trim_end_matches('\n'));
		}
	}

	/// Emits a generic example (`====`) or sidebar (`****`) block as a titled
	/// blockquote.
	fn emit_boxed_block(&mut self, body: &[&str], title: Option<&str>, depth: usize) {
		let inner = self.render_nested(body, depth);
		self.ensure_blank_line();
		if let Some(t) = title {
			let formatted = self.format_inline(t, 0);
			let _ = writeln!(self.out, "> **{formatted}**");
			if !inner.trim().is_empty() {
				self.out.push_str(">\n");
			}
		}
		if !inner.trim().is_empty() {
			write_quoted(&mut self.out, inner.trim_end_matches('\n'));
		}
	}

	/// Emits a passthrough (`++++`) or stem math block.
	fn emit_passthrough_block(&mut self, body: &[&str], meta: &mut BlockMeta) {
		let is_math = meta.style.as_deref().is_some_and(|s| {
			s.eq_ignore_ascii_case("stem")
				|| s.eq_ignore_ascii_case("latexmath")
				|| s.eq_ignore_ascii_case("asciimath")
		});
		self.ensure_blank_line();
		if let Some(t) = meta.take_title() {
			let formatted = self.format_inline(&t, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}
		if is_math {
			self.out.push_str("$$\n");
			for line in body {
				self.out.push_str(line);
				self.out.push('\n');
			}
			self.out.push_str("$$\n");
		} else {
			for line in body {
				self.out.push_str(line);
				self.out.push('\n');
			}
		}
	}

	/// Emits an open block (`--` … `--`), dispatching on its style if set.
	fn emit_open_block(&mut self, body: &[&str], meta: &mut BlockMeta, depth: usize) {
		if let Some(admon) = meta.admonition() {
			self.emit_callout_block(admon, body, meta.take_title().as_deref(), depth);
			return;
		}
		if let Some(style) = meta.style.as_deref() {
			if style.eq_ignore_ascii_case("quote") || style.eq_ignore_ascii_case("verse") {
				self.emit_quote_block(body, meta, depth);
				return;
			}
			if style.eq_ignore_ascii_case("source")
				|| style.eq_ignore_ascii_case("listing")
				|| style.eq_ignore_ascii_case("literal")
			{
				let title = meta.take_title();
				let lang = meta.lang.as_deref().unwrap_or("");
				self.emit_code_block(body, lang, title.as_deref());
				return;
			}
		}
		if let Some(t) = meta.take_title() {
			self.ensure_blank_line();
			let formatted = self.format_inline(&t, 0);
			let _ = writeln!(self.out, "**{formatted}**");
		}
		let inner = self.render_nested(body, depth);
		if !inner.trim().is_empty() {
			self.ensure_blank_line();
			self.out.push_str(&inner);
		}
	}

	/// Recursively converts nested block lines with a depth guard, sharing the
	/// current attribute and anchor tables.
	fn render_nested(&mut self, body: &[&str], depth: usize) -> String {
		if depth >= MAX_BLOCK_DEPTH {
			let mut flat = String::new();
			for line in body {
				flat.push_str(&self.format_inline(line, 0));
				flat.push('\n');
			}
			return flat;
		}
		let saved = std::mem::take(&mut self.out);
		self.convert_blocks(body, depth + 1);
		std::mem::replace(&mut self.out, saved)
	}

	/// Converts a paragraph-style admonition (`NOTE: text...`).
	fn convert_admonition_paragraph(
		&mut self,
		lines: &[&str],
		start: usize,
		admon: &str,
		first_rest: &str,
		meta: &mut BlockMeta,
	) -> usize {
		let mut para = Vec::new();
		para.push(first_rest);
		let mut i = start + 1;
		while i < lines.len() && !is_paragraph_break(lines, i) {
			para.push(lines[i].trim());
			i += 1;
		}
		self.ensure_blank_line();
		let _ = writeln!(self.out, "> [!{admon}]");
		if let Some(title) = meta.take_title() {
			let formatted = self.format_inline(&title, 0);
			let _ = writeln!(self.out, "> **{formatted}**\n>");
		}
		let joined = self.format_paragraph_lines(&para);
		write_quoted(&mut self.out, joined.trim_end_matches('\n'));
		i
	}

	/// Handles block styles (`[NOTE]`, `[source,rust]`, `[literal]`, `[quote]`,
	/// `[stem]`) attached directly to an undelimited paragraph.
	fn try_convert_styled_paragraph(
		&mut self,
		lines: &[&str],
		start: usize,
		meta: &mut BlockMeta,
	) -> Option<usize> {
		let style = meta.style.as_deref()?;
		let is_admon = admonition_kind(style);
		let is_code = style.eq_ignore_ascii_case("source")
			|| style.eq_ignore_ascii_case("listing")
			|| style.eq_ignore_ascii_case("literal");
		let is_quote = style.eq_ignore_ascii_case("quote") || style.eq_ignore_ascii_case("verse");
		let is_math = style.eq_ignore_ascii_case("stem")
			|| style.eq_ignore_ascii_case("latexmath")
			|| style.eq_ignore_ascii_case("asciimath");

		if is_admon.is_none() && !is_code && !is_quote && !is_math {
			return None;
		}

		let mut end = start;
		while end < lines.len() && !lines[end].trim().is_empty() {
			if end > start && is_block_starter(lines, end) {
				break;
			}
			end += 1;
		}
		let body = &lines[start..end];

		if let Some(admon) = is_admon {
			self.emit_callout_block(admon, body, meta.take_title().as_deref(), 0);
		} else if is_code {
			let title = meta.take_title();
			let lang = meta.lang.as_deref().unwrap_or("");
			self.emit_code_block(body, lang, title.as_deref());
		} else if is_quote {
			self.emit_quote_block(body, meta, 0);
		} else if is_math {
			self.emit_passthrough_block(body, meta);
		}
		Some(end)
	}

	/// Converts an indented literal paragraph into a fenced code block.
	fn convert_literal_paragraph(
		&mut self,
		lines: &[&str],
		start: usize,
		meta: &mut BlockMeta,
	) -> usize {
		let mut end = start;
		while end < lines.len() && !lines[end].trim().is_empty() {
			end += 1;
		}
		let slice = &lines[start..end];
		let min_indent = slice
			.iter()
			.map(|l| l.bytes().take_while(|b| *b == b' ' || *b == b'\t').count())
			.min()
			.unwrap_or(0);
		let dedented: Vec<&str> = slice
			.iter()
			.map(|l| l.get(min_indent..).unwrap_or(l))
			.collect();
		self.emit_code_block(&dedented, "", meta.take_title().as_deref());
		end
	}

	/// Converts a standard prose paragraph.
	fn convert_paragraph(&mut self, lines: &[&str], start: usize, meta: &mut BlockMeta) -> usize {
		let mut para = Vec::new();
		let mut i = start;
		while i < lines.len() {
			if i > start && is_paragraph_break(lines, i) {
				break;
			}
			if is_line_comment(lines[i].trim()) {
				i += 1;
				continue;
			}
			para.push(lines[i]);
			i += 1;
		}
		if para.is_empty() {
			return i.max(start + 1);
		}
		self.ensure_blank_line();
		if let Some(title) = meta.take_title() {
			let formatted = self.format_inline(&title, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}
		let formatted = self.format_paragraph_lines(&para);
		self.out.push_str(&formatted);
		if !self.out.ends_with('\n') {
			self.out.push('\n');
		}
		i
	}

	/// Formats paragraph lines, converting trailing ` +` into Markdown hard
	/// breaks (`  \n`).
	fn format_paragraph_lines(&self, lines: &[&str]) -> String {
		let mut out = String::new();
		for (idx, line) in lines.iter().enumerate() {
			let trimmed_end = line.trim_end();
			let (content, hard_break) = match trimmed_end.strip_suffix(" +") {
				Some(prefix) => (prefix, true),
				None => (trimmed_end, false),
			};
			let formatted = self.format_inline(content, 0);
			out.push_str(&formatted);
			if hard_break && idx + 1 < lines.len() {
				out.push_str("  \n");
			} else if idx + 1 < lines.len() {
				out.push('\n');
			}
		}
		out
	}

	/// Converts a contiguous block of list items (unordered, checklist,
	/// ordered, or description lists), including list continuations (`+`).
	fn convert_list(
		&mut self,
		lines: &[&str],
		start: usize,
		meta: &mut BlockMeta,
		depth: usize,
	) -> usize {
		self.ensure_blank_line();
		if let Some(title) = meta.take_title() {
			let formatted = self.format_inline(&title, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}

		// Stack of `(ListKind, indent_width_of_marker)` per nesting level.
		let mut stack: Vec<(ListKind, usize)> = Vec::new();
		let mut ordered_counts: Vec<usize> = Vec::new();
		let mut i = start;

		while i < lines.len() {
			let line = lines[i];
			let trimmed = line.trim();

			if trimmed.is_empty() {
				// Look ahead: stay in list if the next non-blank line is another
				// list item.
				let mut peek = i + 1;
				while peek < lines.len() && lines[peek].trim().is_empty() {
					peek += 1;
				}
				if peek < lines.len() && is_list_line(lines[peek]) {
					i = peek;
					continue;
				}
				break;
			}

			if is_line_comment(trimmed) {
				i += 1;
				continue;
			}

			let Some(item) = parse_list_item(line) else {
				break;
			};

			// Compute indentation from stack based on the item's logical level.
			let level = item.level.max(1);
			let kind = item.kind;
			while stack.len() >= level {
				stack.pop();
			}
			let indent_spaces: usize = stack.iter().map(|(_, w)| *w).sum();
			let marker_width = match kind {
				ListKind::Unordered => 2,
				ListKind::Ordered => 3,
			};
			stack.push((kind, marker_width));

			// Maintain per-level ordered counters.
			if kind == ListKind::Ordered {
				if ordered_counts.len() < level {
					ordered_counts.resize(level, 0);
				}
				ordered_counts.truncate(level);
				ordered_counts[level - 1] += 1;
			} else if ordered_counts.len() >= level {
				ordered_counts.truncate(level.saturating_sub(1));
			}

			// Emit list item and advance past its line (plus description's next
			// line if any).
			let content_indent = indent_spaces + marker_width;
			i = self.emit_list_item(lines, i, indent_spaces, &item.body, &ordered_counts, level);

			// Wrapped continuation lines belonging to this list item.
			while i < lines.len() {
				let cont = lines[i];
				let cont_trimmed = cont.trim();
				if cont_trimmed.is_empty() {
					break;
				}
				if cont_trimmed == "+" {
					// List continuation: attach following block to this item.
					i += 1;
					i = self.convert_list_continuation(lines, i, content_indent, depth);
					continue;
				}
				if is_list_line(cont) || is_block_starter(lines, i) || is_line_comment(cont_trimmed) {
					break;
				}
				for _ in 0..content_indent {
					self.out.push(' ');
				}
				let formatted = self.format_inline(cont_trimmed, 0);
				self.out.push_str(&formatted);
				self.out.push('\n');
				i += 1;
			}
		}

		i
	}

	/// Emits a single list item marker and body, returning the next line index.
	fn emit_list_item(
		&mut self,
		lines: &[&str],
		mut idx: usize,
		indent_spaces: usize,
		body: &ListBody<'_>,
		ordered_counts: &[usize],
		level: usize,
	) -> usize {
		for _ in 0..indent_spaces {
			self.out.push(' ');
		}
		match *body {
			ListBody::Bullet { task, text } => {
				self.out.push_str("- ");
				if let Some(checked) = task {
					self.out.push_str(if checked { "[x] " } else { "[ ] " });
				}
				let formatted = self.format_inline(text, 0);
				self.out.push_str(&formatted);
			},
			ListBody::Ordered { number, text } => {
				let num = number.unwrap_or_else(|| ordered_counts.get(level - 1).copied().unwrap_or(1));
				let _ = write!(self.out, "{num}. ");
				let formatted = self.format_inline(text, 0);
				self.out.push_str(&formatted);
			},
			ListBody::Description { term, desc } => {
				let formatted_term = self.format_inline(term, 0);
				let _ = write!(self.out, "- **{formatted_term}**");
				if !desc.is_empty() {
					let formatted_desc = self.format_inline(desc, 0);
					let _ = write!(self.out, ": {formatted_desc}");
				} else if let Some(&next_line) = lines.get(idx + 1) {
					let next_trimmed = next_line.trim();
					if !next_trimmed.is_empty()
						&& !is_list_line(next_line)
						&& !is_block_starter(lines, idx + 1)
					{
						idx += 1;
						let formatted_desc = self.format_inline(next_trimmed, 0);
						let _ = write!(self.out, ": {formatted_desc}");
					}
				}
			},
		}
		self.out.push('\n');
		idx + 1
	}

	/// Converts one block attached via `+` list continuation, indented by
	/// `indent` spaces under the parent list item.
	fn convert_list_continuation(
		&mut self,
		lines: &[&str],
		start: usize,
		indent: usize,
		depth: usize,
	) -> usize {
		if start >= lines.len() {
			return start;
		}
		// Collect one logical block (including optional metadata lines + body).
		let mut end = start;
		while end < lines.len() {
			let t = lines[end].trim();
			if is_block_attr_line(lines, end)
				|| parse_block_title(t).is_some()
				|| parse_anchor_line(t).is_some()
			{
				end += 1;
				continue;
			}
			break;
		}
		if let Some((kind, delim_len)) = lines.get(end).and_then(|l| parse_delimiter(l.trim())) {
			end += 1;
			while end < lines.len() {
				if let Some((k, len)) = parse_delimiter(lines[end].trim())
					&& k == kind
					&& len == delim_len
				{
					end += 1;
					break;
				}
				end += 1;
			}
		} else {
			while end < lines.len() {
				let t = lines[end].trim();
				if t.is_empty() || t == "+" || is_list_line(lines[end]) {
					break;
				}
				end += 1;
			}
		}
		if end == start {
			return start;
		}
		let rendered = self.render_nested(&lines[start..end], depth);
		if !rendered.trim().is_empty() {
			self.out.push('\n');
			for line in rendered.trim_end_matches('\n').lines() {
				if !line.is_empty() {
					for _ in 0..indent {
						self.out.push(' ');
					}
					self.out.push_str(line);
				}
				self.out.push('\n');
			}
		}
		end
	}

	/// Parses an `AsciiDoc` `|===` table and emits a GFM Markdown table.
	fn emit_table(&mut self, body: &[&str], meta: &mut BlockMeta) {
		let explicit_cols = meta
			.named
			.get("cols")
			.map(|spec| parse_cols_spec(spec))
			.filter(|v| !v.is_empty());

		let mut rows: Vec<Vec<String>> = Vec::new();
		let mut current_row: Vec<String> = Vec::new();
		let mut inferred_cols: Option<usize> = explicit_cols.as_ref().map(Vec::len);

		for &raw_line in body {
			let trimmed = raw_line.trim();
			if is_line_comment(trimmed) {
				continue;
			}
			if trimmed.is_empty() {
				if !current_row.is_empty() {
					if inferred_cols.is_none() {
						inferred_cols = Some(current_row.len());
					}
					rows.push(std::mem::take(&mut current_row));
				}
				continue;
			}

			let cells = split_table_cells(raw_line);
			if cells.is_empty() {
				// Continuation line of the previous cell.
				if let Some(last) = current_row.last_mut() {
					if !last.is_empty() {
						last.push(' ');
					}
					last.push_str(trimmed);
				}
				continue;
			}

			// If this line has multiple cells and `inferred_cols` is unset,
			// the first row's cell count sets the table width.
			if inferred_cols.is_none() && cells.len() > 1 && current_row.is_empty() {
				let width: usize = cells.iter().map(|c| c.colspan).sum();
				inferred_cols = Some(width.max(1));
			}

			for cell in cells {
				let formatted = self.format_table_cell(&cell);
				current_row.push(formatted);
				for _ in 1..cell.colspan {
					current_row.push(String::new());
				}
				if let Some(cols) = inferred_cols
					&& current_row.len() >= cols
				{
					rows.push(std::mem::take(&mut current_row));
				}
			}
		}

		if !current_row.is_empty() {
			rows.push(current_row);
		}
		if rows.is_empty() {
			return;
		}

		let num_cols = inferred_cols
			.unwrap_or_else(|| rows.iter().map(Vec::len).max().unwrap_or(1))
			.clamp(1, MAX_TABLE_COLS);
		let mut aligns = explicit_cols.unwrap_or_default();
		aligns.resize(num_cols, TableAlign::Left);

		let no_header = meta.has_option("noheader");

		self.ensure_blank_line();
		if let Some(title) = meta.take_title() {
			let formatted = self.format_inline(&title, 0);
			let _ = writeln!(self.out, "**{formatted}**\n");
		}

		// Header row (GFM tables always require a header row + delimiter row;
		// `%noheader` emits an empty header so every data row stays in the body).
		let body_start = if no_header {
			write_table_row(&mut self.out, &[], num_cols);
			0
		} else {
			write_table_row(&mut self.out, &rows[0], num_cols);
			1
		};
		self.out.push('|');
		for align in &aligns {
			let _ = write!(self.out, " {} |", align.delimiter());
		}
		self.out.push('\n');
		for row in rows.iter().skip(body_start) {
			write_table_row(&mut self.out, row, num_cols);
		}
	}

	/// Formats a single parsed table cell (applying style modifiers and inline
	/// formatting, and escaping pipes for GFM).
	fn format_table_cell(&self, cell: &TableCell<'_>) -> String {
		let text = cell.text.trim();
		let formatted = match cell.style {
			Some('m') => wrap_code_span(&self.expand_attrs(text)),
			Some('l') => wrap_code_span(text),
			Some('s') => {
				let inner = self.format_inline(text, 0);
				if inner.is_empty() {
					inner
				} else {
					format!("**{inner}**")
				}
			},
			Some('e') => {
				let inner = self.format_inline(text, 0);
				if inner.is_empty() {
					inner
				} else {
					format!("*{inner}*")
				}
			},
			_ => self.format_inline(text, 0),
		};
		escape_gfm_table_cell(&formatted)
	}

	/// Expands `{attribute}` references in `input` with bounded recursion and
	/// output size.
	fn expand_attrs(&self, input: &str) -> String {
		if !input.contains('{') {
			return input.to_owned();
		}
		let mut out = String::with_capacity(input.len());
		self.expand_attrs_into(input, 0, &mut out);
		out
	}

	/// Recursive helper for [`Self::expand_attrs`].
	fn expand_attrs_into(&self, input: &str, depth: usize, out: &mut String) {
		if depth > MAX_ATTR_DEPTH || out.len() >= MAX_EXPANDED_BYTES {
			let room = MAX_EXPANDED_BYTES.saturating_sub(out.len());
			if room > 0 {
				out.push_str(truncate_utf8(input, room));
			}
			return;
		}
		let bytes = input.as_bytes();
		let mut i = 0;
		while i < bytes.len() && out.len() < MAX_EXPANDED_BYTES {
			if bytes[i] == b'\\'
				&& bytes.get(i + 1) == Some(&b'{')
				&& let Some(rel_end) = input[i + 2..].find('}')
			{
				let name = &input[i + 2..i + 2 + rel_end];
				if is_valid_attr_name(name) {
					out.push('{');
					out.push_str(name);
					out.push('}');
					i += 2 + rel_end + 1;
					continue;
				}
			}
			if bytes[i] == b'{'
				&& let Some(rel_end) = input[i + 1..].find('}')
			{
				let name = &input[i + 1..i + 1 + rel_end];
				if is_valid_attr_name(name)
					&& let Some(val) = self.attrs.get(&name.to_ascii_lowercase())
				{
					self.expand_attrs_into(val, depth + 1, out);
					i += 1 + rel_end + 1;
					continue;
				}
			}
			let Some(ch) = input[i..].chars().next() else {
				break;
			};
			out.push(ch);
			i += ch.len_utf8();
		}
	}

	/// Expands attributes (outside passthroughs) and converts `AsciiDoc` inline
	/// syntax into GFM Markdown.
	fn format_inline(&self, input: &str, depth: usize) -> String {
		if depth >= MAX_INLINE_DEPTH {
			return input.to_owned();
		}
		// Protect `+++...+++` passthroughs from attribute expansion.
		if input.contains("+++") || input.contains("pass:") {
			return self.format_inline_preserving_pass(input, depth);
		}
		let expanded = self.expand_attrs(input);
		self.format_inline_expanded(&expanded, depth)
	}

	/// Splits out `+++...+++` and `pass:[...]` before expanding attributes on
	/// the surrounding prose.
	fn format_inline_preserving_pass(&self, input: &str, depth: usize) -> String {
		let mut out = String::with_capacity(input.len());
		let mut i = 0;
		let mut chunk_start = 0;
		while i < input.len() {
			if input[i..].starts_with("+++")
				&& let Some(rel) = input[i + 3..].find("+++")
			{
				if chunk_start < i {
					let expanded = self.expand_attrs(&input[chunk_start..i]);
					out.push_str(&self.format_inline_expanded(&expanded, depth));
				}
				out.push_str(&input[i + 3..i + 3 + rel]);
				i += 3 + rel + 3;
				chunk_start = i;
				continue;
			}
			if let Some((body, end)) = parse_pass_macro(input, i) {
				if chunk_start < i {
					let expanded = self.expand_attrs(&input[chunk_start..i]);
					out.push_str(&self.format_inline_expanded(&expanded, depth));
				}
				out.push_str(body);
				i = end;
				chunk_start = i;
				continue;
			}
			let Some(ch) = input[i..].chars().next() else {
				break;
			};
			i += ch.len_utf8();
		}
		if chunk_start < input.len() {
			let expanded = self.expand_attrs(&input[chunk_start..]);
			out.push_str(&self.format_inline_expanded(&expanded, depth));
		}
		out
	}

	/// Converts attribute-expanded `AsciiDoc` inline text into GFM Markdown.
	fn format_inline_expanded(&self, s: &str, depth: usize) -> String {
		if depth >= MAX_INLINE_DEPTH {
			return s.to_owned();
		}
		let bytes = s.as_bytes();
		let mut out = String::with_capacity(s.len());
		let mut i = 0;

		while i < bytes.len() {
			// Backslash escapes.
			if bytes[i] == b'\\' && i + 1 < bytes.len() {
				let next = bytes[i + 1];
				if matches!(next, b'*' | b'_' | b'`' | b'[' | b']') {
					out.push('\\');
					out.push(char::from(next));
					i += 2;
					continue;
				}
				if matches!(next, b'+' | b'#' | b'<' | b'>') {
					out.push(char::from(next));
					i += 2;
					continue;
				}
			}

			// Cross-reference `<<anchor>>` or `<<anchor,label>>`.
			if s[i..].starts_with("<<")
				&& let Some((rendered, end)) = self.try_parse_xref_brackets(s, i, depth)
			{
				out.push_str(&rendered);
				i = end;
				continue;
			}

			// Inline anchor `[[id]]` or `[[id,reftext]]` (strip from prose).
			if s[i..].starts_with("[[")
				&& let Some(end) = parse_inline_anchor(s, i)
			{
				i = end;
				continue;
			}

			// Inline macros (`link:`, `mailto:`, `image:`, `xref:`, `kbd:`,
			// `btn:`, `menu:`, `stem:`, `latexmath:`, `footnote:`) and URLs.
			if is_macro_boundary(s, i)
				&& let Some((rendered, end)) = self.try_parse_inline_macro(s, i, depth)
			{
				out.push_str(&rendered);
				i = end;
				continue;
			}

			// Delimited inline formatting (monospace, bold, italic, role spans).
			if let Some((rendered, end)) = self.try_format_delimited_span(s, i, depth) {
				out.push_str(&rendered);
				i = end;
				continue;
			}

			let Some(ch) = s[i..].chars().next() else {
				break;
			};
			out.push(ch);
			i += ch.len_utf8();
		}

		out
	}

	/// Attempts to parse a monospace, bold, italic, or role-attributed inline
	/// span starting at byte index `i`.
	fn try_format_delimited_span(&self, s: &str, i: usize, depth: usize) -> Option<(String, usize)> {
		let b = s.as_bytes()[i];

		// Unconstrained monospace `` ``code`` ``.
		if s[i..].starts_with("``")
			&& let Some(rel) = s[i + 2..].find("``")
			&& rel > 0
		{
			return Some((wrap_code_span(&s[i + 2..i + 2 + rel]), i + 2 + rel + 2));
		}

		// Constrained monospace `` `code` ``.
		if b == b'`'
			&& is_constrained_left(s, i)
			&& let Some(end) = find_constrained_close(s, i + 1, b'`', false)
		{
			return Some((wrap_code_span(&s[i + 1..end]), end + 1));
		}

		// Legacy unconstrained monospace `++code++`.
		if s[i..].starts_with("++")
			&& !s[i..].starts_with("+++")
			&& let Some(rel) = s[i + 2..].find("++")
			&& rel > 0
		{
			return Some((wrap_code_span(&s[i + 2..i + 2 + rel]), i + 2 + rel + 2));
		}

		// Legacy constrained monospace `+code+`.
		if b == b'+'
			&& !s[i..].starts_with("++")
			&& is_constrained_left(s, i)
			&& let Some(end) = find_constrained_close(s, i + 1, b'+', false)
		{
			return Some((wrap_code_span(&s[i + 1..end]), end + 1));
		}

		// Unconstrained bold `**text**`.
		if s[i..].starts_with("**")
			&& let Some(end) = find_unconstrained_close(s, i + 2, "**")
		{
			let inner = self.format_inline_expanded(&s[i + 2..end], depth + 1);
			return Some((format!("**{inner}**"), end + 2));
		}

		// Constrained bold `*text*`.
		if b == b'*'
			&& is_constrained_left(s, i)
			&& let Some(end) = find_constrained_close(s, i + 1, b'*', true)
		{
			let inner = self.format_inline_expanded(&s[i + 1..end], depth + 1);
			return Some((format!("**{inner}**"), end + 1));
		}

		// Unconstrained italic `__text__`.
		if s[i..].starts_with("__")
			&& let Some(end) = find_unconstrained_close(s, i + 2, "__")
		{
			let inner = self.format_inline_expanded(&s[i + 2..end], depth + 1);
			return Some((format!("*{inner}*"), end + 2));
		}

		// Constrained italic `_text_`.
		if b == b'_'
			&& is_constrained_left(s, i)
			&& let Some(end) = find_constrained_close(s, i + 1, b'_', true)
		{
			let inner = self.format_inline_expanded(&s[i + 1..end], depth + 1);
			return Some((format!("*{inner}*"), end + 1));
		}

		// Role-attributed span `[.line-through]#text#` or `[role]#text#`.
		if b == b'[' {
			return self.try_parse_role_span(s, i, depth);
		}

		None
	}

	/// Parses `<<anchor>>` or `<<anchor,label>>`.
	fn try_parse_xref_brackets(
		&self,
		s: &str,
		start: usize,
		depth: usize,
	) -> Option<(String, usize)> {
		let rest = &s[start + 2..];
		let rel_end = rest.find(">>")?;
		let inner = &rest[..rel_end];
		if inner.is_empty() || inner.contains('<') {
			return None;
		}
		let (raw_id, opt_label) = match inner.find(',') {
			Some(comma) => (inner[..comma].trim(), Some(inner[comma + 1..].trim())),
			None => (inner.trim(), None),
		};
		if raw_id.is_empty() {
			return None;
		}
		let (target_slug, default_label) = match self.anchors.get(raw_id) {
			Some(anchor) => (anchor.slug.clone(), anchor.label.clone()),
			None => (slug(raw_id), raw_id.to_owned()),
		};
		let label = match opt_label.filter(|l| !l.is_empty()) {
			Some(l) => self.format_inline_expanded(l, depth + 1),
			None => default_label,
		};
		Some((format!("[{label}](#{target_slug})"), start + 2 + rel_end + 2))
	}

	/// Parses inline macros (`link:`, `image:`, `xref:`, `mailto:`, `kbd:`,
	/// `btn:`, `menu:`, `stem:`, `latexmath:`, `footnote:`) and bare/labelled
	/// URLs (`https://...`, `http://...`, `ftp://...`).
	fn try_parse_inline_macro(
		&self,
		s: &str,
		start: usize,
		depth: usize,
	) -> Option<(String, usize)> {
		let rest = &s[start..];

		// Bare or labelled URL (`https://...`, `http://...`, `ftp://...`).
		if rest.starts_with("https://") || rest.starts_with("http://") || rest.starts_with("ftp://") {
			return self.parse_url_with_optional_label(s, start, depth);
		}

		// `link:url[label]`
		if let Some(after) = rest.strip_prefix("link:") {
			let (target, attrs, end) = parse_macro_target_and_attrs(after)?;
			let label = extract_link_label(attrs);
			let display = if label.is_empty() {
				target.to_owned()
			} else {
				self.format_inline_expanded(label, depth + 1)
			};
			return Some((format!("[{display}]({target})"), start + 5 + end));
		}

		// `mailto:addr[label]`
		if let Some(after) = rest.strip_prefix("mailto:") {
			let (target, attrs, end) = parse_macro_target_and_attrs(after)?;
			let label = extract_link_label(attrs);
			let display = if label.is_empty() {
				target.to_owned()
			} else {
				self.format_inline_expanded(label, depth + 1)
			};
			return Some((format!("[{display}](mailto:{target})"), start + 7 + end));
		}

		// `image:path[alt]` (inline image, single colon)
		if let Some(after) = rest.strip_prefix("image:")
			&& !after.starts_with(':')
		{
			let (target, attrs, end) = parse_macro_target_and_attrs(after)?;
			let resolved = self.resolve_image_path(target);
			let alt = extract_image_alt(attrs);
			return Some((format!("![{alt}]({resolved})"), start + 6 + end));
		}

		// `xref:target[label]`
		if let Some(after) = rest.strip_prefix("xref:") {
			let (target, attrs, end) = parse_macro_target_and_attrs(after)?;
			let label = extract_link_label(attrs);
			let (href, default_label) = if let Some(anchor) = self.anchors.get(target) {
				(format!("#{}", anchor.slug), anchor.label.clone())
			} else if target.contains('.') || target.contains('/') || target.contains('#') {
				(target.to_owned(), target.to_owned())
			} else {
				(format!("#{}", slug(target)), target.to_owned())
			};
			let display = if label.is_empty() {
				default_label
			} else {
				self.format_inline_expanded(label, depth + 1)
			};
			return Some((format!("[{display}]({href})"), start + 5 + end));
		}

		// `kbd:[Ctrl+C]`
		if let Some(after) = rest.strip_prefix("kbd:[")
			&& let Some((inner, rel_end)) = scan_bracket_content(after)
		{
			return Some((wrap_code_span(inner), start + 5 + rel_end));
		}

		// `btn:[OK]`
		if let Some(after) = rest.strip_prefix("btn:[")
			&& let Some((inner, rel_end)) = scan_bracket_content(after)
		{
			return Some((format!("**{inner}**"), start + 5 + rel_end));
		}

		// `menu:File[Save > As]`
		if let Some(after) = rest.strip_prefix("menu:") {
			let (top, attrs, end) = parse_macro_target_and_attrs(after)?;
			let mut chain = String::from(top);
			for step in attrs.split('>') {
				let step = step.trim();
				if !step.is_empty() {
					chain.push_str(" → ");
					chain.push_str(step);
				}
			}
			return Some((format!("**{chain}**"), start + 5 + end));
		}

		// `stem:[tex]` / `latexmath:[tex]`
		for prefix in ["stem:[", "latexmath:["] {
			if let Some(after) = rest.strip_prefix(prefix)
				&& let Some((inner, rel_end)) = scan_bracket_content(after)
			{
				return Some((format!("${inner}$"), start + prefix.len() + rel_end));
			}
		}

		// `footnote:[text]`
		if let Some(after) = rest.strip_prefix("footnote:[")
			&& let Some((inner, rel_end)) = scan_bracket_content(after)
		{
			let formatted = self.format_inline_expanded(inner, depth + 1);
			return Some((format!(" (*{formatted}*)"), start + 10 + rel_end));
		}

		None
	}

	/// Parses `https://...` with an optional `[label]`. Bare URLs without
	/// `[label]` are returned verbatim so underscores inside URLs are never
	/// misparsed as italics.
	fn parse_url_with_optional_label(
		&self,
		s: &str,
		start: usize,
		depth: usize,
	) -> Option<(String, usize)> {
		let rest = &s[start..];
		let mut url_len = 0;
		for (idx, ch) in rest.char_indices() {
			if ch.is_whitespace() || matches!(ch, '[' | '<' | '>' | '"') {
				break;
			}
			url_len = idx + ch.len_utf8();
		}
		if url_len == 0 {
			return None;
		}
		// Check for `[label]` immediately following the URL.
		if rest[url_len..].starts_with('[')
			&& let Some((raw_attrs, rel_end)) = scan_bracket_content(&rest[url_len + 1..])
		{
			let url = &rest[..url_len];
			let label = extract_link_label(raw_attrs);
			let display = if label.is_empty() {
				url.to_owned()
			} else {
				self.format_inline_expanded(label, depth + 1)
			};
			return Some((format!("[{display}]({url})"), start + url_len + 1 + rel_end));
		}
		// Trim trailing sentence punctuation from a bare URL.
		let mut bare = &rest[..url_len];
		while bare.ends_with(['.', ',', ';', ':', '!', '?', ')']) {
			if bare.ends_with(')') && bare.matches('(').count() >= bare.matches(')').count() {
				break;
			}
			bare = &bare[..bare.len() - 1];
		}
		Some((bare.to_owned(), start + bare.len()))
	}

	/// Parses `[.role]#text#` or `[role]##text##`.
	fn try_parse_role_span(&self, s: &str, start: usize, depth: usize) -> Option<(String, usize)> {
		let rest = &s[start + 1..];
		let close_bracket = rest.find(']')?;
		let role = &rest[..close_bracket];
		if role.is_empty() || role.contains('[') {
			return None;
		}
		let after_bracket = start + 1 + close_bracket + 1;
		let (delim, delim_len) = if s.get(after_bracket..)?.starts_with("##") {
			("##", 2)
		} else if s.get(after_bracket..)?.starts_with('#') {
			("#", 1)
		} else {
			return None;
		};
		let inner_start = after_bracket + delim_len;
		let rel_close = s.get(inner_start..)?.find(delim)?;
		let inner = self.format_inline_expanded(&s[inner_start..inner_start + rel_close], depth + 1);
		let is_strike = role.split(['.', ' ', ',']).any(|tok| tok == "line-through");
		let rendered = if is_strike {
			format!("~~{inner}~~")
		} else {
			inner
		};
		Some((rendered, inner_start + rel_close + delim_len))
	}

	/// Prepends `:imagesdir:` to relative image targets when configured.
	fn resolve_image_path(&self, target: &str) -> String {
		if target.is_empty()
			|| target.starts_with('/')
			|| target.starts_with("http://")
			|| target.starts_with("https://")
			|| target.starts_with("data:")
		{
			return target.to_owned();
		}
		if let Some(dir) = self.attrs.get("imagesdir") {
			let dir = dir.trim_end_matches('/');
			if !dir.is_empty() {
				return format!("{dir}/{target}");
			}
		}
		target.to_owned()
	}
}

/// Pre-scans `lines` to map explicit (`[[id]]`, `[#id]`) and auto-generated
/// section anchors to GitHub-compatible Markdown heading slugs.
fn prescan_anchors(lines: &[&str]) -> HashMap<String, AnchorTarget> {
	let mut anchors = HashMap::default();
	let mut slugger = Slugger::default();
	let mut pending_id: Option<(String, Option<String>)> = None;
	let mut i = 0;

	while i < lines.len() {
		let line = lines[i];
		let trimmed = line.trim();
		if trimmed.is_empty() {
			pending_id = None;
			i += 1;
			continue;
		}
		if let Some((kind, delim_len)) = parse_delimiter(trimmed)
			&& matches!(
				kind,
				DelimKind::Listing | DelimKind::Literal | DelimKind::Comment | DelimKind::Passthrough
			) {
			i = skip_delimited(lines, i + 1, kind, delim_len);
			pending_id = None;
			continue;
		}
		if is_line_comment(trimmed) {
			i += 1;
			continue;
		}
		if let Some((id, reftext)) = parse_anchor_line(trimmed) {
			pending_id = Some((id.to_owned(), reftext.map(str::to_owned)));
			i += 1;
			continue;
		}
		if let Some((_level, raw_title)) = parse_heading(line) {
			let heading_slug = slugger.unique(&slug(raw_title));
			let auto_id = auto_section_id(raw_title);
			if !auto_id.is_empty() {
				anchors.entry(auto_id).or_insert_with(|| AnchorTarget {
					slug:  heading_slug.clone(),
					label: raw_title.to_owned(),
				});
			}
			if let Some((id, reftext)) = pending_id.take() {
				let label = reftext.unwrap_or_else(|| raw_title.to_owned());
				anchors.insert(id, AnchorTarget { slug: heading_slug, label });
			}
			i += 1;
			continue;
		}
		if !is_block_attr_line(lines, i) && parse_block_title(trimmed).is_none() {
			pending_id = None;
		}
		i += 1;
	}

	anchors
}

/// Auto-generated `AsciiDoc` section ID (`_getting_started` for `Getting
/// Started`).
fn auto_section_id(title: &str) -> String {
	let mut id = String::with_capacity(title.len() + 1);
	id.push('_');
	let mut prev_sep = true;
	for ch in title.chars().flat_map(char::to_lowercase) {
		if ch.is_alphanumeric() {
			id.push(ch);
			prev_sep = false;
		} else if !prev_sep && (ch.is_whitespace() || ch == '-' || ch == '_') {
			id.push('_');
			prev_sep = true;
		}
	}
	while id.ends_with('_') && id.len() > 1 {
		id.pop();
	}
	if id.len() <= 1 { String::new() } else { id }
}

/// Standard `AsciiDoc` built-in character replacement attributes.
fn builtin_attrs() -> HashMap<String, String> {
	const PAIRS: &[(&str, &str)] = &[
		("sp", " "),
		("nbsp", "\u{00A0}"),
		("empty", ""),
		("blank", ""),
		("cpp", "C++"),
		("plus", "+"),
		("amp", "&"),
		("lt", "<"),
		("gt", ">"),
		("brvbar", "|"),
		("vbar", "|"),
		("deg", "°"),
		("ldquo", "\u{201C}"),
		("rdquo", "\u{201D}"),
		("lsquo", "\u{2018}"),
		("rsquo", "\u{2019}"),
		("apos", "'"),
		("quot", "\""),
		("startsb", "["),
		("endsb", "]"),
		("caret", "^"),
		("asterisk", "*"),
		("tilde", "~"),
		("backslash", "\\"),
		("backtick", "`"),
		("two-colons", "::"),
		("two-semicolons", ";;"),
		("mdash", "—"),
		("ndash", "–"),
	];
	let mut map = HashMap::default();
	for &(k, v) in PAIRS {
		map.insert(k.to_owned(), v.to_owned());
	}
	map
}

/// Whether `name` is a valid `AsciiDoc` attribute identifier.
fn is_valid_attr_name(name: &str) -> bool {
	let mut bytes = name.bytes();
	let Some(first) = bytes.next() else {
		return false;
	};
	if !(first.is_ascii_alphanumeric() || first == b'_') {
		return false;
	}
	bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether `trimmed` is a single-line comment (`//...`, not `////`).
fn is_line_comment(trimmed: &str) -> bool {
	if !trimmed.starts_with("//") {
		return false;
	}
	!(trimmed.len() >= 4 && trimmed.bytes().all(|b| b == b'/'))
}

/// Parses a delimited block fence on a trimmed line.
fn parse_delimiter(trimmed: &str) -> Option<(DelimKind, usize)> {
	let bytes = trimmed.as_bytes();
	let len = bytes.len();
	if trimmed == "--" {
		return Some((DelimKind::Open, 2));
	}
	if len >= 4 && bytes[0] == b'|' && bytes[1..].iter().all(|&b| b == b'=') {
		return Some((DelimKind::Table, len));
	}
	if len < 4 {
		return None;
	}
	let first = bytes[0];
	if !bytes.iter().all(|&b| b == first) {
		return None;
	}
	let kind = match first {
		b'-' => DelimKind::Listing,
		b'.' => DelimKind::Literal,
		b'_' => DelimKind::Quote,
		b'=' => DelimKind::Example,
		b'*' => DelimKind::Sidebar,
		b'+' => DelimKind::Passthrough,
		b'/' => DelimKind::Comment,
		_ => return None,
	};
	Some((kind, len))
}

/// Advances past a delimited block to the line after its matching closing
/// delimiter (or `lines.len()` if unclosed).
fn skip_delimited(lines: &[&str], mut i: usize, kind: DelimKind, delim_len: usize) -> usize {
	while i < lines.len() {
		if let Some((k, len)) = parse_delimiter(lines[i].trim())
			&& k == kind
			&& len == delim_len
		{
			return i + 1;
		}
		i += 1;
	}
	lines.len()
}

/// Parses an ATX `AsciiDoc` heading (`=`..`======` followed by space + text).
fn parse_heading(line: &str) -> Option<(usize, &str)> {
	let trimmed = line.trim_end();
	let eqs = trimmed.bytes().take_while(|&b| b == b'=').count();
	if !(1..=6).contains(&eqs) {
		return None;
	}
	let rest = trimmed.get(eqs..)?;
	let rest = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))?;
	let mut title = rest.trim();
	// Strip optional symmetrical trailing ` ===`.
	if title.len() > eqs + 1 {
		let suffix_start = title.len() - eqs;
		if title.as_bytes()[suffix_start..].iter().all(|&b| b == b'=')
			&& title.as_bytes()[suffix_start - 1] == b' '
		{
			title = title[..suffix_start - 1].trim_end();
		}
	}
	if title.is_empty() {
		return None;
	}
	Some((eqs, title))
}

/// Whether `line` looks like an `AsciiDoc` document header author line.
fn is_header_author_line(line: &str) -> bool {
	let t = line.trim();
	!(t.is_empty()
		|| t.starts_with(':')
		|| t.starts_with("//")
		|| t.starts_with('=')
		|| t.starts_with('[')
		|| t.starts_with('.')
		|| parse_delimiter(t).is_some()
		|| is_list_line(line)
		|| parse_block_image(t).is_some()
		|| parse_admonition_prefix(t).is_some()
		|| is_thematic_break(t))
}

/// Whether `line` looks like an `AsciiDoc` document header revision line.
fn is_header_revision_line(line: &str) -> bool {
	if !is_header_author_line(line) {
		return false;
	}
	let t = line.trim();
	let starts_with_ver = t.as_bytes().first().is_some_and(u8::is_ascii_digit)
		|| (t.starts_with(['v', 'V']) && t.as_bytes().get(1).is_some_and(u8::is_ascii_digit));
	starts_with_ver || t.contains(',') || t.contains(':')
}

/// Parses a block anchor line (`[[id]]`, `[[id,reftext]]`, or `[#id]`).
fn parse_anchor_line(trimmed: &str) -> Option<(&str, Option<&str>)> {
	if let Some(inner) = trimmed
		.strip_prefix("[[")
		.and_then(|s| s.strip_suffix("]]"))
	{
		if inner.is_empty() || inner.contains('[') || inner.contains(']') {
			return None;
		}
		return match inner.find(',') {
			Some(comma) => {
				let id = inner[..comma].trim();
				let reftext = inner[comma + 1..].trim();
				(!id.is_empty()).then_some((id, (!reftext.is_empty()).then_some(reftext)))
			},
			None => Some((inner.trim(), None)),
		};
	}
	if let Some(inner) = trimmed.strip_prefix("[#").and_then(|s| s.strip_suffix(']')) {
		if inner.is_empty() || inner.contains('[') || inner.contains(']') || inner.contains(' ') {
			return None;
		}
		let id = inner.split(['.', ',']).next().unwrap_or("");
		return (!id.is_empty()).then_some((id, None));
	}
	None
}

/// Whether `lines[idx]` is a block attribute list (`[source,rust]`, `[NOTE]`,
/// `[cols="1,2"]`, etc.).
fn is_block_attr_line(lines: &[&str], idx: usize) -> bool {
	let trimmed = lines[idx].trim();
	let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
		return false;
	};
	if inner.is_empty() || trimmed.starts_with("[[") || inner.contains('[') || inner.contains(']') {
		return false;
	}
	if inner.starts_with(['#', '.', '%', ',']) || inner.contains('=') {
		return true;
	}
	let first = inner.split(',').next().unwrap_or("").trim();
	let first_base = first.split(['.', '#', '%']).next().unwrap_or(first);
	if is_known_block_style(first_base) {
		return true;
	}
	// Accept any `[...]` immediately before a delimited block.
	let mut j = idx + 1;
	while j < lines.len() && is_line_comment(lines[j].trim()) {
		j += 1;
	}
	lines
		.get(j)
		.is_some_and(|l| parse_delimiter(l.trim()).is_some())
}

/// Whether `style` is a recognized `AsciiDoc` block style name.
fn is_known_block_style(style: &str) -> bool {
	const STYLES: &[&str] = &[
		"source",
		"listing",
		"literal",
		"quote",
		"verse",
		"example",
		"sidebar",
		"pass",
		"passthrough",
		"open",
		"stem",
		"latexmath",
		"asciimath",
		"note",
		"tip",
		"important",
		"warning",
		"caution",
		"discrete",
		"float",
		"appendix",
		"abstract",
		"partintro",
		"bibliography",
		"glossary",
		"colophon",
		"dedication",
		"preface",
		"qanda",
		"horizontal",
		"arabic",
		"loweralpha",
		"upperalpha",
		"lowerroman",
		"upperroman",
		"unstyled",
		"no-bullet",
		"normal",
	];
	STYLES.iter().any(|&s| s.eq_ignore_ascii_case(style))
}

/// Parses a `[...]` block attribute list into `meta`.
fn parse_block_attr_list(trimmed: &str, meta: &mut BlockMeta) {
	let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
		return;
	};
	let parts = split_attr_list(inner);
	let mut positional_idx = 0_usize;

	for raw in parts {
		let part = raw.trim();
		if let Some(eq) = find_unquoted_eq(part) {
			let key = part[..eq].trim().to_ascii_lowercase();
			let val = unquote(part[eq + 1..].trim()).to_owned();
			if !key.is_empty() && key != "id" {
				meta.named.insert(key, val);
			}
			continue;
		}

		let val = unquote(part);
		if positional_idx == 0 {
			// First positional slot may carry shorthand `#id`, `.role`, `%opt`
			// attached to a style (e.g. `source#ex1%linenums` or `%header`).
			parse_style_shorthand(val, meta);
		} else if positional_idx == 1 {
			let is_source = meta.style.as_deref().is_none_or(|s| {
				s.is_empty() || s.eq_ignore_ascii_case("source") || s.eq_ignore_ascii_case("listing")
			});
			if is_source && !val.is_empty() {
				meta.lang = Some(val.to_owned());
			}
			meta.args.push(val.to_owned());
		} else {
			meta.args.push(val.to_owned());
		}
		positional_idx += 1;
	}
}

/// Extracts style name, `#id`, and `%option` tokens from the first positional
/// attribute slot.
fn parse_style_shorthand(slot: &str, meta: &mut BlockMeta) {
	let mut style = String::new();
	let mut rest = slot;
	if let Some(first_sigil) = rest.find(['#', '.', '%']) {
		style.push_str(&rest[..first_sigil]);
		rest = &rest[first_sigil..];
	} else {
		style.push_str(rest);
		rest = "";
	}
	if !style.is_empty() {
		meta.style = Some(style);
	}
	let mut i = 0;
	let bytes = rest.as_bytes();
	while i < bytes.len() {
		let sigil = bytes[i];
		i += 1;
		let start = i;
		while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'%') {
			i += 1;
		}
		let token = &rest[start..i];
		if token.is_empty() {
			continue;
		}
		if sigil == b'%' {
			meta.opts.push(token.to_owned());
		}
	}
}

/// Splits a comma-separated attribute list while respecting `"..."` and `'...'`
/// quotes.
fn split_attr_list(s: &str) -> Vec<&str> {
	let mut out = Vec::new();
	let mut start = 0;
	let mut quote: Option<u8> = None;
	let bytes = s.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		let b = bytes[i];
		match quote {
			Some(q) => {
				if b == b'\\' && i + 1 < bytes.len() {
					i += 2;
					continue;
				}
				if b == q {
					quote = None;
				}
			},
			None => {
				if b == b'"' || b == b'\'' {
					quote = Some(b);
				} else if b == b',' {
					out.push(&s[start..i]);
					start = i + 1;
				}
			},
		}
		i += 1;
	}
	out.push(&s[start..]);
	out
}

/// Finds the first unquoted `=` in an attribute entry, rejecting names with
/// spaces.
fn find_unquoted_eq(s: &str) -> Option<usize> {
	if s.starts_with(['"', '\'']) {
		return None;
	}
	let eq = s.find('=')?;
	let key = s[..eq].trim();
	if key.is_empty() || !is_valid_attr_name(key) {
		return None;
	}
	Some(eq)
}

/// Strips one layer of matching `"..."` or `'...'` quotes.
fn unquote(s: &str) -> &str {
	if s.len() >= 2
		&& ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
	{
		&s[1..s.len() - 1]
	} else {
		s
	}
}

/// Parses a block title line `.Title`.
fn parse_block_title(trimmed: &str) -> Option<&str> {
	let rest = trimmed.strip_prefix('.')?;
	let first = rest.chars().next()?;
	if first.is_whitespace() || first == '.' {
		return None;
	}
	Some(rest)
}

/// Whether `trimmed` is an `AsciiDoc` thematic break (`'''`) or page break
/// (`<<<`).
fn is_thematic_break(trimmed: &str) -> bool {
	trimmed.len() >= 3 && (trimmed.bytes().all(|b| b == b'\'') || trimmed.bytes().all(|b| b == b'<'))
}

/// Parses a block image macro `image::target[attrs]`.
fn parse_block_image(trimmed: &str) -> Option<(&str, &str)> {
	let after = trimmed.strip_prefix("image::")?;
	let open = after.find('[')?;
	if !after.ends_with(']') || open == 0 {
		return None;
	}
	let target = &after[..open];
	if target.chars().any(char::is_whitespace) {
		return None;
	}
	let attrs = &after[open + 1..after.len() - 1];
	Some((target, attrs))
}

/// Maps an `AsciiDoc` admonition name to the GFM callout keyword.
const fn admonition_kind(name: &str) -> Option<&'static str> {
	if name.eq_ignore_ascii_case("note") {
		Some("NOTE")
	} else if name.eq_ignore_ascii_case("tip") {
		Some("TIP")
	} else if name.eq_ignore_ascii_case("important") {
		Some("IMPORTANT")
	} else if name.eq_ignore_ascii_case("warning") {
		Some("WARNING")
	} else if name.eq_ignore_ascii_case("caution") {
		Some("CAUTION")
	} else {
		None
	}
}

/// Parses a paragraph-style admonition prefix (`NOTE: ...`, `WARNING: ...`).
fn parse_admonition_prefix(trimmed: &str) -> Option<(&'static str, &str)> {
	for &(prefix, kind) in &[
		("NOTE:", "NOTE"),
		("TIP:", "TIP"),
		("IMPORTANT:", "IMPORTANT"),
		("WARNING:", "WARNING"),
		("CAUTION:", "CAUTION"),
	] {
		if let Some(rest) = trimmed.strip_prefix(prefix)
			&& let Some(body) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))
		{
			return Some((kind, body.trim_start()));
		}
	}
	None
}

/// Parsed single list item.
struct ParsedListItem<'a> {
	/// Nesting level (1-based).
	level: usize,
	/// Unordered vs ordered.
	kind:  ListKind,
	/// Item content.
	body:  ListBody<'a>,
}

/// Variant of a parsed list item.
enum ListBody<'a> {
	/// Unordered bullet or checklist item.
	Bullet { task: Option<bool>, text: &'a str },
	/// Ordered list item (implicit `.` or explicit `1.`).
	Ordered { number: Option<usize>, text: &'a str },
	/// Description list item (`term:: desc`).
	Description { term: &'a str, desc: &'a str },
}

/// Whether `line` starts a list item.
fn is_list_line(line: &str) -> bool {
	parse_list_item(line).is_some()
}

/// Parses an unordered (`*`, `**`, `-`), checklist (`* [x]`), ordered (`.`,
/// `..`, `1.`), or description (`term:: desc`) list item.
fn parse_list_item(line: &str) -> Option<ParsedListItem<'_>> {
	let trimmed = line.trim_start();
	if trimmed.is_empty() {
		return None;
	}

	// Unordered `*`..`*****` followed by space/tab.
	if trimmed.starts_with('*') {
		let stars = trimmed.bytes().take_while(|&b| b == b'*').count();
		if (1..=5).contains(&stars)
			&& let Some(rest) = trimmed.get(stars..)
			&& let Some(after) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))
		{
			let (task, text) = parse_checklist_prefix(after.trim_start());
			return Some(ParsedListItem {
				level: stars,
				kind:  ListKind::Unordered,
				body:  ListBody::Bullet { task, text },
			});
		}
	}

	// Unordered `- ` (not `--` open block or `----` listing).
	if let Some(after) = trimmed
		.strip_prefix("- ")
		.or_else(|| trimmed.strip_prefix("-\t"))
	{
		let (task, text) = parse_checklist_prefix(after.trim_start());
		return Some(ParsedListItem {
			level: 1,
			kind:  ListKind::Unordered,
			body:  ListBody::Bullet { task, text },
		});
	}

	// Ordered `.`..`.....` followed by space/tab.
	if trimmed.starts_with('.') {
		let dots = trimmed.bytes().take_while(|&b| b == b'.').count();
		if (1..=5).contains(&dots)
			&& let Some(rest) = trimmed.get(dots..)
			&& let Some(after) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix('\t'))
		{
			return Some(ParsedListItem {
				level: dots,
				kind:  ListKind::Ordered,
				body:  ListBody::Ordered { number: None, text: after.trim_start() },
			});
		}
	}

	// Explicit numbered ordered item `1. item`.
	let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
	if digits > 0
		&& digits <= 6
		&& let Some(rest) = trimmed.get(digits..)
		&& let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(".\t"))
		&& let Ok(num) = trimmed[..digits].parse::<usize>()
	{
		return Some(ParsedListItem {
			level: 1,
			kind:  ListKind::Ordered,
			body:  ListBody::Ordered { number: Some(num), text: after.trim_start() },
		});
	}

	// Description list `term:: desc`, `term::: desc`, `term:::: desc`, `term;;
	// desc`.
	if let Some((level, term, desc)) = parse_description_item(trimmed) {
		return Some(ParsedListItem {
			level,
			kind: ListKind::Unordered,
			body: ListBody::Description { term, desc },
		});
	}

	None
}

/// Extracts an optional checklist marker (`[ ]`, `[x]`, `[X]`, `[*]`) from a
/// list item's text.
fn parse_checklist_prefix(s: &str) -> (Option<bool>, &str) {
	if let Some(rest) = s.strip_prefix("[ ] ").or_else(|| s.strip_prefix("[ ]\t")) {
		(Some(false), rest.trim_start())
	} else if s == "[ ]" {
		(Some(false), "")
	} else if let Some(rest) = s
		.strip_prefix("[x] ")
		.or_else(|| s.strip_prefix("[X] "))
		.or_else(|| s.strip_prefix("[*] "))
		.or_else(|| s.strip_prefix("[x]\t"))
		.or_else(|| s.strip_prefix("[X]\t"))
		.or_else(|| s.strip_prefix("[*]\t"))
	{
		(Some(true), rest.trim_start())
	} else if matches!(s, "[x]" | "[X]" | "[*]") {
		(Some(true), "")
	} else {
		(None, s)
	}
}

/// Parses an `AsciiDoc` description list item (`term:: desc`, `term:::`,
/// `term::::`, `term;;`).
fn parse_description_item(trimmed: &str) -> Option<(usize, &str, &str)> {
	// Skip comments, attribute entries, and block macros (`image::`, `ifdef::`,
	// …).
	if trimmed.starts_with([':', '/', '=', '[', '|']) {
		return None;
	}
	let bytes = trimmed.as_bytes();
	let mut i = 0;
	while i + 1 < bytes.len() {
		if bytes[i] == b':' && bytes[i + 1] == b':' {
			let mut colons = 2;
			while i + colons < bytes.len() && bytes[i + colons] == b':' && colons < 4 {
				colons += 1;
			}
			let after = &trimmed[i + colons..];
			if after.is_empty() || after.starts_with([' ', '\t']) {
				let term = trimmed[..i].trim();
				if !term.is_empty() {
					let level = colons - 1;
					return Some((level, term, after.trim()));
				}
			}
			i += colons;
			continue;
		}
		if bytes[i] == b';' && bytes[i + 1] == b';' {
			let after = &trimmed[i + 2..];
			if after.is_empty() || after.starts_with([' ', '\t']) {
				let term = trimmed[..i].trim();
				if !term.is_empty() {
					return Some((2, term, after.trim()));
				}
			}
			i += 2;
			continue;
		}
		i += 1;
	}
	None
}

/// Whether `lines[idx]` starts a new block that terminates an ongoing
/// paragraph.
fn is_paragraph_break(lines: &[&str], idx: usize) -> bool {
	let line = lines[idx];
	let trimmed = line.trim();
	trimmed.is_empty() || is_block_starter(lines, idx)
}

/// Whether `lines[idx]` starts a distinct block construct.
fn is_block_starter(lines: &[&str], idx: usize) -> bool {
	let line = lines[idx];
	let trimmed = line.trim();
	parse_delimiter(trimmed).is_some()
		|| parse_heading(line).is_some()
		|| is_thematic_break(trimmed)
		|| parse_block_image(trimmed).is_some()
		|| parse_admonition_prefix(trimmed).is_some()
		|| parse_anchor_line(trimmed).is_some()
		|| is_block_attr_line(lines, idx)
		|| parse_block_title(trimmed).is_some()
		|| is_list_line(line)
		|| trimmed.starts_with("ifdef::")
		|| trimmed.starts_with("ifndef::")
		|| trimmed.starts_with("ifeval::")
		|| trimmed.starts_with("endif::")
		|| is_attribute_line(trimmed)
}

/// Lightweight check whether `trimmed` is an attribute entry (`:name: ...`).
fn is_attribute_line(trimmed: &str) -> bool {
	let Some(rest) = trimmed.strip_prefix(':') else {
		return false;
	};
	let Some(colon) = rest.find(':') else {
		return false;
	};
	let raw = &rest[..colon];
	let name = raw
		.strip_prefix('!')
		.or_else(|| raw.strip_suffix('!'))
		.unwrap_or(raw);
	let after = &rest[colon + 1..];
	is_valid_attr_name(name) && (after.is_empty() || after.starts_with([' ', '\t']))
}

/// Returns a backtick fence string longer than any consecutive backtick run in
/// `body` (at least three backticks).
fn code_fence_for(body: &[&str]) -> String {
	let mut max_run = 0_usize;
	for line in body {
		let mut run = 0_usize;
		for b in line.bytes() {
			if b == b'`' {
				run += 1;
				if run > max_run {
					max_run = run;
				}
			} else {
				run = 0;
			}
		}
	}
	"`".repeat(max_run.max(2) + 1)
}

/// Appends `text` to `out`, prefixing every line with `> ` (or `>` for blank
/// lines so multi-paragraph quotes stay one continuous block).
fn write_quoted(out: &mut String, text: &str) {
	for line in text.lines() {
		if line.trim().is_empty() {
			out.push_str(">\n");
		} else {
			out.push_str("> ");
			out.push_str(line);
			out.push('\n');
		}
	}
}

/// One parsed cell from an `AsciiDoc` table line.
struct TableCell<'a> {
	/// Column span (at least 1).
	colspan: usize,
	/// Optional cell style letter (`s`, `m`, `e`, `l`, `h`, `d`, `a`).
	style:   Option<char>,
	/// Raw cell text.
	text:    &'a str,
}

/// Parses a `cols="..."` table specification into column alignments.
fn parse_cols_spec(spec: &str) -> Vec<TableAlign> {
	let s = unquote(spec.trim()).trim();
	if s.is_empty() {
		return Vec::new();
	}
	// Bare integer `cols="3"` means 3 default columns.
	if s.bytes().all(|b| b.is_ascii_digit())
		&& let Ok(n) = s.parse::<usize>()
	{
		return vec![TableAlign::Left; n.clamp(1, MAX_TABLE_COLS)];
	}
	let mut out = Vec::new();
	for part in s.split([',', ';']) {
		let p = part.trim();
		if p.is_empty() {
			continue;
		}
		let (repeat, rest) = match p.find('*') {
			Some(star) => {
				let n = p[..star].trim().parse::<usize>().unwrap_or(1);
				(n.clamp(1, MAX_TABLE_COLS), &p[star + 1..])
			},
			None => (1, p),
		};
		let align = parse_col_align(rest);
		for _ in 0..repeat {
			if out.len() >= MAX_TABLE_COLS {
				return out;
			}
			out.push(align);
		}
	}
	out
}

/// Extracts horizontal alignment (`<`, `^`, `>`) from one column spec entry,
/// ignoring vertical alignment sigils prefixed with `.`.
const fn parse_col_align(spec: &str) -> TableAlign {
	let bytes = spec.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'.' {
			i += 2;
			continue;
		}
		match bytes[i] {
			b'^' => return TableAlign::Center,
			b'>' => return TableAlign::Right,
			b'<' => return TableAlign::Left,
			_ => i += 1,
		}
	}
	TableAlign::Left
}

/// Splits one `AsciiDoc` table line into [`TableCell`]s (handling escaped `\|`
/// and optional cell specifiers such as `2+|`, `s|`, `m|`, `^|`).
fn split_table_cells(line: &str) -> Vec<TableCell<'_>> {
	let bytes = line.as_bytes();
	let mut pipe_positions: Vec<(usize, usize, usize, Option<char>)> = Vec::new();

	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
			i += 2;
			continue;
		}
		if bytes[i] == b'|' {
			// Check for an adjacent cell specifier immediately before `|`.
			let prev_end = pipe_positions.last().map_or(0, |p| p.1 + 1);
			let before = &line[prev_end..i];
			let (spec_start, colspan, style) = parse_trailing_cell_spec(before, prev_end);
			pipe_positions.push((spec_start, i, colspan, style));
		}
		i += 1;
	}

	let mut cells = Vec::with_capacity(pipe_positions.len());
	for (idx, &(_, pipe_pos, colspan, style)) in pipe_positions.iter().enumerate() {
		let text_start = pipe_pos + 1;
		let text_end = pipe_positions
			.get(idx + 1)
			.map_or(line.len(), |next| next.0);
		let text = line.get(text_start..text_end).unwrap_or("");
		cells.push(TableCell { colspan, style, text });
	}
	cells
}

/// Checks if the trailing non-whitespace token of `before` (immediately
/// adjacent to `|`) is an `AsciiDoc` cell specifier. Returns
/// `(cut_byte_offset_in_line, colspan, style)`.
fn parse_trailing_cell_spec(before: &str, base_offset: usize) -> (usize, usize, Option<char>) {
	if before.is_empty() || before.ends_with([' ', '\t']) {
		return (base_offset + before.len(), 1, None);
	}
	let token_start = before.rfind([' ', '\t']).map_or(0, |ws| ws + 1);
	let token = &before[token_start..];
	if let Some((colspan, style)) = parse_cell_spec_token(token) {
		(base_offset + token_start, colspan, style)
	} else {
		(base_offset + before.len(), 1, None)
	}
}

/// Parses an `AsciiDoc` cell specifier token such as `2+`, `.2+`, `2.3+`, `^`,
/// `>`, `<`, `s`, `m`, `e`, `h`, `d`, `a`, `l`, or combinations like `2+^s`.
fn parse_cell_spec_token(token: &str) -> Option<(usize, Option<char>)> {
	if token.is_empty() || token.len() > 12 {
		return None;
	}
	let bytes = token.as_bytes();
	let mut i = 0;
	let mut colspan = 1_usize;

	// Optional span/multiplier (`2+`, `.3+`, `2.3+`, `3*`).
	let span_start = i;
	while i < bytes.len() && bytes[i].is_ascii_digit() {
		i += 1;
	}
	let has_col_digits = i > span_start;
	let col_digits = &token[span_start..i];
	if i < bytes.len() && bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
		i += 1;
		while i < bytes.len() && bytes[i].is_ascii_digit() {
			i += 1;
		}
		if bytes.get(i) != Some(&b'+') {
			return None;
		}
		i += 1;
		if has_col_digits {
			colspan = col_digits
				.parse::<usize>()
				.unwrap_or(1)
				.clamp(1, MAX_TABLE_COLS);
		}
	} else if has_col_digits && matches!(bytes.get(i), Some(b'+' | b'*')) {
		let op = bytes[i];
		i += 1;
		if op == b'+' {
			colspan = col_digits
				.parse::<usize>()
				.unwrap_or(1)
				.clamp(1, MAX_TABLE_COLS);
		}
	} else if has_col_digits {
		return None;
	}

	// Optional horizontal alignment `<`, `^`, `>`.
	if i < bytes.len() && matches!(bytes[i], b'<' | b'^' | b'>') {
		i += 1;
	}
	// Optional vertical alignment `.<`, `.^`, `.>`.
	if i + 1 < bytes.len() && bytes[i] == b'.' && matches!(bytes[i + 1], b'<' | b'^' | b'>') {
		i += 2;
	}
	// Optional style letter.
	let mut style = None;
	if i < bytes.len() && matches!(bytes[i], b'a' | b'd' | b'e' | b'h' | b'l' | b'm' | b's') {
		style = Some(char::from(bytes[i]));
		i += 1;
	}

	(i == bytes.len()).then_some((colspan, style))
}

/// Escapes `|` and newlines inside a GFM table cell.
fn escape_gfm_table_cell(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let bytes = text.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'|') {
			out.push_str("\\|");
			i += 2;
			continue;
		}
		if bytes[i] == b'|' {
			out.push_str("\\|");
			i += 1;
			continue;
		}
		if bytes[i] == b'\n' {
			out.push(' ');
			i += 1;
			continue;
		}
		let Some(ch) = text[i..].chars().next() else {
			break;
		};
		out.push(ch);
		i += ch.len_utf8();
	}
	out
}

/// Emits one padded GFM table row.
fn write_table_row(out: &mut String, row: &[String], num_cols: usize) {
	out.push('|');
	for col in 0..num_cols {
		let cell = row.get(col).map_or("", String::as_str);
		let _ = write!(out, " {cell} |");
	}
	out.push('\n');
}

/// Wraps `code` in a CommonMark code span with enough backticks to avoid
/// colliding with backticks inside `code`.
fn wrap_code_span(code: &str) -> String {
	let mut max_run = 0_usize;
	let mut run = 0_usize;
	for b in code.bytes() {
		if b == b'`' {
			run += 1;
			if run > max_run {
				max_run = run;
			}
		} else {
			run = 0;
		}
	}
	let ticks = "`".repeat(max_run + 1);
	let needs_pad = code.starts_with('`')
		|| code.ends_with('`')
		|| (code.starts_with(' ') && code.ends_with(' ') && code.bytes().any(|b| b != b' '));
	if needs_pad {
		format!("{ticks} {code} {ticks}")
	} else {
		format!("{ticks}{code}{ticks}")
	}
}

/// Parses `pass:[...]` or `pass:q[...]` at byte offset `start`.
fn parse_pass_macro(s: &str, start: usize) -> Option<(&str, usize)> {
	let rest = s.get(start..)?.strip_prefix("pass:")?;
	let open = rest.find('[')?;
	// Substitution flags between `pass:` and `[` are short ASCII letters/commas.
	if !rest[..open]
		.bytes()
		.all(|b| b.is_ascii_alphabetic() || b == b',')
	{
		return None;
	}
	let (inner, rel_end) = scan_bracket_content(&rest[open + 1..])?;
	Some((inner, start + 5 + open + 1 + rel_end))
}

/// Parses an inline anchor `[[id]]` or `[[id,reftext]]` at `start`, returning
/// the byte index after `]]`.
fn parse_inline_anchor(s: &str, start: usize) -> Option<usize> {
	let rest = s.get(start + 2..)?;
	let rel_end = rest.find("]]")?;
	let inner = &rest[..rel_end];
	if inner.is_empty() || inner.contains('[') {
		return None;
	}
	Some(start + 2 + rel_end + 2)
}

/// Whether `start` is a valid left boundary for an inline macro or URL.
fn is_macro_boundary(s: &str, start: usize) -> bool {
	if start == 0 {
		return true;
	}
	s[..start]
		.chars()
		.next_back()
		.is_none_or(|c| !c.is_alphanumeric() && c != '_')
}

/// Parses `target[attrs]` after a macro prefix (`link:`, `image:`, `xref:`, …).
/// Returns `(target, attrs, bytes_consumed)`.
fn parse_macro_target_and_attrs(after_prefix: &str) -> Option<(&str, &str, usize)> {
	let open = after_prefix.find('[')?;
	if open == 0 {
		return None;
	}
	let target = &after_prefix[..open];
	if target.chars().any(char::is_whitespace) {
		return None;
	}
	let (attrs, rel_end) = scan_bracket_content(&after_prefix[open + 1..])?;
	Some((target, attrs, open + 1 + rel_end))
}

/// Scans until an unescaped `]` after an opening `[`. Returns `(inner,
/// bytes_consumed_including_closing_bracket)`.
fn scan_bracket_content(s: &str) -> Option<(&str, usize)> {
	let bytes = s.as_bytes();
	let mut i = 0;
	let mut depth = 0_usize;
	while i < bytes.len() {
		if bytes[i] == b'\\' && i + 1 < bytes.len() {
			i += 2;
			continue;
		}
		if bytes[i] == b'[' {
			depth += 1;
		} else if bytes[i] == b']' {
			if depth == 0 {
				return Some((&s[..i], i + 1));
			}
			depth -= 1;
		}
		i += 1;
	}
	None
}

/// Extracts the display label from a link macro's `[attrs]` (stripping named
/// options like `window="_blank"` and trailing `^`).
fn extract_link_label(attrs: &str) -> &str {
	let trimmed = attrs.trim();
	if trimmed.is_empty() {
		return "";
	}
	let parts = split_attr_list(trimmed);
	// If there are named attributes (`window=...`, `role=...`), take the first
	// positional attribute; otherwise keep the full text (labels often contain
	// commas, e.g. `https://example.com[One, Two]`).
	let has_named = parts
		.iter()
		.skip(1)
		.any(|p| find_unquoted_eq(p.trim()).is_some());
	let raw = if has_named {
		unquote(parts[0].trim())
	} else {
		unquote(trimmed)
	};
	raw.strip_suffix('^').unwrap_or(raw)
}

/// Extracts the `alt` text from an image macro's `[alt, width, height]` or
/// `[alt="..."]`.
fn extract_image_alt(attrs: &str) -> String {
	let trimmed = attrs.trim();
	if trimmed.is_empty() {
		return String::new();
	}
	let parts = split_attr_list(trimmed);
	for part in &parts {
		let p = part.trim();
		if let Some(eq) = find_unquoted_eq(p)
			&& p[..eq].trim().eq_ignore_ascii_case("alt")
		{
			return unquote(p[eq + 1..].trim()).to_owned();
		}
	}
	let first = parts[0].trim();
	if find_unquoted_eq(first).is_some() {
		String::new()
	} else {
		unquote(first).to_owned()
	}
}

/// Constrained left boundary: start of string or preceded by a non-alphanumeric
/// character.
fn is_constrained_left(s: &str, idx: usize) -> bool {
	if idx == 0 {
		return true;
	}
	s[..idx]
		.chars()
		.next_back()
		.is_none_or(|c| !c.is_alphanumeric())
}

/// Constrained right boundary: end of string or followed by a non-alphanumeric
/// character.
fn is_constrained_right(s: &str, after: usize) -> bool {
	if after >= s.len() {
		return true;
	}
	s[after..]
		.chars()
		.next()
		.is_none_or(|c| !c.is_alphanumeric())
}

/// Finds the closing byte index of a constrained single-byte inline delimiter
/// (`*`, `_`, `` ` ``, `+`), rejecting leading/trailing whitespace inside the
/// span and optionally skipping over backtick code spans.
fn find_constrained_close(
	s: &str,
	inner_start: usize,
	delim: u8,
	skip_code: bool,
) -> Option<usize> {
	let first = s.get(inner_start..)?.chars().next()?;
	if first.is_whitespace() || first == char::from(delim) {
		return None;
	}
	let bytes = s.as_bytes();
	let mut i = inner_start;
	while i < bytes.len() {
		if bytes[i] == b'\\' && i + 1 < bytes.len() {
			i += 2;
			continue;
		}
		if skip_code
			&& bytes[i] == b'`'
			&& let Some(rel) = s[i + 1..].find('`')
		{
			i = i + 1 + rel + 1;
			continue;
		}
		if bytes[i] == delim && i > inner_start {
			let prev_ws = s[..i].chars().next_back().is_none_or(char::is_whitespace);
			if !prev_ws && is_constrained_right(s, i + 1) {
				return Some(i);
			}
		}
		i += 1;
	}
	None
}

/// Finds the closing byte index of an unconstrained two-character ASCII
/// delimiter (`**` or `__`), skipping backtick code spans.
fn find_unconstrained_close(s: &str, inner_start: usize, delim: &str) -> Option<usize> {
	let bytes = s.as_bytes();
	let delim_bytes = delim.as_bytes();
	let mut i = inner_start;
	while i + delim_bytes.len() <= bytes.len() {
		if bytes[i] == b'\\' && i + 1 < bytes.len() {
			i += 2;
			continue;
		}
		if bytes[i] == b'`'
			&& let Some(rel) = s[i + 1..].find('`')
		{
			i = i + 1 + rel + 1;
			continue;
		}
		if bytes[i..].starts_with(delim_bytes) && i > inner_start {
			return Some(i);
		}
		i += 1;
	}
	None
}

/// Truncates `s` to at most `max_bytes` on a valid UTF-8 character boundary.
fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
	if s.len() <= max_bytes {
		return s;
	}
	let mut end = max_bytes;
	while end > 0 && !s.is_char_boundary(end) {
		end -= 1;
	}
	&s[..end]
}

#[cfg(test)]
mod tests {
	use super::*;

	fn render(src: &str) -> String {
		convert_asciidoc(Path::new("doc.adoc"), src.as_bytes()).expect("asciidoc converts")
	}

	#[test]
	fn matches_extensions_and_rejects_pgp_and_binary() {
		assert!(matches_asciidoc(Path::new("guide.adoc"), b"= Guide\n"));
		assert!(matches_asciidoc(Path::new("README.ADOC"), b"= Readme\n"));
		assert!(matches_asciidoc(Path::new("manual.asciidoc"), b"= Manual\n"));
		assert!(matches_asciidoc(Path::new("notes.asc"), b"= Notes\n\nBody.\n"));
		assert!(matches_asciidoc(Path::new("empty.asc"), b""));

		// PGP ASCII-armored files with `.asc` must NOT match AsciiDoc.
		assert!(!matches_asciidoc(
			Path::new("pub.asc"),
			b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmQINBF...\n"
		));
		assert!(!matches_asciidoc(
			Path::new("sig.asc"),
			b"\xef\xbb\xbf  -----BEGIN PGP SIGNATURE-----\n"
		));
		assert!(!matches_asciidoc(
			Path::new("msg.asc"),
			b"-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n"
		));

		// Binary NULs and unrelated extensions are rejected.
		assert!(!matches_asciidoc(Path::new("corrupt.adoc"), b"= Title\0\x01"));
		assert!(!matches_asciidoc(Path::new("notes.md"), b"# Title\n"));
		assert!(!matches_asciidoc(Path::new("README"), b"= Title\n"));
	}

	#[test]
	fn document_header_title_author_revision_and_attributes() {
		let src = "\
= System Guide
Jane Doe <jane@example.com>
v2.1, 2026-04-01: Spring release
:project: Aiden
:version: 2.1
:tagline: Fast {project} v{version}

Welcome to {project} ({tagline}) by {author} ({revnumber}).
Escaped: \\{project} and {unknown}.
";
		let md = render(src);
		assert!(md.starts_with("# System Guide\n"), "{md}");
		assert!(
			md.contains("*Jane Doe <jane@example.com> — v2.1, 2026-04-01: Spring release*"),
			"{md}"
		);
		assert!(md.contains("Welcome to Aiden (Fast Aiden v2.1) by Jane Doe (2.1)."), "{md}");
		assert!(md.contains("Escaped: {project} and {unknown}."), "{md}");
	}

	#[test]
	fn section_headings_all_levels_and_thematic_break() {
		let src = "\
= Level 1

== Level 2

=== Level 3

==== Level 4

===== Level 5

====== Level 6 ======

'''

After rule.
";
		let md = render(src);
		assert!(md.contains("# Level 1\n"), "{md}");
		assert!(md.contains("## Level 2\n"), "{md}");
		assert!(md.contains("### Level 3\n"), "{md}");
		assert!(md.contains("#### Level 4\n"), "{md}");
		assert!(md.contains("##### Level 5\n"), "{md}");
		assert!(md.contains("###### Level 6\n"), "{md}");
		assert!(md.contains("\n---\n"), "{md}");
	}

	#[test]
	fn inline_formatting_bold_italic_mono_and_boundaries() {
		let src = "\
*bold* and **un**bold**ed** plus _italic_ and __un__ital__ic__.
Monospace `code` and ``un``mono``ed`` and snake_case_name and 2 * 3 * 4.
Nested *_bold italic_* and [.line-through]#removed#.
";
		let md = render(src);
		assert!(md.contains("**bold**"), "{md}");
		assert!(md.contains("**un**bold**ed**"), "{md}");
		assert!(md.contains("*italic*"), "{md}");
		assert!(md.contains("*un*ital*ic*"), "{md}");
		assert!(md.contains("`code`"), "{md}");
		assert!(md.contains("`un`mono`ed`"), "{md}");
		assert!(md.contains("snake_case_name"), "{md}");
		assert!(md.contains("2 * 3 * 4"), "{md}");
		assert!(md.contains("***bold italic***"), "{md}");
		assert!(md.contains("~~removed~~"), "{md}");
	}

	#[test]
	fn links_cross_references_and_images() {
		let src = "\
:imagesdir: assets

[[setup-sec]]
== Getting Started

Visit https://example.com[Example \
		           Site] or https://example.com/a_b_c.
Use link:guide.adoc[the guide^] or mailto:hi@example.com[Email].
See <<setup-sec>> and <<setup-sec,the setup section>>.

.Architecture Diagram
image::arch.png[System Architecture,640,480]

Inline icon: image:icon.svg[Badge].
";
		let md = render(src);
		assert!(md.contains("[Example Site](https://example.com)"), "{md}");
		assert!(md.contains("https://example.com/a_b_c"), "{md}");
		assert!(md.contains("[the guide](guide.adoc)"), "{md}");
		assert!(md.contains("[Email](mailto:hi@example.com)"), "{md}");
		assert!(md.contains("[Getting Started](#getting-started)"), "{md}");
		assert!(md.contains("[the setup section](#getting-started)"), "{md}");
		assert!(
			md.contains("**Architecture Diagram**\n\n![System Architecture](assets/arch.png)"),
			"{md}"
		);
		assert!(md.contains("![Badge](assets/icon.svg)"), "{md}");
	}

	#[test]
	fn delimited_source_literal_quote_and_comments() {
		let src = "\
:name: World
// Single line comment stripped.

////
Multi-line comment block
also stripped completely.
////

[source,rust]
----
// Comment inside Rust stays!
fn greet() {
    println!(\"Hello {name}\");
}
----

....
literal *not bold* {name}
....

[quote, Ada Lovelace, Notes]
____
The Analytical Engine weaves algebraical patterns.
____
";
		let md = render(src);
		assert!(!md.contains("Single line comment stripped"), "{md}");
		assert!(!md.contains("Multi-line comment block"), "{md}");
		assert!(md.contains("```rust\n// Comment inside Rust stays!\n"), "{md}");
		assert!(md.contains("println!(\"Hello {name}\");"), "{md}");
		assert!(md.contains("```\nliteral *not bold* {name}\n```"), "{md}");
		assert!(
			md.contains(
				"> The Analytical Engine weaves algebraical patterns.\n>\n> — Ada Lovelace, *Notes*"
			),
			"{md}"
		);
	}

	#[test]
	fn admonitions_paragraph_and_block_styles() {
		let src = "\
NOTE: Keep it simple.

TIP: Press Cmd+K.

IMPORTANT: Back up data.

WARNING: Hot surface.

CAUTION: Irreversible action.

[NOTE]
====
Multi-paragraph admonition.

With *bold* text.
====
";
		let md = render(src);
		assert!(md.contains("> [!NOTE]\n> Keep it simple."), "{md}");
		assert!(md.contains("> [!TIP]\n> Press Cmd+K."), "{md}");
		assert!(md.contains("> [!IMPORTANT]\n> Back up data."), "{md}");
		assert!(md.contains("> [!WARNING]\n> Hot surface."), "{md}");
		assert!(md.contains("> [!CAUTION]\n> Irreversible action."), "{md}");
		assert!(
			md.contains("> [!NOTE]\n> Multi-paragraph admonition.\n>\n> With **bold** text."),
			"{md}"
		);
	}

	#[test]
	fn lists_unordered_ordered_checklist_and_description() {
		let src = "\
* First
** Nested
- Dash item

* [x] Done task
* [ ] Todo task
* [*] Star task

. Step one
.. Substep A
.. Substep B
. Step two

CPU:: Central Processing Unit
RAM::
Random Access Memory
";
		let md = render(src);
		assert!(md.contains("- First\n  - Nested\n- Dash item"), "{md}");
		assert!(md.contains("- [x] Done task\n- [ ] Todo task\n- [x] Star task"), "{md}");
		assert!(md.contains("1. Step one\n   1. Substep A\n   2. Substep B\n2. Step two"), "{md}");
		assert!(md.contains("- **CPU**: Central Processing Unit"), "{md}");
		assert!(md.contains("- **RAM**: Random Access Memory"), "{md}");
	}

	#[test]
	fn tables_with_alignments_cell_styles_and_escaped_pipes() {
		let src = "\
.Metrics
[cols=\"<,^,>\", options=\"header\"]
|===
| Name | Count | Notes

| `a \\| b` | 42 s|Important
m|init()
| 7
e|fast
|===
";
		let md = render(src);
		assert!(md.contains("**Metrics**"), "{md}");
		assert!(md.contains("| Name | Count | Notes |"), "{md}");
		assert!(md.contains("| --- | :---: | ---: |"), "{md}");
		assert!(md.contains("| `a \\| b` | 42 | **Important** |"), "{md}");
		assert!(md.contains("| `init()` | 7 | *fast* |"), "{md}");
	}

	#[test]
	fn untrusted_and_degenerate_inputs_never_panic() {
		// Invalid UTF-8.
		let bad_utf8 = b"= Title\n\n\xff\xfe *bold*\n";
		let md = convert_asciidoc(Path::new("bad.adoc"), bad_utf8).expect("lossy utf8");
		assert!(md.contains("# Title"), "{md}");
		assert!(md.contains("**bold**"), "{md}");

		// Unclosed delimited blocks.
		for unclosed in [
			"[source,rust]\n----\nfn main() {",
			"....\nunclosed literal",
			"////\nunclosed comment",
			"____\nunclosed quote",
			"[WARNING]\n====\nunclosed admon",
			"|===\n| A | B\n| 1",
		] {
			let _ = render(unclosed);
		}

		// Cyclic and exponential attribute expansion.
		let cyclic = ":a: {b}\n:b: {a}\nValue: {a}\n";
		let _ = render(cyclic);

		let bomb = ":a: 0123456789abcdef\n:b: {a}{a}{a}{a}\n:c: {b}{b}{b}{b}\n:d: {c}{c}{c}{c}\n:e: \
		            {d}{d}{d}{d}\n{e}\n";
		let out = render(bomb);
		assert!(out.len() <= MAX_EXPANDED_BYTES + 16);

		// Deeply nested blocks and inline delimiters.
		let mut nested_blocks = String::new();
		for _ in 0..40 {
			nested_blocks.push_str("====\n");
		}
		nested_blocks.push_str("deep\n");
		let _ = render(&nested_blocks);

		let huge_cols = "[cols=\"999999*\"]\n|===\n| A\n|===\n";
		let _ = render(huge_cols);

		// Multi-byte UTF-8 inside unconstrained & constrained formatting.
		let utf8 = "**café** and __naïve__ and ``日本語`` and *über*.\n";
		let utf8_md = render(utf8);
		assert!(utf8_md.contains("**café**"), "{utf8_md}");
		assert!(utf8_md.contains("*naïve*"), "{utf8_md}");
		assert!(utf8_md.contains("`日本語`"), "{utf8_md}");
		assert!(utf8_md.contains("**über**"), "{utf8_md}");
	}
}
