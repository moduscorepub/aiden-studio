//! Programs speaking TSP in a tmux pane, found in its raw output.
//!
//! The first `ESC _ asp;` starts a mirror ([`Scanner`]); the messages after
//! it tell whether the program started speaking afresh or was already
//! mid-conversation when the daemon started listening ([`Probe`]).

/// The start of every TSP message.
const MARKER: &[u8] = b"\x1b_asp;";
/// The end of an APC string.
const END: &[u8] = b"\x1b\\";
/// Most output a probe reads before it gives up.
const PROBE_MAX: usize = 64 << 10;

/// Where `needle` first starts in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
	let first = *needle.first()?;
	let mut from = 0;
	while let Some(at) = hay[from..].iter().position(|&b| b == first) {
		let at = from + at;
		if hay[at..].starts_with(needle) {
			return Some(at);
		}
		from = at + 1;
	}
	None
}

/// Looks for the first TSP message in a pane's output, chunk by chunk (a
/// marker split across two chunks is found).
#[derive(Debug, Default)]
pub(in crate::daemon) struct Scanner {
	/// The end of what came before, as long as a marker minus one.
	tail: [u8; MARKER.len() - 1],
	/// How much of `tail` is filled (its last bytes).
	len:  usize,
}

impl Scanner {
	/// The output from the first `ESC _ asp;` on, once `chunk` (after the
	/// chunks before) holds one.
	pub(in crate::daemon) fn scan(&mut self, chunk: &[u8]) -> Option<Vec<u8>> {
		const KEEP: usize = MARKER.len() - 1;
		if self.len > 0 {
			let head = chunk.len().min(KEEP);
			let mut seam = [0; 2 * KEEP];
			seam[..self.len].copy_from_slice(&self.tail[..self.len]);
			seam[self.len..self.len + head].copy_from_slice(&chunk[..head]);
			if let Some(at) = find(&seam[..self.len + head], MARKER).filter(|&at| at < self.len) {
				let mut found = Vec::with_capacity(self.len - at + chunk.len());
				found.extend_from_slice(&self.tail[at..self.len]);
				found.extend_from_slice(chunk);
				self.len = 0;
				return Some(found);
			}
		}
		if let Some(at) = find(chunk, MARKER) {
			self.len = 0;
			return Some(chunk[at..].to_vec());
		}
		if chunk.len() >= KEEP {
			self.tail.copy_from_slice(&chunk[chunk.len() - KEEP..]);
			self.len = KEEP;
		} else {
			let total = self.len + chunk.len();
			if total > KEEP {
				let drop = total - KEEP;
				self.tail.copy_within(drop..self.len, 0);
				self.len -= drop;
			}
			self.tail[self.len..self.len + chunk.len()].copy_from_slice(chunk);
			self.len += chunk.len();
		}
		None
	}
}

/// What a program's first TSP messages say about how it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::daemon) enum First {
	/// Not known yet: more output is needed.
	Pending,
	/// It began with a hello or an open: a fresh start.
	Fresh,
	/// It went on drawing surface `sf`, opened before anyone listened: it
	/// should be told that surface is gone, so it opens it again.
	Reopen(String),
	/// Nothing tells (too much output without a message saying).
	Unknown,
}

/// Reads a new mirror's output until its program's TSP messages say how it
/// started ([`First`]).
#[derive(Debug, Default)]
pub(in crate::daemon) struct Probe {
	/// The output so far, from the first marker on.
	seen: Vec<u8>,
}

impl Probe {
	/// Takes more output; what is known now.
	pub(in crate::daemon) fn feed(&mut self, bytes: &[u8]) -> First {
		self.seen.extend_from_slice(bytes);
		match first(&self.seen) {
			First::Pending if self.seen.len() > PROBE_MAX => First::Unknown,
			first => first,
		}
	}
}

/// What the TSP messages in `out` say: the first hello (`q`) or open
/// (`o`) means a fresh start, the first other message naming a surface
/// (`"sf"` in its body; blobs, `b`, name none) one already open.
fn first(out: &[u8]) -> First {
	let mut rest = out;
	while let Some(at) = find(rest, MARKER) {
		let message = &rest[at + MARKER.len()..];
		let end = find(message, END);
		let body = &message[..end.unwrap_or(message.len())];
		let verb = body
			.iter()
			.position(|&b| b == b';')
			.map(|semi| &body[..semi]);
		match verb {
			Some(b"q" | b"o") => return First::Fresh,
			Some(b"b") => {},
			Some(_) => {
				if let Some(sf) = surface_of(body) {
					return First::Reopen(sf);
				}
			},
			None => {},
		}
		let Some(end) = end else {
			return First::Pending;
		};
		rest = &message[end + END.len()..];
	}
	First::Pending
}

/// The surface a message body names (`"sf": "<id>"`), once whole.
fn surface_of(body: &[u8]) -> Option<String> {
	let at = find(body, b"\"sf\"")?;
	let rest = body[at + 4..].trim_ascii_start().strip_prefix(b":")?;
	let rest = rest.trim_ascii_start().strip_prefix(b"\"")?;
	let len = rest.iter().position(|&b| b == b'"' || b == b'\\')?;
	(rest[len] == b'"' && len > 0)
		.then(|| String::from_utf8(rest[..len].to_vec()).ok())
		.flatten()
}

/// The event telling a program surface `sf` is gone (`ESC _ asp;e;…`), as
/// a terminal that lost it sends it.
pub(in crate::daemon) fn gone(sf: &str) -> Vec<u8> {
	let event = serde_json::json!({ "ev": "gone", "sf": sf, "ids": [sf] });
	let mut bytes = b"\x1b_asp;e;".to_vec();
	bytes.extend_from_slice(event.to_string().as_bytes());
	bytes.extend_from_slice(END);
	bytes
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_marker_is_found_whole_or_split_across_chunks() {
		let mut scan = Scanner::default();
		assert_eq!(scan.scan(b"ls\r\n\x1b[0m"), None);
		assert_eq!(scan.scan(b"x\x1b_tsp;q;{}\x1b\\").as_deref(), Some(&b"\x1b_asp;q;{}\x1b\\"[..]));
		let mut split = Scanner::default();
		assert_eq!(split.scan(b"hello \x1b_ts"), None);
		assert_eq!(split.scan(b"p;q;{}").as_deref(), Some(&b"\x1b_asp;q;{}"[..]));
		let mut bytewise = Scanner::default();
		let found: Vec<Option<Vec<u8>>> =
			b"a\x1b_tsp;".iter().map(|&b| bytewise.scan(&[b])).collect();
		assert_eq!(found.last().cloned().flatten().as_deref(), Some(&b"\x1b_asp;"[..]));
		assert!(found[..found.len() - 1].iter().all(Option::is_none));
		let mut other = Scanner::default();
		assert_eq!(other.scan(b"\x1b_tsx"), None);
		assert_eq!(other.scan(b";q"), None, "another APC is no TSP");
	}

	#[test]
	fn the_first_messages_tell_a_fresh_start_from_one_already_drawing() {
		let probe = |chunks: &[&[u8]]| {
			let mut probe = Probe::default();
			chunks
				.iter()
				.map(|c| probe.feed(c))
				.last()
				.unwrap_or(First::Pending)
		};
		assert_eq!(probe(&[b"\x1b_asp;q;{\"q\":\"hello\"}\x1b\\"]), First::Fresh);
		assert_eq!(probe(&[b"\x1b_asp;o;{\"sf\":\"s1\"}\x1b\\"]), First::Fresh, "an open");
		assert_eq!(
			probe(&[b"\x1b_asp;b;id=1;AAAA\x1b\\\x1b_tsp;f;c=7;m=1;{\"sf\": ", b"\"s2\",\"s\":4"]),
			First::Reopen(String::from("s2")),
			"a blob names no surface; a chunked frame does"
		);
		assert_eq!(probe(&[b"\x1b_asp;x;{\"s"]), First::Pending, "cut short");
		assert_eq!(probe(&[b"\x1b_asp;x;{}\x1b\\"]), First::Pending, "no surface named");
		let flood = vec![b'.'; PROBE_MAX];
		assert_eq!(probe(&[b"\x1b_asp;x;{", &flood]), First::Unknown);
	}

	#[test]
	fn the_gone_event_reads_back_as_tsp() {
		let bytes = gone("s\"1");
		let body = bytes.strip_circumfix(b"\x1b_asp;e;", END).expect("framed");
		let json: serde_json::Value = serde_json::from_slice(body).expect("json");
		assert_eq!(json, serde_json::json!({"ev": "gone", "sf": "s\"1", "ids": ["s\"1"]}));
	}
}
