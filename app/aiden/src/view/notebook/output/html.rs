//! `text/html` outputs as native DOM: [`aiden_notebook::html`]'s parse
//! mapped onto aiden-ui's fixed tag set.
//!
//! Tags it has map to themselves; `h5`/`h6` become `div.h5`/`div.h6`, `br`
//! an empty block `span.br` (the kit markdown's hard break), the inline
//! formatting tags it lacks `span`s with a class (`u`, `s`, `sub`, `sup`,
//! `small`), other unknown inline tags `span` and other unknown block tags
//! `div`. Tables are wrapped in a horizontally scrolling `div.nbo-table`
//! that also holds their captions; pandas' `dataframe` class becomes `.df`
//! and cells whose text is a number get `.num`. `style` attributes pass
//! through (less `position:fixed`), `<style>`, `<script>`, form controls
//! and embedded frames are dropped, images resolve through the notebook
//! image cache, and inline `<svg>` retains vector commands like an SVG output.

use std::{fmt::Write as _, path::Path};

use aiden_notebook::html::Node;
use aiden_ui::{
	Document, InlineStyle, NodeId, Tag,
	css::{self, DeclValue, Declaration, Length, Property as P},
};

use super::{
	ImageSlot,
	images::{Images, Src},
};

/// Elements mounted at most; the rest is cut with a note.
const MAX_ELEMENTS: usize = 20_000;

/// How an HTML element maps onto the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Map {
	/// This tag, with this class.
	El(Tag, Option<&'static str>),
	/// A line break.
	Break,
	/// A table (wrapped, captions lifted out).
	Table,
	/// An image.
	Img,
	/// Inline SVG markup (retained vector commands).
	Svg,
	/// Its children only (`html`, `body`, `noscript`).
	Unwrap,
	/// Dropped with its children.
	Skip,
}

/// How element `tag` (lowercase) maps.
pub fn map(tag: &str) -> Map {
	use Map::{Break, El, Img, Skip, Svg, Table, Unwrap};
	match tag {
		"div" => El(Tag::Div, None),
		"span" => El(Tag::Span, None),
		"a" => El(Tag::A, None),
		"p" => El(Tag::P, None),
		"ul" | "menu" => El(Tag::Ul, None),
		"ol" => El(Tag::Ol, None),
		"li" => El(Tag::Li, None),
		"h1" => El(Tag::H1, None),
		"h2" => El(Tag::H2, None),
		"h3" => El(Tag::H3, None),
		"h4" => El(Tag::H4, None),
		"h5" => El(Tag::Div, Some("h5")),
		"h6" => El(Tag::Div, Some("h6")),
		"pre" | "xmp" | "listing" => El(Tag::Pre, None),
		"code" | "tt" | "samp" => El(Tag::Code, None),
		"kbd" => El(Tag::Kbd, None),
		"blockquote" => El(Tag::Blockquote, None),
		"section" => El(Tag::Section, None),
		"header" => El(Tag::Header, None),
		"footer" => El(Tag::Footer, None),
		"nav" => El(Tag::Nav, None),
		"aside" => El(Tag::Aside, None),
		"main" => El(Tag::Main, None),
		"article" => El(Tag::Article, None),
		"figure" => El(Tag::Figure, None),
		"label" => El(Tag::Label, None),
		"b" => El(Tag::B, None),
		"strong" => El(Tag::Strong, None),
		"i" | "cite" | "dfn" | "var" | "address" => El(Tag::I, None),
		"em" => El(Tag::Em, None),
		"del" | "s" | "strike" => El(Tag::Del, None),
		"mark" => El(Tag::Mark, None),
		"hr" => El(Tag::Hr, None),
		"dl" => El(Tag::Dl, None),
		"dt" => El(Tag::Dt, None),
		"dd" => El(Tag::Dd, None),
		"thead" => El(Tag::Thead, None),
		"tbody" => El(Tag::Tbody, None),
		"tfoot" => El(Tag::Tbody, Some("tfoot")),
		"tr" => El(Tag::Tr, None),
		"th" => El(Tag::Th, None),
		"td" => El(Tag::Td, None),
		"u" | "ins" => El(Tag::Span, Some("u")),
		"sub" => El(Tag::Span, Some("sub")),
		"sup" => El(Tag::Span, Some("sup")),
		"small" => El(Tag::Span, Some("small")),
		"big" => El(Tag::Span, Some("big")),
		"center" => El(Tag::Div, Some("center")),
		"figcaption" | "caption" | "summary" | "legend" => El(Tag::Div, Some("cap")),
		"button" => El(Tag::Span, Some("btn")),
		"br" => Break,
		"table" => Table,
		"img" => Img,
		"svg" => Svg,
		"html" | "body" | "noscript" | "picture" => Unwrap,
		"script" | "style" | "template" | "head" | "meta" | "link" | "title" | "base" | "iframe"
		| "frame" | "frameset" | "object" | "embed" | "applet" | "canvas" | "video" | "audio"
		| "source" | "track" | "input" | "select" | "option" | "optgroup" | "textarea"
		| "colgroup" | "col" | "math" | "param" | "map" | "area" | "dialog" | "wbr" => Skip,
		_ if inline(tag) => El(Tag::Span, None),
		_ => El(Tag::Div, None),
	}
}

/// Whether unknown tag `tag` is phrasing content (an inline `span`).
fn inline(tag: &str) -> bool {
	matches!(
		tag,
		"abbr"
			| "acronym"
			| "bdi"
			| "bdo"
			| "data"
			| "font"
			| "q"
			| "ruby"
			| "rb"
			| "rt"
			| "rp"
			| "time"
			| "output"
			| "meter"
			| "progress"
			| "nobr"
			| "blink"
			| "marquee"
			| "slot"
	) || tag.contains('-')
}

/// Whether a cell's text reads as a number (pandas' values and indices:
/// `-1,234.5`, `1e-3`, `12%`, `NaN`, `inf`, `<NA>`), right-aligned.
pub fn is_numeric(text: &str) -> bool {
	let t = text.trim();
	if matches!(t, "NaN" | "nan" | "NaT" | "<NA>" | "None" | "inf" | "-inf" | "+inf") {
		return true;
	}
	let t = t.strip_suffix('%').unwrap_or(t);
	let t = t.strip_prefix(['-', '+', '−']).unwrap_or(t);
	if t.is_empty() || !t.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
		return false;
	}
	let plain: String = t.chars().filter(|c| *c != ',' && *c != '_').collect();
	let plain = plain
		.strip_suffix('j')
		.filter(|p| p.contains(['+', '-']))
		.map_or(plain.as_str(), |p| p.split(['+', '-']).next().unwrap_or(p));
	plain.parse::<f64>().is_ok()
}

/// Rendering context for one HTML output.
pub struct Cx<'a> {
	/// The image cache.
	pub images: &'a Images,
	/// The notebook block (its host holds the image files).
	pub block:  u64,
	/// The notebook's folder (relative image paths).
	pub dir:    &'a Path,
}

/// What a mount produced besides DOM.
#[derive(Default)]
pub struct Built {
	/// Images to refresh as they land.
	pub images: Vec<ImageSlot>,
	/// The output was cut at [`MAX_ELEMENTS`].
	pub cut:    bool,
}

/// Mounts `nodes` under `parent`.
pub fn mount(doc: &mut Document, parent: NodeId, nodes: &[Node], cx: &Cx<'_>) -> Built {
	let mut b = Builder { ui: doc, cx, built: Built::default(), count: 0 };
	b.nodes(parent, nodes, false);
	b.built
}

/// A mount in progress.
struct Builder<'u, 'c> {
	/// Target UI.
	ui:    &'u mut Document,
	/// Context.
	cx:    &'u Cx<'c>,
	/// What it produced.
	built: Built,
	/// Elements mounted.
	count: usize,
}

impl Builder<'_, '_> {
	/// Mounts `nodes` under `parent`; `pre`: inside preformatted text.
	fn nodes(&mut self, parent: NodeId, nodes: &[Node], pre: bool) {
		for node in nodes {
			if self.count >= MAX_ELEMENTS {
				self.built.cut = true;
				return;
			}
			match node {
				Node::Text(text) => {
					if !text.is_empty() {
						self.ui.append_text(parent, text);
					}
				},
				Node::Element { tag, attrs, children } => {
					self.element(parent, tag, attrs, children, pre);
				},
			}
		}
	}

	/// Mounts one element.
	fn element(
		&mut self,
		parent: NodeId,
		tag: &str,
		attrs: &[(String, String)],
		children: &[Node],
		pre: bool,
	) {
		let attr = |name: &str| {
			attrs
				.iter()
				.find(|(k, _)| k == name)
				.map(|(_, v)| v.as_str())
		};
		match map(tag) {
			Map::Skip => {},
			Map::Unwrap => self.nodes(parent, children, pre),
			Map::Break => {
				let br = self.ui.create(Tag::Span);
				self.ui.add_class(br, "br");
				self.ui.append(parent, br);
				self.count += 1;
			},
			Map::Img => {
				let Some(src) = attr("src") else {
					return;
				};
				let el = self.ui.create(Tag::Img);
				self.ui.add_class(el, "nbo-pic");
				if let Some(alt) = attr("alt") {
					self.ui.set_attr(el, "alt", alt.to_owned());
				}
				if let Some(title) = attr("title") {
					self.ui.set_attr(el, "title", title.to_owned());
				}
				self.style(el, Vec::new(), attr("style"));
				self.ui.append(parent, el);
				self.count += 1;
				let want = [attr("width"), attr("height")].map(|v| v.and_then(px));
				let (key, picture, hold) =
					self
						.cx
						.images
						.lookup(self.ui, self.cx.block, self.cx.dir, None, src);
				let hold = ImageSlot::own(self.ui, el, hold);
				let slot = ImageSlot { el, key, want, hold };
				slot.show(self.ui, picture);
				self.built.images.push(slot);
			},
			Map::Svg => {
				let markup = svg_markup(tag, attrs, children);
				let el = self.ui.create(Tag::Img);
				self.ui.add_class(el, "nbo-pic");
				self.style(el, Vec::new(), attr("style"));
				self.ui.append(parent, el);
				self.count += 1;
				let want = [attr("width"), attr("height")].map(|v| v.and_then(px));
				let (key, picture, hold) =
					self
						.cx
						.images
						.picture(self.ui, Src::Bytes(markup.as_bytes()), None);
				let hold = ImageSlot::own(self.ui, el, hold);
				let slot = ImageSlot { el, key, want, hold };
				slot.show(self.ui, picture);
				self.built.images.push(slot);
			},
			Map::Table => {
				let wrap = self.ui.create(Tag::Div);
				self.ui.add_class(wrap, "nbo-table");
				self.ui.append(parent, wrap);
				let table = self.ui.create(Tag::Table);
				self.apply(table, attrs);
				self.count += 2;
				let (captions, rest): (Vec<&Node>, Vec<&Node>) = children
					.iter()
					.partition(|n| matches!(n, Node::Element { tag, .. } if tag == "caption"));
				for caption in captions {
					if let Node::Element { tag, attrs, children } = caption {
						self.element(wrap, tag, attrs, children, pre);
					}
				}
				self.ui.append(wrap, table);
				for node in rest {
					self.nodes(table, std::slice::from_ref(node), pre);
				}
			},
			Map::El(t, class) => {
				let el = self.ui.create(t);
				if let Some(class) = class {
					self.ui.add_class(el, class);
				}
				self.apply(el, attrs);
				self.count += 1;
				self.ui.append(parent, el);
				self.nodes(el, children, pre || t == Tag::Pre);
				if matches!(t, Tag::Td | Tag::Th) && is_numeric(&self.ui.text_content(el)) {
					self.ui.add_class(el, "num");
				}
			},
		}
	}

	/// Carries over the attributes aiden-ui understands.
	fn apply(&mut self, el: NodeId, attrs: &[(String, String)]) {
		let mut hints = Vec::new();
		let mut style = None;
		for (name, value) in attrs {
			match name.as_str() {
				"href" => {
					let v = value.trim();
					if !v.is_empty()
						&& !v.starts_with('#')
						&& !v.to_ascii_lowercase().starts_with("javascript:")
					{
						self.ui.set_attr(el, "href", v.to_owned());
						if !attrs.iter().any(|(k, _)| k == "title") {
							self.ui.set_attr(el, "title", v.to_owned());
						}
					}
				},
				"title" | "colspan" | "rowspan" | "lang" | "dir" => {
					self.ui.set_attr(el, name, value.clone());
				},
				"class" => {
					if value.split_whitespace().any(|c| c == "dataframe") {
						self.ui.add_class(el, "df");
					}
				},
				"style" if style.is_none() => style = Some(value.as_str()),
				_ => presentation_hint(&mut hints, name, value),
			}
		}
		self.style(el, hints, style);
	}

	/// Inline `style` follows the presentation hints so it takes precedence.
	/// Drop invalid declarations and never apply `position:fixed`.
	fn style(&mut self, el: NodeId, mut hints: Vec<Declaration>, style: Option<&str>) {
		if let Some(style) = style.filter(|s| !s.trim().is_empty()) {
			let kept = style
				.split(';')
				.filter(|d| {
					let (name, value) = d.split_once(':').unwrap_or((d, ""));
					!(name.trim().eq_ignore_ascii_case("position")
						&& value.trim().to_ascii_lowercase().starts_with("fixed"))
				})
				.collect::<Vec<_>>()
				.join(";");
			let inline = css::parse_inline(&kept, None);
			if hints.is_empty() {
				hints = inline;
			} else {
				hints.extend(inline);
			}
		}
		if !hints.is_empty() {
			self.ui.set_style(el, InlineStyle::from(hints));
		}
	}
}

/// Convert legacy HTML attributes to normal-priority longhands.
fn presentation_hint(hints: &mut Vec<Declaration>, name: &str, value: &str) {
	let mut push = |property, value| {
		hints.push(Declaration { property, value: DeclValue::Value(value), important: false });
	};
	let property = match name {
		"align" if is_word(value) => P::TextAlign,
		"valign" if is_word(value) => P::VerticalAlign,
		"color" if is_color(value) => P::Color,
		"bgcolor" if is_color(value) => {
			// Preserve the background reset, not just its color.
			if let Ok(longhands) = css::parse_expanded(P::Background, value) {
				for (property, value) in longhands {
					push(property, value);
				}
			}
			return;
		},
		"width" | "height" => {
			let property = if name == "width" { P::Width } else { P::Height };
			if let Some(v) = px(value) {
				push(property, Length::Px(v).into());
				return;
			}
			if !value.trim().strip_suffix('%').is_some_and(is_word) {
				return;
			}
			property
		},
		_ => return,
	};
	if let Ok(value) = css::parse_value(property, value) {
		push(property, value);
	}
}

/// A length attribute in px (`120`, `120px`).
fn px(value: &str) -> Option<f32> {
	let v = value.trim();
	let v = v.strip_suffix("px").unwrap_or(v).trim();
	v.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

/// Whether `value` is a bare CSS word or number (no injection through an
/// attribute).
fn is_word(value: &str) -> bool {
	!value.is_empty()
		&& value
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'))
}

/// Whether `value` is a color name or `#hex` color.
fn is_color(value: &str) -> bool {
	let v = value.trim();
	v.strip_prefix('#').map_or_else(
		|| is_word(v),
		|hex| matches!(hex.len(), 3 | 4 | 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit()),
	)
}

/// Serializes an inline `<svg>` back to a standalone SVG document.
fn svg_markup(tag: &str, attrs: &[(String, String)], children: &[Node]) -> String {
	let mut out = String::new();
	let xlink = uses_xlink(attrs, children);
	write_element(&mut out, tag, attrs, children, true, xlink);
	out
}

/// Whether any attribute in the subtree uses the `xlink:` prefix.
fn uses_xlink(attrs: &[(String, String)], children: &[Node]) -> bool {
	attrs.iter().any(|(k, _)| k.starts_with("xlink:"))
		|| children.iter().any(|c| match c {
			Node::Element { attrs, children, .. } => uses_xlink(attrs, children),
			Node::Text(_) => false,
		})
}

/// Writes one element as XML; the root gets the SVG namespaces it lacks.
fn write_element(
	out: &mut String,
	tag: &str,
	attrs: &[(String, String)],
	children: &[Node],
	root: bool,
	xlink: bool,
) {
	out.push('<');
	out.push_str(tag);
	if root {
		if !attrs.iter().any(|(k, _)| k == "xmlns") {
			out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
		}
		if xlink && !attrs.iter().any(|(k, _)| k == "xmlns:xlink") {
			out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
		}
	}
	for (k, v) in attrs {
		let _ = write!(out, " {k}=\"{}\"", escape(v, true));
	}
	if children.is_empty() {
		out.push_str("/>");
		return;
	}
	out.push('>');
	for child in children {
		match child {
			Node::Text(t) => out.push_str(&escape(t, false)),
			Node::Element { tag, attrs, children } => {
				write_element(out, tag, attrs, children, false, xlink);
			},
		}
	}
	let _ = write!(out, "</{tag}>");
}

/// `text` escaped for XML (`quote`: inside an attribute value).
fn escape(text: &str, quote: bool) -> String {
	let mut out = String::with_capacity(text.len());
	for c in text.chars() {
		match c {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' if quote => out.push_str("&quot;"),
			_ => out.push(c),
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tags_map_onto_the_fixed_set() {
		assert_eq!(map("table"), Map::Table);
		assert_eq!(map("td"), Map::El(Tag::Td, None));
		assert_eq!(map("h5"), Map::El(Tag::Div, Some("h5")));
		assert_eq!(map("h6"), Map::El(Tag::Div, Some("h6")));
		assert_eq!(map("br"), Map::Break);
		assert_eq!(map("sup"), Map::El(Tag::Span, Some("sup")));
		assert_eq!(map("s"), Map::El(Tag::Del, None));
		assert_eq!(map("tfoot"), Map::El(Tag::Tbody, Some("tfoot")));
		assert_eq!(map("abbr"), Map::El(Tag::Span, None));
		assert_eq!(map("my-widget"), Map::El(Tag::Span, None));
		assert_eq!(map("details"), Map::El(Tag::Div, None));
		assert_eq!(map("style"), Map::Skip);
		assert_eq!(map("script"), Map::Skip);
		assert_eq!(map("iframe"), Map::Skip);
		assert_eq!(map("input"), Map::Skip);
		assert_eq!(map("body"), Map::Unwrap);
		assert_eq!(map("img"), Map::Img);
		assert_eq!(map("svg"), Map::Svg);
	}

	#[test]
	fn numeric_cells() {
		for yes in ["1", "-1,234.5", "1e-3", "12%", "NaN", "<NA>", " 3 ", ".5", "1+2j", "+7"] {
			assert!(is_numeric(yes), "{yes}");
		}
		for no in ["", "abc", "2020-01-01", "1 2", "e5", "-", "x1", "True"] {
			assert!(!is_numeric(no), "{no}");
		}
	}

	#[test]
	fn attributes_never_inject_css() {
		assert!(is_color("#fff") && is_color("red") && !is_color("red;position:fixed"));
		assert!(is_word("center") && !is_word("left;x:y"));
		assert_eq!(px("120"), Some(120.0));
		assert_eq!(px("80px"), Some(80.0));
		assert_eq!(px("50%"), None);
	}

	#[test]
	fn inline_svg_becomes_a_document() {
		let svg = svg_markup("svg", &[(String::from("viewBox"), String::from("0 0 1 1"))], &[
			Node::Element {
				tag:      String::from("use"),
				attrs:    vec![(String::from("xlink:href"), String::from("#a"))],
				children: vec![],
			},
		]);
		assert_eq!(
			svg,
			"<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
			 viewBox=\"0 0 1 1\"><use xlink:href=\"#a\"/></svg>"
		);
	}
}
