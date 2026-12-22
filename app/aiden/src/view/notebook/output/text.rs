//! ANSI-colored text as DOM: runs of [`aiden_notebook::ansi`] spans as
//! `span`s (the 16 ANSI colors from the theme's `--ansiN`, 256-color and
//! truecolor runs exact), web addresses as links.

use std::{fmt::Write as _, hash::Hasher as _, ops::Range};

use aiden_notebook::ansi::{Color, Span, Style};
use aiden_ui::{
	Document, InlineStyle, NodeId, Tag,
	color::{Rgb8, Rgba},
	css::Property as P,
};

/// The xterm 256-color palette entry `index` as RGB: the 16 system colors
/// (xterm's defaults; Aiden shows those from the theme instead), the 6×6×6
/// cube and the 24-step gray ramp.
pub fn xterm(index: u8) -> [u8; 3] {
	const SYSTEM: [[u8; 3]; 16] = [
		[0, 0, 0],
		[205, 0, 0],
		[0, 205, 0],
		[205, 205, 0],
		[0, 0, 238],
		[205, 0, 205],
		[0, 205, 205],
		[229, 229, 229],
		[127, 127, 127],
		[255, 0, 0],
		[0, 255, 0],
		[255, 255, 0],
		[92, 92, 255],
		[255, 0, 255],
		[0, 255, 255],
		[255, 255, 255],
	];
	const fn level(v: u8) -> u8 {
		if v == 0 { 0 } else { 55 + 40 * v }
	}
	match index {
		0..=15 => SYSTEM[usize::from(index)],
		16..=231 => {
			let n = index - 16;
			[level(n / 36), level(n / 6 % 6), level(n % 6)]
		},
		_ => {
			let g = 8 + 10 * (index - 232);
			[g, g, g]
		},
	}
}

/// Keep the 16 system colors live across theme changes.
fn paint(style: InlineStyle, property: P, color: Color) -> InlineStyle {
	const SYSTEM: [&str; 16] = [
		"var(--ansi0)",
		"var(--ansi1)",
		"var(--ansi2)",
		"var(--ansi3)",
		"var(--ansi4)",
		"var(--ansi5)",
		"var(--ansi6)",
		"var(--ansi7)",
		"var(--ansi8)",
		"var(--ansi9)",
		"var(--ansi10)",
		"var(--ansi11)",
		"var(--ansi12)",
		"var(--ansi13)",
		"var(--ansi14)",
		"var(--ansi15)",
	];
	let rgb = match color {
		Color::Indexed(i) if let Some(var) = SYSTEM.get(usize::from(i)) => {
			return style.with_text(property, var);
		},
		Color::Indexed(i) => Rgb8(xterm(i)),
		Color::Rgb(r, g, b) => Rgb8::new(r, g, b),
	};
	style.with(property, Rgba::from(rgb))
}

/// The SGR sequence that sets `style` from scratch: prefixed to a chunk of a
/// long stream so it parses as if it followed the chunk before it.
pub fn sgr(style: &Style) -> String {
	let mut out = String::from("\x1b[0");
	for (on, code) in [
		(style.bold, 1),
		(style.dim, 2),
		(style.italic, 3),
		(style.underline, 4),
		(style.inverse, 7),
		(style.strike, 9),
	] {
		if on {
			let _ = write!(out, ";{code}");
		}
	}
	for (color, base) in [(style.fg, 38), (style.bg, 48)] {
		match color {
			Some(Color::Indexed(i)) => {
				let _ = write!(out, ";{base};5;{i}");
			},
			Some(Color::Rgb(r, g, b)) => {
				let _ = write!(out, ";{base};2;{r};{g};{b}");
			},
			None => {},
		}
	}
	out.push('m');
	out
}

/// The web addresses in `text` (`http://`, `https://`, `www.`), as byte
/// ranges: an address runs to whitespace, quotes or angle brackets, less
/// trailing sentence punctuation and unbalanced closing brackets.
pub fn links(text: &str) -> Vec<Range<usize>> {
	let mut out = Vec::new();
	let mut from = 0;
	while let Some(found) = next_start(&text[from..]) {
		let start = from + found;
		let rest = &text[start..];
		let mut end = rest
			.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
			.unwrap_or(rest.len());
		// Trailing punctuation belongs to the sentence; a closing bracket
		// only to the address when it opened one.
		while let Some(last) = rest[..end].chars().next_back() {
			let unbalanced = |open: char, close: char| {
				last == close && rest[..end].matches(open).count() < rest[..end].matches(close).count()
			};
			if matches!(last, '.' | ',' | ';' | ':' | '!' | '?')
				|| unbalanced('(', ')')
				|| unbalanced('[', ']')
				|| unbalanced('{', '}')
			{
				end -= last.len_utf8();
			} else {
				break;
			}
		}
		let scheme = rest.find("://").map_or(4, |at| at + 3);
		if end > scheme {
			out.push(start..start + end);
		}
		from = start + end.max(1);
	}
	out
}

/// Where the next address starts in `text`: a scheme or `www.` at a word
/// boundary.
fn next_start(text: &str) -> Option<usize> {
	let mut from = 0;
	loop {
		let at = ["https://", "http://", "www."]
			.iter()
			.filter_map(|p| text[from..].find(p).map(|i| from + i))
			.min()?;
		let boundary = text[..at]
			.chars()
			.next_back()
			.is_none_or(|c| !c.is_alphanumeric() && c != '/' && c != '.');
		if boundary {
			return Some(at);
		}
		from = at + 1;
	}
}

/// The address a link found by [`links`] opens (`www.` gets `https://`).
pub fn href(link: &str) -> String {
	if link.starts_with("www.") {
		format!("https://{link}")
	} else {
		link.to_owned()
	}
}

/// Appends `text` to `parent`, its web addresses as `a` links.
pub fn append_linked(doc: &mut Document, parent: NodeId, text: &str) {
	let mut at = 0;
	for link in links(text) {
		if link.start > at {
			doc.append_text(parent, &text[at..link.start]);
		}
		let a = doc.create(Tag::A);
		doc.add_class(a, "nbo-link");
		let target = href(&text[link.clone()]);
		doc.set_attr(a, "title", target.clone());
		doc.set_attr(a, "href", target);
		doc.append_text(a, &text[link.clone()]);
		doc.append(parent, a);
		at = link.end;
	}
	if at < text.len() {
		doc.append_text(parent, &text[at..]);
	}
}

/// Reconciles `parent`'s children to show `spans` (empty slice removes all
/// span children without `clear_children`).
pub fn set_spans(doc: &mut Document, parent: NodeId, spans: &[Span]) {
	doc.reconcile_children(
		parent,
		spans
			.iter()
			.enumerate()
			.filter(|(_, span)| !span.text.is_empty())
			.map(|(i, span)| (parent, (i, span_key(span)), span)),
		|doc, _parent, _key, span| build_span(doc, span),
		|_doc, _node, _key, _span| {},
	);
}

/// Builds one node (a text node for plain unlinked runs, else a `span`) for
/// `span`.
fn build_span(doc: &mut Document, span: &Span) -> NodeId {
	let style = &span.style;
	if *style == Style::default() {
		if links(&span.text).is_empty() {
			return doc.create_text(&span.text);
		}
		let el = doc.create(Tag::Span);
		append_linked(doc, el, &span.text);
		return el;
	}
	let el = doc.create(Tag::Span);
	for (on, class) in [
		(style.bold, "b"),
		(style.dim, "d"),
		(style.italic, "i"),
		(style.underline, "u"),
		(style.strike, "s"),
	] {
		if on {
			doc.add_class(el, class);
		}
	}
	let mut decls = InlineStyle::new();
	let (fg, bg) = if style.inverse {
		if style.bg.is_none() {
			decls = decls.with_text(P::Color, "var(--nbo-bg)");
		}
		if style.fg.is_none() {
			decls = decls.with_text(P::BackgroundColor, "var(--t1)");
		}
		(style.bg, style.fg)
	} else {
		(style.fg, style.bg)
	};
	if let Some(fg) = fg {
		decls = paint(decls, P::Color, fg);
	}
	if let Some(bg) = bg {
		decls = paint(decls, P::BackgroundColor, bg);
	}
	if !decls.is_empty() {
		doc.set_style(el, decls);
	}
	append_linked(doc, el, &span.text);
	el
}

/// Content hash of one ANSI span for keyed reconciliation.
fn span_key(span: &Span) -> u64 {
	use std::hash::Hash as _;
	let mut h = aiden_hash::hasher();
	let s = &span.style;
	(s.bold, s.dim, s.italic, s.underline, s.inverse, s.strike).hash(&mut h);
	for c in [s.fg, s.bg] {
		match c {
			None => 0u8.hash(&mut h),
			Some(Color::Indexed(i)) => {
				1u8.hash(&mut h);
				i.hash(&mut h);
			},
			Some(Color::Rgb(r, g, b)) => {
				2u8.hash(&mut h);
				(r, g, b).hash(&mut h);
			},
		}
	}
	span.text.hash(&mut h);
	h.finish()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn xterm_palette_cube_and_ramp() {
		assert_eq!(xterm(16), [0, 0, 0]);
		assert_eq!(xterm(21), [0, 0, 255]);
		assert_eq!(xterm(196), [255, 0, 0]);
		assert_eq!(xterm(208), [255, 135, 0]);
		assert_eq!(xterm(231), [255, 255, 255]);
		assert_eq!(xterm(232), [8, 8, 8]);
		assert_eq!(xterm(244), [128, 128, 128]);
		assert_eq!(xterm(255), [238, 238, 238]);
		assert_eq!(xterm(9), [255, 0, 0]);
	}

	#[test]
	fn theme_colors_stay_variables() {
		let mut doc = Document::new();
		let body = doc.body();
		let span = build_span(&mut doc, &Span {
			text:  "output".into(),
			style: Style {
				fg: Some(Color::Indexed(15)),
				bg: Some(Color::Rgb(1, 2, 3)),
				inverse: true,
				..Style::default()
			},
		});
		doc.append(body, span);
		for (now, color) in [(0.0, 0x0044ff), (1.0, 0x008811)] {
			let theme = Rgba::from_u32(color);
			doc.style(body).var("--ansi15", theme);
			doc.update(now);
			let style = &doc.node(span).style().computed;
			assert_eq!(style.color(P::BackgroundColor).to_rgba8(), theme.to_rgba8());
			assert_eq!(style.color(P::Color).to_rgba8().rgb(), Rgb8::new(1, 2, 3));
		}
	}

	#[test]
	fn sgr_rebuilds_the_style() {
		let style = Style {
			fg: Some(Color::Indexed(160)),
			bg: Some(Color::Rgb(1, 2, 3)),
			bold: true,
			strike: true,
			..Style::default()
		};
		assert_eq!(sgr(&style), "\x1b[0;1;9;38;5;160;48;2;1;2;3m");
		assert_eq!(sgr(&Style::default()), "\x1b[0m");
		// A chunk prefixed with it parses as if it followed the last one.
		for style in [style, Style { fg: Some(Color::Indexed(3)), dim: true, inverse: true, ..style }]
		{
			let spans = aiden_notebook::ansi::parse(&(sgr(&style) + "x"));
			assert_eq!(spans.last().map(|s| s.style), Some(style));
		}
	}

	fn found(text: &str) -> Vec<&str> {
		links(text).into_iter().map(|r| &text[r]).collect()
	}

	#[test]
	fn links_stop_at_sentence_punctuation() {
		assert_eq!(found("see https://a.io/x."), ["https://a.io/x"]);
		assert_eq!(found("(http://a.io/b) and www.b.org, ok"), ["http://a.io/b", "www.b.org"]);
		assert_eq!(found("https://en.wikipedia.org/wiki/A_(b)"), [
			"https://en.wikipedia.org/wiki/A_(b)"
		]);
		assert_eq!(found("<https://a.io>"), ["https://a.io"]);
		assert_eq!(found("xhttps://a.io http:// nope"), Vec::<&str>::new());
		assert_eq!(found("a https://x.y/?q=1&r=2 b"), ["https://x.y/?q=1&r=2"]);
	}
}
