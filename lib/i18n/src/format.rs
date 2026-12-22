//! A small ICU `MessageFormat` interpreter and validator.

use std::{
	borrow::Cow,
	collections::{BTreeMap, BTreeSet},
	fmt::{self, Display, Write},
};

use crate::{
	Locale, fmt as localized,
	plural::{self, PluralCategory, PluralOperands},
};

/// A value passed to an ICU message argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg<'a> {
	/// A borrowed string.
	Str(&'a str),
	/// An owned string.
	Owned(String),
	/// A signed integer.
	Int(i64),
	/// An unsigned integer.
	Uint(u64),
	/// A floating-point number.
	Float(f64),
	/// A boolean.
	Bool(bool),
}

impl Arg<'_> {
	/// Stores a displayable value as an owned string.
	pub fn display(value: &impl Display) -> Self {
		Self::Owned(value.to_string())
	}

	pub(crate) fn operands(&self) -> Option<PluralOperands> {
		match self {
			Self::Str(value) => PluralOperands::parse(value),
			Self::Owned(value) => PluralOperands::parse(value),
			_ => self.number().map(Number::operands),
		}
	}

	pub(crate) fn matches_exact(&self, selector: &str) -> bool {
		let Some(selector) = selector.strip_prefix('=').and_then(Number::parse) else {
			return false;
		};
		self
			.number()
			.is_some_and(|number| number.is_equal(selector))
	}

	fn number(&self) -> Option<Number> {
		match self {
			Self::Str(value) => Number::parse(value),
			Self::Owned(value) => Number::parse(value),
			Self::Int(value) => Some(Number::Int(i128::from(*value))),
			Self::Uint(value) => Some(Number::Int(i128::from(*value))),
			Self::Float(value) => Some(Number::Float(*value)),
			Self::Bool(_) => None,
		}
	}

	fn select_key(&self) -> Cow<'_, str> {
		match self {
			Self::Str(value) => Cow::Borrowed(value),
			Self::Owned(value) => Cow::Borrowed(value),
			Self::Bool(true) => Cow::Borrowed("true"),
			Self::Bool(false) => Cow::Borrowed("false"),
			_ => Cow::Owned(self.to_string()),
		}
	}
}

impl Display for Arg<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Str(value) => f.write_str(value),
			Self::Owned(value) => f.write_str(value),
			Self::Int(value) => Display::fmt(value, f),
			Self::Uint(value) => Display::fmt(value, f),
			Self::Float(value) => Display::fmt(value, f),
			Self::Bool(value) => Display::fmt(value, f),
		}
	}
}

impl<'a> From<&'a str> for Arg<'a> {
	fn from(value: &'a str) -> Self {
		Self::Str(value)
	}
}

impl<'a> From<&'a String> for Arg<'a> {
	fn from(value: &'a String) -> Self {
		Self::Str(value)
	}
}

impl From<String> for Arg<'_> {
	fn from(value: String) -> Self {
		Self::Owned(value)
	}
}

impl<'a> From<Cow<'a, str>> for Arg<'a> {
	fn from(value: Cow<'a, str>) -> Self {
		match value {
			Cow::Borrowed(value) => Self::Str(value),
			Cow::Owned(value) => Self::Owned(value),
		}
	}
}

impl<'a> From<&'a Cow<'_, str>> for Arg<'a> {
	fn from(value: &'a Cow<'_, str>) -> Self {
		Self::Str(value)
	}
}

macro_rules! from_args {
	($variant:ident($storage:ty): $($type:ty),+) => {
		$(impl From<$type> for Arg<'_> {
			fn from(value: $type) -> Self { Self::$variant(value as $storage) }
		})+
	};
}

from_args!(Int(i64): i8, i16, i32, i64, isize);
from_args!(Uint(u64): u8, u16, u32, u64, usize);
from_args!(Float(f64): f32, f64);

impl From<bool> for Arg<'_> {
	fn from(value: bool) -> Self {
		Self::Bool(value)
	}
}

/// Formats a pattern with its named arguments.
/// Invalid syntax or an unavailable argument is left as source text.
pub fn format_message(locale: &Locale, pattern: &str, args: &[(&str, Arg<'_>)]) -> String {
	format_message_cow(locale, pattern, args).into_owned()
}

/// Formats a pattern, borrowing unchanged text when no formatting is needed.
pub fn format_message_cow<'a>(
	locale: &Locale,
	pattern: &'a str,
	args: &[(&str, Arg<'_>)],
) -> Cow<'a, str> {
	format_with_pound(locale, pattern, args, None)
}

pub(crate) fn format_plural_form(
	locale: &Locale,
	pattern: &str,
	args: &[(&str, Arg<'_>)],
	count: Option<&Arg<'_>>,
) -> String {
	format_with_pound(locale, pattern, args, count.and_then(Arg::number)).into_owned()
}

fn format_with_pound<'a>(
	locale: &Locale,
	pattern: &'a str,
	args: &[(&str, Arg<'_>)],
	pound: Option<Number>,
) -> Cow<'a, str> {
	if !pattern.contains(['{', '}']) && (pound.is_none() || !pattern.contains('#')) {
		return Cow::Borrowed(pattern);
	}
	let mut parser = Parser::new(pattern);
	let mut output = String::with_capacity(pattern.len());
	let mode = Mode::Render { locale, args, pound };
	if parser.message(0, mode, &mut output).is_ok() {
		Cow::Owned(output)
	} else {
		Cow::Borrowed(pattern)
	}
}

/// The kind of value required by a message argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VarKind {
	/// Any displayable value.
	Any,
	/// A number.
	Number,
	/// A number used in a cardinal plural.
	Plural,
	/// A number used in an ordinal plural.
	SelectOrdinal,
	/// A value used to select a named branch.
	Select,
}

/// The named arguments required by a valid pattern.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageSchema {
	/// The required arguments, indexed by name.
	pub vars: BTreeMap<String, VarKind>,
}

/// An invalid ICU `MessageFormat` pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{reason} at byte {offset}")]
pub struct FormatError {
	/// The byte offset at which the error was found.
	pub offset: usize,
	/// The validation failure.
	pub reason: &'static str,
}

/// Validates a pattern, collecting arguments from all branches.
pub fn validate_message(pattern: &str) -> Result<MessageSchema, FormatError> {
	let mut schema = MessageSchema::default();
	let mut parser = Parser { schema: Some(&mut schema), ..Parser::new(pattern) };
	parser.message(0, Mode::Skip, &mut String::new())?;
	Ok(schema)
}

/// Accents and expands visible text while preserving arguments and ICU control
/// syntax. Right-to-left pseudo-localization wraps the entire message in a bidi
/// isolate.
pub fn pseudo_localize(text: &str, rtl: bool) -> String {
	let mut output = String::with_capacity(text.len() + 12);
	if rtl {
		output.push('\u{2067}');
	}
	output.push('[');
	let start = output.len();
	let mut parser = Parser::new(text);
	if parser.message(0, Mode::Pseudo, &mut output).is_err() {
		output.truncate(start);
		output.push_str(text);
	}
	for _ in 0..(parser.accented / 5).min(8) {
		output.push('·');
	}
	output.push(']');
	if rtl {
		output.push('\u{2069}');
	}
	output
}

#[derive(Clone, Copy, Debug)]
enum Number {
	Int(i128),
	Float(f64),
}

impl Number {
	fn parse(text: &str) -> Option<Self> {
		let text = text.trim();
		if let Ok(number) = text.parse() {
			Some(Self::Int(number))
		} else {
			text
				.parse::<f64>()
				.ok()
				.filter(|value| value.is_finite())
				.map(Self::Float)
		}
	}

	const fn float(self) -> f64 {
		match self {
			Self::Int(value) => value as f64,
			Self::Float(value) => value,
		}
	}

	fn is_equal(self, other: Self) -> bool {
		match (self, other) {
			(Self::Int(a), Self::Int(b)) => a == b,
			(Self::Int(a), Self::Float(b)) | (Self::Float(b), Self::Int(a)) => {
				b.is_finite() && b.fract() == 0.0 && b == a as f64 && b as i128 == a
			},
			(Self::Float(a), Self::Float(b)) => a == b,
		}
	}

	fn subtract(self, offset: Self) -> Self {
		if let (Self::Int(value), Self::Int(offset)) = (self, offset)
			&& let Some(adjusted) = value.checked_sub(offset)
		{
			return Self::Int(adjusted);
		}
		Self::Float(self.float() - offset.float())
	}

	fn operands(self) -> PluralOperands {
		if let Self::Int(value) = self
			&& let Ok(magnitude) = u64::try_from(value.unsigned_abs())
		{
			return magnitude.into();
		}
		self.float().into()
	}

	fn format(self, locale: &Locale, style: &str) -> String {
		match style {
			"bytes" => localized::format_bytes(locale, match self {
				Self::Int(value) => value.clamp(0, i128::from(u64::MAX)) as u64,
				Self::Float(value) => value as u64,
			}),
			"percent" => localized::format_percent(locale, self.float(), None),
			_ => {
				if let Self::Int(value) = self {
					if let Ok(value) = i64::try_from(value) {
						return localized::format_int(locale, value);
					}
					if let Ok(value) = u64::try_from(value) {
						return localized::format_uint(locale, value);
					}
				}
				localized::format_float(locale, self.float(), (style == "integer").then_some(0))
			},
		}
	}
}

#[derive(Clone, Copy)]
enum Mode<'a> {
	Render { locale: &'a Locale, args: &'a [(&'a str, Arg<'a>)], pound: Option<Number> },
	Pseudo,
	Skip,
}

impl<'a> Mode<'a> {
	fn arg(self, name: &str) -> Option<&'a Arg<'a>> {
		if let Self::Render { args, .. } = self {
			return args
				.iter()
				.find(|(key, _)| *key == name)
				.map(|(_, value)| value);
		}
		None
	}

	const fn with_pound(self, adjusted: Number) -> Self {
		match self {
			Self::Render { locale, args, .. } => Self::Render { locale, args, pound: Some(adjusted) },
			_ => self,
		}
	}
}

struct Parser<'a, 's> {
	text:     &'a str,
	pos:      usize,
	schema:   Option<&'s mut MessageSchema>,
	accented: usize,
}

impl<'a> Parser<'a, '_> {
	const fn new(text: &'a str) -> Self {
		Self { text, pos: 0, schema: None, accented: 0 }
	}

	const fn error(&self, reason: &'static str) -> FormatError {
		FormatError { offset: self.pos, reason }
	}

	fn rest(&self) -> &'a str {
		&self.text[self.pos..]
	}

	fn eat(&mut self, token: &str) -> bool {
		if !self.rest().starts_with(token) {
			return false;
		}
		self.pos += token.len();
		true
	}

	fn need(&mut self, token: &str, reason: &'static str) -> Result<(), FormatError> {
		if self.eat(token) {
			Ok(())
		} else {
			Err(self.error(reason))
		}
	}

	fn space(&mut self) {
		self.pos = self.text.len() - self.rest().trim_start().len();
	}

	fn token(&mut self, stop: impl Fn(char) -> bool) -> &'a str {
		let rest = self.rest();
		let end = rest.find(stop).unwrap_or(rest.len());
		self.pos += end;
		&rest[..end]
	}

	fn message(
		&mut self,
		depth: usize,
		mode: Mode<'_>,
		output: &mut String,
	) -> Result<(), FormatError> {
		if depth > 64 {
			return Err(self.error("message nesting exceeds 64 levels"));
		}
		let mut escaped_open = 0_usize;
		loop {
			let text = self.token(|c| matches!(c, '{' | '}' | '#'));
			self.literal(text, mode, output);
			if self.eat("{{") {
				escaped_open += 1;
				Self::escaped("{", "{{", mode, output);
			} else if (depth == 0 || escaped_open > 0) && self.eat("}}") {
				escaped_open = escaped_open.saturating_sub(1);
				Self::escaped("}", "}}", mode, output);
			} else if self.eat("{") {
				self.argument(depth, mode, output)?;
			} else if self.eat("}") {
				return if depth == 0 {
					Err(self.error("unmatched closing brace"))
				} else {
					Ok(())
				};
			} else if self.eat("#") {
				if let Mode::Render { locale, pound: Some(number), .. } = mode {
					output.push_str(&number.format(locale, ""));
				} else {
					self.literal("#", mode, output);
				}
			} else {
				return if depth == 0 {
					Ok(())
				} else {
					Err(self.error("unclosed branch"))
				};
			}
		}
	}

	fn argument(
		&mut self,
		depth: usize,
		mode: Mode<'_>,
		output: &mut String,
	) -> Result<(), FormatError> {
		let start = self.pos - 1;
		self.space();
		let name = self.token(|c| matches!(c, '{' | '}' | ',') || c.is_whitespace());
		if !identifier(name) {
			return Err(self.error("invalid argument name"));
		}
		self.space();
		let arg = mode.arg(name);
		if self.eat("}") {
			self.record(name, VarKind::Any)?;
			if let Some(arg) = arg {
				let _ = write!(output, "{arg}");
			} else {
				self.copy(start, mode, output);
			}
			return Ok(());
		}
		self.need(",", "expected argument type or closing brace")?;
		let kind = self.token(|c| matches!(c, '{' | '}' | ',')).trim();
		let kind = match kind {
			"number" => VarKind::Number,
			"plural" => VarKind::Plural,
			"selectordinal" => VarKind::SelectOrdinal,
			"select" => VarKind::Select,
			_ => return Err(self.error("unknown argument type")),
		};
		self.record(name, kind)?;
		if kind == VarKind::Number {
			let style = if self.eat(",") {
				let style = self.token(|c| matches!(c, '{' | '}' | ',')).trim();
				if !matches!(style, "integer" | "percent" | "bytes") {
					return Err(self.error("unknown number style"));
				}
				style
			} else {
				""
			};
			self.need("}", "expected closing brace after number style")?;
			if let (Mode::Render { locale, .. }, Some(number)) = (mode, arg.and_then(Arg::number)) {
				output.push_str(&number.format(locale, style));
			} else {
				self.copy(start, mode, output);
			}
			return Ok(());
		}
		self.need(",", "expected a comma before the choice branches")?;
		self.choice(start, depth, kind, arg, mode, output)
	}

	fn choice(
		&mut self,
		start: usize,
		depth: usize,
		kind: VarKind,
		arg: Option<&Arg<'_>>,
		mode: Mode<'_>,
		output: &mut String,
	) -> Result<(), FormatError> {
		self.space();
		let offset = if kind != VarKind::Select && self.eat("offset:") {
			self.space();
			let value = self.token(|c| c.is_whitespace() || matches!(c, '{' | '}'));
			Number::parse(value)
				.filter(|number| number.float() >= 0.0)
				.ok_or_else(|| self.error("invalid plural offset"))?
		} else {
			Number::Int(0)
		};
		let key = (kind == VarKind::Select)
			.then(|| arg.map(Arg::select_key))
			.flatten();
		let number = (kind != VarKind::Select)
			.then(|| arg.and_then(Arg::number))
			.flatten();
		let adjusted = number.map(|number| number.subtract(offset));
		let category = if let (Mode::Render { locale, .. }, Some(adjusted)) = (mode, adjusted) {
			let operands = if offset.is_equal(Number::Int(0)) {
				arg.and_then(Arg::operands)
					.unwrap_or_else(|| adjusted.operands())
			} else {
				adjusted.operands()
			};
			Some(
				if kind == VarKind::Plural {
					plural::cardinal(locale, operands)
				} else {
					plural::ordinal(locale, operands)
				}
				.as_str(),
			)
		} else {
			None
		};
		let mut other = None;
		let mut matched = None;
		let mut exact = None;
		let mut names = BTreeSet::new();
		let mut preserve_from = start;
		loop {
			self.space();
			if self.eat("}") {
				break;
			}
			let name = self.token(|c| c.is_whitespace() || matches!(c, '{' | '}' | ','));
			let exact_selector = if kind == VarKind::Select {
				if !identifier(name) {
					return Err(self.error("invalid select branch name"));
				}
				None
			} else if let Some(value) = name.strip_prefix('=') {
				Some(Number::parse(value).ok_or_else(|| self.error("invalid exact plural selector"))?)
			} else {
				if PluralCategory::parse(name).is_none() {
					return Err(self.error("invalid plural category"));
				}
				None
			};
			if self.schema.is_some() && !names.insert(name) {
				return Err(self.error("repeated choice branch"));
			}
			self.space();
			self.need("{", "expected a choice branch body")?;
			let body = self.pos;
			if matches!(mode, Mode::Pseudo) {
				self.copy(preserve_from, mode, output);
				self.message(depth + 1, mode, output)?;
				preserve_from = self.pos - 1;
			} else {
				self.message(depth + 1, Mode::Skip, output)?;
			}
			if name == "other" && other.is_none() {
				other = Some(body);
			}
			if matched.is_none() && (key.as_deref() == Some(name) || category == Some(name)) {
				matched = Some(body);
			}
			if exact.is_none()
				&& let (Some(selector), Some(value)) = (exact_selector, number)
				&& selector.is_equal(value)
			{
				exact = Some(body);
			}
		}
		let other = other.ok_or_else(|| self.error("choice must contain an other branch"))?;
		if matches!(mode, Mode::Render { .. }) && (key.is_some() || adjusted.is_some()) {
			let end = self.pos;
			self.pos = exact.or(matched).unwrap_or(other);
			self.message(depth + 1, adjusted.map_or(mode, |n| mode.with_pound(n)), output)?;
			self.pos = end;
		} else {
			self.copy(preserve_from, mode, output);
		}
		Ok(())
	}

	fn record(&mut self, name: &str, kind: VarKind) -> Result<(), FormatError> {
		let Some(schema) = self.schema.as_deref_mut() else {
			return Ok(());
		};
		let Some(previous) = schema.vars.get_mut(name) else {
			schema.vars.insert(name.to_owned(), kind);
			return Ok(());
		};
		use VarKind::*;
		*previous = match (*previous, kind) {
			(old, new) if old == new => old,
			(Any, new) | (new, Any) => new,
			(Number, new @ (Plural | SelectOrdinal)) | (new @ (Plural | SelectOrdinal), Number) => new,
			(Plural, SelectOrdinal) | (SelectOrdinal, Plural) => Plural,
			_ => return Err(self.error("incompatible uses of argument")),
		};
		Ok(())
	}

	fn copy(&self, start: usize, mode: Mode<'_>, output: &mut String) {
		if !matches!(mode, Mode::Skip) {
			output.push_str(&self.text[start..self.pos]);
		}
	}

	fn escaped(rendered: &str, raw: &str, mode: Mode<'_>, output: &mut String) {
		match mode {
			Mode::Render { .. } => output.push_str(rendered),
			Mode::Pseudo => output.push_str(raw),
			Mode::Skip => {},
		}
	}

	fn literal(&mut self, text: &str, mode: Mode<'_>, output: &mut String) {
		match mode {
			Mode::Render { .. } => output.push_str(text),
			Mode::Pseudo => {
				for c in text.chars() {
					let accents = match c {
						'a'..='z' => "àƀçðëƒğħïĵķľḿñôþɋřšţüṽŵẋÿž",
						'A'..='Z' => "ÀƁÇÐËƑĞĦÏĴĶĽḾÑÔÞɊŘŠŢÜṼŴẊŸŽ",
						_ => {
							output.push(c);
							continue;
						},
					};
					let index = (c.to_ascii_lowercase() as u8 - b'a') as usize;
					output.push(accents.chars().nth(index).unwrap_or(c));
					self.accented += 1;
				}
			},
			Mode::Skip => {},
		}
	}
}

fn identifier(name: &str) -> bool {
	!name.is_empty()
		&& name
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn borrowed_text_escapes_and_named_arguments() {
		assert!(matches!(format_message_cow(&Locale::EN, "Literal # text", &[]), Cow::Borrowed(_)));
		assert_eq!(
			format_message(&Locale::EN, "Hello, {{ {name} }}! {missing}", &[(
				"name",
				"Aiden".into()
			)]),
			"Hello, { Aiden }! {missing}"
		);
		assert_eq!(format_message(&Locale::EN, "bad {name", &[]), "bad {name");
		assert_eq!(
			format_message(&Locale::EN, "{n, plural, other {#}}", &[]),
			"{n, plural, other {#}}"
		);
	}

	#[test]
	fn evaluates_exact_choices_offsets_and_nested_plural_substitutions() {
		let pattern = "{n, plural, offset:1 one {{name} and one other} other {{mode, select, quiet \
		               {# more} other {{name} and # others}}} =0 {Nobody} =1 {{name} only}}";
		for (n, mode, expected) in [
			(0, "quiet", "Nobody"),
			(1, "quiet", "Ada only"),
			(2, "quiet", "Ada and one other"),
			(4, "quiet", "3 more"),
			(5, "loud", "Ada and 4 others"),
		] {
			let args = [("n", n.into()), ("mode", mode.into()), ("name", "Ada".into())];
			assert_eq!(format_message(&Locale::EN, pattern, &args), expected);
		}
		assert_eq!(
			format_message(&Locale::EN, "{n, plural, =18446744073709551615 {max} other {#}}", &[(
				"n",
				u64::MAX.into()
			)]),
			"max"
		);
		assert_eq!(
			format_message(&Locale::EN, "{n, plural, other {{{#}} #}}", &[("n", 10.into())]),
			"{10} 10"
		);
	}

	#[test]
	fn formats_numbers_and_ordinals() {
		let de = Locale::parse("de").unwrap();
		assert_eq!(
			format_message(
				&de,
				"{n, number} / {n, number, integer} / {p, number, percent} / {b, number, bytes}",
				&[("n", 1234.5.into()), ("p", 0.5.into()), ("b", 1536.into())]
			),
			"1.234,5 / 1.234 / 50\u{a0}% / 1,5 KiB"
		);
		let pattern = "{n, selectordinal, one {#st} two {#nd} few {#rd} other {#th}}";
		assert_eq!(format_message(&Locale::EN, pattern, &[("n", 22.into())]), "22nd");
	}

	#[test]
	fn validates_syntax_and_schema_across_all_branches() {
		let schema = validate_message(
			"{n, plural, one {{name}} other {{n, number} {mode, select, other {{title}}}}}",
		)
		.unwrap();
		assert_eq!(
			schema.vars,
			BTreeMap::from([
				("mode".to_owned(), VarKind::Select),
				("n".to_owned(), VarKind::Plural),
				("name".to_owned(), VarKind::Any),
				("title".to_owned(), VarKind::Any),
			])
		);
		for invalid in [
			"oops }",
			"{",
			"{n, plural, one {yes}}",
			"{n, plural, porridge {yes} other {no}}",
			"{n, choose, other {no}}",
			"{n, number, fancy}",
			"{n, number, }",
			"{n, select, other {x} other {y}}",
			"{n, plural, offset:-1 other {x}}",
		] {
			assert!(validate_message(invalid).is_err(), "{invalid}");
		}
	}

	#[test]
	fn pseudo_localizes_only_displayed_text() {
		let pattern = "Hello {name}: {n, plural, =0 {No files} other {# files {mode, select, quiet \
		               {saved} other {shared}}}}";
		for rtl in [false, true] {
			let pseudo = pseudo_localize(pattern, rtl);
			assert_eq!(validate_message(&pseudo), validate_message(pattern));
			assert!(
				pseudo
					.contains("{name}: {n, plural, =0 {Ñô ƒïľëš} other {# ƒïľëš {mode, select, quiet {")
			);
			assert_eq!(pseudo.starts_with('\u{2067}'), rtl);
			assert_eq!(pseudo.ends_with('\u{2069}'), rtl);
			let rendered = format_message(&Locale::EN, &pseudo, &[
				("name", "Ada".into()),
				("n", 2.into()),
				("mode", "quiet".into()),
			]);
			assert!(rendered.contains("Ada: 2 ƒïľëš šàṽëð"));
		}
	}
}
