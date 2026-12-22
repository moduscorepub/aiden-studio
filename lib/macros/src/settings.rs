//! `#[settings]`: a settings struct declared once per setting. Each field's
//! `= default`, doc comment, `#[side(…)]` and `#[section]` become the
//! struct's `Default` and its `aiden_settings::Schema`.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{
	Attribute, Expr, ExprLit, Fields, Ident, ItemStruct, Lit, Meta, Token, ext::IdentExt,
	parse::ParseStream,
};

/// Expands `#[settings]` on `item`.
pub fn expand(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	if !attr.is_empty() {
		return Err(syn::Error::new_spanned(attr, "#[settings] takes no arguments"));
	}
	let mut item: ItemStruct = syn::parse2(item)?;
	let Fields::Named(named) = &mut item.fields else {
		return Err(syn::Error::new(item.ident.span(), "#[settings] takes named fields"));
	};
	let schema = quote!(::aiden_settings::Schema);
	let some = quote!(::core::option::Option::Some);
	let none = quote!(::core::option::Option::None);
	let mut inits = Vec::with_capacity(named.named.len());
	let mut docs = Vec::with_capacity(named.named.len());
	let mut sides = Vec::with_capacity(named.named.len());
	let mut shared = Vec::with_capacity(named.named.len());
	for field in &mut named.named {
		let ident = field.ident.as_ref().expect("named fields are named");
		let key = ident.unraw().to_string();
		let doc = doc(&field.attrs)?
			.ok_or_else(|| syn::Error::new(ident.span(), format!("document `{key}`")))?;
		let side = side(&field.attrs)?;
		field
			.attrs
			.retain(|a| !a.path().is_ident("side") && !a.path().is_ident("section"));
		// A field compiled out (`#[cfg(desktop)]`) takes what it generates
		// with it.
		let cfgs: Vec<_> = field
			.attrs
			.iter()
			.filter(|a| a.path().is_ident("cfg"))
			.collect();
		let default = field
			.default
			.take()
			.map_or_else(|| quote!(::core::default::Default::default()), |(_, expr)| quote!(#expr));
		inits.push(quote!(#(#cfgs)* #ident: #default));
		docs.push(quote!(#(#cfgs)* [#key] => #some(#doc)));
		let side = match side {
			Side::Flags(flags) => {
				sides.push(quote!(#(#cfgs)* [#key, ..] => #some(#flags)));
				quote!(#some(#flags))
			},
			Side::Section => {
				let ty = &field.ty;
				docs.push(quote!(#(#cfgs)* [#key, rest @ ..] => <#ty as #schema>::doc(rest)));
				sides.push(quote!(#(#cfgs)* [#key, rest @ ..] => <#ty as #schema>::side(rest)));
				quote!(<#ty as #schema>::side(&[]))
			},
		};
		// The side the struct's settings share: each field's in turn, giving
		// up at the first that differs.
		shared.push(quote! {
			#(#cfgs)*
			match (shared, #side) {
				(_, #none) => return #none,
				(#some(a), #some(b)) if a != b => return #none,
				(_, side) => shared = side,
			}
		});
	}

	let name = &item.ident;
	let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
	Ok(quote! {
		#item

		impl #impl_generics ::core::default::Default for #name #ty_generics #where_clause {
			fn default() -> Self {
				Self { #(#inits,)* }
			}
		}

		impl #impl_generics #schema for #name #ty_generics #where_clause {
			fn doc(path: &[&str]) -> ::core::option::Option<&'static str> {
				match path {
					#(#docs,)*
					_ => #none,
				}
			}

			fn side(path: &[&str]) -> ::core::option::Option<::aiden_settings::Side> {
				match path {
					[] => {
						let mut shared = #none;
						#(#shared)*
						shared
					},
					#(#sides,)*
					_ => #none,
				}
			}
		}
	})
}

/// The field's doc comment as prose: lines joined by spaces, paragraphs by a
/// blank line; `None` when it has none.
fn doc(attrs: &[Attribute]) -> syn::Result<Option<String>> {
	let mut text = String::new();
	for attr in attrs.iter().filter(|a| a.path().is_ident("doc")) {
		let Meta::NameValue(meta) = &attr.meta else {
			return Err(syn::Error::new_spanned(attr, "expected `/// …`"));
		};
		let Expr::Lit(ExprLit { lit: Lit::Str(line), .. }) = &meta.value else {
			return Err(syn::Error::new_spanned(
				&meta.value,
				"#[settings] reads literal doc comments",
			));
		};
		let line = line.value();
		let line = line.trim();
		if line.is_empty() {
			if !text.is_empty() && !text.ends_with('\n') {
				text.push_str("\n\n");
			}
		} else {
			if !text.is_empty() && !text.ends_with('\n') {
				text.push(' ');
			}
			text.push_str(line);
		}
	}
	text.truncate(text.trim_end().len());
	Ok((!text.is_empty()).then_some(text))
}

/// Where a field's side comes from.
enum Side {
	/// Its `#[side(…)]` flags as a `aiden_settings::Side`; the viewer's
	/// without them.
	Flags(TokenStream),
	/// `#[section]`: its type's own `Schema`, whose fields say theirs.
	Section,
}

/// Reads the field's `#[side(host | viewer)]` or `#[section]`.
fn side(attrs: &[Attribute]) -> syn::Result<Side> {
	let flags = attrs.iter().find(|a| a.path().is_ident("side"));
	if let Some(section) = attrs.iter().find(|a| a.path().is_ident("section")) {
		section.meta.require_path_only()?;
		return flags.map_or(Ok(Side::Section), |flags| {
			Err(syn::Error::new_spanned(flags, "a #[section]'s side comes from its fields"))
		});
	}
	let Some(flags) = flags else {
		return Ok(Side::Flags(quote!(::aiden_settings::Side::VIEWER)));
	};
	flags
		.parse_args_with(|input: ParseStream<'_>| {
			let (mut host, mut viewer) = (false, false);
			loop {
				let word: Ident = input.parse()?;
				if word == "host" {
					host = true;
				} else if word == "viewer" {
					viewer = true;
				} else {
					return Err(syn::Error::new(
						word.span(),
						"expected `host`, `viewer` or `host | viewer`",
					));
				}
				if input.is_empty() {
					return Ok((host, viewer));
				}
				input.parse::<Token![|]>()?;
			}
		})
		.map(|flags| {
			Side::Flags(match flags {
				(true, true) => quote!(::aiden_settings::Side::BOTH),
				(true, false) => quote!(::aiden_settings::Side::HOST),
				_ => quote!(::aiden_settings::Side::VIEWER),
			})
		})
}
