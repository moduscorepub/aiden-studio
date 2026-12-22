//! Directive lines: `:::name Title` openers and `:::` closers, the fences of
//! the rich blocks (callouts, folds, tab and column groups).
//!
//! An opener is three or more colons, optional spaces or tabs, then a name
//! of the vocabulary ([`Name`], matched ASCII case-insensitively, aliases
//! included) ending at the line end, whitespace or `[`; the rest of the
//! line, trimmed, is the title (brackets of the `:::tip[Title]` form
//! stripped). A closer is three or more colons and nothing but trailing
//! whitespace. The block machine decides which open directive a closer
//! closes; callers check the line's indentation (0–3 columns).

use crate::CalloutKind;

/// What a directive's name opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
	/// A callout of this kind.
	Callout(CalloutKind),
	/// `details` / `fold`.
	Details,
	/// `tabs`.
	Tabs,
	/// `tab`.
	Tab,
	/// `columns`.
	Columns,
	/// `column`.
	Column,
	/// `steps` / `timeline`.
	Steps,
	/// `stats` / `metrics`.
	Stats,
	/// `tree`.
	Tree,
	/// `cards` / `grid`.
	Cards,
	/// `card`.
	Card,
}

impl Name {
	/// The vocabulary entry for `name`, ASCII case-insensitively.
	fn from_name(name: &str) -> Option<Self> {
		const NAMES: [(&str, Name); 14] = [
			("details", Name::Details),
			("fold", Name::Details),
			("tabs", Name::Tabs),
			("tab", Name::Tab),
			("columns", Name::Columns),
			("column", Name::Column),
			("steps", Name::Steps),
			("timeline", Name::Steps),
			("stats", Name::Stats),
			("metrics", Name::Stats),
			("tree", Name::Tree),
			("cards", Name::Cards),
			("grid", Name::Cards),
			("card", Name::Card),
		];
		NAMES
			.into_iter()
			.find(|(n, _)| name.eq_ignore_ascii_case(n))
			.map(|(_, kind)| kind)
			.or_else(|| CalloutKind::from_name(name).map(Self::Callout))
	}
}

/// An opener line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opener<'a> {
	/// Its colons.
	pub colons: usize,
	/// What it opens.
	pub name:   Name,
	/// Its title (a slice of the line; empty when none).
	pub title:  &'a str,
}

/// The run of colons `rest` starts with, when three or more.
fn colons(rest: &str) -> Option<usize> {
	let n = rest.bytes().take_while(|&b| b == b':').count();
	(n >= 3).then_some(n)
}

/// The opener `rest` (a line from its first non-space) is.
pub fn opener(rest: &str) -> Option<Opener<'_>> {
	let colons = colons(rest)?;
	let after = rest[colons..].trim_start_matches([' ', '\t']);
	let b = after.as_bytes();
	if !b.first()?.is_ascii_alphabetic() {
		return None;
	}
	let len = b
		.iter()
		.take_while(|&&c| c.is_ascii_alphanumeric() || c == b'-')
		.count();
	if !matches!(b.get(len), None | Some(b' ' | b'\t' | b'[')) {
		return None;
	}
	let name = Name::from_name(&after[..len])?;
	let mut title = after[len..].trim_matches([' ', '\t']);
	if let Some(inner) = title.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
		title = inner.trim_matches([' ', '\t']);
	}
	Some(Opener { colons, name, title })
}

/// The colons of the closer `rest` (a line from its first non-space) is.
pub fn closer(rest: &str) -> Option<usize> {
	let colons = colons(rest)?;
	rest[colons..]
		.bytes()
		.all(|b| b == b' ' || b == b'\t')
		.then_some(colons)
}

/// The index of the directive a closer of `m` colons closes among `open`
/// (the open directives' colons, outermost first): the innermost opened
/// with exactly `m`, else the innermost opened with fewer.
pub fn target(
	open: impl DoubleEndedIterator<Item = (usize, usize)> + Clone,
	m: usize,
) -> Option<usize> {
	open
		.clone()
		.rev()
		.find(|&(_, n)| n == m)
		.or_else(|| open.rev().find(|&(_, n)| n < m))
		.map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
	use super::{Name, Opener, closer, opener, target};
	use crate::CalloutKind;

	#[test]
	fn openers_read_names_aliases_and_titles() {
		let open = |colons, name, title| Some(Opener { colons, name, title });
		assert_eq!(opener(":::note"), open(3, Name::Callout(CalloutKind::Note), ""));
		assert_eq!(
			opener("::: Warning  Breaking change "),
			open(3, Name::Callout(CalloutKind::Warning), "Breaking change")
		);
		assert_eq!(opener(":::tip[Use this]"), open(3, Name::Callout(CalloutKind::Tip), "Use this"));
		assert_eq!(opener("::::TABS"), open(4, Name::Tabs, ""));
		assert_eq!(opener(":::danger"), open(3, Name::Callout(CalloutKind::Caution), ""));
		assert_eq!(opener(":::fold More"), open(3, Name::Details, "More"));
		assert_eq!(opener(":::timeline"), open(3, Name::Steps, ""));
		assert_eq!(opener(":::metrics"), open(3, Name::Stats, ""));
		assert_eq!(opener(":::grid"), open(3, Name::Cards, ""));
		assert_eq!(opener(":::card A"), open(3, Name::Card, "A"));
		assert_eq!(opener(":::tip[]"), open(3, Name::Callout(CalloutKind::Tip), ""));
		// Unknown names, names running into other characters, two colons.
		assert_eq!(opener(":::spoiler"), None);
		assert_eq!(opener(":::note:"), None);
		assert_eq!(opener("::note"), None);
		assert_eq!(opener(":::"), None);
		assert_eq!(opener(":::1note"), None);
	}

	#[test]
	fn closers_are_colons_alone() {
		assert_eq!(closer(":::"), Some(3));
		assert_eq!(closer("::::  \t"), Some(4));
		assert_eq!(closer("::: x"), None);
		assert_eq!(closer("::"), None);
	}

	#[test]
	fn closers_take_the_innermost_exact_count_then_the_innermost_fewer() {
		let open = [(0, 4), (1, 3), (2, 3)];
		assert_eq!(target(open.into_iter(), 3), Some(2));
		assert_eq!(target(open.into_iter(), 4), Some(0));
		assert_eq!(target(open.into_iter(), 5), Some(2));
		assert_eq!(target([(0, 4)].into_iter(), 3), None);
	}
}
