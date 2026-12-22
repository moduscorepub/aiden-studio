//! The tree every format parses into ([`Tree`]): nodes in an arena, each
//! knowing the bytes it came from.

use std::{fmt, ops::Range};

use serde_json::{Map, Number, Value as Json};

use crate::Format;

/// A node of a [`Tree`]: an index into its arena, valid for that tree only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
	/// The root: the document's value.
	pub const ROOT: Self = Self(0);

	/// Its index in the arena (creation order: a parent before its
	/// children).
	pub const fn index(self) -> usize {
		self.0 as usize
	}
}

/// What a node holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
	/// A map: its children are the members, each with a [`Node::key`].
	Map,
	/// A list: its children are the items, without keys.
	List,
	/// A string, unescaped.
	Str(String),
	/// An integer that fits `i64` (hex, octal, binary and `_`-grouped
	/// literals included; the source keeps how it was written).
	Int(i64),
	/// A floating-point number (`inf` and `nan` included).
	Float(f64),
	/// A number no other variant holds exactly, as written (integers past
	/// `i64`, BSON Decimal128).
	Number(String),
	/// `true` or `false`.
	Bool(bool),
	/// `null`, YAML `~`, an empty YAML value, `MessagePack` nil.
	Null,
	/// A date, time or date-time: as written in text formats, RFC 3339 for
	/// binary ones.
	Date(String),
	/// Raw bytes (BSON binary, `MessagePack` bin, CBOR byte strings).
	Bytes(Vec<u8>),
	/// A value of a type the generic model lacks, shown as `tag` and `text`:
	/// a BSON `ObjectId`, regex or JavaScript code, a `MessagePack` extension, a
	/// CBOR tag, a YAML alias (`*base`) or custom tag (`!Ref x`).
	Other {
		/// The type's name (`ObjectId`, `ext 5`, `tag 32`, `alias`, `!Ref`).
		tag:  String,
		/// The value as text.
		text: String,
	},
}

impl Value {
	/// Whether it holds children (a map or a list).
	pub const fn is_container(&self) -> bool {
		matches!(self, Self::Map | Self::List)
	}
}

/// A map member's key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
	/// The key, unescaped (a TOML dotted key's last part; an INI section's
	/// name).
	pub name: String,
	/// Its bytes in the source, quotes included (empty at the position of an
	/// implicit TOML table's first mention).
	pub span: Range<usize>,
}

/// A comment, its marker excluded from the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
	/// The comment's text without its marker (`#`, `//`, `;`, `/* */`) and
	/// the space after it.
	pub text: String,
	/// Its bytes in the source, marker included, line break excluded.
	pub span: Range<usize>,
}

/// The comments attached to a node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comments {
	/// Whole-line comments directly above the entry (no blank line between
	/// them and it), top first.
	pub before: Vec<Comment>,
	/// A comment after the entry on its last line.
	pub after:  Option<Comment>,
}

/// A node: a value, its key when it is a map member, and where both are.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
	/// Its container (`None` for the root).
	pub parent:   Option<NodeId>,
	/// Its members or items, in source order.
	pub children: Vec<NodeId>,
	/// Its key when its parent is a map.
	pub key:      Option<Key>,
	/// What it holds.
	pub value:    Value,
	/// The value's bytes: a scalar's literal, a container's brackets or
	/// block (a TOML table: its header line to its last line; an implicit
	/// table: empty), a binary value's encoding.
	pub span:     Range<usize>,
	/// The whole entry: key, separator, value and a trailing comment, line
	/// break excluded. Equals `span` for list items without a trailing
	/// comment.
	pub entry:    Range<usize>,
	/// Its comments.
	pub comments: Comments,
	/// A container written on one line: a TOML inline table or array, a
	/// YAML flow collection, a JSON container whose brackets share a line.
	pub inline:   bool,
}

impl Node {
	/// A node holding `value` at `span` (entry and span alike, no key, no
	/// comments, not inline): parsers fill in the rest.
	pub fn new(value: Value, span: Range<usize>) -> Self {
		Self {
			parent: None,
			children: Vec::new(),
			key: None,
			value,
			entry: span.clone(),
			span,
			comments: Comments::default(),
			inline: false,
		}
	}

	/// Its key's name, if it is a map member.
	pub fn name(&self) -> Option<&str> {
		self.key.as_ref().map(|k| k.name.as_str())
	}
}

/// A step of a path from the root: a map member's key or a list item's
/// index.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Seg {
	/// A map member.
	Key(String),
	/// A list item.
	Index(usize),
}

impl Seg {
	/// A key step.
	pub fn key(name: impl Into<String>) -> Self {
		Self::Key(name.into())
	}
}

impl fmt::Display for Seg {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Key(k) => f.write_str(k),
			Self::Index(i) => write!(f, "{i}"),
		}
	}
}

/// A syntax error: where and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
	/// The bytes at fault (empty at the position where something was
	/// expected).
	pub span:    Range<usize>,
	/// What is wrong, in a sentence (`expected a value after =`).
	pub message: String,
}

/// A parsed document: its nodes, the root first.
#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
	/// The syntax it was read from.
	pub format: Format,
	/// Syntax errors; when any, the tree holds what could be read and edits
	/// are refused.
	pub errors: Vec<SyntaxError>,
	/// The root lists documents rather than being one: YAML with several
	/// documents, JSON Lines records.
	pub stream: bool,
	/// The arena, [`NodeId::ROOT`] first.
	nodes:      Vec<Node>,
}

impl Tree {
	/// A tree holding only `root`.
	pub fn new(format: Format, root: Node) -> Self {
		Self { format, errors: Vec::new(), stream: false, nodes: vec![Node { parent: None, ..root }] }
	}

	/// Appends `node` as `parent`'s last child; returns its id.
	///
	/// # Panics
	///
	/// When `parent` is not a node of this tree.
	pub fn add(&mut self, parent: NodeId, node: Node) -> NodeId {
		let id = NodeId(u32::try_from(self.nodes.len()).expect("fewer than 2³² nodes"));
		self.nodes.push(Node { parent: Some(parent), ..node });
		self.nodes[parent.index()].children.push(id);
		id
	}

	/// Node `id`.
	///
	/// # Panics
	///
	/// When `id` is not a node of this tree.
	pub fn node(&self, id: NodeId) -> &Node {
		&self.nodes[id.index()]
	}

	/// Node `id`, to change (parsers widening spans, attaching comments).
	///
	/// # Panics
	///
	/// When `id` is not a node of this tree.
	pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
		&mut self.nodes[id.index()]
	}

	/// Node `id`, if this tree has it.
	pub fn get(&self, id: NodeId) -> Option<&Node> {
		self.nodes.get(id.index())
	}

	/// The root node.
	pub fn root(&self) -> &Node {
		&self.nodes[0]
	}

	/// How many nodes it has (at least the root).
	pub const fn len(&self) -> usize {
		self.nodes.len()
	}

	/// Always false: a tree has its root.
	pub const fn is_empty(&self) -> bool {
		self.nodes.is_empty()
	}

	/// Every node id, the root first, parents before children.
	pub fn ids(&self) -> impl Iterator<Item = NodeId> + use<> {
		(0..self.nodes.len() as u32).map(NodeId)
	}

	/// Map `id`'s first member named `key`.
	pub fn child(&self, id: NodeId, key: &str) -> Option<NodeId> {
		self
			.node(id)
			.children
			.iter()
			.copied()
			.find(|&c| self.node(c).name() == Some(key))
	}

	/// The position of `child` among `parent`'s children, including after
	/// reordering.
	pub fn child_index(&self, parent: NodeId, child: NodeId) -> Option<usize> {
		let siblings = &self.node(parent).children;
		// Parsers normally allocate siblings in source order. A projected value
		// near the end of a large record stream need not scan all earlier
		// records.
		siblings
			.binary_search(&child)
			.ok()
			.or_else(|| siblings.iter().position(|&id| id == child))
	}

	/// The steps from the root to `id`.
	pub fn path(&self, id: NodeId) -> Vec<Seg> {
		let mut path = Vec::new();
		let mut at = id;
		while let Some(parent) = self.node(at).parent {
			let node = self.node(at);
			path.push(match &node.key {
				Some(key) => Seg::Key(key.name.clone()),
				None => Seg::Index(self.child_index(parent, at).unwrap_or_default()),
			});
			at = parent;
		}
		path.reverse();
		path
	}

	/// The node at `path` from the root (a key step takes the first member
	/// of that name).
	pub fn find(&self, path: &[Seg]) -> Option<NodeId> {
		path.iter().try_fold(NodeId::ROOT, |at, seg| match seg {
			Seg::Key(key) => self.child(at, key),
			Seg::Index(i) => self.node(at).children.get(*i).copied(),
		})
	}

	/// The deepest node whose entry holds byte `offset` (the root when no
	/// member does): where a caret in the source is.
	pub fn at(&self, offset: usize) -> NodeId {
		let mut at = NodeId::ROOT;
		'down: loop {
			for &child in &self.node(at).children {
				let entry = &self.node(child).entry;
				if entry.start <= offset && offset <= entry.end && !entry.is_empty() {
					at = child;
					continue 'down;
				}
			}
			return at;
		}
	}

	/// How many containers hold `id` (0 for the root).
	pub fn depth(&self, id: NodeId) -> usize {
		std::iter::successors(self.node(id).parent, |&p| self.node(p).parent).count()
	}

	/// `id`'s RFC 6901 JSON Pointer (`/server/port`; the empty string for the
	/// root).
	pub fn pointer(&self, id: NodeId) -> String {
		self.path(id).iter().fold(String::new(), |mut s, seg| {
			s.push('/');
			s.push_str(&seg.to_string().replace('~', "~0").replace('/', "~1"));
			s
		})
	}

	/// `id`'s value as JSON (schema validation, Copy as JSON): dates and
	/// other values become strings, bytes a base64 string, non-finite
	/// floats `null`; a repeated key keeps its last value.
	pub fn to_json(&self, id: NodeId) -> Json {
		let node = self.node(id);
		match &node.value {
			Value::Map => {
				let mut map = Map::new();
				for &c in &node.children {
					let key = self.node(c).name().unwrap_or_default().to_owned();
					map.insert(key, self.to_json(c));
				}
				Json::Object(map)
			},
			Value::List => Json::Array(node.children.iter().map(|&c| self.to_json(c)).collect()),
			Value::Str(s) | Value::Date(s) => Json::String(s.clone()),
			Value::Int(i) => Json::Number((*i).into()),
			Value::Float(f) => Number::from_f64(*f).map_or(Json::Null, Json::Number),
			Value::Number(s) => {
				serde_json::from_str::<Number>(s).map_or_else(|_| Json::String(s.clone()), Json::Number)
			},
			Value::Bool(b) => Json::Bool(*b),
			Value::Null => Json::Null,
			Value::Bytes(b) => Json::String(base64(b)),
			Value::Other { text, .. } => Json::String(text.clone()),
		}
	}
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
	const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
	for chunk in bytes.chunks(3) {
		let n = chunk
			.iter()
			.enumerate()
			.fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
		for i in 0..4 {
			if i <= chunk.len() {
				out.push(char::from(ABC[(n >> (18 - 6 * i) & 63) as usize]));
			} else {
				out.push('=');
			}
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	/// `{"a": {"b": [1, "x"]}}` built by hand, spans over that text.
	fn sample() -> (Tree, [NodeId; 4]) {
		let mut tree = Tree::new(Format::Json, Node::new(Value::Map, 0..23));
		let a = tree.add(NodeId::ROOT, Node {
			key: Some(Key { name: "a".into(), span: 1..4 }),
			entry: 1..22,
			..Node::new(Value::Map, 6..22)
		});
		let b = tree.add(a, Node {
			key: Some(Key { name: "b".into(), span: 7..10 }),
			entry: 7..21,
			..Node::new(Value::List, 12..21)
		});
		let one = tree.add(b, Node::new(Value::Int(1), 13..14));
		let x = tree.add(b, Node::new(Value::Str("x".into()), 16..19));
		(tree, [a, b, one, x])
	}

	#[test]
	fn paths_find_and_offsets_agree() {
		let (tree, [a, b, one, x]) = sample();
		assert_eq!(tree.path(x), vec![Seg::key("a"), Seg::key("b"), Seg::Index(1)]);
		assert_eq!(tree.find(&tree.path(x)), Some(x));
		assert_eq!(tree.find(&[Seg::key("a"), Seg::key("c")]), None);
		assert_eq!(tree.pointer(one), "/a/b/0");
		assert_eq!(tree.at(13), one);
		assert_eq!(tree.at(11), b);
		assert_eq!(tree.at(5), a);
		assert_eq!(tree.at(0), NodeId::ROOT);
		assert_eq!(tree.depth(x), 3);
	}

	#[test]
	fn json_view_of_values() {
		let (mut tree, [_, b, ..]) = sample();
		tree.add(b, Node::new(Value::Bytes(b"hi!?".to_vec()), 0..0));
		tree.add(b, Node::new(Value::Float(f64::NAN), 0..0));
		assert_eq!(
			tree.to_json(NodeId::ROOT),
			serde_json::json!({"a": {"b": [1, "x", "aGkhPw==", null]}})
		);
	}
}
