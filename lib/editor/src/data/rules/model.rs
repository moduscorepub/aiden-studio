//! The rules view's pure parts: the rows a rules file shows, a pattern's
//! tokens (negation, globs, anchors), what a rule's facts read as, and the
//! filter.

use std::ops::Range;

use aiden_data::rules::{Flavor, Rule, RuleFacts, Rules, Template};

/// A token of a pattern as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tok {
	/// The leading `!` (a re-include).
	Neg,
	/// Glob syntax: `*`, `**`, `?`, a `[…]` class.
	Glob,
	/// An anchoring `/` (leading, or trailing for folders only).
	Slash,
	/// Anything else.
	Text,
}

/// `written`'s tokens, as byte ranges, in order and covering it.
pub fn tokens(written: &str) -> Vec<(Range<usize>, Tok)> {
	let b = written.as_bytes();
	let mut out: Vec<(Range<usize>, Tok)> = Vec::new();
	let push = |out: &mut Vec<(Range<usize>, Tok)>, r: Range<usize>, t: Tok| {
		if r.is_empty() {
			return;
		}
		// Plain text runs merge into one token.
		if t == Tok::Text
			&& let Some((last, Tok::Text)) = out.last_mut()
			&& last.end == r.start
		{
			last.end = r.end;
			return;
		}
		out.push((r, t));
	};
	let negated = b.first() == Some(&b'!');
	if negated {
		push(&mut out, 0..1, Tok::Neg);
	}
	let mut i = usize::from(negated);
	let end = b.len();
	while i < end {
		let c = b[i];
		match c {
			b'\\' if i + 1 < end => {
				let n = i + 1 + utf8_len(b[i + 1]);
				push(&mut out, i..n.min(end), Tok::Text);
				i = n;
			},
			b'*' | b'?' => {
				let mut j = i + 1;
				while j < end && b[j] == b'*' {
					j += 1;
				}
				push(&mut out, i..j, Tok::Glob);
				i = j;
			},
			b'[' => {
				let close = b[i + 1..]
					.iter()
					.position(|&x| x == b']')
					.map(|p| i + 1 + p + 1);
				if let Some(j) = close {
					push(&mut out, i..j, Tok::Glob);
					i = j;
				} else {
					push(&mut out, i..i + 1, Tok::Text);
					i += 1;
				}
			},
			b'/' if i == usize::from(negated) || i + 1 == end => {
				push(&mut out, i..i + 1, Tok::Slash);
				i += 1;
			},
			_ => {
				let n = i + utf8_len(c);
				push(&mut out, i..n.min(end), Tok::Text);
				i = n;
			},
		}
	}
	out
}

/// The length of the UTF-8 sequence starting with byte `lead`.
const fn utf8_len(lead: u8) -> usize {
	match lead {
		0xf0..=0xff => 4,
		0xe0..=0xef => 3,
		0xc0..=0xdf => 2,
		_ => 1,
	}
}

/// A row of the rules list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
	/// Section `i`'s title.
	Section(usize),
	/// Rule `i`.
	Rule(usize),
}

/// The rows of `rules`: each section's title above its first rule shown;
/// `query` (lower case; empty: none) keeps rules whose pattern or section
/// title holds it. `text` is the file the rules were read from.
pub fn rows(rules: &Rules, text: &str, query: &str) -> Vec<Row> {
	let mut out = Vec::with_capacity(rules.rules.len() + rules.sections.len());
	let mut last = None;
	for (i, r) in rules.rules.iter().enumerate() {
		if !query.is_empty() {
			let written = text
				.get(r.span.clone())
				.unwrap_or(&r.pattern)
				.to_lowercase();
			let title = r
				.section
				.and_then(|s| rules.sections.get(s))
				.map(|s| s.title.to_lowercase());
			if !written.contains(query) && !title.is_some_and(|t| t.contains(query)) {
				continue;
			}
		}
		if r.section.is_some() && r.section != last {
			out.push(Row::Section(r.section.unwrap_or_default()));
		}
		last = r.section;
		out.push(Row::Rule(i));
	}
	out
}

/// What a rule's facts say, before wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
	/// Nothing measured (yet).
	Unknown,
	/// It matches nothing.
	NoMatches,
	/// A `!` rule: how many files it keeps.
	Keeps(u64),
	/// A `!` rule matching folders only: how many it keeps.
	KeepsFolders(u64),
	/// What it matches.
	Count {
		/// Folders.
		folders: u64,
		/// Files.
		files:   u64,
		/// Bytes.
		bytes:   u64,
		/// Lower bounds (the walk ran out of time).
		partial: bool,
		/// The pattern is `*`: every file.
		all:     bool,
	},
}

/// What `rule`'s `facts` say.
pub fn fact(rule: &Rule, facts: Option<&RuleFacts>) -> Fact {
	let Some(f) = facts else {
		return Fact::Unknown;
	};
	if f.files == 0 && f.folders == 0 {
		return Fact::NoMatches;
	}
	if rule.negated {
		return if f.files == 0 {
			Fact::KeepsFolders(f.folders)
		} else {
			Fact::Keeps(f.files)
		};
	}
	Fact::Count {
		folders: f.folders,
		files:   f.files,
		bytes:   f.bytes,
		partial: f.partial,
		all:     rule.pattern == "*" && !rule.anchored && !rule.dir_only,
	}
}

/// A size bar's fill (0–1) for `bytes` among matches whose largest is
/// `max`; small but nonzero sizes keep a sliver.
pub fn bar(bytes: u64, max: u64) -> f32 {
	if max == 0 || bytes == 0 {
		return 0.0;
	}
	#[expect(clippy::cast_precision_loss, reason = "a display ratio")]
	let r = bytes as f32 / max as f32;
	r.clamp(0.02, 1.0)
}

/// A template's rules: its non-empty, non-comment lines.
pub fn template_lines(t: &Template) -> Vec<&'static str> {
	t.text
		.lines()
		.map(str::trim_end)
		.filter(|l| !l.is_empty() && !l.starts_with('#'))
		.collect()
}

/// What the Git LFS rules of `rules` cover per `facts`: files and bytes.
pub fn lfs_totals(
	rules: &Rules,
	facts: &[RuleFacts],
	is_lfs: &dyn Fn(&Rule) -> bool,
) -> (u64, u64) {
	rules
		.rules
		.iter()
		.zip(facts)
		.filter(|(r, _)| is_lfs(r))
		.fold((0, 0), |(f, b), (_, x)| (f + x.files, b + x.bytes))
}

/// The rule whose line holds byte `offset`, else the next one, else the
/// last.
pub fn rule_at(rules: &Rules, offset: usize) -> Option<usize> {
	rules
		.rules
		.iter()
		.position(|r| offset <= r.span.end)
		.or_else(|| rules.rules.len().checked_sub(1))
}

/// Whether `flavor`'s rules carry attributes.
pub const fn has_attrs(flavor: Flavor) -> bool {
	matches!(flavor, Flavor::Attributes)
}

/// The label of a Track button for `n` patterns.
pub const fn track_label(n: usize) -> &'static str {
	match n {
		0 | 1 => "data_rules.track",
		2 => "data_rules.track_both",
		_ => "data_rules.track_all",
	}
}

#[cfg(test)]
mod tests {
	use aiden_data::rules::Section;

	use super::*;

	fn toks(s: &str) -> Vec<(&str, Tok)> {
		tokens(s).into_iter().map(|(r, t)| (&s[r], t)).collect()
	}

	#[test]
	fn patterns_split_into_negation_globs_and_anchors() {
		assert_eq!(toks("/target/"), [("/", Tok::Slash), ("target", Tok::Text), ("/", Tok::Slash)]);
		assert_eq!(toks("!.vscode/settings.json"), [
			("!", Tok::Neg),
			(".vscode/settings.json", Tok::Text)
		]);
		assert_eq!(toks("!/a"), [("!", Tok::Neg), ("/", Tok::Slash), ("a", Tok::Text)]);
		assert_eq!(toks("goldens/**"), [("goldens/", Tok::Text), ("**", Tok::Glob)]);
		assert_eq!(toks("*.{bat,ps1}"), [("*", Tok::Glob), (".{bat,ps1}", Tok::Text)]);
		assert_eq!(toks("a[0-9]?.é\\*"), [
			("a", Tok::Text),
			("[0-9]", Tok::Glob),
			("?", Tok::Glob),
			(".é\\*", Tok::Text)
		]);
		assert_eq!(toks("[oops"), [("[oops", Tok::Text)]);
		assert!(tokens("").is_empty());
	}

	fn rule(line: usize, pattern: &str, span: Range<usize>, section: Option<usize>) -> Rule {
		Rule {
			line,
			span: span.clone(),
			pattern: pattern.trim_start_matches('!').trim_matches('/').to_owned(),
			pattern_span: span,
			negated: pattern.starts_with('!'),
			dir_only: pattern.ends_with('/'),
			anchored: pattern.trim_start_matches('!').starts_with('/'),
			attrs: Vec::new(),
			section,
		}
	}

	/// `# Build\n/target/\n*.log\n\n# Editors\n.idea/\n`
	fn sample() -> (Rules, &'static str) {
		let text = "# Build\n/target/\n*.log\n\n# Editors\n.idea/\n";
		let rules = Rules {
			flavor:   Flavor::Ignore,
			rules:    vec![
				rule(2, "/target/", 8..16, Some(0)),
				rule(3, "*.log", 17..22, Some(0)),
				rule(6, ".idea/", 33..39, Some(1)),
			],
			sections: vec![Section { title: "Build".into(), span: 0..7 }, Section {
				title: "Editors".into(),
				span:  24..32,
			}],
			macros:   Vec::new(),
		};
		(rules, text)
	}

	#[test]
	fn rows_title_sections_and_filter() {
		let (rules, text) = sample();
		assert_eq!(rows(&rules, text, ""), [
			Row::Section(0),
			Row::Rule(0),
			Row::Rule(1),
			Row::Section(1),
			Row::Rule(2)
		]);
		assert_eq!(rows(&rules, text, "log"), [Row::Section(0), Row::Rule(1)]);
		assert_eq!(rows(&rules, text, "editors"), [Row::Section(1), Row::Rule(2)]);
		assert_eq!(rule_at(&rules, 18), Some(1));
		assert_eq!(rule_at(&rules, 23), Some(2));
		assert_eq!(rule_at(&rules, 999), Some(2));
	}

	#[test]
	fn facts_read_as_matches_keeps_or_nothing() {
		let (rules, _) = sample();
		let target = &rules.rules[0];
		assert_eq!(fact(target, None), Fact::Unknown);
		assert_eq!(fact(target, Some(&RuleFacts::default())), Fact::NoMatches);
		let f =
			RuleFacts { folders: 1, files: 18_402, bytes: 38_200_000_000, ..RuleFacts::default() };
		assert!(matches!(fact(target, Some(&f)), Fact::Count { folders: 1, all: false, .. }));
		let keep = rule(9, "!.vscode/settings.json", 0..0, None);
		assert_eq!(
			fact(&keep, Some(&RuleFacts { files: 1, ..RuleFacts::default() })),
			Fact::Keeps(1)
		);
		let keep_dir = rule(9, "!assets/icons/", 0..0, None);
		assert_eq!(
			fact(&keep_dir, Some(&RuleFacts { folders: 1, ..RuleFacts::default() })),
			Fact::KeepsFolders(1)
		);
		let all = rule(2, "*", 0..0, None);
		assert!(matches!(
			fact(&all, Some(&RuleFacts { files: 3, ..RuleFacts::default() })),
			Fact::Count { all: true, .. }
		));
		assert_eq!(bar(0, 10), 0.0);
		assert_eq!(bar(1, 1000), 0.02);
		assert_eq!(bar(500, 1000), 0.5);
	}

	#[test]
	fn templates_give_their_rules() {
		let t = Template { name: "X", text: "# Build\n/target/\n\n*.rs.bk\n" };
		assert_eq!(template_lines(&t), ["/target/", "*.rs.bk"]);
		assert_eq!(track_label(2), "data_rules.track_both");
	}
}
