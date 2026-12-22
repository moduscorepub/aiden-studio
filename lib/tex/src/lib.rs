//! TeX math typeset natively.
//!
//! [`render`] parses a TeX math string ([`parse`], a hand-written state
//! machine over the source) into a math list ([`ast::Node`]), lays it out
//! with TeX's rules driven by the OpenType `MATH` table of the bundled Latin
//! Modern Math font (the private `font` and `layout` modules), and returns
//! the result as [`Math`]: filled glyph-outline and rule paths in em units,
//! ready to become an SVG `<path>` per color.
//!
//! Supported: the LaTeX math symbol set (Greek, operators, relations,
//! arrows, delimiters, dots, negations), math alphabets (`\mathbf`,
//! `\mathbb`, `\mathcal`, `\mathfrak`, `\mathscr`, `\mathsf`, `\mathtt`,
//! `\boldsymbol`, …), text (`\text`, `\textbf`, `\operatorname`), fractions
//! (`\frac`, `\dfrac`, `\tfrac`, `\cfrac`, `\binom`), radicals, scripts and
//! primes, big operators with limits, `\left … \middle … \right` and
//! `\big`-family delimiters, accents and wide accents, over/under lines,
//! braces and arrows, `\overset` / `\underset` / `\stackrel`, matrices, arrays,
//! `cases` and the `align` / `gather` / `equation` family, spacing commands,
//! `\phantom`, `\smash`, laps (`\llap`, `\mathclap`, …), `\cancel` /
//! `\bcancel` / `\xcancel`, `\boxed`, the braket package (`\bra`, `\ket`,
//! `\Braket`, `\Set`, …), text accents and symbols (`\"o`, `\v{c}`, `\ss`,
//! `\textdegree`), `KaTeX`'s aliases (`\lt`, `\rarr`, `\R`, …), and colors
//! (`\color`, `\textcolor`, `\colorbox`, `\fcolorbox`; xcolor names, models
//! and mixes, CSS colors).
//!
//! # Example
//! ```ignore
//! let math = aiden_tex::render(r"\frac{a}{b}", aiden_tex::Style::Display)?;
//! // An SVG sized in em: viewBox 0 -height width height+depth.
//! for shape in &math.shapes { /* <path d=shape.d fill=shape.color|currentColor> */ }
//! ```

use aiden_color::Rgba8;
use aiden_i18n::tr;

pub mod ast;
mod font;
mod i18n;
mod layout;
pub mod parse;
mod symbols;

/// Math style of the whole formula.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
	/// Inline (text style): `$…$`, `\(…\)`.
	Inline,
	/// Display style: `$$…$$`, `\[…\]`, environments.
	Display,
}

/// A typeset formula. Lengths are in em (the surrounding font size); the
/// origin is the left end of the baseline, y grows downward (SVG user space
/// with the baseline at `y = 0`).
#[derive(Clone, Debug, PartialEq)]
pub struct Math {
	/// Advance width.
	pub width:  f32,
	/// Extent above the baseline (positive).
	pub height: f32,
	/// Extent below the baseline (positive).
	pub depth:  f32,
	/// Shapes in paint order.
	pub shapes: Vec<Shape>,
}

/// One painted shape of a [`Math`].
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
	/// SVG path data in the [`Math`] coordinate space.
	pub d:     String,
	/// Color; `None` paints with the surrounding text color (`currentColor`).
	pub color: Option<Rgba8>,
	/// How the path paints.
	pub paint: Paint,
}

/// How a [`Shape`] paints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
	/// Filled with the nonzero rule (glyphs, rules, box backgrounds).
	Fill,
	/// Stroked with this width in em (`\fcolorbox` / `\boxed` frames).
	Stroke(f32),
}

/// Why a formula could not be typeset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
	/// Human-readable reason (`unbalanced braces`, `\end{pmatrix} without
	/// \begin`, …).
	pub message: String,
	/// Byte offset into the TeX source where the problem was found.
	pub offset:  usize,
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&tr!("error.at_byte", reason = &self.message, offset = self.offset))
	}
}

impl std::error::Error for Error {}

/// Typesets `tex` in `style`.
///
/// Unknown control sequences do not fail: they typeset as their own name in
/// red (as `KaTeX`'s non-throwing mode does).
///
/// # Errors
/// Structural errors the formula cannot be laid out through: unbalanced
/// braces or `\left` / `\right`, a mismatched or unterminated environment,
/// a command missing a required argument, an invalid color specification.
pub fn render(tex: &str, style: Style) -> Result<Math, Error> {
	let _typeset = tracing::trace_span!("typeset", bytes = tex.len()).entered();
	let nodes = parse::parse(tex)?;
	Ok(layout::layout(&nodes, style))
}
