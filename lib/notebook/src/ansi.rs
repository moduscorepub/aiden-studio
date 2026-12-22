//! ANSI escape sequences in terminal-style output (streams, tracebacks).
//!
//! SGR styling is applied to text spans; every other escape sequence (cursor
//! moves, OSC titles and links, charset switches) and stray control
//! characters other than `\n` and `\t` are dropped.

/// A text color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
	/// A palette index: 0–7 the standard colors, 8–15 their bright forms,
	/// 16–255 the xterm 256-color cube and grays.
	Indexed(u8),
	/// A 24-bit color.
	Rgb(u8, u8, u8),
}

/// The SGR attributes in effect for a span.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
	/// Foreground (`None`: the default).
	pub fg:        Option<Color>,
	/// Background (`None`: the default).
	pub bg:        Option<Color>,
	/// SGR 1 (bold never brightens the color).
	pub bold:      bool,
	/// SGR 2, faint.
	pub dim:       bool,
	/// SGR 3.
	pub italic:    bool,
	/// SGR 4 and 21 (single or double).
	pub underline: bool,
	/// SGR 9, crossed out.
	pub strike:    bool,
	/// SGR 7: foreground and background swapped.
	pub inverse:   bool,
}

/// A run of text in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
	/// The text (no escape sequences or control characters but `\n`, `\t`).
	pub text:  String,
	/// Its style.
	pub style: Style,
}

/// `text` split into styled spans; adjacent runs in the same style are one
/// span, empty runs are left out.
pub fn parse(text: &str) -> Vec<Span> {
	let mut spans: Vec<Span> = Vec::new();
	scan(text, |run, style| match spans.last_mut() {
		Some(last) if last.style == style => last.text.push_str(run),
		_ => spans.push(Span { text: run.to_owned(), style }),
	});
	spans
}

/// `text` without escape sequences and control characters (but `\n`, `\t`).
pub fn strip(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	scan(text, |run, _| out.push_str(run));
	out
}

/// Calls `emit` with every non-empty run of plain text and the style it is in.
fn scan(text: &str, mut emit: impl FnMut(&str, Style)) {
	let bytes = text.as_bytes();
	let mut style = Style::default();
	let mut start = 0;
	let mut i = 0;
	while i < bytes.len() {
		let control = match bytes[i] {
			b'\n' | b'\t' => false,
			0..=0x1f | 0x7f => true,
			// C1 controls (U+0080–U+009F) are 0xc2 0x80–0x9f in UTF-8.
			0xc2 => bytes.get(i + 1).is_some_and(|b| (0x80..=0x9f).contains(b)),
			_ => false,
		};
		if !control {
			i += 1;
			continue;
		}
		if start < i {
			emit(&text[start..i], style);
		}
		let next = match bytes[i] {
			0x1b => escape(bytes, i + 1, &mut style),
			0xc2 => match bytes[i + 1] {
				0x9b => csi(bytes, i + 2, &mut style),
				0x9d => string_end(bytes, i + 2),
				_ => i + 2,
			},
			_ => i + 1,
		};
		i = next;
		start = next;
	}
	if start < bytes.len() {
		emit(&text[start..], style);
	}
}

/// Skips the escape sequence whose ESC preceded `at`; returns where text
/// resumes.
fn escape(bytes: &[u8], at: usize, style: &mut Style) -> usize {
	match bytes.get(at) {
		None => at,
		Some(b'[') => csi(bytes, at + 1, style),
		// OSC, DCS, SOS, PM, APC: a string up to the string terminator.
		Some(b']' | b'P' | b'X' | b'^' | b'_') => string_end(bytes, at + 1),
		Some(0x20..=0x2f) => {
			let mut i = at;
			while bytes.get(i).is_some_and(|b| (0x20..=0x2f).contains(b)) {
				i += 1;
			}
			if bytes.get(i).is_some_and(|b| (0x30..=0x7e).contains(b)) {
				i + 1
			} else {
				i
			}
		},
		Some(0x30..=0x7e) => at + 1,
		Some(_) => at,
	}
}

/// The end of a control string starting at `at`: after BEL, ESC `\` or the
/// C1 string terminator; the end of the text when unterminated.
fn string_end(bytes: &[u8], at: usize) -> usize {
	let mut i = at;
	while i < bytes.len() {
		match bytes[i] {
			0x07 => return i + 1,
			0x1b if bytes.get(i + 1) == Some(&b'\\') => return i + 2,
			0xc2 if bytes.get(i + 1) == Some(&0x9c) => return i + 2,
			_ => i += 1,
		}
	}
	bytes.len()
}

/// A control sequence whose parameters start at `at`: SGR (`…m`) is applied
/// to `style`, anything else skipped. Returns where text resumes.
fn csi(bytes: &[u8], at: usize, style: &mut Style) -> usize {
	let mut i = at;
	while bytes.get(i).is_some_and(|b| (0x30..=0x3f).contains(b)) {
		i += 1;
	}
	let params = &bytes[at..i];
	let intermediates = i;
	while bytes.get(i).is_some_and(|b| (0x20..=0x2f).contains(b)) {
		i += 1;
	}
	match bytes.get(i) {
		Some(b'm') => {
			let private = params
				.first()
				.is_some_and(|b| matches!(b, b'<' | b'=' | b'>' | b'?'));
			if intermediates == i && !private {
				// Parameter bytes are ASCII, so this cannot fail.
				if let Ok(params) = std::str::from_utf8(params) {
					sgr(params, style);
				}
			}
			i + 1
		},
		Some(0x40..=0x7e) => i + 1,
		_ => i,
	}
}

/// A decimal parameter; empty is `None`.
fn number(param: &str) -> Option<u32> {
	param.parse().ok()
}

/// Applies an SGR parameter list (`;`-separated, `:` sub-parameters).
fn sgr(params: &str, style: &mut Style) {
	let groups: Vec<&str> = params.split(';').collect();
	let mut i = 0;
	while i < groups.len() {
		let group = groups[i];
		i += 1;
		if group.contains(':') {
			let subs: Vec<Option<u32>> = group.split(':').map(number).collect();
			match subs[0] {
				Some(38) => style.fg = colon_color(&subs[1..]),
				Some(48) => style.bg = colon_color(&subs[1..]),
				Some(58) => {},
				Some(4) => style.underline = subs.get(1).copied().flatten() != Some(0),
				code => simple(code.unwrap_or(0), style),
			}
			continue;
		}
		let code = number(group).unwrap_or(0);
		if matches!(code, 38 | 48 | 58) {
			let arg = |k: usize| groups.get(i + k).copied().and_then(number);
			let color = match arg(0) {
				Some(5) => {
					let color = arg(1)
						.and_then(|n| u8::try_from(n).ok())
						.map(Color::Indexed);
					i += 2;
					color
				},
				Some(2) => {
					let color = rgb(arg(1), arg(2), arg(3));
					i += 4;
					color
				},
				_ => {
					i += 1;
					None
				},
			};
			i = i.min(groups.len());
			match code {
				38 => style.fg = color,
				48 => style.bg = color,
				_ => {},
			}
			continue;
		}
		simple(code, style);
	}
}

/// A color from `38:`/`48:` sub-parameters: `5:n`, `2:r:g:b` or
/// `2:colorspace:r:g:b`.
fn colon_color(subs: &[Option<u32>]) -> Option<Color> {
	match subs {
		[Some(5), n, ..] => n.and_then(|n| u8::try_from(n).ok()).map(Color::Indexed),
		[Some(2), _, r, g, b, ..] => rgb(*r, *g, *b),
		[Some(2), r, g, b] => rgb(*r, *g, *b),
		_ => None,
	}
}

/// An RGB color from three components (an omitted one is 0).
fn rgb(r: Option<u32>, g: Option<u32>, b: Option<u32>) -> Option<Color> {
	let c = |v: Option<u32>| u8::try_from(v.unwrap_or(0)).ok();
	Some(Color::Rgb(c(r)?, c(g)?, c(b)?))
}

/// A one-number SGR attribute.
fn simple(code: u32, style: &mut Style) {
	let index = |base: u32, offset: u8| {
		u8::try_from(code - base)
			.ok()
			.map(|n| Color::Indexed(n + offset))
	};
	match code {
		0 => *style = Style::default(),
		1 => style.bold = true,
		2 => style.dim = true,
		3 => style.italic = true,
		4 | 21 => style.underline = true,
		7 => style.inverse = true,
		9 => style.strike = true,
		22 => {
			style.bold = false;
			style.dim = false;
		},
		23 => style.italic = false,
		24 => style.underline = false,
		27 => style.inverse = false,
		29 => style.strike = false,
		30..=37 => style.fg = index(30, 0),
		39 => style.fg = None,
		40..=47 => style.bg = index(40, 0),
		49 => style.bg = None,
		90..=97 => style.fg = index(90, 8),
		100..=107 => style.bg = index(100, 8),
		// Blink, hidden, fonts, overline, …: not drawn.
		_ => {},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn styled(spans: &[Span]) -> Vec<(&str, Style)> {
		spans.iter().map(|s| (s.text.as_str(), s.style)).collect()
	}

	#[test]
	fn colors_and_resets() {
		let red = Style { fg: Some(Color::Indexed(1)), ..Style::default() };
		let bright = Style { fg: Some(Color::Indexed(9)), bold: true, ..Style::default() };
		let spans = parse("a\x1b[31mb\x1b[39mc\x1b[1;91md\x1b[22;39m\x1b[mE");
		assert_eq!(styled(&spans), [
			("a", Style::default()),
			("b", red),
			("c", Style::default()),
			("d", bright),
			("E", Style::default()),
		]);
	}

	#[test]
	fn extended_colors_in_semicolon_and_colon_forms() {
		let fg = |s: &str| parse(s)[0].style.fg;
		let bg = |s: &str| parse(s)[0].style.bg;
		assert_eq!(fg("\x1b[38;5;208mx"), Some(Color::Indexed(208)));
		assert_eq!(fg("\x1b[38;2;10;20;30mx"), Some(Color::Rgb(10, 20, 30)));
		assert_eq!(fg("\x1b[38:5:17mx"), Some(Color::Indexed(17)));
		assert_eq!(fg("\x1b[38:2:1:2:3mx"), Some(Color::Rgb(1, 2, 3)));
		assert_eq!(fg("\x1b[38:2::1:2:3mx"), Some(Color::Rgb(1, 2, 3)));
		assert_eq!(bg("\x1b[48;2;255;0;128;1mx"), Some(Color::Rgb(255, 0, 128)));
		assert_eq!(bg("\x1b[103mx"), Some(Color::Indexed(11)));
		// The arguments of 38 are not attributes: 38;5;1 is not also bold.
		assert!(!parse("\x1b[38;5;1mx")[0].style.bold);
	}

	#[test]
	fn one_sequence_can_rebuild_a_whole_style() {
		let style = parse("\x1b[0;1;2;3;4;7;9;38;5;33;48;2;1;2;3mx")[0].style;
		assert_eq!(style, Style {
			fg:        Some(Color::Indexed(33)),
			bg:        Some(Color::Rgb(1, 2, 3)),
			bold:      true,
			dim:       true,
			italic:    true,
			underline: true,
			strike:    true,
			inverse:   true,
		});
		let off = parse("\x1b[1;2;3;4;7;9m\x1b[22;23;24;27;29mx")[0].style;
		assert_eq!(off, Style::default());
	}

	#[test]
	fn other_sequences_and_controls_are_dropped() {
		assert_eq!(
			strip("\x1b]0;title\x07a\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\x1b[2K\x1b[1Gb\x1b(Bc\x1b7d\u{7}\u{8}e\tf\n"),
			"alinkbcde\tf\n"
		);
		assert_eq!(strip("\u{9b}31mx\u{9b}0m"), "x");
		assert_eq!(strip("tail\x1b"), "tail");
		assert_eq!(strip("tail\x1b[3"), "tail");
		assert_eq!(strip("é ✓ 🧪"), "é ✓ 🧪");
	}

	#[test]
	fn same_style_runs_coalesce() {
		let spans = parse("a\x1b[31m\x1b[39mb\x1b[1m\x1b[1mc\x1b[0md");
		assert_eq!(spans.len(), 3);
		assert_eq!(spans[0].text, "ab");
		assert_eq!(spans[1].text, "c");
	}
}
