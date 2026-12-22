//! Plugin blocks: Lua programs (`aiden.block.define`) and native [`canvas`]
//! panes.
//!
//! A legacy block edits the same Aiden Surface Protocol document as an
//! external program (`docs/src/protocol/`), delivering its frames natively.
//! At start it sends the hello query (listing the
//! features its type opts into: `edit` and `undo` for native editing, `send`
//! for prompts), asks for kitty keyboard flags 9 (`CSI > 9 u`) and opens
//! surface `p` (screen or inline, a chat when its type says so) with role
//! `plugin.<plugin>.<block>`; every handler is followed by a
//! frame of the view's changes ([`aiden_sdk::reconcile`]) and an OSC 2 title
//! when it changed; `cx:status` writes an OSC 7501 report, which a block
//! that ends under way clears; it ends with `x` and an exit status. Its
//! input arrives through [`input::LuaLink`] as keys and events. Native
//! canvases use
//! [`canvas::CanvasLink`] and persist validated pane-input updates without a
//! worker.

pub mod canvas;
pub mod input;

use serde_json::json;
use aiden_encoding::base64::{Engine as _, STANDARD};

/// The block's surface id.
pub(crate) const SURFACE: &str = "p";

/// Hello features a block type may opt into (`def.features`): native editing
/// sends its editors `edit` events, ⌃Z/⌘Z as `undo`, and the prompts Aiden
/// submits as `send` events.
pub(crate) const FEATURES: [&str; 3] = ["edit", "undo", "send"];

/// Modes a block type's surface may open in (`def.mode`, the `o` `mode`):
/// `screen` fills the pane, `inline` grows down it like a transcript.
pub(crate) const MODES: [&str; 2] = ["screen", "inline"];

/// Faces a block type's surface may open in (`def.font`, the `o` `font`):
/// `mono` sets the surface in the terminal face, `sans` in the UI face.
pub(crate) const FONTS: [&str; 2] = ["mono", "sans"];

/// States a block may report with `cx:status` (OSC 7501 `state`).
pub(crate) const STATES: [&str; 5] = ["idle", "working", "blocked", "done", "error"];

/// What a `blocked` block may say it waits on (OSC 7501 `kind`).
pub(crate) const BLOCKERS: [&str; 3] = ["permission", "question", "auth"];

/// Most bytes of a status `msg`: OSC 7501's limit on the decoded text.
pub(crate) const STATUS_MSG: usize = 2048;

/// What a block says it is doing (`cx:status`), checked against OSC 7501's
/// grammar and limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
	/// The state (of [`STATES`]).
	pub(crate) state:    &'static str,
	/// What it waits on (of [`BLOCKERS`]).
	pub(crate) kind:     Option<&'static str>,
	/// How far it got, 0–100.
	pub(crate) progress: Option<u8>,
	/// One line saying what or why: at most [`STATUS_MSG`] bytes, no control
	/// characters, not empty.
	pub(crate) msg:      Option<String>,
}

impl Status {
	/// Whether the record it sets outlives the block, as `done` and `error`
	/// records outlive a program ([`aiden_term::Screen::program_exited`]).
	pub(crate) fn lasts(&self) -> bool {
		matches!(self.state, "done" | "error")
	}
}

/// Appends the OSC 7501 report setting the pane's root record to `status`
/// with `app` naming `plugin`, or clearing it when `None`.
pub(crate) fn status(out: &mut Vec<u8>, plugin: &str, status: Option<&Status>) {
	out.extend_from_slice(b"\x1b]7501;state=");
	let Some(status) = status else {
		out.extend_from_slice(b"clear\x1b\\");
		return;
	};
	out.extend_from_slice(status.state.as_bytes());
	out.extend_from_slice(b":app=");
	out.extend_from_slice(plugin.as_bytes());
	if let Some(kind) = status.kind {
		out.extend_from_slice(b":kind=");
		out.extend_from_slice(kind.as_bytes());
	}
	if let Some(progress) = status.progress {
		out.extend_from_slice(format!(":progress={progress}").as_bytes());
	}
	if let Some(msg) = &status.msg {
		out.extend_from_slice(b":msg=");
		out.extend_from_slice(STANDARD.encode(msg).as_bytes());
	}
	out.extend_from_slice(b"\x1b\\");
}

/// Largest message body before chunking (the protocol's default `apc`).
const APC_LIMIT: usize = 65_536;

/// Appends `ESC _ asp;<verb><params>[;c=<id>[;m=1]];<body> ESC \`, split into
/// chunks of the same verb past [`APC_LIMIT`] where the terminal reads each
/// back whole ([`aiden_term::tsp_chunks`]; `params` is `;k=v…` or empty).
fn message(out: &mut Vec<u8>, verb: &str, params: &str, chunk_id: &str, body: &[u8]) {
	let mut push = |chunk: Option<bool>, body: &[u8]| {
		out.extend_from_slice(b"\x1b_asp;");
		out.extend_from_slice(verb.as_bytes());
		out.extend_from_slice(params.as_bytes());
		if let Some(more) = chunk {
			out.extend_from_slice(b";c=");
			out.extend_from_slice(chunk_id.as_bytes());
			if more {
				out.extend_from_slice(b";m=1");
			}
		}
		out.push(b';');
		out.extend_from_slice(body);
		out.extend_from_slice(b"\x1b\\");
	};
	if body.len() <= APC_LIMIT {
		push(None, body);
		return;
	}
	let parts: Vec<&[u8]> = aiden_term::tsp_chunks(body, APC_LIMIT).collect();
	for (i, part) in parts.iter().enumerate() {
		push(Some(i + 1 < parts.len()), part);
	}
}

/// How a block type's surface opens: its `def.features`, `mode`, `chat` and
/// `font`, as `aiden.block.define` checks them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Options {
	/// Hello features (of [`FEATURES`]), each once.
	pub(crate) features: Vec<&'static str>,
	/// The `o` `mode` (of [`MODES`]); `screen` when `None`.
	pub(crate) mode:     Option<&'static str>,
	/// Whether the surface is a chat (the `o` `chat`).
	pub(crate) chat:     bool,
	/// The `o` `font` (of [`FONTS`]); mono when `None`.
	pub(crate) font:     Option<&'static str>,
}

impl Options {
	/// Whether the surface is inline: anchored in the pane's grid, not
	/// covering it.
	pub(crate) fn inline(&self) -> bool {
		self.mode == Some("inline")
	}
}

/// What a block opens with ([`start`]).
pub(crate) struct Start<'a> {
	/// The plugin, the hello's `app`.
	pub(crate) plugin:  &'a str,
	/// The block's id within the plugin, in the role `plugin.<plugin>.<block>`.
	pub(crate) block:   &'a str,
	/// The surface's title.
	pub(crate) title:   &'a str,
	/// How the surface opens.
	pub(crate) options: &'a Options,
}

/// What a block sends when it starts: the hello query naming the plugin and
/// listing the features, the kitty keyboard flags, and the [`open`] of its
/// surface.
pub(crate) fn start(start: &Start<'_>) -> Vec<u8> {
	let mut out = Vec::new();
	let hello = json!({
		"q": "hello",
		"v": [1],
		"app": start.plugin,
		"features": start.options.features,
	});
	message(&mut out, "q", "", "", hello.to_string().as_bytes());
	out.extend_from_slice(b"\x1b[>9u");
	open(&mut out, start);
	out
}

/// Appends the open of the block's surface in its mode and font, `chat:
/// true` when it is one. An inline surface is anchored at the cursor row,
/// so [`CLEAR`] comes first: it anchors at the top of the pane, and an
/// earlier surface of the block (before a reload or a clear) loses its
/// anchor and goes instead of staying above as a transcript.
pub(crate) fn open(out: &mut Vec<u8>, start: &Start<'_>) {
	let Start { plugin, block, title, options } = start;
	if options.inline() {
		out.extend_from_slice(CLEAR);
	}
	let mut body = json!({
		"id": SURFACE,
		"mode": options.mode.unwrap_or("screen"),
		"title": title,
		"role": format!("plugin.{plugin}.{block}"),
	});
	if options.chat {
		body["chat"] = true.into();
	}
	if let Some(font) = options.font {
		body["font"] = font.into();
	}
	message(out, "o", "", "", body.to_string().as_bytes());
}

/// Normalize SDK reconciler ops to the terminal document's in-memory op
/// representation at the authoring boundary. `cx:frame` already has that
/// representation and passes its vector through unchanged.
#[cfg(hosts)]
pub(crate) fn frame(seq: u64, ops: Vec<aiden_sdk::wire::Op>) -> aiden_term::surface::Frame {
	raw_frame(
		seq,
		ops.into_iter()
			.map(|op| serde_json::to_value(op).expect("SDK op is JSON"))
			.collect(),
	)
}

#[cfg(hosts)]
pub(crate) fn raw_frame(seq: u64, ops: Vec<serde_json::Value>) -> aiden_term::surface::Frame {
	aiden_term::surface::Frame { sf: SURFACE.into(), s: seq, ops }
}

/// Blob `data` of type `mime`; its `id` ([`blob_id`], which Aiden computes
/// itself) only names the chunks.
pub(crate) fn blob(out: &mut Vec<u8>, id: &str, mime: &str, data: &[u8]) {
	let b64 = STANDARD.encode(data);
	let params = format!(";mime={}", mime.replace(';', ""));
	message(out, "b", &params, &format!("b{}", &id[..id.len().min(8)]), b64.as_bytes());
}

/// The id of blob `data`: its SHA-256, hex.
#[cfg(hosts)]
pub(crate) fn blob_id(data: &[u8]) -> String {
	use sha2::Digest as _;
	aiden_encoding::hex::encode(&sha2::Sha256::digest(data))
}

/// OSC 2 setting the pane title (control characters dropped).
pub(crate) fn title(out: &mut Vec<u8>, title: &str) {
	out.extend_from_slice(b"\x1b]2;");
	out.extend(
		title
			.chars()
			.filter(|c| !c.is_control())
			.collect::<String>()
			.bytes(),
	);
	out.extend_from_slice(b"\x1b\\");
}

/// The block's end: `error` (if any) as plain output, then the close of its
/// surface, which an inline one survives as a transcript when `keep`.
pub(crate) fn close(out: &mut Vec<u8>, error: Option<&str>, keep: bool) {
	if let Some(error) = error {
		out.extend_from_slice(b"\r\n");
		for line in error.lines() {
			out.extend(
				line
					.chars()
					.filter(|c| !c.is_control() || *c == '\t')
					.collect::<String>()
					.bytes(),
			);
			out.extend_from_slice(b"\r\n");
		}
	}
	message(out, "x", "", "", json!({"id": SURFACE, "keep": keep}).to_string().as_bytes());
}

/// Home, erase the screen and the scrollback: what `clear` sends, and what
/// comes before an inline surface's [`open`].
pub(crate) const CLEAR: &[u8] = b"\x1b[H\x1b[2J\x1b[3J";

/// Feed host outputs to the actual terminal ingress in consumer tests.
#[cfg(all(test, hosts))]
pub(crate) fn feed_screen(screen: &mut aiden_term::Screen, pane: u64, outs: &[crate::host::Out]) {
	use crate::host::Out;
	for out in outs {
		match out {
			Out::PaneBytes { pane: p, bytes } if *p == pane => screen.feed(bytes),
			Out::SurfaceFrame { pane: p, frame } if *p == pane => {
				assert!(screen.apply_surface_frame(frame));
			},
			_ => {},
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_sdk::wire::Op;

	use super::*;

	/// The start of hello's counter, its type declaring nothing.
	fn counter() -> Vec<u8> {
		let options = Options::default();
		start(&Start { plugin: "hello", block: "counter", title: "Counter", options: &options })
	}

	#[test]
	fn messages_and_chunks() {
		let start = String::from_utf8(counter()).unwrap();
		assert!(start.starts_with("\x1b_asp;q;{"), "{start}");
		assert!(start.contains("\"q\":\"hello\"") && start.contains("\"app\":\"hello\""), "{start}");
		assert!(start.contains("\x1b[>9u\x1b_tsp;o;"), "{start}");
		assert!(start.contains("\"role\":\"plugin.hello.counter\""), "{start}");
		assert!(start.contains("\"mode\":\"screen\""), "{start}");
		assert!(!start.contains("\"chat\""), "{start}");

		let mut out = Vec::new();
		let big = "x".repeat(APC_LIMIT + 10);
		frame(3, vec![Op::Text {
			id:   "main".into(),
			mode: aiden_sdk::wire::TextMode::Replace,
			text: big,
		}])
		.write_tsp(&mut out);
		let text = String::from_utf8(out).unwrap();
		let parts: Vec<&str> = text.split("\x1b_asp;").skip(1).collect();
		assert_eq!(parts.len(), 2);
		assert!(parts[0].starts_with("f;c=f3;m=1;{"), "{}", &parts[0][..40]);
		assert!(parts[1].starts_with("f;c=f3;"));

		let mut out = Vec::new();
		blob(&mut out, &blob_id(b"ABC"), "image/png", b"ABC");
		let text = String::from_utf8(out).unwrap();
		assert_eq!(text, "\x1b_asp;b;mime=image/png;QUJD\x1b\\");

		let mut out = Vec::new();
		close(&mut out, Some("boom\nat line 2"), false);
		assert_eq!(
			String::from_utf8(out).unwrap(),
			"\r\nboom\r\nat line 2\r\n\x1b_tsp;x;{\"id\":\"p\",\"keep\":false}\x1b\\"
		);
	}

	#[test]
	fn the_start_says_the_mode_the_chat_and_send() {
		let options = Options {
			features: vec!["edit", "send"],
			mode:     Some("inline"),
			chat:     true,
			font:     None,
		};
		let start = String::from_utf8(start(&Start {
			plugin:  "hello",
			block:   "echo",
			title:   "Echo",
			options: &options,
		}))
		.unwrap();
		assert!(start.contains("\"features\":[\"edit\",\"send\"]"), "{start}");
		// An inline surface anchors at the top of a cleared pane.
		assert!(start.contains("\x1b[>9u\x1b[H\x1b[2J\x1b[3J\x1b_tsp;o;"), "{start}");
		assert!(start.contains("\"mode\":\"inline\""), "{start}");
		assert!(start.contains("\"chat\":true"), "{start}");
	}

	#[test]
	fn status_reports_every_option_and_clears() {
		let mut out = Vec::new();
		status(
			&mut out,
			"hello",
			Some(&Status {
				state:    "blocked",
				kind:     Some("question"),
				progress: Some(40),
				msg:      Some("Ok?".into()),
			}),
		);
		status(&mut out, "hello", None);
		assert_eq!(
			String::from_utf8(out).unwrap(),
			"\x1b]7501;state=blocked:app=hello:kind=question:progress=40:msg=T2s/\x1b\\\x1b]7501;\
			 state=clear\x1b\\"
		);
	}

	#[test]
	fn a_frame_cut_before_a_parameter_shaped_segment_reaches_the_document_whole() {
		use aiden_term::{Config, Screen};
		let marker = "abc=def;ghi";
		let add = |text: String| {
			vec![Op::Add {
				parent: SURFACE.into(),
				before: None,
				node:   aiden_sdk::wire::WireNode {
					id: "t".into(),
					k:  "text".into(),
					p:  serde_json::Map::from_iter([("text".into(), text.into())]),
					c:  Vec::new(),
				},
			}]
		};
		// Pad the text so a fixed-size cut lands right on the marker.
		let mut out = Vec::new();
		frame(1, add(marker.to_owned())).write_tsp(&mut out);
		let body = &out[b"\x1b_asp;f;".len()..];
		let at = body
			.windows(marker.len())
			.position(|w| w == marker.as_bytes())
			.expect("the marker");
		let text = format!("{}{marker}", ".".repeat(APC_LIMIT - at));
		let mut out = counter();
		frame(1, add(text.clone())).write_tsp(&mut out);
		let mut screen = Screen::with_config(80, 24, Config { surfaces: true, ..Config::default() });
		screen.feed(&out);
		let surface = screen
			.surfaces()
			.iter()
			.find(|s| s.is_open())
			.expect("open surface");
		assert_eq!(surface.doc().node_text("t"), Some(text.as_str()));
	}
}
