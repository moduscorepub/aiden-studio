//! TikZ pictures drawn natively.
//!
//! [`render`] interprets the TikZ an assistant or a document writes in a
//! ```` ```tikz ```` fence (or a `tikzpicture` in a LaTeX one) and returns
//! the picture as an SVG document sized in CSS px, ready for the same
//! figure pipeline SVG fences draw through. Labels are typeset by
//! [`aiden_tex`] and written as glyph outlines, so the document needs no
//! fonts; TikZ's default black is the theme's text color (`currentColor`).
//!
//! Supported: `\draw`, `\fill`, `\filldraw`, `\path`, `\shade`, `\clip`,
//! `\node`, `\coordinate` and `\useasboundingbox`; the path operations
//! `--`, `-|`, `|-`, `.. controls ..`, `cycle`, `rectangle`, `circle`,
//! `ellipse`, `arc`, `grid`, `parabola`, `to` and `edge` (straight, bent,
//! `out`/`in`, loops), `plot` (coordinates, or expressions over a domain,
//! smooth, with marks), and nodes on paths (`pos`, `midway`, `sloped`,
//! `auto`); cartesian, polar, relative (`+`, `++`), named and anchored
//! coordinates, `|-` / `-|` corners, intersections and calc's `($ … $)`;
//! node shapes (rectangle, circle, ellipse, diamond), placement (`above`,
//! `anchor`, the positioning library's `right=of a`), labels and fonts;
//! colors (xcolor names and mixes), line widths, dashes, opacities, arrow
//! tips, rounded corners, shadings and transformations; scopes, styles
//! (`/.style`, `\tikzset`, `\tikzstyle`), `\foreach` (ranges, `count`,
//! `evaluate`, `remember`), `\def`, `\newcommand` and `\pgfmathsetmacro`,
//! with pgfmath expressions. A `tikzpicture` environment, when present,
//! is what is drawn; a LaTeX preamble around it is ignored.
//!
//! Unknown options are ignored and unknown commands skipped, as long as
//! something is drawn; pgfplots axes, tikz-cd and circuit pictures are
//! [`Error::Unsupported`].
//!
//! # Example
//! ```
//! let svg = aiden_tikz::render(r"\draw[->] (0,0) -- (1,1) node[right]
//! {$x$};").unwrap(); assert!(svg.starts_with("<svg"));
//! ```

#![allow(clippy::redundant_pub_crate, reason = "pub(crate) marks crate-internal API")]

mod coord;
mod draw;
mod expr;
mod geom;
mod interp;
mod node;
mod path;
mod scan;
mod style;
mod svg;
#[cfg(test)]
mod tests;

use self::{interp::Interp, scan::Cursor};

/// Environments drawn by libraries this crate does not interpret.
const UNSUPPORTED: [&str; 8] = [
	"axis",
	"semilogxaxis",
	"semilogyaxis",
	"loglogaxis",
	"polaraxis",
	"groupplot",
	"tikzcd",
	"circuitikz",
];

/// Why a picture could not be drawn.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
	/// The source draws nothing.
	#[error("the picture draws nothing")]
	Empty,
	/// The picture is drawn by a library this crate does not interpret
	/// (pgfplots' `axis`, `tikzcd`, …).
	#[error("`{0}` pictures are not drawn")]
	Unsupported(&'static str),
	/// Source the interpreter cannot read: what it expected, near which text.
	#[error("{what} near `{near}`")]
	Syntax {
		/// What was wrong (`unbalanced group`, `unknown function`, …).
		what: &'static str,
		/// The source from where it was found, cut short.
		near: String,
	},
}

/// A [`Error::Syntax`] for `what`, found where `rest` starts.
pub(crate) fn syntax(what: &'static str, rest: &str) -> Error {
	const NEAR: usize = 32;
	let near = &rest[..rest.floor_char_boundary(NEAR)];
	Error::Syntax { what, near: near.to_owned() }
}

/// Draws TikZ `source` as an SVG document sized in CSS px.
///
/// # Errors
/// - [`Error::Unsupported`]: a pgfplots, tikz-cd or circuit picture.
/// - [`Error::Syntax`]: a statement the interpreter cannot read (an unbalanced
///   group, a bad coordinate or expression, an unknown path operation), or a
///   picture too large to draw.
/// - [`Error::Empty`]: nothing is drawn.
pub fn render(source: &str) -> Result<String, Error> {
	let _span = tracing::trace_span!("tikz", bytes = source.len()).entered();
	let src = scan::strip_comments(source);
	if let Some(env) = UNSUPPORTED
		.iter()
		.find(|env| src.contains(&format!("\\begin{{{env}}}")))
	{
		return Err(Error::Unsupported(env));
	}
	let (opts, body) = picture(&src)?;
	let mut interp = Interp::new(opts)?;
	interp.run(body)?;
	let frame = interp.bbox;
	let items = interp.finish();
	let bounds = frame.unwrap_or_else(|| draw::bounds(&items));
	if items.is_empty() || bounds.is_empty() {
		return Err(Error::Empty);
	}
	Ok(svg::write(&items, bounds))
}

/// Whether LaTeX `source` holds a `tikzpicture` environment: a LaTeX
/// fence [`render`] draws.
pub fn has_picture(source: &str) -> bool {
	source.contains("\\begin{tikzpicture}")
}

/// The options and body of the picture in `src`: its first `tikzpicture`
/// environment, a `\tikz` command's, or else the whole source.
fn picture(src: &str) -> Result<(Option<&str>, &str), Error> {
	const BEGIN: &str = "\\begin{tikzpicture}";
	const END: &str = "\\end{tikzpicture}";
	if let Some(at) = src.find(BEGIN) {
		let mut cur = Cursor::new(src);
		cur.pos = at + BEGIN.len();
		let opts = cur.options()?;
		let body = &src[cur.pos..];
		// The matching end, past nested pictures.
		let mut depth = 0usize;
		let mut from = 0;
		while let Some(found) = body[from..].find(['\\']) {
			let at = from + found;
			let rest = &body[at..];
			if rest.starts_with(BEGIN) {
				depth += 1;
			} else if rest.starts_with(END) {
				if depth == 0 {
					return Ok((opts, &body[..at]));
				}
				depth -= 1;
			}
			from = at + 1;
		}
		return Ok((opts, body));
	}
	let trimmed = src.trim_start();
	if let Some(rest) = trimmed.strip_prefix("\\tikz")
		&& !rest.starts_with(|c: char| c.is_ascii_alphabetic())
	{
		let mut cur = Cursor::new(rest);
		let opts = cur.options()?;
		if cur.peek() == Some(b'{') {
			return Ok((opts, cur.group(b'{', b'}')?));
		}
		return Ok((opts, cur.rest()));
	}
	Ok((None, src))
}
