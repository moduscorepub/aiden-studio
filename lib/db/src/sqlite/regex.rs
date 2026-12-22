//! The regular-expression dialect of the SQLite block: PCRE, through
//! Oniguruma's Perl syntax.
//!
//! One dialect serves the `REGEXP` function the connection registers, the
//! `/regex/` filters and conditional formats that become it, and the Browse
//! area's Find and Replace, so a pattern that works in one works in all:
//! lookaround (`^((?!value).)*$`, which the filter menu's "Not containing"
//! writes), backreferences, `\Q…\E`, named groups, Unicode `\w`/`\d`.
//! Replacement text follows `QString::replace`: `\1`…`\99` refer to groups,
//! everything else (a `$` included) is literal.

use std::ops::Range;

use onig::{MatchParam, RegexOptions, Region, SearchOptions, Syntax};

use crate::sqlite::{Error, Result};

/// How a pattern applies, beyond what the pattern says itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flags {
	/// Letters match in either case (`QRegularExpression::
	/// CaseInsensitiveOption`; Find and Replace without Match case).
	pub ignore_case: bool,
	/// The pattern must match the whole text
	/// (`QRegularExpression::anchoredPattern`; Find and Replace with Whole
	/// cell).
	pub anchored:    bool,
}

/// A compiled pattern.
#[derive(Debug)]
pub struct Regex {
	/// The compiled pattern.
	inner:    onig::Regex,
	/// Its capture groups, not counting the whole match.
	captures: usize,
}

impl Regex {
	/// Compiles `pattern` as `REGEXP` does (DB4S: Unicode properties, case
	/// sensitive, matching anywhere in the text). An invalid pattern is
	/// [`Error::Parse`] with Oniguruma's message.
	pub fn new(pattern: &str) -> Result<Self> {
		Self::with_flags(pattern, Flags::default())
	}

	/// Compiles `pattern` with `flags` (Find and Replace's options).
	pub fn with_flags(pattern: &str, flags: Flags) -> Result<Self> {
		let mut options = RegexOptions::REGEX_OPTION_CAPTURE_GROUP;
		if flags.ignore_case {
			options |= RegexOptions::REGEX_OPTION_IGNORECASE;
		}
		let anchored;
		let source = if flags.anchored {
			anchored = format!(r"\A(?:{pattern})\z");
			anchored.as_str()
		} else {
			pattern
		};
		let inner = onig::Regex::with_options(source, options, Syntax::perl_ng())
			.map_err(|error| Error::Parse(error.description().to_owned()))?;
		let captures = inner.captures_len();
		Ok(Self { inner, captures })
	}

	/// Whether the pattern matches somewhere in `text`
	/// (`QRegularExpression::match(text).hasMatch()`).
	pub fn is_match(&self, text: &str) -> bool {
		self.search(text, 0, &mut Region::new()).is_some()
	}

	/// The bytes of `text` the first match covers.
	pub fn find(&self, text: &str) -> Option<Range<usize>> {
		self.search(text, 0, &mut Region::new())
	}

	/// The first match in `text` starting at or after byte `from`, its
	/// groups left in `region`. A search Oniguruma gives up on (its
	/// backtracking limit) finds nothing, as PCRE's match error does in
	/// DB4S.
	fn search(&self, text: &str, from: usize, region: &mut Region) -> Option<Range<usize>> {
		let found = self.inner.search_with_param(
			text,
			from,
			text.len(),
			SearchOptions::SEARCH_OPTION_NONE,
			Some(&mut *region),
			MatchParam::default(),
		);
		match found {
			Ok(Some(_)) => region.pos(0).map(|(start, end)| start..end),
			Ok(None) => None,
			Err(error) => {
				tracing::debug!(error = error.description(), "regex search gave up");
				None
			},
		}
	}

	/// How many capture groups the pattern has (the whole match not
	/// counted).
	pub const fn captures_len(&self) -> usize {
		self.captures
	}

	/// `text` with every match replaced by `replacement`
	/// (`QString::replace(QRegularExpression, QString)`): `\N` and `\NN`
	/// insert group N when the pattern has that many groups (a group that
	/// took no part inserts nothing); every other character, `$` and `\`
	/// included, is literal. Matches follow PCRE's global matching: after
	/// an empty match the search moves one character on, after a
	/// non-empty one an empty match right at its end counts.
	pub fn replace_all(&self, text: &str, replacement: &str) -> String {
		let pieces = parse_replacement(replacement, self.captures);
		let mut out = String::with_capacity(text.len());
		let mut region = Region::new();
		let mut copied = 0;
		let mut from = 0;
		while from <= text.len() {
			let Some(found) = self.search(text, from, &mut region) else {
				break;
			};
			out.push_str(&text[copied..found.start]);
			for piece in &pieces {
				match piece {
					Piece::Literal(s) => out.push_str(s),
					Piece::Group(n) => {
						if let Some((start, end)) = region.pos(*n) {
							out.push_str(&text[start..end]);
						}
					},
				}
			}
			copied = found.end;
			from = if found.is_empty() {
				match text[found.end..].chars().next() {
					Some(c) => found.end + c.len_utf8(),
					None => break,
				}
			} else {
				found.end
			};
		}
		out.push_str(&text[copied..]);
		out
	}
}

/// A part of a replacement text.
#[derive(Debug, PartialEq, Eq)]
enum Piece<'a> {
	/// Copied as is.
	Literal(&'a str),
	/// A capture group's text.
	Group(usize),
}

/// Splits `replacement` into literals and group references the way
/// `QString::replace` reads it: a backslash and a digit 1–9 refer to that
/// group if it exists, and a second digit joins in when the two-digit
/// group exists too.
fn parse_replacement(replacement: &str, groups: usize) -> Vec<Piece<'_>> {
	let bytes = replacement.as_bytes();
	let digit = |i: usize| {
		bytes
			.get(i)
			.filter(|b| b.is_ascii_digit())
			.map(|b| usize::from(b - b'0'))
	};
	let mut pieces = Vec::new();
	let mut literal = 0;
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'\\'
			&& let Some(first) = digit(i + 1).filter(|&n| n > 0 && n <= groups)
		{
			let (group, len) = match digit(i + 2) {
				Some(second) if first * 10 + second <= groups => (first * 10 + second, 3),
				_ => (first, 2),
			};
			if literal < i {
				pieces.push(Piece::Literal(&replacement[literal..i]));
			}
			pieces.push(Piece::Group(group));
			i += len;
			literal = i;
		} else {
			i += 1;
		}
	}
	if literal < replacement.len() {
		pieces.push(Piece::Literal(&replacement[literal..]));
	}
	pieces
}

#[cfg(test)]
mod tests {
	use super::{Flags, Piece, Regex, parse_replacement};

	#[test]
	fn pcre_features_the_filter_menu_writes_compile_and_match() {
		let not_containing = Regex::new("^((?!foo).)*$").unwrap();
		assert!(not_containing.is_match("bar baz"));
		assert!(!not_containing.is_match("a foo b"));
		let backref = Regex::new(r"(\w)\1").unwrap();
		assert!(backref.is_match("hello"));
		assert!(!backref.is_match("helo"));
		assert!(Regex::new(r"(?<=a)b").unwrap().is_match("ab"));
		assert!(Regex::new(r"^\w+$").unwrap().is_match("Grüße"));
		assert!(Regex::new(r"\Qa.b\E").unwrap().is_match("xa.by"));
		assert!(!Regex::new(r"\Qa.b\E").unwrap().is_match("axb"));
		assert!(matches!(Regex::new("("), Err(crate::sqlite::Error::Parse(_))));
	}

	#[test]
	fn matching_searches_unless_anchored() {
		let anywhere = Regex::new("b+").unwrap();
		assert!(anywhere.is_match("abbc"));
		assert_eq!(anywhere.find("abbc"), Some(1..3));
		let whole = Regex::with_flags("b+", Flags { anchored: true, ..Flags::default() }).unwrap();
		assert!(!whole.is_match("abbc"));
		assert!(whole.is_match("bbb"));
		let alternation =
			Regex::with_flags("a|b", Flags { anchored: true, ..Flags::default() }).unwrap();
		assert!(!alternation.is_match("ab"));
		let caseless =
			Regex::with_flags("ABC", Flags { ignore_case: true, ..Flags::default() }).unwrap();
		assert!(caseless.is_match("xabcx"));
		assert!(!Regex::new("ABC").unwrap().is_match("abc"));
	}

	#[test]
	fn replacement_reads_qt_backreferences_and_keeps_dollars() {
		let re = Regex::new(r"(\w+)@(\w+)").unwrap();
		assert_eq!(re.replace_all("me@host, you@there", r"\2 at \1"), "host at me, there at you");
		assert_eq!(re.replace_all("me@host", "$1 costs $5"), "$1 costs $5");
		assert_eq!(re.replace_all("me@host", r"\3\0\\"), r"\3\0\\");
		let empty = Regex::new("a*").unwrap();
		assert_eq!(empty.replace_all("xay", "-"), "-x--y-");
		assert_eq!(Regex::new("é").unwrap().replace_all("aéb", "e"), "aeb");
		let optional = Regex::new("(a)|b").unwrap();
		assert_eq!(optional.replace_all("ab", r"[\1]"), "[a][]");
	}

	#[test]
	fn two_digit_references_need_that_many_groups() {
		assert_eq!(parse_replacement(r"\12", 1), vec![Piece::Group(1), Piece::Literal("2")]);
		assert_eq!(parse_replacement(r"\12", 12), vec![Piece::Group(12)]);
		assert_eq!(parse_replacement(r"x\9y", 2), vec![Piece::Literal(r"x\9y")]);
	}
}
