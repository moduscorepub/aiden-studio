//! `#[derive(Props)]`: a widget's prop struct gets `Default` and one
//! `#[must_use]` builder setter per field.

use proc_macro2::{TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::{
	Data, DeriveInput, Expr, Fields, GenericArgument, Ident, PathArguments, Token, Type,
	parse::ParseStream,
};

/// What a field's `#[prop(…)]` says.
#[derive(Default)]
struct Opts {
	/// `skip`: no setter.
	skip:    bool,
	/// `into`: the setter takes `impl Into<…>`.
	into:    bool,
	/// `option`: an `Option` field's setter takes the `Option` itself.
	option:  bool,
	/// `default = expr`: the field's `Default` value.
	default: Option<Expr>,
}

/// Expands `#[derive(Props)]` on `input`.
pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
	let input: DeriveInput = syn::parse2(input)?;
	let Data::Struct(data) = &input.data else {
		return Err(syn::Error::new(input.ident.span(), "derive(Props) takes a struct"));
	};
	let Fields::Named(named) = &data.fields else {
		return Err(syn::Error::new(input.ident.span(), "derive(Props) takes named fields"));
	};
	let name = &input.ident;
	let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
	let mut defaults = Vec::with_capacity(named.named.len());
	let mut setters = Vec::with_capacity(named.named.len());
	for field in &named.named {
		let ident = field
			.ident
			.as_ref()
			.ok_or_else(|| syn::Error::new(input.ident.span(), "derive(Props) takes named fields"))?;
		let opts = opts(&field.attrs)?;
		defaults.push(if let Some(value) = &opts.default {
			quote!(#ident: #value)
		} else {
			quote!(#ident: ::core::default::Default::default())
		});
		if !opts.skip {
			setters.push(setter(ident, &field.ty, &field.attrs, &opts));
		}
	}
	Ok(quote! {
		impl #impl_generics ::core::default::Default for #name #ty_generics #where_clause {
			fn default() -> Self {
				Self { #(#defaults),* }
			}
		}

		impl #impl_generics #name #ty_generics #where_clause {
			#(#setters)*
		}
	})
}

/// Reads a field's `#[prop(skip, into, option, default = expr)]`s.
fn opts(attrs: &[syn::Attribute]) -> syn::Result<Opts> {
	let mut opts = Opts::default();
	for attr in attrs.iter().filter(|a| a.path().is_ident("prop")) {
		attr.parse_args_with(|input: ParseStream<'_>| {
			while !input.is_empty() {
				let word: Ident = input.parse()?;
				if word == "skip" {
					opts.skip = true;
				} else if word == "into" {
					opts.into = true;
				} else if word == "option" {
					opts.option = true;
				} else if word == "default" {
					input.parse::<Token![=]>()?;
					opts.default = Some(input.parse()?);
				} else {
					return Err(syn::Error::new(
						word.span(),
						"expected `skip`, `into`, `option` or `default = …`",
					));
				}
				if !input.is_empty() {
					input.parse::<Token![,]>()?;
				}
			}
			Ok(())
		})?;
	}
	Ok(opts)
}

/// The setter of field `ident` of type `ty`.
fn setter(ident: &Ident, ty: &Type, attrs: &[syn::Attribute], opts: &Opts) -> TokenStream {
	let docs = attrs.iter().filter(|a| a.path().is_ident("doc"));
	let head = quote!(#(#docs)* #[must_use]);
	let inner = generic_of(ty, "Option");
	if let Some(bounds) = inner.as_ref().and_then(callback) {
		return quote! {
			#head
			pub fn #ident(mut self, f: impl #bounds + 'static) -> Self {
				self.#ident = ::core::option::Option::Some(::std::rc::Rc::new(f));
				self
			}
		};
	}
	let (param, value) = match inner.filter(|_| !opts.option) {
		Some(inner) if opts.into => (
			quote!(impl ::core::convert::Into<#inner>),
			quote!(::core::option::Option::Some(#ident.into())),
		),
		Some(inner) => (inner.to_token_stream(), quote!(::core::option::Option::Some(#ident))),
		None if opts.into => (quote!(impl ::core::convert::Into<#ty>), quote!(#ident.into())),
		None => (ty.to_token_stream(), quote!(#ident)),
	};
	let constness = (!opts.into && primitive(ty)).then(|| quote!(const));
	quote! {
		#head
		pub #constness fn #ident(mut self, #ident: #param) -> Self {
			self.#ident = #value;
			self
		}
	}
}

/// `T` of `Wrapper<T>` (the last path segment named `wrapper`).
fn generic_of(ty: &Type, wrapper: &str) -> Option<Type> {
	let Type::Path(path) = ty else {
		return None;
	};
	let last = path.path.segments.last()?;
	if last.ident != wrapper {
		return None;
	}
	let PathArguments::AngleBracketed(args) = &last.arguments else {
		return None;
	};
	match args.args.first()? {
		GenericArgument::Type(inner) if args.args.len() == 1 => Some(inner.clone()),
		_ => None,
	}
}

/// The bounds of a callback `Rc<dyn Fn(…)>` (`Fn(…)`, without the `dyn`).
fn callback(ty: &Type) -> Option<TokenStream> {
	let object = generic_of(ty, "Rc")?;
	let mut tokens = object.to_token_stream().into_iter();
	let is_dyn = matches!(tokens.next(), Some(TokenTree::Ident(i)) if i == "dyn");
	let rest: TokenStream = tokens.collect();
	let is_fn = matches!(rest.clone().into_iter().next(), Some(TokenTree::Ident(i)) if i == "Fn");
	(is_dyn && is_fn).then_some(rest)
}

/// Whether `ty` is a primitive scalar, whose setter can be `const`.
fn primitive(ty: &Type) -> bool {
	let Type::Path(path) = ty else {
		return false;
	};
	path.qself.is_none()
		&& path.path.get_ident().is_some_and(|i| {
			[
				"bool", "char", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
				"i128", "isize", "f32", "f64",
			]
			.iter()
			.any(|p| i == p)
		})
}
