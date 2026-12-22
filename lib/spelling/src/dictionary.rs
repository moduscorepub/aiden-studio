//! [`Dictionary`]: the deterministic checker the `spelling` word installs.

use std::{collections::BTreeMap, ops::Range};

use parking_lot::Mutex;
use aiden_ui::SpellChecker;

/// Whether `c` belongs to a word (apostrophes join contractions).
fn is_word_char(c: char) -> bool {
	c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}')
}

/// The words of `text` as byte ranges: runs of word characters.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
	let mut start = None;
	text
		.char_indices()
		.chain([(text.len(), ' ')])
		.filter_map(move |(i, c)| match (is_word_char(c), start) {
			(true, None) => {
				start = Some(i);
				None
			},
			(false, Some(s)) => {
				start = None;
				Some(s..i)
			},
			_ => None,
		})
}

/// The deterministic checker of headless sessions (and of live windows
/// driven by the `spelling` word): exactly the words it lists are
/// misspelled (case-insensitively), each with its listed guesses; learning
/// or ignoring a word takes it off the list.
#[derive(Debug, Default)]
pub struct Dictionary {
	/// Misspelled words (lowercase) and their guesses.
	words: Mutex<BTreeMap<String, Vec<String>>>,
}

impl Dictionary {
	/// A dictionary marking the `spelling` word's entries: `WORD` or
	/// `WORD=GUESS,GUESS`.
	pub(crate) fn of(entries: &[String]) -> Self {
		let words = entries
			.iter()
			.map(|entry| {
				let (word, guesses) = entry.split_once('=').unwrap_or((entry, ""));
				let guesses = guesses
					.split(',')
					.filter(|g| !g.is_empty())
					.map(str::to_owned)
					.collect();
				(word.to_lowercase(), guesses)
			})
			.collect();
		Self { words: Mutex::new(words) }
	}

	/// Takes `word` off the list.
	fn forget(&self, word: &str) {
		self.words.lock().remove(&word.to_lowercase());
	}
}

impl SpellChecker for Dictionary {
	fn check(&self, text: &str) -> Vec<Range<usize>> {
		let listed = self.words.lock();
		if listed.is_empty() {
			return Vec::new();
		}
		words(text)
			.filter(|r| listed.contains_key(&text[r.clone()].to_lowercase()))
			.collect()
	}

	fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
		text
			.get(word)
			.and_then(|w| self.words.lock().get(&w.to_lowercase()).cloned())
			.unwrap_or_default()
	}

	fn learn(&self, word: &str) {
		self.forget(word);
	}

	fn ignore(&self, word: &str) {
		self.forget(word);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dictionary_marks_listed_words_with_their_guesses_until_learned() {
		let dictionary = Dictionary::of(&["helo=hello,halo".to_owned(), "wrld".to_owned()]);
		let text = "Helo, wrld! don't helo-world";
		let marked: Vec<&str> = dictionary
			.check(text)
			.into_iter()
			.map(|r| &text[r])
			.collect();
		assert_eq!(marked, ["Helo", "wrld", "helo"]);
		assert_eq!(dictionary.guesses(text, 0..4), ["hello", "halo"]);
		assert!(dictionary.guesses(text, 6..10).is_empty());
		dictionary.learn("HELO");
		let wrld = 6..10;
		assert_eq!(dictionary.check(text), [wrld]);
	}
}
