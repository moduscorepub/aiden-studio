//! The system spell checker behind [`crate::spelling`]: `ISpellChecker`
//! (Windows 8+), the service Chromium's Windows spellcheck uses.
//!
//! Every call runs on one dedicated thread in the multithreaded apartment
//! that owns the `ISpellCheckerFactory` and one checker per language
//! (created on first use); callers send it jobs and block for the reply.
//! Text crosses as UTF-16 (the service's unit) and its offsets come back
//! as UTF-8 byte ranges. Learning adds to (and unlearning removes from) the
//! user dictionaries of the preferred language and every language checked
//! so far; ignored words apply to every checker for the process lifetime.

use std::{collections::HashMap, iter, ops::Range, sync::LazyLock};

use aiden_thread::{Builder, Qos};
use windows::{
	Win32::{
		Foundation::S_OK,
		Globalization::{
			CORRECTIVE_ACTION, CORRECTIVE_ACTION_GET_SUGGESTIONS, CORRECTIVE_ACTION_REPLACE,
			GetUserPreferredUILanguages, IEnumSpellingError, ISpellChecker, ISpellChecker2,
			ISpellCheckerFactory, ISpellingError, MUI_LANGUAGE_NAME, SpellCheckerFactory,
		},
		System::Com::{
			CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
			CoTaskMemFree, CoUninitialize, IEnumString,
		},
	},
	core::{Interface, PCWSTR, PWSTR},
};

use super::menu::wide;

/// Work for the spelling thread.
type Job = Box<dyn FnOnce(&mut Service) + Send>;

/// The spelling thread's queue; `None` when the factory cannot be created
/// (no spelling service, or the thread failed to start).
static WORKER: LazyLock<Option<flume::Sender<Job>>> = LazyLock::new(start);

/// Whether the platform has a spelling service.
pub fn available() -> bool {
	WORKER.is_some()
}

/// The languages the service can check (BCP 47 tags such as `en-US`).
pub fn languages() -> Vec<String> {
	run(|service| {
		// SAFETY: a plain call on the factory this thread created.
		unsafe { service.factory.SupportedLanguages() }.map_or_default(|list| strings(&list))
	})
	.unwrap_or_default()
}

/// The misspelled words of `text` in `language` (`None`: the user's
/// preferred language).
pub fn check(text: &str, language: Option<&str>) -> Vec<Range<usize>> {
	if text.is_empty() {
		return Vec::new();
	}
	let _span = tracing::trace_span!("spell_check", bytes = text.len()).entered();
	let wide = wide(text);
	let language = language.map(str::to_owned);
	let spans = run(move |service| service.misspellings(&wide, language.as_deref()));
	utf8_ranges(text, spans.unwrap_or_default())
}

/// Replacement suggestions for the misspelled word at `word` in `text`,
/// best first.
pub fn guesses(text: &str, word: Range<usize>, language: Option<&str>) -> Vec<String> {
	let Some(word) = text.get(word).filter(|word| !word.is_empty()) else {
		return Vec::new();
	};
	let _span = tracing::debug_span!("spell_guesses").entered();
	let wide = wide(word);
	let language = language.map(str::to_owned);
	let mut guesses =
		run(move |service| service.suggestions(&wide, language.as_deref())).unwrap_or_default();
	// A correctly spelled word suggests itself.
	guesses.retain(|guess| guess != word);
	guesses
}

/// The replacement the system's autocorrect list gives the word at `word`.
pub fn correction(text: &str, word: Range<usize>, language: Option<&str>) -> Option<String> {
	let word = text.get(word).filter(|word| !word.is_empty())?;
	let _span = tracing::debug_span!("spell_correction").entered();
	let wide = wide(word);
	let language = language.map(str::to_owned);
	run(move |service| service.replacement(&wide, language.as_deref())).flatten()
}

/// Completions of the partial word at `word`: none (`ISpellChecker` offers
/// no completion).
#[expect(
	clippy::missing_const_for_fn,
	reason = "same signature as the other hosts, which the front end calls without `const`"
)]
pub fn completions(_text: &str, _word: Range<usize>, _language: Option<&str>) -> Vec<String> {
	Vec::new()
}

/// Adds `word` to the user dictionaries (every app sees it).
pub fn learn(word: &str) {
	let _span = tracing::debug_span!("spell_learn").entered();
	let wide = wide(word);
	run(move |service| {
		for checker in service.active() {
			// SAFETY: `wide` is NUL-terminated and outlives the call.
			if let Err(e) = unsafe { checker.Add(PCWSTR(wide.as_ptr())) } {
				tracing::warn!(error = %e, "cannot add a word to the user dictionary");
			}
		}
	});
}

/// Removes `word` from the user dictionaries (`ISpellChecker2`, Windows
/// 10+).
pub fn unlearn(word: &str) {
	let _span = tracing::debug_span!("spell_unlearn").entered();
	let wide = wide(word);
	run(move |service| {
		for checker in service.active() {
			if let Ok(checker) = checker.cast::<ISpellChecker2>() {
				// SAFETY: `wide` is NUL-terminated and outlives the call.
				if let Err(e) = unsafe { checker.Remove(PCWSTR(wide.as_ptr())) } {
					tracing::warn!(error = %e, "cannot remove a word from the user dictionary");
				}
			}
		}
	});
}

/// Stops reporting `word` as misspelled in this process (until exit).
pub fn ignore(word: &str) {
	let wide = wide(word);
	run(move |service| {
		for checker in service.active() {
			ignore_in(&checker, &wide);
		}
		service.ignored.push(wide);
	});
}

/// Starts the spelling thread; its queue once the factory exists.
fn start() -> Option<flume::Sender<Job>> {
	let (jobs, queue) = flume::unbounded::<Job>();
	let (ready, started) = flume::bounded(1);
	Builder::new("aiden-spelling", Qos::User)
		.spawn(move || {
			// SAFETY: initializes COM for this thread, which never leaves the
			// apartment while the service lives.
			let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
			if com.is_err() {
				tracing::warn!(code = com.0, "cannot initialize COM for the spelling thread");
				let _ = ready.send(false);
				return;
			}
			let Some(mut service) = Service::new() else {
				let _ = ready.send(false);
				// SAFETY: balances the successful `CoInitializeEx` above; no
				// COM object of this thread is alive.
				unsafe { CoUninitialize() };
				return;
			};
			let _ = ready.send(true);
			tracing::debug!("spelling thread started");
			// The static sender never drops: the thread serves until exit.
			for job in queue {
				job(&mut service);
			}
			tracing::debug!("spelling thread stopped");
		})
		.inspect_err(|e| tracing::warn!(error = %e, "cannot start the spelling thread"))
		.ok()?;
	started.recv().unwrap_or(false).then_some(jobs)
}

/// Runs `job` on the spelling thread and waits for its result; `None`
/// without a service.
fn run<T: Send + 'static>(job: impl FnOnce(&mut Service) -> T + Send + 'static) -> Option<T> {
	let worker = WORKER.as_ref()?;
	let (reply, answer) = flume::bounded(1);
	worker
		.send(Box::new(move |service| {
			let _ = reply.send(job(service));
		}))
		.ok()?;
	answer.recv().ok()
}

/// The spelling thread's state.
struct Service {
	/// Creates the checkers and lists the languages.
	factory:   ISpellCheckerFactory,
	/// Checkers by language tag; `None` for unsupported tags.
	checkers:  HashMap<String, Option<ISpellChecker>>,
	/// The language checked when the caller names none.
	preferred: Option<String>,
	/// Ignored words (NUL-terminated), replayed on every new checker.
	ignored:   Vec<Vec<u16>>,
}

impl Service {
	/// Creates the factory (on the spelling thread); `None` without the
	/// service.
	fn new() -> Option<Self> {
		// SAFETY: COM is initialized on this thread.
		let factory: ISpellCheckerFactory =
			unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }
				.inspect_err(|e| tracing::warn!(error = %e, "cannot create the spelling factory"))
				.ok()?;
		let preferred = preferred_language(&factory);
		Some(Self { factory, checkers: HashMap::new(), preferred, ignored: Vec::new() })
	}

	/// The checker for `language` (`None`: the preferred one), created on
	/// first use; `None` when the language is unsupported.
	fn checker(&mut self, language: Option<&str>) -> Option<ISpellChecker> {
		let tag = language.or(self.preferred.as_deref())?;
		if let Some(checker) = self.checkers.get(tag) {
			return checker.clone();
		}
		let tag = tag.to_owned();
		let checker = self.create(&tag);
		self.checkers.insert(tag, checker.clone());
		checker
	}

	/// A new checker for `tag` with the ignored words applied.
	fn create(&self, tag: &str) -> Option<ISpellChecker> {
		let wide = wide(tag);
		// SAFETY: `wide` is NUL-terminated and outlives both calls.
		let checker = unsafe {
			if !self
				.factory
				.IsSupported(PCWSTR(wide.as_ptr()))
				.ok()?
				.as_bool()
			{
				return None;
			}
			self
				.factory
				.CreateSpellChecker(PCWSTR(wide.as_ptr()))
				.inspect_err(|e| {
					tracing::warn!(language = tag, error = %e, "cannot create a spell checker");
				})
				.ok()?
		};
		for word in &self.ignored {
			ignore_in(&checker, word);
		}
		Some(checker)
	}

	/// The preferred language's checker and every one created so far.
	fn active(&mut self) -> Vec<ISpellChecker> {
		let _ = self.checker(None);
		self.checkers.values().flatten().cloned().collect()
	}

	/// The UTF-16 `(start, length)` of each misspelling in `text`
	/// (NUL-terminated).
	fn misspellings(&mut self, text: &[u16], language: Option<&str>) -> Vec<(usize, usize)> {
		let Some(checker) = self.checker(language) else {
			return Vec::new();
		};
		// SAFETY: `text` is NUL-terminated and outlives the call.
		let errors = match unsafe { checker.ComprehensiveCheck(PCWSTR(text.as_ptr())) } {
			Ok(errors) => errors,
			Err(e) => {
				tracing::debug!(error = %e, "spell check failed");
				return Vec::new();
			},
		};
		iter::from_fn(|| next_error(&errors))
			.filter(|error| action(error).is_some_and(is_misspelling))
			.filter_map(|error| {
				// SAFETY: plain getters on a live error.
				let (start, length) = unsafe { (error.StartIndex().ok()?, error.Length().ok()?) };
				Some((start as usize, length as usize))
			})
			.collect()
	}

	/// Suggestions for `word` (NUL-terminated), best first.
	fn suggestions(&mut self, word: &[u16], language: Option<&str>) -> Vec<String> {
		let Some(checker) = self.checker(language) else {
			return Vec::new();
		};
		// SAFETY: `word` is NUL-terminated and outlives the call.
		unsafe { checker.Suggest(PCWSTR(word.as_ptr())) }.map_or_default(|list| strings(&list))
	}

	/// The autocorrect replacement for `word` (NUL-terminated), if any.
	fn replacement(&mut self, word: &[u16], language: Option<&str>) -> Option<String> {
		let checker = self.checker(language)?;
		// SAFETY: `word` is NUL-terminated and outlives the call.
		let errors = unsafe { checker.Check(PCWSTR(word.as_ptr())) }.ok()?;
		let error = iter::from_fn(|| next_error(&errors))
			.find(|error| action(error) == Some(CORRECTIVE_ACTION_REPLACE))?;
		// SAFETY: a plain getter on a live error; the string is the caller's.
		take_string(unsafe { error.Replacement() }.ok()?)
	}
}

/// Whether an error with `action` is a misspelled word (not, say, a
/// repeated word to delete).
fn is_misspelling(action: CORRECTIVE_ACTION) -> bool {
	action == CORRECTIVE_ACTION_GET_SUGGESTIONS || action == CORRECTIVE_ACTION_REPLACE
}

/// What the service suggests doing about `error`.
fn action(error: &ISpellingError) -> Option<CORRECTIVE_ACTION> {
	// SAFETY: a plain getter on a live error.
	unsafe { error.CorrectiveAction() }.ok()
}

/// The next error of `errors`; `None` at the end.
fn next_error(errors: &IEnumSpellingError) -> Option<ISpellingError> {
	let mut error = None;
	// SAFETY: writes one error (or nothing) to a valid slot.
	let status = unsafe { errors.Next(&raw mut error) };
	if status == S_OK { error } else { None }
}

/// Makes `checker` ignore `word` (NUL-terminated).
fn ignore_in(checker: &ISpellChecker, word: &[u16]) {
	// SAFETY: `word` is NUL-terminated and outlives the call.
	if let Err(e) = unsafe { checker.Ignore(PCWSTR(word.as_ptr())) } {
		tracing::warn!(error = %e, "cannot ignore a word");
	}
}

/// Every string of `list`, freeing each.
fn strings(list: &IEnumString) -> Vec<String> {
	let mut strings = Vec::new();
	loop {
		let mut item = [PWSTR::null()];
		let mut fetched = 0;
		// SAFETY: one output slot and a valid count.
		let status = unsafe { list.Next(&mut item, Some(&raw mut fetched)) };
		if status != S_OK || fetched == 0 {
			return strings;
		}
		strings.extend(take_string(item[0]));
	}
}

/// The contents of a `CoTaskMemAlloc`ed string the callee handed over,
/// freeing it.
fn take_string(value: PWSTR) -> Option<String> {
	if value.is_null() {
		return None;
	}
	// SAFETY: `value` is a NUL-terminated string this code now owns: read
	// once, then freed once.
	unsafe {
		let text = value.to_string().ok();
		CoTaskMemFree(Some(value.0.cast_const().cast()));
		text
	}
}

/// The user's preferred UI language the service supports, else its first
/// supported one.
fn preferred_language(factory: &ISpellCheckerFactory) -> Option<String> {
	preferred_ui_languages()
		.into_iter()
		.find(|tag| {
			let wide = wide(tag);
			// SAFETY: `wide` is NUL-terminated and outlives the call.
			unsafe { factory.IsSupported(PCWSTR(wide.as_ptr())) }
				.is_ok_and(|supported| supported.as_bool())
		})
		.or_else(|| {
			// SAFETY: a plain call on a live factory.
			let list = unsafe { factory.SupportedLanguages() }.ok()?;
			strings(&list).into_iter().next()
		})
}

/// The user's preferred UI languages (BCP 47 tags), most preferred first.
fn preferred_ui_languages() -> Vec<String> {
	let mut count = 0;
	let mut length = 0;
	// SAFETY: a size query: no buffer, valid out-pointers.
	if unsafe {
		GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &raw mut count, None, &raw mut length)
	}
	.is_err()
	{
		return Vec::new();
	}
	let mut buffer = vec![0; length as usize];
	// SAFETY: `buffer` holds the `length` units the size query asked for.
	let listed = unsafe {
		GetUserPreferredUILanguages(
			MUI_LANGUAGE_NAME,
			&raw mut count,
			Some(PWSTR(buffer.as_mut_ptr())),
			&raw mut length,
		)
	};
	if listed.is_err() {
		return Vec::new();
	}
	buffer.truncate(length as usize);
	multi_strings(&buffer)
}

/// The strings of a NUL-separated, double-NUL-terminated list.
fn multi_strings(list: &[u16]) -> Vec<String> {
	list
		.split(|&unit| unit == 0)
		.filter(|item| !item.is_empty())
		.map(String::from_utf16_lossy)
		.collect()
}

/// The UTF-8 byte ranges of `text` for UTF-16 `(start, length)` spans;
/// spans that do not fall on character boundaries of `text` are dropped.
/// One pass for ascending spans.
fn utf8_ranges(text: &str, spans: impl IntoIterator<Item = (usize, usize)>) -> Vec<Range<usize>> {
	let mut chars = text.chars();
	let (mut unit, mut byte) = (0, 0);
	let mut seek = |target: usize| {
		if target < unit {
			chars = text.chars();
			(unit, byte) = (0, 0);
		}
		while unit < target {
			let char = chars.next()?;
			unit += char.len_utf16();
			byte += char.len_utf8();
		}
		(unit == target).then_some(byte)
	};
	spans
		.into_iter()
		.filter_map(|(start, length)| Some(seek(start)?..seek(start.checked_add(length)?)?))
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn utf16_spans_map_to_byte_ranges() {
		// "é" is one unit in two bytes, "𝄞" two units (a surrogate pair) in
		// four bytes.
		let text = "é teh 𝄞 wrold";
		assert_eq!(utf8_ranges(text, [(2, 3), (9, 5)]), [3..6, 12..17]);
		assert_eq!(&text[3..6], "teh");
		assert_eq!(&text[12..17], "wrold");
	}

	#[test]
	fn out_of_order_spans_still_map() {
		let text = "𝄞ab cd";
		assert_eq!(utf8_ranges(text, [(5, 2), (2, 2)]), [7..9, 4..6]);
	}

	#[test]
	fn spans_off_character_boundaries_are_dropped() {
		let text = "a𝄞b";
		// Inside the surrogate pair, past the end, and an overflowing length.
		assert!(utf8_ranges(text, [(2, 1), (3, 5), (0, usize::MAX)]).is_empty());
		assert_eq!(utf8_ranges(text, [(1, 2), (3, 1)]), [1..5, 5..6]);
	}

	#[test]
	fn multi_string_lists_split_on_nul() {
		let list: Vec<u16> = "en-US\0fr-FR\0\0".encode_utf16().collect();
		assert_eq!(multi_strings(&list), ["en-US", "fr-FR"]);
		assert!(multi_strings(&[0, 0]).is_empty());
	}
}
