//! Canvases: the documents canvas blocks show, where they live, and how
//! windows edit them together.
//!
//! A canvas has no file the user names. A block names it `canvas:<id>`
//! ([`CANVAS_PREFIX`], 32 hex digits), and the [`hub`] of the host that owns
//! it (in its daemon: the local daemon, `aiden remote serve`, the daemon
//! behind `aiden web serve`; or in process when a window has none) keeps it
//! in that host's state directory, beside the notes
//! ([`hub::canvases_dir`]), creates it on first open and saves it by itself.
//!
//! The document is `aiden_canvas::model` records. A window opens a canvas
//! and gets a [`Snapshot`](aiden_canvas::model::Snapshot) with the hub's
//! sequence number; every edit it makes is a
//! [`Change`](aiden_canvas::model::Change) it applies to its own replica
//! at once and pushes to the hub; the hub applies the changes of every
//! window in arrival order (records merge by last write, so it never
//! rejects a well-formed one), numbers them, and relays each to every
//! window holding the canvas, its origin taking it as the
//! acknowledgement. Windows talk to the hub through
//! [`client::Canvases`] in [`wire`] messages inside the daemon protocol.

pub mod client;
#[cfg(native)]
pub mod hub;
#[cfg(native)]
mod store;
#[cfg(all(test, native))]
mod tests;
pub mod wire;

/// The prefix naming a canvas (`canvas:<id>`).
pub const CANVAS_PREFIX: &str = "canvas:";

/// The id of canvas name `name` (`canvas:<id>`): exactly 32 lowercase hex
/// digits (so it is always a plain directory name).
pub fn canvas_id(name: &str) -> Option<&str> {
	let id = name.strip_prefix(CANVAS_PREFIX)?;
	let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
	(id.len() == 32 && id.bytes().all(hex)).then_some(id)
}

/// The name of the canvas whose id is the 128 bits `bits`
/// (`canvas:<32 hex digits>`).
pub fn canvas_name(bits: u128) -> String {
	format!("{CANVAS_PREFIX}{bits:032x}")
}

/// The ids of every canvas name (`"canvas:<id>"`, quoted) in `text`: the
/// canvases a published structure names.
pub fn canvas_ids_in(text: &str) -> Vec<String> {
	let quoted = format!("\"{CANVAS_PREFIX}");
	let mut ids = Vec::new();
	let mut rest = text;
	while let Some(at) = rest.find(&quoted) {
		rest = &rest[at + 1..];
		let end = rest.find('"').unwrap_or(rest.len());
		if let Some(id) = canvas_id(&rest[..end]) {
			ids.push(id.to_owned());
		}
		rest = &rest[end..];
	}
	ids
}

#[cfg(test)]
mod names {
	use super::*;

	#[test]
	fn only_32_lowercase_hex_digits_name_a_canvas() {
		let name = canvas_name(0xabc);
		assert_eq!(name, "canvas:00000000000000000000000000000abc");
		assert_eq!(canvas_id(&name), Some("00000000000000000000000000000abc"));
		for bad in [
			"canvas:",
			"canvas:abc",
			"canvas:00000000000000000000000000000ABC",
			"canvas:../../../../../../../../etc/passwd",
			"canvas:00000000000000000000000000000abcd",
			"note:00000000000000000000000000000abc",
		] {
			assert_eq!(canvas_id(bad), None, "{bad}");
		}
	}

	#[test]
	fn a_structure_names_its_canvases() {
		let (a, b) = (canvas_name(1), canvas_name(u128::MAX));
		let text = format!(r#"{{"panes":[{{"canvas":"{a}"}},{{"x":"{b}"}},{{"y":"canvas:nope"}}]}}"#);
		assert_eq!(canvas_ids_in(&text), [&a[7..], &b[7..]]);
	}
}
