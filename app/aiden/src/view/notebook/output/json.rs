//! `application/json` outputs as a compact collapsible tree: one mono row
//! per value, keys `--t2`, strings, numbers, booleans and null tinted; the
//! first two levels open, a click on a container row folds or unfolds it,
//! and containers list [`PAGE`] children at a time.

use serde_json::Value;
use aiden_hash::{HashMap, HashSet};
use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, RetainedComponent, Tag, ui};

/// Children a container lists before a "more" row.
pub const PAGE: usize = 100;

/// Levels open by default.
const OPEN_LEVELS: usize = 2;

/// What one row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
	/// A container's first row: open (its children follow, then a
	/// [`Row::Close`]) or folded (one row with its size).
	Open {
		/// Depth (0 for the root).
		depth: usize,
		/// Its key or index in its parent.
		key:   Option<String>,
		/// Its path (JSON pointer).
		path:  String,
		/// Whether it is an array.
		array: bool,
		/// Its children.
		count: usize,
		/// Its children follow.
		open:  bool,
	},
	/// A container's closing bracket.
	Close {
		/// Depth of the container.
		depth: usize,
		/// Whether it is an array.
		array: bool,
	},
	/// A scalar.
	Leaf {
		/// Depth.
		depth: usize,
		/// Its key or index in its parent.
		key:   Option<String>,
		/// Its JSON text.
		text:  String,
		/// Its tint: `str`, `num`, `bool` or `null`.
		class: &'static str,
	},
	/// Children of an open container not listed yet.
	More {
		/// Depth of the children.
		depth:  usize,
		/// The container's path.
		path:   String,
		/// How many are not listed.
		hidden: usize,
	},
}

/// What the viewer remembers between renders.
#[derive(Default)]
struct State {
	/// Paths folded or unfolded against the default.
	flipped: HashSet<String>,
	/// Paths listing more than [`PAGE`] children.
	limits:  HashMap<String, usize>,
}

impl State {
	/// Whether the container at `path`, `depth` deep, is open.
	fn open(&self, path: &str, depth: usize) -> bool {
		(depth < OPEN_LEVELS) != self.flipped.contains(path)
	}

	/// How many children the container at `path` lists.
	fn limit(&self, path: &str) -> usize {
		self.limits.get(path).copied().unwrap_or(PAGE)
	}
}

/// The rows of `value` with containers open as `open(path, depth)` says,
/// listing `limit(path)` children each.
pub fn flatten(
	value: &Value,
	open: &dyn Fn(&str, usize) -> bool,
	limit: &dyn Fn(&str) -> usize,
) -> Vec<Row> {
	let mut rows = Vec::new();
	walk(value, None, String::new(), 0, open, limit, &mut rows);
	rows
}

/// Appends the rows of `value` (at `path`, `depth` deep, under `key`).
fn walk(
	value: &Value,
	key: Option<String>,
	path: String,
	depth: usize,
	open: &dyn Fn(&str, usize) -> bool,
	limit: &dyn Fn(&str) -> usize,
	rows: &mut Vec<Row>,
) {
	let (array, count) = match value {
		Value::Array(a) => (true, a.len()),
		Value::Object(o) => (false, o.len()),
		_ => {
			let (text, class) = match value {
				Value::String(_) => (value.to_string(), "str"),
				Value::Number(n) => (n.to_string(), "num"),
				Value::Bool(b) => (b.to_string(), "bool"),
				_ => (String::from("null"), "null"),
			};
			rows.push(Row::Leaf { depth, key, text, class });
			return;
		},
	};
	let is_open = count > 0 && open(&path, depth);
	rows.push(Row::Open { depth, key, path: path.clone(), array, count, open: is_open });
	if !is_open {
		return;
	}
	let shown = limit(&path).min(count);
	let child = |k: &str| format!("{path}/{}", k.replace('~', "~0").replace('/', "~1"));
	match value {
		Value::Array(items) => {
			for (i, item) in items.iter().take(shown).enumerate() {
				let k = i.to_string();
				walk(item, Some(k.clone()), child(&k), depth + 1, open, limit, rows);
			}
		},
		Value::Object(map) => {
			for (k, item) in map.iter().take(shown) {
				walk(item, Some(k.clone()), child(k), depth + 1, open, limit, rows);
			}
		},
		_ => {},
	}
	if shown < count {
		rows.push(Row::More { depth: depth + 1, path, hidden: count - shown });
	}
	rows.push(Row::Close { depth, array });
}

/// Action emitted when a JSON container or "more" row is clicked.
#[derive(Clone)]
enum JsonAction {
	Noop,
	Toggle(String),
	More(String),
}

/// Retained state for a mounted JSON output tree.
struct JsonState {
	value: Value,
	tree:  State,
}

/// Retained JSON output tree component.
struct JsonOutput;

impl RetainedComponent for JsonOutput {
	type Action = JsonAction;
	type Props<'a> = Value;
	type State = JsonState;

	fn mount(doc: &mut Document, parent: NodeId, value: Value) -> (NodeId, JsonState) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "nbo-json");
		doc.set_attr(root, "role", "tree");
		doc.append(parent, root);
		(root, JsonState { value, tree: State::default() })
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut JsonState, value: Value) {
		state.value = value;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut JsonState) {
		let rows = flatten(&state.value, &|p, d| state.tree.open(p, d), &|p| state.tree.limit(p));
		ui!(patch doc, root =>
			<div class="nbo-json" role="tree">
				for (i, row) in rows.into_iter().enumerate(), key = i {
					<div class="nbo-jrow"
						class:box={matches!(row, Row::Open { .. })}
						class:open={matches!(row, Row::Open { open: true, .. })}
						class:more={matches!(row, Row::More { .. })}
						role={matches!(row, Row::Open { .. }).then_some("treeitem")}
						aria-expanded={match &row {
							Row::Open { open, .. } => Some(if *open { "true" } else { "false" }),
							_ => None,
						}}
						style:--d={row_depth(&row)}
						on:click={row_action(&row)}>
						match row {
							Row::Open { key, array, count, open, .. } => {
								<span class="car" aria-hidden="true"/>
								if let Some(key) = key {
									<span class="k">{key}</span>
									<span class="c">":"</span>
								}
								if open {
									<span class="p">{if array { "[" } else { "{" }}</span>
								} else {
									<span class="p">{closed_bracket(array, count)}</span>
									<span class="m">{closed_count(array, count)}</span>
								}
							},
							Row::Close { array, .. } => {
								<span class="p">{if array { "]" } else { "}" }}</span>
							},
							Row::Leaf { key, text, class, .. } => {
								if let Some(key) = key {
									<span class="k">{key}</span>
									<span class="c">":"</span>
								}
								<span class={class}>{text}</span>
							},
							Row::More { hidden, .. } => {
								<span class="m">{format!("{} more…", hidden.min(PAGE))}</span>
								if hidden > PAGE {
									<span class="m">
										{tr!("blocks.notebook.of_hidden", hidden = aiden_i18n::Arg::display(&hidden))}
									</span>
								}
							},
						}
					</div>
				}
			</div>
		);
	}

	fn action(
		_doc: &mut Document,
		_root: NodeId,
		state: &mut JsonState,
		action: &JsonAction,
	) -> bool {
		match action {
			JsonAction::Noop => return false,
			JsonAction::Toggle(path) => {
				if !state.tree.flipped.remove(path) {
					state.tree.flipped.insert(path.clone());
				}
			},
			JsonAction::More(path) => {
				let next = state.tree.limit(path) + PAGE;
				state.tree.limits.insert(path.clone(), next);
			},
		}
		true
	}
}

/// Mounts the tree of `value` under `parent`; returns its root.
pub fn mount(doc: &mut Document, parent: NodeId, value: Value) -> NodeId {
	doc.mount_component::<JsonOutput>(parent, value)
}

fn row_depth(row: &Row) -> usize {
	match *row {
		Row::Open { depth, .. }
		| Row::Close { depth, .. }
		| Row::Leaf { depth, .. }
		| Row::More { depth, .. } => depth,
	}
}

fn row_action(row: &Row) -> JsonAction {
	match row {
		Row::Open { path, .. } => JsonAction::Toggle(path.clone()),
		Row::More { path, .. } => JsonAction::More(path.clone()),
		Row::Close { .. } | Row::Leaf { .. } => JsonAction::Noop,
	}
}

fn closed_bracket(array: bool, count: usize) -> &'static str {
	match (array, count > 0) {
		(true, true) => "[…]",
		(true, false) => "[]",
		(false, true) => "{…}",
		(false, false) => "{}",
	}
}

fn closed_count(array: bool, count: usize) -> String {
	let noun = match (array, count) {
		(true, 1) => "item",
		(true, _) => "items",
		(false, 1) => "key",
		(false, _) => "keys",
	};
	tr!("blocks.notebook.count_noun", count = count, noun = aiden_i18n::Arg::display(&noun))
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	fn rows(value: &Value, flipped: &[&str]) -> Vec<Row> {
		let state = State {
			flipped: flipped.iter().map(|s| (*s).to_owned()).collect(),
			limits:  HashMap::default(),
		};
		flatten(value, &|p, d| state.open(p, d), &|p| state.limit(p))
	}

	#[test]
	fn first_two_levels_open() {
		let v = json!({"a": {"b": {"c": 1}}, "n": null});
		let r = rows(&v, &[]);
		assert!(matches!(&r[0], Row::Open { depth: 0, open: true, count: 2, .. }));
		assert!(matches!(&r[1], Row::Open { depth: 1, open: true, key: Some(k), .. } if k == "a"));
		assert!(
			matches!(&r[2], Row::Open { depth: 2, open: false, count: 1, path, .. } if path == "/a/b")
		);
		assert!(matches!(&r[3], Row::Close { depth: 1, array: false }));
		assert!(matches!(&r[4], Row::Leaf { class: "null", .. }));
		assert!(matches!(&r[5], Row::Close { depth: 0, .. }));
		assert_eq!(r.len(), 6);
	}

	#[test]
	fn flipping_folds_and_unfolds() {
		let v = json!({"a": {"b": {"c": "x"}}});
		assert_eq!(rows(&v, &[""]).len(), 1);
		let deep = rows(&v, &["/a/b"]);
		assert!(
			deep
				.iter()
				.any(|r| matches!(r, Row::Leaf { text, class: "str", .. } if text == "\"x\""))
		);
	}

	#[test]
	fn pointer_paths_escape_and_pages_cap() {
		let v = json!({"a/b": [0, 1]});
		let r = rows(&v, &["/a~1b"]);
		assert!(matches!(&r[1], Row::Open { path, open: false, .. } if path == "/a~1b"));
		let long = Value::Array((0..250).map(Value::from).collect());
		let r = rows(&long, &[]);
		assert_eq!(r.iter().filter(|r| matches!(r, Row::Leaf { .. })).count(), PAGE);
		assert!(matches!(&r[r.len() - 2], Row::More { hidden: 150, .. }));
		let empty = rows(&json!([]), &[]);
		assert!(matches!(&empty[..], [Row::Open { open: false, count: 0, .. }]));
	}
}
