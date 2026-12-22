//! A code cell's outputs while runs append to them.
//!
//! They accumulate the way `JupyterLab`'s output area model does:
//! consecutive chunks of the same stream merge into one output, carriage
//! returns and backspaces overwrite
//! (`removeOverwrittenChars`), `clear_output(wait=True)` clears just before
//! the next output, and `update_display_data` replaces displays in place.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::{MimeBundle, Output, ansi};

/// One output and its revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
	/// Unique across the process; changes whenever this item changes, so a
	/// view re-renders only items whose revision it hasn't drawn.
	pub rev:    u64,
	/// The output.
	pub output: Output,
}

/// A code cell's outputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outputs {
	items:   Vec<Item>,
	/// `clear_output(wait=True)` arrived: clear before the next push.
	pending: bool,
}

/// A fresh revision.
fn next_rev() -> u64 {
	static REV: AtomicU64 = AtomicU64::new(1);
	REV.fetch_add(1, Ordering::Relaxed)
}

impl Outputs {
	/// Outputs as a notebook stores them, normalized as `JupyterLab` loads them:
	/// consecutive streams of the same name merged, overwrites applied.
	pub fn new(list: Vec<Output>) -> Self {
		let mut outputs = Self { items: Vec::with_capacity(list.len()), pending: false };
		for output in list {
			outputs.push(output);
		}
		outputs
	}

	/// The outputs, in order.
	pub fn items(&self) -> &[Item] {
		&self.items
	}

	/// The outputs as the notebook stores them.
	pub fn to_vec(&self) -> Vec<Output> {
		self.items.iter().map(|item| item.output.clone()).collect()
	}

	/// Whether there are no outputs (a pending clear still shows them).
	pub const fn is_empty(&self) -> bool {
		self.items.is_empty()
	}

	/// Appends an output. A pending clear happens first. A stream chunk
	/// following the same stream merges into it, and a stream's carriage
	/// returns and backspaces are applied ([`fix_overwrites`]); a trailing
	/// `\r` stays, so the next chunk overwrites that line. Only the stream's
	/// last line can change when a chunk merges.
	pub fn push(&mut self, output: Output) {
		if self.pending {
			self.items.clear();
			self.pending = false;
		}
		match output {
			Output::Stream { name, text } => {
				if let Some(Item { rev, output: Output::Stream { name: last, text: merged } }) =
					self.items.last_mut()
					&& *last == name
				{
					// Text before the last line feed is final: overwrites
					// never reach past a line feed.
					let line = merged.rfind('\n').map_or_default(|i| i + 1);
					let mut tail = merged.split_off(line);
					tail.push_str(&text);
					merged.push_str(&fix_overwrites(&tail));
					*rev = next_rev();
					return;
				}
				let text = fix_overwrites(&text);
				self
					.items
					.push(Item { rev: next_rev(), output: Output::Stream { name, text } });
			},
			output => self.items.push(Item { rev: next_rev(), output }),
		}
	}

	/// `clear_output`: now, or with `wait` just before the next push.
	pub fn clear(&mut self, wait: bool) {
		if wait {
			self.pending = true;
		} else {
			self.items.clear();
			self.pending = false;
		}
	}

	/// `update_display_data`: replaces the data and metadata of every display
	/// carrying `display_id`. Returns whether any did.
	pub fn update_display(
		&mut self,
		display_id: &str,
		data: &MimeBundle,
		metadata: &Map<String, Value>,
	) -> bool {
		let mut found = false;
		for item in &mut self.items {
			if let Output::DisplayData { data: old, metadata: old_metadata, display_id: Some(id) } =
				&mut item.output
				&& id == display_id
			{
				old.clone_from(data);
				old_metadata.clone_from(metadata);
				item.rev = next_rev();
				found = true;
			}
		}
		found
	}

	/// The plain text of every output, ANSI stripped: streams, `text/plain`
	/// of displays and results, tracebacks. Outputs are separated by line
	/// breaks.
	pub fn text(&self) -> String {
		let mut out = String::new();
		for item in &self.items {
			let text = match &item.output {
				Output::Stream { text, .. } => ansi::strip(text),
				Output::DisplayData { data, .. } | Output::ExecuteResult { data, .. } => {
					match data.text(aiden_filetype::mime::TEXT_PLAIN) {
						Some(text) => ansi::strip(&text),
						None => continue,
					}
				},
				Output::Error { traceback, .. } => ansi::strip(&traceback.join("\n")),
			};
			if text.is_empty() {
				continue;
			}
			if !out.is_empty() && !out.ends_with('\n') {
				out.push('\n');
			}
			out.push_str(&text);
		}
		out
	}
}

/// Applies backspaces, then carriage returns, as `JupyterLab`'s
/// `removeOverwrittenChars` does.
///
/// `x\b` pairs cancel (repeatedly, never
/// across a line feed), `\r\n` is a line feed, and within a line the text
/// after each `\r` overwrites the line's start. A trailing `\r` stays so a
/// later chunk overwrites the line.
pub fn fix_overwrites(text: &str) -> String {
	let text = if text.contains('\u{8}') {
		fix_backspaces(text)
	} else {
		text.to_owned()
	};
	if text.contains('\r') {
		fix_carriage_returns(&text)
	} else {
		text
	}
}

/// Removes every character but `\n` followed by a backspace, pass after pass
/// until none is left (`JupyterLab`'s `fixBackspace`).
fn fix_backspaces(text: &str) -> String {
	let mut text = text.to_owned();
	loop {
		let mut out = String::with_capacity(text.len());
		let mut chars = text.chars().peekable();
		while let Some(c) = chars.next() {
			if c != '\n' && chars.peek() == Some(&'\u{8}') {
				chars.next();
				continue;
			}
			out.push(c);
		}
		if out.len() == text.len() {
			return out;
		}
		text = out;
	}
}

/// Collapses carriage returns line by line.
fn fix_carriage_returns(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while !rest.is_empty() {
		let (line, feed) = match rest.find('\n') {
			Some(i) => (&rest[..i], true),
			None => (rest, false),
		};
		rest = &rest[line.len() + usize::from(feed)..];
		// `\r` before a line feed ends the line like the feed alone.
		let line = if feed {
			line.trim_end_matches('\r')
		} else {
			line
		};
		let trailing = line.ends_with('\r');
		let mut segments = line.split('\r').filter(|s| !s.is_empty());
		let mut current: Vec<char> = segments.next().map_or_default(|s| s.chars().collect());
		for segment in segments {
			for (i, c) in segment.chars().enumerate() {
				match current.get_mut(i) {
					Some(slot) => *slot = c,
					None => current.push(c),
				}
			}
		}
		out.extend(current);
		if trailing {
			out.push('\r');
		}
		if feed {
			out.push('\n');
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Stream;

	fn stream(name: Stream, text: &str) -> Output {
		Output::Stream { name, text: text.into() }
	}

	fn texts(outputs: &Outputs) -> Vec<&str> {
		outputs
			.items()
			.iter()
			.map(|item| match &item.output {
				Output::Stream { text, .. } => text.as_str(),
				_ => "<rich>",
			})
			.collect()
	}

	fn display(id: Option<&str>, text: &str) -> Output {
		let mut data = MimeBundle::default();
		data.0.insert("text/plain".into(), text.into());
		Output::DisplayData { data, metadata: Map::new(), display_id: id.map(Into::into) }
	}

	#[test]
	fn carriage_returns_overwrite_across_chunks() {
		let mut out = Outputs::default();
		out.push(stream(Stream::Stdout, "start\n 10%\r"));
		assert_eq!(texts(&out), ["start\n 10%\r"]);
		let rev = out.items()[0].rev;
		out.push(stream(Stream::Stdout, " 50%\r"));
		assert_eq!(texts(&out), ["start\n 50%\r"]);
		assert_ne!(out.items()[0].rev, rev);
		out.push(stream(Stream::Stdout, "9\n"));
		assert_eq!(texts(&out), ["start\n950%\n"]);
		out.push(stream(Stream::Stdout, "done"));
		assert_eq!(texts(&out), ["start\n950%\ndone"]);
	}

	#[test]
	fn overwrite_rules() {
		assert_eq!(fix_overwrites("abc\rx"), "xbc");
		assert_eq!(fix_overwrites("a\rbc\rd"), "dc");
		assert_eq!(fix_overwrites("\rabc"), "abc");
		assert_eq!(fix_overwrites("one\r\ntwo\r\n"), "one\ntwo\n");
		assert_eq!(fix_overwrites("abc\r\r\nx"), "abc\nx");
		assert_eq!(fix_overwrites("ab\r"), "ab\r");
		assert_eq!(fix_overwrites("é✓\rx"), "x✓");
		assert_eq!(fix_overwrites("abc\u{8}d"), "abd");
		assert_eq!(fix_overwrites("ab\u{8}\u{8}c"), "c");
		assert_eq!(fix_overwrites("a\n\u{8}b"), "a\n\u{8}b");
		// JupyterLab's quirk: a backspace also cancels a preceding backspace.
		assert_eq!(fix_overwrites("abcdef\u{8}\u{8}\u{8}\u{8}\u{8}\u{8}"), "abcd");
	}

	#[test]
	fn crlf_split_across_chunks_is_a_line_feed() {
		let mut out = Outputs::default();
		out.push(stream(Stream::Stdout, "a\r"));
		out.push(stream(Stream::Stdout, "\nb"));
		assert_eq!(texts(&out), ["a\nb"]);
	}

	#[test]
	fn only_the_same_stream_merges() {
		let mut out = Outputs::default();
		out.push(stream(Stream::Stdout, "1\n"));
		out.push(stream(Stream::Stdout, "2\n"));
		out.push(stream(Stream::Stderr, "e\n"));
		out.push(stream(Stream::Stdout, "3\r"));
		out.push(display(None, "x"));
		out.push(stream(Stream::Stdout, "4"));
		assert_eq!(texts(&out), ["1\n2\n", "e\n", "3\r", "<rich>", "4"]);
		let loaded =
			Outputs::new(vec![stream(Stream::Stdout, "a\n"), stream(Stream::Stdout, "b\rc")]);
		assert_eq!(texts(&loaded), ["a\nc"]);
	}

	#[test]
	fn clear_wait_clears_just_before_the_next_output() {
		let mut out = Outputs::new(vec![stream(Stream::Stdout, "old\r")]);
		out.clear(true);
		assert_eq!(texts(&out), ["old\r"]);
		out.push(stream(Stream::Stdout, "new"));
		assert_eq!(texts(&out), ["new"]);
		out.push(stream(Stream::Stdout, "er"));
		assert_eq!(texts(&out), ["newer"]);
		out.clear(true);
		out.clear(false);
		assert!(out.is_empty());
		out.push(stream(Stream::Stdout, "x"));
		assert_eq!(texts(&out), ["x"]);
	}

	#[test]
	fn update_display_replaces_every_display_with_the_id() {
		let mut out = Outputs::default();
		out.push(display(Some("d1"), "one"));
		out.push(display(Some("d2"), "two"));
		out.push(display(Some("d1"), "again"));
		let revs: Vec<u64> = out.items().iter().map(|i| i.rev).collect();
		let mut data = MimeBundle::default();
		data.0.insert("text/plain".into(), "updated".into());
		assert!(out.update_display("d1", &data, &Map::new()));
		assert!(!out.update_display("missing", &data, &Map::new()));
		assert_eq!(out.text(), "updated\ntwo\nupdated");
		let now: Vec<u64> = out.items().iter().map(|i| i.rev).collect();
		assert_ne!(now[0], revs[0]);
		assert_eq!(now[1], revs[1]);
		assert_ne!(now[2], revs[2]);
	}

	#[test]
	fn text_strips_ansi() {
		let out = Outputs::new(vec![stream(Stream::Stdout, "\x1b[31mred\x1b[0m"), Output::Error {
			ename:     "E".into(),
			evalue:    "v".into(),
			traceback: vec!["\x1b[31mE\x1b[39m".into(), "line".into()],
		}]);
		assert_eq!(out.text(), "red\nE\nline");
	}
}
