//! Which languages write HTML-style tags, for the editors that close them as
//! they're typed: a table keyed like [`super::comments`]'s.

use super::{Grammar, comments::token};

/// How a language's tags close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tags {
	/// HTML and the formats embedding it (Vue, Svelte, Astro): tag names
	/// compare in any case, and void elements (`<br>`, `<img>`) take no
	/// closing tag.
	Html,
	/// Markdown: HTML's, outside code spans and fenced code.
	Markdown,
	/// XML and SVG: every element closes; names compare exactly.
	Xml,
	/// JSX (JavaScript and TSX): every element closes, the fragment `<>`
	/// too, and a `<` after an operand (`a < b`, `useRef<T>`) opens no tag.
	Jsx,
}

/// (tokens and extensions, dialect), matched case-insensitively.
const TABLE: &[(&[&str], Tags)] = &[
	(&["html", "htm", "xhtml", "vue", "svelte", "astro"], Tags::Html),
	(&["md", "markdown"], Tags::Markdown),
	(&["xml", "svg", "xsl", "xslt", "xaml", "plist"], Tags::Xml),
	(&["js", "jsx", "mjs", "cjs", "javascript", "tsx"], Tags::Jsx),
];

/// The tag dialect of `grammar` (a language name or token, or a path); `None`
/// for languages without tags.
pub fn tags(grammar: &Grammar) -> Option<Tags> {
	let token = token(grammar);
	TABLE
		.iter()
		.find(|(tokens, _)| tokens.iter().any(|t| token.eq_ignore_ascii_case(t)))
		.map(|(_, tags)| *tags)
}
