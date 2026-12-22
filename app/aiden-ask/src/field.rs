//! The dock's one-line field: its text and caret, edited from keys (the
//! program owns a TSP field's text model).

use aiden_sdk::Key;

/// The field's text and caret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
	/// The text.
	pub text: String,
	/// The caret, in chars.
	caret:    usize,
}

/// What a key did to the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
	/// The text or the caret changed.
	Changed,
	/// Nothing: the key is not an editing key.
	Ignored,
}

impl Field {
	/// The caret in UTF-16 units, as the `cursor` prop takes it.
	pub fn cursor(&self) -> usize {
		self
			.text
			.chars()
			.take(self.caret)
			.map(char::len_utf16)
			.sum()
	}

	/// Takes the text, emptying the field.
	pub fn take(&mut self) -> String {
		self.caret = 0;
		std::mem::take(&mut self.text)
	}

	/// Applies an editing key: typing, paste, deletion, caret moves (Emacs
	/// bindings included).
	pub fn key(&mut self, key: &Key) -> Edit {
		let len = self.text.chars().count();
		let word = key.alt || key.ctrl;
		match key.name.as_str() {
			"paste" => self.insert(
				&key
					.text
					.as_deref()
					.unwrap_or_default()
					.replace(['\r', '\n'], " "),
			),
			"backspace" if word => self.delete(self.word_back()..self.caret),
			"backspace" => self.delete(self.caret.saturating_sub(1)..self.caret),
			"delete" => self.delete(self.caret..(self.caret + 1).min(len)),
			"left" if word => self.caret = self.word_back(),
			"left" => self.caret = self.caret.saturating_sub(1),
			"right" => self.caret = (self.caret + 1).min(len),
			"home" => self.caret = 0,
			"end" => self.caret = len,
			"a" if key.ctrl => self.caret = 0,
			"e" if key.ctrl => self.caret = len,
			"u" if key.ctrl => self.delete(0..self.caret),
			"k" if key.ctrl => self.delete(self.caret..len),
			"w" if key.ctrl => self.delete(self.word_back()..self.caret),
			_ if key.ctrl || key.meta => return Edit::Ignored,
			_ => match key.typed() {
				Some(text) => self.insert(text),
				None => return Edit::Ignored,
			},
		}
		Edit::Changed
	}

	/// The byte offset of char `at`.
	fn byte(&self, at: usize) -> usize {
		self
			.text
			.char_indices()
			.nth(at)
			.map_or(self.text.len(), |(i, _)| i)
	}

	/// Inserts `text` at the caret.
	fn insert(&mut self, text: &str) {
		let at = self.byte(self.caret);
		self.text.insert_str(at, text);
		self.caret += text.chars().count();
	}

	/// Deletes chars `range`, leaving the caret at its start.
	fn delete(&mut self, range: std::ops::Range<usize>) {
		let (from, to) = (self.byte(range.start), self.byte(range.end));
		self.text.replace_range(from..to, "");
		self.caret = range.start;
	}

	/// The char where the word before the caret starts.
	fn word_back(&self) -> usize {
		let before: Vec<char> = self.text.chars().take(self.caret).collect();
		let mut at = before.len();
		while at > 0 && before[at - 1].is_whitespace() {
			at -= 1;
		}
		while at > 0 && !before[at - 1].is_whitespace() {
			at -= 1;
		}
		at
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn typed(field: &mut Field, text: &str) {
		for ch in text.chars() {
			let key = Key { text: Some(ch.to_string()), ..Key::named(ch.to_string()) };
			field.key(&key);
		}
	}

	#[test]
	fn edits_by_char_and_word_and_reports_utf16_carets() {
		let mut field = Field::default();
		typed(&mut field, "only 😀 rs");
		assert_eq!(field.cursor(), 10);
		field.key(&Key { ctrl: true, ..Key::named("w") });
		assert_eq!(field.text, "only 😀 ");
		field.key(&Key::named("backspace"));
		field.key(&Key::named("backspace"));
		assert_eq!(field.text, "only ");
		field.key(&Key::named("home"));
		typed(&mut field, "≫");
		assert_eq!((field.text.as_str(), field.cursor()), ("≫only ", 1));
		assert_eq!(field.key(&Key { ctrl: true, ..Key::named("r") }), Edit::Ignored);
		assert_eq!(field.take(), "≫only ");
		assert_eq!(field.cursor(), 0);
	}
}
