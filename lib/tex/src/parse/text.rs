//! Text mode inside math (`\text{…}`, `\textbf{…}`, `\mbox{…}`, the bodies of
//! `\colorbox` and `\tag`): spaces are kept (runs collapse to one), text
//! escapes decode, TeX's dash and quote ligatures apply, `$…$` / `\(…\)`
//! switch back to math and nested text commands change the font. Runs stay
//! borrowed from the source unless something had to be rewritten.

use std::borrow::Cow;

use aiden_i18n::tr;
use xutf::IntoUnicodeNormalized;

use super::{Cs, Open, Parser, Scope, Stop, commands::single_or_group, error, unexpected};
use crate::{
	Error,
	ast::{List, Node, TextFont},
	symbols::{self, Alphabet},
};

/// The font of a text-mode command.
pub(super) fn text_font(name: &str) -> Option<TextFont> {
	Some(match name {
		"text" | "textrm" | "textnormal" | "textup" | "textmd" | "textsc" | "mbox" | "hbox" => {
			TextFont::Regular
		},
		"textbf" => TextFont::Bold,
		"textit" | "textsl" | "emph" => TextFont::Italic,
		"textsf" => TextFont::Sans,
		"texttt" => TextFont::Mono,
		_ => return None,
	})
}

/// The font an old-style text declaration (`\bf`, `\it`, …) selects for
/// the rest of its group.
fn text_declaration(name: &str) -> Option<TextFont> {
	Some(match name {
		"rm" | "normalfont" | "upshape" | "mdseries" => TextFont::Regular,
		"bf" | "bfseries" => TextFont::Bold,
		"it" | "itshape" | "sl" | "slshape" | "em" => TextFont::Italic,
		"sf" | "sffamily" => TextFont::Sans,
		"tt" | "ttfamily" => TextFont::Mono,
		_ => return None,
	})
}

/// Text being collected: a source slice until something forces a copy.
enum Run {
	Empty,
	Borrowed { start: usize, end: usize },
	Owned(String),
}

impl Run {
	/// Appends the source text `start..end` unchanged.
	fn keep(&mut self, src: &str, start: usize, end: usize) {
		match self {
			Self::Empty => *self = Self::Borrowed { start, end },
			Self::Borrowed { end: last, .. } if *last == start => *last = end,
			Self::Borrowed { start: first, end: last } => {
				let mut text = String::with_capacity(*last - *first + end - start);
				text.push_str(&src[*first..*last]);
				text.push_str(&src[start..end]);
				*self = Self::Owned(text);
			},
			Self::Owned(text) => text.push_str(&src[start..end]),
		}
	}

	/// Appends `ch`, which the source spells differently.
	fn replace(&mut self, src: &str, ch: char) {
		match self {
			Self::Empty => *self = Self::Owned(ch.to_string()),
			Self::Borrowed { start, end } => {
				let mut text = src[*start..*end].to_owned();
				text.push(ch);
				*self = Self::Owned(text);
			},
			Self::Owned(text) => text.push(ch),
		}
	}

	/// Moves the collected text to `nodes`.
	fn flush<'a>(&mut self, src: &'a str, font: TextFont, nodes: &mut List<'a>) {
		let text = match std::mem::replace(self, Self::Empty) {
			Self::Empty => return,
			Self::Borrowed { start, end } => Cow::Borrowed(&src[start..end]),
			Self::Owned(text) => Cow::Owned(text),
		};
		push_node(nodes, Node::Text { text, font });
	}
}

/// Pushes `node`, joining a text run to a preceding one in the same font.
fn push_node<'a>(nodes: &mut List<'a>, node: Node<'a>) {
	if let Node::Text { text, font } = &node
		&& let Some(Node::Text { text: last, font: last_font }) = nodes.last_mut()
		&& last_font == font
	{
		last.to_mut().push_str(text);
		return;
	}
	nodes.push(node);
}

impl<'a> Parser<'a> {
	/// The text-mode argument of `of`: a `{…}` group or one character, as a
	/// [`Node::Text`] (or a group when it mixes fonts, math or spaces).
	pub(super) fn text_argument(&mut self, of: &str, font: TextFont) -> Result<Node<'a>, Error> {
		self.skip_space();
		let at = self.pos;
		match self.peek() {
			Some('{') => {
				self.pos += 1;
				let nodes = self.text_body(font, at)?;
				Ok(single_or_group(nodes))
			},
			Some(ch) if !matches!(ch, '}' | '&' | '^' | '_' | '\\' | '$') => {
				self.pos += ch.len_utf8();
				Ok(Node::Text { text: Cow::Borrowed(&self.src[at..self.pos]), font })
			},
			_ => Err(error(tr!("error.missing_argument", command = of), at)),
		}
	}

	/// Text up to the `}` matching the `{` at `open`, which is consumed.
	fn text_body(&mut self, mut font: TextFont, open: usize) -> Result<List<'a>, Error> {
		self.enter()?;
		let src = self.src;
		let mut nodes = List::new();
		let mut run = Run::Empty;
		// Fonts of the enclosing inner groups, restored at their `}`.
		let mut outer_fonts = Vec::new();
		loop {
			let at = self.pos;
			let Some(ch) = self.peek() else {
				return Err(error(tr!("error.missing_token", token = "}"), open));
			};
			self.pos += ch.len_utf8();
			match ch {
				'}' => match outer_fonts.pop() {
					None => break,
					Some(outer) => {
						if outer != font {
							run.flush(src, font, &mut nodes);
							font = outer;
						}
					},
				},
				'{' => outer_fonts.push(font),
				'$' => {
					run.flush(src, font, &mut nodes);
					let math = self.inline_math(Scope::Dollar, at)?;
					nodes.push(Node::Group(math));
				},
				'\\' => {
					self.pos = at;
					let cs = self.control_sequence();
					self.text_command(cs, &mut font, &mut run, &mut nodes)?;
				},
				'%' => {
					self.pos = src[self.pos..]
						.find('\n')
						.map_or(src.len(), |nl| self.pos + nl + 1);
				},
				'~' => run.replace(src, ' '),
				' ' | '\t' | '\n' | '\r' => {
					while self
						.peek()
						.is_some_and(|ch| matches!(ch, ' ' | '\t' | '\n' | '\r'))
					{
						self.pos += 1;
					}
					if &src[at..self.pos] == " " {
						run.keep(src, at, self.pos);
					} else {
						run.replace(src, ' ');
					}
				},
				'-' if self.eat('-') => {
					run.replace(src, if self.eat('-') { '—' } else { '–' });
				},
				'`' => run.replace(src, if self.eat('`') { '“' } else { '‘' }),
				'\'' => run.replace(src, if self.eat('\'') { '”' } else { '’' }),
				_ => run.keep(src, at, self.pos),
			}
		}
		run.flush(src, font, &mut nodes);
		self.depth -= 1;
		Ok(nodes)
	}

	/// A control sequence in text mode; a font declaration (`\bf`) changes
	/// `font` for the rest of the group.
	fn text_command(
		&mut self,
		cs: Cs<'a>,
		font: &mut TextFont,
		run: &mut Run,
		nodes: &mut List<'a>,
	) -> Result<(), Error> {
		let src = self.src;
		if cs.name.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
			self.skip_space();
		}
		if let Some(ch) = symbols::text_symbol(cs.name) {
			run.replace(src, ch);
			return Ok(());
		}
		if let Some(mark) = symbols::text_accent(cs.name) {
			return self.text_accent(cs, mark, *font, run, nodes);
		}
		if let Some(declared) = text_declaration(cs.name) {
			run.flush(src, *font, nodes);
			*font = declared;
			return Ok(());
		}
		let font = *font;
		match cs.name {
			"%" | "$" | "_" | "{" | "}" | "&" | "#" | "*" => run.keep(src, cs.at + 1, self.pos),
			"textbackslash" => run.replace(src, '\\'),
			"relax" => {},
			" " | "\t" | "\n" | "\r" | "\\" | "newline" => run.replace(src, ' '),
			"(" => {
				run.flush(src, font, nodes);
				let math = self.inline_math(Scope::Paren, cs.at)?;
				nodes.push(Node::Group(math));
			},
			"textcolor" => {
				run.flush(src, font, nodes);
				let (color, _) = self.color(cs.raw, None)?;
				let body = self.text_argument(cs.raw, font)?;
				nodes.push(Node::Color { color, body: vec![body] });
			},
			name => {
				run.flush(src, font, nodes);
				if let Some(inner) = text_font(name) {
					match self.text_argument(cs.raw, inner)? {
						Node::Group(list) => list.into_iter().for_each(|node| push_node(nodes, node)),
						node => push_node(nodes, node),
					}
				} else if let Some(width) = self.space(cs)? {
					nodes.push(Node::Space(width));
				} else {
					nodes.push(self.unknown(cs.raw));
				}
			},
		}
		Ok(())
	}

	/// A text accent met in math mode, as a text node.
	pub(super) fn accented_text(&mut self, cs: Cs<'a>, mark: char) -> Result<Node<'a>, Error> {
		let (mut run, mut nodes) = (Run::Empty, List::new());
		self.text_accent(cs, mark, TextFont::Regular, &mut run, &mut nodes)?;
		run.flush(self.src, TextFont::Regular, &mut nodes);
		Ok(single_or_group(nodes))
	}

	/// A text accent (`\"o`, `\'{e}`, `\v{c}`, `\'\i`) on the first character
	/// of its argument, precomposed where Unicode has the letter.
	fn text_accent(
		&mut self,
		cs: Cs<'a>,
		mark: char,
		font: TextFont,
		run: &mut Run,
		nodes: &mut List<'a>,
	) -> Result<(), Error> {
		let src = self.src;
		let (arg, _) = self.raw_argument(cs.raw)?;
		let arg = arg.trim();
		let base = match arg.strip_prefix('\\') {
			Some(name) => {
				let Some(ch) = symbols::text_symbol(name) else {
					run.flush(src, font, nodes);
					nodes.push(self.unknown(arg));
					return Ok(());
				};
				Cow::Owned(ch.to_string())
			},
			None => Cow::Borrowed(arg),
		};
		let mut chars = base.chars();
		match chars.next() {
			Some(first) => {
				// `\"{\i}` is how TeX spells ï: the accent replaces the dot.
				let dotted = match first {
					'ı' => 'i',
					'ȷ' => 'j',
					ch => ch,
				};
				let composed = String::from_iter([dotted, mark]).into_nfc();
				let mut composed = composed.chars();
				if let (Some(letter), None) = (composed.next(), composed.next()) {
					run.replace(src, letter);
				} else {
					run.replace(src, first);
					run.replace(src, mark);
				}
			},
			None => run.replace(src, mark),
		}
		for ch in chars {
			run.replace(src, ch);
		}
		Ok(())
	}

	/// Math inside text, after its `$` or `\(` at `open`, in the default
	/// alphabet.
	fn inline_math(&mut self, scope: Scope, open: usize) -> Result<List<'a>, Error> {
		let outer = std::mem::replace(&mut self.alphabet, Alphabet::Math);
		let parsed = self.list(scope);
		self.alphabet = outer;
		let (math, stopped) = parsed?;
		if stopped.stop != Stop::MathEnd {
			return Err(unexpected(stopped, Open::Math(open)));
		}
		Ok(math)
	}
}
