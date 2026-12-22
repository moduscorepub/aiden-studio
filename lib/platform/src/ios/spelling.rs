//! Spell checking with `UITextChecker`, on the main thread (UIKit's): calls
//! from other threads wait for it. The checker offers misspellings,
//! guesses, completions and the user dictionary; it makes no
//! autocorrection, so [`correction`] finds none.

use std::{cell::OnceCell, ops::Range};

use dispatch2::run_on_main;
use objc2::{
	msg_send,
	rc::Retained,
	runtime::{AnyClass, AnyObject, Bool},
};
use objc2_foundation::{NSArray, NSRange, NSString};

use crate::input::utf16_to_byte;

/// `NSNotFound`.
const NOT_FOUND: usize = isize::MAX as usize;

thread_local! {
	/// The main thread's checker (its ignored words live in it).
	static CHECKER: OnceCell<Retained<AnyObject>> = const { OnceCell::new() };
}

/// The `UITextChecker` class.
fn class() -> &'static AnyClass {
	AnyClass::get(c"UITextChecker").expect("UIKit defines UITextChecker")
}

/// Runs `f` with the checker on the main thread.
fn with_checker<R: Send>(f: impl FnOnce(&AnyObject) -> R + Send) -> R {
	run_on_main(|_| {
		CHECKER.with(|cell| {
			let checker = cell.get_or_init(|| {
				// SAFETY: `new` makes a checker.
				unsafe { msg_send![class(), new] }
			});
			f(checker)
		})
	})
}

/// The checker's language names (`en_US`).
fn names() -> Vec<String> {
	run_on_main(|_| {
		// SAFETY: `availableLanguages` returns the checker's language names.
		let names: Retained<NSArray<NSString>> = unsafe { msg_send![class(), availableLanguages] };
		names.iter().map(|name| name.to_string()).collect()
	})
}

/// The checker's name for BCP 47 tag `requested` (exact, else the same
/// language in any region), or its first language.
fn language(requested: Option<&str>) -> String {
	let available = names();
	let wanted = requested.map(|tag| tag.replace('-', "_"));
	wanted
		.as_deref()
		.and_then(|wanted| {
			let primary = wanted.split('_').next().unwrap_or_default();
			available
				.iter()
				.find(|name| name.eq_ignore_ascii_case(wanted))
				.or_else(|| {
					available.iter().find(|name| {
						name
							.split('_')
							.next()
							.is_some_and(|l| l.eq_ignore_ascii_case(primary))
					})
				})
		})
		.or_else(|| available.first())
		.cloned()
		.unwrap_or_else(|| String::from("en_US"))
}

/// The UTF-16 range of byte range `word` in `text`.
fn utf16_range(text: &str, word: &Range<usize>) -> NSRange {
	let start = text.floor_char_boundary(word.start);
	let end = text.floor_char_boundary(word.end).max(start);
	let location = text[..start].encode_utf16().count();
	NSRange::new(location, text[start..end].encode_utf16().count())
}

/// The strings of an optional array.
fn strings(values: Option<Retained<NSArray<NSString>>>) -> Vec<String> {
	values.map_or_default(|values| values.iter().map(|v| v.to_string()).collect())
}

/// `true`: every iOS has the checker.
#[expect(
	clippy::missing_const_for_fn,
	reason = "same signature as the other hosts, which the front end calls without `const`"
)]
pub fn available() -> bool {
	true
}

/// The languages with a dictionary, as BCP 47 tags.
pub fn languages() -> Vec<String> {
	names()
		.into_iter()
		.map(|name| name.replace('_', "-"))
		.collect()
}

/// The misspelled words of `text` in `language` (`None`: the first
/// language the checker has).
pub fn check(text: &str, language: Option<&str>) -> Vec<Range<usize>> {
	if text.is_empty() {
		return Vec::new();
	}
	let (owned, language) = (text.to_owned(), self::language(language));
	let ranges: Vec<(usize, usize)> = with_checker(move |checker| {
		let string = NSString::from_str(&owned);
		let lang = NSString::from_str(&language);
		let len = owned.encode_utf16().count();
		let mut found = Vec::new();
		let mut at = 0;
		while at < len {
			// SAFETY: `rangeOfMisspelledWordInString:range:startingAt:wrap:
			// language:` takes the string, a range inside it, a start offset,
			// whether to wrap and a language name.
			let range: NSRange = unsafe {
				msg_send![
					checker,
					rangeOfMisspelledWordInString: &*string,
					range: NSRange::new(0, len),
					startingAt: at as isize,
					wrap: Bool::NO,
					language: &*lang
				]
			};
			if range.location == NOT_FOUND || range.length == 0 {
				break;
			}
			found.push((range.location, range.location + range.length));
			at = range.location + range.length;
		}
		found
	});
	ranges
		.into_iter()
		.map(|(start, end)| utf16_to_byte(text, start)..utf16_to_byte(text, end))
		.collect()
}

/// Replacements for the misspelled word at `word` in `text`, best first.
pub fn guesses(text: &str, word: Range<usize>, language: Option<&str>) -> Vec<String> {
	let range = utf16_range(text, &word);
	let (owned, language) = (text.to_owned(), self::language(language));
	with_checker(move |checker| {
		// SAFETY: `guessesForWordRange:inString:language:` takes a range in the
		// string and a language name; it returns strings or nil.
		let guesses: Option<Retained<NSArray<NSString>>> = unsafe {
			msg_send![
				checker,
				guessesForWordRange: range,
				inString: &*NSString::from_str(&owned),
				language: &*NSString::from_str(&language)
			]
		};
		strings(guesses)
	})
}

/// Always `None`: `UITextChecker` makes no autocorrection.
#[expect(
	clippy::missing_const_for_fn,
	clippy::needless_pass_by_value,
	reason = "same signature as the other hosts"
)]
pub fn correction(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Option<String> {
	None
}

/// Completions of the partial word at `word`, best first.
pub fn completions(text: &str, word: Range<usize>, language: Option<&str>) -> Vec<String> {
	let range = utf16_range(text, &word);
	let (owned, language) = (text.to_owned(), self::language(language));
	with_checker(move |checker| {
		// SAFETY: `completionsForPartialWordRange:inString:language:` takes a
		// range in the string and a language name; it returns strings or nil.
		let completions: Option<Retained<NSArray<NSString>>> = unsafe {
			msg_send![
				checker,
				completionsForPartialWordRange: range,
				inString: &*NSString::from_str(&owned),
				language: &*NSString::from_str(&language)
			]
		};
		strings(completions)
	})
}

/// Adds `word` to the user's dictionary.
pub fn learn(word: &str) {
	let word = word.to_owned();
	run_on_main(move |_| {
		// SAFETY: `learnWord:` takes a string.
		let _: () = unsafe { msg_send![class(), learnWord: &*NSString::from_str(&word)] };
	});
}

/// Removes `word` from the user's dictionary.
pub fn unlearn(word: &str) {
	let word = word.to_owned();
	run_on_main(move |_| {
		// SAFETY: `unlearnWord:` takes a string.
		let _: () = unsafe { msg_send![class(), unlearnWord: &*NSString::from_str(&word)] };
	});
}

/// Stops reporting `word` as misspelled in this process.
pub fn ignore(word: &str) {
	let word = word.to_owned();
	with_checker(move |checker| {
		// SAFETY: `ignoreWord:` takes a string.
		let _: () = unsafe { msg_send![checker, ignoreWord: &*NSString::from_str(&word)] };
	});
}
