//! Spell checking through `NSSpellChecker`, the service every Cocoa text
//! view (and Chromium on macOS) uses.
//!
//! `AppKit`'s shared spell checker needs a stable thread identity, so one
//! lazily spawned thread uses it and every caller submits a job and blocks
//! on the reply. The main thread creates it ([`prepare`]), so the main
//! thread must run its dispatch queue (an `NSApplication`'s run loop does).
//! One process-wide spell-document tag serves every job, so words
//! [`ignore`]d are ignored by every later call. `NSString` indexes by UTF-16
//! code unit: callers convert the UTF-8 byte ranges of the public API on
//! their own thread, before and after the job.

use std::{
	ops::Range,
	panic::{AssertUnwindSafe, catch_unwind},
	sync::{LazyLock, OnceLock},
};

use dispatch2::DispatchQueue;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{NSArray, NSInteger, NSRange, NSString, NSTextCheckingType};
use aiden_thread::{Builder, Qos};

use super::Post as _;

/// A unit of work for the spelling thread; `None` when `AppKit` failed to
/// load.
type Job = Box<dyn FnOnce(Option<&Speller>) + Send>;

/// The spelling thread's queue (`None` if the thread could not be spawned).
static SPELLING_THREAD: LazyLock<Option<flume::Sender<Job>>> = LazyLock::new(|| {
	let (sender, receiver) = flume::unbounded::<Job>();
	Builder::new("aiden-spelling", Qos::User)
		.spawn(move || {
			let speller = Speller::load();
			for job in receiver {
				// A panicking job must not take the service down with it: its
				// caller sees a dropped reply, later callers keep working.
				if catch_unwind(AssertUnwindSafe(|| job(speller.as_ref()))).is_err() {
					tracing::error!("a spelling job panicked");
				}
			}
		})
		.inspect_err(|error| tracing::warn!(error = %error, "cannot spawn the spelling thread"))
		.ok()
		.map(|_| sender)
});

/// The process-wide spell-document tag, once [`prepare`] created the shared
/// checker (`None`: `AppKit` is unusable). Only the main thread sets it;
/// the spelling thread waits for it.
static PREPARED: OnceLock<Option<NSInteger>> = OnceLock::new();

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
	/// Initializes `AppKit` for use without `NSApplicationMain`; idempotent.
	fn NSApplicationLoad() -> bool;
}

/// Loads `AppKit` and creates the shared checker, once, on the main thread;
/// the spell-document tag, `None` if `AppKit` is unusable.
///
/// `-[NSSpellChecker init]` fills the Spelling panel's menu with the
/// installed spelling services, and inserting a menu item notifies
/// observers that run on the main queue. Created on the spelling thread
/// while the main thread waits on it (a context menu asking for guesses),
/// neither thread would ever move on again.
fn prepare(_main: MainThreadMarker) -> Option<NSInteger> {
	*PREPARED.get_or_init(|| {
		// SAFETY: `NSApplicationLoad` takes no arguments, runs on the main
		// thread here and is idempotent (a no-op when the app already runs
		// an `NSApplication`).
		if !unsafe { NSApplicationLoad() } {
			tracing::warn!("AppKit is unusable, spell checking is unavailable");
			return None;
		}
		NSSpellChecker::sharedSpellChecker().setAutomaticallyIdentifiesLanguages(true);
		Some(NSSpellChecker::uniqueSpellDocumentTag())
	})
}

/// The spelling thread's state.
struct Speller {
	/// `NSSpellChecker.sharedSpellChecker`.
	checker: Retained<NSSpellChecker>,
	/// The process-wide spell document: ignored words live in it.
	tag:     NSInteger,
}

impl Speller {
	/// The shared checker once the main thread created it ([`prepare`]),
	/// which it is asked to do first; `None` if `AppKit` is unusable. Runs
	/// once, on the spelling thread.
	fn load() -> Option<Self> {
		if PREPARED.get().is_none() {
			DispatchQueue::main().post(|| {
				if let Some(main) = MainThreadMarker::new() {
					prepare(main);
				}
			});
		}
		let tag = (*PREPARED.wait())?;
		Some(Self { checker: NSSpellChecker::sharedSpellChecker(), tag })
	}

	/// The checker's name for the BCP 47 `language` (`en-US` → `en_US`,
	/// else its primary language `en`), `None` when no dictionary serves it.
	fn language(&self, language: &str) -> Option<Retained<NSString>> {
		let available: Vec<String> = self
			.checker
			.availableLanguages()
			.iter()
			.map(|name| name.to_string())
			.collect();
		resolve_language(language, &available).map(NSString::from_str)
	}

	/// The dictionary for the word at `range`: `language` when given, else
	/// the one macOS identifies for the word (falling back to the checker's
	/// current language when identification is inconclusive).
	fn word_language(
		&self,
		text: &NSString,
		range: NSRange,
		language: Option<&str>,
	) -> Option<Retained<NSString>> {
		match language {
			Some(language) => self.language(language),
			None => Some(
				self
					.checker
					.languageForWordRange_inString_orthography(range, text, None)
					.unwrap_or_else(|| self.checker.language()),
			),
		}
	}

	/// Every misspelling in `text` as UTF-16 ranges, ascending.
	fn check(&self, text: &str, language: Option<&str>) -> Vec<NSRange> {
		let text = NSString::from_str(text);
		let length = text.length();
		let Some(language) = language else {
			// `checkString:…` honors `automaticallyIdentifiesLanguages`,
			// choosing the dictionary per detected run.
			// SAFETY: `options` and `orthography` are nil and `wordCount` is
			// null, which the method documents as valid.
			let results = unsafe {
				self
					.checker
					.checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
						&text,
						NSRange::new(0, length),
						NSTextCheckingType::Spelling.bits(),
						None,
						self.tag,
						None,
						std::ptr::null_mut(),
					)
			};
			// Automatic identification adds an orthography result spanning
			// the whole string: keep only spelling results.
			return results
				.iter()
				.filter(|result| result.resultType() == NSTextCheckingType::Spelling)
				.map(|result| result.range())
				.filter(|range| range.length > 0 && range.location < length)
				.collect();
		};
		let Some(language) = self.language(language) else {
			return Vec::new();
		};
		let mut ranges = Vec::new();
		let mut start = 0;
		while start < length {
			// SAFETY: `wordCount` is null, which the method documents as
			// valid; `start` is below the string's length, so it fits an
			// `NSInteger`.
			let range = unsafe {
				self
					.checker
					.checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
						&text,
						start as NSInteger,
						Some(&*language),
						false,
						self.tag,
						std::ptr::null_mut(),
					)
			};
			// No more misspellings: `NSNotFound` (beyond any length) or empty.
			if range.length == 0 || range.location >= length || range.end() <= start {
				break;
			}
			start = range.end();
			ranges.push(range);
		}
		ranges
	}
}

/// Runs `work` on the spelling thread and waits for its answer; `None`
/// when `AppKit` or the thread is unavailable, or `work` panicked.
fn run<T: Send + 'static>(work: impl FnOnce(&Speller) -> T + Send + 'static) -> Option<T> {
	// The spelling thread waits for the main thread to create the checker:
	// a main thread about to wait on the spelling thread creates it first.
	if let Some(main) = MainThreadMarker::new() {
		prepare(main)?;
	}
	let sender = SPELLING_THREAD.as_ref()?;
	let (reply, answer) = flume::bounded(1);
	sender
		.send(Box::new(move |speller| {
			let _ = reply.send(speller.map(work));
		}))
		.ok()?;
	answer.recv().ok().flatten()
}

/// The checker's language name for the BCP 47 tag `requested` among
/// `available` (`NSSpellChecker` names: `en`, `en_GB`, `pt_BR`): the exact
/// name, else the primary language, else any regional variant of it.
fn resolve_language<'a>(requested: &str, available: &'a [String]) -> Option<&'a str> {
	let wanted = requested.replace('-', "_");
	let primary = wanted.split('_').next().unwrap_or_default();
	let find = |matches: &dyn Fn(&str) -> bool| {
		available
			.iter()
			.map(String::as_str)
			.find(|name| matches(name))
	};
	find(&|name| name.eq_ignore_ascii_case(&wanted))
		.or_else(|| find(&|name| name.eq_ignore_ascii_case(primary)))
		.or_else(|| {
			find(&|name| {
				name
					.split_once('_')
					.is_some_and(|(language, _)| language.eq_ignore_ascii_case(primary))
			})
		})
}

/// UTF-16 offset of the byte offset `byte` in `text` (rounded down to a
/// character boundary, clamped to the end); the inverse of
/// [`utf16_to_byte`](crate::input::utf16_to_byte).
fn byte_to_utf16(text: &str, byte: usize) -> usize {
	text[..text.floor_char_boundary(byte)]
		.encode_utf16()
		.count()
}

/// The UTF-16 range of the byte range `word` in `text`.
fn utf16_range(text: &str, word: &Range<usize>) -> NSRange {
	let start = text.floor_char_boundary(word.start);
	let end = text.floor_char_boundary(word.end).max(start);
	NSRange::new(byte_to_utf16(text, start), text[start..end].encode_utf16().count())
}

/// Maps UTF-16 offsets into `text` to byte offsets in one forward pass over
/// ascending queries (a query behind the cursor restarts it). Offsets
/// inside a character round up to its end, as
/// [`utf16_to_byte`](crate::input::utf16_to_byte) does.
struct Utf16Cursor<'a> {
	/// The text indexed.
	text: &'a str,
	/// A character boundary of `text`.
	byte: usize,
	/// The UTF-16 offset of `byte`.
	unit: usize,
}

impl<'a> Utf16Cursor<'a> {
	/// A cursor at the start of `text`.
	const fn new(text: &'a str) -> Self {
		Self { text, byte: 0, unit: 0 }
	}

	/// The byte offset of the UTF-16 offset `unit` (clamped to the end).
	fn byte(&mut self, unit: usize) -> usize {
		if unit < self.unit {
			(self.byte, self.unit) = (0, 0);
		}
		for ch in self.text[self.byte..].chars() {
			if self.unit >= unit {
				break;
			}
			self.byte += ch.len_utf8();
			self.unit += ch.len_utf16();
		}
		self.byte
	}
}

/// Byte ranges of the UTF-16 `ranges` into `text`.
fn byte_ranges(text: &str, ranges: &[NSRange]) -> Vec<Range<usize>> {
	let mut cursor = Utf16Cursor::new(text);
	ranges
		.iter()
		.map(|range| cursor.byte(range.location)..cursor.byte(range.end()))
		.collect()
}

/// The strings of an optional `NSArray`.
fn strings(values: Option<Retained<NSArray<NSString>>>) -> Vec<String> {
	values.map_or_default(|values| values.iter().map(|value| value.to_string()).collect())
}

/// `true`: `NSSpellChecker` is part of every macOS.
#[expect(
	clippy::missing_const_for_fn,
	reason = "same signature as the other hosts, which the front end calls without `const`"
)]
pub fn available() -> bool {
	true
}

/// The languages with a dictionary installed, as BCP 47 tags.
pub fn languages() -> Vec<String> {
	run(|speller| {
		speller
			.checker
			.availableLanguages()
			.iter()
			.map(|name| name.to_string().replace('_', "-"))
			.collect()
	})
	.unwrap_or_default()
}

/// The misspelled words of `text` in `language` (`None`: identified per
/// run of text).
pub fn check(text: &str, language: Option<&str>) -> Vec<Range<usize>> {
	if text.is_empty() {
		return Vec::new();
	}
	let _span = tracing::trace_span!("spellcheck", bytes = text.len()).entered();
	let owned = text.to_owned();
	let language = language.map(str::to_owned);
	run(move |speller| speller.check(&owned, language.as_deref()))
		.map_or_default(|ranges| byte_ranges(text, &ranges))
}

/// Replacement guesses for the word at `word` in `text`, best first.
pub fn guesses(text: &str, word: Range<usize>, language: Option<&str>) -> Vec<String> {
	let range = utf16_range(text, &word);
	let owned = text.to_owned();
	let language = language.map(str::to_owned);
	run(move |speller| {
		let text = NSString::from_str(&owned);
		let Some(language) = speller.word_language(&text, range, language.as_deref()) else {
			return Vec::new();
		};
		strings(
			speller
				.checker
				.guessesForWordRange_inString_language_inSpellDocumentWithTag(
					range,
					&text,
					Some(&*language),
					speller.tag,
				),
		)
	})
	.unwrap_or_default()
}

/// The autocorrection macOS would apply to the word at `word`, if it is
/// confident.
pub fn correction(text: &str, word: Range<usize>, language: Option<&str>) -> Option<String> {
	let range = utf16_range(text, &word);
	let owned = text.to_owned();
	let language = language.map(str::to_owned);
	run(move |speller| {
		let text = NSString::from_str(&owned);
		let language = speller.word_language(&text, range, language.as_deref())?;
		speller
			.checker
			.correctionForWordRange_inString_language_inSpellDocumentWithTag(
				range,
				&text,
				&language,
				speller.tag,
			)
			.map(|correction| correction.to_string())
	})
	.flatten()
}

/// Dictionary completions of the partial word at `word`, best first.
pub fn completions(text: &str, word: Range<usize>, language: Option<&str>) -> Vec<String> {
	let range = utf16_range(text, &word);
	let owned = text.to_owned();
	let language = language.map(str::to_owned);
	run(move |speller| {
		let text = NSString::from_str(&owned);
		let Some(language) = speller.word_language(&text, range, language.as_deref()) else {
			return Vec::new();
		};
		strings(
			speller
				.checker
				.completionsForPartialWordRange_inString_language_inSpellDocumentWithTag(
					range,
					&text,
					Some(&*language),
					speller.tag,
				),
		)
	})
	.unwrap_or_default()
}

/// Adds `word` to the user's dictionary (`learnWord:`).
pub fn learn(word: &str) {
	let word = word.to_owned();
	run(move |speller| speller.checker.learnWord(&NSString::from_str(&word)));
}

/// Removes `word` from the user's dictionary (`unlearnWord:`).
pub fn unlearn(word: &str) {
	let word = word.to_owned();
	run(move |speller| speller.checker.unlearnWord(&NSString::from_str(&word)));
}

/// Ignores `word` in the process-wide spell document until exit.
pub fn ignore(word: &str) {
	let word = word.to_owned();
	run(move |speller| {
		speller
			.checker
			.ignoreWord_inSpellDocumentWithTag(&NSString::from_str(&word), speller.tag);
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::input::utf16_to_byte;

	/// Text mixing ASCII, two-byte, three-byte and surrogate-pair characters.
	const MIXED: &str = "é a😀b 日本 x👍🏽y";

	#[test]
	fn bytes_map_to_utf16_offsets() {
		let text = "aé😀b";
		assert_eq!(byte_to_utf16(text, 0), 0);
		assert_eq!(byte_to_utf16(text, 1), 1);
		assert_eq!(byte_to_utf16(text, 3), 2);
		assert_eq!(byte_to_utf16(text, 7), 4, "the surrogate pair counts two units");
		assert_eq!(byte_to_utf16(text, 5), 2, "inside a character rounds down");
		assert_eq!(byte_to_utf16(text, 99), 5, "past the end clamps");
	}

	#[test]
	fn byte_ranges_round_trip_through_utf16() {
		let words: Vec<Range<usize>> = MIXED
			.split(' ')
			.scan(0, |start, word| {
				let range = *start..*start + word.len();
				*start = range.end + 1;
				Some(range)
			})
			.collect();
		let utf16: Vec<NSRange> = words.iter().map(|word| utf16_range(MIXED, word)).collect();
		assert_eq!(utf16[1], NSRange::new(2, 4), "a, the surrogate pair and b");
		assert_eq!(utf16[2], NSRange::new(7, 2), "one unit per CJK character");
		assert_eq!(byte_ranges(MIXED, &utf16), words);
	}

	#[test]
	fn cursor_agrees_with_utf16_to_byte() {
		let units = MIXED.encode_utf16().count();
		let mut cursor = Utf16Cursor::new(MIXED);
		// Ascending, then a query behind the cursor, then past the end.
		for unit in (0..=units + 2).chain([3, 1, units + 5]) {
			assert_eq!(cursor.byte(unit), utf16_to_byte(MIXED, unit), "unit {unit}");
		}
	}

	#[test]
	fn byte_ranges_inside_a_surrogate_pair_widen_to_the_character() {
		let text = "a😀b";
		assert_eq!(byte_ranges(text, &[NSRange::new(1, 1), NSRange::new(2, 1)]), [1..5, 5..5]);
	}

	#[test]
	fn languages_resolve_to_the_closest_dictionary() {
		let available = ["en", "en_GB", "pt_BR", "de"].map(String::from);
		assert_eq!(resolve_language("en-GB", &available), Some("en_GB"));
		assert_eq!(resolve_language("en-US", &available), Some("en"), "primary language");
		assert_eq!(resolve_language("pt", &available), Some("pt_BR"), "any regional variant");
		assert_eq!(resolve_language("PT-br", &available), Some("pt_BR"), "case-insensitive");
		assert_eq!(resolve_language("fr", &available), None);
	}
}
