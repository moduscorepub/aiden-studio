//! How the devtools name inspected nodes: `div#root.panel.on` in labels,
//! breadcrumbs, console links and the highlight's tag.

use std::borrow::Cow;

use aiden_ui::{Document, NodeId, NodeKind, Tag, css::PseudoElement};

/// Recover static tag spellings so cloning a received tree row does not
/// allocate per tag. Text and generated content use labels instead of tags.
pub(crate) fn tag_name<'de, D: serde::Deserializer<'de>>(
	d: D,
) -> Result<Cow<'static, str>, D::Error> {
	let name = <String as serde::Deserialize>::deserialize(d)?;
	Ok(match name.as_str() {
		"" => Cow::Borrowed(""),
		"::before" => Cow::Borrowed("::before"),
		"::after" => Cow::Borrowed("::after"),
		_ => match Tag::from_name(&name) {
			Some(tag) => Cow::Borrowed(tag.name()),
			None => Cow::Owned(name),
		},
	})
}

/// Classes [`describe`] lists before it elides the rest with `…`.
const CLASSES: usize = 4;

/// `tag#id.class…` for an element (at most [`CLASSES`] classes), `#text`
/// for a text node, `::before`-style names for pseudo-element boxes, and
/// `(gone)` for a removed node.
pub fn describe(doc: &Document, node: NodeId) -> String {
	if !doc.contains(node) {
		return aiden_i18n::tr!("node.gone").into_owned();
	}
	let n = doc.node(node);
	if let Some(pseudo) = n.pseudo {
		return pseudo_name(pseudo).to_owned();
	}
	let tag = match &n.kind {
		NodeKind::Text(_) => return "#text".to_owned(),
		NodeKind::Element(tag) => tag.name(),
	};
	let mut out = String::from(tag);
	if let Some(id) = doc.attr(node, "id").and_then(|v| v.text()) {
		out.push('#');
		out.push_str(&id);
	}
	for (i, class) in n.classes.iter().enumerate() {
		if i == CLASSES {
			out.push('…');
			break;
		}
		out.push('.');
		out.push_str(&class.text());
	}
	out
}

/// `::before`, `::after`, … as CSS spells the pseudo-element (a custom
/// highlight without its name; its `Display` spells that too).
pub const fn pseudo_name(pseudo: PseudoElement) -> &'static str {
	match pseudo {
		PseudoElement::Before => "::before",
		PseudoElement::After => "::after",
		PseudoElement::Placeholder => "::placeholder",
		PseudoElement::Selection => "::selection",
		PseudoElement::Marker => "::marker",
		PseudoElement::WebkitScrollbar => "::-webkit-scrollbar",
		PseudoElement::SpellingError => "::spelling-error",
		PseudoElement::Highlight(_) => "::highlight()",
	}
}
