//! Test documents with tagged positions, after `prosemirror-test-builder`:
//! `doc_![p!["a<a>b"], blockquote![p!["c<b>"]]]` builds the document and
//! records `<a>` and `<b>` as positions ([`Built::tag`]). (`doc` is taken
//! by the built-in attribute.)

use super::model::{Attrs, Fence, Fragment, Mark, MarkSet, MarkType, Node, NodeType};

/// A built node (or, for marks, a run of marked inline nodes) with the
/// positions of its tags.
pub struct Built {
	/// The node, or the marked inline nodes.
	nodes: Vec<Node>,
	/// Whether `nodes` is a flat run of inline nodes (a mark builder).
	flat:  bool,
	/// Tag names and their positions (relative to the node's content
	/// start, or the run's start).
	tags:  Vec<(String, usize)>,
}

impl Built {
	/// The node.
	pub(crate) fn node(&self) -> &Node {
		&self.nodes[0]
	}

	/// The position of tag `name`.
	///
	/// # Panics
	///
	/// When the tag is missing.
	pub(crate) fn tag(&self, name: &str) -> usize {
		self
			.try_tag(name)
			.unwrap_or_else(|| panic!("no tag <{name}>"))
	}

	/// The position of tag `name`, if present.
	pub(crate) fn try_tag(&self, name: &str) -> Option<usize> {
		self.tags.iter().find(|t| t.0 == name).map(|t| t.1)
	}
}

/// A child given to a builder: text with tags, or a built node.
pub enum Child {
	/// Text, `<name>` marking positions.
	Str(String),
	/// A built node or marked run.
	Built(Built),
}

impl From<&str> for Child {
	fn from(s: &str) -> Self {
		Self::Str(s.to_owned())
	}
}

impl From<Built> for Child {
	fn from(b: Built) -> Self {
		Self::Built(b)
	}
}

/// The nodes and tags of `children`, each node passed through `f`.
fn flatten(children: Vec<Child>, f: &dyn Fn(Node) -> Node) -> (Vec<Node>, Vec<(String, usize)>) {
	let mut nodes = Vec::new();
	let mut tags = Vec::new();
	let mut pos = 0;
	for child in children {
		match child {
			Child::Str(s) => {
				let mut out = String::new();
				let mut rest = s.as_str();
				while let Some(open) = rest.find('<') {
					let after = &rest[open + 1..];
					let name_len = after
						.bytes()
						.take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
						.count();
					if name_len > 0 && after.as_bytes().get(name_len) == Some(&b'>') {
						out.push_str(&rest[..open]);
						pos += open;
						tags.push((after[..name_len].to_owned(), pos));
						rest = &after[name_len + 1..];
					} else {
						out.push_str(&rest[..=open]);
						pos += open + 1;
						rest = after;
					}
				}
				out.push_str(rest);
				pos += rest.len();
				if !out.is_empty() {
					nodes.push(f(Node::text_node(out, MarkSet::none())));
				}
			},
			Child::Built(b) => {
				let inner = usize::from(!(b.flat || b.nodes[0].is_text()));
				for (name, at) in b.tags {
					tags.push((name, at + inner + pos));
				}
				for node in b.nodes {
					let node = f(node);
					pos += node.node_size();
					nodes.push(node);
				}
			},
		}
	}
	(nodes, tags)
}

/// A node of `kind` holding `children`.
pub fn block(kind: NodeType, attrs: Option<Attrs>, children: Vec<Child>) -> Built {
	let (nodes, tags) = flatten(children, &|n| n);
	let node = kind.create(attrs, Fragment::from_vec(nodes), MarkSet::none());
	Built { nodes: vec![node], flat: false, tags }
}

/// `children` with `mark` added.
pub fn mark(mark: Mark, children: Vec<Child>) -> Built {
	let (nodes, tags) = flatten(children, &|n| {
		if n.marks().has(mark.kind) {
			n
		} else {
			let marks = mark.add_to_set(n.marks());
			n.mark(marks)
		}
	});
	Built { nodes, flat: true, tags }
}

/// Text `s` as written: its `<name>`s are text (raw HTML), not tags.
pub fn verbatim(s: &str) -> Built {
	Built { nodes: vec![Node::text_node(s, MarkSet::none())], flat: true, tags: Vec::new() }
}

/// Inline HTML `raw`: html-marked text.
pub fn html(raw: &str) -> Built {
	mark(plain(MarkType::Html), vec![verbatim(raw).into()])
}

/// An HTML block of `raw`.
pub fn html_block(raw: &str) -> Built {
	block(NodeType::HtmlBlock, None, vec![verbatim(raw).into()])
}

/// An inline or block leaf.
pub fn leaf(kind: NodeType, attrs: Option<Attrs>) -> Built {
	Built {
		nodes: vec![kind.create(attrs, Fragment::empty(), MarkSet::none())],
		flat:  false,
		tags:  Vec::new(),
	}
}

/// A hard break.
pub fn br() -> Built {
	leaf(NodeType::HardBreak, None)
}

/// An image of `img.png`.
pub fn img() -> Built {
	leaf(
		NodeType::Image,
		Some(Attrs::Image(std::sync::Arc::new(super::model::Image {
			src:   "img.png".into(),
			alt:   String::new(),
			title: None,
			tag:   None,
		}))),
	)
}

/// A thematic break.
pub fn hr() -> Built {
	leaf(NodeType::HorizontalRule, None)
}

/// A heading's attributes.
pub const fn heading(level: u8) -> Attrs {
	Attrs::Heading { level, setext: false }
}

/// A code block's attributes.
pub fn code_attrs() -> Attrs {
	Attrs::Code { info: "".into(), fence: Fence::Backtick(3) }
}

/// A link mark to `href`.
pub fn link(href: &str) -> Mark {
	Mark::link(href, None)
}

/// A mark without attributes.
pub const fn plain(kind: MarkType) -> Mark {
	Mark::new(kind)
}

/// Builds `$f(vec![children…])`.
macro_rules! build {
	($kind:expr, $attrs:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::block(
			$kind,
			$attrs,
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}

/// The document.
macro_rules! doc_ { ($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::Doc, None; $($c),*) }; }
/// A paragraph.
macro_rules! p { ($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::Paragraph, None; $($c),*) }; }
/// A level-1 heading.
macro_rules! h1 {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::Heading, Some($crate::edit::builder::heading(1)); $($c),*)
	};
}
/// A level-2 heading.
macro_rules! h2 {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::Heading, Some($crate::edit::builder::heading(2)); $($c),*)
	};
}
/// A quote.
macro_rules! blockquote {
	($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::Blockquote, None; $($c),*) };
}
/// A bulleted list.
macro_rules! ul { ($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::BulletList, None; $($c),*) }; }
/// A numbered list.
macro_rules! ol { ($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::OrderedList, None; $($c),*) }; }
/// A list item.
macro_rules! li { ($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::ListItem, None; $($c),*) }; }
/// A code block.
macro_rules! pre {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::CodeBlock, Some($crate::edit::builder::code_attrs()); $($c),*)
	};
}
/// Emphasis.
macro_rules! em {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::mark(
			$crate::edit::builder::plain($crate::edit::MarkType::Em),
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}
/// Strong emphasis.
macro_rules! strong {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::mark(
			$crate::edit::builder::plain($crate::edit::MarkType::Strong),
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}
/// Inline code.
macro_rules! code {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::mark(
			$crate::edit::builder::plain($crate::edit::MarkType::Code),
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}
/// A link to `href`.
macro_rules! a {
	($href:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::mark(
			$crate::edit::builder::link($href),
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}

pub(crate) use a;
pub(crate) use blockquote;
pub(crate) use build;
pub(crate) use code;
pub(crate) use doc_;
pub(crate) use em;
pub(crate) use h1;
pub(crate) use h2;
pub(crate) use li;
pub(crate) use ol;
pub(crate) use p;
pub(crate) use pre;
pub(crate) use strong;
pub(crate) use ul;

impl Built {
	/// Every tag and its position.
	pub(crate) fn tags(&self) -> impl Iterator<Item = (&str, usize)> {
		self.tags.iter().map(|(n, p)| (n.as_str(), *p))
	}
}

/// A list item's attributes: a task with `checked` when given.
pub const fn item(checked: Option<bool>) -> Attrs {
	Attrs::ListItem { checked }
}

/// A code block's attributes with info string `info`.
pub fn code_info(info: &str) -> Attrs {
	Attrs::Code { info: info.into(), fence: Fence::Backtick(3) }
}

/// A display math block of `tex`.
pub fn math_block(tex: &str) -> Built {
	leaf(NodeType::MathBlock, Some(Attrs::Tex(tex.into())))
}

/// Inline math of `tex`.
pub fn inline_math(tex: &str) -> Built {
	leaf(NodeType::InlineMath, Some(Attrs::Tex(tex.into())))
}

/// A heading of `level`.
macro_rules! h {
	($level:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::Heading, Some($crate::edit::builder::heading($level)); $($c),*)
	};
}
/// A task list item (`checked`: its box).
macro_rules! task {
	($checked:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::ListItem, Some($crate::edit::builder::item(Some($checked))); $($c),*)
	};
}
/// A callout of `kind` (a [`CalloutKind`](crate::CalloutKind)).
macro_rules! callout {
	($kind:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::Callout, Some($crate::edit::Attrs::Callout($kind)); $($c),*)
	};
}
/// A code block with info string `info`.
macro_rules! pre_info {
	($info:expr; $($c:expr),* $(,)?) => {
		$crate::edit::builder::build!($crate::edit::NodeType::CodeBlock, Some($crate::edit::builder::code_info($info)); $($c),*)
	};
}
/// A table (default attributes).
macro_rules! table {
	($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::Table, None; $($c),*) };
}
/// A table row.
macro_rules! tr {
	($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::TableRow, None; $($c),*) };
}
/// A body cell.
macro_rules! td {
	($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::TableCell, None; $($c),*) };
}
/// A header cell.
macro_rules! th {
	($($c:expr),* $(,)?) => { $crate::edit::builder::build!($crate::edit::NodeType::TableHeader, None; $($c),*) };
}
/// Strikethrough.
macro_rules! strike {
	($($c:expr),* $(,)?) => {
		$crate::edit::builder::mark(
			$crate::edit::builder::plain($crate::edit::MarkType::Strike),
			vec![$($crate::edit::builder::Child::from($c)),*],
		)
	};
}

pub(crate) use callout;
pub(crate) use h;
pub(crate) use pre_info;
pub(crate) use strike;
pub(crate) use table;
pub(crate) use task;
pub(crate) use td;
pub(crate) use th;
pub(crate) use tr;

/// The image `<img>` tag `tag` shows, written as the tag.
pub fn img_tag(tag: &str) -> Built {
	leaf(
		NodeType::Image,
		Some(Attrs::Image(std::sync::Arc::new(
			super::model::Image::from_tag(tag).expect("an <img> tag with a src"),
		))),
	)
}

/// An image of `src` with `alt`.
pub fn img_of(src: &str, alt: &str) -> Built {
	leaf(
		NodeType::Image,
		Some(Attrs::Image(std::sync::Arc::new(super::model::Image {
			src:   src.into(),
			alt:   alt.into(),
			title: None,
			tag:   None,
		}))),
	)
}
