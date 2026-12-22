//! Keycaps (`.kbd`, `.kbds`).
//!
//! A chord is one cap. macOS's modifier glyphs run into its key (`⇧⌘C`); a
//! chord PCs name in words draws each key apart (`.kbd-cap`: `Ctrl`, `⇧`,
//! `V`), Shift and Enter as the symbols on their keys and the Windows key as
//! its logo ([`chord`]).

use aiden_icons::{Icon, IconHandle};
use aiden_ui::{Document, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`Kbd`]/[`Kbds`] component sheet (`:host`/`::part`).
pub const KBD_SHEET: Sheet = sheet!("kit-kbd.css", "../../styles/kbd.css");

/// One keycap: a key or a whole chord written as one label (`esc`, `⇧⌘C`,
/// `Ctrl+Shift+T`; [`written_caps`]), drawn as [`chord`] draws it:
/// `<span class="kbd">⇧⌘C</span>`.
#[derive(Clone, Debug, Default)]
pub struct Kbd {
	/// The key or chord as written.
	key: String,
}

impl Kbd {
	/// Sets the key or chord, written as one label.
	#[must_use]
	pub fn key(mut self, key: impl Into<String>) -> Self {
		self.key = key.into();
		self
	}

	/// Appends the keycap `<span class="kbd">` under `parent`.
	pub fn mount_in(self, doc: &mut aiden_ui::Document, parent: NodeId) -> NodeId {
		doc.mount_component::<Kbd>(parent, self)
	}

	/// Draws the keycap into an existing `span.kbd`.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> NodeId {
		chord(doc, root, &written_caps(&self.key));
		root
	}
}

impl RetainedComponent for Kbd {
	type Action = std::convert::Infallible;
	type Props<'a> = Kbd;
	type State = String;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("kbd", &KBD_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Kbd) -> (NodeId, String) {
		let root = doc.create(Tag::Span);
		doc.add_class(root, "kbd");
		doc.set_attr(root, "part", "key");
		doc.append(parent, root);
		chord(doc, root, &written_caps(&props.key));
		(root, props.key)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut String, props: Kbd) {
		if *state != props.key {
			chord(doc, root, &written_caps(&props.key));
			*state = props.key;
		}
	}
}

/// How PCs name the Windows key; its cap draws the logo.
const WIN: &str = "Win";

/// macOS's modifier glyphs, which run into the next cap (`⇧⌘C`).
const MODIFIER_GLYPHS: [&str; 4] = ["⌃", "⌥", "⇧", "⌘"];

/// What cap `cap` shows: the symbols PC keyboards print on Shift and Enter
/// (`⇧`, `↵`), else the cap as written.
fn face(cap: &str) -> &str {
	match cap {
		"Shift" => "⇧",
		"Enter" => "↵",
		cap => cap,
	}
}

/// Draws one chord's `caps` into `.kbd` `root`, replacing what it held.
///
/// A chord of macOS's modifier glyphs and a key, or a lone key, is one run
/// of text (`⇧⌘C`, `esc`). A chord PCs name in words gets a `.kbd-cap` per
/// key ([`face`]: `Ctrl`, `⇧`, `V`), the Windows key's holding its logo, so
/// the caps stand apart.
fn chord(doc: &mut Document, root: NodeId, caps: &[impl AsRef<str>]) {
	let run = caps.split_last().is_none_or(|(key, mods)| {
		key.as_ref() != WIN && mods.iter().all(|m| MODIFIER_GLYPHS.contains(&m.as_ref()))
	});
	if run {
		let text: String = caps.iter().map(|cap| face(cap.as_ref())).collect();
		doc.set_text(root, &text);
		return;
	}
	for child in doc.children(root).to_vec() {
		doc.remove(child);
	}
	for cap in caps {
		let cap = cap.as_ref();
		let span = doc.create(Tag::Span);
		doc.add_class(span, "kbd-cap");
		if cap == WIN {
			doc.set_attr(span, "aria-label", WIN);
			IconHandle::mount(Icon::KeyWindows, doc, span);
		} else {
			doc.append_text(span, face(cap));
		}
		doc.append(root, span);
	}
}

/// Draws `keys` (caps with [`Kbds::THEN`] between a sequence's chords, or
/// one chord whose keys may include `›` when `literal_then`) into `.kbds`
/// `root`, replacing what it held: a `.kbd` per chord ([`chord`]), with a
/// `.kbd-then` between chords unless `plain` (where CSS spaces them).
pub(crate) fn fill(
	doc: &mut Document,
	root: NodeId,
	keys: &[impl AsRef<str>],
	literal_then: bool,
	plain: bool,
) {
	for child in doc.children(root).to_vec() {
		doc.remove(child);
	}
	let chords = keys
		.split(|key| !literal_then && key.as_ref() == Kbds::THEN)
		.filter(|caps| !caps.is_empty());
	for (nth, caps) in chords.enumerate() {
		if nth > 0 && !plain {
			let then = doc.create(Tag::Span);
			doc.add_class(then, "kbd-then");
			doc.set_attr(then, "part", "then");
			doc.append_text(then, Kbds::THEN);
			doc.append(root, then);
		}
		let kbd = doc.create(Tag::Span);
		doc.add_class(kbd, "kbd");
		doc.set_attr(kbd, "part", "key");
		doc.append(root, kbd);
		chord(doc, kbd, caps);
	}
}

/// A key chord, or a sequence of them.
///
/// Each chord is one cap ([`chord`]) in `<span class="kbds"><span
/// class="kbd">⇧⌘C</span>…</span>`, with [`Kbds::THEN`] between chords
/// (`<span class="kbd-then">›</span>`). [`Kbds::plain`] draws them flat
/// (`<span class="kbds plain">`), the way menus and dense rows show
/// shortcuts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kbds {
	/// The keys in order.
	keys:         Vec<String>,
	/// Whether keys are names rather than a sequence with separators.
	literal_then: bool,
	/// Whether the chord is one plain glyph string rather than caps.
	plain:        bool,
}

/// Translates a key name to its macOS keycap glyph.
pub fn keycap(key: &str) -> String {
	let lower = key.to_ascii_lowercase();
	let glyph = match lower.as_str() {
		"ctrl" | "control" => "⌃",
		"alt" | "option" | "opt" => "⌥",
		"shift" => "⇧",
		"cmd" | "command" | "meta" | "super" | "win" => "⌘",
		"enter" | "return" => "⏎",
		"esc" | "escape" => "esc",
		"tab" => "⇥",
		"backspace" => "⌫",
		"delete" | "del" => "⌦",
		"space" => "space",
		"up" => "↑",
		"down" => "↓",
		"left" => "←",
		"right" => "→",
		"pageup" => "⇞",
		"pagedown" => "⇟",
		"home" => "↖",
		"end" => "↘",
		_ => {
			let function = lower.len() > 1
				&& lower.starts_with('f')
				&& lower[1..].bytes().all(|b| b.is_ascii_digit());
			return if function || key.chars().count() == 1 {
				key.to_uppercase()
			} else {
				key.to_owned()
			};
		},
	};
	glyph.to_owned()
}

/// Whether this host's keyboards name their keys in words (`Ctrl+Enter`)
/// rather than macOS's glyphs (`⌘⏎`): Windows, Linux and Android, whose
/// shortcut key (`primary`) is Ctrl.
const PC: bool = cfg!(any(windows, target_os = "linux", target_os = "android"));

/// The shortcut key with `key` (a name [`keycap`] takes: `Enter`, `A`) as
/// one label [`Kbd`] and tooltips read, the way this host's keyboards write
/// it: `⌘⏎`, `⌘A` on Apple's, `Ctrl+Enter`, `Ctrl+A` on PCs.
pub fn primary_chord(key: &str) -> String {
	if PC {
		format!("Ctrl+{key}")
	} else {
		format!("⌘{}", keycap(key))
	}
}

/// The caps of a chord written as one label, as [`Kbds::keys`] takes them.
///
/// `⇧⌘C`, `⇧Tab`, `esc`, `Ctrl+Shift+T` and `⌃B %` all split: each modifier
/// glyph or `+`-joined name is its own cap, the rest the key, with
/// [`Kbds::THEN`] between a sequence's spaced chords.
pub fn written_caps(written: &str) -> Vec<&str> {
	let mut caps: Vec<&str> = Vec::new();
	for (nth, part) in written.split(' ').filter(|p| !p.is_empty()).enumerate() {
		if nth > 0 {
			caps.push(Kbds::THEN);
		}
		let key = part.trim_start_matches(['⌃', '⌥', '⇧', '⌘']);
		let mods = &part[..part.len() - key.len()];
		caps.extend(
			mods
				.char_indices()
				.map(|(at, glyph)| &mods[at..at + glyph.len_utf8()]),
		);
		caps.extend(key.split('+').filter(|name| !name.is_empty()));
		// The `+` key itself (`⌘+`, `Ctrl++`).
		if key.ends_with('+') {
			caps.push("+");
		}
	}
	caps
}

/// Returns the spoken name of a key.
pub fn spoken_key(key: &str) -> String {
	let lower = key.to_ascii_lowercase();
	let name = match lower.as_str() {
		"ctrl" | "control" => aiden_i18n::tr!("key.control"),
		"alt" | "option" | "opt" => aiden_i18n::tr!("key.option"),
		"shift" => aiden_i18n::tr!("key.shift"),
		"cmd" | "command" | "meta" | "super" | "win" => aiden_i18n::tr!("key.command"),
		"enter" | "return" => aiden_i18n::tr!("key.return"),
		"esc" | "escape" => aiden_i18n::tr!("key.escape"),
		_ => return keycap(key),
	};
	name.into_owned()
}

impl Kbds {
	/// Stands between the chords of a sequence (⌃B, then %) among the keys.
	pub const THEN: &str = "›";

	/// Sets the keys in order.
	#[must_use]
	pub fn keys(mut self, keys: &[impl AsRef<str>]) -> Self {
		self.keys = keys.iter().map(|k| k.as_ref().to_owned()).collect();
		self.literal_then = false;
		self
	}

	/// Sets key names, translating them to platform glyphs.
	#[must_use]
	pub fn named_keys(mut self, keys: &[&str]) -> Self {
		self.keys = keys.iter().map(|key| keycap(key)).collect();
		self.literal_then = true;
		self
	}

	/// Draws the chords flat (`.kbds.plain`: `⇧⌘C`, `Ctrl ⇧ T`) rather than
	/// as caps; a sequence's chords stand a space apart.
	#[must_use]
	pub const fn plain(mut self, plain: bool) -> Self {
		self.plain = plain;
		self
	}

	/// Mounts keycaps into an existing chord container.
	pub fn mount_into(self, doc: &mut Document, root: NodeId) -> NodeId {
		self.build(doc, root);
		root
	}

	/// Rebuilds the chords inside `root` (the one body mount and patch share).
	fn build(&self, doc: &mut Document, root: NodeId) {
		doc.add_class(root, "kbds");
		doc.toggle_class(root, "plain", self.plain);
		fill(doc, root, &self.keys, self.literal_then, self.plain);
	}
}

impl RetainedComponent for Kbds {
	type Action = std::convert::Infallible;
	type Props<'a> = Kbds;
	type State = Kbds;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("kbds", &KBD_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Kbds) -> (NodeId, Kbds) {
		let root = doc.create(Tag::Span);
		doc.append(parent, root);
		props.build(doc, root);
		(root, props)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut Kbds, props: Kbds) {
		if *state == props {
			return;
		}
		props.build(doc, root);
		*state = props;
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::Document;

	use super::{Kbds, keycap, spoken_key, written_caps};

	/// `kbds` as drawn: each chord's caps (one run of text is one cap; the
	/// Windows logo reads `[Win]`), and whether a `›` stands between chords.
	fn drawn(kbds: Kbds) -> (Vec<Vec<String>>, bool) {
		let mut doc = Document::new();
		let body = doc.body();
		let root = doc.mount_component::<Kbds>(body, kbds);
		let doc = &doc;
		let chords = doc
			.children(root)
			.iter()
			.filter(|&&n| doc.has_class(n, "kbd"))
			.map(|&kbd| {
				let caps: Vec<_> = doc
					.children(kbd)
					.iter()
					.copied()
					.filter(|&c| doc.has_class(c, "kbd-cap"))
					.collect();
				if caps.is_empty() {
					return vec![doc.text_content(kbd)];
				}
				caps
					.into_iter()
					.map(|cap| match doc.text_content(cap) {
						text if text.is_empty() => {
							let label = doc.attr(cap, "aria-label").and_then(|v| v.text());
							format!("[{}]", label.as_deref().unwrap_or("?"))
						},
						text => text,
					})
					.collect()
			})
			.collect();
		let then = doc
			.children(root)
			.iter()
			.any(|&n| doc.has_class(n, "kbd-then"));
		(chords, then)
	}

	#[test]
	fn a_written_chord_splits_into_its_caps() {
		assert_eq!(written_caps("⇧⌘C"), ["⇧", "⌘", "C"]);
		assert_eq!(written_caps("Ctrl+Shift+T"), ["Ctrl", "Shift", "T"]);
		assert_eq!(written_caps("⌃B %"), ["⌃", "B", Kbds::THEN, "%"]);
		assert_eq!(written_caps("⌘+"), ["⌘", "+"]);
		assert_eq!(written_caps("Ctrl++"), ["Ctrl", "+"]);
		assert_eq!(written_caps("esc"), ["esc"]);
		assert!(written_caps("").is_empty());
	}

	#[test]
	fn a_chord_is_one_cap_and_pc_keys_stand_apart_in_it() {
		let caps = |written: &str| drawn(Kbds::default().keys(&written_caps(written))).0;
		assert_eq!(caps("⇧⌘C"), [["⇧⌘C"]]);
		assert_eq!(caps("esc"), [["esc"]]);
		assert_eq!(caps("Ctrl+Shift+Enter"), [["Ctrl", "⇧", "↵"]]);
		assert_eq!(caps("Ctrl++"), [["Ctrl", "+"]]);
		assert_eq!(caps("Win+D"), [["[Win]", "D"]]);
		assert_eq!(caps("Shift"), [["⇧"]]);
		let named = drawn(Kbds::default().named_keys(&["cmd", "shift", "p"])).0;
		assert_eq!(named, [["⌘⇧P"]]);
	}

	#[test]
	fn a_sequence_draws_a_cap_per_chord_with_then_only_between_caps() {
		let keys = written_caps("Ctrl+B %");
		let boxed = drawn(Kbds::default().keys(&keys));
		assert_eq!(
			boxed,
			(vec![vec!["Ctrl".to_owned(), "B".to_owned()], vec!["%".to_owned()]], true)
		);
		let plain = drawn(Kbds::default().keys(&keys).plain(true));
		assert_eq!(plain, (boxed.0, false));
	}

	#[test]
	fn modifiers_and_named_keys_take_platform_glyphs() {
		let caps: Vec<String> =
			["ctrl", "Shift", "cmd", "enter", "o", "f5", "f12", "fn", "up", "Space"]
				.iter()
				.map(|k| keycap(k))
				.collect();
		assert_eq!(caps, ["⌃", "⇧", "⌘", "⏎", "O", "F5", "F12", "fn", "↑", "space"]);
		assert_eq!(spoken_key("ctrl"), "Control");
	}
}
