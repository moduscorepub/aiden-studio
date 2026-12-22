//! `ui!` lowering: turns the markup grammar into retained/patch operations on
//! `Document` of the UI crate whose path leads the input (`aiden_ui::ui!`
//! passes `$crate`).

use proc_macro2::{Ident, Spacing, Span, TokenStream as TokenStream2, TokenTree};
use quote::{format_ident, quote};
use aiden_input::EventKind;
use syn::{
	Expr, LitStr, Token,
	parse::{ParseStream, Parser as _},
};

use crate::markup::{Attr, AttrValue, Child, Control, Element, NameKind, Parser};

#[path = "patch_ui.rs"]
mod patch_ui;

/// Expands a `ui!` invocation, `krate; retain doc, parent => <root/>` or
/// `krate; patch doc, root => <root/>`, where `krate` is the UI crate's path
/// that every emitted item is named through.
pub fn expand(input: TokenStream2) -> syn::Result<TokenStream2> {
	let mut tokens: Vec<TokenTree> = input.into_iter().collect();
	let Some(semi) = tokens.iter().position(|token| is_punct(token, ';')) else {
		return Err(syn::Error::new(
			Span::call_site(),
			"expected the UI crate's path and `;` first; call `ui!` through `aiden_ui::ui!`",
		));
	};
	let krate = tokens.drain(..=semi).take(semi).collect::<TokenStream2>();
	let Some(TokenTree::Ident(mode)) = tokens.first() else {
		return Err(syn::Error::new(
			Span::call_site(),
			"expected `ui!(retain doc, parent => …)` or `ui!(patch doc, root => …)`",
		));
	};
	if (mode != "patch" && mode != "retain")
		|| tokens.get(1).is_none_or(|token| is_punct(token, ','))
	{
		return Err(syn::Error::new(
			mode.span(),
			"expected `ui!(retain doc, parent => …)` or `ui!(patch doc, root => …)`",
		));
	}
	let retain = mode == "retain";
	patch_ui::expand(&tokens[1..], &krate, retain)
}

fn is_punct(token: &TokenTree, ch: char) -> bool {
	matches!(token, TokenTree::Punct(punct) if punct.as_char() == ch)
}

/// Splits `document, node => markup` when a top-level `=>` precedes the first
/// `<`; `None` means no context was given.
fn split_context(tokens: &[TokenTree]) -> syn::Result<Option<(Expr, Expr, TokenStream2)>> {
	let markup_start = tokens
		.iter()
		.position(|token| is_punct(token, '<'))
		.unwrap_or(tokens.len());
	let Some(arrow) = (0..markup_start).find(|&at| {
		matches!(&tokens[at], TokenTree::Punct(punct) if punct.as_char() == '=' && punct.spacing() == Spacing::Joint)
			&& tokens.get(at + 1).is_some_and(|token| is_punct(token, '>'))
	}) else {
		return Ok(None);
	};
	let head = tokens[..arrow].iter().cloned().collect::<TokenStream2>();
	let context = |input: ParseStream<'_>| -> syn::Result<(Expr, Expr)> {
		let ui = input.parse()?;
		input.parse::<Token![,]>()?;
		let parent = input.parse()?;
		Ok((ui, parent))
	};
	let (ui, parent) = context.parse2(head).map_err(|error| {
		let span = if arrow == 0 {
			tokens[arrow].span()
		} else {
			error.span()
		};
		syn::Error::new(span, format!("expected document, node => markup: {error}"))
	})?;
	Ok(Some((ui, parent, tokens[arrow + 2..].iter().cloned().collect())))
}

/// Attribute routing shared by elements and component roots.
enum Role<'a> {
	/// `ref=name`.
	Ref,
	/// Applied to the node (component: `Handle::root`).
	Node(NodeAttr<'a>),
	/// Element: `set_attr`; component: builder setter.
	Other,
}

/// Attributes applied to a node for both elements and components.
enum NodeAttr<'a> {
	Class,
	Style,
	Property(Ident),
	Variable(&'a str),
	SyncValue,
	Flip,
	/// `retain="fragment"|"windowed"` (or `{Retention}`): the node's paint
	/// retention, set by itself, never implied by `memo`.
	Retain,
	Toggle(&'a str),
	On(Ident),
	/// DOM attributes that always belong to the root node (`id`, `role`,
	/// `data-*`, `aria-*`), even on component tags.
	Attr,
}

fn role(attr: &Attr) -> syn::Result<Role<'_>> {
	Ok(match (attr.ns.as_deref(), attr.name.as_str()) {
		(None, "ref") => Role::Ref,
		(None, "class") => Role::Node(NodeAttr::Class),
		(None, "style") => Role::Node(NodeAttr::Style),
		(Some("style"), name) if name.starts_with("--") => Role::Node(NodeAttr::Variable(name)),
		(Some("style"), name) => {
			let property = aiden_css::Property::from_name(name).ok_or_else(|| {
				syn::Error::new(attr.name_span, format!("unknown CSS property `{name}`"))
			})?;
			if property.is_shorthand() {
				return Err(syn::Error::new(
					attr.name_span,
					format!("`style:{name}` is a shorthand; bind its longhands instead"),
				));
			}
			Role::Node(NodeAttr::Property(Ident::new(property.rust_name(), attr.name_span)))
		},
		(None, "flip") => Role::Node(NodeAttr::Flip),
		(None, "retain") => Role::Node(NodeAttr::Retain),
		(Some("value"), "sync") => Role::Node(NodeAttr::SyncValue),
		(None, name)
			if name == "id"
				|| name == "role"
				|| name.starts_with("data-")
				|| name.starts_with("aria-") =>
		{
			Role::Node(NodeAttr::Attr)
		},
		(Some("class"), class) => Role::Node(NodeAttr::Toggle(class)),
		(Some("on"), event) => Role::Node(NodeAttr::On(event_kind(event, attr.name_span)?)),
		(None, _) => Role::Other,
		(Some(ns), _) => {
			return Err(syn::Error::new(
				attr.span,
				format!("unknown attribute namespace `{ns}:`; expected `on:`, `class:` or `style:`"),
			));
		},
	})
}

/// `on:<name>` → the `EventKind` variant (its `Debug` name) whose DOM name is
/// `name`.
fn event_kind(name: &str, span: Span) -> syn::Result<Ident> {
	EventKind::ALL
		.iter()
		.find(|kind| kind.dom_name() == name)
		.map(|kind| Ident::new(&format!("{kind:?}"), span))
		.ok_or_else(|| {
			let known = EventKind::ALL
				.iter()
				.map(|kind| kind.dom_name())
				.collect::<Vec<_>>()
				.join(", ");
			syn::Error::new(span, format!("unknown event `on:{name}`; expected one of: {known}"))
		})
}

/// `name` as an identifier at `span`, or `None` for keywords and non-idents.
fn rust_ident(name: &str, span: Span) -> Option<Ident> {
	let mut ident = syn::parse_str::<Ident>(name).ok()?;
	ident.set_span(span);
	Some(ident)
}

/// Converts a kebab-case markup name into the matching CamelCase variant.
fn camel(name: &str, span: Span) -> syn::Result<Ident> {
	let mut variant = String::with_capacity(name.len());
	for part in name.split('-') {
		let mut chars = part.chars();
		let Some(first) = chars.next() else {
			return Err(syn::Error::new(span, "empty name segment"));
		};
		variant.extend(first.to_uppercase());
		variant.push_str(chars.as_str());
	}
	rust_ident(&variant, span)
		.ok_or_else(|| syn::Error::new(span, format!("`{name}` does not map to a Rust identifier")))
}

/// Builder setter for a component attribute: kebab → `snake_case`, keywords
/// as raw identifiers.
fn setter_ident(attr: &Attr) -> syn::Result<Ident> {
	let name = attr.name.replace('-', "_");
	if let Some(ident) = rust_ident(&name, attr.span) {
		return Ok(ident);
	}
	if matches!(name.as_str(), "self" | "Self" | "super" | "crate" | "_") || name.starts_with("r#") {
		return Err(syn::Error::new(
			attr.span,
			format!("`{}` cannot be a component setter", attr.name),
		));
	}
	Ok(Ident::new_raw(&name, attr.span))
}

/// Value tokens for `set_attr` and setters: flag → `true`, string / bare →
/// string literal, `{expr}` → `expr`.
fn attr_value(attr: &Attr) -> TokenStream2 {
	match &attr.value {
		AttrValue::Flag => quote!(true),
		AttrValue::String(literal) | AttrValue::Bare(literal) => quote!(#literal),
		AttrValue::Expr(expr) => quote!(#expr),
	}
}

/// Lowers `class`, `class:*`, `style`, and `on:*` onto `node`.
fn node_attr(
	krate: &TokenStream2,
	ui: &Ident,
	node: &Ident,
	attr: &Attr,
	kind: &NodeAttr<'_>,
) -> syn::Result<TokenStream2> {
	match (kind, &attr.value) {
		(NodeAttr::Flip, AttrValue::Expr(expr)) => Ok(quote!(#ui.set_flip(#node, Some(#expr));)),
		(NodeAttr::SyncValue, AttrValue::Expr(expr)) => {
			if let Expr::Tuple(pair) = syn::parse2::<Expr>(expr.clone())? {
				if pair.elems.len() != 2 {
					return Err(syn::Error::new(attr.span, "value:sync takes a value or (key, value)"));
				}
				let key = &pair.elems[0];
				let value = &pair.elems[1];
				Ok(quote!(#ui.sync_input_value(#node,&(#key),(#value).as_ref());))
			} else {
				Ok(quote!(#ui.sync_input_value(#node,None,(#expr).as_ref());))
			}
		},
		(NodeAttr::SyncValue | NodeAttr::Flip, _) => {
			Err(syn::Error::new(attr.span, "expected a dynamic expression"))
		},
		(NodeAttr::Retain, AttrValue::String(literal) | AttrValue::Bare(literal)) => {
			let retention = retention(krate, literal)?;
			Ok(quote!(#ui.set_retention(#node, #retention);))
		},
		(NodeAttr::Retain, AttrValue::Expr(expr)) => Ok(quote!(#ui.set_retention(#node, #expr);)),
		(NodeAttr::Retain, AttrValue::Flag) => Err(syn::Error::new(
			attr.span,
			"`retain` takes \"fragment\", \"windowed\" or a `{Retention}` expression",
		)),
		(NodeAttr::Class, AttrValue::String(literal) | AttrValue::Bare(literal)) => Ok(literal
			.value()
			.split_whitespace()
			.map(|class| {
				let class = LitStr::new(class, literal.span());
				quote!(#ui.add_class(#node, #class);)
			})
			.collect()),
		(NodeAttr::Class, AttrValue::Expr(expr)) => {
			Ok(quote!(#ui.add_classes(#node, (#expr).as_ref());))
		},
		(NodeAttr::Style, AttrValue::String(literal) | AttrValue::Bare(literal)) => {
			Ok(quote!(#ui.set_style(#node, #literal);))
		},
		(NodeAttr::Style, AttrValue::Expr(expr)) => Ok(quote!(#ui.set_style(#node, #expr);)),
		(NodeAttr::Property(property), AttrValue::Expr(expr)) => {
			Ok(quote!(#ui.patch_property(#node, #krate::css::Property::#property, #expr);))
		},
		(NodeAttr::Variable(name), AttrValue::Expr(expr)) => {
			Ok(quote!(#ui.patch_property(#node, #name, #expr);))
		},
		(NodeAttr::Property(_) | NodeAttr::Variable(_), _) => Err(syn::Error::new(
			attr.span,
			"style bindings require an expression, e.g. `style:width={width}`",
		)),
		(NodeAttr::Class | NodeAttr::Style, AttrValue::Flag) => {
			Err(syn::Error::new(attr.span, format!("`{}` needs a value", attr.name)))
		},
		(NodeAttr::Toggle(class), AttrValue::Flag) => {
			let class = LitStr::new(class, attr.name_span);
			Ok(quote!(#ui.toggle_class(#node, #class, true);))
		},
		(NodeAttr::Toggle(class), AttrValue::Expr(expr)) => {
			let class = LitStr::new(class, attr.name_span);
			Ok(quote!(#ui.toggle_class(#node, #class, #expr);))
		},
		(NodeAttr::Toggle(class), AttrValue::String(_) | AttrValue::Bare(_)) => {
			Err(syn::Error::new(attr.span, format!("`class:{class}` takes a `{{bool}}` expression")))
		},
		(NodeAttr::On(kind), AttrValue::Expr(handler)) => {
			Ok(quote!(#ui.on(#node, #krate::EventKind::#kind, #handler);))
		},
		(NodeAttr::On(_), _) => Err(syn::Error::new(
			attr.span,
			format!("`on:{0}` takes a handler, like `on:{0}={{|doc, ev| …}}`", attr.name),
		)),
		(NodeAttr::Attr, value) => {
			let name = LitStr::new(&attr.name, attr.name_span);
			let value = match value {
				AttrValue::Flag => quote!(true),
				AttrValue::String(literal) | AttrValue::Bare(literal) => quote!(#literal),
				AttrValue::Expr(expr) => quote!(#expr),
			};
			Ok(quote!(#ui.set_attr(#node, #name, #value);))
		},
	}
}

/// The `Retention` constant a `retain="…"` literal names.
fn retention(krate: &TokenStream2, literal: &LitStr) -> syn::Result<TokenStream2> {
	match literal.value().as_str() {
		"fragment" => Ok(quote!(#krate::Retention::FRAGMENT)),
		"windowed" => Ok(quote!(#krate::Retention::WINDOWED)),
		other => Err(syn::Error::new(
			literal.span(),
			format!("`retain` takes \"fragment\" or \"windowed\", not \"{other}\""),
		)),
	}
}

#[cfg(test)]
mod tests {
	use syn::parse2;

	use super::*;

	/// Expands `input` as `aiden_ui::ui!` does outside `aiden_ui`.
	fn expand(input: TokenStream2) -> syn::Result<TokenStream2> {
		super::expand(quote!(::aiden_ui; #input))
	}

	#[track_caller]
	fn expand_error(input: TokenStream2) -> String {
		expand(input)
			.expect_err("markup should be rejected")
			.to_string()
	}

	#[test]
	fn expands_retain_and_patch_forms_as_valid_expressions() {
		for input in [
			quote!(retain &mut doc, parent => <div class="a  b" class:on={active} style="gap:4px" on:click={handler} aria-expanded={open} hidden title=hi data-n=3 w=50%/>),
			quote!(patch &mut doc, root => <div ref={&mut slot}>"ok"{sub}</div>),
		] {
			let actual = expand(input).expect("markup should expand");
			parse2::<Expr>(actual).expect("expansion should be a Rust expression");
		}
	}

	#[test]
	fn points_out_mismatched_closer() {
		let error = expand_error(quote!(retain doc, parent => <div></span>));
		assert!(error.contains("mismatched closing tag: expected </div>, found </span>"));
	}

	#[test]
	fn rejects_unkeyed_retained_loop_with_the_keyed_form() {
		let error = expand_error(quote!(retain doc, parent => <ul>for item in items { <li/> }</ul>));
		assert!(error.contains("for item in items, key = item.id {"), "{error}");
	}

	#[test]
	fn accepts_every_event_kind_by_dom_name() {
		for kind in EventKind::ALL {
			let markup = format!("retain doc, parent => <div on:{}={{h}}/>", kind.dom_name());
			let markup = markup
				.parse::<TokenStream2>()
				.expect("markup should tokenize");
			let expanded = expand(markup).expect("every event kind should expand");
			let variant = format!(":: aiden_ui :: EventKind :: {kind:?} ,");
			assert!(expanded.to_string().contains(&variant), "{kind:?}");
		}
	}

	#[test]
	fn names_items_through_the_given_crate_path() {
		let expanded = super::expand(quote!(my::ui; retain doc, parent => <b on:click={h}/>))
			.expect("should expand");
		let text = expanded.to_string();
		assert!(text.contains("my :: ui :: Document"));
		assert!(text.contains("my :: ui :: EventKind :: Click"));
		assert!(!text.contains("aiden_ui"));
		let error =
			super::expand(quote!(retain doc, parent => <b/>)).expect_err("a path is required");
		assert!(error.to_string().contains("expected the UI crate's path"));
	}

	#[test]
	fn rejects_unknown_event_names() {
		let error = expand_error(quote!(retain doc, parent => <div on:hover={h}/>));
		assert!(error.contains("unknown event `on:hover`"));
	}

	#[test]
	fn rejects_legacy_mount_and_deferred_forms() {
		for input in [quote!(doc, parent => <div/>), quote!(<div/>), quote!(retain, parent => <div/>)]
		{
			assert!(
				expand_error(input).contains("expected `ui!(retain doc, parent =>"),
				"legacy ui! should be rejected",
			);
		}
	}

	#[test]
	fn rejects_bare_text() {
		let error = expand_error(quote!(retain doc, parent => <p>hello</p>));
		assert!(error.contains("text content must be a string literal or {expr}"));
	}

	#[test]
	fn rejects_unknown_namespaces_and_valueless_handlers() {
		assert!(
			expand_error(quote!(retain doc, parent => <div foo:bar=1/>))
				.contains("unknown attribute namespace `foo:`")
		);
		assert!(
			expand_error(quote!(retain doc, parent => <div on:click/>))
				.contains("on: needs a handler or typed action")
		);
		assert!(
			expand_error(quote!(retain doc, parent => <div class:on="yes"/>))
				.contains("takes a `{bool}` expression")
		);
		assert!(
			expand_error(quote!(retain doc, parent => <div ref=slot/>))
				.contains("patch markup takes `ref={&mut slot}`")
		);
	}

	#[test]
	fn rejects_multiple_roots_and_bad_context() {
		assert!(
			expand_error(quote!(retain doc, parent => <div/><div/>))
				.contains("expected a single retained root")
		);
		assert!(
			expand_error(quote!(retain doc => <div/>)).contains("expected document, node => markup")
		);
	}

	#[test]
	fn retained_markup_rejects_mixed_props_and_stray_row_templates() {
		assert!(
			expand_error(quote!(retain doc, parent => <div><Card props={p} title={t}/></div>))
				.contains("either props={…} or named props")
		);
		assert!(
			expand_error(quote!(retain doc, parent => <ul>|index, key| <li/></ul>))
				.contains("one child of <VirtualList>")
		);
		assert!(
			expand_error(
				quote!(retain doc, parent => <VirtualList rows={r} estimate={e} selection={s}/>)
			)
			.contains("`|index, key| <row/>` template")
		);
		assert!(
			expand_error(quote!(retain doc, parent => <div bind:href={s}/>)).contains("bind:text")
		);
	}
}
