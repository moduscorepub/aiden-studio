//! Fences drawn as what they describe rather than as code:
//!
//! - ```` ```math ```` fences, and ```` ```latex ```` / ```` ```tex ```` fences
//!   that read as math ([`aiden_tex::parse::is_math`]), typeset as display
//!   math ([`Builder::math_block`]).
//! - ```` ```tikz ```` fences, and LaTeX fences holding a `tikzpicture`, drawn
//!   by [`aiden_tikz`] as SVG figures (`figure.mfig.sfig` headed `tikz`, its
//!   Source toggle and Copy showing the TikZ); one that draws nothing shows as
//!   its code block.
//!
//! A fence still being written (streaming) is its code block until it
//! closes, as a mermaid fence is; a mapped render (an editor) shows them as
//! the code blocks they edit as.

use std::collections::VecDeque;

use super::*;

/// TikZ pictures kept drawn, by source (rebuilds and estimates reuse them).
const KEEP: usize = 32;

thread_local! {
	/// Recently drawn TikZ sources' hashes and pictures, oldest first.
	static PICTURES: RefCell<VecDeque<(u64, Option<Rc<str>>)>> = const { RefCell::new(VecDeque::new()) };
}

/// What a code fence draws as instead of its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
	/// Display math.
	Math,
	/// A TikZ picture.
	Tikz,
}

impl Drawing {
	/// What fence `source` of language `lang` draws as; `None` for its code
	/// block. The editor asks too, to treat such fences as figures.
	pub fn of(lang: &str, source: &str) -> Option<Self> {
		if lang.eq_ignore_ascii_case("math") {
			return Some(Self::Math);
		}
		if lang.eq_ignore_ascii_case("tikz") {
			return Some(Self::Tikz);
		}
		if !(lang.eq_ignore_ascii_case("latex") || lang.eq_ignore_ascii_case("tex"))
			|| source.trim().is_empty()
		{
			return None;
		}
		if aiden_tikz::has_picture(source) {
			Some(Self::Tikz)
		} else {
			aiden_tex::parse::is_math(source).then_some(Self::Math)
		}
	}
}

/// TikZ `source` drawn as an SVG document; `None` when it draws nothing.
pub fn picture(source: &str) -> Option<Rc<str>> {
	let key = aiden_hash::hash(source);
	PICTURES.with_borrow_mut(|cache| {
		if let Some(at) = cache.iter().position(|(k, _)| *k == key)
			&& let Some(entry) = cache.remove(at)
		{
			let svg = entry.1.clone();
			cache.push_back(entry);
			return svg;
		}
		let svg = match aiden_tikz::render(source) {
			Ok(svg) => Some(Rc::from(svg)),
			Err(err) => {
				tracing::debug!(%err, "tikz fence drawn as code");
				None
			},
		};
		if cache.len() == KEEP {
			cache.pop_front();
		}
		cache.push_back((key, svg.clone()));
		svg
	})
}

impl Builder<'_> {
	/// Draws fence `source` of language `lang` as `drawing` (`closed` once
	/// its fence ended), the source map's block `index`: typeset math or a
	/// TikZ figure, else its code block.
	pub fn drawing(
		&mut self,
		parent: NodeId,
		index: Option<u32>,
		drawing: Drawing,
		lang: &str,
		source: &str,
		closed: bool,
	) -> NodeId {
		if self.sink.is_some() {
			return self.code_block(parent, index, lang, source);
		}
		if self.streaming && !closed {
			self.out.held = true;
			return self.code_block(parent, index, lang, source);
		}
		match drawing {
			Drawing::Math => {
				let wrap = self.math_block(parent, source);
				let src = self.source_of(source);
				self.origin(&[wrap], src, false);
				wrap
			},
			Drawing::Tikz => match picture(source) {
				Some(svg) => {
					let label = LocalText::TikzLabel;
					self.svg_figure(parent, "tikz", Icon::Diagram, label, source, &svg, false)
				},
				None => self.code_block(parent, index, lang, source),
			},
		}
	}
}
