//! Ops on JSON-family text answered by minimal splices that copy the file's
//! own layout.

use super::{
	read::Parser,
	style::{Style, block_start, comma_after, indent_at, line_start, quote, starts_line},
};
use crate::{EditError, Format, New, Node, NodeId, Op, Splice, Tree, Value};

type Result<T, E = EditError> = std::result::Result<T, E>;

/// The text a new entry is written as, given the indentation of its line
/// and whether it goes on one line.
type Head<'h> = dyn FnMut(&str, bool) -> Result<String> + 'h;

/// See [`super::edit`].
pub(super) fn edit(tree: &Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>> {
	if !tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	let cx = Cx {
		tree,
		text,
		st: Style::detect(tree, text),
		jsonl: tree.format == Format::Jsonl,
		json5: tree.format == Format::Json5,
	};
	let mut out = match *op {
		Op::Set { node, value } => cx.set(node, value)?,
		Op::Rename { node, key } => cx.rename(node, key)?,
		Op::Insert { parent, index, key, value } => cx.insert(parent, index, key, value)?,
		Op::Remove { node } => {
			let parent = cx.node(node)?.parent;
			let parent =
				parent.ok_or(EditError::Unsupported("the document itself cannot be removed"))?;
			cx.cut(parent, node)
		},
		Op::Move { node, index } => cx.mv(node, index)?,
		Op::Comment { node, text } => cx.comment(node, text)?,
	};
	out.retain(|s| text[s.range.clone()] != s.text);
	out.sort_by_key(|s| (s.range.start, s.range.end));
	Ok(out)
}

struct Cx<'a> {
	tree:  &'a Tree,
	text:  &'a str,
	st:    Style,
	jsonl: bool,
	json5: bool,
}

impl Cx<'_> {
	fn node(&self, id: NodeId) -> Result<&Node> {
		self.tree.get(id).ok_or(EditError::Missing)
	}

	/// Whether commas separate `parent`'s children (not JSON Lines records).
	fn commas(&self, parent: NodeId) -> bool {
		!(self.tree.stream && parent == NodeId::ROOT)
	}

	/// The quote at `pos`, if a string or key starts there.
	fn quote_at(&self, pos: usize) -> Option<char> {
		match self.text.as_bytes().get(pos) {
			Some(b'"') => Some('"'),
			Some(b'\'') => Some('\''),
			_ => None,
		}
	}

	/// The quote string values near `parent` use.
	fn value_quote(&self, parent: Option<NodeId>) -> char {
		if !self.json5 {
			return '"';
		}
		parent
			.into_iter()
			.flat_map(|p| &self.tree.node(p).children)
			.map(|&c| self.tree.node(c))
			.find(|n| matches!(n.value, Value::Str(_)))
			.and_then(|n| self.quote_at(n.span.start))
			.unwrap_or(self.st.quote)
	}

	/// The quote `parent`'s keys use.
	fn key_quote(&self, parent: NodeId) -> char {
		if !self.json5 {
			return '"';
		}
		self
			.tree
			.node(parent)
			.children
			.iter()
			.find_map(|&c| {
				self
					.tree
					.node(c)
					.key
					.as_ref()
					.and_then(|k| self.quote_at(k.span.start))
			})
			.unwrap_or(self.st.quote)
	}

	/// Whether `parent`'s keys are mostly unquoted (JSON5).
	fn bare_keys(&self, parent: NodeId) -> bool {
		if !self.json5 {
			return false;
		}
		let (mut bare, mut quoted) = (0, 0);
		for &c in &self.tree.node(parent).children {
			if let Some(k) = &self.tree.node(c).key {
				if self.quote_at(k.span.start).is_some() {
					quoted += 1;
				} else {
					bare += 1;
				}
			}
		}
		if bare == quoted {
			self.st.bare
		} else {
			bare > quoted
		}
	}

	/// The key–value separator `parent`'s members use.
	fn colon(&self, parent: NodeId) -> &str {
		self
			.tree
			.node(parent)
			.children
			.iter()
			.find_map(|&c| {
				let n = self.tree.node(c);
				let gap = self.text.get(n.key.as_ref()?.span.end..n.span.start)?;
				(gap.trim_matches([' ', '\t']) == ":").then_some(gap)
			})
			.unwrap_or(&self.st.colon)
	}

	fn float(&self, f: f64) -> Result<String> {
		if f.is_finite() {
			return Ok(format!("{f:?}"));
		}
		if !self.json5 {
			return Err(EditError::Unsupported("JSON has no Infinity or NaN"));
		}
		Ok(if f.is_nan() {
			"NaN"
		} else if f > 0.0 {
			"Infinity"
		} else {
			"-Infinity"
		}
		.to_owned())
	}

	/// A literal typed in the file's syntax, checked by parsing it.
	fn literal(&self, lit: &str) -> Result<String> {
		let lit = lit.trim();
		let format = if self.jsonl {
			Format::Json
		} else {
			self.tree.format
		};
		let (tree, commented) = Parser::new(lit, format).run_noting_comments();
		if let Some(e) = tree.errors.first() {
			return Err(EditError::Invalid(e.message.clone()));
		}
		if commented {
			return Err(EditError::Invalid("a value cannot hold comments".into()));
		}
		if self.jsonl && lit.contains('\n') {
			return Ok(self.st.json(&tree.to_json(NodeId::ROOT), "", true));
		}
		Ok(lit.to_owned())
	}

	/// `new` written at a line indented by `indent`, strings quoted with
	/// `q`.
	fn value(&self, new: New<'_>, indent: &str, inline: bool, q: char) -> Result<String> {
		Ok(match new {
			New::Null => "null".into(),
			New::Bool(b) => b.to_string(),
			New::Int(i) => i.to_string(),
			New::Float(f) => self.float(f)?,
			New::Str(s) => {
				let mut out = String::with_capacity(s.len() + 2);
				quote(&mut out, s, q);
				out
			},
			New::Literal(lit) => self.literal(lit)?,
			New::Map => "{}".into(),
			New::List => "[]".into(),
			New::Json(v) => self.st.json(v, indent, inline || self.jsonl),
		})
	}

	/// Whether `id` already holds `new` (its literal then stays as written).
	fn unchanged(&self, id: NodeId, n: &Node, new: New<'_>) -> bool {
		match (new, &n.value) {
			(New::Null, Value::Null) => true,
			(New::Bool(a), Value::Bool(b)) => a == *b,
			(New::Int(a), Value::Int(b)) => a == *b,
			(New::Float(a), Value::Float(b)) => a == *b || (a.is_nan() && b.is_nan()),
			(New::Str(a), Value::Str(b)) => a == b,
			(New::Map, Value::Map) | (New::List, Value::List) => n.children.is_empty(),
			(New::Literal(lit), _) => self.text[n.span.clone()] == *lit.trim(),
			(New::Json(v), _) => !self.has_non_finite(id) && self.tree.to_json(id) == *v,
			_ => false,
		}
	}

	/// Whether `id` holds Infinity or NaN somewhere (JSON shows them as
	/// `null`).
	fn has_non_finite(&self, id: NodeId) -> bool {
		let mut stack = vec![id];
		while let Some(id) = stack.pop() {
			let n = self.tree.node(id);
			if matches!(n.value, Value::Float(f) if !f.is_finite()) {
				return true;
			}
			stack.extend(&n.children);
		}
		false
	}

	fn set(&self, id: NodeId, new: New<'_>) -> Result<Vec<Splice>> {
		let n = self.node(id)?;
		if self.tree.stream && id == NodeId::ROOT {
			return Err(EditError::Unsupported("JSON Lines records are set one by one"));
		}
		if self.unchanged(id, n, new) {
			return Ok(Vec::new());
		}
		let parent_inline = n.parent.is_some_and(|p| self.tree.node(p).inline);
		let inline = parent_inline || (n.inline && !n.children.is_empty());
		let q = match n.value {
			Value::Str(_) => self.quote_at(n.span.start).unwrap_or(self.st.quote),
			_ => self.value_quote(n.parent),
		};
		let text = self.value(new, indent_at(self.text, n.entry.start), inline, q)?;
		Ok(vec![Splice { range: n.span.clone(), text }])
	}

	fn rename(&self, id: NodeId, name: &str) -> Result<Vec<Splice>> {
		let n = self.node(id)?;
		let key = n
			.key
			.as_ref()
			.ok_or_else(|| EditError::Invalid("list items have no keys".into()))?;
		if key.name == name {
			return Ok(Vec::new());
		}
		let parent = n.parent.ok_or(EditError::Missing)?;
		let p = self.tree.node(parent);
		if p
			.children
			.iter()
			.any(|&c| c != id && self.tree.node(c).name() == Some(name))
		{
			return Err(EditError::Invalid(format!("the map already has the key {name:?}")));
		}
		let q = self.quote_at(key.span.start).unwrap_or(self.st.quote);
		let text = Style::key(name, self.bare_keys(parent), q);
		Ok(vec![Splice { range: key.span.clone(), text }])
	}

	fn insert(
		&self,
		parent: NodeId,
		index: usize,
		key: Option<&str>,
		new: New<'_>,
	) -> Result<Vec<Splice>> {
		let p = self.node(parent)?;
		if !p.value.is_container() {
			return Err(EditError::Missing);
		}
		if index > p.children.len() {
			return Err(EditError::Invalid(format!("index {index} is past the end")));
		}
		let prefix = match (p.value == Value::Map, key) {
			(true, Some(k)) => {
				if self.tree.child(parent, k).is_some() {
					return Err(EditError::Invalid(format!("the map already has the key {k:?}")));
				}
				let key = Style::key(k, self.bare_keys(parent), self.key_quote(parent));
				format!("{key}{}", self.colon(parent))
			},
			(true, None) => return Err(EditError::Invalid("a map member needs a key".into())),
			(false, Some(_)) => return Err(EditError::Invalid("list items have no keys".into())),
			(false, None) => String::new(),
		};
		let q = self.value_quote(Some(parent));
		let before = p.children.get(index).copied();
		self.place(
			parent,
			before,
			None,
			&mut |indent, inline| Ok(format!("{prefix}{}", self.value(new, indent, inline, q)?)),
			"",
		)
	}

	/// The splices that take `id` out of `parent`: its entry, comma,
	/// comments above and its whole line when it stands alone.
	fn cut(&self, parent: NodeId, id: NodeId) -> Vec<Splice> {
		let t = self.text;
		let (p, n) = (self.tree.node(parent), self.tree.node(id));
		let siblings = &p.children;
		let i = siblings.iter().position(|&c| c == id).unwrap_or_default();
		let commas = self.commas(parent);
		let comma = if commas {
			comma_after(t, n.span.end)
		} else {
			None
		};
		let tail = n.entry.end.max(comma.map_or(0, |c| c + 1));
		let bs = block_start(n);
		let gone = |range: std::ops::Range<usize>| Splice { range, text: String::new() };
		if commas && siblings.len() == 1 {
			let (open, close) = (p.span.start + 1, p.span.end - 1);
			if t[open..bs].trim().is_empty() && t[tail..close].trim().is_empty() {
				return vec![gone(open..close)];
			}
		}
		let mut out = Vec::new();
		if !p.inline && starts_line(t, bs) {
			let mut start = line_start(t, bs);
			let rest = &t[tail..];
			let eol = rest.find('\n');
			let line_rest = &rest[..eol.unwrap_or(rest.len())];
			let end = if line_rest.trim().is_empty() {
				if let Some(e) = eol {
					tail + e + 1
				} else {
					// The text's last line: its line break above goes instead.
					if start > 0 {
						start -= 1;
						if start > 0 && t.as_bytes()[start - 1] == b'\r' {
							start -= 1;
						}
					}
					t.len()
				}
			} else {
				start = bs;
				tail + (line_rest.len() - line_rest.trim_start().len())
			};
			if commas && comma.is_none() && i > 0 && i + 1 == siblings.len() {
				let prev = self.tree.node(siblings[i - 1]);
				if let Some(pc) = comma_after(t, prev.span.end) {
					out.push(gone(pc..pc + 1));
				}
			}
			out.push(gone(start..end));
		} else if let Some(&next) = siblings.get(i + 1) {
			out.push(gone(bs..block_start(self.tree.node(next))));
		} else if i > 0 {
			let prev = self.tree.node(siblings[i - 1]);
			out.push(match comma_after(t, prev.span.end) {
				Some(pc) if comma.is_some() => gone(pc + 1..tail),
				Some(pc) => gone(pc..n.entry.end),
				None => gone(bs..tail),
			});
		} else {
			out.push(gone(bs..tail));
		}
		out
	}

	fn mv(&self, id: NodeId, index: usize) -> Result<Vec<Splice>> {
		let n = self.node(id)?;
		let parent = n
			.parent
			.ok_or(EditError::Unsupported("the document itself cannot move"))?;
		let p = self.tree.node(parent);
		if index > p.children.len() {
			return Err(EditError::Invalid(format!("index {index} is past the end")));
		}
		let i = p.children.iter().position(|&c| c == id).unwrap_or_default();
		if index == i || index == i + 1 {
			return Ok(Vec::new());
		}
		let t = self.text;
		let mut out = self.cut(parent, id);
		let comma = if self.commas(parent) {
			comma_after(t, n.span.end)
		} else {
			None
		};
		let head = t[block_start(n)..n.span.end].to_owned();
		let tail = match comma {
			Some(c) if c < n.entry.end => format!("{}{}", &t[n.span.end..c], &t[c + 1..n.entry.end]),
			_ => t[n.span.end..n.entry.end].to_owned(),
		};
		let before = p.children.get(index).copied();
		out.extend(self.place(parent, before, Some(id), &mut |_, _| Ok(head.clone()), &tail)?);
		Ok(out)
	}

	/// The splices that put an entry (`head`, then a comment `tail` after
	/// its comma) among `parent`'s children other than `exclude`: before
	/// `before`, or last.
	fn place(
		&self,
		parent: NodeId,
		before: Option<NodeId>,
		exclude: Option<NodeId>,
		head: &mut Head<'_>,
		tail: &str,
	) -> Result<Vec<Splice>> {
		let (t, nl) = (self.text, self.st.nl);
		let p = self.tree.node(parent);
		let commas = self.commas(parent);
		let sep = if commas { "," } else { "" };
		let Some(last) = p.children.iter().copied().rfind(|&c| Some(c) != exclude) else {
			return self.fill(parent, head, tail);
		};
		// A `//` comment ends its line: what follows on it moves down.
		let line_comment = tail.trim_start().starts_with("//");
		if let Some(c) = before {
			let bs = block_start(self.tree.node(c));
			if !p.inline && starts_line(t, bs) {
				let ls = line_start(t, bs);
				let indent = &t[ls..bs];
				let h = head(indent, self.jsonl)?;
				return Ok(vec![insert(ls, format!("{indent}{h}{sep}{tail}{nl}"))]);
			}
			let indent = indent_at(t, bs);
			let h = head(indent, true)?;
			let gap = if line_comment {
				format!("{nl}{indent}")
			} else {
				self.st.space.clone()
			};
			return Ok(vec![insert(bs, format!("{h}{sep}{tail}{gap}"))]);
		}
		let ln = self.tree.node(last);
		let comma = if commas {
			comma_after(t, ln.span.end)
		} else {
			None
		};
		let trailing = comma.is_some() && matches!(self.tree.format, Format::Jsonc | Format::Json5);
		let tsep = if trailing { "," } else { "" };
		let indent = indent_at(t, ln.entry.start);
		if !p.inline && starts_line(t, block_start(ln)) {
			let h = head(indent, self.jsonl)?;
			let at = ln.entry.end.max(comma.map_or(0, |c| c + 1));
			let text = format!("{nl}{indent}{h}{tsep}{tail}");
			return Ok(if commas && comma.is_none() {
				if at == ln.span.end {
					vec![insert(at, format!(",{text}"))]
				} else {
					vec![insert(ln.span.end, ",".into()), insert(at, text)]
				}
			} else {
				vec![insert(at, text)]
			});
		}
		let h = head(indent, true)?;
		let end = if line_comment {
			format!("{nl}{indent}")
		} else {
			String::new()
		};
		let space = &self.st.space;
		Ok(vec![match comma {
			Some(c) => insert(c + 1, format!("{space}{h}{tsep}{tail}{end}")),
			None => insert(ln.span.end, format!("{sep}{space}{h}{tail}{end}")),
		}])
	}

	/// The splices that put the first entry into empty `parent`.
	fn fill(&self, parent: NodeId, head: &mut Head<'_>, tail: &str) -> Result<Vec<Splice>> {
		let (t, nl) = (self.text, self.st.nl);
		if !self.commas(parent) {
			let h = head("", true)?;
			let pre = if t.is_empty() || t.ends_with('\n') {
				""
			} else {
				nl
			};
			return Ok(vec![insert(t.len(), format!("{pre}{h}{tail}{nl}"))]);
		}
		let p = self.tree.node(parent);
		let (open, close) = (p.span.start + 1, p.span.end - 1);
		let inside = &t[open..close];
		let kept = inside.trim_end();
		let in_line = p.parent.is_some_and(|g| self.tree.node(g).inline);
		if !self.jsonl && (!in_line || !p.inline) {
			let indent = indent_at(t, p.span.start);
			let inner = format!("{indent}{}", self.st.unit);
			let h = head(&inner, false)?;
			let tsep = if self.st.trailing { "," } else { "" };
			let entry = format!("{nl}{inner}{h}{tsep}{tail}");
			return Ok(vec![if kept.trim_start().is_empty() {
				Splice { range: open..close, text: format!("{entry}{nl}{indent}") }
			} else {
				insert(open + kept.len(), entry)
			}]);
		}
		let h = head(indent_at(t, p.span.start), true)?;
		let pad = if p.value == Value::Map {
			self.st.pad_map
		} else {
			self.st.pad_list
		};
		let pad = if pad { " " } else { "" };
		Ok(vec![if kept.trim_start().is_empty() {
			Splice { range: open..close, text: format!("{pad}{h}{tail}{pad}") }
		} else {
			insert(open + kept.len(), format!("{}{h}{tail}", self.st.space))
		}])
	}

	fn comment(&self, id: NodeId, text: Option<&str>) -> Result<Vec<Splice>> {
		let marker = self.tree.format.comment().ok_or(match self.tree.format {
			Format::Jsonl => EditError::Unsupported("JSON Lines has no comments"),
			_ => EditError::Unsupported("JSON has no comments"),
		})?;
		let n = self.node(id)?;
		let t = self.text;
		if !starts_line(t, n.entry.start) {
			return Err(EditError::Unsupported(
				"a value sharing its line cannot have a comment above it",
			));
		}
		let at = line_start(t, n.entry.start);
		let start = n
			.comments
			.before
			.first()
			.map_or(at, |c| line_start(t, c.span.start));
		let indent = indent_at(t, n.entry.start);
		let nl = self.st.nl;
		let lines = text.map_or_else(String::new, |s| {
			s.split('\n')
				.map(|l| {
					let l = l.strip_suffix('\r').unwrap_or(l);
					if l.is_empty() {
						format!("{indent}{marker}{nl}")
					} else {
						format!("{indent}{marker} {l}{nl}")
					}
				})
				.collect()
		});
		Ok(vec![Splice { range: start..at, text: lines }])
	}
}

const fn insert(at: usize, text: String) -> Splice {
	Splice { range: at..at, text }
}
