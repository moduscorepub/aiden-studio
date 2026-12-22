//! A file's outline and document symbols: declarations, methods, headings and
//! structural keys with their lines, columns and enclosing containers.
//!
//! Delegates extraction to [`aiden_files::symbols`] so the phone's Jump sheet
//! ([`outline`]), desktop Document Symbols (`⇧⌘O`, [`document_symbols`]), and
//! Workspace Symbols (`⌘T`) share the same extensible symbol model.

use std::path::Path;

pub use aiden_files::symbols::{DocumentSymbol, DocumentSymbolProvider, HeuristicSymbolProvider};
use aiden_textbuf::Rope;

/// A symbol of a file's outline (kept for the phone's Jump sheet).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
	/// What it is (`fn`, `struct`, `class`, `#`…), as the language says it.
	pub kind:      &'static str,
	/// Its name.
	pub name:      String,
	/// Enclosing container (e.g. `impl Foo`, `class Bar`).
	pub container: Option<String>,
	/// Its line (0-based).
	pub line:      usize,
	/// Its column (0-based, in characters).
	pub column:    usize,
}

impl From<DocumentSymbol> for Symbol {
	fn from(sym: DocumentSymbol) -> Self {
		Self {
			kind:      sym.kind.label(),
			name:      sym.name,
			container: sym.container,
			line:      sym.line as usize,
			column:    sym.column as usize,
		}
	}
}

/// The outline of `doc`: prefers the Tree-sitter AST outline when a fresh
/// syntax tree is available, falling back to the heuristic line scanner for
/// unsupported languages or while parsing.
pub fn outline_doc(doc: &aiden_code::Document, markdown: bool) -> Vec<Symbol> {
	if let Some(roots) = doc.ast_outline()
		&& !roots.is_empty()
	{
		return aiden_ast::flatten(&roots)
			.into_iter()
			.take(400)
			.map(|(_, sym)| Symbol {
				kind:      sym.kind.short_label(),
				name:      sym.name.clone(),
				container: sym.detail.clone(),
				line:      sym.start_line,
				column:    0,
			})
			.collect();
	}
	outline(&doc.text, markdown)
}

/// Extracts rich [`DocumentSymbol`]s for `text` at `path` using the built-in
/// [`HeuristicSymbolProvider`].
pub fn document_symbols(path: &Path, text: &Rope) -> Vec<DocumentSymbol> {
	document_symbols_with(path, text, &HeuristicSymbolProvider)
}

/// Extracts [`DocumentSymbol`]s using an explicit [`DocumentSymbolProvider`]
/// (allowing Tree-sitter or LSP providers to plug in seamlessly).
pub fn document_symbols_with(
	path: &Path,
	text: &Rope,
	provider: &dyn DocumentSymbolProvider,
) -> Vec<DocumentSymbol> {
	let path_str = path.to_string_lossy();
	let content = text.to_string();
	provider.extract(&path_str, &content)
}

/// The outline of `text` (Markdown: its headings; otherwise language-aware
/// declarations).
pub fn outline(text: &Rope, markdown: bool) -> Vec<Symbol> {
	let content = text.to_string();
	let lang = if markdown {
		aiden_files::symbols::Language::Markdown
	} else {
		aiden_files::symbols::Language::Generic
	};
	aiden_files::symbols::extract_for_language(lang, &content)
		.into_iter()
		.map(Symbol::from)
		.collect()
}

/// The symbol line `line` is in: the last one at or above it.
pub fn current(symbols: &[Symbol], line: usize) -> Option<usize> {
	symbols.iter().rposition(|s| s.line <= line)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn names(text: &str, markdown: bool) -> Vec<(&'static str, String, usize)> {
		outline(&Rope::from(text), markdown)
			.into_iter()
			.map(|s| (s.kind, s.name, s.line))
			.collect()
	}

	#[test]
	fn rust_declarations_list_with_their_lines_and_locals_stay_out() {
		let text = "use std::fmt;\n\npub enum Task {\n    A,\n}\n\nimpl Display for Job<'_> {\n    \
		            fn fmt(&self) {\n            fn local() {}\n    }\n}\npub(crate) async fn \
		            main() {}\n";
		assert_eq!(names(text, false), vec![
			("enum", String::from("Task"), 2),
			("impl", String::from("Display for Job<'_>"), 6),
			("fn", String::from("fmt"), 7),
			("fn", String::from("main"), 11),
		]);
	}

	#[test]
	fn other_languages_name_their_functions_and_classes() {
		let text = "export default class Queue {\n}\ndef run(x):\n  pass\nfunc main() {\n}\n";
		assert_eq!(names(text, false), vec![
			("class", String::from("Queue"), 0),
			("fn", String::from("run"), 2),
			("fn", String::from("main"), 4),
		]);
	}

	#[test]
	fn markdown_lists_headings_but_not_fenced_hashes() {
		let text = "# Field notes\ntext\n```sh\n# not a heading\n```\n## Lists ##\n#nospace\n";
		assert_eq!(names(text, true), vec![
			("#", String::from("Field notes"), 0),
			("#", String::from("Lists"), 5),
		]);
	}

	#[test]
	fn the_current_symbol_is_the_last_at_or_above_the_line() {
		let symbols = outline(&Rope::from("fn a() {}\n\nfn b() {}\n"), false);
		assert_eq!(current(&symbols, 0), Some(0));
		assert_eq!(current(&symbols, 1), Some(0));
		assert_eq!(current(&symbols, 2), Some(1));
		assert_eq!(current(&[], 3), None);
	}
}
