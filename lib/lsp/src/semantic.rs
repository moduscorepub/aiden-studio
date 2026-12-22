//! `textDocument/semanticTokens`: what a server offers, its relative integer
//! encoding decoded into UTF-8 byte ranges, and `full/delta` edits applied to
//! the previous result.

use std::{borrow::Cow, ops::Range, sync::Arc};

use serde::Deserialize;
use serde_json::Value;
use aiden_textbuf::Rope;

/// What a server offers for `textDocument/semanticTokens`, from its
/// `semanticTokensProvider`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SemanticProvider {
	/// The token type names its integers index (`legend.tokenTypes`).
	pub types: Arc<[String]>,
	/// Whether it answers `textDocument/semanticTokens/full`.
	pub full:  bool,
	/// Whether it answers `textDocument/semanticTokens/full/delta`.
	pub delta: bool,
	/// Whether it answers `textDocument/semanticTokens/range`.
	pub range: bool,
}

impl SemanticProvider {
	/// Parses `semanticTokensProvider` from the raw `capabilities` of
	/// `InitializeResult` (`None`: no provider, or one with no request kind).
	#[must_use]
	pub fn from_raw(caps: &Value) -> Option<Self> {
		let provider = caps.get("semanticTokensProvider")?;
		let types = provider
			.pointer("/legend/tokenTypes")?
			.as_array()?
			.iter()
			.map(|t| t.as_str().unwrap_or_default().to_owned())
			.collect();
		let on = |v: Option<&Value>| match v {
			Some(Value::Bool(b)) => *b,
			Some(Value::Object(_)) => true,
			_ => false,
		};
		let full = provider.get("full");
		let this = Self {
			types,
			full: on(full),
			delta: full
				.and_then(|f| f.get("delta"))
				.and_then(Value::as_bool)
				.unwrap_or(false),
			range: on(provider.get("range")),
		};
		(this.full || this.range).then_some(this)
	}
}

/// A `textDocument/semanticTokens/full` (or `range`) result.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticTokensResult {
	/// Names this result for a later `full/delta` request.
	#[serde(default)]
	pub result_id: Option<String>,
	/// Five integers per token, relative to the token before.
	pub data:      Vec<u32>,
}

/// One edit of a `full/delta` result: `delete_count` integers at `start` of
/// the previous data replaced with `data`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SemanticTokensEdit {
	/// Index of the first replaced integer.
	pub start:        u32,
	/// How many integers it replaces.
	pub delete_count: u32,
	/// The integers put in their place.
	#[serde(default)]
	pub data:         Vec<u32>,
}

/// A `textDocument/semanticTokens/full/delta` result: edits to the previous
/// result's data, or a whole new result.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum SemanticTokensDelta {
	/// Edits to the result named in the request.
	#[serde(rename_all = "camelCase")]
	Edits {
		/// Names this result for the next delta.
		#[serde(default)]
		result_id: Option<String>,
		/// The edits, in any order, not overlapping.
		edits:     Vec<SemanticTokensEdit>,
	},
	/// The server sent the whole result instead.
	Full(SemanticTokensResult),
}

/// Applies `edits` to `data`: each edit's `start` indexes `data` as it was
/// before any of them (the LSP rule), so they apply from the last one back.
/// Edits past the end clamp to it.
pub fn apply_edits(data: &mut Vec<u32>, edits: &mut [SemanticTokensEdit]) {
	edits.sort_unstable_by_key(|e| std::cmp::Reverse(e.start));
	for e in edits.iter_mut() {
		let start = (e.start as usize).min(data.len());
		let end = (start + e.delete_count as usize).min(data.len());
		data.splice(start..end, std::mem::take(&mut e.data));
	}
}

/// One decoded token: a byte range of the text and its index into
/// [`SemanticProvider::types`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticToken {
	/// UTF-8 byte range in the text, on char boundaries within one line.
	pub bytes: Range<usize>,
	/// Its type, an index into the legend's names.
	pub ty:    u32,
}

/// The tokens of a result, with the legend naming their types.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SemanticTokens {
	/// The legend's token type names, indexed by [`SemanticToken::ty`].
	pub types:  Arc<[String]>,
	/// Tokens in text order, not overlapping.
	pub tokens: Vec<SemanticToken>,
}

/// A line's text and a cursor walking its UTF-16 columns forward.
struct LineCursor<'a> {
	/// The line.
	line: usize,
	/// Byte where the line starts in the text.
	base: usize,
	text: Cow<'a, str>,
	/// Cursor: UTF-16 column and the byte (in `text`) it is at.
	col:  u32,
	byte: usize,
}

impl LineCursor<'_> {
	/// The text byte of UTF-16 column `target` (clamped to the line's end;
	/// a column inside a surrogate pair snaps to the char's start).
	fn byte(&mut self, target: u32) -> usize {
		if target < self.col {
			(self.col, self.byte) = (0, 0);
		}
		for ch in self.text[self.byte..].chars() {
			let w = ch.len_utf16() as u32;
			if self.col + w > target {
				break;
			}
			self.col += w;
			self.byte += ch.len_utf8();
		}
		self.base + self.byte
	}
}

/// Decodes `data` (five relative integers per token) into the tokens that
/// sit on lines `lines` of `rope`, skipping the rest without converting
/// them. Tokens past a line's end clamp to it; empty ones are dropped.
#[must_use]
pub fn decode(data: &[u32], rope: &Rope, lines: Range<usize>) -> Vec<SemanticToken> {
	let mut out = Vec::new();
	let (mut line, mut start) = (0usize, 0u32);
	let mut cursor: Option<LineCursor<'_>> = None;
	let last = rope.len_lines();
	for t in data.chunks_exact(5) {
		if t[0] > 0 {
			line += t[0] as usize;
			start = t[1];
		} else {
			start += t[1];
		}
		if line >= lines.end || line >= last {
			break;
		}
		if line < lines.start {
			continue;
		}
		if cursor.as_ref().is_none_or(|c| c.line != line) {
			let base = rope.line_to_byte(line);
			cursor = Some(LineCursor { line, base, text: rope.line(line), col: 0, byte: 0 });
		}
		let cur = cursor.as_mut().expect("set above");
		let a = cur.byte(start);
		let b = cur.byte(start.saturating_add(t[2]));
		if a < b {
			out.push(SemanticToken { bytes: a..b, ty: t[3] });
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	#[test]
	fn a_provider_needs_a_legend_and_a_request_kind() {
		let caps = json!({ "semanticTokensProvider": {
			"legend": { "tokenTypes": ["class", "parameter"], "tokenModifiers": [] },
			"full": { "delta": true },
		}});
		let p = SemanticProvider::from_raw(&caps).expect("provider");
		assert_eq!(&*p.types, ["class", "parameter"]);
		assert!(p.full && p.delta && !p.range);
		let range_only = json!({ "semanticTokensProvider": {
			"legend": { "tokenTypes": [], "tokenModifiers": [] }, "range": true,
		}});
		let p = SemanticProvider::from_raw(&range_only).expect("provider");
		assert!(!p.full && !p.delta && p.range);
		let none = json!({ "semanticTokensProvider": {
			"legend": { "tokenTypes": [], "tokenModifiers": [] }, "full": false,
		}});
		assert_eq!(SemanticProvider::from_raw(&none), None);
	}

	#[test]
	fn decodes_relative_positions_in_utf16_columns() {
		// "é" is 1 UTF-16 unit and 2 bytes, "🦀" 2 units and 4 bytes.
		let rope = Rope::from("let é = 1;\nfoo(🦀, bar)\r\nend\n");
		let data = [
			0, 4, 1, 0, 0, // `é`
			1, 0, 3, 1, 0, // `foo` on the next line
			0, 4, 2, 2, 0, // `🦀`, relative to `foo`
			0, 4, 3, 3, 0, // `bar`
			1, 0, 9, 4, 0, // `end`, its length clamped to the line
		];
		let got = decode(&data, &rope, 0..usize::MAX);
		let text = rope.to_string();
		let words: Vec<(&str, u32)> = got.iter().map(|t| (&text[t.bytes.clone()], t.ty)).collect();
		assert_eq!(words, [("é", 0), ("foo", 1), ("🦀", 2), ("bar", 3), ("end", 4)]);
		// Only the asked lines are converted.
		let mid = decode(&data, &rope, 1..2);
		assert_eq!(mid.iter().map(|t| t.ty).collect::<Vec<_>>(), [1, 2, 3]);
	}

	#[test]
	fn delta_edits_apply_against_the_previous_data() {
		let mut data = vec![0, 0, 3, 0, 0, 1, 2, 3, 1, 0, 1, 0, 2, 2, 0];
		// Replace the second token's type, delete the third, insert one at
		// the front: starts index the data before any edit.
		let mut edits = vec![
			SemanticTokensEdit { start: 8, delete_count: 1, data: vec![5] },
			SemanticTokensEdit { start: 10, delete_count: 5, data: vec![] },
			SemanticTokensEdit { start: 0, delete_count: 0, data: vec![0, 0, 1, 7, 0] },
		];
		apply_edits(&mut data, &mut edits);
		assert_eq!(data, [0, 0, 1, 7, 0, 0, 0, 3, 0, 0, 1, 2, 3, 5, 0]);
	}

	#[test]
	fn a_delta_response_is_edits_or_a_whole_result() {
		let delta: SemanticTokensDelta = serde_json::from_value(json!({
			"resultId": "2", "edits": [{ "start": 0, "deleteCount": 5 }],
		}))
		.unwrap();
		assert!(matches!(delta, SemanticTokensDelta::Edits { ref result_id, ref edits }
			if result_id.as_deref() == Some("2") && edits[0].data.is_empty()));
		let full: SemanticTokensDelta =
			serde_json::from_value(json!({ "resultId": "3", "data": [0, 0, 1, 0, 0] })).unwrap();
		assert!(matches!(full, SemanticTokensDelta::Full(r) if r.data.len() == 5));
	}
}
