//! Control sequences in math mode: structure (fractions, radicals,
//! delimiters, scripts limits), declarations that wrap the rest of their
//! group (`\color`, `\displaystyle`, `\bf`), spacing, colors and the symbol
//! tables.

use std::borrow::Cow;

use aiden_color::{Rgba8, xcolor};
use aiden_i18n::tr;

use super::{Cs, Open, Parser, Rest, Scope, Stop, Stopped, error, unexpected};
use crate::{
	Error,
	ast::{Class, Frac, Lap, Limits, List, MathStyle, Node, OpNucleus, TextFont},
	symbols::{self, Placement},
};

/// One math unit: 1/18 em.
const MU: f32 = 1.0 / 18.0;

/// The interword space of `~` and `\ `.
pub(super) const INTERWORD: f32 = 1.0 / 3.0;

impl<'a> Parser<'a> {
	/// Handles the control sequence `cs`, pushing what it produces to `out`.
	/// Returns the stop when `cs` ends the list (`\\`, `\end`, `\right`) or a
	/// declaration consumed the rest of it.
	pub(super) fn command(
		&mut self,
		cs: Cs<'a>,
		out: &mut List<'a>,
		rest: Rest,
	) -> Result<Option<Stopped<'a>>, Error> {
		let stop = |stop| Ok(Some(Stopped { stop, at: cs.at }));
		match cs.name {
			"\\" => {
				self.star();
				self.row_space();
				return stop(Stop::Row);
			},
			"cr" | "newline" => return stop(Stop::Row),
			"end" => {
				let (name, _) = self.raw_group(cs.raw)?;
				return stop(Stop::End(name.trim()));
			},
			"right" => {
				let delim = self.delimiter(cs.raw)?;
				return stop(Stop::Right(delim));
			},
			")" if matches!(rest, Rest::Scope(Scope::Paren)) => return stop(Stop::MathEnd),
			"color" => {
				let (color, _) = self.color(cs.raw, None)?;
				let (body, stopped) = self.rest(rest)?;
				out.push(Node::Color { color, body });
				return Ok(stopped);
			},
			"displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" => {
				let style = match cs.name {
					"displaystyle" => MathStyle::Display,
					"textstyle" => MathStyle::Text,
					"scriptstyle" => MathStyle::Script,
					_ => MathStyle::ScriptScript,
				};
				let (body, stopped) = self.rest(rest)?;
				out.push(Node::Style { style, body });
				return Ok(stopped);
			},
			// Stray math delimiters, italic correction, discretionary hyphen
			// and commands without a visible effect.
			"(" | ")" | "[" | "]" | "/" | "-" | "relax" | "nobreak" | "allowbreak"
			| "displaybreak" | "normalcolor" | "notag" | "nonumber" => {},
			"hline" | "hdashline" => {
				return Err(error(tr!("error.misplaced_token", token = cs.raw), cs.at));
			},
			"limits" | "nolimits" | "displaylimits" => set_limits(out, match cs.name {
				"limits" => Limits::Always,
				"nolimits" => Limits::Never,
				_ => Limits::Display,
			}),
			"begin" => {
				let node = self.environment(cs)?;
				out.push(node);
			},
			"substack" => {
				let node = self.substack(cs)?;
				out.push(node);
			},
			"left" => {
				let node = self.left_right(cs)?;
				out.push(node);
			},
			"middle" => {
				if self.left_depth == 0 {
					return Err(error(
						tr!("error.unmatched_middle", middle = r"\middle", left = r"\left"),
						cs.at,
					));
				}
				let delim = self.delimiter(cs.raw)?;
				out.push(Node::Middle(delim));
			},
			"{" => out.push(Node::Symbol { ch: '{', class: Class::Open }),
			"}" => out.push(Node::Symbol { ch: '}', class: Class::Close }),
			"|" => out.push(Node::Symbol { ch: '‖', class: Class::Ord }),
			"#" => out.push(Node::Symbol { ch: '#', class: Class::Ord }),
			"$" => out.push(Node::Symbol { ch: '$', class: Class::Ord }),
			"%" => out.push(Node::Symbol { ch: '%', class: Class::Ord }),
			"&" => out.push(Node::Symbol { ch: '&', class: Class::Ord }),
			"_" => out.push(Node::Symbol { ch: '_', class: Class::Ord }),
			"implies" | "impliedby" | "iff" => {
				let ch = match cs.name {
					"implies" => '⟹',
					"impliedby" => '⟸',
					_ => '⟺',
				};
				out.extend([
					Node::Space(5.0 * MU),
					Node::Symbol { ch, class: Class::Rel },
					Node::Space(5.0 * MU),
				]);
			},
			"bmod" => {
				out.extend([Node::Space(5.0 * MU), mod_text(), Node::Space(5.0 * MU)]);
			},
			"pmod" | "mod" | "pod" => self.modulus(cs, out)?,
			"tag" => self.tag(cs, out)?,
			"label" => {
				self.raw_group(cs.raw)?;
			},
			"eqref" | "ref" => {
				let (label, _) = self.raw_group(cs.raw)?;
				let text = Node::Text { text: Cow::Borrowed(label), font: TextFont::Regular };
				if cs.name == "eqref" {
					out.extend([open_paren(), text, close_paren()]);
				} else {
					out.push(text);
				}
			},
			_ => {
				if let Some(alphabet) = symbols::alphabet_declaration(cs.name) {
					self.alphabet = alphabet;
				} else if let Some(width) = self.space(cs)? {
					out.push(Node::Space(width));
				} else {
					let node = self.atom(cs)?;
					out.push(node);
				}
			},
		}
		Ok(None)
	}

	/// The rest of the enclosing list, for a declaration.
	fn rest(&mut self, rest: Rest) -> Result<(List<'a>, Option<Stopped<'a>>), Error> {
		match rest {
			Rest::Scope(scope) => {
				let (list, stopped) = self.list(scope)?;
				Ok((list, Some(stopped)))
			},
			Rest::Nothing => Ok((List::new(), None)),
		}
	}

	/// Commands producing one node; unknown ones become [`Node::Error`].
	fn atom(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		let name = cs.name;
		if let Some((ch, class)) = symbols::symbol(name) {
			return Ok(Node::Symbol { ch: self.alphabet.apply(ch), class });
		}
		if let Some((ch, limits)) = symbols::big_operator(name) {
			return Ok(Node::Op { nucleus: OpNucleus::Symbol(ch), limits });
		}
		if let Some((text, limits)) = symbols::function(name) {
			return Ok(Node::Op { nucleus: OpNucleus::Name(Cow::Borrowed(text)), limits });
		}
		if let Some(font) = super::text::text_font(name) {
			return self.text_argument(cs.raw, font);
		}
		if let Some(alphabet) = symbols::alphabet(name) {
			let outer = std::mem::replace(&mut self.alphabet, alphabet);
			let body = self.argument(cs.raw);
			self.alphabet = outer;
			return Ok(single_or_group(body?));
		}
		if let Some(accent) = symbols::accent(name) {
			let body = self.argument(cs.raw)?;
			return Ok(Node::Accent {
				accent: accent.ch,
				body,
				stretchy: accent.stretchy,
				under: accent.under,
			});
		}
		if let Some((ch, placement)) = symbols::brace(name) {
			let body = self.argument(cs.raw)?;
			return Ok(Node::Brace { body, ch, over: placement == Placement::Over, label: None });
		}
		if let Some(ch) = symbols::extensible_arrow(name) {
			let under = self.optional_list()?.filter(|list| !list.is_empty());
			let over = Some(self.argument(cs.raw)?).filter(|list| !list.is_empty());
			return Ok(Node::Arrow { ch, over, under });
		}
		if let Some((size, class)) = big_delimiter(name) {
			let ch = self.delimiter(cs.raw)?;
			return Ok(Node::SizedDelim { ch, size, class });
		}
		Ok(match name {
			"frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => self.frac(cs)?,
			"genfrac" => self.genfrac(cs)?,
			"sqrt" => {
				let index = self.optional_list()?;
				let body = self.argument(cs.raw)?;
				Node::Radical { index, body }
			},
			"not" => negate(self.argument(cs.raw)?),
			"operatorname" | "operatornamewithlimits" => {
				let limits = if self.star() || name == "operatornamewithlimits" {
					Limits::Display
				} else {
					Limits::Never
				};
				let (raw, _) = self.raw_argument(cs.raw)?;
				Node::Op { nucleus: OpNucleus::Name(operator_name(raw)), limits }
			},
			"bra" | "ket" | "braket" | "set" | "Bra" | "Ket" | "Braket" | "Set" => self.braket(cs)?,
			"cancel" | "bcancel" | "xcancel" => Node::Cancel {
				body:    self.argument(cs.raw)?,
				rising:  name != "bcancel",
				falling: name != "cancel",
			},
			"smash" => {
				let (height, depth) = match self.optional_raw()? {
					None => (true, true),
					Some((option, at)) => match option.trim() {
						"t" => (true, false),
						"b" => (false, true),
						"tb" | "bt" | "" => (true, true),
						_ => {
							return Err(error(tr!("error.invalid_smash_option", command = r"\smash"), at));
						},
					},
				};
				Node::Smash { body: self.argument(cs.raw)?, height, depth }
			},
			"llap" | "rlap" | "clap" | "mathllap" | "mathrlap" | "mathclap" => {
				let align = match name.trim_start_matches("math") {
					"llap" => Lap::Left,
					"rlap" => Lap::Right,
					_ => Lap::Center,
				};
				let body = if name.starts_with("math") {
					self.argument(cs.raw)?
				} else {
					vec![self.text_argument(cs.raw, TextFont::Regular)?]
				};
				Node::Lap { body, align }
			},
			// Links cannot be followed inside a formula: the label stands in.
			"href" => {
				self.raw_group(cs.raw)?;
				single_or_group(self.argument(cs.raw)?)
			},
			"url" => {
				let (url, _) = self.raw_group(cs.raw)?;
				Node::Text { text: Cow::Borrowed(url), font: TextFont::Mono }
			},
			"textcolor" => {
				let (color, _) = self.color(cs.raw, None)?;
				let body = self.argument(cs.raw)?;
				Node::Color { color, body }
			},
			"colorbox" => {
				let (background, _) = self.color(cs.raw, None)?;
				let body = self.text_argument(cs.raw, TextFont::Regular)?;
				Node::Boxed { body: vec![body], background: Some(background), frame: None }
			},
			"fcolorbox" => {
				let (frame, model) = self.color(cs.raw, None)?;
				let (background, _) = self.color(cs.raw, model)?;
				let body = self.text_argument(cs.raw, TextFont::Regular)?;
				Node::Boxed {
					body:       vec![body],
					background: Some(background),
					frame:      Some(Some(frame)),
				}
			},
			"boxed" => {
				let body = self.argument(cs.raw)?;
				Node::Boxed {
					body:       vec![Node::Style { style: MathStyle::Display, body }],
					background: None,
					frame:      Some(None),
				}
			},
			"fbox" | "framebox" => {
				self.optional_raw()?;
				let body = self.text_argument(cs.raw, TextFont::Regular)?;
				Node::Boxed { body: vec![body], background: None, frame: Some(None) }
			},
			"phantom" | "hphantom" | "vphantom" => {
				let body = self.argument(cs.raw)?;
				Node::Phantom { body, width: name != "vphantom", height: name != "hphantom" }
			},
			"mathstrut" | "strut" => Node::Phantom {
				body:   vec![Node::Symbol { ch: '(', class: Class::Open }],
				width:  false,
				height: true,
			},
			"overline" | "underline" | "underbar" => {
				let body = self.argument(cs.raw)?;
				Node::Line { body, over: name == "overline" }
			},
			"overset" | "underset" | "stackrel" => {
				let script = self.argument(cs.raw)?;
				let base = self.argument(cs.raw)?;
				let class = if name == "stackrel" {
					Class::Rel
				} else {
					class_of(&base)
				};
				let (over, under) = if name == "underset" {
					(None, Some(script))
				} else {
					(Some(script), None)
				};
				Node::Stack { base, over, under, class }
			},
			"mathord" | "mathop" | "mathbin" | "mathrel" | "mathopen" | "mathclose" | "mathpunct"
			| "mathinner" => {
				let body = self.argument(cs.raw)?;
				with_class(body, match name {
					"mathord" => Class::Ord,
					"mathop" => Class::Op,
					"mathbin" => Class::Bin,
					"mathrel" => Class::Rel,
					"mathopen" => Class::Open,
					"mathclose" => Class::Close,
					"mathpunct" => Class::Punct,
					_ => Class::Inner,
				})
			},
			_ => {
				// Text-mode symbols and accents in math, as LaTeX typesets
				// them after a warning: `\textdegree`, `\"a`.
				if let Some(ch) = symbols::text_symbol(name) {
					let text = Cow::Owned(ch.to_string());
					Node::Text { text, font: TextFont::Regular }
				} else if let Some(mark) = symbols::text_accent(name) {
					self.accented_text(cs, mark)?
				} else {
					self.unknown(cs.raw)
				}
			},
		})
	}

	/// `\frac`, `\dfrac`, `\tfrac`, `\cfrac` and the `\binom` family.
	fn frac(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		let continued = cs.name == "cfrac";
		if continued {
			self.optional_raw()?;
		}
		let num = self.argument(cs.raw)?;
		let den = self.argument(cs.raw)?;
		let binom = cs.name.ends_with("binom");
		let style = match cs.name.as_bytes().first() {
			Some(b'd') => Some(MathStyle::Display),
			Some(b't') => Some(MathStyle::Text),
			_ => None,
		};
		let (open, close) = if binom {
			(Some('('), Some(')'))
		} else {
			(None, None)
		};
		Ok(Node::Frac(Frac { num, den, bar: !binom, open, close, style, continued }))
	}

	/// `\genfrac{left}{right}{thickness}{style}{num}{den}`.
	fn genfrac(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		let delimiter = |parser: &mut Self| {
			let (text, at) = parser.raw_argument(cs.raw)?;
			match text.trim() {
				"" | "." => Ok(None),
				token => symbols::delimiter(token)
					.map(Some)
					.ok_or_else(|| error(tr!("error.invalid_delimiter"), at)),
			}
		};
		let open = delimiter(self)?;
		let close = delimiter(self)?;
		let (thickness, at) = self.raw_group(cs.raw)?;
		let bar = match thickness.trim() {
			"" => true,
			text => {
				exact_dimension(text).ok_or_else(|| error(tr!("error.invalid_dimension"), at))? != 0.0
			},
		};
		let (style, at) = self.raw_group(cs.raw)?;
		let style = match style.trim() {
			"" => None,
			"0" => Some(MathStyle::Display),
			"1" => Some(MathStyle::Text),
			"2" => Some(MathStyle::Script),
			"3" => Some(MathStyle::ScriptScript),
			_ => return Err(error(tr!("error.invalid_genfrac_style", command = r"\genfrac"), at)),
		};
		let num = self.argument(cs.raw)?;
		let den = self.argument(cs.raw)?;
		Ok(Node::Frac(Frac { num, den, bar, open, close, style, continued: false }))
	}

	/// The braket package as `KaTeX` defines it: `\bra`, `\ket`, `\braket`
	/// and `\set` at text size; `\Bra`, `\Ket`, `\Braket` and `\Set` as
	/// `\left … \right`, where the bars of `\Braket` and the first bar of
	/// `\Set` become `\middle` delimiters.
	fn braket(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		let body = self.argument(cs.raw)?;
		let (open, close) = match cs.name {
			"bra" | "Bra" => ('⟨', '|'),
			"ket" | "Ket" => ('|', '⟩'),
			"braket" | "Braket" => ('⟨', '⟩'),
			_ => ('{', '}'),
		};
		let fixed = |inner: List<'a>| {
			let mut list = vec![Node::Symbol { ch: open, class: Class::Open }];
			list.extend(inner);
			list.push(Node::Symbol { ch: close, class: Class::Close });
			with_class(list, Class::Inner)
		};
		let sized = |body| Node::LeftRight { open: Some(open), body, close: Some(close) };
		let middle = |pad: f32| {
			move |ch| [Node::Space(pad * MU), Node::Middle(Some(ch)), Node::Space(pad * MU)]
		};
		Ok(match cs.name {
			"bra" | "ket" | "braket" => fixed(vec![Node::Group(body)]),
			"set" => {
				let mut inner = vec![Node::Space(3.0 * MU)];
				inner.extend(replace_bars(body, 1, |ch| {
					let mid = if ch == '|' { '∣' } else { '∥' };
					[Node::Symbol { ch: mid, class: Class::Rel }]
				}));
				inner.push(Node::Space(3.0 * MU));
				fixed(inner)
			},
			"Set" => {
				let mut inner = vec![Node::Space(4.0 * MU)];
				inner.extend(replace_bars(body, 1, middle(5.0)));
				inner.push(Node::Space(4.0 * MU));
				sized(inner)
			},
			"Braket" => sized(replace_bars(body, usize::MAX, middle(3.0))),
			_ => sized(body),
		})
	}

	/// `\pmod{n}`, `\mod{n}`, `\pod{n}` with amsmath's spacing.
	fn modulus(&mut self, cs: Cs<'a>, out: &mut List<'a>) -> Result<(), Error> {
		let arg = self.argument(cs.raw)?;
		match cs.name {
			"mod" => {
				out.extend([Node::Space(12.0 * MU), mod_text(), Node::Space(6.0 * MU)]);
				out.extend(arg);
			},
			"pmod" => {
				out.extend([Node::Space(8.0 * MU), open_paren(), mod_text(), Node::Space(6.0 * MU)]);
				out.extend(arg);
				out.push(close_paren());
			},
			_ => {
				out.extend([Node::Space(8.0 * MU), open_paren()]);
				out.extend(arg);
				out.push(close_paren());
			},
		}
		Ok(())
	}

	/// `\tag{…}` in place as `(…)` after a `\qquad`; `\tag*{…}` bare.
	fn tag(&mut self, cs: Cs<'a>, out: &mut List<'a>) -> Result<(), Error> {
		let bare = self.star();
		let text = self.text_argument(cs.raw, TextFont::Regular)?;
		out.push(Node::Space(2.0));
		if bare {
			out.push(text);
		} else {
			out.extend([open_paren(), text, close_paren()]);
		}
		Ok(())
	}

	/// `\left … \right` after the `\left`.
	fn left_right(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		let open = self.delimiter(cs.raw)?;
		self.left_depth += 1;
		let (body, stopped) = self.list(Scope::Group)?;
		self.left_depth -= 1;
		match stopped.stop {
			Stop::Right(close) => Ok(Node::LeftRight { open, body, close }),
			_ => Err(unexpected(stopped, Open::Left(cs.at))),
		}
	}

	/// The delimiter token after `\left`, `\right`, `\middle` or `\big`.
	fn delimiter(&mut self, of: &str) -> Result<Option<char>, Error> {
		self.skip_space();
		let at = self.pos;
		let token = match self.peek() {
			Some('\\') => self.control_sequence().raw,
			Some(ch) => {
				self.pos += ch.len_utf8();
				&self.src[at..self.pos]
			},
			None => "",
		};
		match token {
			"." => Ok(None),
			_ => symbols::delimiter(token)
				.map(Some)
				.ok_or_else(|| error(tr!("error.missing_delimiter", command = of), at)),
		}
	}

	/// An optional `[…]` argument parsed as math.
	pub(super) fn optional_list(&mut self) -> Result<Option<List<'a>>, Error> {
		self.skip_space();
		if self.peek() != Some('[') {
			return Ok(None);
		}
		let open = self.pos;
		self.pos += 1;
		let (list, stopped) = self.list(Scope::Optional)?;
		if stopped.stop != Stop::Bracket {
			return Err(unexpected(stopped, Open::Bracket(open)));
		}
		Ok(Some(list))
	}

	/// A color argument with its optional `[model]` (defaulting to
	/// `default_model`); returns the color and the model used.
	pub(super) fn color(
		&mut self,
		of: &str,
		default_model: Option<&'a str>,
	) -> Result<(Rgba8, Option<&'a str>), Error> {
		let model = self
			.optional_raw()?
			.map(|(model, _)| model)
			.or(default_model);
		let (spec, at) = self.raw_argument(of)?;
		let color = xcolor::parse(model, spec)
			.ok_or_else(|| error(tr!("error.invalid_color", color = spec.trim()), at))?;
		Ok((color, model))
	}

	/// The width in em of a spacing command, `None` for other commands.
	pub(super) fn space(&mut self, cs: Cs<'a>) -> Result<Option<f32>, Error> {
		let width = match cs.name {
			"," | "thinspace" => 3.0 * MU,
			":" | ">" | "medspace" => 4.0 * MU,
			";" | "thickspace" => 5.0 * MU,
			"!" | "negthinspace" => -3.0 * MU,
			"negmedspace" => -4.0 * MU,
			"negthickspace" => -5.0 * MU,
			" " | "\t" | "\n" | "\r" | "space" | "nobreakspace" => INTERWORD,
			"quad" => 1.0,
			"qquad" => 2.0,
			"enspace" | "enskip" => 0.5,
			"hspace" | "mspace" => {
				self.star();
				let (text, at) = self.raw_group(cs.raw)?;
				exact_dimension(text).ok_or_else(|| error(tr!("error.invalid_dimension"), at))?
			},
			"kern" | "mkern" | "hskip" | "mskip" => {
				self.skip_space();
				let at = self.pos;
				if self.peek() == Some('{') {
					let (text, at) = self.raw_group(cs.raw)?;
					exact_dimension(text).ok_or_else(|| error(tr!("error.invalid_dimension"), at))?
				} else {
					let (width, len) = dimension(&self.src[at..])
						.ok_or_else(|| error(tr!("error.invalid_dimension"), at))?;
					self.pos += len;
					width
				}
			},
			_ => return Ok(None),
		};
		Ok(Some(width))
	}

	/// Consumes the `[length]` after `\\` when it holds a dimension.
	fn row_space(&mut self) {
		let start = self.pos;
		if let Ok(Some((text, _))) = self.optional_raw()
			&& exact_dimension(text).is_some()
		{
			return;
		}
		self.pos = start;
	}

	/// A required `{…}` argument as source text, and its offset.
	pub(super) fn raw_group(&mut self, of: &str) -> Result<(&'a str, usize), Error> {
		self.skip_space();
		let open = self.pos;
		if !self.eat('{') {
			return Err(error(tr!("error.missing_argument", command = of), open));
		}
		let start = self.pos;
		let mut depth = 0usize;
		while let Some(&b) = self.src.as_bytes().get(self.pos) {
			match b {
				b'\\' => {
					self.skip_escape();
					continue;
				},
				b'{' => depth += 1,
				b'}' if depth == 0 => {
					self.pos += 1;
					return Ok((&self.src[start..self.pos - 1], start));
				},
				b'}' => depth -= 1,
				_ => {},
			}
			self.pos += 1;
		}
		Err(error(tr!("error.missing_token", token = "}"), open))
	}

	/// A required argument as source text: a `{…}` group, or one character
	/// or control sequence.
	pub(super) fn raw_argument(&mut self, of: &str) -> Result<(&'a str, usize), Error> {
		self.skip_space();
		let at = self.pos;
		match self.peek() {
			Some('{') => self.raw_group(of),
			Some('\\') => Ok((self.control_sequence().raw, at)),
			Some(ch) if !matches!(ch, '}' | '&' | '^' | '_') => {
				self.pos += ch.len_utf8();
				Ok((&self.src[at..self.pos], at))
			},
			_ => Err(error(tr!("error.missing_argument", command = of), at)),
		}
	}

	/// An optional `[…]` argument as source text, and its offset.
	pub(super) fn optional_raw(&mut self) -> Result<Option<(&'a str, usize)>, Error> {
		self.skip_space();
		let open = self.pos;
		if !self.eat('[') {
			return Ok(None);
		}
		let start = self.pos;
		let (mut braces, mut brackets) = (0usize, 0usize);
		while let Some(&b) = self.src.as_bytes().get(self.pos) {
			match b {
				b'\\' => {
					self.skip_escape();
					continue;
				},
				b'{' => braces += 1,
				b'}' => braces = braces.saturating_sub(1),
				b'[' if braces == 0 => brackets += 1,
				b']' if braces == 0 && brackets == 0 => {
					self.pos += 1;
					return Ok(Some((&self.src[start..self.pos - 1], start)));
				},
				b']' if braces == 0 => brackets -= 1,
				_ => {},
			}
			self.pos += 1;
		}
		Err(error(tr!("error.missing_token", token = "]"), open))
	}

	/// Steps over a backslash and the character it escapes.
	fn skip_escape(&mut self) {
		self.pos += 1;
		if let Some(ch) = self.peek() {
			self.pos += ch.len_utf8();
		}
	}
}

/// Sets the limits of the operator `out` ends with (`\sum\limits`,
/// `\int_0^1\limits`); ignored after anything else.
fn set_limits(out: &mut [Node<'_>], new: Limits) {
	let op = match out.last_mut() {
		Some(Node::Scripts { base, .. }) => base.as_mut(),
		Some(node) => node,
		None => return,
	};
	if let Node::Op { limits, .. } = op {
		*limits = new;
	}
}

/// `\not` applied to its argument: the precomposed negation of a symbol,
/// else the argument struck through.
fn negate(arg: List<'_>) -> Node<'_> {
	match single(arg) {
		Ok(Node::Symbol { ch, class }) => match symbols::negation(ch) {
			Some(negated) => Node::Symbol { ch: negated, class },
			None => Node::Negate(Box::new(Node::Symbol { ch, class })),
		},
		Ok(node) => Node::Negate(Box::new(node)),
		Err(list) => Node::Negate(Box::new(Node::Group(list))),
	}
}

/// `list` with its first `limit` top-level bars (`|`, `‖`) replaced by what
/// `with` makes of them.
fn replace_bars<'a, const N: usize>(
	list: List<'a>,
	limit: usize,
	with: impl Fn(char) -> [Node<'a>; N],
) -> List<'a> {
	let mut left = limit;
	let mut out = List::with_capacity(list.len());
	for node in list {
		match node {
			Node::Symbol { ch: ch @ ('|' | '‖'), .. } if left > 0 => {
				left -= 1;
				out.extend(with(ch));
			},
			node => out.push(node),
		}
	}
	out
}

/// `\mathbin{…}` and friends: a symbol takes the class, anything else is
/// wrapped in a [`Node::Stack`] without scripts carrying it.
fn with_class(body: List<'_>, class: Class) -> Node<'_> {
	match (class, single(body)) {
		(Class::Op, Ok(Node::Symbol { ch, .. })) => {
			Node::Op { nucleus: OpNucleus::Symbol(ch), limits: Limits::Display }
		},
		(Class::Op, Ok(op @ Node::Op { .. })) => op,
		(_, Ok(Node::Symbol { ch, .. })) => Node::Symbol { ch, class },
		(Class::Ord, Ok(node)) => Node::Group(vec![node]),
		(Class::Ord, Err(list)) => Node::Group(list),
		(_, Ok(node)) => Node::Stack { base: vec![node], over: None, under: None, class },
		(_, Err(list)) => Node::Stack { base: list, over: None, under: None, class },
	}
}

/// The only node of `list`, or the list itself.
fn single(mut list: List<'_>) -> Result<Node<'_>, List<'_>> {
	if list.len() == 1
		&& let Some(node) = list.pop()
	{
		return Ok(node);
	}
	Err(list)
}

/// A one-node list as its node, anything else as a group.
pub(super) fn single_or_group(list: List<'_>) -> Node<'_> {
	single(list).unwrap_or_else(Node::Group)
}

/// The class a stacked base keeps: that of its only atom, else ordinary.
fn class_of(list: &[Node<'_>]) -> Class {
	fn node_class(node: &Node<'_>) -> Class {
		match node {
			Node::Symbol { class, .. }
			| Node::Stack { class, .. }
			| Node::SizedDelim { class, .. } => *class,
			Node::Op { .. } => Class::Op,
			Node::Scripts { base, .. } => node_class(base),
			Node::LeftRight { .. } => Class::Inner,
			Node::Arrow { .. } => Class::Rel,
			_ => Class::Ord,
		}
	}
	match list {
		[node] => node_class(node),
		_ => Class::Ord,
	}
}

/// The size and class of `\big`, `\Bigl`, `\biggr`, `\Biggm`, ….
fn big_delimiter(name: &str) -> Option<(u8, Class)> {
	let (base, class) = match name.as_bytes().last() {
		Some(b'l') => (&name[..name.len() - 1], Class::Open),
		Some(b'r') => (&name[..name.len() - 1], Class::Close),
		Some(b'm') => (&name[..name.len() - 1], Class::Rel),
		_ => (name, Class::Ord),
	};
	let size = match base {
		"big" => 1,
		"Big" => 2,
		"bigg" => 3,
		"Bigg" => 4,
		_ => return None,
	};
	Some((size, class))
}

/// The upright name of `\operatorname{…}`: math-mode spaces dropped,
/// spacing commands as a space, escapes decoded, other commands and braces
/// ignored. Borrowed unless something had to go.
fn operator_name(raw: &str) -> Cow<'_, str> {
	let trimmed = raw.trim();
	if !trimmed.contains(|ch: char| ch.is_whitespace() || matches!(ch, '\\' | '{' | '}' | '~')) {
		return Cow::Borrowed(trimmed);
	}
	let mut name = String::with_capacity(trimmed.len());
	let mut chars = trimmed.chars().peekable();
	while let Some(ch) = chars.next() {
		match ch {
			'\\' => match chars.next() {
				Some(',' | ':' | ';' | '>' | ' ' | '!') => name.push(' '),
				Some(escaped @ ('_' | '%' | '&' | '#' | '$' | '{' | '}')) => name.push(escaped),
				Some(letter) if letter.is_ascii_alphabetic() => {
					while chars.next_if(char::is_ascii_alphabetic).is_some() {}
				},
				_ => {},
			},
			'~' => name.push(' '),
			'{' | '}' => {},
			ch if ch.is_whitespace() => {},
			ch => name.push(ch),
		}
	}
	Cow::Owned(name)
}

/// A dimension filling all of `text` (surrounding spaces aside), in em.
fn exact_dimension(text: &str) -> Option<f32> {
	let text = text.trim();
	dimension(text)
		.filter(|&(_, len)| len == text.len())
		.map(|(width, _)| width)
}

/// A TeX dimension at the start of `text` (`-1.5em`, `3 mu`, `.5ex`,
/// `10pt`): its width in em (1 em = 10 pt = 18 mu) and its length in bytes.
fn dimension(text: &str) -> Option<(f32, usize)> {
	let bytes = text.as_bytes();
	let mut i = 0;
	let mut sign = 1.0;
	while let Some(&b) = bytes.get(i) {
		match b {
			b'-' => sign = -sign,
			b'+' | b' ' => {},
			_ => break,
		}
		i += 1;
	}
	let mut value = 0.0f32;
	let mut digits = 0;
	while let Some(&d) = bytes.get(i).filter(|b| b.is_ascii_digit()) {
		value = value * 10.0 + f32::from(d - b'0');
		i += 1;
		digits += 1;
	}
	if matches!(bytes.get(i), Some(b'.' | b',')) {
		i += 1;
		let mut scale = 0.1;
		while let Some(&d) = bytes.get(i).filter(|b| b.is_ascii_digit()) {
			value += f32::from(d - b'0') * scale;
			scale /= 10.0;
			i += 1;
			digits += 1;
		}
	}
	if digits == 0 {
		return None;
	}
	while bytes.get(i) == Some(&b' ') {
		i += 1;
	}
	let em = match text.get(i..i + 2)? {
		"em" => 1.0,
		"ex" => 0.431,
		"mu" => MU,
		"pt" => 0.1,
		"pc" => 1.2,
		"in" => 7.227,
		"bp" => 0.100_375,
		"cm" => 2.845_276,
		"mm" => 0.284_527_6,
		"dd" => 0.107_000_5,
		"cc" => 1.284_006,
		"sp" => 0.1 / 65536.0,
		_ => return None,
	};
	Some((sign * value * em, i + 2))
}

/// The upright `mod` of the modulus commands.
const fn mod_text<'a>() -> Node<'a> {
	Node::Text { text: Cow::Borrowed("mod"), font: TextFont::Regular }
}

const fn open_paren<'a>() -> Node<'a> {
	Node::Symbol { ch: '(', class: Class::Open }
}

const fn close_paren<'a>() -> Node<'a> {
	Node::Symbol { ch: ')', class: Class::Close }
}
