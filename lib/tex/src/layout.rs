//! TeX math typesetting: turns a math list into positioned glyphs and rules
//! following Appendix G of the TeX book as adapted to OpenType `MATH` fonts
//! by `MathML` Core and `LuaTeX`. Every length comes from the font's `MATH`
//! constants scaled to the current style, except the few TeX parameters the
//! table lacks (`\delimiterfactor`, `\nulldelimiterspace`, `\arraycolsep`,
//! struts, `\jot`, `\fboxsep`), which keep their plain LaTeX values at a 10pt
//! em.
//!
//! Boxes ([`boxes::MathBox`]) carry their items in absolute box coordinates
//! (x right, y down, baseline at 0); composing a box appends a child's items
//! translated. [`paint`] turns the final box into merged SVG paths.

mod accent;
mod array;
mod boxes;
mod delimiter;
mod fraction;
mod list;
mod node;
mod paint;
mod radical;
mod scripts;
mod text;

use aiden_color::Rgba8;

use self::boxes::MathBox;
use crate::{
	Math, Style,
	ast::{MathStyle, Node},
	font::{ScriptLevel, font},
};

/// Typesets `list` in `style`.
pub fn layout(list: &[Node<'_>], style: Style) -> Math {
	let style = match style {
		Style::Inline => MathStyle::Text,
		Style::Display => MathStyle::Display,
	};
	let mut formula = list::hlist(list, St::new(style), Ctx::default());
	// Ink overhanging the formula's ends (`\mathclap` under a leading
	// `\sum`, an `\llap`) would be clipped by the viewBox: widen to it.
	if let Some((left, right)) = formula.ink_x() {
		let shift = (-left).max(0.0);
		if shift > 0.0 {
			let inner = std::mem::take(&mut formula);
			formula = MathBox { width: inner.width + shift, ..MathBox::default() };
			formula.include(inner, shift, 0.0);
		}
		formula.width = formula.width.max(right + shift);
	}
	paint::paint(&formula)
}

/// A TeX style: one of D, T, S, SS, cramped or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct St {
	style:   MathStyle,
	cramped: bool,
}

impl St {
	const fn new(style: MathStyle) -> Self {
		Self { style, cramped: false }
	}

	/// Font size relative to the formula's em.
	fn scale(self) -> f32 {
		let constants = font().constants();
		match self.style {
			MathStyle::Display | MathStyle::Text => 1.0,
			MathStyle::Script => constants.script_percent_scale_down,
			MathStyle::ScriptScript => constants.script_script_percent_scale_down,
		}
	}

	/// The optical size glyphs are drawn at.
	const fn level(self) -> ScriptLevel {
		match self.style {
			MathStyle::Display | MathStyle::Text => ScriptLevel::Base,
			MathStyle::Script => ScriptLevel::Script,
			MathStyle::ScriptScript => ScriptLevel::ScriptScript,
		}
	}

	const fn is_display(self) -> bool {
		matches!(self.style, MathStyle::Display)
	}

	const fn is_script(self) -> bool {
		matches!(self.style, MathStyle::Script | MathStyle::ScriptScript)
	}

	const fn cramp(self) -> Self {
		Self { style: self.style, cramped: true }
	}

	/// Superscript style: D, T → S; S, SS → SS.
	const fn sup(self) -> Self {
		let style = match self.style {
			MathStyle::Display | MathStyle::Text => MathStyle::Script,
			MathStyle::Script | MathStyle::ScriptScript => MathStyle::ScriptScript,
		};
		Self { style, cramped: self.cramped }
	}

	/// Subscript style: the superscript style, cramped.
	const fn sub(self) -> Self {
		self.sup().cramp()
	}

	/// Numerator style: D → T, T → S, S, SS → SS.
	const fn num(self) -> Self {
		let style = match self.style {
			MathStyle::Display => MathStyle::Text,
			MathStyle::Text => MathStyle::Script,
			MathStyle::Script | MathStyle::ScriptScript => MathStyle::ScriptScript,
		};
		Self { style, cramped: self.cramped }
	}

	/// Denominator style: the numerator style, cramped.
	const fn den(self) -> Self {
		self.num().cramp()
	}

	/// One math unit (1/18 em of the style's size).
	fn mu(self) -> f32 {
		self.scale() / 18.0
	}
}

/// Inherited layout state.
#[derive(Clone, Copy, Debug, Default)]
struct Ctx {
	/// Color of new shapes (`None` = `currentColor`).
	color:  Option<Rgba8>,
	/// Size of `\middle` delimiters of the enclosing `\left … \right`, once
	/// the body has been measured.
	middle: Option<f32>,
}

impl Ctx {
	const fn with_color(self, color: Rgba8) -> Self {
		Self { color: Some(color), middle: self.middle }
	}

	/// The context of a nested list, where the enclosing `\middle` size no
	/// longer applies.
	const fn nested(self) -> Self {
		Self { color: self.color, middle: None }
	}
}

#[cfg(test)]
mod tests;
