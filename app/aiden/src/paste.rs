//! What a paste into a pane sends: kitty's `paste_actions`
//! ([`PasteSettings`]) applied to the clipboard's text before it reaches
//! the program.
//!
//! A clipboard a program wrote (OSC 52) or a web page filled can hide
//! control codes or line breaks that a shell without bracketed paste runs
//! the moment they arrive. [`prepare`] quotes URLs at the prompt, replaces
//! what the settings say, and tells the view when to confirm first
//! ([`Paste::Dangerous`], [`Paste::Large`]); `view::ask` asks.

use aiden_term::URL_PREFIXES;

use crate::settings::PasteSettings;

/// Pastes longer than this (bytes) confirm under
/// [`PasteSettings::confirm_if_large`] (kitty's 16 KiB).
pub const LARGE: usize = 16 * 1024;

/// NEL (`ESC E`): a newline that moves to the next line without being
/// Enter, which [`PasteSettings::replace_newline`] and sanitizing paste
/// into a program without bracketed paste. A program with it takes
/// newlines as text, and NEL would reach it as an Alt+E key (`line 1Eline
/// 2`).
const NEL: &str = "\x1bE";

/// Where a paste lands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
	/// The shell waits at its prompt ([`aiden_term::Screen::at_prompt`]).
	pub at_prompt: bool,
	/// The program asked for bracketed paste (mode 2004), so newlines are
	/// text, not Enter.
	pub bracketed: bool,
}

/// What to do with a paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paste {
	/// Paste this.
	Ready(String),
	/// It holds control codes, or newlines a program without bracketed paste
	/// runs line by line: confirm, offering `sanitized` (control codes as
	/// their symbols, newlines as NEL) besides `text` as it is.
	Dangerous {
		/// The text as it would paste.
		text:      String,
		/// The text made harmless.
		sanitized: String,
	},
	/// It is longer than [`LARGE`] bytes: confirm.
	Large(String),
}

/// What pasting `text` into `target` takes under `actions`, in kitty's order.
///
/// Quote a URL at the prompt, replace control codes and newlines,
/// then confirm danger before size. A Windows line ending (CRLF) is one
/// newline, never a control code. Newlines become NEL only for a program
/// without bracketed paste, the one that would run each line.
pub fn prepare(text: &str, actions: &PasteSettings, target: Target) -> Paste {
	let _span = tracing::trace_span!("paste_prepare", bytes = text.len()).entered();
	let mut text = text.replace("\r\n", "\n");
	if actions.quote_urls_at_prompt && target.at_prompt && is_url(&text) {
		text = crate::browse::quote(&text);
	}
	if actions.replace_dangerous_control_codes {
		text = replace_controls(&text);
	}
	let replace_newline = actions.replace_newline && !target.bracketed;
	if actions.confirm {
		let mut sanitized = replace_controls(&text);
		let controls = sanitized != text;
		let runs_lines = !target.bracketed && !actions.replace_newline && text.contains('\n');
		if controls || runs_lines {
			if !target.bracketed {
				sanitized = sanitized.replace('\n', NEL);
			}
			if replace_newline {
				text = text.replace('\n', NEL);
			}
			return Paste::Dangerous { text, sanitized };
		}
	}
	if replace_newline {
		text = text.replace('\n', NEL);
	}
	if actions.confirm_if_large && text.len() > LARGE {
		return Paste::Large(text);
	}
	Paste::Ready(text)
}

/// Whether `text` is a URL kitty quotes at the prompt: one of the detected
/// schemes, then `//` (or `mailto:`/`irc:` and anything).
fn is_url(text: &str) -> bool {
	let Some((scheme, rest)) = text.split_once(':') else {
		return false;
	};
	!rest.is_empty()
		&& URL_PREFIXES.contains(&scheme)
		&& (rest.starts_with("//") || matches!(scheme, "mailto" | "irc"))
}

/// `text` with every C0 control code but tab and newline, and DEL, replaced
/// by its visible symbol (`ESC` → `␛`), kitty's
/// `replace_c0_codes_except_nl_space_tab`; `view::ask` shows program text
/// this way too.
pub fn replace_controls(text: &str) -> String {
	text
		.chars()
		.map(|c| match c {
			'\t' | '\n' => c,
			'\0'..='\x1f' => char::from_u32(0x2400 + u32::from(c)).unwrap_or(c),
			'\x7f' => '\u{2421}',
			_ => c,
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	const PROMPT: Target = Target { at_prompt: true, bracketed: true };
	const RAW: Target = Target { at_prompt: false, bracketed: false };

	fn kitty() -> PasteSettings {
		PasteSettings::default()
	}

	#[test]
	fn urls_are_quoted_only_at_the_prompt() {
		let url = "https://example.com/?a=1&b=2";
		let quoted = String::from("'https://example.com/?a=1&b=2'");
		assert_eq!(prepare(url, &kitty(), PROMPT), Paste::Ready(quoted));
		let away = Target { at_prompt: false, ..PROMPT };
		assert_eq!(prepare(url, &kitty(), away), Paste::Ready(url.to_owned()));
		// Not URLs: no scheme, an unknown one, a scheme without `//`.
		for text in ["example.com/?a&b", "javascript://x&y", "http:x&y", "mailtox&y"] {
			assert_eq!(prepare(text, &kitty(), PROMPT), Paste::Ready(text.to_owned()), "{text}");
		}
		assert_eq!(prepare("mailto:a b", &kitty(), PROMPT), Paste::Ready("'mailto:a b'".to_owned()));
	}

	#[test]
	fn control_codes_confirm_with_a_sanitized_choice() {
		let text = "echo hi\x1b[201~; rm -rf ~\x07";
		assert_eq!(prepare(text, &kitty(), PROMPT), Paste::Dangerous {
			text:      text.to_owned(),
			sanitized: String::from("echo hi␛[201~; rm -rf ~␇"),
		});
		// Tab and CRLF are ordinary text; a lone CR is Enter.
		assert_eq!(prepare("a\tb\r\nc", &kitty(), PROMPT), Paste::Ready(String::from("a\tb\nc")));
		assert!(matches!(prepare("a\rb", &kitty(), PROMPT), Paste::Dangerous { .. }));
	}

	#[test]
	fn newlines_confirm_only_without_bracketed_paste() {
		assert_eq!(prepare("ls\npwd", &kitty(), PROMPT), Paste::Ready(String::from("ls\npwd")));
		assert_eq!(prepare("ls\npwd", &kitty(), RAW), Paste::Dangerous {
			text:      String::from("ls\npwd"),
			sanitized: String::from("ls\x1bEpwd"),
		});
	}

	#[test]
	fn replacing_takes_the_place_of_asking() {
		let quiet =
			PasteSettings { replace_dangerous_control_codes: true, replace_newline: true, ..kitty() };
		assert_eq!(prepare("a\x1bb\nc", &quiet, RAW), Paste::Ready(String::from("a␛b\x1bEc")));
		let off = PasteSettings { confirm: false, ..kitty() };
		assert_eq!(prepare("a\x1bb\nc", &off, RAW), Paste::Ready(String::from("a\x1bb\nc")));
	}

	#[test]
	fn newlines_stay_newlines_in_a_bracketed_paste() {
		// NEL reaches a program with bracketed paste (omp, bash) as Alt+E:
		// "line 1Eline 2".
		let nel = PasteSettings { replace_newline: true, ..kitty() };
		let text = "line 1\nline 2";
		assert_eq!(prepare(text, &nel, PROMPT), Paste::Ready(text.to_owned()));
		assert_eq!(prepare("a\x1b\nb", &nel, PROMPT), Paste::Dangerous {
			text:      String::from("a\x1b\nb"),
			sanitized: String::from("a␛\nb"),
		});
		assert_eq!(prepare(text, &nel, RAW), Paste::Ready(String::from("line 1\x1bEline 2")));
	}

	#[test]
	fn large_pastes_confirm_when_asked_after_danger() {
		let large = PasteSettings { confirm_if_large: true, ..kitty() };
		let big = "x".repeat(LARGE + 1);
		assert_eq!(prepare(&big, &large, PROMPT), Paste::Large(big.clone()));
		assert_eq!(prepare(&big[1..], &large, PROMPT), Paste::Ready(big[1..].to_owned()));
		assert!(matches!(prepare(&format!("{big}\x1b"), &large, PROMPT), Paste::Dangerous { .. }));
	}
}
