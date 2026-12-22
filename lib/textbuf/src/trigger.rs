//! Pure caret-completion trigger matching on UTF-8 text.

use std::ops::Range;

/// The boundary required immediately before a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
	/// At the beginning of a line.
	Line,
	/// At a non-alphanumeric boundary other than underscore.
	Word,
	/// At the beginning of text or after an ASCII space or embedded atom.
	Space,
	/// At the beginning of text or after any whitespace.
	Token,
	/// At any position.
	Anywhere,
}

/// A matching trigger and query, with a byte range relative to the supplied
/// text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match<'a> {
	/// The trigger and query range, ending at the caret.
	pub range: Range<usize>,
	/// The query between the trigger and caret.
	pub query: &'a str,
}

/// Finds the closest occurrence whose query contains no whitespace.
///
/// `preceding` is the character immediately before this text fragment, so
/// boundaries are correct even when adjacent text resides in another node.
/// Invalid caret offsets and empty triggers never match.
pub fn find<'a>(
	text: &'a str,
	caret: usize,
	trigger: &str,
	start: Start,
	preceding: Option<char>,
) -> Option<Match<'a>> {
	if trigger.is_empty() {
		return None;
	}
	let before = text.get(..caret)?;
	for (at, _) in before.rmatch_indices(trigger) {
		let prior = before[..at].chars().next_back().or(preceding);
		let allowed = match start {
			Start::Line => prior.is_none_or(|c| c == '\n' || c == '\r'),
			Start::Word => prior.is_none_or(|c| !c.is_alphanumeric() && c != '_'),
			Start::Space => prior.is_none_or(|c| c == ' ' || c == '\0'),
			Start::Token => prior.is_none_or(char::is_whitespace),
			Start::Anywhere => true,
		};
		let query = &before[at + trigger.len()..];
		if allowed && !query.chars().any(char::is_whitespace) {
			return Some(Match { range: at..caret, query });
		}
	}
	None
}

#[cfg(test)]
mod tests {
	use super::{Start, find};

	#[test]
	fn boundaries_and_fragments() {
		assert!(find("@x", 2, "@", Start::Space, Some('a')).is_none());
		assert!(find("@x", 2, "@", Start::Space, Some(' ')).is_some());
		assert!(find("é @日本", "é @日本".len(), "@", Start::Token, None).is_some());
		assert!(find("/one two", 8, "/", Start::Line, None).is_none());
		assert_eq!(find("x::abc", 6, ":", Start::Anywhere, None).unwrap().range, 2..6);
		assert!(find("é", 1, "é", Start::Anywhere, None).is_none());
	}
}
