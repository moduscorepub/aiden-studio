//! Spell checking on Linux: the host drives no spelling service (Hunspell
//! and Enchant are libraries each toolkit links itself), so
//! [`available`] is `false` and every call returns nothing.

use std::ops::Range;

/// Always `false`.
pub const fn available() -> bool {
	false
}

/// None.
pub const fn languages() -> Vec<String> {
	Vec::new()
}

/// Nothing is reported misspelled.
pub const fn check(_text: &str, _language: Option<&str>) -> Vec<Range<usize>> {
	Vec::new()
}

/// No guesses.
pub const fn guesses(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Vec<String> {
	Vec::new()
}

/// No corrections.
pub const fn correction(
	_text: &str,
	_word: Range<usize>,
	_language: Option<&str>,
) -> Option<String> {
	None
}

/// No completions.
pub const fn completions(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Vec<String> {
	Vec::new()
}

/// No-op.
pub const fn learn(_word: &str) {}

/// No-op.
pub const fn unlearn(_word: &str) {}

/// No-op.
pub const fn ignore(_word: &str) {}
