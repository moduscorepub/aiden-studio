//! Grammar pieces the effects' CSS values share: finite lengths, times,
//! seeds and the separators registered functions read back.

use aiden_math::Vec2;
use aiden_ui::css::{Calc, Length, PResult, Parser, grammar, invalid};

/// Parses finite seconds, nonnegative, and positive when `positive`.
pub fn time(input: &mut Parser<'_>, positive: bool) -> PResult<f32> {
	let value = grammar::time(input)?;
	if !value.is_finite() || value < 0.0 || (positive && value == 0.0) {
		return invalid(aiden_i18n::tr!("css.time-nonnegative"));
	}
	Ok(value)
}

/// Parses a nonnegative number.
pub fn nonnegative(input: &mut Parser<'_>) -> PResult<f32> {
	let value = grammar::number(input)?;
	if value < 0.0 {
		return invalid(aiden_i18n::tr!("css.number-nonnegative"));
	}
	Ok(value)
}

/// Parses an exact unsigned 32-bit integer (a seed or count).
pub fn unsigned(input: &mut Parser<'_>) -> PResult<u32> {
	// Read the integer token, rather than a rounded f32, preserving every seed
	// bit.
	input.skip_whitespace();
	let start = input.position();
	input.expect_number()?;
	if let Ok(value) = input.slice_from(start).trim().parse::<u32>() {
		return Ok(value);
	}
	invalid(aiden_i18n::tr!("css.unsigned-integer"))
}

/// Whether every leaf of a calculation is finite and no quotient divides by
/// a literal zero.
fn finite_calc(calc: &Calc) -> bool {
	match calc {
		Calc::Leaf(l) => finite_length(l),
		Calc::Number(n) => n.is_finite(),
		Calc::Sum(a, b) | Calc::Difference(a, b) | Calc::Product(a, b) => {
			finite_calc(a) && finite_calc(b)
		},
		Calc::Quotient(a, b) => {
			finite_calc(a) && finite_calc(b) && !matches!(b.as_ref(), Calc::Number(n) if *n == 0.0)
		},
		Calc::Min(v) | Calc::Max(v) => !v.is_empty() && v.iter().all(finite_calc),
	}
}

/// Whether a length (calculations included) is finite.
pub fn finite_length(length: &Length) -> bool {
	match length {
		Length::Calc(c) => finite_calc(c),
		_ => length.split().is_some_and(|(_, v)| v.is_finite()),
	}
}

/// Parses a finite `<length-percentage>`.
pub fn length(input: &mut Parser<'_>) -> PResult<Length> {
	grammar::length(input)
}

/// Parses a finite `<length-percentage>` that is not negative, nor zero when
/// `strict` (a calculation's sign shows only once it resolves).
pub fn positive_length(input: &mut Parser<'_>, strict: bool) -> PResult<Length> {
	let length = grammar::length(input)?;
	if length
		.split()
		.is_some_and(|(_, n)| n < 0.0 || (strict && n == 0.0))
	{
		return invalid(aiden_i18n::tr!("css.length-nonnegative"));
	}
	Ok(length)
}

/// Parses two lengths.
pub fn pair(input: &mut Parser<'_>) -> PResult<[Length; 2]> {
	Ok([length(input)?, length(input)?])
}

/// Parses two numbers.
pub fn numbers(input: &mut Parser<'_>) -> PResult<Vec2> {
	Ok(Vec2::new(grammar::number(input)?, grammar::number(input)?))
}

/// Parses `x y width height`, the size nonnegative.
pub fn rect(input: &mut Parser<'_>) -> PResult<[Length; 4]> {
	Ok([
		length(input)?,
		length(input)?,
		positive_length(input, false)?,
		positive_length(input, false)?,
	])
}

/// Consumes `none` when it comes next.
pub fn none(input: &mut Parser<'_>) -> bool {
	input.try_parse(|i| i.expect_ident_matching("none")).is_ok()
}

/// Consumes a comma when one comes next: registered functions' arguments
/// serialize space-separated, so their grammars take commas as optional.
pub fn comma(input: &mut Parser<'_>) -> bool {
	input.try_parse(Parser::expect_comma).is_ok()
}
