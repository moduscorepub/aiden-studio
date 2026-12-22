//! Styles: the agent side of the Elements sidebar's Styles and Computed
//! panes.
//!
//! For the selected element (only while one of the panes shows) the agent
//! publishes [`Document::cascade`] as Chrome lays it out: `element.style`,
//! the matched rules highest priority first (pseudo-elements' after), and
//! "Inherited from …" sections, each declaration as authored in its sheet's
//! source with its cascade [`Status`]; the values animations currently
//! override; every computed longhand with the declarations that set it;
//! and the box model.
//!
//! Edits rewrite the sheet's source text at the rule ([`source`]) and swap
//! the sheet through [`Cx::replace_sheet`] (the Changes drawer and Sources
//! see them); `element.style` edits replace the element's inline style.
//! Disabling a declaration comments it out, as Chrome does. User-agent
//! rules are read-only. `+` adds a rule for the element to
//! [`INSPECTOR_SHEET`].
//!
//! A rule whose declarations are all disabled (or a new empty one) files
//! nothing in the engine, so the agent keeps showing it from its source
//! text until it has declarations again ([`Ghost`]).

pub mod source;
pub mod view;

use std::borrow::Cow;

use aiden_hash::HashMap;
use aiden_math::{Insets, Size};
use aiden_ui::{
	Cascade, DeclStatus, Document, NodeId, TracedDeclaration, TracedRule,
	css::{self, DeclValue, Keyword, MediaQuery, Property, PseudoElement, Value},
};

use crate::{
	agent::{Cx, Level},
	link::SideTab,
	node::describe,
};

/// The sheet `+` adds rules to.
pub const INSPECTOR_SHEET: &str = "inspector.css";

/// Ms between republishes while the document keeps changing.
const REFRESH_MS: f64 = 100.0;
/// Ms between updates of the animated values (20 Hz).
const ANIMATING_MS: f64 = 50.0;

/// A block of declarations edits address.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BlockRef {
	/// An element's inline style (`element.style`).
	Inline(NodeId),
	/// An author rule: its sheet and where it starts in the sheet's source.
	Rule {
		/// The sheet's name.
		sheet:  String,
		/// 1-based line.
		line:   u32,
		/// 1-based column (UTF-16 units).
		column: u32,
	},
}

/// What a declaration does for the element.
#[derive(
	Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Status {
	/// It gives the element (some of) its values.
	#[default]
	Applied,
	/// Declarations with higher priority (or nearer the element) win.
	Overridden,
	/// In an inherited section: the property does not inherit.
	NotInherited,
	/// The engine rejected it (unknown property, invalid value).
	Invalid,
	/// Commented out.
	Disabled,
}

impl Status {
	/// The status of a traced declaration.
	const fn of(status: DeclStatus) -> Self {
		match status {
			DeclStatus::Applied => Self::Applied,
			DeclStatus::Overridden => Self::Overridden,
			DeclStatus::NotInherited => Self::NotInherited,
		}
	}

	/// The status of an authored declaration the engine expanded to
	/// `parts`.
	fn combined(parts: &[TracedDeclaration]) -> Self {
		if parts.is_empty() {
			Self::Invalid
		} else if parts.iter().any(|d| d.status == DeclStatus::Applied) {
			Self::Applied
		} else if parts.iter().all(|d| d.status == DeclStatus::NotInherited) {
			Self::NotInherited
		} else {
			Self::Overridden
		}
	}
}

/// A longhand a shorthand expanded to, or an animated value.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Longhand {
	/// Property name.
	pub name:   String,
	/// Value text.
	pub value:  String,
	/// What it does.
	pub status: Status,
}

/// One declaration as authored.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decl {
	/// Property name (custom properties with `--`).
	pub name:      String,
	/// Value text, without `!important`.
	pub value:     String,
	/// `!important`.
	pub important: bool,
	/// Not commented out.
	pub enabled:   bool,
	/// What it does.
	pub status:    Status,
	/// A shorthand's longhands (Chrome's ▸).
	pub longhands: Vec<Longhand>,
}

/// What kind of block a [`Section`] shows.
#[derive(
	Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum SectionKind {
	/// `element.style`.
	#[default]
	Inline,
	/// SVG presentation attributes.
	Hints,
	/// A style rule.
	Rule,
}

/// One block of the Styles pane.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Section {
	/// What it is.
	pub kind:        SectionKind,
	/// Where edits go (`None`: read-only).
	pub block:       Option<BlockRef>,
	/// The pseudo-element its rule styles.
	pub pseudo:      Option<PseudoElement>,
	/// The ancestor it is inherited from, with its label (`div.card`).
	pub inherited:   Option<(NodeId, String)>,
	/// Selector list: each selector's text and whether it matches.
	pub selectors:   Vec<(String, bool)>,
	/// The enclosing `@media` text.
	pub media:       Option<String>,
	/// Sheet name (empty for `element.style`).
	pub sheet:       String,
	/// 1-based source line of the rule.
	pub line:        u32,
	/// Its column.
	pub column:      u32,
	/// From the user-agent sheet.
	pub user_agent:  bool,
	/// Specificity `(ids, classes, types)`.
	pub specificity: (u32, u32, u32),
	/// Declarations in source order.
	pub decls:       Vec<Decl>,
}

/// One declaration the Computed pane's ▸ lists for a property.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TraceLine {
	/// The declared value.
	pub value:   String,
	/// `element.style`, or the rule's matched selector.
	pub label:   String,
	/// Sheet name (empty: no source link).
	pub sheet:   String,
	/// Line of the rule.
	pub line:    u32,
	/// Column of the rule.
	pub column:  u32,
	/// It gives the element its value.
	pub applied: bool,
	/// Inherited from this ancestor.
	pub from:    Option<String>,
}

/// One computed longhand.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Computed {
	/// The longhand.
	pub property: Cow<'static, str>,
	/// Its computed value's text.
	pub value:    String,
	/// An animation overrides it now.
	pub animated: bool,
	/// Some declaration (own or inherited) sets it: shown without "Show
	/// all".
	pub declared: bool,
	/// The declarations that set it, highest priority first.
	pub trace:    Vec<TraceLine>,
}

/// The box model in CSS px: `[top, right, bottom, left]` per ring.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BoxModel {
	/// `position` and its offsets (`top`, `right`, `bottom`, `left`) when
	/// not `static`.
	pub position: Option<(String, [String; 4])>,
	/// Margin widths.
	pub margin:   Insets,
	/// Border widths.
	pub border:   Insets,
	/// Padding widths.
	pub padding:  Insets,
	/// Content width and height.
	pub content:  Size,
}

/// What the Styles and Computed panes show.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:     u64,
	/// The element shown.
	pub node:        Option<NodeId>,
	/// Its label (`div#app.shell`).
	pub label:       String,
	/// Classes for `.cls`: the element's and those unchecked since it was
	/// selected, with whether it has them.
	pub classes:     Vec<(String, bool)>,
	/// `element.style`, the matched rules and the inherited sections.
	pub sections:    Vec<Section>,
	/// The values animations override now.
	pub animating:   Vec<Longhand>,
	/// Every computed longhand (while Computed shows).
	pub computed:    Vec<Computed>,
	/// The box model (while Computed shows).
	pub boxes:       Option<BoxModel>,
	/// Custom properties in scope, for name completion.
	pub vars:        Vec<String>,
	/// Additional longhands registered by the inspected app (not necessarily
	/// registered in the inspector process), for property name completion.
	pub registered:  Vec<Cow<'static, str>>,
	/// Bumped when `+` made a rule: the pane opens a declaration editor in
	/// [`Model::fresh_block`].
	pub fresh:       u64,
	/// The rule `+` made.
	pub fresh_block: Option<BlockRef>,
}

/// What the Styles and Computed panes ask of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Sets declaration `index` of `block` to `text` (`name: value` with
	/// an optional ` !important`), enabling it; empty text removes it.
	Set {
		/// The block.
		block: BlockRef,
		/// The declaration's index among the section's.
		index: usize,
		/// The new declaration.
		text:  String,
	},
	/// Adds declaration `text` before `index` (the count: after the last).
	Add {
		/// The block.
		block: BlockRef,
		/// Where.
		index: usize,
		/// The declaration.
		text:  String,
	},
	/// Comments declaration `index` out, or back in.
	Toggle {
		/// The block.
		block: BlockRef,
		/// The declaration.
		index: usize,
		/// Enable it.
		on:    bool,
	},
	/// Rewrites a rule's selector.
	Selector {
		/// The rule.
		block: BlockRef,
		/// The new selector list.
		text:  String,
	},
	/// Adds a rule for the shown element (`#id`, `.classes` or its tag) to
	/// [`INSPECTOR_SHEET`].
	NewRule,
}

/// A rule that files nothing in the engine (every declaration disabled, or
/// none yet) but still shows: found by its place in its sheet's source.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
	/// Sheet name.
	sheet:       String,
	/// Byte offset of its run in the sheet's source.
	offset:      usize,
	/// Its selector list (resolved), for matching.
	selectors:   String,
	/// Its `@media`.
	media:       Option<MediaQuery>,
	/// Its specificity.
	specificity: (u32, u32, u32),
}

/// What a shown rule section was built from, for ghosting it.
#[derive(Clone, Debug)]
struct RuleInfo {
	/// Resolved selector list.
	selectors:   String,
	/// `@media`.
	media:       Option<MediaQuery>,
	/// Specificity.
	specificity: (u32, u32, u32),
}

/// The sections last built and what they were built from.
#[derive(Debug)]
struct Cache {
	/// The element.
	node:     NodeId,
	/// [`crate::edits::Edits::version`] then.
	edits:    u64,
	/// Its cascade then.
	cascade:  Cascade,
	/// The sections.
	sections: Vec<Section>,
}

/// The agent's Styles state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// The sections last built.
	cache:     Option<Cache>,
	/// The element last published.
	node:      Option<NodeId>,
	/// The panes last published for (Styles, Computed).
	shown:     Option<(bool, bool)>,
	/// A request changed something: republish at once.
	dirty:     bool,
	/// The document changed since the last republish.
	pending:   bool,
	/// When the last full republish ran.
	last:      f64,
	/// When the animated values last updated.
	last_anim: f64,
	/// `.cls` classes seen on the element since it was selected.
	classes:   Vec<String>,
	/// Disabled `element.style` declarations per element.
	inline:    HashMap<NodeId, Vec<String>>,
	/// Rules shown from source alone.
	ghosts:    Vec<Ghost>,
	/// Rules last shown, for ghosting one an edit empties.
	rules:     HashMap<BlockRef, RuleInfo>,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	state.dirty = true;
	match request {
		Request::Set { block: BlockRef::Inline(node), index, text } => {
			edit_inline(state, cx, node, |list| {
				let text = text.trim().trim_end_matches(';').trim_end();
				if index < list.len() {
					if text.is_empty() {
						list.remove(index);
					} else {
						list[index] = (text.to_owned(), true);
					}
				}
			});
		},
		Request::Add { block: BlockRef::Inline(node), index, text } => {
			edit_inline(state, cx, node, |list| {
				let text = text.trim().trim_end_matches(';').trim_end();
				if !text.is_empty() {
					list.insert(index.min(list.len()), (text.to_owned(), true));
				}
			});
		},
		Request::Toggle { block: BlockRef::Inline(node), index, on } => {
			edit_inline(state, cx, node, |list| {
				if let Some(entry) = list.get_mut(index) {
					entry.1 = on;
				}
			});
		},
		Request::Selector { block: BlockRef::Inline(_), .. } => {},
		Request::Set { block: BlockRef::Rule { sheet, line, column }, index, text } => {
			edit_rule(state, cx, &sheet, line, column, |run, src| run.replace(src, index, &text));
		},
		Request::Add { block: BlockRef::Rule { sheet, line, column }, index, text } => {
			edit_rule(state, cx, &sheet, line, column, |run, src| run.insert(src, index, &text));
		},
		Request::Toggle { block: BlockRef::Rule { sheet, line, column }, index, on } => {
			edit_rule(state, cx, &sheet, line, column, |run, src| run.toggle(src, index, on));
		},
		Request::Selector { block: BlockRef::Rule { sheet, line, column }, text } => {
			if css::parse_selectors(&text).is_err() && !text.contains('&') {
				cx.log(
					Level::Warn,
					sheet.clone(),
					aiden_i18n::tr!("inspect.styles.invalid_selector", selector = &text),
				);
				return;
			}
			edit_rule(state, cx, &sheet, line, column, |run, _| run.selector(&text));
			// The rule's selectors changed: a ghost of it matches by the new ones.
			if let Ok(list) = css::parse_selectors(&text) {
				let source = sheet_source(cx.doc(), &sheet).unwrap_or_default();
				if let Some(at) = source::offset(&source, line, column)
					&& let Some(ghost) = state
						.ghosts
						.iter_mut()
						.find(|g| g.sheet == sheet && g.offset == at)
				{
					ghost.selectors.clone_from(&text);
					ghost.specificity = list
						.iter()
						.map(|s| unpack(s.specificity))
						.max()
						.unwrap_or_default();
				}
			}
		},
		Request::NewRule => new_rule(state, cx, model),
	}
}

/// Brings `model` up to date.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let styles = cx.view.side_shows(SideTab::Styles);
	let computed = cx.view.side_shows(SideTab::Computed);
	if !styles && !computed {
		state.shown = None;
		return;
	}
	let node = cx.selected().map(|n| element_of(cx.doc(), n));
	let shown = Some((styles, computed));
	let at_once = state.dirty || node != state.node || state.shown != shown;
	if !at_once {
		if !cx.changed && !state.pending {
			return;
		}
		if let Some(node) = node
			&& !cx.doc().node(node).anim().overlay().is_empty()
			&& cx.due(&mut state.last_anim, ANIMATING_MS)
		{
			animate(cx, model, node, computed);
		}
		if !cx.due(&mut state.last, REFRESH_MS) {
			state.pending = true;
			return;
		}
	}
	state.pending = false;
	state.last = cx.now;
	state.last_anim = cx.now;
	if node != state.node {
		state.classes.clear();
	}
	state.node = node;
	state.shown = shown;
	let Some(node) = node else {
		if model.node.is_some() || !model.sections.is_empty() {
			let (fresh, fresh_block) = (model.fresh, model.fresh_block.take());
			*model = Model { version: model.version, fresh, fresh_block, ..Model::default() };
			cx.bump(&mut model.version);
		}
		return;
	};
	let edits = cx.core.edits.version;
	let rebuild = std::mem::take(&mut state.dirty);
	let built = build(state, cx.doc(), node, computed, rebuild, edits);
	let registered = &Property::all_longhands()[Property::BUILTIN_LONGHANDS.len()..];
	let changed = model.registered.len() != registered.len()
		|| model.node != Some(node)
		|| model.label != built.label
		|| model.classes != built.classes
		|| model.sections != built.sections
		|| model.animating != built.animating
		|| model.computed != built.computed
		|| model.boxes != built.boxes
		|| model.vars != built.vars;
	if changed {
		model.node = Some(node);
		model.label = built.label;
		model.classes = built.classes;
		model.sections = built.sections;
		model.animating = built.animating;
		model.computed = built.computed;
		model.boxes = built.boxes;
		model.vars = built.vars;
		model.registered.extend(
			registered[model.registered.len()..]
				.iter()
				.map(|p| Cow::Borrowed(p.name())),
		);
		cx.bump(&mut model.version);
	}
}

/// Undoes what the domain changed in the inspected document: nothing (its
/// edits are the user's and stay, like Chrome's).
pub(crate) fn detach(state: &mut State, _cx: &mut Cx<'_>) {
	state.ghosts.clear();
	state.inline.clear();
}

/// The element a selected node stands for: a text node's parent.
fn element_of(doc: &Document, node: NodeId) -> NodeId {
	if doc.node(node).is_text() {
		doc.parent(node).unwrap_or(node)
	} else {
		node
	}
}

/// Unpacks a packed selector specificity.
const fn unpack(packed: u32) -> (u32, u32, u32) {
	(packed >> 20, (packed >> 10) & 1023, packed & 1023)
}

/// The source of author sheet `name`.
fn sheet_source(doc: &Document, name: &str) -> Option<String> {
	doc.sheets()
		.into_iter()
		.find(|s| s.name == name && !s.user_agent)
		.map(|s| s.source.to_owned())
}

/// The text of a declaration's value as the engine holds it.
fn value_text(d: &css::Declaration) -> String {
	match &d.value {
		DeclValue::Value(v) => v.css(d.property).to_string(),
		DeclValue::Bound(binding) => binding.to_string(),
		DeclValue::Unresolved(raw) | DeclValue::Custom { value: raw, .. } => raw.to_string(),
	}
}

/// Rewrites the run of the rule at `line`/`column` of sheet `name` with
/// the splice `edit` makes, ghosting the rule when it ends up with no
/// enabled declaration.
fn edit_rule(
	state: &mut State,
	cx: &mut Cx<'_>,
	name: &str,
	line: u32,
	column: u32,
	edit: impl FnOnce(&source::Run, &str) -> Option<source::Splice>,
) {
	let Some(text) = sheet_source(cx.doc(), name) else {
		cx.log(Level::Warn, name, aiden_i18n::tr!("inspect.styles.the_sheet_is_gone"));
		return;
	};
	let Some(run) = source::offset(&text, line, column).and_then(|at| source::run(&text, at)) else {
		cx.log(
			Level::Warn,
			name,
			aiden_i18n::tr!(
				"inspect.styles.no_rule_at",
				line = line.to_string(),
				column = column.to_string()
			),
		);
		return;
	};
	let Some(splice) = edit(&run, &text) else {
		return;
	};
	let start = run.prelude.as_ref().map_or(run.start, |p| p.start);
	let new = splice.apply(&text);
	for ghost in state.ghosts.iter_mut().filter(|g| g.sheet == name) {
		ghost.offset = splice.shift(ghost.offset);
	}
	let start = splice.shift(start);
	let emptied = source::run(&new, start).is_some_and(|r| r.decls.iter().all(|d| !d.enabled));
	let block = BlockRef::Rule { sheet: name.to_owned(), line, column };
	if emptied
		&& !state
			.ghosts
			.iter()
			.any(|g| g.sheet == name && g.offset == start)
		&& let Some(info) = state.rules.get(&block)
	{
		state.ghosts.push(Ghost {
			sheet:       name.to_owned(),
			offset:      start,
			selectors:   info.selectors.clone(),
			media:       info.media,
			specificity: info.specificity,
		});
	}
	cx.replace_sheet(name, &new);
}

/// Applies `edit` to element `node`'s inline declarations (`(text,
/// enabled)`, as the Styles pane lists them) and sets the result.
fn edit_inline(
	state: &mut State,
	cx: &mut Cx<'_>,
	node: NodeId,
	edit: impl FnOnce(&mut Vec<(String, bool)>),
) {
	let doc = cx.doc();
	if !doc.contains(node) || doc.node(node).is_text() {
		return;
	}
	let mut list: Vec<(String, bool)> = doc
		.cascade(node)
		.inline
		.iter()
		.map(|d| (d.declaration.to_string(), true))
		.collect();
	let disabled = state.inline.remove(&node).unwrap_or_default();
	list.extend(disabled.into_iter().map(|text| (text, false)));
	edit(&mut list);
	let text = list
		.iter()
		.filter(|(_, on)| *on)
		.map(|(t, _)| t.as_str())
		.collect::<Vec<_>>()
		.join("; ");
	let mut errors = Vec::new();
	let declarations = css::parse_inline(&text, Some(&mut errors));
	cx.doc().set_style(node, declarations);
	for e in errors {
		cx.log(Level::Warn, "element.style", e.message);
	}
	let off: Vec<String> = list
		.into_iter()
		.filter(|(_, on)| !on)
		.map(|(t, _)| t)
		.collect();
	if !off.is_empty() {
		state.inline.insert(node, off);
	}
}

/// Adds a rule for the shown element to [`INSPECTOR_SHEET`] and ghosts it
/// until it has declarations.
fn new_rule(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let Some(node) = cx.selected().map(|n| element_of(cx.doc(), n)) else {
		return;
	};
	let doc = cx.doc();
	let n = doc.node(node);
	let Some(tag) = n.tag() else { return };
	let selector = match doc.attr(node, "id").and_then(|v| v.text()) {
		Some(id) if is_ident(&id) => format!("#{id}"),
		_ if !n.classes.is_empty() => {
			let mut out = String::new();
			for class in &n.classes {
				out.push('.');
				out.push_str(&class.text());
			}
			out
		},
		_ => tag.name().to_owned(),
	};
	let mut text = sheet_source(doc, INSPECTOR_SHEET).unwrap_or_default();
	if !text.is_empty() && !text.ends_with('\n') {
		text.push('\n');
	}
	let offset = text.len();
	text.push_str(&selector);
	text.push_str(" {\n}\n");
	let specificity = css::parse_selectors(&selector)
		.ok()
		.and_then(|list| list.iter().map(|s| unpack(s.specificity)).max())
		.unwrap_or_default();
	state.ghosts.push(Ghost {
		sheet: INSPECTOR_SHEET.to_owned(),
		offset,
		selectors: selector,
		media: None,
		specificity,
	});
	cx.replace_sheet(INSPECTOR_SHEET, &text);
	let (line, column) = source::position(&text, offset);
	model.fresh += 1;
	model.fresh_block = Some(BlockRef::Rule { sheet: INSPECTOR_SHEET.to_owned(), line, column });
}

/// Whether `text` is a plain CSS identifier (safe after `#`).
fn is_ident(text: &str) -> bool {
	text
		.chars()
		.next()
		.is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
		&& text
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Updates the animated values (and computed values of animated
/// longhands) between full republishes.
fn animate(cx: &mut Cx<'_>, model: &mut Model, node: NodeId, computed: bool) {
	let doc = cx.doc();
	let n = doc.node(node);
	let animating = animated(doc, node);
	let mut changed = model.animating != animating;
	if computed {
		// computed_list follows the engine's longhand id order. Touch only
		// animated longhands; the front needs their names, not local ids.
		for &(p, _) in n.anim().overlay() {
			if let Some(row) = model.computed.get_mut(p.index()) {
				let value = n.style().computed.get(p).css(p).to_string();
				if row.value != value {
					row.value = value;
					changed = true;
				}
			}
		}
	}
	if changed {
		model.animating = animating;
		cx.bump(&mut model.version);
	}
}

/// The values animations override on `node` now.
fn animated(doc: &Document, node: NodeId) -> Vec<Longhand> {
	doc.node(node)
		.anim()
		.overlay()
		.iter()
		.map(|(p, v)| Longhand {
			name:   p.name().to_owned(),
			value:  v.css(*p).to_string(),
			status: Status::Applied,
		})
		.collect()
}

/// A freshly built model.
struct Built {
	label:     String,
	classes:   Vec<(String, bool)>,
	sections:  Vec<Section>,
	animating: Vec<Longhand>,
	computed:  Vec<Computed>,
	boxes:     Option<BoxModel>,
	vars:      Vec<String>,
}

/// Builds what the panes show for element `node`; the sections are rebuilt
/// only when `rebuild` (a request changed something) or the cascade or the
/// devtools' sheet edits (`edits`) changed since the last build.
fn build(
	state: &mut State,
	doc: &Document,
	node: NodeId,
	computed: bool,
	rebuild: bool,
	edits: u64,
) -> Built {
	let n = doc.node(node);
	for class in &n.classes {
		let class = class.text();
		if !state.classes.iter().any(|c| **c == *class) {
			state.classes.push(class.to_string());
		}
	}
	let classes = state
		.classes
		.iter()
		.map(|c| (c.clone(), n.classes.iter().any(|k| *k.text() == **c)))
		.collect();
	let cascade = doc.cascade(node);
	let sections = match state.cache.take() {
		Some(cache)
			if !rebuild && cache.node == node && cache.edits == edits && cache.cascade == cascade =>
		{
			let sections = cache.sections.clone();
			state.cache = Some(cache);
			sections
		},
		_ => {
			let sections = sections(state, doc, node, &cascade);
			state.cache =
				Some(Cache { node, edits, cascade: cascade.clone(), sections: sections.clone() });
			sections
		},
	};
	let mut vars: Vec<String> = n
		.style()
		.computed
		.vars
		.keys()
		.map(|k| k.to_string())
		.collect();
	vars.sort_unstable();
	Built {
		label: describe(doc, node),
		classes,
		sections,
		animating: animated(doc, node),
		computed: if computed {
			computed_list(doc, node, &cascade)
		} else {
			Vec::new()
		},
		boxes: computed.then(|| box_model(doc, node)).flatten(),
		vars,
	}
}

/// The Styles sections of element `node` from its `cascade`, as authored.
fn sections(state: &mut State, doc: &Document, node: NodeId, cascade: &Cascade) -> Vec<Section> {
	let n = doc.node(node);
	let sheets: Vec<(&str, &str)> = doc
		.sheets()
		.into_iter()
		.map(|s| (s.name, s.source))
		.collect();
	state.rules.clear();
	state
		.ghosts
		.retain(|g| sheets.iter().any(|(name, _)| **name == g.sheet));
	let mut sections = Vec::new();
	if !n.is_text() && n.pseudo.is_none() {
		sections.push(inline_section(state, node, &cascade.inline));
	}
	if !cascade.hints.is_empty() {
		sections.push(Section {
			kind: SectionKind::Hints,
			decls: cascade.hints.iter().map(engine_decl).collect(),
			..Section::default()
		});
	}
	let mut own: Vec<Section> = Vec::new();
	for rule in &cascade.rules {
		own.push(rule_section(state, rule, &sheets, None));
	}
	merge_ghosts(state, doc, node, &sheets, &mut own);
	sections.extend(own);
	for inherited in &cascade.inherited {
		let from = Some((inherited.node, describe(doc, inherited.node)));
		if !inherited.inline.is_empty() {
			let mut section = inline_section(state, inherited.node, &inherited.inline);
			section.inherited.clone_from(&from);
			// Disabled inline declarations do not inherit.
			section.decls.retain(|d| d.enabled);
			sections.push(section);
		}
		for rule in &inherited.rules {
			sections.push(rule_section(state, rule, &sheets, from.clone()));
		}
	}
	sections
}

/// The `element.style` section of `node` from its traced inline
/// declarations, with the disabled ones after them.
fn inline_section(state: &State, node: NodeId, traced: &[TracedDeclaration]) -> Section {
	let mut decls: Vec<Decl> = traced.iter().map(engine_decl).collect();
	if let Some(off) = state.inline.get(&node) {
		decls.extend(off.iter().filter_map(|text| {
			let (name, value) = text.split_once(':')?;
			let (value, important) = match value.trim().strip_suffix("!important") {
				Some(v) => (v.trim_end(), true),
				None => (value.trim(), false),
			};
			Some(Decl {
				name: name.trim().to_owned(),
				value: value.to_owned(),
				important,
				enabled: false,
				status: Status::Disabled,
				longhands: Vec::new(),
			})
		}));
	}
	Section {
		kind: SectionKind::Inline,
		block: Some(BlockRef::Inline(node)),
		decls,
		..Section::default()
	}
}

/// A declaration shown as the engine holds it.
fn engine_decl(d: &TracedDeclaration) -> Decl {
	Decl {
		name:      d.name().to_owned(),
		value:     value_text(&d.declaration),
		important: d.declaration.important,
		enabled:   true,
		status:    Status::of(d.status),
		longhands: Vec::new(),
	}
}

/// The section of a traced rule: its declarations as authored in its
/// sheet (as the engine holds them when the source does not line up, then
/// read-only).
fn rule_section(
	state: &mut State,
	rule: &TracedRule,
	sheets: &[(&str, &str)],
	inherited: Option<(NodeId, String)>,
) -> Section {
	let source = sheets
		.iter()
		.find(|(name, _)| *name == rule.sheet)
		.map(|(_, s)| *s);
	let authored = source.and_then(|src| {
		let at = source::offset(src, rule.line, rule.column)?;
		let run = source::run(src, at)?;
		authored_decls(&run.decls, &rule.declarations)
	});
	let editable = !rule.user_agent && authored.is_some();
	let decls = authored.unwrap_or_else(|| rule.declarations.iter().map(engine_decl).collect());
	let block =
		BlockRef::Rule { sheet: rule.sheet.clone(), line: rule.line, column: rule.column };
	if editable {
		state.rules.insert(block.clone(), RuleInfo {
			selectors:   rule
				.selectors
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join(", "),
			media:       rule.media,
			specificity: rule.specificity,
		});
	}
	Section {
		kind: SectionKind::Rule,
		block: editable.then_some(block),
		pseudo: rule.pseudo,
		inherited,
		selectors: rule
			.selectors
			.iter()
			.zip(&rule.matched)
			.map(|(s, &m)| (s.to_string(), m))
			.collect(),
		media: rule.media.map(|m| m.to_string()),
		sheet: rule.sheet.clone(),
		line: rule.line,
		column: rule.column,
		user_agent: rule.user_agent,
		specificity: rule.specificity,
		decls,
	}
}

/// Pairs authored declarations with the engine's (each authored one
/// expands to what parsing it alone gives), or `None` when they do not
/// line up.
fn authored_decls(
	authored: &[source::Authored],
	traced: &[TracedDeclaration],
) -> Option<Vec<Decl>> {
	let mut k = 0;
	let mut out = Vec::with_capacity(authored.len());
	for a in authored {
		if !a.enabled {
			out.push(Decl {
				name:      a.name.clone(),
				value:     a.value.clone(),
				important: a.important,
				enabled:   false,
				status:    Status::Disabled,
				longhands: Vec::new(),
			});
			continue;
		}
		let parsed = css::parse_inline(&a.text(), None);
		let parts = traced.get(k..k + parsed.len())?;
		if parts.iter().zip(&parsed).any(|(t, p)| {
			t.declaration.property != p.property || t.declaration.important != p.important
		}) {
			return None;
		}
		k += parsed.len();
		let shorthand =
			Property::from_name(&a.name.to_ascii_lowercase()).is_some_and(Property::is_shorthand);
		let longhands = if shorthand
			&& parts
				.iter()
				.all(|t| matches!(t.declaration.value, DeclValue::Value(_)))
		{
			parts
				.iter()
				.map(|t| Longhand {
					name:   t.name().to_owned(),
					value:  value_text(&t.declaration),
					status: Status::of(t.status),
				})
				.collect()
		} else {
			Vec::new()
		};
		out.push(Decl {
			name: a.name.clone(),
			value: a.value.clone(),
			important: a.important,
			enabled: true,
			status: Status::combined(parts),
			longhands,
		});
	}
	(k == traced.len()).then_some(out)
}

/// Adds the ghost rules matching `node` to its rule sections (by
/// specificity, then sheet and source order), dropping ghosts whose run is
/// gone or has declarations again.
fn merge_ghosts(
	state: &mut State,
	doc: &Document,
	node: NodeId,
	sheets: &[(&str, &str)],
	own: &mut Vec<Section>,
) {
	let env = doc.media_env();
	let mut kept = Vec::with_capacity(state.ghosts.len());
	for ghost in std::mem::take(&mut state.ghosts) {
		let Some((order, src)) = sheets
			.iter()
			.enumerate()
			.find(|(_, (name, _))| *name == ghost.sheet)
			.map(|(i, (_, s))| (i, *s))
		else {
			continue;
		};
		let Some(run) = source::run(src, ghost.offset) else {
			continue;
		};
		if run.decls.iter().any(|d| d.enabled) {
			continue;
		}
		let (line, column) = source::position(src, ghost.offset);
		let matches_media = ghost.media.is_none_or(|m| m.matches(&env));
		let list = css::parse_selectors(&ghost.selectors).unwrap_or_default();
		let selectors: Vec<(String, bool)> = list
			.iter()
			.map(|s| {
				let text = s.to_string();
				let hit = doc.matches(node, &text);
				(text, hit)
			})
			.collect();
		if matches_media && selectors.iter().any(|(_, m)| *m) {
			let block = BlockRef::Rule { sheet: ghost.sheet.clone(), line, column };
			state.rules.insert(block.clone(), RuleInfo {
				selectors:   ghost.selectors.clone(),
				media:       ghost.media,
				specificity: ghost.specificity,
			});
			let section = Section {
				kind: SectionKind::Rule,
				block: Some(block),
				selectors,
				media: ghost.media.map(|m| m.to_string()),
				sheet: ghost.sheet.clone(),
				line,
				column,
				specificity: ghost.specificity,
				decls: run
					.decls
					.iter()
					.map(|a| Decl {
						name:      a.name.clone(),
						value:     a.value.clone(),
						important: a.important,
						enabled:   false,
						status:    Status::Disabled,
						longhands: Vec::new(),
					})
					.collect(),
				..Section::default()
			};
			// Before the first rule it outranks: lower specificity, or equal
			// and from an earlier sheet or line.
			let sheet_order = |name: &str| sheets.iter().position(|(n, _)| *n == name).unwrap_or(0);
			let at = own
				.iter()
				.position(|s| {
					s.pseudo.is_none()
						&& (s.user_agent
							|| s.specificity < ghost.specificity
							|| (s.specificity == ghost.specificity
								&& (sheet_order(&s.sheet), s.line) <= (order, line)))
				})
				.unwrap_or_else(|| {
					own.iter()
						.position(|s| s.pseudo.is_some())
						.unwrap_or(own.len())
				});
			own.insert(at, section);
		}
		kept.push(ghost);
	}
	state.ghosts = kept;
}

/// Every computed longhand of `node` with the declarations that set it.
fn computed_list(doc: &Document, node: NodeId, cascade: &Cascade) -> Vec<Computed> {
	let n = doc.node(node);
	let style = &n.style().computed;
	style
		.iter()
		.map(|(property, value)| {
			let mut trace: Vec<TraceLine> = cascade
				.setting(property, None)
				.into_iter()
				.map(|(block, d)| trace_line(block, d, None))
				.collect();
			if property.inherited() {
				let own = trace.iter().any(|t| t.applied);
				for section in &cascade.inherited {
					let from = describe(doc, section.node);
					let covering = |d: &&TracedDeclaration| {
						d.status != DeclStatus::NotInherited && covers(&d.declaration, property)
					};
					for d in section.inline.iter().rev().filter(covering) {
						let mut line = trace_line(aiden_ui::TracedBlock::Inline, d, Some(from.clone()));
						line.applied &= !own;
						trace.push(line);
					}
					for rule in &section.rules {
						for d in rule.declarations.iter().rev().filter(covering) {
							let mut line =
								trace_line(aiden_ui::TracedBlock::Rule(rule), d, Some(from.clone()));
							line.applied &= !own;
							trace.push(line);
						}
					}
				}
			}
			let animated = n.anim().animates(property);
			Computed {
				property: property.name().into(),
				value: value.css(property).to_string(),
				animated,
				declared: animated || !trace.is_empty(),
				trace,
			}
		})
		.collect()
}

/// Whether `d` declares longhand `property`.
fn covers(d: &css::Declaration, property: Property) -> bool {
	match &d.value {
		DeclValue::Custom { .. } => false,
		DeclValue::Value(Value::Wide(_)) if d.property == Property::All => property != Property::All,
		_ if d.property.is_shorthand() => d.property.longhands().contains(&property),
		_ => d.property == property,
	}
}

/// A Computed trace line for declaration `d` of `block`.
fn trace_line(
	block: aiden_ui::TracedBlock<'_>,
	d: &TracedDeclaration,
	from: Option<String>,
) -> TraceLine {
	let (label, sheet, line, column) = match block {
		aiden_ui::TracedBlock::Inline => ("element.style".to_owned(), String::new(), 0, 0),
		aiden_ui::TracedBlock::Hints => (
			aiden_i18n::tr!("inspect.styles.presentation_attribute").into_owned(),
			String::new(),
			0,
			0,
		),
		aiden_ui::TracedBlock::Rule(rule) => {
			let selector = rule
				.selectors
				.iter()
				.zip(&rule.matched)
				.find(|(_, m)| **m)
				.or_else(|| rule.selectors.iter().zip(&rule.matched).next())
				.map_or_default(|(s, _)| s.to_string());
			(selector, rule.sheet.clone(), rule.line, rule.column)
		},
	};
	TraceLine {
		value: value_text(&d.declaration),
		label,
		sheet,
		line,
		column,
		applied: d.status == DeclStatus::Applied,
		from,
	}
}

/// The box model of `node`, when it has a box.
fn box_model(doc: &Document, node: NodeId) -> Option<BoxModel> {
	if !doc.is_attached(node) {
		return None;
	}
	let n = doc.node(node);
	if !n.layout().has_box {
		return None;
	}
	let style = &n.style().computed;
	let base = doc
		.parent(node)
		.map_or(doc.viewport.w, |p| doc.node(p).layout().width);
	let [top, right, bottom, left] =
		[Property::MarginTop, Property::MarginRight, Property::MarginBottom, Property::MarginLeft]
			.map(|p| style.px(p, base));
	let margin = Insets::new(top, right, bottom, left);
	let r = doc.rect_now(node).raw();
	let (border, padding) = (n.layout().border, n.layout().padding);
	let content = Size::new(
		(r.w - border.horizontal() - padding.horizontal()).max(0.0),
		(r.h - border.vertical() - padding.vertical()).max(0.0),
	);
	let position = match style.keyword(Property::Position) {
		Some(Keyword::Static) | None => None,
		Some(k) => Some((
			k.to_string(),
			[Property::Top, Property::Right, Property::Bottom, Property::Left]
				.map(|p| style.get(p).css(p).to_string()),
		)),
	};
	Some(BoxModel { position, margin, border, padding, content })
}

#[cfg(test)]
mod tests;
