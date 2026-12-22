//! TOML edits: [`Op`]s answered with splices computed from the re-read
//! document ([`Doc`]).

use std::{fmt::Write as _, ops::Range};

use serde_json::{Map, Value as Json};

use super::parse::{Doc, Kind, bare, control, is_datetime, line_start};
use crate::{EditError, New, Node, NodeId, Op, Seg, Splice, Value, apply};

pub(super) fn edit(tree: &crate::Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
	if !tree.errors.is_empty() {
		return Err(EditError::Broken);
	}
	let doc = Doc::parse(text);
	if !doc.tree.errors.is_empty() || doc.tree.len() != tree.len() {
		return Err(EditError::Broken);
	}
	let mut splices = Ed::new(text, &doc).op(op)?;
	splices.sort_by_key(|s| s.range.start);
	if !splices.is_empty() {
		let out = apply(text, &splices);
		if let Some(e) = Doc::parse(&out).tree.errors.first() {
			return Err(EditError::Invalid(format!("the edit would break the file: {}", e.message)));
		}
	}
	Ok(splices)
}

const fn null() -> EditError {
	EditError::Unsupported("TOML has no null")
}

fn tables_only() -> EditError {
	EditError::Invalid("an array of tables holds only tables".into())
}

const fn ins(at: usize, text: String) -> Splice {
	Splice { range: at..at, text }
}

/// The end of the line holding `pos`, line break excluded.
fn eol(s: &str, pos: usize) -> usize {
	let e = s[pos..].find('\n').map_or(s.len(), |k| pos + k);
	if e > pos && s.as_bytes()[e - 1] == b'\r' {
		e - 1
	} else {
		e
	}
}

/// The start of the line after the one holding `pos` (or the end).
fn next_line(s: &str, pos: usize) -> usize {
	s[pos..].find('\n').map_or(s.len(), |k| pos + k + 1)
}

/// The line before line start `start` is blank.
fn blank_before(s: &str, start: usize) -> bool {
	start > 0 && s[line_start(s, start - 1)..start].trim().is_empty()
}

/// The line starting at `pos` is blank.
fn blank_at(s: &str, pos: usize) -> bool {
	pos < s.len() && s[pos..eol(s, pos)].trim().is_empty()
}

/// The spaces and tabs `text` starts with.
fn leading(text: &str) -> &str {
	&text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
}

/// Sorted, overlapping or touching ranges joined.
fn merge(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
	ranges.sort_by_key(|r| r.start);
	let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
	for r in ranges {
		match out.last_mut() {
			Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
			_ => out.push(r),
		}
	}
	out
}

/// One splice turning `a` into `b`.
fn diff(a: &str, b: &str) -> Vec<Splice> {
	if a == b {
		return Vec::new();
	}
	let mut p = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
	while !a.is_char_boundary(p) || !b.is_char_boundary(p) {
		p -= 1;
	}
	let mut q = a[p..]
		.bytes()
		.rev()
		.zip(b[p..].bytes().rev())
		.take_while(|(x, y)| x == y)
		.count();
	while !a.is_char_boundary(a.len() - q) || !b.is_char_boundary(b.len() - q) {
		q -= 1;
	}
	vec![Splice { range: p..a.len() - q, text: b[p..b.len() - q].to_owned() }]
}

fn json_null(j: &Json) -> bool {
	match j {
		Json::Null => true,
		Json::Array(a) => a.iter().any(json_null),
		Json::Object(m) => m.values().any(json_null),
		_ => false,
	}
}

/// A non-empty array of tables only.
fn tables(j: &Json) -> bool {
	matches!(j, Json::Array(a) if !a.is_empty() && a.iter().all(Json::is_object))
}

/// How a string is quoted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
	Basic,
	Literal,
	/// `"""`, a line break after the opening quotes or not.
	MlBasic(bool),
	/// `'''`, a line break after the opening quotes or not.
	MlLiteral(bool),
}

impl Quote {
	fn of(src: &str) -> Self {
		let nl = |r: &str| r.starts_with('\n') || r.starts_with("\r\n");
		if let Some(r) = src.strip_prefix("\"\"\"") {
			Self::MlBasic(nl(r))
		} else if let Some(r) = src.strip_prefix("'''") {
			Self::MlLiteral(nl(r))
		} else if src.starts_with('\'') {
			Self::Literal
		} else {
			Self::Basic
		}
	}

	/// The one-line quote this one falls back to.
	const fn single(self) -> Self {
		match self {
			Self::Literal => Self::Literal,
			_ => Self::Basic,
		}
	}
}

fn escape(s: &str) -> String {
	let mut out = String::with_capacity(s.len());
	for c in s.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\u{8}' => out.push_str("\\b"),
			'\t' => out.push_str("\\t"),
			'\n' => out.push_str("\\n"),
			'\u{c}' => out.push_str("\\f"),
			'\r' => out.push_str("\\r"),
			c if control(c) => {
				let _ = write!(out, "\\u{:04X}", c as u32);
			},
			c => out.push(c),
		}
	}
	out
}

fn escape_ml(s: &str, nl: &str) -> String {
	let mut out = String::with_capacity(s.len());
	let mut quotes = 0;
	for c in s.chars() {
		match c {
			'"' if quotes == 2 => {
				out.push_str("\\\"");
				quotes = 0;
				continue;
			},
			'"' => {
				out.push('"');
				quotes += 1;
				continue;
			},
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str(nl),
			'\t' => out.push('\t'),
			c if control(c) => out.push_str(&escape(&c.to_string())),
			c => out.push(c),
		}
		quotes = 0;
	}
	out
}

fn literal_ok(s: &str) -> bool {
	!s.contains('\'') && s.chars().all(|c| c == '\t' || !control(c))
}

/// `s` as a TOML string quoted `q`'s way when it can be.
fn string(s: &str, q: Quote, nl: &str) -> String {
	match q {
		Quote::Literal if literal_ok(s) => format!("'{s}'"),
		Quote::MlLiteral(lead)
			if !s.contains("'''") && s.chars().all(|c| c == '\t' || c == '\n' || !control(c)) =>
		{
			let lead = if lead || s.starts_with('\n') { nl } else { "" };
			format!("'''{lead}{}'''", s.replace('\n', nl))
		},
		Quote::MlLiteral(lead) | Quote::MlBasic(lead) => {
			let lead = if lead || s.starts_with('\n') { nl } else { "" };
			format!("\"\"\"{lead}{}\"\"\"", escape_ml(s, nl))
		},
		_ => format!("\"{}\"", escape(s)),
	}
}

/// A key as written: bare when it can be, quoted otherwise.
fn key_text(k: &str) -> String {
	if !k.is_empty() && k.bytes().all(bare) {
		k.to_owned()
	} else {
		format!("\"{}\"", escape(k))
	}
}

/// Key `k` quoted the way `old` (a key part's source) is.
fn key_like(k: &str, old: &str) -> String {
	if old.starts_with('\'') && literal_ok(k) {
		format!("'{k}'")
	} else if old.starts_with('"') {
		format!("\"{}\"", escape(k))
	} else {
		key_text(k)
	}
}

fn float(f: f64) -> String {
	if f.is_nan() {
		"nan".into()
	} else if f.is_infinite() {
		if f > 0.0 { "inf" } else { "-inf" }.into()
	} else {
		format!("{f:?}")
	}
}

/// Literal `l` trimmed, if it is one TOML value.
fn literal(l: &str) -> Result<&str, EditError> {
	let t = l.trim();
	let doc = Doc::parse(&format!("x = {t}\n"));
	if t.is_empty() || !doc.tree.errors.is_empty() || doc.tree.root().children.len() != 1 {
		return Err(EditError::Invalid(format!("`{t}` is not a TOML value")));
	}
	Ok(t)
}

/// `v` as JSON.
fn new_json(v: New<'_>) -> Result<Json, EditError> {
	Ok(match v {
		New::Null => return Err(null()),
		New::Bool(b) => Json::Bool(b),
		New::Int(i) => Json::from(i),
		New::Float(f) => serde_json::Number::from_f64(f)
			.map(Json::Number)
			.ok_or(EditError::Unsupported("this float cannot be written here"))?,
		New::Str(s) => Json::String(s.to_owned()),
		New::Literal(l) => {
			let doc = Doc::parse(&format!("x = {}\n", literal(l)?));
			doc.tree.to_json(doc.tree.root().children[0])
		},
		New::Map => Json::Object(Map::new()),
		New::List => Json::Array(Vec::new()),
		New::Json(j) => j.clone(),
	})
}

/// A step of an edit made of several.
enum Step<'v> {
	/// Remove every member of the table at the path.
	Clear(Vec<Seg>),
	/// Remove the node at the path.
	Remove(Vec<Seg>),
	/// Insert under the node at the path.
	Insert(Vec<Seg>, usize, Option<&'v str>, New<'v>),
}

/// Carries out `steps` one after another, re-reading the text between
/// them; answers one splice from `s` to the result.
fn compose(s: &str, steps: Vec<Step<'_>>) -> Result<Vec<Splice>, EditError> {
	let mut cur = s.to_owned();
	for step in steps {
		let splices = {
			let doc = Doc::parse(&cur);
			let ed = Ed::new(&cur, &doc);
			let find = |p: &[Seg]| doc.tree.find(p).ok_or(EditError::Missing);
			match step {
				Step::Clear(p) => {
					let id = find(&p)?;
					let units = ed.units_under_any(&doc.tree.node(id).children);
					ed.remove_units(units)
				},
				Step::Remove(p) => ed.remove(find(&p)?)?,
				Step::Insert(p, index, key, value) => {
					if let Some(parent) = doc.tree.find(&p) {
						ed.insert(parent, index, key, value)?
					} else {
						// Removing the node removed its parent too (an implicit
						// table it alone was in): recreate the missing tables.
						let have = (0..p.len())
							.rev()
							.find(|&k| doc.tree.find(&p[..k]).is_some());
						let (Some(have), Some(name)) = (have, key) else {
							return Err(EditError::Missing);
						};
						let mut j = Json::Object(Map::from_iter([(name.to_owned(), new_json(value)?)]));
						for seg in p[have..].iter().rev() {
							let Seg::Key(k) = seg else {
								return Err(EditError::Missing);
							};
							j = Json::Object(Map::from_iter([(k.clone(), j)]));
						}
						let Json::Object(top) = j else {
							return Err(EditError::Missing);
						};
						let (first, inner) = top.into_iter().next().ok_or(EditError::Missing)?;
						let base = doc.tree.find(&p[..have]).ok_or(EditError::Missing)?;
						ed.insert(base, usize::MAX, Some(&first), New::Json(&inner))?
					}
				},
			}
		};
		let mut splices = splices;
		splices.sort_by_key(|s| s.range.start);
		cur = apply(&cur, &splices);
	}
	Ok(diff(s, &cur))
}

/// An edit's view of the text and its document.
struct Ed<'a> {
	s:   &'a str,
	doc: &'a Doc,
	nl:  &'static str,
}

impl<'a> Ed<'a> {
	fn new(s: &'a str, doc: &'a Doc) -> Self {
		Self { s, doc, nl: if s.contains("\r\n") { "\r\n" } else { "\n" } }
	}

	fn node(&self, id: NodeId) -> &'a Node {
		self.doc.tree.node(id)
	}

	fn kind(&self, id: NodeId) -> Kind {
		self.doc.kind(id)
	}

	fn check(&self, id: NodeId) -> Result<&'a Node, EditError> {
		self.doc.tree.get(id).ok_or(EditError::Missing)
	}

	fn op(&self, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
		match *op {
			Op::Set { node, value } => {
				self.check(node)?;
				self.set(node, value)
			},
			Op::Rename { node, key } => self.rename(node, key),
			Op::Insert { parent, index, key, value } => self.insert(parent, index, key, value),
			Op::Remove { node } => self.remove(node),
			Op::Move { node, index } => self.move_to(node, index),
			Op::Comment { node, text } => self.comment(node, text),
		}
	}

	// ── Structure ───────────────────────────────────────────────────────

	/// `n` is `anc` or inside it.
	fn is_under(&self, mut n: NodeId, anc: NodeId) -> bool {
		loop {
			if n == anc {
				return true;
			}
			match self.node(n).parent {
				Some(p) => n = p,
				None => return false,
			}
		}
	}

	/// Some container holding `id` is an inline table or an array.
	fn inside_inline(&self, id: NodeId) -> bool {
		std::iter::successors(self.node(id).parent, |&p| self.node(p).parent)
			.any(|p| self.kind(p) == Kind::Value)
	}

	/// The units (headers, statements) writing `id` or anything in it.
	fn units_under(&self, id: NodeId) -> Vec<usize> {
		self.units_under_any(&[id])
	}

	fn units_under_any(&self, ids: &[NodeId]) -> Vec<usize> {
		(0..self.doc.units.len())
			.filter(|&u| {
				ids.iter()
					.any(|&id| self.is_under(self.doc.units[u].node, id))
			})
			.collect()
	}

	/// The statements of table `p`'s own body (a dotted table: its lines).
	fn statements(&self, p: NodeId) -> Vec<usize> {
		let units = &self.doc.units;
		match self.kind(p) {
			Kind::Dotted => self
				.units_under(p)
				.into_iter()
				.filter(|&u| !units[u].header)
				.collect(),
			Kind::Root | Kind::Table | Kind::Item => {
				let body = self.doc.info(p).unit;
				(0..units.len())
					.filter(|&u| !units[u].header && units[u].body == body)
					.collect()
			},
			_ => Vec::new(),
		}
	}

	/// The `key = value` members of inline table `table`, dotted ones
	/// included, in source order.
	fn entries(&self, table: NodeId) -> Vec<NodeId> {
		let mut out = Vec::new();
		let mut stack: Vec<NodeId> = self.node(table).children.iter().rev().copied().collect();
		while let Some(c) = stack.pop() {
			if self.kind(c) == Kind::Dotted {
				stack.extend(self.node(c).children.iter().rev());
			} else {
				out.push(c);
			}
		}
		out.sort_by_key(|&c| self.node(c).entry.start);
		out
	}

	/// The inline table holding (or being) `id`.
	fn inline_table(&self, id: NodeId) -> NodeId {
		std::iter::successors(Some(id), |&p| self.node(p).parent)
			.find(|&p| self.kind(p) == Kind::Value)
			.unwrap_or(id)
	}

	/// The dotted key prefix naming dotted table `d` in member `leaf`'s
	/// key, dot included (`a.` of `a.b = 1`).
	fn prefix(&self, d: NodeId, leaf: NodeId) -> String {
		let key = &self.doc.info(leaf).key;
		let part = self
			.doc
			.info(d)
			.mentions
			.iter()
			.find(|m| key.start <= m.start && m.end <= key.end);
		part.map_or_else(String::new, |m| format!("{}.", &self.s[key.start..m.end]))
	}

	/// The header path naming table `id` (`target.'cfg(unix)'.dependencies`),
	/// key parts as written.
	fn path_text(&self, id: NodeId) -> String {
		let mut parts = Vec::new();
		let mut at = id;
		while let Some(parent) = self.node(at).parent {
			if self.node(at).key.is_some()
				&& let Some(m) = self.doc.info(at).mentions.first()
			{
				parts.push(&self.s[m.clone()]);
			}
			at = parent;
		}
		parts.reverse();
		parts.join(".")
	}

	/// Where an array item's leading comments start.
	fn lead(&self, c: NodeId) -> usize {
		let n = self.node(c);
		n.comments
			.before
			.first()
			.map_or(n.span.start, |c| c.span.start)
	}

	/// The end of an array item with its comma and trailing comment.
	fn tail(&self, c: NodeId) -> usize {
		let n = self.node(c);
		let rest = &self.s[n.span.end..];
		let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
		let p = if rest[ws..].starts_with(',') {
			n.span.end + ws + 1
		} else {
			n.span.end
		};
		p.max(n.entry.end)
	}

	fn has_comma(&self, c: NodeId) -> bool {
		self.s[self.node(c).span.end..]
			.trim_start()
			.starts_with(',')
	}

	/// A multi-line array with every item on lines of its own.
	fn one_per_line(&self, list: NodeId) -> bool {
		let l = self.node(list);
		!l.inline
			&& l.children.iter().all(|&c| {
				let lead = self.lead(c);
				let tail = self.tail(c);
				self.s[line_start(self.s, lead)..lead].trim().is_empty()
					&& self.s[tail..eol(self.s, tail)].trim().is_empty()
			})
	}

	/// The indentation of the line holding `pos`.
	fn indent(&self, pos: usize) -> &'a str {
		leading(&self.s[line_start(self.s, pos)..])
	}

	/// One level of indentation as the file writes it.
	fn indent_unit(&self) -> &'a str {
		self
			.s
			.lines()
			.filter(|l| !l.trim().is_empty())
			.map(leading)
			.find(|w| !w.is_empty())
			.unwrap_or("    ")
	}

	/// Tables are separated by blank lines.
	fn blank_tables(&self) -> bool {
		let (mut yes, mut no) = (0, 0);
		for u in self.doc.units.iter().filter(|u| u.header && u.lead > 0) {
			if blank_before(self.s, u.lead) {
				yes += 1;
			} else {
				no += 1;
			}
		}
		yes >= no
	}

	/// What goes between two tables.
	fn gap(&self) -> String {
		if self.blank_tables() {
			format!("{0}{0}", self.nl)
		} else {
			self.nl.to_owned()
		}
	}

	// ── Writing values ──────────────────────────────────────────────────

	/// The quotes of the string member nearest `index` in `parent`.
	fn quote_near(&self, parent: NodeId, index: usize) -> Quote {
		let kids = &self.node(parent).children;
		let i = index.min(kids.len());
		kids[..i]
			.iter()
			.rev()
			.chain(&kids[i..])
			.find(|&&c| matches!(self.node(c).value, Value::Str(_)))
			.map_or(Quote::Basic, |&c| Quote::of(&self.s[self.node(c).span.clone()]).single())
	}

	fn render(&self, v: &New<'_>, q: Quote) -> Result<String, EditError> {
		Ok(match *v {
			New::Null => return Err(null()),
			New::Bool(b) => b.to_string(),
			New::Int(i) => i.to_string(),
			New::Float(f) => float(f),
			New::Str(s) => string(s, q, self.nl),
			New::Literal(l) => literal(l)?.to_owned(),
			New::Map => "{}".into(),
			New::List => "[]".into(),
			New::Json(j) => self.json(j, q.single())?,
		})
	}

	fn json(&self, j: &Json, q: Quote) -> Result<String, EditError> {
		Ok(match j {
			Json::Null => return Err(null()),
			Json::Bool(b) => b.to_string(),
			Json::Number(n) => n
				.as_f64()
				.filter(|_| n.is_f64())
				.map_or_else(|| n.to_string(), float),
			Json::String(s) => string(s, q, self.nl),
			Json::Array(a) => {
				let items = a
					.iter()
					.map(|x| self.json(x, q))
					.collect::<Result<Vec<_>, _>>()?;
				format!("[{}]", items.join(", "))
			},
			Json::Object(m) if m.is_empty() => "{}".into(),
			Json::Object(m) => {
				let members = m
					.iter()
					.map(|(k, x)| Ok(format!("{} = {}", key_text(k), self.json(x, q)?)))
					.collect::<Result<Vec<_>, EditError>>()?;
				format!("{{ {} }}", members.join(", "))
			},
		})
	}

	/// A `[table]` (or `[[item]]`) block for object `m` at header path
	/// `path`: its plain members, then its tables.
	fn block(&self, header: &str, path: &str, m: &Map<String, Json>) -> Result<String, EditError> {
		let mut out = header.to_owned();
		let mut subs = Vec::new();
		for (k, x) in m {
			if x.is_object() || tables(x) {
				subs.push((k, x));
				continue;
			}
			out.push_str(self.nl);
			let _ = write!(out, "{} = {}", key_text(k), self.json(x, Quote::Basic)?);
		}
		let gap = self.gap();
		for (k, x) in subs {
			let p = format!("{path}.{}", key_text(k));
			match x {
				Json::Object(o) => {
					out.push_str(&gap);
					out.push_str(&self.block(&format!("[{p}]"), &p, o)?);
				},
				Json::Array(a) => {
					for o in a.iter().filter_map(Json::as_object) {
						out.push_str(&gap);
						out.push_str(&self.block(&format!("[[{p}]]"), &p, o)?);
					}
				},
				_ => {},
			}
		}
		Ok(out)
	}

	/// The indentation and text of a new `key = value` line written like
	/// statement `near` (its `=` aligned with its group when that group
	/// aligns).
	fn kv_line(&self, near: Option<usize>, key: &str, value: &str) -> (String, String) {
		let Some(u) = near else {
			return (String::new(), format!("{key} = {value}"));
		};
		let s = self.s;
		let leaf = self.doc.units[u].node;
		let info = self.doc.info(leaf);
		let indent = self.indent(info.key.start).to_owned();
		let pre = &s[info.key.end..info.eq];
		let post = &s[info.eq + 1..self.node(leaf).span.start];
		let col = |u: usize| {
			let i = self.doc.info(self.doc.units[u].node);
			s[line_start(s, i.key.start)..i.eq].chars().count()
		};
		let group = self.group(u);
		let c0 = col(u);
		let aligned = group.iter().all(|&g| col(g) == c0)
			&& group.iter().any(|&g| {
				let i = self.doc.info(self.doc.units[g].node);
				i.eq - i.key.end > 1
			});
		let line = if aligned {
			let width = indent.chars().count() + key.chars().count();
			format!("{key}{}={post}{value}", " ".repeat(c0.saturating_sub(width).max(1)))
		} else {
			format!("{key}{pre}={post}{value}")
		};
		(indent, line)
	}

	/// The statements around `u` in its body with no blank line between.
	fn group(&self, u: usize) -> Vec<usize> {
		let units = &self.doc.units;
		let body: Vec<usize> = (0..units.len())
			.filter(|&k| !units[k].header && units[k].body == units[u].body)
			.collect();
		let at = body.iter().position(|&k| k == u).unwrap_or_default();
		let next = |a: usize, b: usize| next_line(self.s, units[a].end) == units[b].lead;
		let mut lo = at;
		while lo > 0 && next(body[lo - 1], body[lo]) {
			lo -= 1;
		}
		let mut hi = at;
		while hi + 1 < body.len() && next(body[hi], body[hi + 1]) {
			hi += 1;
		}
		body[lo..=hi].to_vec()
	}

	// ── Set ─────────────────────────────────────────────────────────────

	/// `id` already holds `v`.
	fn same(&self, id: NodeId, v: &New<'_>) -> bool {
		let n = self.node(id);
		match (*v, &n.value) {
			(New::Bool(a), Value::Bool(b)) => a == *b,
			(New::Int(a), Value::Int(b)) => a == *b,
			(New::Float(a), Value::Float(b)) => a == *b || (a.is_nan() && b.is_nan()),
			(New::Str(a), Value::Str(b) | Value::Date(b)) => a == b,
			(New::Literal(l), _) => {
				self.kind(id) == Kind::Value && l.trim() == &self.s[n.span.clone()]
			},
			(New::Map, Value::Map) | (New::List, Value::List) => n.children.is_empty(),
			(New::Json(j), _) => self.doc.tree.to_json(id) == *j,
			_ => false,
		}
	}

	fn set(&self, id: NodeId, v: New<'_>) -> Result<Vec<Splice>, EditError> {
		if matches!(v, New::Null) || matches!(v, New::Json(j) if json_null(j)) {
			return Err(null());
		}
		if self.same(id, &v) {
			return Ok(Vec::new());
		}
		let n = self.node(id);
		let kind = self.kind(id);
		if kind == Kind::Value {
			let text = match (&n.value, v) {
				(Value::Date(_), New::Str(s)) if is_datetime(s) => s.to_owned(),
				(Value::Str(_), _) => self.render(&v, Quote::of(&self.s[n.span.clone()]))?,
				_ => {
					let parent = n.parent.unwrap_or(NodeId::ROOT);
					let index = self.node(parent).children.iter().position(|&c| c == id);
					self.render(&v, self.quote_near(parent, index.unwrap_or_default()))?
				},
			};
			return Ok(vec![Splice { range: n.span.clone(), text }]);
		}
		let path = self.doc.tree.path(id);
		let table = matches!(v, New::Map | New::Json(Json::Object(_)));
		if table && matches!(kind, Kind::Root | Kind::Table | Kind::Item) {
			let mut steps = vec![Step::Clear(path.clone())];
			if let New::Json(Json::Object(m)) = v {
				for (k, x) in m {
					steps.push(Step::Insert(path.clone(), usize::MAX, Some(k.as_str()), New::Json(x)));
				}
			}
			return compose(self.s, steps);
		}
		match kind {
			Kind::Root => Err(EditError::Invalid("a TOML document is a table".into())),
			Kind::Item => Err(tables_only()),
			_ => {
				let parent = n.parent.unwrap_or(NodeId::ROOT);
				let index = self
					.node(parent)
					.children
					.iter()
					.position(|&c| c == id)
					.unwrap_or_default();
				let steps = vec![
					Step::Remove(path),
					Step::Insert(self.doc.tree.path(parent), index, n.name(), v),
				];
				compose(self.s, steps)
			},
		}
	}

	// ── Rename ──────────────────────────────────────────────────────────

	fn rename(&self, id: NodeId, key: &str) -> Result<Vec<Splice>, EditError> {
		let n = self.check(id)?;
		let Some(old) = &n.key else {
			return Err(EditError::Invalid("only table members have keys".into()));
		};
		if old.name == key {
			return Ok(Vec::new());
		}
		let parent = n.parent.unwrap_or(NodeId::ROOT);
		if self.doc.tree.child(parent, key).is_some() {
			return Err(EditError::Invalid(format!("`{key}` is already set")));
		}
		let mentions = &self.doc.info(id).mentions;
		let Some(first) = mentions.first() else {
			return Err(EditError::Missing);
		};
		let text = key_like(key, &self.s[first.clone()]);
		Ok(mentions
			.iter()
			.map(|m| Splice { range: m.clone(), text: text.clone() })
			.collect())
	}

	// ── Insert ──────────────────────────────────────────────────────────

	fn insert(
		&self,
		parent: NodeId,
		index: usize,
		key: Option<&str>,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		if matches!(v, New::Null) || matches!(v, New::Json(j) if json_null(j)) {
			return Err(null());
		}
		let p = self.check(parent)?;
		let index = index.min(p.children.len());
		let key = match p.value {
			Value::Map => {
				let Some(key) = key else {
					return Err(EditError::Invalid("a table member needs a key".into()));
				};
				if self.doc.tree.child(parent, key).is_some() {
					return Err(EditError::Invalid(format!("`{key}` is already set")));
				}
				key
			},
			Value::List => "",
			_ => return Err(EditError::Missing),
		};
		match self.kind(parent) {
			Kind::Tables => self.tables_insert(parent, index, v),
			Kind::Value if p.value == Value::List => self.array_insert(parent, index, v),
			Kind::Value => self.inline_insert(parent, index, key, v),
			_ if self.inside_inline(parent) => self.inline_insert(parent, index, key, v),
			_ => self.body_insert(parent, index, key, v),
		}
	}

	fn array_insert(
		&self,
		list: NodeId,
		index: usize,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let (s, nl) = (self.s, self.nl);
		let l = self.node(list);
		let items = &l.children;
		let text = self.render(&v, self.quote_near(list, index))?;
		let Some(&last) = items.last() else {
			let inner = l.span.start + 1..l.span.end - 1;
			if l.inline {
				let range = if s[inner.clone()].trim().is_empty() {
					inner
				} else {
					inner.start..inner.start
				};
				return Ok(vec![Splice { range, text }]);
			}
			let indent = format!("{}{}", self.indent(l.span.start), self.indent_unit());
			return Ok(vec![ins(inner.start, format!("{nl}{indent}{text},"))]);
		};
		if self.one_per_line(list) {
			if let Some(&c) = items.get(index) {
				let indent = self.indent(self.node(c).span.start);
				return Ok(vec![ins(line_start(s, self.lead(c)), format!("{indent}{text},{nl}"))]);
			}
			let n = self.node(last);
			let indent = self.indent(n.span.start);
			let tail = self.tail(last);
			if self.has_comma(last) {
				return Ok(vec![ins(tail, format!("{nl}{indent}{text},"))]);
			}
			let line = format!("{nl}{indent}{text}");
			return Ok(if tail == n.span.end {
				vec![ins(tail, format!(",{line}"))]
			} else {
				vec![ins(n.span.end, ",".into()), ins(tail, line)]
			});
		}
		let sep = match items.get(1) {
			Some(&second) => {
				let gap = &s[self.node(items[0]).span.end..self.node(second).span.start];
				if gap.contains(',') && !gap.contains('#') {
					gap
				} else {
					", "
				}
			},
			None => ", ",
		};
		Ok(vec![match items.get(index) {
			Some(&c) => ins(self.node(c).span.start, format!("{text}{sep}")),
			None => ins(self.node(last).span.end, format!("{sep}{text}")),
		}])
	}

	fn inline_insert(
		&self,
		parent: NodeId,
		index: usize,
		key: &str,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let s = self.s;
		let table = self.inline_table(parent);
		let entries = self.entries(table);
		let value = self.render(&v, self.quote_near(parent, index))?;
		let under = |c: NodeId| {
			entries
				.iter()
				.copied()
				.filter(move |&e| self.is_under(e, c))
		};
		let prefix = match under(parent).next_back() {
			Some(leaf) if parent != table => self.prefix(parent, leaf),
			_ => String::new(),
		};
		let eq = entries.first().map_or(" = ", |&e| {
			let i = self.doc.info(e);
			&s[i.key.end..self.node(e).span.start]
		});
		let member = format!("{prefix}{}{eq}{value}", key_text(key));
		let Some(&last) = entries.last() else {
			let t = self.node(table);
			return Ok(vec![Splice {
				range: t.span.start + 1..t.span.end - 1,
				text:  format!(" {member} "),
			}]);
		};
		let sep = match entries.get(1) {
			Some(&second) => {
				let gap = &s[self.node(entries[0]).entry.end..self.node(second).entry.start];
				if gap.contains(',') { gap } else { ", " }
			},
			None => ", ",
		};
		let kids = &self.node(parent).children;
		if let Some(start) = kids
			.get(index)
			.and_then(|&c| under(c).map(|e| self.node(e).entry.start).min())
		{
			return Ok(vec![ins(start, format!("{member}{sep}"))]);
		}
		let end = under(parent)
			.map(|e| self.node(e).entry.end)
			.max()
			.unwrap_or_else(|| self.node(last).entry.end);
		Ok(vec![ins(end, format!("{sep}{member}"))])
	}

	/// The nearest table member around `index` in `p` is an inline table.
	fn inline_near(&self, p: NodeId, index: usize) -> bool {
		let kids = &self.node(p).children;
		let i = index.min(kids.len());
		kids[..i]
			.iter()
			.rev()
			.chain(&kids[i..])
			.find(|&&c| self.node(c).value == Value::Map)
			.is_some_and(|&c| self.kind(c) == Kind::Value)
	}

	fn body_insert(
		&self,
		p: NodeId,
		index: usize,
		key: &str,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let (s, nl) = (self.s, self.nl);
		let header = match v {
			New::Map | New::Json(Json::Object(_)) => !self.inline_near(p, index),
			New::Json(j) => tables(j),
			_ => false,
		};
		if header {
			return self.table_insert(p, index, key, v);
		}
		let units = &self.doc.units;
		let value = self.render(&v, self.quote_near(p, index))?;
		let stmts = self.statements(p);
		let prefix = match stmts.last() {
			Some(&u) if self.kind(p) == Kind::Dotted => self.prefix(p, units[u].node),
			_ => String::new(),
		};
		let key = format!("{prefix}{}", key_text(key));
		let kids = &self.node(p).children;
		if let Some(&c) = kids.get(index) {
			let before = stmts
				.iter()
				.copied()
				.filter(|&u| self.is_under(units[u].node, c))
				.min_by_key(|&u| units[u].lead);
			if let Some(u) = before {
				let (indent, line) = self.kv_line(Some(u), &key, &value);
				return Ok(vec![ins(units[u].lead, format!("{indent}{line}{nl}"))]);
			}
		}
		if let Some(u) = stmts.iter().copied().max_by_key(|&u| units[u].end) {
			let (indent, line) = self.kv_line(Some(u), &key, &value);
			return Ok(vec![ins(units[u].end, format!("{nl}{indent}{line}"))]);
		}
		let (_, line) = self.kv_line(None, &key, &value);
		Ok(vec![match self.kind(p) {
			Kind::Table | Kind::Item => {
				let u = self.doc.info(p).unit.unwrap_or_default();
				ins(units[u].head_end, format!("{nl}{line}"))
			},
			Kind::Implicit => {
				let lead = self
					.units_under(p)
					.into_iter()
					.map(|u| units[u].lead)
					.min()
					.unwrap_or_default();
				let gap = self.gap();
				ins(lead, format!("[{}]{nl}{line}{gap}", self.path_text(p)))
			},
			_ => match units.iter().find(|u| u.header) {
				Some(h) => {
					let gap = if self.blank_tables() { nl } else { "" };
					ins(h.lead, format!("{line}{nl}{gap}"))
				},
				None if s.trim().is_empty() => {
					Splice { range: 0..s.len(), text: format!("{line}{nl}") }
				},
				None => ins(s.trim_end().len(), format!("{nl}{line}")),
			},
		}])
	}

	/// The end of the last table inside `p` (`p`'s own body when none):
	/// where a new sub-table goes.
	fn tables_end(&self, p: NodeId) -> Option<usize> {
		let units = &self.doc.units;
		let own = self.doc.info(p).unit;
		let sub = self
			.units_under(p)
			.into_iter()
			.filter(|&u| units[u].header && Some(u) != own);
		if let Some(end) = sub.map(|u| units[u].end).max() {
			return Some(end);
		}
		match self.kind(p) {
			Kind::Table | Kind::Item => own.map(|u| units[u].end),
			Kind::Dotted => {
				let body = units[*self.statements(p).first()?].body;
				match body {
					Some(b) => Some(units[b].end),
					None => (0..units.len())
						.filter(|&u| units[u].body.is_none() && !units[u].header)
						.map(|u| units[u].end)
						.max(),
				}
			},
			_ => Some(self.s.trim_end().len()).filter(|&e| e > 0),
		}
	}

	fn table_insert(
		&self,
		p: NodeId,
		index: usize,
		key: &str,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let path = self.path_text(p);
		let k = key_text(key);
		let full = if path.is_empty() {
			k
		} else {
			format!("{path}.{k}")
		};
		let gap = self.gap();
		let block = match v {
			New::Json(Json::Array(a)) => a
				.iter()
				.filter_map(Json::as_object)
				.map(|o| self.block(&format!("[[{full}]]"), &full, o))
				.collect::<Result<Vec<_>, _>>()?
				.join(&gap),
			New::Json(Json::Object(m)) => self.block(&format!("[{full}]"), &full, m)?,
			_ => format!("[{full}]"),
		};
		let units = &self.doc.units;
		let kids = &self.node(p).children;
		if let Some(&c) = kids
			.get(index)
			.filter(|&&c| matches!(self.kind(c), Kind::Table | Kind::Tables | Kind::Implicit))
		{
			let lead = self
				.units_under(c)
				.into_iter()
				.map(|u| units[u].lead)
				.min()
				.unwrap_or_default();
			return Ok(vec![ins(lead, format!("{block}{gap}"))]);
		}
		Ok(vec![match self.tables_end(p) {
			Some(end) => ins(end, format!("{gap}{block}")),
			None => Splice { range: 0..self.s.len(), text: format!("{block}{}", self.nl) },
		}])
	}

	fn tables_insert(
		&self,
		list: NodeId,
		index: usize,
		v: New<'_>,
	) -> Result<Vec<Splice>, EditError> {
		let full = self.path_text(list);
		let header = format!("[[{full}]]");
		let block = match v {
			New::Map => header,
			New::Json(Json::Object(m)) => self.block(&header, &full, m)?,
			_ => return Err(tables_only()),
		};
		let units = &self.doc.units;
		let gap = self.gap();
		let items = &self.node(list).children;
		if let Some(&c) = items.get(index) {
			let lead = self
				.units_under(c)
				.into_iter()
				.map(|u| units[u].lead)
				.min()
				.unwrap_or_default();
			return Ok(vec![ins(lead, format!("{block}{gap}"))]);
		}
		let end = self
			.units_under(list)
			.into_iter()
			.map(|u| units[u].end)
			.max()
			.unwrap_or_default();
		Ok(vec![ins(end, format!("{gap}{block}"))])
	}

	// ── Remove ──────────────────────────────────────────────────────────

	fn remove(&self, id: NodeId) -> Result<Vec<Splice>, EditError> {
		let n = self.check(id)?;
		let Some(parent) = n.parent else {
			return Err(EditError::Unsupported("the document itself cannot be removed"));
		};
		let p = self.node(parent);
		if self.kind(parent) == Kind::Value && p.value == Value::List {
			if self.one_per_line(parent) {
				let s = self.s;
				let range = line_start(s, self.lead(id))..next_line(s, self.tail(id));
				return Ok(vec![Splice { range, text: String::new() }]);
			}
			let slots: Vec<_> = p
				.children
				.iter()
				.map(|&c| self.node(c).entry.clone())
				.collect();
			let flags: Vec<_> = p.children.iter().map(|&c| c == id).collect();
			return Ok(comma_remove(&slots, &flags, p.span.start + 1..p.span.end - 1));
		}
		if self.inside_inline(id) {
			let table = self.inline_table(parent);
			let entries = self.entries(table);
			let slots: Vec<_> = entries
				.iter()
				.map(|&e| self.node(e).entry.clone())
				.collect();
			let flags: Vec<_> = entries.iter().map(|&e| self.is_under(e, id)).collect();
			let t = self.node(table);
			return Ok(comma_remove(&slots, &flags, t.span.start + 1..t.span.end - 1));
		}
		Ok(self.remove_units(self.units_under(id)))
	}

	/// Deletes the lines of units `us` with their leading comments, and a
	/// blank line when that would leave two.
	fn remove_units(&self, us: Vec<usize>) -> Vec<Splice> {
		let s = self.s;
		let units = &self.doc.units;
		let ranges = merge(
			us.iter()
				.map(|&u| units[u].lead..next_line(s, units[u].end))
				.collect(),
		);
		let ranges = ranges.into_iter().map(|r| {
			if s[r.end..].trim().is_empty() {
				let mut start = r.start;
				while blank_before(s, start) {
					start = line_start(s, start - 1);
				}
				start..r.end
			} else if (r.start == 0 || blank_before(s, r.start)) && blank_at(s, r.end) {
				r.start..next_line(s, r.end)
			} else {
				r
			}
		});
		merge(ranges.collect())
			.into_iter()
			.map(|range| Splice { range, text: String::new() })
			.collect()
	}

	// ── Move ────────────────────────────────────────────────────────────

	fn move_to(&self, id: NodeId, index: usize) -> Result<Vec<Splice>, EditError> {
		let n = self.check(id)?;
		let Some(parent) = n.parent else {
			return Err(EditError::Unsupported("the document itself cannot be moved"));
		};
		let p = self.node(parent);
		let kids = &p.children;
		let pos = kids.iter().position(|&c| c == id).unwrap_or_default();
		let mut order: Vec<NodeId> = kids.iter().copied().filter(|&c| c != id).collect();
		let at = if index > pos { index - 1 } else { index };
		order.insert(at.min(order.len()), id);
		if order == *kids {
			return Ok(Vec::new());
		}
		let s = self.s;
		let units = &self.doc.units;
		let pk = self.kind(parent);
		let array = pk == Kind::Value && p.value == Value::List;
		let lines = array && self.one_per_line(parent);
		let inline = !array && (pk == Kind::Value || self.inside_inline(parent));
		let body = !array && !inline && pk != Kind::Tables;
		// Each child's bytes and whether a header writes part of it, from
		// one pass over the units (or inline members).
		let mut kid = vec![usize::MAX; self.doc.tree.len()];
		for (k, &c) in kids.iter().enumerate() {
			kid[c.index()] = k;
		}
		let kid_of = |n: NodeId| {
			std::iter::successors(Some(n), |&a| self.node(a).parent)
				.map(|a| kid[a.index()])
				.find(|&k| k != usize::MAX)
		};
		let mut spans: Vec<Option<Range<usize>>> = vec![None; kids.len()];
		let mut headed = vec![false; kids.len()];
		let mut widen = |k: usize, r: Range<usize>| {
			let span = spans[k].get_or_insert_with(|| r.clone());
			*span = span.start.min(r.start)..span.end.max(r.end);
		};
		if lines {
			for (k, &c) in kids.iter().enumerate() {
				widen(k, line_start(s, self.lead(c))..self.tail(c));
			}
		} else if array {
			for (k, &c) in kids.iter().enumerate() {
				widen(k, self.node(c).entry.clone());
			}
		} else if inline {
			for e in self.entries(self.inline_table(parent)) {
				if let Some(k) = kid_of(e) {
					widen(k, self.node(e).entry.clone());
				}
			}
		} else {
			for u in units {
				if let Some(k) = kid_of(u.node) {
					widen(k, u.lead..u.end);
					headed[k] |= u.header && body;
				}
			}
		}
		let slot = |c: NodeId| spans[kid[c.index()]].clone();
		let class = |c: NodeId| headed[kid[c.index()]];
		let mine = class(id);
		let group: Vec<NodeId> = kids.iter().copied().filter(|&c| class(c) == mine).collect();
		let moved: Vec<NodeId> = order
			.iter()
			.copied()
			.filter(|&c| class(c) == mine)
			.collect();
		if moved == group {
			return Ok(Vec::new());
		}
		if mine || pk == Kind::Tables {
			return Ok(self.move_block(id, &moved, |c| slot(c).unwrap_or_default()));
		}
		let mut slots = group
			.iter()
			.map(|&c| slot(c).map(|r| (r, c)))
			.collect::<Option<Vec<_>>>()
			.ok_or(EditError::Missing)?;
		slots.sort_by_key(|(r, _)| r.start);
		if slots.windows(2).any(|w| w[0].0.end > w[1].0.start) {
			return Err(EditError::Unsupported("its lines are interleaved with others'"));
		}
		let content = |c: NodeId| -> String {
			let r = slot(c).unwrap_or_default();
			let mut t = s[r.clone()].to_owned();
			if lines && !self.has_comma(c) {
				t.insert(self.node(c).span.end - r.start, ',');
			}
			t
		};
		Ok(slots
			.iter()
			.zip(&moved)
			.filter(|((_, old), new)| old != *new)
			.map(|((range, _), &new)| Splice { range: range.clone(), text: content(new) })
			.collect())
	}

	/// Moves table `id` (its header blocks and those of its sub-tables)
	/// before the table after it in `order` (the parent's tables in their
	/// new order), or after the last one; `slot` gives a table's bytes.
	fn move_block(
		&self,
		id: NodeId,
		order: &[NodeId],
		slot: impl Fn(NodeId) -> Range<usize>,
	) -> Vec<Splice> {
		let s = self.s;
		let units = &self.doc.units;
		let own = self.units_under(id);
		let mut pieces: Vec<Range<usize>> = Vec::new();
		for &u in &own {
			let r = units[u].lead..units[u].end;
			match pieces.last_mut() {
				Some(last) if r.start <= last.end || s[last.end..r.start].trim().is_empty() => {
					last.end = last.end.max(r.end);
				},
				_ => pieces.push(r),
			}
		}
		let gap = self.gap();
		let text = pieces
			.iter()
			.map(|r| &s[r.clone()])
			.collect::<Vec<_>>()
			.join(&gap);
		let k = order.iter().position(|&c| c == id).unwrap_or_default();
		let insert = if let Some(&next) = order.get(k + 1) {
			ins(slot(next).start, format!("{text}{gap}"))
		} else {
			let end = order
				.iter()
				.filter(|&&c| c != id)
				.map(|&c| slot(c).end)
				.max();
			ins(end.unwrap_or_default(), format!("{gap}{text}"))
		};
		let mut out = vec![insert];
		out.extend(self.remove_units(own));
		out
	}

	// ── Comment ─────────────────────────────────────────────────────────

	fn comment(&self, id: NodeId, text: Option<&str>) -> Result<Vec<Splice>, EditError> {
		let n = self.check(id)?;
		let s = self.s;
		let info = self.doc.info(id);
		let in_lines = || {
			n.parent
				.is_some_and(|p| self.kind(p) == Kind::Value && self.one_per_line(p))
		};
		let anchor = match info.kind {
			Kind::Table | Kind::Item => line_start(s, n.span.start),
			Kind::Value if info.unit.is_some() => line_start(s, info.key.start),
			Kind::Value if in_lines() => line_start(s, n.span.start),
			_ => {
				return Err(EditError::Unsupported(
					"only tables and values on lines of their own take comments",
				));
			},
		};
		let existing = n
			.comments
			.before
			.first()
			.map_or(anchor, |c| line_start(s, c.span.start));
		let Some(text) = text else {
			return Ok(if existing == anchor {
				Vec::new()
			} else {
				vec![Splice { range: existing..anchor, text: String::new() }]
			});
		};
		let indent = leading(&s[anchor..]);
		let mut out = String::new();
		for line in text.split('\n') {
			let line = line.trim_end_matches('\r');
			out.push_str(indent);
			out.push('#');
			if !line.is_empty() {
				out.push(' ');
				out.push_str(line);
			}
			out.push_str(self.nl);
		}
		Ok(vec![Splice { range: existing..anchor, text: out }])
	}
}

/// Removes the flagged items of a comma-separated list (`slots` in order,
/// `inner` between its brackets) with their commas.
fn comma_remove(slots: &[Range<usize>], flags: &[bool], inner: Range<usize>) -> Vec<Splice> {
	if flags.iter().all(|&f| f) {
		return vec![Splice { range: inner, text: String::new() }];
	}
	let mut out = Vec::new();
	let mut k = 0;
	while k < slots.len() {
		if !flags[k] {
			k += 1;
			continue;
		}
		let a = k;
		while k < slots.len() && flags[k] {
			k += 1;
		}
		let range = if k < slots.len() {
			slots[a].start..slots[k].start
		} else {
			slots[a - 1].end..slots[k - 1].end
		};
		out.push(Splice { range, text: String::new() });
	}
	out
}
