//! The math list: what [`crate::parse::parse`] produces and the layout
//! typesets.
//!
//! The parser resolves everything lexical: commands become symbols with
//! their final codepoints (math alphabets applied: `x` is `𝑥` U+1D465,
//! `\mathbb{R}` is `ℝ`), their TeX atom [`Class`], and structural nodes. The
//! layout never sees command names. Strings borrow from the TeX source (or
//! are static names); [`Node::Text`] is a `Cow` because text-mode escapes
//! (`\%`, `\{`) decode.

use std::borrow::Cow;

use aiden_color::Rgba8;

/// A parsed math list.
pub type List<'a> = Vec<Node<'a>>;

/// TeX atom class: selects the inter-atom spacing (`TeXbook` chapter 18) and
/// whether a binary operator is demoted to an ordinary symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
	/// Ordinary symbol (`x`, `1`, `\infty`).
	Ord,
	/// Large operator (`\sum`, `\sin`).
	Op,
	/// Binary operator (`+`, `\times`).
	Bin,
	/// Relation (`=`, `\le`, `\to`).
	Rel,
	/// Opening delimiter (`(`, `\langle`).
	Open,
	/// Closing delimiter (`)`, `\rangle`).
	Close,
	/// Punctuation (`,`, `;`).
	Punct,
	/// Inner subformula (`\left … \right`, fractions with delimiters).
	Inner,
}

/// TeX math style; cramping is derived by the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MathStyle {
	/// Display (D).
	Display,
	/// Text (T).
	Text,
	/// Script (S).
	Script,
	/// Script-script (SS).
	ScriptScript,
}

/// When a large operator's scripts go above and below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Limits {
	/// Never: scripts attach at the side (`\int`, `\sin`, `\nolimits`).
	Never,
	/// In display style only (`\sum`, `\lim`, `\max`).
	Display,
	/// Always (`\limits`).
	Always,
}

/// The nucleus of a large operator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpNucleus<'a> {
	/// A symbol drawn at its display size variant in display style (`∑`,
	/// `∫`).
	Symbol(char),
	/// An upright name (`sin`, `lim`, `\operatorname{rank}`).
	Name(Cow<'a, str>),
}

/// The font of a [`Node::Text`] run; the layout maps its characters (bold
/// and italic through the Unicode math alphanumerics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextFont {
	/// `\text`, `\textrm`, `\mbox`, `\textup`.
	Regular,
	/// `\textbf`.
	Bold,
	/// `\textit`, `\emph`.
	Italic,
	/// `\textsf`.
	Sans,
	/// `\texttt`.
	Mono,
}

/// Column alignment in an [`Array`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColumnAlign {
	/// `l`.
	Left,
	/// `c`.
	Center,
	/// `r`.
	Right,
}

/// What an [`Array`] is: decides its column and row spacing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArrayKind {
	/// `matrix` family and `array`: columns separated by `\arraycolsep`
	/// padding on both sides.
	Matrix,
	/// `cases` family: left-aligned value and condition columns, a 1em gap.
	Cases,
	/// `align` / `aligned` / `split` / `alignat` family: right/left column
	/// pairs, no gap inside a pair and a 1em gap between pairs. The parser
	/// starts every left (odd, 0-based) cell with an empty
	/// [`Node::Group`] so a leading relation gets its spacing.
	Align,
	/// `gather` / `gathered` / `multline` and a top-level `\\`: one centered
	/// column.
	Gather,
	/// `\substack` / `subarray`: tightly stacked centered rows.
	Substack,
}

/// A grid: matrices, arrays, cases and aligned equations.
#[derive(Clone, Debug, PartialEq)]
pub struct Array<'a> {
	/// Rows of cells; rows may be shorter than [`Self::columns`].
	pub rows:    Vec<Vec<List<'a>>>,
	/// Column alignments (extended with the last one, or `Center`, for rows
	/// wider than the spec).
	pub columns: Vec<ColumnAlign>,
	/// Vertical rules: `vlines[i]` draws a rule before column `i` (length
	/// `columns.len() + 1`, all `false` without an `array` spec with `|`).
	pub vlines:  Vec<bool>,
	/// Horizontal rules: `hlines[i]` draws a rule above row `i` (`\hline`;
	/// length `rows.len() + 1`).
	pub hlines:  Vec<bool>,
	/// Spacing family.
	pub kind:    ArrayKind,
	/// Style of the cells (`Display` for `align` / `gather` / `dcases`,
	/// `Text` for matrices and `cases`, `Script` for `smallmatrix` and
	/// substacks).
	pub style:   MathStyle,
	/// Stretchy delimiter on the left (`(` for `pmatrix`, `{` for `cases`).
	pub open:    Option<char>,
	/// Stretchy delimiter on the right (`}` for `rcases`).
	pub close:   Option<char>,
}

/// A fraction or binomial.
#[derive(Clone, Debug, PartialEq)]
pub struct Frac<'a> {
	/// Numerator.
	pub num:       List<'a>,
	/// Denominator.
	pub den:       List<'a>,
	/// Draws the fraction bar (`false` for `\binom`, `\atop`).
	pub bar:       bool,
	/// Delimiters around it (`(` `)` for `\binom`).
	pub open:      Option<char>,
	/// Closing delimiter.
	pub close:     Option<char>,
	/// Forced style of the whole fraction (`\dfrac` / `\dbinom`: `Display`,
	/// `\tfrac` / `\tbinom`: `Text`).
	pub style:     Option<MathStyle>,
	/// `\cfrac`: numerator and denominator in display style, numerator
	/// strutted, for continued fractions.
	pub continued: bool,
}

/// Where a [`Node::Lap`] body goes relative to its zero-width box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lap {
	/// `\llap`: ends at the box, over what precedes it.
	Left,
	/// `\rlap`: starts at the box, over what follows it.
	Right,
	/// `\clap`: centered on the box.
	Center,
}

/// A node of the math list.
#[derive(Clone, Debug, PartialEq)]
pub enum Node<'a> {
	/// One symbol with its final codepoint.
	Symbol {
		/// The codepoint to draw.
		ch:    char,
		/// Its atom class.
		class: Class,
	},
	/// A text run (`\text{…}`, `\mbox`, `\textbf{…}`): spaces significant,
	/// an ordinary atom.
	Text {
		/// The text, escapes decoded.
		text: Cow<'a, str>,
		/// Its font.
		font: TextFont,
	},
	/// A braced subformula: one ordinary atom.
	Group(List<'a>),
	/// A fraction or binomial.
	Frac(Frac<'a>),
	/// A radical: `\sqrt[index]{body}`.
	Radical {
		/// The root index.
		index: Option<List<'a>>,
		/// The radicand.
		body:  List<'a>,
	},
	/// Superscript and/or subscript on a base. Primes (`x'`) are
	/// superscripts of `′` / `″` / `‴` symbols.
	Scripts {
		/// The base (an empty [`Node::Group`] for a leading `^`).
		base: Box<Self>,
		/// Superscript.
		sup:  Option<List<'a>>,
		/// Subscript.
		sub:  Option<List<'a>>,
	},
	/// A large operator; its scripts are a surrounding [`Node::Scripts`].
	Op {
		/// Symbol or name.
		nucleus: OpNucleus<'a>,
		/// Where its scripts go.
		limits:  Limits,
	},
	/// `\left open … \right close`; the body may contain [`Node::Middle`].
	LeftRight {
		/// Opening delimiter (`None` for `.`).
		open:  Option<char>,
		/// Content.
		body:  List<'a>,
		/// Closing delimiter (`None` for `.`).
		close: Option<char>,
	},
	/// `\middle` delimiter, stretched like its enclosing `\left … \right`.
	Middle(Option<char>),
	/// `\big` (1), `\Big` (2), `\bigg` (3), `\Bigg` (4) delimiter, with the
	/// class of its `l` / `r` / `m` form.
	SizedDelim {
		/// The delimiter (`None` for `.`).
		ch:    Option<char>,
		/// Size step, 1..=4.
		size:  u8,
		/// Atom class.
		class: Class,
	},
	/// An accent over (or under) its body: `\hat`, `\vec`, `\widehat`, …
	Accent {
		/// The combining-free accent codepoint (`^` U+0302 forms are mapped
		/// to their spacing characters by the parser, e.g. `ˆ` U+02C6).
		accent:   char,
		/// The accented formula.
		body:     List<'a>,
		/// Stretches to the body width (`\widehat`, `\widetilde`,
		/// `\overrightarrow`).
		stretchy: bool,
		/// Below the body (`\underrightarrow`, `\utilde`).
		under:    bool,
	},
	/// `\overline` (`over`) or `\underline`.
	Line {
		/// The formula.
		body: List<'a>,
		/// Above (`true`) or below.
		over: bool,
	},
	/// A horizontal brace, bracket or parenthesis over or under its body,
	/// with an optional label (`\overbrace{a+b}^{n}`).
	Brace {
		/// The formula.
		body:  List<'a>,
		/// The stretchy glyph: `⏞` `⏟` `⎴` `⎵` `⏜` `⏝`.
		ch:    char,
		/// Above (`true`) or below.
		over:  bool,
		/// Label on the far side of the brace, in script style.
		label: Option<List<'a>>,
	},
	/// `\overset{over}{base}`, `\underset{under}{base}`, `\stackrel`.
	Stack {
		/// The base.
		base:  List<'a>,
		/// Above, in script style.
		over:  Option<List<'a>>,
		/// Below, in script style.
		under: Option<List<'a>>,
		/// The class of the result (`Rel` for `\stackrel` and a relation
		/// base, else the base's).
		class: Class,
	},
	/// An extensible arrow (`\xrightarrow[under]{over}`, `\xleftarrow`,
	/// `\xLeftrightarrow`, …) stretched to its labels: a relation.
	Arrow {
		/// The arrow codepoint (`→`, `⇐`, `↔`, …).
		ch:    char,
		/// Label above, in script style.
		over:  Option<List<'a>>,
		/// Label below, in script style.
		under: Option<List<'a>>,
	},
	/// A grid.
	Array(Array<'a>),
	/// Horizontal space in em of the current size (`\,` = 3/18, `\quad` = 1,
	/// negative for `\!`).
	Space(f32),
	/// `\textcolor{color}{body}`; `\color{color}` wraps the rest of its
	/// group.
	Color {
		/// The color.
		color: Rgba8,
		/// Colored content.
		body:  List<'a>,
	},
	/// A box around its body: `\boxed` (frame in the current color),
	/// `\colorbox` (background), `\fcolorbox` (frame and background).
	Boxed {
		/// Content (text mode bodies arrive as [`Node::Text`]).
		body:       List<'a>,
		/// Background fill.
		background: Option<Rgba8>,
		/// Frame: `Some(None)` in the current color, `Some(Some(c))` in `c`.
		frame:      Option<Option<Rgba8>>,
	},
	/// `\phantom` (both dimensions), `\hphantom` (width only), `\vphantom`
	/// (height and depth only): takes space, draws nothing.
	Phantom {
		/// The measured formula.
		body:   List<'a>,
		/// Keeps its width.
		width:  bool,
		/// Keeps its height and depth.
		height: bool,
	},
	/// `\smash`: drawn, but with its height and/or depth taken as zero.
	Smash {
		/// The formula.
		body:   List<'a>,
		/// Drops the height (`\smash` and `\smash[t]`).
		height: bool,
		/// Drops the depth (`\smash` and `\smash[b]`).
		depth:  bool,
	},
	/// `\llap`, `\rlap`, `\clap` and their `\math…` forms: drawn, but zero
	/// width, overlapping what comes before, after or both.
	Lap {
		/// The formula.
		body:  List<'a>,
		/// Which way it sticks out of its zero-width box.
		align: Lap,
	},
	/// `\cancel` (`/`), `\bcancel` (`\`), `\xcancel` (both): its body
	/// struck through corner to corner in the current color.
	Cancel {
		/// The struck formula.
		body:    List<'a>,
		/// Rising stroke, bottom left to top right.
		rising:  bool,
		/// Falling stroke, top left to bottom right.
		falling: bool,
	},
	/// `\displaystyle` / `\textstyle` / `\scriptstyle` /
	/// `\scriptscriptstyle`, wrapping the rest of its group.
	Style {
		/// The forced style.
		style: MathStyle,
		/// Content.
		body:  List<'a>,
	},
	/// `\not` before a symbol without a precomposed negation: a slash
	/// overlaid on it.
	Negate(Box<Self>),
	/// An unknown control sequence as written (with the backslash):
	/// typeset in red upright text.
	Error(&'a str),
}
