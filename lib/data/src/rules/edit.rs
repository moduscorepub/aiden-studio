//! Edits on rules files as line splices.

use std::ops::Range;

use super::{
	Flavor, Rule, RuleOp, Rules, State,
	parse::{Kind, kind, kind_at, line_at, line_start, parse, trim_trailing_spaces},
};
use crate::{EditError, Splice};

/// The splices that carry out `op`.
pub(super) fn edit(rules: &Rules, text: &str, op: &RuleOp<'_>) -> Result<Vec<Splice>, EditError> {
	let ed = Ed { rules, text, nl: if text.contains("\r\n") { "\r\n" } else { "\n" } };
	match op {
		RuleOp::Insert { index, line } => ed.insert(*index, line),
		RuleOp::AddSection { title, lines } => ed.add_section(*title, lines),
		RuleOp::Remove { rule } => ed.remove(*rule),
		RuleOp::Move { rule, index } => ed.move_to(*rule, *index),
		RuleOp::SetPattern { rule, pattern } => ed.set_pattern(*rule, pattern),
		RuleOp::SetAttr { rule, name, state } => ed.set_attr(*rule, name, state.as_ref()),
		RuleOp::Comment { rule, text } => ed.comment(*rule, *text),
	}
}

/// Edit context.
struct Ed<'a> {
	rules: &'a Rules,
	text:  &'a str,
	nl:    &'static str,
}

fn invalid(what: &str) -> EditError {
	EditError::Invalid(what.to_owned())
}

impl Ed<'_> {
	const fn flavor(&self) -> Flavor {
		self.rules.flavor
	}

	fn rule(&self, i: usize) -> Result<&Rule, EditError> {
		self.rules.rules.get(i).ok_or(EditError::Missing)
	}

	const fn ends_nl(&self, pos: usize) -> bool {
		pos > 0 && self.text.as_bytes()[pos - 1] == b'\n'
	}

	/// The length of the line break ending just before `pos`.
	fn nl_before(&self, pos: usize) -> usize {
		let head = &self.text[..pos];
		if head.ends_with("\r\n") {
			2
		} else {
			usize::from(head.ends_with('\n'))
		}
	}

	fn is_blank(&self, start: usize) -> bool {
		kind_at(self.text, start, self.flavor()) == Kind::Blank
	}

	/// After rule `r`'s line break.
	fn after(&self, r: &Rule) -> usize {
		line_at(self.text, r.span.start).next
	}

	/// The comment lines directly above `r`.
	fn above(&self, r: &Rule) -> Range<usize> {
		let mut at = r.span.start;
		while at > 0 {
			let prev = line_start(self.text, at - 1);
			if kind_at(self.text, prev, self.flavor()) != Kind::Comment {
				break;
			}
			at = prev;
		}
		at..r.span.start
	}

	/// Whether `above` (`r`'s comments) holds the title of `r`'s section.
	fn titled(&self, r: &Rule, above: &Range<usize>) -> bool {
		r.section
			.is_some_and(|s| above.contains(&self.rules.sections[s].span.start))
	}

	/// Rule `i`'s lines: its own, with the comments above it unless they
	/// title its section.
	fn unit(&self, i: usize) -> Range<usize> {
		let r = &self.rules.rules[i];
		let above = self.above(r);
		let start = if above.is_empty() || self.titled(r, &above) {
			r.span.start
		} else {
			above.start
		};
		start..self.after(r)
	}

	/// Where lines go after the last rule (the end with none).
	fn end_of_rules(&self) -> usize {
		self
			.rules
			.rules
			.last()
			.map_or(self.text.len(), |r| self.after(r))
	}

	/// Where a line inserted before rule `index` (the rule count: after the
	/// last) goes.
	fn slot(&self, index: usize) -> Result<usize, EditError> {
		match index.cmp(&self.rules.rules.len()) {
			std::cmp::Ordering::Less => Ok(self.unit(index).start),
			std::cmp::Ordering::Equal => Ok(self.end_of_rules()),
			std::cmp::Ordering::Greater => Err(EditError::Missing),
		}
	}

	/// `lines` inserted at line start `at`; at the end of a last line
	/// without a line break, led by one and without a final one.
	fn place(&self, at: usize, lines: &[String]) -> Splice {
		let mut text = String::new();
		let open = at == self.text.len() && at > 0 && !self.ends_nl(at);
		for line in lines {
			if open {
				text.push_str(self.nl);
			}
			text.push_str(line);
			if !open {
				text.push_str(self.nl);
			}
		}
		Splice { range: at..at, text }
	}

	/// `line` if it reads back as exactly one rule.
	fn check(&self, line: &str) -> Result<Rule, EditError> {
		let bad = || EditError::Invalid(format!("`{line}` is not one pattern line"));
		if line.contains('\n') || line.ends_with('\r') {
			return Err(bad());
		}
		let mut parsed = parse(line, self.flavor());
		if parsed.rules.len() != 1 || !parsed.macros.is_empty() {
			return Err(bad());
		}
		Ok(parsed.rules.remove(0))
	}

	fn insert(&self, index: usize, line: &str) -> Result<Vec<Splice>, EditError> {
		self.check(line)?;
		let at = self.slot(index)?;
		Ok(vec![self.place(at, &[line.to_owned()])])
	}

	fn add_section(&self, title: Option<&str>, lines: &[&str]) -> Result<Vec<Splice>, EditError> {
		let mut seen: Vec<Key> = self.rules.rules.iter().map(key).collect();
		let mut new = Vec::new();
		for line in lines {
			let line = line.trim_end_matches('\r');
			if matches!(kind(line, self.flavor()), Kind::Blank | Kind::Comment) {
				continue;
			}
			let k = key(&self.check(line)?);
			if !seen.contains(&k) {
				seen.push(k);
				new.push(line.to_owned());
			}
		}
		if new.is_empty() {
			return Ok(Vec::new());
		}
		let Some(title) = title else {
			return Ok(vec![self.place(self.end_of_rules(), &new)]);
		};
		if title.contains(['\n', '\r']) {
			return Err(invalid("a section title is one line"));
		}
		let len = self.text.len();
		let mut out = String::new();
		if len > 0 {
			if !self.ends_nl(len) {
				out.push_str(self.nl);
			}
			let last = line_start(self.text, len - usize::from(self.ends_nl(len)));
			if !self.ends_nl(len) || !self.is_blank(last) || last == len {
				out.push_str(self.nl);
			}
		}
		let close = len == 0 || self.ends_nl(len);
		new.insert(0, comment_line("", title));
		for (i, line) in new.iter().enumerate() {
			if i > 0 {
				out.push_str(self.nl);
			}
			out.push_str(line);
		}
		if close {
			out.push_str(self.nl);
		}
		Ok(vec![Splice { range: len..len, text: out }])
	}

	fn remove(&self, i: usize) -> Result<Vec<Splice>, EditError> {
		let r = self.rule(i)?;
		let len = self.text.len();
		let above = self.above(r);
		let titled = self.titled(r, &above);
		let others = self
			.rules
			.rules
			.iter()
			.enumerate()
			.any(|(j, o)| j != i && o.section == r.section);
		let mut start = if above.is_empty() || (titled && others) {
			r.span.start
		} else {
			above.start
		};
		let mut end = self.after(r);
		let prev_blank = start == 0 || self.is_blank(line_start(self.text, start - 1));
		if prev_blank && end < len && self.is_blank(end) {
			end = line_at(self.text, end).next;
		} else if prev_blank && end == len {
			while start > 0 && self.is_blank(line_start(self.text, start - 1)) {
				start = line_start(self.text, start - 1);
			}
		}
		if end == len && !self.ends_nl(len) && start > 0 {
			start -= self.nl_before(start);
		}
		Ok(vec![Splice { range: start..end, text: String::new() }])
	}

	fn move_to(&self, i: usize, index: usize) -> Result<Vec<Splice>, EditError> {
		self.rule(i)?;
		let dest = self.slot(index)?;
		let unit = self.unit(i);
		if unit.contains(&dest) || dest == unit.end {
			return Ok(Vec::new());
		}
		let len = self.text.len();
		let mut body = self.text[unit.clone()].to_owned();
		let mut cut = unit;
		if !body.ends_with('\n') {
			body.push_str(self.nl);
			cut.start -= self.nl_before(cut.start);
		}
		let ins = if dest == len && !self.ends_nl(len) {
			let line = body.strip_suffix('\n').unwrap_or(&body);
			format!("{}{}", self.nl, line.strip_suffix('\r').unwrap_or(line))
		} else {
			body
		};
		let mut out =
			vec![Splice { range: dest..dest, text: ins }, Splice { range: cut, text: String::new() }];
		out.sort_by_key(|s| (s.range.start, s.range.end));
		Ok(out)
	}

	fn set_pattern(&self, i: usize, pattern: &str) -> Result<Vec<Splice>, EditError> {
		let r = self.rule(i)?;
		if pattern.is_empty() || pattern.contains('\n') || pattern.ends_with('\r') {
			return Err(invalid("a pattern is one non-empty line"));
		}
		let written = escape(self.flavor(), pattern);
		if self.text[r.pattern_span.clone()] == written {
			return Ok(Vec::new());
		}
		let line = format!(
			"{}{written}{}",
			&self.text[r.span.start..r.pattern_span.start],
			&self.text[r.pattern_span.end..r.span.end]
		);
		let start = r.pattern_span.start - r.span.start;
		let ok = self.check(&line).is_ok_and(|new| {
			new.pattern_span == (start..start + written.len()) && new.attrs.len() == r.attrs.len()
		});
		if !ok {
			return Err(EditError::Invalid(format!(
				"`{pattern}` cannot be written as this rule's pattern"
			)));
		}
		Ok(vec![Splice { range: r.pattern_span.clone(), text: written }])
	}

	fn set_attr(
		&self,
		i: usize,
		name: &str,
		state: Option<&State>,
	) -> Result<Vec<Splice>, EditError> {
		if self.flavor() == Flavor::Ignore {
			return Err(EditError::Unsupported("ignore files have no attributes"));
		}
		let r = self.rule(i)?;
		let name_ok = !name.is_empty()
			&& !name.starts_with('-')
			&& name
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
		if !name_ok {
			return Err(EditError::Invalid(format!("`{name}` is not an attribute name")));
		}
		let token = match state {
			None => None,
			Some(State::Set) => Some(name.to_owned()),
			Some(State::Unset) => Some(format!("-{name}")),
			Some(State::Unspecified) => Some(format!("!{name}")),
			Some(State::Value(v)) => {
				if v.is_empty() || v.contains(char::is_whitespace) {
					return Err(EditError::Invalid(format!("`{v}` cannot be an attribute value")));
				}
				Some(format!("{name}={v}"))
			},
		};
		let found: Vec<usize> = (0..r.attrs.len())
			.filter(|&k| r.attrs[k].name == name)
			.collect();
		let prev_end = |k: usize| {
			if k == 0 {
				r.pattern_span.end
			} else {
				r.attrs[k - 1].span.end
			}
		};
		let removal =
			|k: usize| Splice { range: prev_end(k)..r.attrs[k].span.end, text: String::new() };
		let mut out = Vec::new();
		match (token, found.split_first()) {
			(None, _) => out.extend(found.iter().map(|&k| removal(k))),
			(Some(token), Some((&first, rest))) => {
				let span = r.attrs[first].span.clone();
				if self.text[span.clone()] != token {
					out.push(Splice { range: span, text: token });
				}
				out.extend(rest.iter().map(|&k| removal(k)));
			},
			(Some(token), None) => {
				let at = r.attrs.last().map_or(r.pattern_span.end, |a| a.span.end);
				let sep = match r.attrs.len() {
					n if n >= 2 => &self.text[r.attrs[n - 2].span.end..r.attrs[n - 1].span.start],
					_ => " ",
				};
				out.push(Splice { range: at..at, text: format!("{sep}{token}") });
			},
		}
		Ok(out)
	}

	fn comment(&self, i: usize, text: Option<&str>) -> Result<Vec<Splice>, EditError> {
		let r = self.rule(i)?;
		let above = self.above(r);
		// Ignore files read leading blanks as part of the pattern.
		let indent = match self.flavor() {
			Flavor::Ignore => "",
			Flavor::Attributes => {
				let line = &self.text[r.span.clone()];
				&line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
			},
		};
		let new = text.map(|text| {
			text.split('\n').fold(String::new(), |mut out, line| {
				out.push_str(&comment_line(indent, line.trim_end_matches('\r')));
				out.push_str(self.nl);
				out
			})
		});
		let new = new.unwrap_or_default();
		if self.text[above.clone()] == new {
			return Ok(Vec::new());
		}
		Ok(vec![Splice { range: above, text: new }])
	}
}

/// `# text` (`#` alone for an empty line) after `indent`.
fn comment_line(indent: &str, text: &str) -> String {
	if text.is_empty() {
		format!("{indent}#")
	} else {
		format!("{indent}# {text}")
	}
}

/// What makes two rules the same line, whatever their spacing.
pub(super) type Key = (bool, String, bool, Vec<(String, State)>);

/// Rule `r`'s [`Key`].
pub(super) fn key(r: &Rule) -> Key {
	let attrs = r
		.attrs
		.iter()
		.map(|a| (a.name.clone(), a.state.clone()))
		.collect();
	(r.negated, r.pattern.clone(), r.dir_only, attrs)
}

/// `pattern` (written with its `!` and `/`) escaped so it reads back as one
/// pattern: a leading `#` and the last trailing space escaped in ignore
/// files; quoted in attributes files when it holds blanks or would read as
/// a comment, a macro or a quoted pattern.
fn escape(flavor: Flavor, pattern: &str) -> String {
	match flavor {
		Flavor::Ignore => {
			let mut out = String::with_capacity(pattern.len() + 2);
			if pattern.starts_with('#') {
				out.push('\\');
			}
			if trim_trailing_spaces(pattern.as_bytes()) < pattern.len() {
				out.push_str(&pattern[..pattern.len() - 1]);
				out.push_str("\\ ");
			} else {
				out.push_str(pattern);
			}
			out
		},
		Flavor::Attributes => {
			let quoted =
				super::parse::unquote(pattern, 0).is_some_and(|(_, end)| end == pattern.len());
			let plain = quoted
				|| !pattern.contains([' ', '\t', '\r'])
					&& !pattern.starts_with(['#', '"'])
					&& !pattern.starts_with("[attr]");
			if plain {
				return pattern.to_owned();
			}
			let mut out = String::with_capacity(pattern.len() + 2);
			out.push('"');
			for c in pattern.chars() {
				match c {
					'"' => out.push_str("\\\""),
					'\\' => out.push_str("\\\\"),
					'\t' => out.push_str("\\t"),
					'\r' => out.push_str("\\r"),
					c => out.push(c),
				}
			}
			out.push('"');
			out
		},
	}
}
