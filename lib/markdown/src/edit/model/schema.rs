//! The schema: Markdown's node and mark types, what each may contain, and
//! the flags edits consult (Tiptap's `NodeConfig` / `MarkConfig`).
//!
//! The vocabulary is fixed (it is what the parser produces), so types are
//! enums and their specs a table. Content expressions are `ProseMirror`'s
//! (`"paragraph block*"`, `"inline*"`), compiled once into one automaton
//! ([`ContentMatch`]) that every edit consults.

use std::sync::LazyLock;

use super::{
	content::{self, ContentMatch, State},
	mark::MarkSet,
};

/// A kind of node.
///
/// Declaration order matters: a group lists its
/// members in this order, so the first one is what fills a required slot
/// (a paragraph for `block+`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum NodeType {
	/// The document: one or more blocks.
	Doc,
	/// A paragraph of inline content.
	Paragraph,
	/// An ATX or setext heading.
	Heading,
	/// A `>` quote.
	Blockquote,
	/// A GitHub `> [!KIND]` callout.
	Callout,
	/// A fenced or indented code block (its text is the code).
	CodeBlock,
	/// YAML front matter between `---` lines at the document start.
	FrontMatter,
	/// Display math (`$$ … $$`), an atom.
	MathBlock,
	/// A raw HTML block: its text is its source, edited as code.
	HtmlBlock,
	/// A thematic break.
	HorizontalRule,
	/// A bulleted list.
	BulletList,
	/// A numbered list.
	OrderedList,
	/// An item of either list (a task when it has a box).
	ListItem,
	/// A GFM table.
	Table,
	/// A table row.
	TableRow,
	/// A header row's cell.
	TableHeader,
	/// A body cell.
	TableCell,
	/// Text, with marks.
	Text,
	/// A hard line break.
	HardBreak,
	/// An image.
	Image,
	/// Inline math (`$…$`), an atom.
	InlineMath,
}

/// The number of node types.
pub const NODE_TYPES: usize = NodeType::ALL.len();

/// How edits treat a node type (Tiptap's
/// `NodeConfig` flags).
#[derive(Clone, Copy, Debug)]
pub struct NodeSpec {
	/// The name content expressions use.
	pub name:        &'static str,
	/// The content expression (empty for leaves).
	pub content:     &'static str,
	/// The marks allowed in it: `"_"` all, `""` none, else a list of mark
	/// names; `None` is all for inline content and none otherwise.
	pub marks:       Option<&'static str>,
	/// Space-separated groups content expressions may name.
	pub group:       &'static str,
	/// An inline node.
	pub inline:      bool,
	/// Edited as a unit even if it has content.
	pub atom:        bool,
	/// Holds code: no marks, whitespace kept, input rules off.
	pub code:        bool,
	/// Kept when its content is replaced (pasting into a heading keeps the
	/// heading), and kept on its side when content splits off it.
	pub defining:    bool,
	/// Edits do not cross its boundary (joining, lifting, deleting).
	pub isolating:   bool,
	/// Can be the target of a node selection.
	pub selectable:  bool,
	/// Can be dragged (with its block handle).
	pub draggable:   bool,
	/// Can be created to fill a required slot (it has no required
	/// attributes).
	pub generatable: bool,
}

impl NodeSpec {
	/// A block holding `content`.
	const fn block(name: &'static str, content: &'static str) -> Self {
		Self {
			name,
			content,
			marks: None,
			group: "block",
			inline: false,
			atom: false,
			code: false,
			defining: false,
			isolating: false,
			selectable: true,
			draggable: false,
			generatable: true,
		}
	}

	/// An inline node.
	const fn inline(name: &'static str) -> Self {
		Self { inline: true, group: "inline", ..Self::block(name, "") }
	}
}

/// The specs, indexed by [`NodeType`].
const NODES: [NodeSpec; NODE_TYPES] = [
	NodeSpec { group: "", ..NodeSpec::block("doc", "block+") },
	NodeSpec::block("paragraph", "inline*"),
	NodeSpec { defining: true, ..NodeSpec::block("heading", "inline*") },
	NodeSpec { defining: true, ..NodeSpec::block("blockquote", "block+") },
	NodeSpec { defining: true, ..NodeSpec::block("callout", "block+") },
	NodeSpec {
		marks: Some(""),
		code: true,
		defining: true,
		..NodeSpec::block("code_block", "text*")
	},
	NodeSpec {
		marks: Some(""),
		code: true,
		generatable: false,
		..NodeSpec::block("front_matter", "text*")
	},
	NodeSpec {
		atom: true,
		draggable: true,
		generatable: false,
		..NodeSpec::block("math_block", "")
	},
	NodeSpec {
		marks: Some(""),
		code: true,
		defining: true,
		draggable: true,
		generatable: false,
		..NodeSpec::block("html_block", "text*")
	},
	NodeSpec { draggable: true, ..NodeSpec::block("horizontal_rule", "") },
	NodeSpec::block("bullet_list", "list_item+"),
	NodeSpec::block("ordered_list", "list_item+"),
	NodeSpec { group: "", defining: true, ..NodeSpec::block("list_item", "paragraph block*") },
	NodeSpec { isolating: true, ..NodeSpec::block("table", "table_row+") },
	NodeSpec { group: "", ..NodeSpec::block("table_row", "(table_cell | table_header)+") },
	NodeSpec { group: "", isolating: true, ..NodeSpec::block("table_header", "inline*") },
	NodeSpec { group: "", isolating: true, ..NodeSpec::block("table_cell", "inline*") },
	NodeSpec::inline("text"),
	NodeSpec { selectable: false, ..NodeSpec::inline("hard_break") },
	NodeSpec { atom: true, draggable: true, generatable: false, ..NodeSpec::inline("image") },
	NodeSpec { atom: true, generatable: false, ..NodeSpec::inline("inline_math") },
];

impl NodeType {
	/// Every node type, in declaration order.
	pub const ALL: [Self; 21] = [
		Self::Doc,
		Self::Paragraph,
		Self::Heading,
		Self::Blockquote,
		Self::Callout,
		Self::CodeBlock,
		Self::FrontMatter,
		Self::MathBlock,
		Self::HtmlBlock,
		Self::HorizontalRule,
		Self::BulletList,
		Self::OrderedList,
		Self::ListItem,
		Self::Table,
		Self::TableRow,
		Self::TableHeader,
		Self::TableCell,
		Self::Text,
		Self::HardBreak,
		Self::Image,
		Self::InlineMath,
	];

	/// Its spec.
	pub const fn spec(self) -> &'static NodeSpec {
		&NODES[self as usize]
	}

	/// The name content expressions use.
	pub const fn name(self) -> &'static str {
		self.spec().name
	}

	/// The type named `name`.
	pub fn named(name: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|t| t.name() == name)
	}

	/// A text node.
	pub const fn is_text(self) -> bool {
		matches!(self, Self::Text)
	}

	/// A block (not inline).
	pub const fn is_block(self) -> bool {
		!self.spec().inline
	}

	/// An inline node (text, or a node among text).
	pub const fn is_inline(self) -> bool {
		self.spec().inline
	}

	/// Whether it holds inline content.
	pub fn inline_content(self) -> bool {
		schema().inline_content[self as usize]
	}

	/// A block holding inline content.
	pub fn is_textblock(self) -> bool {
		self.is_block() && self.inline_content()
	}

	/// Holds no content.
	pub fn is_leaf(self) -> bool {
		self.content_match().is_empty()
	}

	/// Edited as a unit: a leaf, or flagged [`NodeSpec::atom`].
	pub fn is_atom(self) -> bool {
		self.is_leaf() || self.spec().atom
	}

	/// Whether it belongs to `group`.
	pub fn in_group(self, group: &str) -> bool {
		self.spec().group.split(' ').any(|g| g == group)
	}

	/// The automaton state its content starts in.
	pub fn content_match(self) -> ContentMatch {
		ContentMatch::of(schema().starts[self as usize])
	}

	/// Holds code: no marks, whitespace kept, input rules off.
	pub const fn is_code(self) -> bool {
		self.spec().code
	}

	/// Cannot be created to fill a slot (it has required
	/// attributes).
	pub const fn has_required_attrs(self) -> bool {
		!self.spec().generatable
	}

	/// Whether `other`'s content could live in this type (some child type
	/// fits both).
	pub fn compatible_content(self, other: Self) -> bool {
		self == other || self.content_match().compatible(other.content_match())
	}

	/// Whether marks of `mark` may appear in its content.
	pub fn allows_mark_type(self, mark: MarkType) -> bool {
		schema().allowed_marks[self as usize] & mark.bit() != 0
	}

	/// Whether every mark of `marks` may appear in its content.
	pub fn allows_marks(self, marks: &MarkSet) -> bool {
		marks.iter().all(|m| self.allows_mark_type(m.kind))
	}

	/// `marks` without the ones its content may not have.
	pub fn allowed_marks(self, marks: &MarkSet) -> MarkSet {
		if marks.iter().all(|m| self.allows_mark_type(m.kind)) {
			return marks.clone();
		}
		MarkSet::from_sorted(
			marks
				.iter()
				.filter(|m| self.allows_mark_type(m.kind))
				.cloned()
				.collect(),
		)
	}
}

/// A kind of mark, in rank order (lower ranks wrap higher ones when marks
/// nest).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum MarkType {
	/// A link (`[text](href "title")`).
	Link,
	/// Strong emphasis (`**`).
	Strong,
	/// Emphasis (`*`).
	Em,
	/// Strikethrough (`~~`).
	Strike,
	/// Inline code (`` ` ``).
	Code,
	/// Inline raw HTML (a tag, a comment): its text is its source, written
	/// as is.
	Html,
	/// Math source (`$$…$$`) revealed in place while the caret edits it:
	/// written verbatim without escaping, input rules off.
	Math,
}

/// The number of mark types.
pub const MARK_TYPES: usize = MarkType::ALL.len();

/// How edits treat a mark type (Tiptap's
/// `MarkConfig` flags).
#[derive(Clone, Copy, Debug)]
pub struct MarkSpec {
	/// Its name.
	pub name:          &'static str,
	/// Text typed at its end gets it.
	pub inclusive:     bool,
	/// The marks it cannot coexist with (space-separated names, `"_"` for
	/// all, `""` for none); `None` is itself only (adding it again replaces
	/// it).
	pub excludes:      Option<&'static str>,
	/// Code: its text is not escaped or input-ruled.
	pub code:          bool,
	/// The caret can step out of it at its end (→ at a mark's end leaves
	/// it).
	pub exitable:      bool,
	/// Kept on the new block when a block splits at text carrying it.
	pub keep_on_split: bool,
}

impl MarkSpec {
	/// A mark with the defaults.
	const fn new(name: &'static str) -> Self {
		Self {
			name,
			inclusive: true,
			excludes: None,
			code: false,
			exitable: false,
			keep_on_split: true,
		}
	}
}

/// The specs, indexed by [`MarkType`].
const MARKS: [MarkSpec; MARK_TYPES] = [
	MarkSpec { inclusive: false, exitable: true, keep_on_split: false, ..MarkSpec::new("link") },
	MarkSpec::new("strong"),
	MarkSpec::new("em"),
	MarkSpec::new("strike"),
	MarkSpec {
		excludes: Some("code html math"),
		code: true,
		exitable: true,
		..MarkSpec::new("code")
	},
	MarkSpec {
		inclusive: false,
		excludes: Some("code html math"),
		code: true,
		exitable: true,
		keep_on_split: false,
		..MarkSpec::new("html")
	},
	MarkSpec {
		inclusive: true,
		excludes: Some("code html math"),
		code: true,
		exitable: true,
		keep_on_split: true,
		..MarkSpec::new("math")
	},
];

impl MarkType {
	/// Every mark type, in rank order.
	pub const ALL: [Self; 7] =
		[Self::Link, Self::Strong, Self::Em, Self::Strike, Self::Code, Self::Html, Self::Math];

	/// Its spec.
	pub const fn spec(self) -> &'static MarkSpec {
		&MARKS[self as usize]
	}

	/// Its name.
	pub const fn name(self) -> &'static str {
		self.spec().name
	}

	/// The type named `name`.
	pub fn named(name: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|t| t.name() == name)
	}

	/// Its rank: marks sort by it within a set.
	pub const fn rank(self) -> u8 {
		self as u8
	}

	/// Its bit in a mark mask.
	pub(crate) const fn bit(self) -> u8 {
		1 << self as u8
	}

	/// Whether it excludes `other` (adding it removes `other`).
	pub fn excludes(self, other: Self) -> bool {
		schema().excluded[self as usize] & other.bit() != 0
	}
}

/// The compiled schema: content automata and mark tables.
pub struct Schema {
	/// Every automaton state; state 0 is the empty match (a leaf's).
	pub(crate) states: Vec<State>,
	/// Each node type's start state.
	starts:            [u16; NODE_TYPES],
	/// Whether each node type holds inline content.
	inline_content:    [bool; NODE_TYPES],
	/// The marks each node type's content may carry (mask of
	/// [`MarkType::bit`]).
	allowed_marks:     [u8; NODE_TYPES],
	/// The marks each mark type excludes (mask).
	excluded:          [u8; MARK_TYPES],
}

/// The schema, compiled on first use.
pub fn schema() -> &'static Schema {
	static SCHEMA: LazyLock<Schema> = LazyLock::new(Schema::compile);
	&SCHEMA
}

/// Every mark (mask).
const ALL_MARKS: u8 = (1 << MARK_TYPES) - 1;

impl Schema {
	/// Compiles the spec tables.
	fn compile() -> Self {
		let mut states = vec![State::empty()];
		let mut cache: Vec<(&str, u16)> = Vec::new();
		let mut starts = [0; NODE_TYPES];
		let mut inline_content = [false; NODE_TYPES];
		let mut allowed_marks = [0; NODE_TYPES];
		for t in NodeType::ALL {
			let expr = t.spec().content;
			let start = if let Some(&(_, m)) = cache.iter().find(|(e, _)| *e == expr) {
				m
			} else {
				let m = content::compile(expr, &mut states)
					.unwrap_or_else(|e| panic!("content expression {expr:?} of {}: {e}", t.name()));
				cache.push((expr, m));
				m
			};
			starts[t as usize] = start;
			let inline = states[usize::from(start)]
				.edges
				.first()
				.is_some_and(|e| e.0.is_inline());
			inline_content[t as usize] = inline;
			allowed_marks[t as usize] = match t.spec().marks {
				Some("_") => ALL_MARKS,
				Some(list) => mask_of(list),
				None if inline => ALL_MARKS,
				None => 0,
			};
		}
		let mut excluded = [0; MARK_TYPES];
		for m in MarkType::ALL {
			excluded[m as usize] = match m.spec().excludes {
				None => m.bit(),
				Some("_") => ALL_MARKS,
				Some(list) => mask_of(list),
			};
		}
		Self { states, starts, inline_content, allowed_marks, excluded }
	}
}

/// The mask of the space-separated mark names in `list`.
fn mask_of(list: &str) -> u8 {
	list
		.split(' ')
		.filter(|n| !n.is_empty())
		.map(|n| {
			MarkType::named(n)
				.unwrap_or_else(|| panic!("unknown mark type {n:?}"))
				.bit()
		})
		.fold(0, |a, b| a | b)
}
