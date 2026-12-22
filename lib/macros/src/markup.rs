//! Markup grammar for the `ui!` macro, lifted from an earlier `dom!`/`view!`
//! grammar.
//!
//! Parses a single-root element tree with attributes, `{expr}` interpolation,
//! string children, and child-level `for`, `if`, and `match` control flow.
//! Extensions over that grammar: component tags with paths (`<kit::NavRow/>`),
//! namespaced attribute names (`on:click`, `class:on`), and `ref=name`
//! (parsed as an ordinary bare attribute). Lowering lives in [`crate::ui`].

use proc_macro2::{Delimiter, Group, Ident, Spacing, Span, TokenStream as TokenStream2, TokenTree};
use quote::quote;
use syn::{Arm, Expr, ExprForLoop, ExprIf, ExprMatch, Lit, LitStr, parse2};

/// One markup element: `<name attrs…>children…</name>` or `<name attrs…/>`.
pub struct Element {
	/// Tag name as written, with its classification.
	pub name:     Name,
	/// Attributes in source order.
	pub attrs:    Vec<Attr>,
	/// Children in source order.
	pub children: Vec<Child>,
}

/// A tag name as written in the opening tag.
pub struct Name {
	/// Source text (`div`, `kit::NavRow`, `i:chevron-right`), used to match
	/// the closing tag and in messages.
	pub text: String,
	/// Span of the first token of the name.
	pub span: Span,
	/// What the name refers to.
	pub kind: NameKind,
}

/// Classification of a tag name.
pub enum NameKind {
	/// Lowercase (possibly dashed) element tag.
	Tag,
	/// Component type path: uppercase first letter, or any `a::B` path. Holds
	/// the path tokens as written.
	Component(TokenStream2),
	/// `<i:name/>` icon shorthand; holds the dashed icon name.
	Icon(String),
	/// `<i:{expr}/>` with a value from the caller's icon set.
	DynamicIcon(TokenStream2),
}

/// One attribute: `name`, `ns:name`, optionally followed by `=value`.
pub struct Attr {
	/// Namespace prefix (`on` in `on:click`), if any.
	pub ns:        Option<String>,
	/// Local (possibly dashed) name.
	pub name:      String,
	/// Span of the attribute's first token.
	pub span:      Span,
	/// Span of the local name.
	pub name_span: Span,
	/// The value.
	pub value:     AttrValue,
}

/// An attribute value.
pub enum AttrValue {
	/// No `=value`.
	Flag,
	/// `"string"`.
	String(LitStr),
	/// `{expr}`; holds the validated expression tokens.
	Expr(TokenStream2),
	/// Bare word, number, or percent, as a string literal.
	Bare(LitStr),
}

/// A child of an element.
pub enum Child {
	/// Nested markup.
	Element(Element),
	/// `{expr}`.
	Expr(TokenStream2),
	/// `"literal"` text.
	String(LitStr),
	/// Child-level control flow.
	Control(Control),
	/// `|index, key| <row/>`: the row template of a virtual list or grid.
	Row(RowTemplate),
}

/// The lazily bound row of `<VirtualList>` / `<VirtualGrid>`.
pub struct RowTemplate {
	/// The closure parameters between the bars.
	pub params: TokenStream2,
	/// Span of the opening bar.
	pub span:   Span,
	/// The row's root element, or a `match` choosing one per kind of row.
	pub body:   RowBody,
}

/// What a row template makes.
pub enum RowBody {
	/// One root element for every row.
	Element(Element),
	/// `match expr { pattern => <root/>, … }`: each kind of row its own root,
	/// attributes and handlers. A key stays one kind.
	Match(MatchControl),
}

/// Child-level control flow.
pub enum Control {
	/// `for pat in expr { children }`.
	For(ForControl),
	/// `if … { children } else if … { children } else { children }`.
	If(IfControl),
	/// `match expr { pat => children, … }`.
	Match(MatchControl),
}

/// `for` loop over children.
pub struct ForControl {
	/// `for pat in expr` tokens.
	pub head: TokenStream2,
	/// Optional `, key = expression` in a compiled retained loop.
	pub key:  Option<TokenStream2>,
	/// Loop body.
	pub body: Vec<Child>,
}

/// `if` chain over children.
pub struct IfControl {
	/// `if …` / `else if …` branches in order.
	pub branches:  Vec<IfBranch>,
	/// Final `else` body.
	pub else_body: Option<Vec<Child>>,
}

/// One `if` branch.
pub struct IfBranch {
	/// `if cond` / `if let pat = expr` tokens.
	pub head: TokenStream2,
	/// Branch body.
	pub body: Vec<Child>,
}

/// `match` over children.
pub struct MatchControl {
	/// `match expr` tokens.
	pub head: TokenStream2,
	/// Arms in order.
	pub arms: Vec<MatchArm>,
}

/// One `match` arm.
pub struct MatchArm {
	/// Pattern and guard tokens before `=>`.
	pub prefix: TokenStream2,
	/// Arm body.
	pub body:   Vec<Child>,
}

/// Recursive-descent parser over a flat token list.
pub struct Parser {
	tokens: Vec<TokenTree>,
	at:     usize,
}

/// Whether a name starts with an uppercase letter (a component type).
fn starts_uppercase(name: &str) -> bool {
	name.chars().next().is_some_and(char::is_uppercase)
}

impl Parser {
	/// Creates a parser over `input`.
	pub fn new(input: TokenStream2) -> Self {
		Self { tokens: input.into_iter().collect(), at: 0 }
	}

	/// The next unconsumed token.
	pub fn peek(&self) -> Option<&TokenTree> {
		self.tokens.get(self.at)
	}

	fn next(&mut self) -> Option<TokenTree> {
		let token = self.tokens.get(self.at).cloned()?;
		self.at += 1;
		Some(token)
	}

	fn punct(&self, ch: char) -> bool {
		matches!(self.peek(), Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
	}

	fn keyword(&self, keyword: &str) -> bool {
		matches!(self.peek(), Some(TokenTree::Ident(ident)) if ident == keyword)
	}

	/// Whether a `::` path separator starts at `at`.
	fn path_sep(&self, at: usize) -> bool {
		matches!(
			self.tokens.get(at),
			Some(TokenTree::Punct(punct)) if punct.as_char() == ':' && punct.spacing() == Spacing::Joint
		) && matches!(
			self.tokens.get(at + 1),
			Some(TokenTree::Punct(punct)) if punct.as_char() == ':'
		)
	}

	fn take_punct(&mut self, ch: char) -> Option<Span> {
		if !self.punct(ch) {
			return None;
		}
		let span = self.peek().expect("punctuation was just checked").span();
		self.at += 1;
		Some(span)
	}

	fn expect_punct(&mut self, ch: char, message: &str) -> syn::Result<Span> {
		self.take_punct(ch).ok_or_else(|| {
			let span = self.peek().map_or_else(Span::call_site, TokenTree::span);
			syn::Error::new(span, message)
		})
	}

	fn ident(&mut self, message: &str) -> syn::Result<Ident> {
		match self.next() {
			Some(TokenTree::Ident(ident)) => Ok(ident),
			Some(token) => Err(syn::Error::new(token.span(), message)),
			None => Err(syn::Error::new(Span::call_site(), message)),
		}
	}

	fn word(&mut self, message: &str) -> syn::Result<(String, Span)> {
		let ident = self.ident(message)?;
		Ok((ident.to_string(), ident.span()))
	}

	fn finish_dashed(&mut self, mut value: String, message: &str) -> syn::Result<String> {
		while self.take_punct('-').is_some() {
			let (part, _) = self.word(message)?;
			value.push('-');
			value.push_str(&part);
		}
		Ok(value)
	}

	fn dashed_name(&mut self, message: &str) -> syn::Result<(String, Span)> {
		let (name, span) = self.word(message)?;
		let name = self.finish_dashed(name, "expected a word after `-`")?;
		Ok((name, span))
	}

	fn tag_name(&mut self) -> syn::Result<Name> {
		let start = self.at;
		let leading = self.path_sep(self.at);
		if leading {
			self.at += 2;
		}
		let first = self.ident("expected a tag name")?;
		let span = first.span();

		if leading || self.path_sep(self.at) {
			let mut text = if leading {
				String::from("::")
			} else {
				String::new()
			};
			text.push_str(&first.to_string());
			let mut last = first;
			while self.path_sep(self.at) {
				self.at += 2;
				last = self.ident("expected a path segment after `::`")?;
				text.push_str("::");
				text.push_str(&last.to_string());
			}
			if !starts_uppercase(&last.to_string()) {
				return Err(syn::Error::new(
					last.span(),
					"a component path must end in a type name with an uppercase first letter",
				));
			}
			let path = self.tokens[start..self.at].iter().cloned().collect();
			return Ok(Name { text, span, kind: NameKind::Component(path) });
		}

		let text = first.to_string();
		if self.take_punct(':').is_some() {
			if text != "i" {
				return Err(syn::Error::new(span, "only `i:name` icon shorthand may contain `:`"));
			}
			if let Some(TokenTree::Group(group)) = self.peek()
				&& group.delimiter() == Delimiter::Brace
			{
				let expr = parse_expr_group(group.clone())?;
				self.at += 1;
				return Ok(Name { text: "i:{…}".into(), span, kind: NameKind::DynamicIcon(expr) });
			}
			let (icon, _) = self.dashed_name("expected an icon name after `i:`")?;
			return Ok(Name { text: format!("i:{icon}"), span, kind: NameKind::Icon(icon) });
		}
		if starts_uppercase(&text) {
			if let Some(dash) = self.take_punct('-') {
				return Err(syn::Error::new(dash, "component names cannot contain `-`"));
			}
			let path = TokenStream2::from(TokenTree::Ident(first));
			return Ok(Name { text, span, kind: NameKind::Component(path) });
		}
		let text = self.finish_dashed(text, "expected a word after `-`")?;
		Ok(Name { text, span, kind: NameKind::Tag })
	}

	/// Parses one element, including its children and closing tag.
	pub fn element(&mut self) -> syn::Result<Element> {
		self.expect_punct('<', "expected `<` to start an element")?;
		if self.punct('/') {
			let span = self.peek().expect("slash was just checked").span();
			return Err(syn::Error::new(span, "unexpected closing tag"));
		}

		let name = self.tag_name()?;
		let mut attrs = Vec::new();
		let self_closing = loop {
			if self.take_punct('>').is_some() {
				break false;
			}
			if self.take_punct('/').is_some() {
				self.expect_punct('>', "expected `>` after `/`")?;
				break true;
			}
			if self.peek().is_none() {
				return Err(syn::Error::new(name.span, "unterminated opening tag"));
			}
			attrs.push(self.attr()?);
		};

		if self_closing {
			return Ok(Element { name, attrs, children: Vec::new() });
		}

		let mut children = Vec::new();
		loop {
			let Some(_) = self.peek() else {
				return Err(syn::Error::new(name.span, format!("unclosed tag <{}>", name.text)));
			};
			if self.punct('<')
				&& matches!(
					self.tokens.get(self.at + 1),
					Some(TokenTree::Punct(punct)) if punct.as_char() == '/'
				) {
				self.at += 2;
				let close = self.tag_name()?;
				self.expect_punct('>', "expected `>` after closing tag")?;
				if close.text != name.text {
					return Err(syn::Error::new(
						close.span,
						format!(
							"mismatched closing tag: expected </{}>, found </{}>",
							name.text, close.text
						),
					));
				}
				break;
			}
			children.push(self.child()?);
		}

		Ok(Element { name, attrs, children })
	}

	fn fragment(mut self) -> syn::Result<Vec<Child>> {
		let mut children = Vec::new();
		while self.peek().is_some() {
			children.push(self.child()?);
		}
		Ok(children)
	}

	fn child(&mut self) -> syn::Result<Child> {
		if self.punct('<') {
			return self.element().map(Child::Element);
		}
		if self.keyword("for") {
			return self.for_control().map(Child::Control);
		}
		if self.keyword("if") {
			return self.if_control().map(Child::Control);
		}
		if self.keyword("match") {
			return self.match_control().map(Child::Control);
		}
		if let Some(span) = self.take_punct('|') {
			let mut params = TokenStream2::new();
			loop {
				match self.next() {
					Some(TokenTree::Punct(bar)) if bar.as_char() == '|' => break,
					Some(token) => params.extend([token]),
					None => {
						return Err(syn::Error::new(span, "expected `|params| <row/>`"));
					},
				}
			}
			let body = if self.punct('<') {
				RowBody::Element(self.element()?)
			} else if self.keyword("match") {
				let Control::Match(arms) = self.match_control()? else {
					unreachable!("match_control parses a match");
				};
				RowBody::Match(arms)
			} else {
				return Err(syn::Error::new(
					span,
					"a row template is `|params| <row/>` or `|params| match … { pattern => <row/> }`",
				));
			};
			return Ok(Child::Row(RowTemplate { params, span, body }));
		}

		let Some(token) = self.peek() else {
			return Err(syn::Error::new(Span::call_site(), "expected a child"));
		};
		match token {
			TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
				let Some(TokenTree::Group(group)) = self.next() else {
					unreachable!("peeked group changed");
				};
				Ok(Child::Expr(parse_expr_group(group)?))
			},
			TokenTree::Literal(_) => {
				let token = self.next().expect("peeked literal changed");
				Ok(Child::String(string_literal(
					token,
					"text content must be a string literal or {expr}",
				)?))
			},
			_ => Err(syn::Error::new(
				token.span(),
				"text content must be a string literal or {expr}, or control flow",
			)),
		}
	}

	fn control_head(
		&mut self,
		start: usize,
		valid: impl Fn(TokenStream2) -> bool,
		message: &str,
	) -> syn::Result<(TokenStream2, Group)> {
		for end in start + 1..self.tokens.len() {
			let TokenTree::Group(group) = &self.tokens[end] else {
				continue;
			};
			if group.delimiter() != Delimiter::Brace {
				continue;
			}
			let head = self.tokens[start..end]
				.iter()
				.cloned()
				.collect::<TokenStream2>();
			if !valid(quote!(#head {})) {
				continue;
			}
			self.at = end + 1;
			return Ok((head, group.clone()));
		}
		Err(syn::Error::new(self.tokens[start].span(), message))
	}

	fn for_control(&mut self) -> syn::Result<Control> {
		let start = self.at;
		fn key_split(tokens: TokenStream2) -> Option<(TokenStream2, TokenStream2)> {
			let ts: Vec<_> = tokens.into_iter().collect();
			let i = ts.windows(3).position(|w| {
				matches!(&w[0],TokenTree::Punct(c) if c.as_char()==',')
					&& matches!(&w[1],TokenTree::Ident(k) if k=="key")
					&& matches!(&w[2],TokenTree::Punct(c) if c.as_char()=='=')
			})?;
			Some((ts[..i].iter().cloned().collect(), ts[i + 3..].iter().cloned().collect()))
		}
		let (head, body) = self.control_head(
			start,
			|tokens| {
				if parse2::<ExprForLoop>(tokens.clone()).is_ok() {
					return true;
				}
				let mut ts: Vec<_> = tokens.into_iter().collect();
				ts.pop();
				key_split(ts.into_iter().collect()).is_some_and(|(head, key)| {
					parse2::<ExprForLoop>(quote!(#head {})).is_ok() && parse2::<Expr>(key).is_ok()
				})
			},
			"expected `for pattern in expression [, key = expression] { children }`",
		)?;
		let (head, key) =
			key_split(head.clone()).map_or((head, None), |(head, key)| (head, Some(key)));
		Ok(Control::For(ForControl { head, key, body: parse_child_group(body)? }))
	}

	fn if_control(&mut self) -> syn::Result<Control> {
		let mut branches = Vec::new();
		let mut else_body = None;
		loop {
			let start = self.at;
			let (head, body) = self.control_head(
				start,
				|tokens| parse2::<ExprIf>(tokens).is_ok(),
				"expected `if condition { children }`",
			)?;
			branches.push(IfBranch { head, body: parse_child_group(body)? });
			if !self.keyword("else") {
				break;
			}
			let else_span = self.next().expect("peeked else changed").span();
			if self.keyword("if") {
				continue;
			}
			let Some(TokenTree::Group(body)) = self.next() else {
				return Err(syn::Error::new(else_span, "expected `if` or `{ children }` after `else`"));
			};
			if body.delimiter() != Delimiter::Brace {
				return Err(syn::Error::new(body.span(), "expected `{ children }` after `else`"));
			}
			else_body = Some(parse_child_group(body)?);
			break;
		}
		Ok(Control::If(IfControl { branches, else_body }))
	}

	fn match_control(&mut self) -> syn::Result<Control> {
		let start = self.at;
		let (head, body) = self.control_head(
			start,
			|tokens| parse2::<ExprMatch>(tokens).is_ok(),
			"expected `match expression { pattern => children }`",
		)?;
		let arms = Self::new(body.stream()).match_arms()?;
		Ok(Control::Match(MatchControl { head, arms }))
	}

	fn match_arms(mut self) -> syn::Result<Vec<MatchArm>> {
		let mut arms = Vec::new();
		while self.peek().is_some() {
			if self.take_punct(',').is_some() {
				if self.peek().is_none() {
					break;
				}
				return Err(syn::Error::new(
					self.peek().expect("checked next match arm").span(),
					"expected a match pattern after `,`",
				));
			}
			let start = self.at;
			let arrow = (start..self.tokens.len().saturating_sub(1))
				.find(|&at| {
					matches!(&self.tokens[at], TokenTree::Punct(punct) if punct.as_char() == '=')
						&& matches!(&self.tokens[at + 1], TokenTree::Punct(punct) if punct.as_char() == '>')
				})
				.ok_or_else(|| {
					syn::Error::new(self.tokens[start].span(), "expected `=>` after match pattern")
				})?;
			let prefix = self.tokens[start..arrow]
				.iter()
				.cloned()
				.collect::<TokenStream2>();
			parse2::<Arm>(quote!(#prefix => (),)).map_err(|error| {
				syn::Error::new(self.tokens[start].span(), format!("invalid match arm: {error}"))
			})?;
			self.at = arrow + 2;
			let body = self.match_arm_body()?;
			arms.push(MatchArm { prefix, body });
			self.take_punct(',');
		}
		Ok(arms)
	}

	fn match_arm_body(&mut self) -> syn::Result<Vec<Child>> {
		let Some(token) = self.peek() else {
			return Err(syn::Error::new(Span::call_site(), "expected children after `=>`"));
		};
		if let TokenTree::Group(group) = token
			&& group.delimiter() == Delimiter::Brace
		{
			let Some(TokenTree::Group(group)) = self.next() else {
				unreachable!("peeked group changed");
			};
			return parse_child_group(group);
		}
		Ok(vec![self.child()?])
	}

	fn attr(&mut self) -> syn::Result<Attr> {
		let (first, span) = self.dashed_name("expected an attribute name")?;
		let (ns, name, name_span) = if self.take_punct(':').is_some() {
			let custom = first == "style" && self.take_punct('-').is_some();
			if custom && self.take_punct('-').is_none() {
				return Err(syn::Error::new(span, "custom properties start with `style:--`"));
			}
			let (mut name, name_span) =
				self.dashed_name(&format!("expected an attribute name after `{first}:`"))?;
			if custom {
				name.insert_str(0, "--");
			}
			// `bind:class:on`, `bind:style:--progress`, `bind:attr:aria-label`.
			if first == "bind" && self.take_punct(':').is_some() {
				name.push(':');
				while self.take_punct('-').is_some() {
					name.push('-');
				}
				let (target, _) = self.dashed_name(&format!("expected a name after `bind:{name}`"))?;
				name.push_str(&target);
			}
			(Some(first), name, name_span)
		} else {
			(None, first, span)
		};
		let value = if self.take_punct('=').is_none() {
			AttrValue::Flag
		} else {
			self.attr_value()?
		};
		Ok(Attr { ns, name, span, name_span, value })
	}

	fn attr_value(&mut self) -> syn::Result<AttrValue> {
		let Some(token) = self.next() else {
			return Err(syn::Error::new(Span::call_site(), "expected an attribute value"));
		};
		match token {
			TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
				Ok(AttrValue::Expr(parse_expr_group(group)?))
			},
			TokenTree::Group(group) => {
				Err(syn::Error::new(group.span(), "quote this value or use `{expr}`"))
			},
			TokenTree::Ident(ident) => {
				let span = ident.span();
				let value = self
					.finish_dashed(ident.to_string(), "expected a word after `-` in attribute value")?;
				Ok(AttrValue::Bare(LitStr::new(&value, span)))
			},
			TokenTree::Literal(literal) => {
				let span = literal.span();
				let number = match parse2::<Lit>(TokenTree::Literal(literal.clone()).into()) {
					Ok(Lit::Str(value)) => return Ok(AttrValue::String(value)),
					Ok(Lit::Int(integer)) => integer.suffix().is_empty(),
					Ok(Lit::Float(float)) => float.suffix().is_empty(),
					_ => false,
				};
				if !number {
					return Err(syn::Error::new(span, "quote this value"));
				}
				let mut value = literal.to_string();
				if self.take_punct('%').is_some() {
					value.push('%');
				}
				Ok(AttrValue::Bare(LitStr::new(&value, span)))
			},
			other => Err(syn::Error::new(other.span(), "quote this value")),
		}
	}
}

/// Validates the contents of a `{expr}` group as one expression.
pub fn parse_expr_group(group: Group) -> syn::Result<TokenStream2> {
	let tokens = group.stream();
	if tokens.is_empty() {
		return Err(syn::Error::new(group.span(), "expected an expression inside braces"));
	}
	parse2::<Expr>(tokens.clone())?;
	Ok(tokens)
}

/// Parses a `{ children }` control-flow body; a body that is not markup but is
/// a block expression becomes one `{expr}` child.
pub fn parse_child_group(group: Group) -> syn::Result<Vec<Child>> {
	let tokens = group.stream();
	match Parser::new(tokens).fragment() {
		Ok(children) => Ok(children),
		Err(markup_error) => {
			let expression = TokenStream2::from(TokenTree::Group(group));
			if parse2::<Expr>(expression.clone()).is_ok() {
				Ok(vec![Child::Expr(expression)])
			} else {
				Err(markup_error)
			}
		},
	}
}

/// Parses `token` as a string literal, failing with `message`.
pub fn string_literal(token: TokenTree, message: &str) -> syn::Result<LitStr> {
	let span = token.span();
	parse2::<LitStr>(token.into()).map_err(|_| syn::Error::new(span, message))
}
