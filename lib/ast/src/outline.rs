//! Hierarchical symbol outline extracted from tree-sitter syntax trees.
//!
//! Adapted from `/work/pi/crates/ast/src/outline.rs` and extended with
//! recursive children, selection ranges, and Markdown headings so editors can
//! drive both outline pickers and breadcrumb dropdowns from one model.

use std::ops::Range;

use serde::Serialize;

#[cfg(native)]
use crate::{Lang, text::SourceText};

/// Semantic category of an outline symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SymbolKind {
	/// Module (`mod`, file module).
	Module,
	/// Namespace.
	Namespace,
	/// Package declaration.
	Package,
	/// Class.
	Class,
	/// Struct / union.
	Struct,
	/// Enum.
	Enum,
	/// Interface / protocol.
	Interface,
	/// Trait.
	Trait,
	/// Implementation block (`impl Foo`, `impl Trait for Foo`).
	Impl,
	/// Top-level or free function.
	Function,
	/// Method on a type or class.
	Method,
	/// Constructor (`new`, `constructor`, `__init__`).
	Constructor,
	/// Property.
	Property,
	/// Struct field.
	Field,
	/// Enum variant / member.
	EnumMember,
	/// Variable.
	Variable,
	/// Constant / static.
	Constant,
	/// Type alias / definition.
	TypeAlias,
	/// Macro definition.
	Macro,
	/// Markdown heading.
	Heading,
}

impl SymbolKind {
	/// Short display label used in outlines and breadcrumbs (`fn`, `struct`, …).
	pub const fn short_label(self) -> &'static str {
		match self {
			Self::Module => "mod",
			Self::Namespace => "ns",
			Self::Package => "pkg",
			Self::Class => "class",
			Self::Struct => "struct",
			Self::Enum => "enum",
			Self::Interface => "interface",
			Self::Trait => "trait",
			Self::Impl => "impl",
			Self::Function => "fn",
			Self::Method => "fn",
			Self::Constructor => "new",
			Self::Property => "prop",
			Self::Field => "field",
			Self::EnumMember => "variant",
			Self::Variable => "let",
			Self::Constant => "const",
			Self::TypeAlias => "type",
			Self::Macro => "macro",
			Self::Heading => "#",
		}
	}
}

/// One symbol in a file's hierarchical outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineSymbol {
	/// Semantic kind.
	pub kind:            SymbolKind,
	/// Display name (e.g. `parse`, `Display for Job`).
	pub name:            String,
	/// Optional signature / detail snippet.
	pub detail:          Option<String>,
	/// Byte range of the symbol's name identifier (for jumping / selection).
	pub selection_range: Range<usize>,
	/// Byte range of the entire declaration node.
	pub full_range:      Range<usize>,
	/// 0-based start line.
	pub start_line:      usize,
	/// 0-based end line (inclusive).
	pub end_line:        usize,
	/// Nested member/child symbols.
	pub children:        Vec<Self>,
}

/// Extracts the hierarchical [`OutlineSymbol`] tree for `tree` over `text`.
#[cfg(native)]
pub fn outline(tree: &tree_sitter::Tree, text: &impl SourceText, lang: Lang) -> Vec<OutlineSymbol> {
	let root = tree.root_node();
	if lang == Lang::Markdown {
		return markdown_outline(root, text);
	}
	let mut items = Vec::new();
	let mut cursor = root.walk();
	for child in root.named_children(&mut cursor) {
		collect_symbols(child, text, false, &mut items);
	}
	items
}

/// Flattens a hierarchical outline into depth-first order with `(depth,
/// &symbol)`.
pub fn flatten(symbols: &[OutlineSymbol]) -> Vec<(usize, &OutlineSymbol)> {
	fn walk<'a>(
		items: &'a [OutlineSymbol],
		depth: usize,
		out: &mut Vec<(usize, &'a OutlineSymbol)>,
	) {
		for item in items {
			out.push((depth, item));
			walk(&item.children, depth + 1, out);
		}
	}
	let mut out = Vec::new();
	walk(symbols, 0, &mut out);
	out
}

#[cfg(native)]
fn collect_symbols(
	node: tree_sitter::Node<'_>,
	text: &impl SourceText,
	in_container: bool,
	out: &mut Vec<OutlineSymbol>,
) {
	let kind = node.kind();
	if kind.contains("comment") || is_import_kind(kind) {
		return;
	}

	// Unwrap export / decorator / template / attribute wrappers.
	if kind.starts_with("export") {
		if let Some(decl) = node.child_by_field_name("declaration") {
			let start = out.len();
			collect_symbols(decl, text, in_container, out);
			for sym in &mut out[start..] {
				sym.full_range = node.start_byte()..node.end_byte();
				sym.start_line = node.start_position().row;
			}
			return;
		}
		let mut cursor = node.walk();
		for child in node.named_children(&mut cursor) {
			if !child.kind().contains("clause") {
				collect_symbols(child, text, in_container, out);
			}
		}
		return;
	}

	if matches!(kind, "decorated_definition" | "template_declaration" | "attributed_declaration")
		&& let Some(def) = node
			.child_by_field_name("definition")
			.or_else(|| last_named_child(node))
	{
		let start = out.len();
		collect_symbols(def, text, in_container, out);
		for sym in &mut out[start..] {
			sym.full_range = node.start_byte()..node.end_byte();
			sym.start_line = node.start_position().row;
		}
		return;
	}

	if kind == "expression_statement"
		&& let Some(inner) = node.named_child(0)
	{
		if inner.kind() == "assignment" && !in_container {
			collect_symbols(inner, text, in_container, out);
		}
		return;
	}

	// Rust / JS / Go / Python / C / Java declarations.
	let sym_kind = if in_container {
		member_symbol_kind(kind).or_else(|| top_symbol_kind(kind, node, text))
	} else {
		top_symbol_kind(kind, node, text)
	};
	let Some(mut sym_kind) = sym_kind else {
		// Recurse into anonymous wrapper containers (e.g. Go `type_declaration`
		// holding `type_spec`, C `linkage_specification`).
		if matches!(kind, "linkage_specification" | "preproc_ifdef" | "preproc_if" | "declaration") {
			let mut cursor = node.walk();
			for child in node.named_children(&mut cursor) {
				collect_symbols(child, text, in_container, out);
			}
		}
		return;
	};

	let (name, selection_range) = if kind == "impl_item" {
		impl_name_and_range(node, text)
	} else {
		entry_name_and_range(node, text).unwrap_or_else(|| {
			let first = first_line(node, text);
			let end = (node.start_byte() + first.len()).min(node.end_byte());
			(first, node.start_byte()..end)
		})
	};
	if name.is_empty() {
		return;
	}

	if matches!(sym_kind, SymbolKind::Function | SymbolKind::Method) && in_container {
		sym_kind = if matches!(name.as_str(), "constructor" | "__init__" | "new" | "init") {
			SymbolKind::Constructor
		} else {
			SymbolKind::Method
		};
	}

	// Go `type Foo struct { ... }` / `type Bar interface { ... }` refinements.
	if kind == "type_declaration" || kind == "type_spec" {
		let mut cursor = node.walk();
		for child in node.named_children(&mut cursor) {
			match child.kind() {
				"struct_type" => sym_kind = SymbolKind::Struct,
				"interface_type" => sym_kind = SymbolKind::Interface,
				"type_spec" => {
					collect_symbols(child, text, in_container, out);
					return;
				},
				_ => {},
			}
		}
	}

	let detail = signature_detail(node, text);
	let mut children = Vec::new();
	if let Some(body) = find_body(node) {
		let child_in_container = matches!(
			sym_kind,
			SymbolKind::Class
				| SymbolKind::Struct
				| SymbolKind::Enum
				| SymbolKind::Interface
				| SymbolKind::Trait
				| SymbolKind::Impl
		);
		let mut cursor = body.walk();
		for child in body.named_children(&mut cursor) {
			collect_symbols(child, text, child_in_container, &mut children);
		}
	}

	let start_line = node.start_position().row;
	let mut end_line = node.end_position().row;
	if node.end_position().column == 0 && end_line > start_line {
		end_line -= 1;
	}

	out.push(OutlineSymbol {
		kind: sym_kind,
		name,
		detail,
		selection_range,
		full_range: node.start_byte()..node.end_byte(),
		start_line,
		end_line,
		children,
	});
}

#[cfg(native)]
fn find_body(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
	if let Some(body) = node.child_by_field_name("body") {
		return Some(body);
	}
	let mut cursor = node.walk();
	for child in node.named_children(&mut cursor) {
		let k = child.kind();
		if k.ends_with("body")
			|| k.ends_with("_list")
			|| matches!(k, "block" | "declaration_list" | "struct_type" | "interface_type")
		{
			// For Go `struct_type`, descend into its `field_declaration_list`.
			if k == "struct_type" {
				let mut inner = child.walk();
				if let Some(fields) = child
					.named_children(&mut inner)
					.find(|c| c.kind() == "field_declaration_list")
				{
					return Some(fields);
				}
			}
			return Some(child);
		}
	}
	None
}

#[cfg(native)]
fn last_named_child(node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
	node
		.named_child_count()
		.checked_sub(1)
		.and_then(|idx| node.named_child(idx as u32))
}

#[cfg(native)]
fn is_import_kind(kind: &str) -> bool {
	kind.contains("import")
		|| matches!(
			kind,
			"use_declaration" | "using_directive" | "preproc_include" | "extern_crate_declaration"
		)
}

#[cfg(native)]
fn top_symbol_kind(
	kind: &str,
	node: tree_sitter::Node<'_>,
	text: &impl SourceText,
) -> Option<SymbolKind> {
	Some(match kind {
		k if k.contains("namespace") || k == "internal_module" => SymbolKind::Namespace,
		k if k.contains("package") => SymbolKind::Package,
		"mod_item" | "module_definition" => SymbolKind::Module,
		"trait_item" => SymbolKind::Trait,
		"impl_item" => SymbolKind::Impl,
		k if k.contains("interface") || k.contains("protocol") => SymbolKind::Interface,
		k if k.contains("enum") => SymbolKind::Enum,
		k if k.contains("struct") || k == "union_item" || k == "union_specifier" => {
			SymbolKind::Struct
		},
		k if k.contains("class") || k == "object_declaration" => SymbolKind::Class,
		"macro_definition" => SymbolKind::Macro,
		k if k.contains("type_alias")
			|| k == "type_item"
			|| k == "type_declaration"
			|| k == "type_spec"
			|| k == "type_definition" =>
		{
			SymbolKind::TypeAlias
		},
		k if k.contains("function") || k.contains("method") => SymbolKind::Function,
		"const_item" | "const_declaration" | "static_item" => SymbolKind::Constant,
		"lexical_declaration"
		| "variable_declaration"
		| "var_declaration"
		| "let_declaration"
		| "property_declaration"
		| "assignment" => {
			let head = text.slice(node.start_byte()..node.end_byte());
			if head.trim_start().starts_with("const ") {
				SymbolKind::Constant
			} else {
				SymbolKind::Variable
			}
		},
		_ => return None,
	})
}

#[cfg(native)]
fn member_symbol_kind(kind: &str) -> Option<SymbolKind> {
	Some(match kind {
		k if k.contains("enum_variant")
			|| k == "enumerator"
			|| k == "enum_assignment"
			|| k == "enum_member_declaration" =>
		{
			SymbolKind::EnumMember
		},
		k if k.contains("constructor") => SymbolKind::Constructor,
		k if k.contains("method") || k.contains("function") => SymbolKind::Method,
		k if k.contains("property") || k == "public_field_definition" => SymbolKind::Property,
		k if k.contains("field") => SymbolKind::Field,
		"const_item" | "associated_type" | "type_item" => SymbolKind::TypeAlias,
		_ => return None,
	})
}

#[cfg(native)]
fn impl_name_and_range(
	node: tree_sitter::Node<'_>,
	text: &impl SourceText,
) -> (String, Range<usize>) {
	let ty = node.child_by_field_name("type");
	let tr = node.child_by_field_name("trait");
	match (tr, ty) {
		(Some(tr), Some(ty)) => {
			let tr_text = text.slice(tr.start_byte()..tr.end_byte());
			let ty_text = text.slice(ty.start_byte()..ty.end_byte());
			(format!("{tr_text} for {ty_text}"), ty.start_byte()..ty.end_byte())
		},
		(None, Some(ty)) => {
			(text.slice(ty.start_byte()..ty.end_byte()).into_owned(), ty.start_byte()..ty.end_byte())
		},
		_ => (first_line(node, text), node.start_byte()..node.end_byte()),
	}
}

#[cfg(native)]
fn entry_name_and_range(
	node: tree_sitter::Node<'_>,
	text: &impl SourceText,
) -> Option<(String, Range<usize>)> {
	for field in ["name", "declarator", "left", "pattern", "type"] {
		let Some(mut child) = node.child_by_field_name(field) else {
			continue;
		};
		while let Some(inner) = child
			.child_by_field_name("declarator")
			.or_else(|| child.child_by_field_name("name"))
		{
			child = inner;
		}
		let name = text
			.slice(child.start_byte()..child.end_byte())
			.trim()
			.to_owned();
		if !name.is_empty() {
			return Some((name, child.start_byte()..child.end_byte()));
		}
	}
	let mut cursor = node.walk();
	let declarator = node.named_children(&mut cursor).find(|c| {
		c.kind().contains("declarator")
			|| c.kind().contains("spec")
			|| c.kind() == "identifier"
			|| c.kind() == "type_identifier"
			|| c.kind() == "field_identifier"
	})?;
	entry_name_and_range(declarator, text).or_else(|| {
		let name = text
			.slice(declarator.start_byte()..declarator.end_byte())
			.trim()
			.to_owned();
		(!name.is_empty()).then_some((name, declarator.start_byte()..declarator.end_byte()))
	})
}

#[cfg(native)]
fn signature_detail(node: tree_sitter::Node<'_>, text: &impl SourceText) -> Option<String> {
	let end = node
		.child_by_field_name("body")
		.map_or_else(|| node.end_byte(), |b| b.start_byte())
		.max(node.start_byte());
	let slice = text.slice(node.start_byte()..end);
	let line = slice.lines().find(|l| !l.trim().is_empty())?;
	let cleaned = line.trim().trim_end_matches(['{', ':']).trim_end();
	(!cleaned.is_empty()).then(|| cleaned.to_owned())
}

#[cfg(native)]
fn first_line(node: tree_sitter::Node<'_>, text: &impl SourceText) -> String {
	text
		.slice(node.start_byte()..node.end_byte())
		.lines()
		.next()
		.unwrap_or_default()
		.trim()
		.to_owned()
}

/// Extracts ATX headings from a Markdown tree into a flat/nested outline.
#[cfg(native)]
fn markdown_outline(root: tree_sitter::Node<'_>, text: &impl SourceText) -> Vec<OutlineSymbol> {
	fn walk(node: tree_sitter::Node<'_>, text: &impl SourceText, out: &mut Vec<OutlineSymbol>) {
		if node.kind() == "atx_heading" {
			let raw = text.slice(node.start_byte()..node.end_byte());
			let trimmed = raw.trim();
			let name = trimmed
				.trim_start_matches('#')
				.trim()
				.trim_end_matches('#')
				.trim();
			if !name.is_empty() {
				let start_line = node.start_position().row;
				out.push(OutlineSymbol {
					kind: SymbolKind::Heading,
					name: name.to_owned(),
					detail: Some(trimmed.to_owned()),
					selection_range: node.start_byte()..node.end_byte(),
					full_range: node.start_byte()..node.end_byte(),
					start_line,
					end_line: start_line,
					children: Vec::new(),
				});
			}
			return;
		}
		let mut cursor = node.walk();
		for child in node.named_children(&mut cursor) {
			walk(child, text, out);
		}
	}
	let mut out = Vec::new();
	walk(root, text, &mut out);
	out
}
