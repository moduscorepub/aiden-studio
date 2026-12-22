//! Completion from the words already in the file, for files no language
//! server completes (none installed, still starting, or no completion
//! provider). The scan runs on a blocking-pool thread over a rope snapshot.

use aiden_hash::HashMap;
use aiden_lsp::types::CompletionItem;
use aiden_textbuf::{Rope, segment::identifier_at};

use super::{CompletionSite, close_completion, show_completion};
use crate::view::{Aiden, file::views};

/// Word characters typed before suggestions open on their own (`Ctrl+Space`
/// asks from the first).
const MIN_TYPED_PREFIX: usize = 3;

/// Bytes scanned on each side of the caret, so a huge file answers as fast as
/// a small one.
const WINDOW: usize = 1 << 20;

/// Distinct words kept per scan.
const MAX_WORDS: usize = 4096;

/// LSP `CompletionItemKind::Text`.
const TEXT_KIND: u8 = 1;

/// A finished scan.
struct Landed {
	generation: u64,
	site:       CompletionSite,
	items:      Vec<CompletionItem>,
}

/// The newest scan and the channel scans land on.
pub(in crate::view::file) struct State {
	/// Bumped by every trigger and dismissal: older scans are stale.
	generation: u64,
	tx:         flume::Sender<Landed>,
	rx:         flume::Receiver<Landed>,
}

impl Default for State {
	fn default() -> Self {
		let (tx, rx) = flume::unbounded();
		Self { generation: 0, tx, rx }
	}
}

impl State {
	/// Drops any scan in flight.
	pub(super) const fn cancel(&mut self) {
		self.generation += 1;
	}
}

/// Suggests the file's words completing the one at the caret of `block`;
/// `invoked`: asked for (`Ctrl+Space`), not typed.
pub(super) fn trigger(app: &mut Aiden, block: u64, invoked: bool) {
	close_completion(app);
	let Some(head) = views::code_handle(app, block)
		.and_then(|c| c.view(&app.ui))
		.map(|v| v.primary_head())
	else {
		return;
	};
	let code = views::file_handle(app, block)
		.and_then(|h| h.view(&app.ui))
		.is_some_and(|view| view.mode().is_code());
	let Some(d) = app.files.doc_of_block(block) else {
		return;
	};
	let Some(text) = d.text.as_ref().filter(|_| code && !d.file.is_note()) else {
		return;
	};
	let doc = text.borrow();
	if doc.read_only() {
		return;
	}
	let Some(word) = identifier_at(&doc.text, head).filter(|w| w.start < head) else {
		return;
	};
	let prefix = doc.text.text(word.start..head).into_owned();
	let min = if invoked { 1 } else { MIN_TYPED_PREFIX };
	if prefix.chars().count() < min {
		return;
	}
	let site = CompletionSite {
		block,
		doc: d.id,
		version: doc.version,
		head,
		prefix_start: word.start,
		words: true,
	};
	let rope = doc.text.snapshot();
	drop(doc);
	let generation = app.files.lsp.words.generation;
	let tx = app.files.lsp.words.tx.clone();
	let wake = app.files.waker.clone();
	let scan = move || {
		let items = collect(&rope, &prefix, head, word.start);
		let _ = tx.send(Landed { generation, site, items });
		wake.wake();
	};
	#[cfg(native)]
	if let Err(error) = aiden_thread::blocking::run(aiden_thread::Qos::User, scan) {
		tracing::warn!(%error, "could not start the word completion scan");
	}
	#[cfg(wasm)]
	scan();
}

/// Shows the newest landed scan while its caret and text still stand.
pub(in crate::view::file) fn tick(app: &mut Aiden) -> bool {
	let state = &app.files.lsp.words;
	let Some(landed) = state
		.rx
		.try_iter()
		.filter(|l| l.generation == state.generation)
		.last()
	else {
		return false;
	};
	if landed.items.is_empty() || !landed.site.current(app) {
		return false;
	}
	show_completion(app, landed.site, landed.items);
	true
}

/// The words of `text` within [`WINDOW`] of `caret` that could complete
/// `prefix`: starting with its first letter in any case, longer than it, other
/// than the word typed at `typing`. Nearer words sort first.
fn collect(text: &Rope, prefix: &str, caret: usize, typing: usize) -> Vec<CompletionItem> {
	let Some(first) = prefix.chars().next() else {
		return Vec::new();
	};
	let start = text.floor_char(caret.saturating_sub(WINDOW));
	let end = text.floor_char(caret.saturating_add(WINDOW).min(text.len()));
	let mut nearest: HashMap<String, usize> = HashMap::default();
	let mut word = String::new();
	// Where the word being read starts; `None` outside words or in a word
	// that cannot match.
	let mut taking: Option<usize> = None;
	let mut in_word = false;
	let mut keep = |word: &mut String, at: usize| {
		if word.len() > prefix.len() && at != typing {
			let distance = at.abs_diff(caret);
			if let Some(best) = nearest.get_mut(word.as_str()) {
				*best = (*best).min(distance);
			} else if nearest.len() < MAX_WORDS {
				nearest.insert(word.clone(), distance);
			}
		}
		word.clear();
	};
	let mut at = start;
	for chunk in text.chunks_in(start..end) {
		for (i, ch) in chunk.char_indices() {
			if ch.is_alphanumeric() || ch == '_' {
				if !in_word {
					in_word = true;
					taking = chars_match(ch, first).then_some(at + i);
				}
				if taking.is_some() {
					word.push(ch);
				}
			} else if in_word {
				in_word = false;
				if let Some(from) = taking.take() {
					keep(&mut word, from);
				}
			}
		}
		at += chunk.len();
	}
	if let Some(from) = taking {
		keep(&mut word, from);
	}
	nearest
		.into_iter()
		.map(|(label, distance)| CompletionItem {
			label,
			kind: Some(TEXT_KIND),
			sort_text: Some(format!("{distance:012}")),
			..CompletionItem::default()
		})
		.collect()
}

fn chars_match(a: char, b: char) -> bool {
	a == b || a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn labels(text: &str, prefix: &str) -> Vec<String> {
		let rope = Rope::from(text);
		let caret = text.find('|').expect("caret marker");
		let typing = caret - prefix.len();
		let mut items = collect(&rope, prefix, caret, typing);
		items.sort_by(|a, b| a.sort_text.cmp(&b.sort_text));
		items.into_iter().map(|i| i.label).collect()
	}

	#[test]
	fn suggests_longer_words_by_first_letter_nearest_first_without_the_typed_one() {
		let text = "deploy_target=1\nDeployLog x\ndep|\nderef dep depot\n";
		assert_eq!(labels(text, "dep"), ["deref", "depot", "DeployLog", "deploy_target"]);
	}

	#[test]
	fn a_word_at_the_end_of_the_file_counts_once() {
		assert_eq!(labels("va|\nvalue value", "va"), ["value"]);
	}
}
