//! What highlighting yields: [`Token`] categories over byte ranges
//! ([`Spans`]), on every target.

use std::ops::Range;

/// A semantic highlighting category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
	/// Comments.
	Comment,
	/// Documentation comments (`///`, `/** */`, docstrings).
	DocComment,
	/// Keywords, storage types and modifiers, diff headers.
	Keyword,
	/// Function names and calls.
	Function,
	/// Macros, attributes and decorators: code that rewrites code
	/// (`println!`, `#[derive]`, `@decorator`).
	Macro,
	/// Variables and other names.
	Variable,
	/// Fields, properties, object and config keys, markup attribute names.
	Property,
	/// String and character literals.
	String,
	/// Escapes and format placeholders inside strings (`\n`, `{x}`, `%d`),
	/// markup entities (`&amp;`).
	Escape,
	/// Numbers.
	Number,
	/// Language and named constants (`true`, `None`, `nil`, `MAX`, enum
	/// members).
	Constant,
	/// Type, class, struct, enum, interface and trait names.
	Type,
	/// Markup tag names (HTML, XML, JSX, CSS type selectors).
	Tag,
	/// Markup headings.
	Heading,
	/// Markup links: their text and target.
	Link,
	/// Operators and accessors.
	Operator,
	/// Other punctuation.
	Punctuation,
	/// Diff insertions (`markup.inserted`).
	Inserted,
	/// Diff deletions (`markup.deleted`).
	Deleted,
}

impl Token {
	/// Its `.tk-*` class.
	pub const fn class(self) -> &'static str {
		match self {
			Self::Comment => "tk-comment",
			Self::DocComment => "tk-doc",
			Self::Keyword => "tk-keyword",
			Self::Function => "tk-function",
			Self::Macro => "tk-macro",
			Self::Variable => "tk-variable",
			Self::Property => "tk-property",
			Self::String => "tk-string",
			Self::Escape => "tk-escape",
			Self::Number => "tk-number",
			Self::Constant => "tk-constant",
			Self::Type => "tk-type",
			Self::Tag => "tk-tag",
			Self::Heading => "tk-heading",
			Self::Link => "tk-link",
			Self::Operator => "tk-operator",
			Self::Punctuation => "tk-punct",
			Self::Inserted => "tk-inserted",
			Self::Deleted => "tk-deleted",
		}
	}

	/// Its `--tk-*` color variable (defined per theme by `highlight.css`),
	/// for painters that read it through computed style.
	pub const fn var(self) -> &'static str {
		match self {
			Self::Comment => "--tk-comment",
			Self::DocComment => "--tk-doc",
			Self::Keyword => "--tk-keyword",
			Self::Function => "--tk-function",
			Self::Macro => "--tk-macro",
			Self::Variable => "--tk-variable",
			Self::Property => "--tk-property",
			Self::String => "--tk-string",
			Self::Escape => "--tk-escape",
			Self::Number => "--tk-number",
			Self::Constant => "--tk-constant",
			Self::Type => "--tk-type",
			Self::Tag => "--tk-tag",
			Self::Heading => "--tk-heading",
			Self::Link => "--tk-link",
			Self::Operator => "--tk-operator",
			Self::Punctuation => "--tk-punct",
			Self::Inserted => "--tk-inserted",
			Self::Deleted => "--tk-deleted",
		}
	}

	/// Whether it marks literal or prose text rather than code (strings,
	/// their escapes, comments), where brackets don't pair with code's.
	pub const fn is_text(self) -> bool {
		matches!(self, Self::String | Self::Escape | Self::Comment | Self::DocComment)
	}

	/// The category of a language server's semantic token type (a
	/// `textDocument/semanticTokens` legend name: the standard ones and the
	/// common servers' own), for what a grammar can't tell: which names are
	/// types, calls, fields, constants, macros and `self`/`cls`. `None`
	/// leaves the grammar's span: the lexical types it already colors
	/// (keywords, strings, comments, numbers, operators) and plain names
	/// (`variable`, `parameter`, `namespace`), which servers also give
	/// symbols they can't resolve.
	#[must_use]
	pub fn semantic(ty: &str) -> Option<Self> {
		Some(match ty {
			"type" | "class" | "enum" | "interface" | "struct" | "typeParameter" | "typeAlias"
			| "union" | "trait" | "builtinType" => Self::Type,
			"function" | "method" => Self::Function,
			"macro" | "decorator" | "attribute" | "derive" | "procMacro" | "builtinAttribute"
			| "deriveHelper" => Self::Macro,
			"property" | "event" => Self::Property,
			"enumMember" | "builtinConstant" | "boolean" | "const" | "static" => Self::Constant,
			"selfKeyword" | "selfTypeKeyword" | "selfParameter" | "clsParameter" | "lifetime" => {
				Self::Keyword
			},
			_ => return None,
		})
	}
}

/// One span of a [`super::Tracker`] line: a token over a byte range.
pub type Run = (Token, Range<u32>);

/// Lays `top` over `base`, each one line's runs in order and not
/// overlapping: `top`'s runs win where they overlap and `base` shows around
/// them. Calls `emit` with every resulting run, in order.
pub fn overlay(
	base: &[Run],
	top: impl IntoIterator<Item = Run>,
	mut emit: impl FnMut(Token, Range<u32>),
) {
	let mut rest = base;
	let mut from = 0;
	for (token, r) in top {
		base_until(&mut rest, from, r.start, &mut emit);
		from = r.end;
		emit(token, r);
	}
	base_until(&mut rest, from, u32::MAX, &mut emit);
}

/// Emits the parts of `rest`'s runs in `from..end`, moving past the runs
/// that end by `end`.
fn base_until(rest: &mut &[Run], from: u32, end: u32, emit: &mut impl FnMut(Token, Range<u32>)) {
	while let Some((token, r)) = rest.first() {
		if r.start >= end {
			break;
		}
		let (a, b) = (r.start.max(from), r.end.min(end));
		if a < b {
			emit(*token, a..b);
		}
		if r.end > end {
			break;
		}
		*rest = &rest[1..];
	}
}

/// A text a [`super::Tracker`] highlights, by line: an immutable snapshot
/// (a rope version), replaced wholesale on every edit.
pub trait Lines: Send + Sync + 'static {
	/// Its number of lines.
	fn len(&self) -> usize;

	/// Whether it has no lines.
	fn is_empty(&self) -> bool {
		self.len() == 0
	}

	/// Writes line `i` (without its terminator) into `out`, replacing its
	/// contents and reusing its buffer.
	fn line(&self, i: usize, out: &mut String);
}

/// How far a [`super::Tracker`]'s spans for a line can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Exact {
	/// Lexed from the text's true parser state at the line.
	Exact,
	/// Lexed from a guessed state (a jump far past the exact pass); replaced
	/// when the exact pass arrives.
	Speculative,
}

/// The highlighted spans of one line: byte ranges on char boundaries, in
/// order, not overlapping, adjacent spans of one token merged; bytes outside
/// every span are plain.
pub type Spans = Vec<(Token, Range<usize>)>;

#[cfg(test)]
mod tests {
	use super::*;

	fn laid(base: &[Run], top: &[Run]) -> Vec<Run> {
		let mut out = Vec::new();
		overlay(base, top.iter().cloned(), |t, r| out.push((t, r)));
		out
	}

	#[test]
	fn semantic_runs_cut_into_the_grammar_runs_they_overlap() {
		use Token::{Function, Operator, Property, Type, Variable};
		let base = [(Variable, 0..3), (Operator, 4..5), (Function, 6..12)];
		assert_eq!(laid(&base, &[(Type, 1..2), (Property, 7..9)]), [
			(Variable, 0..1),
			(Type, 1..2),
			(Variable, 2..3),
			(Operator, 4..5),
			(Function, 6..7),
			(Property, 7..9),
			(Function, 9..12),
		]);
		// One run over several, gaps included, and past the last.
		assert_eq!(laid(&base, &[(Type, 2..7), (Property, 11..20)]), [
			(Variable, 0..2),
			(Type, 2..7),
			(Function, 7..11),
			(Property, 11..20),
		]);
		// Nothing on top: the grammar's runs as they are.
		assert_eq!(laid(&base, &[]), base);
		assert_eq!(laid(&[], &[(Type, 3..5)]), [(Type, 3..5)]);
	}

	#[test]
	fn semantic_types_map_to_what_the_grammar_cannot_tell() {
		// R42: an imported class, `cls` and a method call.
		assert_eq!(Token::semantic("class"), Some(Token::Type));
		assert_eq!(Token::semantic("clsParameter"), Some(Token::Keyword));
		assert_eq!(Token::semantic("method"), Some(Token::Function));
		assert_eq!(Token::semantic("property"), Some(Token::Property));
		assert_eq!(Token::semantic("enumMember"), Some(Token::Constant));
		assert_eq!(Token::semantic("decorator"), Some(Token::Macro));
		// rust-analyzer's own types.
		assert_eq!(Token::semantic("builtinType"), Some(Token::Type));
		assert_eq!(Token::semantic("selfKeyword"), Some(Token::Keyword));
		// The grammar's own answer stands for lexical types and plain names.
		for ty in ["keyword", "string", "comment", "number", "operator", "variable", "parameter"] {
			assert_eq!(Token::semantic(ty), None, "{ty}");
		}
		assert_eq!(Token::semantic("namespace"), None);
		assert_eq!(Token::semantic("unresolvedReference"), None);
	}
}
