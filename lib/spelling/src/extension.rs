//! [`Spelling`]: the extension that checks a document's text fields (the
//! platform checker on a worker thread in a window, the `spelling` word's
//! dictionary headless) and runs the `spelling` word.

#[cfg(native)]
use std::{ops::Range, sync::Arc};

#[cfg(native)]
use serde_json::Value as Json;
#[cfg(native)]
use aiden_platform::Host;
#[cfg(native)]
use aiden_thread::Wake;
use aiden_ui::Document;
#[cfg(native)]
use aiden_ui::SpellChecker;
#[cfg(native)]
use aiden_window::{
	Driver, Lent,
	grammar::{Args, CommandSet, Form, Token},
};
use aiden_window::{Extension, Synced};

#[cfg(native)]
use crate::{dictionary::Dictionary, worker::Worker};

/// The extension's command word.
#[cfg(native)]
const COMMANDS: CommandSet = CommandSet::new("spelling", &[Form::localized(
	"spelling",
	"[WORD[=GUESS,…]…] | off",
	"command.spelling",
	crate::i18n::t,
)]);

/// Spell checking of every document a driver shows, as an extension the app
/// registers (`#[app(extensions = [..., aiden_spelling::Spelling])]`): see
/// the [crate docs](crate).
#[derive(Default)]
pub struct Spelling {
	/// The window's checking, once it attached; `None` headless.
	#[cfg(native)]
	window:    Option<Window>,
	/// The headless document has its dictionary.
	#[cfg(native)]
	installed: bool,
}

impl<A: 'static> Extension<A> for Spelling {
	#[cfg(native)]
	fn updated(&mut self, doc: &mut Document) -> bool {
		if let Some(window) = &mut self.window {
			window.pump(doc);
		} else {
			// Every word is spelled right until a `spelling` word says
			// not.
			if !self.installed {
				self.installed = true;
				install(doc, Some(&[]));
			}
			doc.check_spelling_now();
		}
		false
	}

	/// The web has no threads, and no checker unless the app installs one.
	#[cfg(wasm)]
	fn updated(&mut self, doc: &mut Document) -> bool {
		doc.check_spelling_now();
		false
	}

	#[cfg(native)]
	fn attached(&mut self, host: &mut Host, mut doc: Lent<'_>) {
		let proxy = host.proxy();
		let wake = Wake::new(move || proxy.wake());
		self.window = Some(Window { worker: None, wake });
		doc.ui().set_spell_checker(Some(Arc::new(Platform)));
	}

	#[cfg(native)]
	fn synced(&mut self, cx: &mut Synced<'_>) -> bool {
		self
			.window
			.as_mut()
			.is_some_and(|window| window.pump(cx.doc.ui()))
	}

	#[cfg(wasm)]
	fn synced(&mut self, cx: &mut Synced<'_>) -> bool {
		cx.doc.ui().check_spelling_now();
		false
	}

	#[cfg(native)]
	fn commands(&self) -> Option<CommandSet> {
		Some(COMMANDS)
	}

	#[cfg(native)]
	fn command(
		&mut self,
		driver: &mut dyn Driver,
		_line: &str,
		words: &[Token],
	) -> Result<Option<Json>, String> {
		let entries = parse(words)?;
		install(driver.synced().doc.ui(), entries.as_deref());
		driver.changed();
		Ok(None)
	}
}

/// Reads a `spelling` line: its dictionary entries, or `None` for `spelling
/// off`.
///
/// # Errors
/// The line is empty or not a `spelling` line.
#[cfg(native)]
fn parse(words: &[Token]) -> Result<Option<Vec<String>>, String> {
	let a = Args::new(words).ok_or_else(|| aiden_i18n::tr!("command.empty_line").into_owned())?;
	if a.head != "spelling" {
		return Err(aiden_i18n::tr!("command.unknown", command = a.head));
	}
	Ok(match a.args {
		[token] if token.text == "off" => None,
		entries => Some(entries.iter().map(|t| t.text.clone()).collect()),
	})
}

/// Installs the `spelling` word's checker on `doc`: a [`Dictionary`] of
/// `entries`, or none (`spelling off`).
#[cfg(native)]
fn install(doc: &mut Document, entries: Option<&[String]>) {
	let checker = entries.map(|entries| Arc::new(Dictionary::of(entries)) as Arc<dyn SpellChecker>);
	doc.set_spell_checker(checker);
}

/// A window's spell checking: the platform checker on a worker thread.
#[cfg(native)]
struct Window {
	/// The worker, started on the first check.
	worker: Option<Worker>,
	/// How the worker wakes the window.
	wake:   Wake,
}

#[cfg(native)]
impl Window {
	/// Sends the document's queued checks to the worker and applies the
	/// results it finished: whether any applied.
	fn pump(&mut self, doc: &mut Document) -> bool {
		let requests = doc.take_spell_requests();
		if let Some(checker) = doc.spell_checker()
			&& !requests.is_empty()
		{
			let worker = self
				.worker
				.get_or_insert_with(|| Worker::start(self.wake.clone()));
			for request in requests {
				worker.submit(request, Arc::clone(checker));
			}
		}
		let mut applied = false;
		if let Some(worker) = &self.worker {
			for done in worker.take_done() {
				applied |= doc.apply_spelling(done.field, done.generation, done.ranges);
			}
		}
		applied
	}
}

/// The platform's spelling service, in the user's language.
#[cfg(native)]
struct Platform;

#[cfg(native)]
impl SpellChecker for Platform {
	fn check(&self, text: &str) -> Vec<Range<usize>> {
		aiden_platform::spelling::check(text, None)
	}

	fn guesses(&self, text: &str, word: Range<usize>) -> Vec<String> {
		aiden_platform::spelling::guesses(text, word, None)
	}

	fn learn(&self, word: &str) {
		aiden_platform::spelling::learn(word);
	}

	fn ignore(&self, word: &str) {
		aiden_platform::spelling::ignore(word);
	}
}

#[cfg(test)]
mod tests {
	use aiden_window::grammar::{Token, tokenize};

	use super::parse;

	/// The tokens of `line`.
	fn tokens(line: &str) -> Vec<Token> {
		tokenize(line).expect("tokens")
	}

	#[test]
	fn spelling_lines_read_their_entries_or_off() {
		assert_eq!(
			parse(&tokens("spelling helo=hello,halo \"wrld\"")),
			Ok(Some(vec!["helo=hello,halo".to_owned(), "wrld".to_owned()]))
		);
		assert_eq!(parse(&tokens("spelling")), Ok(Some(Vec::new())));
		assert_eq!(parse(&tokens("spelling off")), Ok(None));
	}
}
