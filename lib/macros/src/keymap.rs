//! `#[keymap]`: an enum of keymap actions declared once per action. Each
//! variant's `#[key(…)]` names its id, label, default keys and the enum's
//! own properties; the macro writes `ALL`, `DEFAULTS`, `keys`, `id`,
//! `from_id`, `label`, `english_label` and one `const fn` per property.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{
	Attribute, Expr, Fields, Ident, ItemEnum, Lit, LitStr, Token, Type, Variant,
	parse::{Parse, ParseStream},
	punctuated::Punctuated,
};

/// What `#[keymap(…)]` says about the whole enum.
struct Options {
	/// Whether its actions declare default keys (not `no_keys`).
	keyed: bool,
	/// Its properties, each a `const fn` every action answers.
	props: Vec<Prop>,
}

/// A property declared `/// doc` `name: Type` or `name: Type = default`.
struct Prop {
	docs:    Vec<Attribute>,
	name:    Ident,
	ty:      Type,
	default: Option<Expr>,
}

/// One item of `#[keymap(…)]`: `no_keys` or a property.
enum Arg {
	NoKeys,
	Prop(Box<Prop>),
}

impl Parse for Arg {
	fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
		let docs = input.call(Attribute::parse_outer)?;
		let name: Ident = input.parse()?;
		if !input.peek(Token![:]) {
			return if name == "no_keys" {
				Ok(Self::NoKeys)
			} else {
				Err(syn::Error::new(name.span(), "expected `no_keys` or `name: Type`"))
			};
		}
		input.parse::<Token![:]>()?;
		let ty = input.parse()?;
		let default = if input.peek(Token![=]) {
			input.parse::<Token![=]>()?;
			Some(input.parse()?)
		} else {
			None
		};
		Ok(Self::Prop(Box::new(Prop { docs, name, ty, default })))
	}
}

impl Parse for Options {
	fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
		let mut options = Self { keyed: true, props: Vec::new() };
		for arg in Punctuated::<Arg, Token![,]>::parse_terminated(input)? {
			match arg {
				Arg::NoKeys => options.keyed = false,
				Arg::Prop(prop) => options.props.push(*prop),
			}
		}
		Ok(options)
	}
}

/// An action's label in the user's language and in English.
struct Label {
	localized: TokenStream,
	english:   TokenStream,
}

/// One action an enum declares.
enum Entry {
	/// A value of the enum itself: a unit variant, or a variant with the
	/// payload `of` names.
	Own {
		/// The value, as an expression and as a pattern.
		value: TokenStream,
		/// Its name in the keymap.
		id:    String,
		/// Its label, if the enum's actions have them.
		label: Option<Label>,
		/// Its default keys, the first the one menus show.
		keys:  Vec<LitStr>,
		/// Its value of each property, in the enum's order.
		props: Vec<Expr>,
	},
	/// A variant wrapping another `#[keymap]` enum, whose actions it
	/// lists under `prefix.`.
	Nested { variant: Ident, ty: Type, prefix: String },
}

/// Expands `#[keymap]` on `item`.
pub fn expand(attr: TokenStream, item: TokenStream) -> syn::Result<TokenStream> {
	let Options { keyed, props } = syn::parse2(attr)?;
	let mut item: ItemEnum = syn::parse2(item)?;
	let mut entries = Vec::new();
	// Payload values the attributes name need not cover the payload's type.
	let mut partial = false;
	for variant in &mut item.variants {
		let of = entries_of(variant, &props)?;
		partial |= !matches!(variant.fields, Fields::Unit)
			&& of.iter().any(|e| matches!(e, Entry::Own { .. }));
		entries.extend(of);
		variant.attrs.retain(|a| !a.path().is_ident("key"));
	}
	let mut seen = std::collections::HashSet::new();
	for entry in &entries {
		if let Entry::Own { id, .. } = entry
			&& !seen.insert(id.clone())
		{
			return Err(syn::Error::new(item.ident.span(), format!("two keys are named `{id}`")));
		}
	}
	let Some(first) = entries.first() else {
		return Err(syn::Error::new(item.ident.span(), "#[keymap] needs a key"));
	};
	let first = match first {
		Entry::Own { value, .. } => value.clone(),
		Entry::Nested { variant, ty, .. } => quote!(Self::#variant(<#ty>::ALL[0])),
	};
	let labelled = entries
		.iter()
		.filter(|e| matches!(e, Entry::Own { label: Some(_), .. }))
		.count();
	let own = entries
		.iter()
		.filter(|e| matches!(e, Entry::Own { .. }))
		.count();
	if labelled != 0 && labelled != own {
		return Err(syn::Error::new(item.ident.span(), "label every key or none"));
	}
	let nested = entries.iter().any(|e| matches!(e, Entry::Nested { .. }));
	if !keyed
		&& (nested
			|| entries
				.iter()
				.any(|e| matches!(e, Entry::Own { keys, .. } if !keys.is_empty())))
	{
		return Err(syn::Error::new(item.ident.span(), "a `no_keys` keymap declares no keys"));
	}
	let partial = partial
		.then(|| quote!(#[allow(unreachable_patterns)] _ => ::core::panic!("an undeclared key"),));

	let mut all_len = vec![quote!(0)];
	let mut all = Vec::new();
	let mut rows_len = vec![quote!(0)];
	let mut rows = Vec::new();
	let mut keys = Vec::new();
	let mut ids = Vec::new();
	let mut from = Vec::new();
	let mut nested_from = Vec::new();
	let mut labels = Vec::new();
	let mut english = Vec::new();
	let mut values: Vec<Vec<TokenStream>> = props.iter().map(|_| Vec::new()).collect();
	for entry in &entries {
		match entry {
			Entry::Own { value, id, label, keys: defaults, props: given } => {
				all_len.push(quote!(1));
				all.push(quote!(all[at] = #value; at += 1;));
				rows_len.push({
					let n = defaults.len();
					quote!(#n)
				});
				rows.extend(
					defaults
						.iter()
						.map(|k| quote!(rows[at] = (#k, #value); at += 1;)),
				);
				keys.push(quote!(#value => &[#(#defaults),*]));
				ids.push(if nested {
					quote!(#value => ::std::string::String::from(#id))
				} else {
					quote!(#value => #id)
				});
				from.push(quote!(#id => ::core::option::Option::Some(#value)));
				if let Some(Label { localized, english: en }) = label {
					labels.push(quote!(#value => #localized));
					english.push(quote!(#value => #en));
				}
				for (arms, given) in values.iter_mut().zip(given) {
					arms.push(quote!(#value => #given));
				}
			},
			Entry::Nested { variant, ty, prefix } => {
				all_len.push(quote!(<#ty>::ALL.len()));
				all.push(quote! {
					let mut i = 0;
					while i < <#ty>::ALL.len() {
						all[at] = Self::#variant(<#ty>::ALL[i]);
						at += 1;
						i += 1;
					}
				});
				rows_len.push(quote!(<#ty>::DEFAULTS.len()));
				rows.push(quote! {
					let mut i = 0;
					while i < <#ty>::DEFAULTS.len() {
						let (keys, key) = <#ty>::DEFAULTS[i];
						rows[at] = (keys, Self::#variant(key));
						at += 1;
						i += 1;
					}
				});
				keys.push(quote!(Self::#variant(key) => key.keys()));
				ids.push(if prefix.is_empty() {
					quote!(Self::#variant(key) => ::std::string::ToString::to_string(&key.id()))
				} else {
					let prefix = format!("{prefix}.");
					quote!(Self::#variant(key) => ::std::format!("{}{}", #prefix, key.id()))
				});
				let prefix = if prefix.is_empty() {
					String::new()
				} else {
					format!("{prefix}.")
				};
				nested_from.push(quote! {
					if let ::core::option::Option::Some(key) = id.strip_prefix(#prefix).and_then(<#ty>::from_id) {
						return ::core::option::Option::Some(Self::#variant(key));
					}
				});
				labels.push(quote!(Self::#variant(key) => key.label()));
				english.push(quote!(Self::#variant(key) => key.english_label()));
				for (arms, prop) in values.iter_mut().zip(&props) {
					let name = &prop.name;
					arms.push(quote!(Self::#variant(key) => key.#name()));
				}
			},
		}
	}

	let id = if nested {
		quote! {
			/// Its name in the keymap.
			pub fn id(self) -> ::std::string::String {
				match self {
					#(#ids,)*
					#partial
				}
			}
		}
	} else {
		quote! {
			/// Its name in the keymap.
			pub const fn id(self) -> &'static str {
				match self {
					#(#ids,)*
					#partial
				}
			}
		}
	};
	let label = (labelled != 0).then(|| {
		quote! {
			/// What the palette and Settings › Keyboard call it.
			pub fn label(self) -> ::std::borrow::Cow<'static, str> {
				match self {
					#(#labels,)*
					#partial
				}
			}

			/// [`Self::label`] in English, whatever the user's language.
			pub fn english_label(self) -> ::std::borrow::Cow<'static, str> {
				match self {
					#(#english,)*
					#partial
				}
			}
		}
	});
	let props = props
		.iter()
		.zip(&values)
		.map(|(Prop { docs, name, ty, .. }, arms)| {
			quote! {
				#(#docs)*
				pub const fn #name(self) -> #ty {
					match self {
						#(#arms,)*
						#partial
					}
				}
			}
		});
	let defaults = keyed.then(|| {
		quote! {
			/// Every default binding in declaration order: an action's keys
			/// in the order menus show them, and among actions sharing keys
			/// the first declared ahead.
			pub const DEFAULTS: &'static [(&'static str, Self)] = &{
				#[allow(unused_mut)]
				let mut rows = [("", #first); #(#rows_len)+*];
				let mut at = 0;
				#(#rows)*
				let _ = at;
				rows
			};

			/// Its default keys, the first the one menus show.
			pub const fn keys(self) -> &'static [&'static str] {
				match self {
					#(#keys,)*
					#partial
				}
			}
		}
	});
	let name = &item.ident;
	let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
	Ok(quote! {
		#item

		impl #impl_generics #name #ty_generics #where_clause {
			/// Every action, in declaration order: the palette's.
			pub const ALL: [Self; #(#all_len)+*] = {
				#[allow(unused_mut)]
				let mut all = [#first; #(#all_len)+*];
				let mut at = 0;
				#(#all)*
				let _ = at;
				all
			};

			#defaults

			#id

			/// The action [`Self::id`] names.
			pub fn from_id(id: &str) -> ::core::option::Option<Self> {
				#(#nested_from)*
				match id {
					#(#from,)*
					_ => ::core::option::Option::None,
				}
			}

			#label

			#(#props)*
		}
	})
}

/// The actions `variant` declares with its `#[key(…)]`s; a unit variant
/// without one is an action named after it.
fn entries_of(variant: &Variant, props: &[Prop]) -> syn::Result<Vec<Entry>> {
	if let Some(cfg) = variant.attrs.iter().find(|a| a.path().is_ident("cfg")) {
		return Err(syn::Error::new_spanned(cfg, "#[keymap] takes no #[cfg] variants"));
	}
	let attrs: Vec<&Attribute> = variant
		.attrs
		.iter()
		.filter(|a| a.path().is_ident("key"))
		.collect();
	let ident = &variant.ident;
	let payload = match &variant.fields {
		Fields::Unit => None,
		Fields::Unnamed(fields) if fields.unnamed.len() == 1 => Some(&fields.unnamed[0].ty),
		_ => {
			return Err(syn::Error::new_spanned(
				variant,
				"a key variant is a unit or wraps one value",
			));
		},
	};
	if attrs.is_empty() {
		return match payload {
			None => Ok(vec![Entry::Own {
				value: quote!(Self::#ident),
				id:    snake(&ident.to_string()),
				label: None,
				keys:  Vec::new(),
				props: defaults(props, ident, &[])?,
			}]),
			Some(_) => Err(syn::Error::new_spanned(
				ident,
				"name its payloads with #[key(of = …)] or #[key(nested = \"…\")]",
			)),
		};
	}
	attrs
		.into_iter()
		.map(|attr| entry(attr, ident, payload, props))
		.collect()
}

/// One `#[key(…)]` of the variant `ident` (wrapping `payload`, if any).
fn entry(
	attr: &Attribute,
	ident: &Ident,
	payload: Option<&Type>,
	props: &[Prop],
) -> syn::Result<Entry> {
	let (mut of, mut id, mut label, mut keys, mut nested) = (None, None, None, Vec::new(), None);
	let mut given = Vec::new();
	attr.parse_nested_meta(|meta| {
		if meta.path.is_ident("of") {
			of = Some(meta.value()?.parse::<Expr>()?);
		} else if meta.path.is_ident("id") {
			id = Some(meta.value()?.parse::<LitStr>()?.value());
		} else if meta.path.is_ident("label") || meta.path.is_ident("text") {
			if label.is_some() {
				return Err(meta.error("give a `label` or a `text`, once"));
			}
			let value: Expr = meta.value()?.parse()?;
			label = Some(match (meta.path.is_ident("label"), value) {
				// An i18n key: the catalog has its English too.
				(true, Expr::Lit(syn::ExprLit { lit: Lit::Str(key), .. })) => Label {
					localized: quote!(::aiden_i18n::tr!(#key)),
					english:   quote!(crate::i18n::t_for(&::aiden_i18n::Locale::EN, #key)),
				},
				// Untranslated text.
				(false, Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. })) => Label {
					localized: quote!(::std::borrow::Cow::Borrowed(#text)),
					english:   quote!(::std::borrow::Cow::Borrowed(#text)),
				},
				// A label made at run time, the same in English.
				(true, expr) => Label {
					localized: quote!(::std::borrow::Cow::from(#expr)),
					english:   quote!(::std::borrow::Cow::from(#expr)),
				},
				(false, other) => return Err(syn::Error::new_spanned(other, "`text` is a string")),
			});
		} else if meta.path.is_ident("keys") {
			let array: syn::ExprArray = meta.value()?.parse()?;
			keys = array
				.elems
				.into_iter()
				.map(|key| match key {
					Expr::Lit(syn::ExprLit { lit: Lit::Str(key), .. }) => Ok(key),
					other => Err(syn::Error::new_spanned(other, "expected a string of keys")),
				})
				.collect::<syn::Result<_>>()?;
		} else if meta.path.is_ident("nested") {
			nested = Some(meta.value()?.parse::<LitStr>()?.value());
		} else if let Some(prop) = props.iter().find(|p| meta.path.is_ident(&p.name)) {
			given.push((prop.name.clone(), meta.value()?.parse::<Expr>()?));
		} else {
			return Err(meta.error(
				"expected `of`, `id`, `label`, `text`, `keys`, `nested` or a #[keymap] property",
			));
		}
		Ok(())
	})?;
	if let Some(prefix) = nested {
		let Some(ty) = payload else {
			return Err(syn::Error::new_spanned(attr, "`nested` wraps a #[keymap] enum"));
		};
		if of.is_some() || id.is_some() || label.is_some() || !keys.is_empty() || !given.is_empty() {
			return Err(syn::Error::new_spanned(attr, "a nested enum declares its own keys"));
		}
		return Ok(Entry::Nested { variant: ident.clone(), ty: ty.clone(), prefix });
	}
	let value = match (payload, of) {
		(None, None) => quote!(Self::#ident),
		(Some(_), Some(of)) => quote!(Self::#ident(#of)),
		(None, Some(_)) => return Err(syn::Error::new_spanned(attr, "a unit variant takes no `of`")),
		(Some(_), None) => return Err(syn::Error::new_spanned(attr, "name the payload: `of = …`")),
	};
	let id = match id {
		Some(id) => id,
		None if payload.is_none() => snake(&ident.to_string()),
		None => return Err(syn::Error::new_spanned(attr, "a payload's key needs an `id`")),
	};
	let props = defaults(props, ident, &given)?;
	Ok(Entry::Own { value, id, label, keys, props })
}

/// Each property's value for an action that gave `given`: its own, else
/// the property's default.
fn defaults(props: &[Prop], ident: &Ident, given: &[(Ident, Expr)]) -> syn::Result<Vec<Expr>> {
	props
		.iter()
		.map(|prop| {
			given
				.iter()
				.find(|(name, _)| *name == prop.name)
				.map(|(_, value)| value.clone())
				.or_else(|| prop.default.clone())
				.ok_or_else(|| syn::Error::new_spanned(ident, format!("give `{}` a value", prop.name)))
		})
		.collect()
}

/// `MoveLaneLeft` as `move_lane_left`.
fn snake(name: &str) -> String {
	let mut out = String::with_capacity(name.len() + 4);
	for (i, c) in name.char_indices() {
		if c.is_ascii_uppercase() && i != 0 {
			out.push('_');
		}
		out.push(c.to_ascii_lowercase());
	}
	out
}
