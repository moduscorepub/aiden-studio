//! Grammars linked directly into the binary; less common languages load as
//! WebAssembly modules from `rbc/aiden-grammars` (see
//! [`crate::grammar`]).

use tree_sitter::Language;

/// Bash grammar.
pub fn language_bash() -> Language {
	tree_sitter_bash::LANGUAGE.into()
}
/// C grammar.
pub fn language_c() -> Language {
	tree_sitter_c::LANGUAGE.into()
}
/// C++ grammar.
pub fn language_cpp() -> Language {
	tree_sitter_cpp::LANGUAGE.into()
}
/// CSS grammar.
pub fn language_css() -> Language {
	tree_sitter_css::LANGUAGE.into()
}
/// Diff grammar.
pub fn language_diff() -> Language {
	tree_sitter_diff::LANGUAGE.into()
}
/// Go grammar.
pub fn language_go() -> Language {
	tree_sitter_go::LANGUAGE.into()
}
/// HTML grammar.
pub fn language_html() -> Language {
	tree_sitter_html::LANGUAGE.into()
}
/// Java grammar.
pub fn language_java() -> Language {
	tree_sitter_java::LANGUAGE.into()
}
/// JavaScript grammar.
pub fn language_javascript() -> Language {
	tree_sitter_javascript::LANGUAGE.into()
}
/// JSON grammar.
pub fn language_json() -> Language {
	tree_sitter_json::LANGUAGE.into()
}
/// Markdown grammar.
pub fn language_markdown() -> Language {
	tree_sitter_md::LANGUAGE.into()
}
/// Python grammar.
pub fn language_python() -> Language {
	tree_sitter_python::LANGUAGE.into()
}
/// Regex grammar.
pub fn language_regex() -> Language {
	tree_sitter_regex::LANGUAGE.into()
}
/// Rust grammar.
pub fn language_rust() -> Language {
	tree_sitter_rust::LANGUAGE.into()
}
/// TOML grammar.
pub fn language_toml() -> Language {
	tree_sitter_toml_ng::LANGUAGE.into()
}
/// TSX grammar.
pub fn language_tsx() -> Language {
	tree_sitter_typescript::LANGUAGE_TSX.into()
}
/// TypeScript grammar.
pub fn language_typescript() -> Language {
	tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
}
/// YAML grammar.
pub fn language_yaml() -> Language {
	tree_sitter_yaml::LANGUAGE.into()
}
