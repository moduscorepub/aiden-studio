//! The YAML editor: [`Op`]s answered by splices written in the style around
//! them (indentation unit, sequence indentation, quotes, layout, line
//! endings).

use serde_json::Value as Json;

use super::{
	parse::{self, Meta, Style},
	scalar,
};
use crate::{EditError, New, Node, NodeId, Op, Splice, Tree, Value};

/// See [`super::edit`].
pub(super) fn edit(tree: &Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
	if !tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	let parsed = parse::parse(text);
	if parsed.tree.len() != tree.len() || !parsed.tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	let ed = Ed::new(text, &parsed.tree, &parsed.meta);
	match *op {
		Op::Set { node, value } => ed.set(node, value),
		Op::Rename { node, key } => ed.rename(node, key),
		Op::Insert { parent, index, key, value } => ed.insert(parent, index, key, value),
		Op::Remove { node } => ed.remove(node),
		Op::Move { node, index } => ed.move_to(node, index),
		Op::Comment { node, text } => ed.comment(node, text),
	}
}

/// A value to write: text already in YAML syntax, or a value to render.
enum Val {
	Text(String),
	Json(Json),
}

/// Where a node sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
	/// The document (or one of a stream's documents).
	Top,
	/// A block mapping member.
	Member,
	/// A block sequence item.
	Item,
	/// An entry of a flow collection.
	Flow,
}

/// The text, its tree and how the file is written.
struct Ed<'a> {
	s:          &'a str,
	b:          &'a [u8],
	t:          &'a Tree,
	m:          &'a [Meta],
	nl:         &'static str,
	/// Spaces a nested mapping is indented by.
	unit:       usize,
	/// Spaces a sequence under a key is indented by (0: at the key's
	/// column).
	seq_indent: usize,
	/// Spaces after an item's `-`.
	gap:        usize,
	/// The quotes strings that need them get.
	quote:      Style,
}

impl<'a> Ed<'a> {
	fn new(s: &'a str, t: &'a Tree, m: &'a [Meta]) -> Self {
		let b = s.as_bytes();
		let (mut unit, mut seq, mut gap) = (None, None, None);
		let (mut singles, mut doubles) = (0, 0);
		for id in t.ids() {
			let node = t.node(id);
			let meta = &m[id.index()];
			if matches!(node.value, Value::Str(_)) {
				match meta.style {
					Style::Single => singles += 1,
					Style::Double => doubles += 1,
					_ => {},
				}
			}
			let Some(parent) = node.parent else { continue };
			if meta.flow || (t.stream && parent == NodeId::ROOT) {
				continue;
			}
			if node.key.is_none()
				&& meta.style != Style::Empty
				&& !b[meta.lead..node.entry.start]
					.iter()
					.any(|&c| c == b'\n' || c == b'\r')
			{
				gap.get_or_insert(node.entry.start - meta.lead - 1);
			}
			if meta.style == Style::Block
				&& node.key.is_some()
				&& let Some(&first) = node.children.first()
			{
				let d = m[first.index()].col as isize - meta.col as isize;
				if node.value == Value::Map && d > 0 {
					unit.get_or_insert(d as usize);
				} else if node.value == Value::List {
					seq.get_or_insert_with(|| d.max(0) as usize);
				}
			}
		}
		let unit = unit.unwrap_or(2);
		Self {
			s,
			b,
			t,
			m,
			nl: if s.contains("\r\n") { "\r\n" } else { "\n" },
			unit,
			seq_indent: seq.unwrap_or(unit),
			gap: gap.filter(|&g| g > 0).unwrap_or(1),
			quote: if singles > doubles {
				Style::Single
			} else {
				Style::Double
			},
		}
	}

	fn node(&self, id: NodeId) -> Result<&'a Node, EditError> {
		self.t.get(id).ok_or(EditError::Missing)
	}

	const fn meta(&self, id: NodeId) -> &'a Meta {
		&self.m[id.index()]
	}

	fn kind(&self, id: NodeId) -> Kind {
		let node = self.t.node(id);
		if self.meta(id).flow {
			Kind::Flow
		} else if node.parent.is_none() || (self.t.stream && node.parent == Some(NodeId::ROOT)) {
			Kind::Top
		} else if node.key.is_some() {
			Kind::Member
		} else {
			Kind::Item
		}
	}

	fn line_start(&self, i: usize) -> usize {
		self.b[..i]
			.iter()
			.rposition(|&c| c == b'\n' || c == b'\r')
			.map_or(0, |p| p + 1)
	}

	const fn line_end(&self, mut i: usize) -> usize {
		while i < self.b.len() && !matches!(self.b[i], b'\n' | b'\r') {
			i += 1;
		}
		i
	}

	fn past_break(&self, i: usize) -> usize {
		match self.b.get(i) {
			Some(b'\r') if self.b.get(i + 1) == Some(&b'\n') => i + 2,
			Some(b'\r' | b'\n') => i + 1,
			_ => i,
		}
	}

	fn col(&self, i: usize) -> usize {
		i - self.line_start(i)
	}

	fn only_ws_before(&self, i: usize) -> bool {
		self.b[self.line_start(i)..i].iter().all(|&c| scalar::ws(c))
	}

	/// Where `id`'s entry starts with the comments above it.
	fn chunk_start(&self, id: NodeId) -> usize {
		let node = self.t.node(id);
		if self.meta(id).flow {
			return node.entry.start;
		}
		node
			.comments
			.before
			.first()
			.map_or_else(|| self.meta(id).lead, |c| c.span.start)
	}

	/// The bytes from `id`'s indicator to its value's end (with a trailing
	/// comment), and what to keep of them: its anchor and that comment.
	fn head_region(&self, id: NodeId) -> (std::ops::Range<usize>, String, String) {
		let node = self.t.node(id);
		let m = self.meta(id);
		let anchor = m
			.anchor
			.as_ref()
			.filter(|a| a.start >= m.head)
			.map_or_else(String::new, |a| format!(" {}", &self.s[a.clone()]));
		let comment = node
			.comments
			.after
			.as_ref()
			.filter(|c| c.span.start >= m.head && !node.span.contains(&c.span.start));
		let end = comment.map_or(node.span.end, |c| c.span.end.max(node.span.end));
		let comment = comment.map_or_else(String::new, |c| format!(" {}", &self.s[c.span.clone()]));
		(m.head..end, anchor, comment)
	}

	/// The value to write for `new` (`flow`: inside a flow collection).
	fn val(new: New<'_>, flow: bool) -> Result<Val, EditError> {
		Ok(match new {
			New::Null => Val::Text("null".into()),
			New::Bool(b) => Val::Text(b.to_string()),
			New::Int(i) => Val::Text(i.to_string()),
			New::Float(f) => Val::Text(scalar::float_text(f)),
			New::Str(s) => Val::Json(Json::String(s.to_owned())),
			New::Map => Val::Text("{}".into()),
			New::List => Val::Text("[]".into()),
			New::Json(v) => Val::Json(v.clone()),
			New::Literal(lit) => Self::literal(lit, flow)?,
		})
	}

	/// A literal checked by parsing: block YAML is rewritten in place,
	/// one-line values are kept as typed.
	fn literal(lit: &str, flow: bool) -> Result<Val, EditError> {
		let lit = lit.trim();
		let bad = || EditError::Invalid(format!("`{lit}` is not a YAML value"));
		let p = parse::parse(lit);
		if lit.is_empty() || !p.tree.errors.is_empty() || p.tree.stream {
			return Err(bad());
		}
		let root = p.tree.root();
		if p.meta[0].style == Style::Block || lit.contains(['\n', '\r']) {
			return Ok(Val::Json(p.tree.to_json(NodeId::ROOT)));
		}
		if root.span.is_empty() || !lit[root.span.end..].trim().is_empty() {
			return Err(bad());
		}
		if flow {
			let q = parse::parse(&format!("[{lit}]"));
			if !q.tree.errors.is_empty() || q.tree.root().children.len() != 1 {
				return Err(bad());
			}
		}
		Ok(Val::Text(lit.to_owned()))
	}

	/// Whether `new` is what `id` already holds.
	fn same(&self, id: NodeId, new: New<'_>) -> bool {
		let node = self.t.node(id);
		let v = &node.value;
		match new {
			New::Null => *v == Value::Null,
			New::Bool(b) => *v == Value::Bool(b),
			New::Int(i) => *v == Value::Int(i),
			New::Float(f) => matches!(*v, Value::Float(g) if g == f || (g.is_nan() && f.is_nan())),
			New::Str(s) => matches!(v, Value::Str(x) if x == s),
			New::Literal(l) => self.s[node.span.clone()] == *l.trim(),
			New::Map => *v == Value::Map && node.children.is_empty(),
			New::List => *v == Value::List && node.children.is_empty(),
			New::Json(j) => {
				!matches!(v, Value::Other { .. } | Value::Date(_))
					&& !matches!(v, Value::Float(f) if !f.is_finite())
					&& self.t.to_json(id) == *j
			},
		}
	}

	fn quoted(&self, s: &str) -> String {
		if self.quote == Style::Single {
			scalar::single(s).unwrap_or_else(|| scalar::double(s))
		} else {
			scalar::double(s)
		}
	}

	/// Key `k` in `hint`'s quotes, plain when it can be.
	fn key_text(&self, k: &str, flow: bool, hint: Style) -> String {
		match hint {
			Style::Single => scalar::single(k).unwrap_or_else(|| scalar::double(k)),
			Style::Double => scalar::double(k),
			_ if scalar::plain_ok(k, flow, true) => k.to_owned(),
			_ => self.quoted(k),
		}
	}

	/// String `s` on one line in `hint`'s quotes, plain when it can be.
	fn str_inline(&self, s: &str, flow: bool, hint: Style) -> String {
		match hint {
			Style::Single => scalar::single(s).unwrap_or_else(|| scalar::double(s)),
			Style::Double => scalar::double(s),
			_ if scalar::plain_ok(s, flow, false) => s.to_owned(),
			_ => self.quoted(s),
		}
	}

	/// `v` on one line: scalars, empty collections and (in flow) any value.
	fn inline(&self, v: &Json, flow: bool, hint: Style) -> Option<String> {
		Some(match v {
			Json::Null => "null".into(),
			Json::Bool(b) => b.to_string(),
			Json::Number(n) => n.to_string(),
			Json::String(s) => self.str_inline(s, flow, hint),
			Json::Array(a) if a.is_empty() => "[]".into(),
			Json::Object(o) if o.is_empty() => "{}".into(),
			_ if flow => self.flow_text(v),
			_ => return None,
		})
	}

	fn flow_text(&self, v: &Json) -> String {
		match v {
			Json::Array(a) if !a.is_empty() => {
				let items: Vec<String> = a.iter().map(|x| self.flow_text(x)).collect();
				format!("[{}]", items.join(", "))
			},
			Json::Object(o) if !o.is_empty() => {
				let members: Vec<String> = o
					.iter()
					.map(|(k, x)| {
						format!("{}: {}", self.key_text(k, true, Style::Plain), self.flow_text(x))
					})
					.collect();
				format!("{{{}}}", members.join(", "))
			},
			_ => self.inline(v, true, Style::Plain).unwrap_or_default(),
		}
	}

	fn val_flow(&self, val: &Val, hint: Style) -> String {
		match val {
			Val::Text(t) => t.clone(),
			Val::Json(Json::String(s)) => self.str_inline(s, true, hint),
			Val::Json(v) => self.flow_text(v),
		}
	}

	/// The lines of non-empty collection `v` at column `col`, each after a
	/// line break.
	fn block(&self, v: &Json, col: usize, out: &mut String) {
		match v {
			Json::Object(o) => {
				for (k, x) in o {
					out.push_str(self.nl);
					push_spaces(out, col);
					out.push_str(&self.key_text(k, false, Style::Plain));
					out.push(':');
					self.after(x, col, false, Style::Plain, out);
				}
			},
			Json::Array(a) => {
				for x in a {
					out.push_str(self.nl);
					push_spaces(out, col);
					out.push('-');
					self.after(x, col, true, Style::Plain, out);
				}
			},
			_ => {},
		}
	}

	/// What follows the `:` of a key or the `-` of an item at column `col`.
	fn after(&self, x: &Json, col: usize, item: bool, hint: Style, out: &mut String) {
		let sep = if item { self.gap } else { 1 };
		match x {
			Json::Object(o) if !o.is_empty() => self.nested(x, col, item, self.unit, out),
			Json::Array(a) if !a.is_empty() => self.nested(x, col, item, self.seq_indent, out),
			Json::String(s) if s.contains('\n') => {
				push_spaces(out, sep);
				let indent = " ".repeat(col + self.unit);
				out.push_str(
					&scalar::block(s, &indent, self.nl, false).unwrap_or_else(|| scalar::double(s)),
				);
			},
			_ => {
				push_spaces(out, sep);
				out.push_str(&self.inline(x, false, hint).unwrap_or_default());
			},
		}
	}

	/// A non-empty collection after a key (on the lines below, `indent`
	/// deeper) or an item's `-` (compact, on its line).
	fn nested(&self, x: &Json, col: usize, item: bool, indent: usize, out: &mut String) {
		if item {
			let c = col + 1 + self.gap;
			let mut sub = String::new();
			self.block(x, c, &mut sub);
			push_spaces(out, self.gap);
			out.push_str(&sub[self.nl.len() + c..]);
		} else {
			self.block(x, col + indent, out);
		}
	}

	fn after_val(&self, val: &Val, col: usize, item: bool, hint: Style, out: &mut String) {
		match val {
			Val::Text(t) => {
				push_spaces(out, if item { self.gap } else { 1 });
				out.push_str(t);
			},
			Val::Json(x) => self.after(x, col, item, hint, out),
		}
	}

	/// The style of the nearest string among `parent`'s children around
	/// `index`, and of the nearest key.
	fn hints(&self, parent: NodeId, index: usize) -> (Style, Style) {
		let ch = &self.t.node(parent).children;
		let near = ch[..index].iter().rev().chain(&ch[index..]);
		let value = near
			.clone()
			.find(|&&c| matches!(self.t.node(c).value, Value::Str(_)))
			.map_or(Style::Plain, |&c| self.meta(c).style);
		let key = near
			.clone()
			.next()
			.map_or(Style::Plain, |&c| self.meta(c).key_style);
		(value, key)
	}

	fn set(&self, id: NodeId, new: New<'_>) -> Result<Vec<Splice>, EditError> {
		let node = self.node(id)?;
		if self.t.stream && id == NodeId::ROOT {
			return Err(EditError::Unsupported("a stream's documents are set one by one"));
		}
		if self.same(id, new) {
			return Ok(Vec::new());
		}
		let m = self.meta(id);
		let kind = self.kind(id);
		let val = Self::val(new, kind == Kind::Flow)?;
		let span = node.span.clone();
		if kind == Kind::Flow {
			return Ok(vec![splice(span, self.val_flow(&val, m.style))]);
		}
		let text = match &val {
			Val::Text(t) => Some(t.clone()),
			Val::Json(Json::String(s))
				if s.contains('\n') || matches!(m.style, Style::Literal | Style::Folded) =>
			{
				let indent = " ".repeat(self.content_indent(id));
				let folded = m.style == Style::Folded;
				Some(scalar::block(s, &indent, self.nl, folded).unwrap_or_else(|| {
					self.str_inline(
						s,
						false,
						if m.style == Style::Double {
							m.style
						} else {
							Style::Plain
						},
					)
				}))
			},
			Val::Json(v) if m.style == Style::Flow && !v.is_string() => Some(self.flow_text(v)),
			Val::Json(v) => self.inline(v, false, m.style),
		};
		let top = kind == Kind::Top && !m.marker;
		if top && m.style == Style::Empty {
			let body = text.unwrap_or_else(|| {
				let mut out = String::new();
				if let Val::Json(v) = &val {
					self.block(v, 0, &mut out);
				}
				out.split_off(self.nl.len())
			});
			return Ok(vec![self.append(&body)]);
		}
		if let Some(t) = text {
			if top || !matches!(m.style, Style::Block | Style::Empty) {
				let anchor = m
					.anchor
					.as_ref()
					.filter(|a| a.start >= span.start && a.end <= span.end)
					.map_or(String::new(), |a| format!("{} ", &self.s[a.clone()]));
				let tail = node
					.comments
					.after
					.as_ref()
					.filter(|c| t.contains('\n') && c.span.start >= span.end);
				let comment =
					tail.map_or_else(String::new, |c| format!(" {}", &self.s[c.span.clone()]));
				let range = span.start..tail.map_or(span.end, |c| c.span.end);
				return Ok(vec![splice(range, format!("{anchor}{}", header_comment(&t, &comment)))]);
			}
			let (range, anchor, comment) = self.head_region(id);
			return Ok(vec![splice(range, format!("{anchor} {}", header_comment(&t, &comment)))]);
		}
		let Val::Json(v) = &val else {
			unreachable!("text values are written inline")
		};
		let fits = m.style == Style::Block
			&& (top || kind == Kind::Item || v.is_array() || self.col(span.start) > m.col);
		if fits {
			let col = self.col(span.start);
			let mut out = String::new();
			self.block(v, col, &mut out);
			return Ok(vec![splice(span, out[self.nl.len() + col..].to_owned())]);
		}
		if top {
			let mut out = String::new();
			self.block(v, 0, &mut out);
			return Ok(vec![splice(span, out[self.nl.len()..].to_owned())]);
		}
		let (range, anchor, comment) = self.head_region(id);
		let mut out = format!("{anchor}{comment}");
		if kind == Kind::Item && anchor.is_empty() && comment.is_empty() {
			out.clear();
			self.nested(v, m.col, true, 0, &mut out);
		} else {
			let col = match kind {
				Kind::Top => 0,
				Kind::Item => m.col + self.unit,
				_ if v.is_array() => m.col + self.seq_indent,
				_ => m.col + self.unit,
			};
			self.block(v, col, &mut out);
		}
		Ok(vec![splice(range, out)])
	}

	/// The column a block scalar's lines start at for `id`: the old block
	/// scalar's, else one unit in.
	fn content_indent(&self, id: NodeId) -> usize {
		let node = self.t.node(id);
		let m = self.meta(id);
		if matches!(m.style, Style::Literal | Style::Folded) {
			let body = &self.s
				[self.past_break(self.line_end(node.span.start))..node.span.end.max(node.span.start)];
			if let Some(line) = body.lines().find(|l| !l.trim().is_empty()) {
				return line.len() - line.trim_start_matches(' ').len();
			}
		}
		match self.kind(id) {
			Kind::Top => self.unit,
			_ => m.col + self.unit,
		}
	}

	fn rename(&self, id: NodeId, k: &str) -> Result<Vec<Splice>, EditError> {
		let node = self.node(id)?;
		let key = node.key.as_ref().ok_or(EditError::Missing)?;
		if key.name == k {
			return Ok(Vec::new());
		}
		let parent = node.parent.ok_or(EditError::Missing)?;
		if self.t.child(parent, k).is_some() {
			return Err(EditError::Invalid(format!("the map already has `{k}`")));
		}
		let m = self.meta(id);
		Ok(vec![splice(key.span.clone(), self.key_text(k, m.flow, m.key_style))])
	}

	fn insert(
		&self,
		parent: NodeId,
		index: usize,
		key: Option<&str>,
		new: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let p = self.node(parent)?;
		let map = match p.value {
			Value::Map => true,
			Value::List => false,
			Value::Null => key.is_some(),
			_ => return Err(EditError::Missing),
		};
		if index > p.children.len() {
			return Err(EditError::Missing);
		}
		let key = if map {
			let k = key.ok_or_else(|| EditError::Invalid("a map member needs a key".into()))?;
			if self.t.child(parent, k).is_some() {
				return Err(EditError::Invalid(format!("the map already has `{k}`")));
			}
			Some(k)
		} else {
			None
		};
		if self.t.stream && parent == NodeId::ROOT {
			return self.insert_doc(index, new);
		}
		let pm = self.meta(parent);
		let flow = pm.style == Style::Flow || pm.flow;
		let val = Self::val(new, flow)?;
		let (vhint, khint) = self.hints(parent, index);
		if pm.style == Style::Flow && !matches!(self.b[p.span.start], b'[' | b'{') {
			return Err(EditError::Unsupported(
				"a single-pair mapping in a flow sequence holds one entry",
			));
		}
		if flow {
			let entry = match key {
				Some(k) => format!("{}: {}", self.key_text(k, true, khint), self.val_flow(&val, vhint)),
				None => self.val_flow(&val, vhint),
			};
			return Ok(vec![self.insert_flow(parent, index, entry)]);
		}
		if p.value == Value::Null {
			return Ok(vec![self.fill_null(parent, key, &val)]);
		}
		let ch = &p.children;
		let col = self.meta(ch[0]).col;
		let mut e = String::new();
		if let Some(k) = key {
			e.push_str(&self.key_text(k, false, khint));
			e.push(':');
			let mut v = String::new();
			self.after_val(&val, col, false, vhint, &mut v);
			if let Some(vc) = self.align(parent)
				&& !v.contains(['\n', '\r'])
			{
				let pad = vc.saturating_sub(col + e.len() + 1);
				push_spaces(&mut e, pad);
			}
			e.push_str(&v);
		} else {
			e.push('-');
			self.after_val(&val, col, true, vhint, &mut e);
		}
		Ok(vec![if index < ch.len() {
			let cs = self.chunk_start(ch[index]);
			if self.only_ws_before(cs) {
				splice(
					self.line_start(cs)..self.line_start(cs),
					format!("{}{e}{}", " ".repeat(col), self.nl),
				)
			} else {
				splice(cs..cs, format!("{e}{}{}", self.nl, " ".repeat(col)))
			}
		} else {
			let at = self.t.node(ch[ch.len() - 1]).entry.end;
			splice(at..at, format!("{}{}{e}", self.nl, " ".repeat(col)))
		}])
	}

	/// The column members' one-line values of block map `parent` line up
	/// at, when they do (with more than one space before some).
	fn align(&self, parent: NodeId) -> Option<usize> {
		let mut cols = self.t.node(parent).children.iter().filter_map(|&c| {
			let node = self.t.node(c);
			let m = self.meta(c);
			let one_line = !matches!(m.style, Style::Block | Style::Empty)
				&& !self.b[m.head..node.span.start].contains(&b'\n');
			one_line.then(|| (self.col(node.span.start), node.span.start - m.head > 1))
		});
		let (first, mut wide) = cols.next()?;
		let mut count = 1;
		for (c, w) in cols {
			if c != first {
				return None;
			}
			wide |= w;
			count += 1;
		}
		(count > 1 && wide).then_some(first)
	}

	/// Inserts `entry` into flow collection `parent` at `index`.
	fn insert_flow(&self, parent: NodeId, index: usize, entry: String) -> Splice {
		let p = self.t.node(parent);
		let ch = &p.children;
		if ch.is_empty() {
			let (open, close) = (p.span.start + 1, p.span.end - 1);
			let inner = &self.s[open..close];
			let text = if !inner.is_empty() && inner.bytes().all(|c| c == b' ') {
				format!(" {entry} ")
			} else {
				entry
			};
			return splice(open..close, text);
		}
		let sep = match ch.get(1) {
			Some(&second) => {
				let gap = &self.s[self.t.node(ch[0]).entry.end..self.t.node(second).entry.start];
				if gap.starts_with(',') && gap[1..].trim().is_empty() {
					gap
				} else {
					", "
				}
			},
			None => ", ",
		};
		if index < ch.len() {
			let at = self.t.node(ch[index]).entry.start;
			splice(at..at, format!("{entry}{sep}"))
		} else {
			let at = self.t.node(ch[ch.len() - 1]).entry.end;
			splice(at..at, format!("{sep}{entry}"))
		}
	}

	/// Makes null `id` a collection holding one entry.
	fn fill_null(&self, id: NodeId, key: Option<&str>, val: &Val) -> Splice {
		let node = self.t.node(id);
		let m = self.meta(id);
		let kind = self.kind(id);
		let entry = |col: usize| {
			let mut e = String::new();
			if let Some(k) = key {
				e.push_str(&self.key_text(k, false, Style::Plain));
				e.push(':');
				self.after_val(val, col, false, Style::Plain, &mut e);
			} else {
				e.push('-');
				self.after_val(val, col, true, Style::Plain, &mut e);
			}
			e
		};
		if kind == Kind::Top && !m.marker {
			let e = entry(0);
			if node.span.is_empty() {
				return self.append(&e);
			}
			return splice(node.span.clone(), e);
		}
		let (range, anchor, comment) = self.head_region(id);
		if kind == Kind::Item && anchor.is_empty() && comment.is_empty() {
			let col = m.col + 1 + self.gap;
			return splice(range, format!("{}{}", " ".repeat(self.gap), entry(col)));
		}
		let col = match kind {
			Kind::Top => 0,
			Kind::Member if key.is_none() => m.col + self.seq_indent,
			_ => m.col + self.unit,
		};
		splice(range, format!("{anchor}{comment}{}{}{}", self.nl, " ".repeat(col), entry(col)))
	}

	/// `body` as the value of a document that has none: after what the text
	/// holds (comments), on lines of its own.
	fn append(&self, body: &str) -> Splice {
		let end = self.b.len();
		let lead = if end == 0 || matches!(self.b[end - 1], b'\n' | b'\r') {
			""
		} else {
			self.nl
		};
		splice(end..end, format!("{lead}{body}{}", self.nl))
	}

	/// Inserts a document into a stream.
	fn insert_doc(&self, index: usize, new: New<'_>) -> Result<Vec<Splice>, EditError> {
		let val = Self::val(new, false)?;
		let body = match &val {
			Val::Text(t) => format!("--- {t}"),
			Val::Json(Json::String(s)) if s.contains('\n') => {
				let block = scalar::block(s, &" ".repeat(self.unit), self.nl, false);
				format!("--- {}", block.unwrap_or_else(|| scalar::double(s)))
			},
			Val::Json(v) => self.inline(v, false, Style::Plain).map_or_else(
				|| {
					let mut out = String::from("---");
					self.block(v, 0, &mut out);
					out
				},
				|t| format!("--- {t}"),
			),
		};
		let docs = &self.t.root().children;
		Ok(vec![if index < docs.len() {
			let d = docs[index];
			let at = self.line_start(self.chunk_start(d));
			let marker = if self.meta(d).marker {
				String::new()
			} else {
				format!("---{}", self.nl)
			};
			splice(at..at, format!("{body}{}{marker}", self.nl))
		} else {
			let at = self.t.node(docs[docs.len() - 1]).entry.end;
			splice(at..at, format!("{}{body}", self.nl))
		}])
	}

	/// The whole lines from `start`'s line through the line `end` is on,
	/// line break included (the one before when the last line has none).
	fn lines(&self, start: usize, end: usize) -> std::ops::Range<usize> {
		let start = self.line_start(start);
		let le = self.line_end(end);
		if le < self.b.len() {
			start..self.past_break(le)
		} else if start > 0 {
			let before = if start >= 2 && &self.b[start - 2..start] == b"\r\n" {
				2
			} else {
				1
			};
			start - before..le
		} else {
			start..le
		}
	}

	fn remove(&self, id: NodeId) -> Result<Vec<Splice>, EditError> {
		let node = self.node(id)?;
		let parent = node
			.parent
			.ok_or(EditError::Unsupported("the document itself cannot be removed"))?;
		let p = self.t.node(parent);
		let ch = &p.children;
		let i = ch.iter().position(|&c| c == id).ok_or(EditError::Missing)?;
		if self.t.stream && parent == NodeId::ROOT {
			let start = self.line_start(self.chunk_start(id));
			let end = ch
				.get(i + 1)
				.map_or(self.b.len(), |&next| self.line_start(self.chunk_start(next)));
			return Ok(vec![splice(start..end, String::new())]);
		}
		if self.meta(parent).style == Style::Flow {
			if ch.len() == 1 && !matches!(self.b[p.span.start], b'[' | b'{') {
				return self.remove(parent);
			}
			let entry = |k: usize| self.t.node(ch[k]).entry.clone();
			let range = if ch.len() == 1 {
				p.span.start + 1..p.span.end - 1
			} else if i + 1 < ch.len() {
				entry(i).start..entry(i + 1).start
			} else {
				entry(i - 1).end..entry(i).end
			};
			return Ok(vec![splice(range, String::new())]);
		}
		if ch.len() == 1 {
			let empty = if p.value == Value::Map { "{}" } else { "[]" };
			let pm = self.meta(parent);
			if self.kind(parent) == Kind::Top && !pm.marker {
				return Ok(vec![splice(self.chunk_start(id)..p.span.end, empty.into())]);
			}
			let (range, anchor, comment) = self.head_region(parent);
			return Ok(vec![splice(range, format!("{anchor} {empty}{comment}"))]);
		}
		let cs = self.chunk_start(id);
		if !self.only_ws_before(cs) {
			return Ok(vec![splice(cs..self.chunk_start(ch[i + 1]), String::new())]);
		}
		Ok(vec![splice(self.lines(cs, node.entry.end), String::new())])
	}

	fn move_to(&self, id: NodeId, index: usize) -> Result<Vec<Splice>, EditError> {
		let node = self.node(id)?;
		let parent = node.parent.ok_or(EditError::Missing)?;
		let ch = &self.t.node(parent).children;
		let i = ch.iter().position(|&c| c == id).ok_or(EditError::Missing)?;
		if index > ch.len() {
			return Err(EditError::Missing);
		}
		if index == i || index == i + 1 {
			return Ok(Vec::new());
		}
		if self.t.stream && parent == NodeId::ROOT {
			return Err(EditError::Unsupported("documents cannot be reordered"));
		}
		let starts: Vec<usize> = ch.iter().map(|&c| self.chunk_start(c)).collect();
		let ends: Vec<usize> = ch.iter().map(|&c| self.t.node(c).entry.end).collect();
		let mut order: Vec<usize> = (0..ch.len()).filter(|&k| k != i).collect();
		order.insert(if index > i { index - 1 } else { index }, i);
		let mut out = String::new();
		for (slot, &k) in order.iter().enumerate() {
			out.push_str(&self.s[starts[k]..ends[k]]);
			if slot + 1 < ch.len() {
				out.push_str(&self.s[ends[slot]..starts[slot + 1]]);
			}
		}
		let region = starts[0]..ends[ch.len() - 1];
		Ok(vec![minimal(region.start, &self.s[region], &out)])
	}

	fn comment(&self, id: NodeId, text: Option<&str>) -> Result<Vec<Splice>, EditError> {
		let node = self.node(id)?;
		if id == NodeId::ROOT {
			return Err(EditError::Unsupported("the document has no entry to comment"));
		}
		let before = &node.comments.before;
		let Some(text) = text else {
			return Ok(match (before.first(), before.last()) {
				(Some(first), Some(last)) => {
					let range =
						self.line_start(first.span.start)..self.past_break(self.line_end(last.span.end));
					vec![splice(range, String::new())]
				},
				_ => Vec::new(),
			});
		};
		let lines: Vec<String> = text
			.split('\n')
			.map(|l| l.strip_suffix('\r').unwrap_or(l))
			.map(|l| {
				if l.is_empty() {
					"#".to_owned()
				} else {
					format!("# {l}")
				}
			})
			.collect();
		if let (Some(first), Some(last)) = (before.first(), before.last()) {
			let joint = format!("{}{}", self.nl, " ".repeat(self.col(first.span.start)));
			return Ok(vec![splice(first.span.start..last.span.end, lines.join(&joint))]);
		}
		let m = self.meta(id);
		let lead = if m.flow { node.entry.start } else { m.lead };
		let col = self.col(lead);
		let indent = " ".repeat(col);
		if self.only_ws_before(lead) {
			let at = self.line_start(lead);
			let mut text = String::new();
			for l in &lines {
				text.push_str(&indent);
				text.push_str(l);
				text.push_str(self.nl);
			}
			return Ok(vec![splice(at..at, text)]);
		}
		if m.flow {
			return Err(EditError::Unsupported(
				"a comment cannot go inside a one-line flow collection",
			));
		}
		let mut from = lead;
		while from > 0 && scalar::ws(self.b[from - 1]) {
			from -= 1;
		}
		let joint = format!("{}{indent}", self.nl);
		Ok(vec![splice(from..lead, format!("{joint}{}{joint}", lines.join(&joint)))])
	}
}

/// `t` with `comment` at the end of its first line (a block scalar's
/// header keeps a comment there).
fn header_comment(t: &str, comment: &str) -> String {
	match t.find(['\r', '\n']) {
		Some(i) => format!("{}{comment}{}", &t[..i], &t[i..]),
		None => format!("{t}{comment}"),
	}
}

const fn splice(range: std::ops::Range<usize>, text: String) -> Splice {
	Splice { range, text }
}

fn push_spaces(out: &mut String, n: usize) {
	out.extend(std::iter::repeat_n(' ', n));
}

/// The one splice turning `old` (at `start`) into `new`: their common
/// prefix and suffix left alone.
fn minimal(start: usize, old: &str, new: &str) -> Splice {
	let mut p = old
		.bytes()
		.zip(new.bytes())
		.take_while(|(a, b)| a == b)
		.count();
	while !old.is_char_boundary(p) || !new.is_char_boundary(p) {
		p -= 1;
	}
	let (o, n) = (&old[p..], &new[p..]);
	let mut q = o
		.bytes()
		.rev()
		.zip(n.bytes().rev())
		.take_while(|(a, b)| a == b)
		.count();
	while !o.is_char_boundary(o.len() - q) || !n.is_char_boundary(n.len() - q) {
		q -= 1;
	}
	splice(start + p..start + old.len() - q, n[..n.len() - q].to_owned())
}
