//! Shared source loading, validation and code generation for `sheet!` and
//! `css!`.

use std::{fs, path::Path};

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{quote, quote_spanned};
use aiden_css::syntax::{Extensions, FunctionKind};
use syn::{
	Ident, LitStr, Token,
	parse::{ParseStream, Parser},
};

mod emit;

/// How the public macro interprets its source.
pub enum Source {
	/// `sheet!`: a path relative to the invoking file.
	File,
	/// `css!`: CSS text.
	Inline,
}

/// `$crate; ("name",)? "source"` and optional native extension grammars.
struct Args {
	krate:      syn::Path,
	name:       Option<LitStr>,
	source:     LitStr,
	extensions: Extensions,
}

impl Args {
	fn parse(kind: &Source, input: ParseStream<'_>) -> syn::Result<Self> {
		let krate = input.parse()?;
		input.parse::<Token![;]>()?;
		if matches!(kind, Source::Inline) && (!input.peek(LitStr) || input.peek2(Token![=>])) {
			let name = if input.peek(LitStr) {
				let name = input.parse()?;
				input.parse::<Token![=>]>()?;
				Some(name)
			} else {
				None
			};
			let source = inline_block(input)?;
			return Ok(Self { krate, name, source, extensions: Extensions::default() });
		}
		let first = input.parse()?;
		let (name, source) = if input.peek(Token![,]) && input.peek2(LitStr) {
			input.parse::<Token![,]>()?;
			(Some(first), input.parse()?)
		} else {
			(None, first)
		};
		let mut extensions = Extensions::default();
		while !input.is_empty() {
			input.parse::<Token![,]>()?;
			if input.is_empty() {
				break;
			}
			let key: Ident = input.parse()?;
			match key.to_string().as_str() {
				"rail" => extensions.rail(),
				"effects" => extensions.effects(),
				"image" | "filter" => {
					input.parse::<Token![=]>()?;
					let name = input.parse::<LitStr>()?;
					let kind = if key == "image" {
						FunctionKind::Image
					} else {
						FunctionKind::Filter
					};
					extensions.functions.push((name.value(), kind));
				},
				_ => {
					return Err(syn::Error::new(
						key.span(),
						"expected `rail`, `effects`, `image` or `filter`",
					));
				},
			}
		}
		Ok(Self { krate, name, source, extensions })
	}
}

/// `TokenStream::to_string` changes selectors (`.a.b` vs `.a .b`), units
/// and dashed names. Take the contiguous source between the outer tokens.
fn inline_block(input: ParseStream<'_>) -> syn::Result<LitStr> {
	let mut tokens = input.parse::<TokenStream2>()?.into_iter();
	let first = tokens
		.next()
		.ok_or_else(|| input.error("expected CSS"))?
		.span();
	let last = tokens.last().map_or(first, |token| token.span());
	let span = first.join(last).ok_or_else(|| {
		syn::Error::new(
			first,
			"CSS must be contiguous source; use a string literal for generated CSS",
		)
	})?;
	let text = span
		.source_text()
		.ok_or_else(|| syn::Error::new(span, "CSS source unavailable; use a string literal"))?;
	Ok(LitStr::new(&text, span))
}

fn filename(path: &Path, span: Span) -> syn::Result<String> {
	path
		.file_name()
		.and_then(|name| name.to_str())
		.map(str::to_owned)
		.ok_or_else(|| syn::Error::new(span, "cannot infer a sheet name; pass an explicit name"))
}

impl Source {
	/// Emits a const sheet expression, or all diagnostics in expression
	/// position.
	pub fn expand(self, input: TokenStream) -> TokenStream {
		match self.build(input) {
			Ok(tokens) => tokens.into(),
			Err(error) => {
				let errors = error.into_compile_error();
				quote! {{ #errors }}.into()
			},
		}
	}

	fn build(self, input: TokenStream) -> syn::Result<TokenStream2> {
		let Args { krate, name, source, extensions } =
			(|input: ParseStream<'_>| Args::parse(&self, input)).parse(input)?;
		let span = source.span();
		let text = source.value();
		let name = match name {
			Some(name) => name.value(),
			None => match self {
				Self::File => filename(Path::new(&text), span)?,
				Self::Inline => {
					filename(&Path::new(&span.unwrap().file()).with_extension("css"), span)?
				},
			},
		};
		let (src, include) = match self {
			Self::Inline => (text, quote!(::core::option::Option::None)),
			Self::File => {
				let caller = span.unwrap().local_file().ok_or_else(|| {
					syn::Error::new(span, "sheet! requires a file-backed path literal")
				})?;
				let path = caller.with_file_name(text);
				proc_macro::tracked::path(&path);
				let src = fs::read_to_string(&path)
					.map_err(|e| syn::Error::new(span, format!("{}: {e}", path.display())))?;
				let include =
					quote_spanned!(span=> ::core::option::Option::Some((::core::file!(), #source)));
				(src, include)
			},
		};
		let sheet = aiden_css::link_sheet(&src, &name, &extensions).map_err(|diagnostics| {
			let mut errors = diagnostics
				.into_iter()
				.map(|d| syn::Error::new(span, d.to_string()));
			let mut error = errors.next().expect("link failure has a diagnostic");
			error.extend(errors);
			error
		})?;
		let tree = emit::stylesheet(sheet);
		Ok(quote! {
			#krate::__sheet!(#name, #src, #include, {
				use #krate::css as __css;
				static DATA: __css::Stylesheet = #tree;
				&DATA
			})
		})
	}
}
