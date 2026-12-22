//! Spell checking in the browser: unavailable. The app draws its text into a
//! canvas, and browsers only spell-check their own editable elements (with no
//! API to query the checker), so every function reports nothing.
#![expect(
	clippy::missing_const_for_fn,
	reason = "same signatures as the native hosts, which the front end calls without `const`"
)]

use std::ops::Range;

/// Always `false`: the page has no spell checker the app can query.
pub fn available() -> bool {
	false
}

/// No languages.
pub fn languages() -> Vec<String> {
	Vec::new()
}

/// No misspellings.
pub fn check(_text: &str, _language: Option<&str>) -> Vec<Range<usize>> {
	Vec::new()
}

/// No guesses.
pub fn guesses(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Vec<String> {
	Vec::new()
}

/// No correction.
pub fn correction(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Option<String> {
	None
}

/// No completions.
pub fn completions(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Vec<String> {
	Vec::new()
}

/// No-op.
pub fn learn(_word: &str) {}

/// No-op.
pub fn unlearn(_word: &str) {}

/// No-op.
pub fn ignore(_word: &str) {}
