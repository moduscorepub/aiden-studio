//! Node attributes: what a node carries beyond its type and content.
//!
//! Typed per node type (`ProseMirror` keeps a JSON object). Besides meaning
//! (a heading's level, a link's target), attributes record how the source
//! wrote the node (bullet character, fence, setext underline), so a block
//! written back to Markdown keeps its markup.

use std::{borrow::Cow, sync::Arc};

use super::schema::NodeType;
use crate::{Align, CalloutKind, ImageSize};

/// A node's attributes. Each node type takes one variant (or `None`);
/// [`Attrs::default_for`] gives a type's defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Attrs {
	/// No attributes.
	#[default]
	None,
	/// A heading.
	Heading {
		/// Level, 1–6.
		level:  u8,
		/// Written with a setext underline (`===` / `---`) rather than `#`s.
		setext: bool,
	},
	/// A code block.
	Code {
		/// The info string after the opening fence (language first).
		info:  Arc<str>,
		/// How it is delimited.
		fence: Fence,
	},
	/// A bulleted list.
	BulletList {
		/// The bullet character (`-`, `*` or `+`).
		bullet: u8,
		/// No blank lines between or inside items.
		tight:  bool,
	},
	/// A numbered list.
	OrderedList {
		/// The first item's number.
		start: u32,
		/// The delimiter after numbers (`.` or `)`).
		delim: u8,
		/// No blank lines between or inside items.
		tight: bool,
	},
	/// A list item: a task when `checked` is set.
	ListItem {
		/// The task box: `Some(done)` for `[ ]` / `[x]`.
		checked: Option<bool>,
	},
	/// A callout.
	Callout(CalloutKind),
	/// A table: one alignment per column.
	Table(Arc<[Align]>),
	/// An image.
	Image(Arc<Image>),
	/// Math: its TeX source.
	Tex(Arc<str>),
	/// A thematic break: the character it is written with (`-`, `*`, `_`).
	Rule(u8),
}

/// How a code block is delimited.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fence {
	/// A fence of this many backticks.
	Backtick(u8),
	/// A fence of this many tildes.
	Tilde(u8),
	/// Four spaces of indentation.
	Indented,
}

/// An image's attributes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Image {
	/// Where it is (URL or path).
	pub src:   String,
	/// Its alternative text.
	pub alt:   String,
	/// Its title.
	pub title: Option<String>,
	/// The HTML `<img>` tag it is written as, kept verbatim (its source is
	/// that tag, not `![…](…)`); `None` for a Markdown image.
	pub tag:   Option<String>,
}

impl Image {
	/// The image HTML tag `tag` (one whole `<img>` tag with a `src`, nothing
	/// around it) shows, written as that tag.
	pub fn from_tag(tag: &str) -> Option<Self> {
		if crate::tag::tag_len(tag) != Some(tag.len()) {
			return None;
		}
		let img = crate::tag::img(tag)?;
		Some(Self {
			src:   img.src.into_owned(),
			alt:   img.alt.into_owned(),
			title: img.title.map(Cow::into_owned),
			tag:   Some(tag.to_owned()),
		})
	}

	/// The display size its tag's `width` / `height` ask for (natural for a
	/// Markdown image).
	pub fn size(&self) -> ImageSize {
		self
			.tag
			.as_deref()
			.and_then(crate::tag::img)
			.map_or_default(|img| img.size)
	}
}

impl Attrs {
	/// The attributes a new node of type `t` gets.
	pub fn default_for(t: NodeType) -> Self {
		match t {
			NodeType::Heading => Self::Heading { level: 1, setext: false },
			NodeType::CodeBlock => Self::Code { info: Arc::from(""), fence: Fence::Backtick(3) },
			NodeType::BulletList => Self::BulletList { bullet: b'-', tight: true },
			NodeType::OrderedList => Self::OrderedList { start: 1, delim: b'.', tight: true },
			NodeType::ListItem => Self::ListItem { checked: None },
			NodeType::Callout => Self::Callout(CalloutKind::Note),
			NodeType::Table => Self::Table(Arc::from([])),
			NodeType::Image => Self::Image(Arc::default()),
			NodeType::MathBlock | NodeType::InlineMath => Self::Tex(Arc::from("")),
			NodeType::HorizontalRule => Self::Rule(b'-'),
			_ => Self::None,
		}
	}

	/// A heading's level.
	pub const fn level(&self) -> Option<u8> {
		match self {
			Self::Heading { level, .. } => Some(*level),
			_ => None,
		}
	}

	/// A list item's task box.
	pub const fn checked(&self) -> Option<bool> {
		match self {
			Self::ListItem { checked } => *checked,
			_ => None,
		}
	}

	/// A list's tightness.
	pub const fn tight(&self) -> Option<bool> {
		match self {
			Self::BulletList { tight, .. } | Self::OrderedList { tight, .. } => Some(*tight),
			_ => None,
		}
	}

	/// A code block's language: the info string's first word.
	pub fn language(&self) -> Option<&str> {
		match self {
			Self::Code { info, .. } => info.split_whitespace().next(),
			_ => None,
		}
	}
}
