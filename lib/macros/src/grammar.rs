//! `#[derive(Grammar)]`: an enum's command forms (`#[op("…")]` and doc
//! comments) as a `aiden_window::grammar::Grammar`, with its `FromStr`,
//! `Display` and `Arg`.

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{
	Attribute, Data, DeriveInput, Expr, ExprLit, Fields, GenericArgument, Ident, Lit, LitStr, Meta,
	PathArguments, Type, parse::ParseStream,
};

/// A piece of a form as written.
enum Piece {
	/// A word.
	Word(String),
	/// `{name}`, or `{name...}` (`rest`).
	Arg {
		/// What help calls it; a named field's name.
		name: String,
		/// Takes every remaining token.
		rest: bool,
	},
	/// `[word]`: a word that may be missing, read into a `bool`.
	Flag(String),
	/// `[…]` holding an argument.
	Optional(Vec<Self>),
}

/// How an argument reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
	/// `{name}`: one token.
	One,
	/// `{name}` in `[…]`: one token or none, into an `Option`.
	Optional,
	/// `{name...}`: every remaining token.
	Rest,
	/// `[word]`: whether the word is there.
	Flag,
}

/// A form's argument, in order of appearance.
struct Slot {
	/// What help and errors call it (a flag's word).
	name:  String,
	/// How it reads.
	how:   How,
	/// The field it reads into (index in the variant's fields).
	field: usize,
	/// The type it reads (an optional one's `Option` parameter).
	ty:    Type,
}

/// One `#[op("…")]` form of a variant.
struct Line {
	/// Its pieces.
	pieces: Vec<Piece>,
	/// Its arguments.
	slots:  Vec<Slot>,
}

/// What a variant says it is.
enum Kind {
	/// One or more `#[op("…")]`: the first is how it spells, every one reads.
	Lines {
		/// The forms.
		lines: Vec<Line>,
		/// The doc comment's first paragraph.
		help:  String,
	},
	/// `#[op(flatten)]`: its one field's grammar.
	Flat(Type),
}

/// A variant of the enum.
struct Variant<'a> {
	/// Its name.
	ident:  &'a Ident,
	/// Its fields.
	fields: &'a Fields,
	/// Its `#[cfg]`s, which everything generated for it carries.
	cfgs:   Vec<&'a Attribute>,
	/// Its forms.
	kind:   Kind,
}

/// `#[op(…)]`'s argument.
enum Op {
	/// `#[op("…")]`.
	Form(LitStr),
	/// `#[op(flatten)]`.
	Flatten,
}

/// The runtime crate's path from the enum's `#[grammar(crate = path)]`, if
/// any (the default is `::aiden_window`).
fn krate(attrs: &[Attribute]) -> syn::Result<Option<syn::Path>> {
	let mut krate: Option<syn::Path> = None;
	for attr in attrs.iter().filter(|attr| attr.path().is_ident("grammar")) {
		attr.parse_nested_meta(|meta| {
			if meta.path.is_ident("crate") {
				krate = Some(meta.value()?.parse()?);
				Ok(())
			} else {
				Err(meta.error("expected `crate = path`"))
			}
		})?;
	}
	Ok(krate)
}

/// Expands `#[derive(Grammar)]` on `input`.
pub fn expand(input: TokenStream) -> syn::Result<TokenStream> {
	let input: DeriveInput = syn::parse2(input)?;
	let Data::Enum(data) = &input.data else {
		return Err(syn::Error::new(input.ident.span(), "derive(Grammar) takes an enum"));
	};
	if data.variants.is_empty() {
		return Err(syn::Error::new(input.ident.span(), "derive(Grammar) needs a variant"));
	}
	let variants = data
		.variants
		.iter()
		.map(variant)
		.collect::<syn::Result<Vec<_>>>()?;
	let g = if let Some(path) = krate(&input.attrs)? {
		quote!(#path::grammar)
	} else {
		quote!(::aiden_window::grammar)
	};
	let name = &input.ident;
	let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

	let forms = variants.iter().map(|v| {
		let cfgs = &v.cfgs;
		match &v.kind {
			Kind::Lines { lines, help } => {
				let forms = lines.iter().map(|line| {
					let pieces = piece_exprs(&line.pieces, &line.slots, &mut 0, &g);
					quote!(#(#cfgs)* #g::Form::Line { pieces: &[#pieces], help: #help },)
				});
				quote!(#(#forms)*)
			},
			Kind::Flat(ty) => quote!(#(#cfgs)* #g::Form::Flat(<#ty as #g::Grammar>::FORMS),),
		}
	});
	let reads = variants.iter().map(|v| read(v, &g));
	let lines = variants
		.iter()
		.any(|v| matches!(v.kind, Kind::Lines { .. }));
	let parse = if lines {
		quote!(let mut parse = #g::Parse::new(tokens);)
	} else {
		quote!(let parse = #g::Parse::new(tokens);)
	};
	let arms = variants.iter().map(|v| spell(v, &g));

	Ok(quote! {
		impl #impl_generics #g::Grammar for #name #ty_generics #where_clause {
			const FORMS: &'static [#g::Form] = &[#(#forms)*];

			fn claim(
				tokens: &[#g::Token],
			) -> ::core::option::Option<::core::result::Result<Self, ::std::string::String>> {
				#parse
				#(#reads)*
				parse.finish(<Self as #g::Grammar>::FORMS)
			}
		}

		impl #impl_generics ::core::str::FromStr for #name #ty_generics #where_clause {
			type Err = ::std::string::String;

			fn from_str(line: &str) -> ::core::result::Result<Self, ::std::string::String> {
				let tokens = #g::tokenize(line)?;
				<Self as #g::Grammar>::from_tokens(&tokens).unwrap_or_else(|| {
					::core::result::Result::Err(#g::expected(<Self as #g::Grammar>::FORMS, &tokens))
				})
			}
		}

		impl #impl_generics ::core::fmt::Display for #name #ty_generics #where_clause {
			fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
				match self {
					#(#arms)*
				}
			}
		}

		impl #impl_generics #g::Arg for #name #ty_generics #where_clause {
			const CHOICES: &'static [#g::Form] = <Self as #g::Grammar>::FORMS;

			fn from_word(token: &#g::Token) -> ::core::result::Result<Self, ::std::string::String> {
				<Self as #g::Arg>::from_rest(::core::slice::from_ref(token))
			}

			fn from_rest(tokens: &[#g::Token]) -> ::core::result::Result<Self, ::std::string::String> {
				<Self as #g::Grammar>::from_tokens(tokens).unwrap_or_else(|| {
					::core::result::Result::Err(#g::expected(<Self as #g::Grammar>::FORMS, tokens))
				})
			}
		}
	})
}

/// Reads a variant's `#[op]`s, forms and fields.
fn variant(v: &syn::Variant) -> syn::Result<Variant<'_>> {
	let cfgs = v
		.attrs
		.iter()
		.filter(|a| a.path().is_ident("cfg"))
		.collect();
	let ops = ops(v)?;
	if let [Op::Flatten] = ops.as_slice() {
		let ty = match &v.fields {
			Fields::Unnamed(f) if f.unnamed.len() == 1 => f.unnamed[0].ty.clone(),
			_ => return Err(syn::Error::new_spanned(&v.ident, FLATTEN)),
		};
		let kind = Kind::Flat(ty);
		return Ok(Variant { ident: &v.ident, fields: &v.fields, cfgs, kind });
	}
	let mut lines = Vec::with_capacity(ops.len());
	for op in ops {
		let Op::Form(lit) = op else {
			return Err(syn::Error::new_spanned(&v.ident, "#[op(flatten)] is a variant's only #[op]"));
		};
		let pieces = pattern(&lit)?;
		check(&pieces, &lit, true)?;
		let mut args = Vec::new();
		arguments(&pieces, false, &mut args);
		let slots = bind(v, args, &lit)?;
		lines.push(Line { pieces, slots });
	}
	let kind = Kind::Lines { lines, help: help(&v.attrs) };
	Ok(Variant { ident: &v.ident, fields: &v.fields, cfgs, kind })
}

/// Where `#[op(flatten)]` goes.
const FLATTEN: &str = "#[op(flatten)] takes a variant with one unnamed field";

/// The variant's `#[op(…)]`s, in order.
fn ops(v: &syn::Variant) -> syn::Result<Vec<Op>> {
	let ops = v
		.attrs
		.iter()
		.filter(|a| a.path().is_ident("op"))
		.map(|attr| {
			attr.parse_args_with(|input: ParseStream<'_>| {
				if input.peek(LitStr) {
					return input.parse().map(Op::Form);
				}
				let word: Ident = input.parse()?;
				if word == "flatten" {
					Ok(Op::Flatten)
				} else {
					Err(syn::Error::new(
						word.span(),
						"expected a form (\"glass {opacity}\") or `flatten`",
					))
				}
			})
		})
		.collect::<syn::Result<Vec<_>>>()?;
	if ops.is_empty() {
		return Err(syn::Error::new_spanned(
			&v.ident,
			"every variant takes #[op(\"…\")] (one or more) or #[op(flatten)]",
		));
	}
	Ok(ops)
}

/// Parses a form: words, `{name}`, `{name...}`, `[word]` and `[…]`.
fn pattern(lit: &LitStr) -> syn::Result<Vec<Piece>> {
	let text = lit.value();
	let error = |what: &str| syn::Error::new(lit.span(), format!("{what} in form `{text}`"));
	let mut groups: Vec<Vec<Piece>> = vec![Vec::new()];
	let mut chars = text.chars().peekable();
	while let Some(&c) = chars.peek() {
		match c {
			c if c.is_whitespace() => {
				chars.next();
			},
			'[' => {
				chars.next();
				groups.push(Vec::new());
			},
			']' => {
				chars.next();
				let mut group = groups.pop().unwrap_or_default();
				let Some(outer) = groups.last_mut() else {
					return Err(error("unmatched `]`"));
				};
				outer.push(match group.as_mut_slice() {
					[Piece::Word(word)] => Piece::Flag(std::mem::take(word)),
					_ => Piece::Optional(group),
				});
			},
			'{' => {
				chars.next();
				let mut name = String::new();
				loop {
					match chars.next() {
						Some('}') => break,
						Some(c) => name.push(c),
						None => return Err(error("unclosed `{`")),
					}
				}
				let (name, rest) = match name.strip_suffix("...") {
					Some(name) => (name.to_owned(), true),
					None => (name, false),
				};
				if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
					return Err(error(&format!("bad argument name `{name}`")));
				}
				if let Some(group) = groups.last_mut() {
					group.push(Piece::Arg { name, rest });
				}
			},
			'}' => return Err(error("unmatched `}`")),
			_ => {
				let mut word = String::new();
				while let Some(&c) = chars.peek() {
					if c.is_whitespace() || "[]{}".contains(c) {
						break;
					}
					word.push(c);
					chars.next();
				}
				if let Some(group) = groups.last_mut() {
					group.push(Piece::Word(word));
				}
			},
		}
	}
	match <[Vec<Piece>; 1]>::try_from(groups) {
		Ok([pieces]) if pieces.is_empty() => Err(error("nothing")),
		Ok([pieces]) => Ok(pieces),
		Err(_) => Err(error("unclosed `[`")),
	}
}

/// Checks where `{name...}` and `[…]` may go: rest arguments last and outside
/// groups, groups (other than a one-word flag) with an argument of their own.
fn check(pieces: &[Piece], lit: &LitStr, top: bool) -> syn::Result<()> {
	let error =
		|what: &str| syn::Error::new(lit.span(), format!("{what} in form `{}`", lit.value()));
	for (i, piece) in pieces.iter().enumerate() {
		match piece {
			Piece::Arg { name, rest: true } if !top || i + 1 < pieces.len() => {
				return Err(error(&format!("`{{{name}...}}` goes last, outside `[…]`")));
			},
			Piece::Optional(group) => {
				if !group.iter().any(|p| matches!(p, Piece::Arg { .. })) {
					return Err(error("`[…]` holds an argument of its own, or is one flag word"));
				}
				check(group, lit, false)?;
			},
			Piece::Word(_) | Piece::Arg { .. } | Piece::Flag(_) => {},
		}
	}
	Ok(())
}

/// The arguments of `pieces` in order: their names and how they read.
fn arguments(pieces: &[Piece], optional: bool, out: &mut Vec<(String, How)>) {
	for piece in pieces {
		match piece {
			Piece::Word(_) => {},
			Piece::Arg { name, rest: true } => out.push((name.clone(), How::Rest)),
			Piece::Arg { name, rest: false } if optional => out.push((name.clone(), How::Optional)),
			Piece::Arg { name, rest: false } => out.push((name.clone(), How::One)),
			Piece::Flag(word) => out.push((word.clone(), How::Flag)),
			Piece::Optional(group) => arguments(group, true, out),
		}
	}
}

/// Binds a form's arguments to the variant's fields: named fields by name (a
/// flag's word with `-` as `_`), tuple fields in order.
fn bind(v: &syn::Variant, args: Vec<(String, How)>, lit: &LitStr) -> syn::Result<Vec<Slot>> {
	let error = |what: String| syn::Error::new(lit.span(), what);
	let field_name = |name: &str| name.replace('-', "_");
	for (i, (name, _)) in args.iter().enumerate() {
		if args[..i]
			.iter()
			.any(|(other, _)| field_name(other) == field_name(name))
		{
			return Err(error(format!("`{name}` appears twice")));
		}
	}
	let fields: Vec<&syn::Field> = v.fields.iter().collect();
	let indices: Vec<usize> = match &v.fields {
		Fields::Named(_) => {
			let mut indices = Vec::with_capacity(args.len());
			for (name, _) in &args {
				let name = field_name(name);
				let index = fields
					.iter()
					.position(|f| f.ident.as_ref().is_some_and(|id| *id == name))
					.ok_or_else(|| error(format!("`{}` has no field `{name}`", v.ident)))?;
				indices.push(index);
			}
			if let Some(f) = (0..fields.len()).find(|i| !indices.contains(i)) {
				let field = fields[f].ident.as_ref().map_or_default(ToString::to_string);
				return Err(error(format!("field `{field}` is no argument of the form")));
			}
			indices
		},
		Fields::Unnamed(_) | Fields::Unit if args.len() == fields.len() => (0..args.len()).collect(),
		Fields::Unnamed(_) | Fields::Unit => {
			return Err(error(format!(
				"the form has {} argument(s) for `{}`'s {} field(s)",
				args.len(),
				v.ident,
				fields.len()
			)));
		},
	};
	args
		.into_iter()
		.zip(indices)
		.map(|((name, how), field)| {
			let ty = &fields[field].ty;
			let ty = if how == How::Optional {
				option_of(ty).ok_or_else(|| {
					error(format!("`{{{name}}}` is in `[…]`: its field is an `Option`"))
				})?
			} else {
				ty.clone()
			};
			Ok(Slot { name, how, field, ty })
		})
		.collect()
}

/// `T` of `Option<T>`.
fn option_of(ty: &Type) -> Option<Type> {
	let Type::Path(path) = ty else {
		return None;
	};
	let last = path.path.segments.last()?;
	if last.ident != "Option" {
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

/// The doc comment's first paragraph, its lines joined.
fn help(attrs: &[Attribute]) -> String {
	let docs = attrs.iter().filter_map(|a| match &a.meta {
		Meta::NameValue(nv)
			if nv.path.is_ident("doc")
				&& let Expr::Lit(ExprLit { lit: Lit::Str(s), .. }) = &nv.value =>
		{
			Some(s.value())
		},
		_ => None,
	});
	let mut paragraph = Vec::new();
	// `split`, not `lines`: a `///` line with nothing after it is an empty
	// `doc`, which `lines` reads as no line at all.
	let lines = docs.flat_map(|doc| {
		doc.split('\n')
			.map(|l| l.trim().to_owned())
			.collect::<Vec<_>>()
	});
	for line in lines {
		if line.is_empty() {
			if paragraph.is_empty() {
				continue;
			}
			break;
		}
		paragraph.push(line);
	}
	paragraph.join(" ")
}

/// `pieces` as `Piece` expressions, numbering arguments from `next`.
fn piece_exprs(pieces: &[Piece], slots: &[Slot], next: &mut usize, g: &TokenStream) -> TokenStream {
	let mut out = Vec::with_capacity(pieces.len());
	for piece in pieces {
		out.push(match piece {
			Piece::Word(word) => quote!(#g::Piece::Word(#word)),
			Piece::Flag(word) => {
				let slot = *next;
				*next += 1;
				quote!(#g::Piece::Flag { word: #word, slot: #slot })
			},
			Piece::Arg { name, rest } => {
				let slot = *next;
				*next += 1;
				let ty = &slots[slot].ty;
				let kind = if *rest { quote!(Rest) } else { quote!(Arg) };
				quote!(#g::Piece::#kind { name: #name, slot: #slot, choices: <#ty as #g::Arg>::CHOICES })
			},
			Piece::Optional(group) => {
				let group = piece_exprs(group, slots, next, g);
				quote!(#g::Piece::Optional(&[#group]))
			},
		});
	}
	quote!(#(#out),*)
}

/// The variant's part of `claim`: its forms tried on the line, or its
/// flattened grammar asked.
fn read(v: &Variant<'_>, g: &TokenStream) -> TokenStream {
	let (ident, cfgs) = (v.ident, &v.cfgs);
	let lines = match &v.kind {
		Kind::Flat(ty) => {
			return quote! {
				#(#cfgs)*
				{
					if let ::core::option::Option::Some(read) = <#ty as #g::Grammar>::claim(tokens) {
						return ::core::option::Option::Some(read.map(Self::#ident));
					}
				}
			};
		},
		Kind::Lines { lines, .. } => lines,
	};
	let tries = lines.iter().map(|line| {
		let slots = &line.slots;
		let pieces = piece_exprs(&line.pieces, slots, &mut 0, g);
		let count = slots.len();
		let value = |slot: &Slot, i: usize| {
			let name = &slot.name;
			match slot.how {
				How::One => quote!(captures.arg(#i, #name)?),
				How::Optional => quote!(captures.opt(#i, #name)?),
				How::Rest => quote!(captures.rest(#i, #name)?),
				How::Flag => quote!(captures.flag(#i)),
			}
		};
		let command = match v.fields {
			Fields::Unit => quote!(Self::#ident),
			Fields::Unnamed(_) => {
				let values = slots.iter().enumerate().map(|(i, s)| value(s, i));
				quote!(Self::#ident(#(#values),*))
			},
			Fields::Named(named) => {
				let values = named.named.iter().enumerate().map(|(field, f)| {
					let (i, slot) = slots
						.iter()
						.enumerate()
						.find(|(_, s)| s.field == field)
						.expect("every field binds an argument");
					let value = value(slot, i);
					let name = &f.ident;
					quote!(#name: #value)
				});
				quote!(Self::#ident { #(#values),* })
			},
		};
		let captures = if count == 0 {
			quote!(_)
		} else {
			quote!(captures)
		};
		quote! {
			if let ::core::option::Option::Some(command) = parse.line(
				const { &[#pieces] },
				&mut [::core::option::Option::None; #count],
				|#captures| ::core::result::Result::Ok(#command),
			) {
				return ::core::option::Option::Some(::core::result::Result::Ok(command));
			}
		}
	});
	quote! {
		#(#cfgs)*
		{
			#(#tries)*
		}
	}
}

/// The variant's `Display` arm: its first form.
fn spell(v: &Variant<'_>, g: &TokenStream) -> TokenStream {
	let (ident, cfgs) = (v.ident, &v.cfgs);
	let line = match &v.kind {
		Kind::Flat(_) => {
			return quote! {
				#(#cfgs)*
				Self::#ident(inner) => ::core::fmt::Display::fmt(inner, f),
			};
		},
		Kind::Lines { lines, .. } => &lines[0],
	};
	let var = |slot: usize| format_ident!("v{slot}");
	let slots = &line.slots;
	let pattern = match v.fields {
		Fields::Unit => quote!(),
		Fields::Unnamed(_) => {
			let vars = (0..slots.len()).map(var);
			quote!((#(#vars),*))
		},
		Fields::Named(named) => {
			let binds = named.named.iter().enumerate().map(|(field, f)| {
				let slot = slots
					.iter()
					.position(|s| s.field == field)
					.unwrap_or_default();
				let (name, var) = (&f.ident, var(slot));
				quote!(#name: #var)
			});
			quote!({ #(#binds),* })
		},
	};
	let (body, _) = spell_pieces(&line.pieces, &mut 0);
	quote! {
		#(#cfgs)*
		Self::#ident #pattern => {
			let mut spell = #g::Spell::new(f);
			#body
			::core::result::Result::Ok(())
		},
	}
}

/// Statements spelling `pieces` (arguments numbered from `next`), and the
/// arguments directly among them that a group's presence hangs on.
fn spell_pieces(pieces: &[Piece], next: &mut usize) -> (TokenStream, Vec<usize>) {
	let var = |slot: usize| format_ident!("v{slot}");
	let mut body = Vec::with_capacity(pieces.len());
	let mut direct = Vec::new();
	for piece in pieces {
		body.push(match piece {
			Piece::Word(word) => quote!(spell.word(#word)?;),
			Piece::Flag(word) => {
				let v = var(*next);
				*next += 1;
				quote!(if *#v { spell.word(#word)?; })
			},
			Piece::Arg { rest, .. } => {
				let slot = *next;
				*next += 1;
				direct.push(slot);
				let v = var(slot);
				if *rest {
					quote!(spell.rest(#v)?;)
				} else {
					quote!(spell.arg(#v)?;)
				}
			},
			Piece::Optional(group) => {
				let (inner, own) = spell_pieces(group, next);
				let vars: Vec<Ident> = own.into_iter().map(var).collect();
				quote! {
					if let (#(::core::option::Option::Some(#vars),)*) = (#(#vars,)*) {
						#inner
					}
				}
			},
		});
	}
	(quote!(#(#body)*), direct)
}
