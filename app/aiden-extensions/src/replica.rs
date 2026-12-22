//! A pane UI instance owns exactly one document subtree. Keys and callbacks
//! never cross instances.
use std::{
	cell::RefCell,
	collections::{HashMap, HashSet},
	rc::Rc,
};

use serde::{Deserialize, Serialize};
use aiden_ui::{Document, NodeId, Retention, Tag};

pub mod cap;
mod data;
pub mod drag;
pub mod draw;
mod events;
mod follow;
#[cfg(native)]
mod hosted;
mod input;
pub mod layer;
mod leases;
mod limits;
mod modal;
pub mod rows;
pub mod slider;
pub mod swipe;
pub use leases::NativeLeases;
mod primitives;
#[cfg(native)]
mod script;
pub mod slots;
pub use events::{Claim, ScopedAction};
#[cfg(native)]
pub use hosted::{Hosted, Step};
pub use input::{Button, Device, Mods, PointerInfo, UiEvent, ViewFrame, ViewOp};
pub use modal::{Confirm, MenuEntry, Popup};
#[cfg(native)]
pub use script::{Instance, Script, Source};

/// Maximum UTF-8 bytes in one restricted UI entry: its source, modules and
/// messages ([`crate::catalog::source_size`]). 1 MiB holds a whole
/// fullscreen view with its kit, comments included; the catalog carries
/// each entry once per host, beside up to [`crate::catalog::IMAGES_MAX`]
/// of images.
pub const SOURCE_LIMIT: usize = 1 << 20;
/// Maximum UTF-8 bytes in one native leaf's source (an `svg` or embed).
pub const LEAF_SOURCE_LIMIT: usize = 256 << 10;
pub(crate) const MAX_NODES: usize = 8192;
pub(crate) const MAX_BATCH: usize = MAX_NODES * 8;
/// Maximum encoded update or checkpoint on the replica transport.
pub const MAX_PACKET: usize = 4 << 20;

/// The same operations are applied in a native window and in the web document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiOp {
	/// Mount `(key, parent, tag)`. The empty parent names the instance root.
	El(String, String, String),
	/// Replace a keyed leaf's text without replacing its node.
	Text(String, String),
	/// Set `(key, name, value)` on a node; custom properties go to its style.
	Attr(String, String, String),
	/// Replace the node's authored class list.
	Classes(String, String),
	/// Synchronize a field value without interrupting an unchanged draft.
	Field(String, String),
	/// Forward a named native event from the keyed node.
	Bind(String, String),
	/// Scroll to an `(x, y)` CSS-pixel offset.
	Scroll(String, i32, i32),
	/// Promote or dismiss a node in a layer tier with its trap and focus.
	Layer(String, layer::Layering),
	/// Isolate this subtree's paint recording.
	Fragment(String),
	/// Retire the keyed subtree and its bindings.
	Remove(String),
	/// Update the retained SVG of a node.
	Svg(String, String),
	/// Replace a node's retained draw list and its hit regions.
	Canvas(String, draw::DrawList),
	/// Bind a virtual list or grid to its rendered window.
	Rows(String, rows::Window),
	/// Bind a divider between two child surfaces.
	Split(String, String, String, String, u16, bool),
	/// Make the node a drag source with a payload, threshold and axis.
	Drag(String, drag::Dragging),
	/// Display a typed native payload or an instance-owned lease token.
	Embed(String, String, String),
	/// Position a layer next to another node in its instance.
	Anchor(String, layer::Anchoring),
	/// Move a node to a parent, optionally before a sibling.
	Insert(String, String, Option<String>),
	/// Remove an authored attribute or custom property.
	Unset(String, String),
	/// Coalesce the field's input events within this many milliseconds.
	Debounce(String, u16),
	/// Claim a chord while focus is within the node; an empty action releases
	/// the chord. A labelled claim also lists in the command palette and the
	/// keyboard settings while focus is in its scope.
	Shortcut(String, Claim),
	/// Move focus to the node when focus is already inside the instance or
	/// nowhere. Never retained in a replay image.
	Focus(String),
	/// Layout transition `(key, flip ms, bounce %, exit ms)`; zero disables.
	Motion(String, u16, i8, u16),
	/// Scroll a virtual list's item `index` into view (`nearest`, `start`,
	/// `center`, `end`). Never retained in a replay image.
	Reveal(String, u32, String),
	/// Show a host icon by name in the node.
	Icon(String, String),
	/// Directional swipe actions with resting reveals.
	Swipe(String, swipe::Swiping),
	/// Ask the host for a menu or confirmation at the node; answered with one
	/// `menu`/`confirm` event at its key. Never retained in a replay image.
	Popup(String, Popup),
	/// Keep a scroll container at its end as its content grows, until the
	/// user scrolls back from it; reaching the end again resumes. Changes
	/// arrive as `follow` events (`"1"` pinned, `"0"` scrolled back).
	Follow(String, bool),
	/// Scroll the containers from the node up to the instance root so the
	/// node shows (`nearest`, `start`, `center`, `end`). Never retained in a
	/// replay image.
	IntoView(String, String),
	/// Make the node a native discrete slider (`ui.slider`): its name, steps,
	/// shown step and disabled state.
	Slider(String, slider::SliderSpec),
}
impl UiOp {
	fn key(&self) -> &str {
		match self {
			Self::El(k, ..)
			| Self::Text(k, ..)
			| Self::Attr(k, ..)
			| Self::Classes(k, ..)
			| Self::Field(k, ..)
			| Self::Bind(k, ..)
			| Self::Scroll(k, ..)
			| Self::Layer(k, ..)
			| Self::Fragment(k)
			| Self::Remove(k)
			| Self::Svg(k, ..)
			| Self::Canvas(k, ..)
			| Self::Rows(k, ..)
			| Self::Split(k, ..)
			| Self::Drag(k, ..)
			| Self::Embed(k, ..)
			| Self::Anchor(k, ..)
			| Self::Insert(k, ..)
			| Self::Unset(k, _)
			| Self::Debounce(k, _)
			| Self::Shortcut(k, ..)
			| Self::Focus(k)
			| Self::Motion(k, ..)
			| Self::Reveal(k, ..)
			| Self::Icon(k, _)
			| Self::Swipe(k, _)
			| Self::Popup(k, _)
			| Self::Follow(k, _)
			| Self::IntoView(k, _)
			| Self::Slider(k, _) => k,
		}
	}

	fn property(&self, other: &Self) -> bool {
		match (self, other) {
			(Self::Attr(_, a, _), Self::Attr(_, b, _))
			| (Self::Bind(_, a), Self::Bind(_, b))
			| (Self::Shortcut(_, Claim { chord: a, .. }), Self::Shortcut(_, Claim { chord: b, .. })) => {
				a == b
			},
			_ => std::mem::discriminant(self) == std::mem::discriminant(other),
		}
	}
}

/// Service data and the headless UI's current complete keyed image (for clients
/// without Luau).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Model {
	/// Package supplying the UI bundle.
	pub plugin:   String,
	/// Service instance that owns the pane and its events.
	pub epoch:    u64,
	/// Revision the latest delta starts from.
	pub base:     u64,
	/// Latest accepted revision in this epoch.
	pub revision: u64,
	/// Operations for replicas already at `base`.
	pub delta:    Vec<UiOp>,
	/// Model consumed by the UI hook.
	pub data:     serde_json::Value,
	#[cfg(wasm)]
	scene:        Scene,
	#[cfg(wasm)]
	image:        std::cell::OnceCell<Vec<UiOp>>,
}

#[cfg(wasm)]
impl Model {
	/// The canonical browser image, computed only for a new mount or a missed
	/// revision.
	pub fn image(&self) -> &[UiOp] {
		self.image.get_or_init(|| self.scene.checkpoint())
	}

	/// Update the browser's replay image, dropping earlier keys on a checkpoint.
	pub fn accept_ops(&mut self, base: u64, ops: Vec<UiOp>) -> Result<(), String> {
		if base == 0 {
			self.scene = Scene::default();
		}
		self.scene.patch(&ops)?;
		self.image.take();
		self.delta = ops;
		Ok(())
	}
}

/// Keyed, instance-addressed event relayed by the daemon without terminal bytes
/// or JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiInput {
	/// Service instance the event must still belong to.
	pub epoch:    u64,
	/// Whether the daemon must dispatch it through a browser's private UI VM.
	pub headless: bool,
	/// The keyed event.
	pub event:    UiEvent,
}
impl UiInput {
	/// Capture a keyed event with the sender's current instance epoch.
	pub fn new(epoch: u64, headless: bool, event: UiEvent) -> Self {
		Self { epoch, headless, event }
	}
}

/// Ordered delta. Checkpoints always have `base == 0`, including after service
/// reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
	/// The UI operations target a browser without a local Lua VM.
	pub headless: bool,
	/// Package supplying the pane's UI.
	pub plugin:   String,
	/// Catalog hash of the source for this instance.
	pub bundle:   String,
	/// Service instance the revisions identify.
	pub epoch:    u64,
	/// Previous revision required by the operations, or zero for an image.
	pub base:     u64,
	/// Revision after applying this update.
	pub revision: u64,
	/// Current input model for native clients and capability bindings.
	pub data:     serde_json::Value,
	/// Keyed changes or full image emitted by the browser's VM.
	pub ops:      Vec<UiOp>,
}
impl Frame {
	/// Encode an update, rejecting packets above the transport limit.
	pub fn encode(&self) -> Result<Vec<u8>, String> {
		let packet = postcard::to_allocvec(&(
			self.headless,
			&self.plugin,
			&self.bundle,
			self.epoch,
			self.base,
			self.revision,
			data::Ref(&self.data),
			&self.ops,
		))
		.map_err(|e| e.to_string())?;
		if packet.len() > MAX_PACKET {
			return Err("UI frame exceeds packet limit".into());
		}
		Ok(packet)
	}

	/// Reject malformed packets, oversized batches, and invalid revision ranges.
	pub fn decode(bytes: &[u8]) -> Result<Self, String> {
		if bytes.len() > MAX_PACKET {
			return Err("UI frame exceeds packet limit".into());
		}
		let (headless, plugin, bundle, epoch, base, revision, data, ops): (
			bool,
			String,
			String,
			u64,
			u64,
			u64,
			data::Owned,
			Vec<UiOp>,
		) = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
		if ops.len() > MAX_BATCH || epoch == 0 || revision == 0 || base >= revision {
			return Err("invalid UI frame".into());
		}
		Ok(Self { headless, plugin, bundle, epoch, base, revision, data: data.0, ops })
	}
}

/// Folds changed keyed properties into a parent-first, bounded replay image. No
/// history log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scene {
	budget: limits::Budget,
	nodes:  HashMap<String, (String, Vec<UiOp>)>,
	order:  Vec<String>,
	/// Rows of the virtual lists' windows: row key → (list key, properties).
	rows:   HashMap<String, (String, Vec<UiOp>)>,
}
impl Scene {
	/// Fold a batch into the canonical browser image, enforcing the scene
	/// budget.
	pub fn patch(&mut self, ops: &[UiOp]) -> Result<(), String> {
		if ops.len() > MAX_BATCH {
			return Err("UI operation budget exceeded".into());
		}
		for op in ops {
			let k = op.key();
			if k.is_empty() || k.len() > 128 {
				return Err("invalid UI key".into());
			}
			self.budget.account(op)?;
			match op {
				UiOp::El(_, p, tag) => {
					if Tag::from_name(tag).is_none()
						|| (!p.is_empty() && !self.has(p))
						|| self.rows.contains_key(k)
					{
						return Err(format!("unknown parent or tag for {k}"));
					}
					if let Some((_, props)) = self.nodes.get(k) {
						if props.first() != Some(op) {
							return Err(format!("key {k} changed parent/tag without removal"));
						}
						continue;
					}
					if self.nodes.len() >= MAX_NODES {
						return Err("UI node budget exceeded".into());
					}
					self.nodes.insert(k.into(), (p.clone(), vec![op.clone()]));
					self.order.push(k.into());
				},
				UiOp::Insert(_, parent, before) => {
					if before.as_deref() == Some(k) {
						continue;
					}
					if !parent.is_empty() && !self.has(parent)
						|| before
							.as_ref()
							.is_some_and(|s| self.nodes.get(s).is_none_or(|(p, _)| p != parent))
					{
						return Err("unknown insertion point".into());
					}
					let mut subtree = HashSet::from([k.to_string()]);
					let mut moving = Vec::new();
					for key in &self.order {
						if subtree.contains(key) || subtree.contains(&self.nodes[key].0) {
							subtree.insert(key.clone());
							moving.push(key.clone());
						}
					}
					if subtree.contains(parent) {
						return Err("cyclic UI insertion".into());
					}
					let (p, props) = self.nodes.get_mut(k).ok_or("unknown inserted node")?;
					p.clone_from(parent);
					let UiOp::El(_, p, _) = &mut props[0] else {
						unreachable!()
					};
					p.clone_from(parent);
					self.order.retain(|s| !subtree.contains(s));
					let at = before
						.as_ref()
						.and_then(|b| self.order.iter().position(|k| k == b))
						.unwrap_or(self.order.len());
					self.order.splice(at..at, moving);
				},
				UiOp::Unset(_, name) => {
					let props = self.props(k).ok_or("unknown UI key")?;
					props.retain(|op| !matches!(op,UiOp::Attr(_,a,_) if a==name));
				},
				// Focus and reveal are moments, not state: a replay must not take
				// them.
				UiOp::Focus(k) | UiOp::Reveal(k, ..) | UiOp::Popup(k, _) | UiOp::IntoView(k, _) => {
					if !self.has(k) {
						return Err(format!("unknown UI key {k}"));
					}
				},
				UiOp::Remove(_) => {
					if self.rows.contains_key(k) {
						return Err("rows are retired by their list".into());
					}
					self.retire(HashSet::from([k.to_string()]));
				},
				UiOp::Rows(_, window) => {
					window.validate(k)?;
					if !self.nodes.contains_key(k) {
						return Err(format!("unknown UI key {k}"));
					}
					let keys: HashSet<String> = window
						.keys
						.iter()
						.map(|(key, _)| rows::Window::node_key(k, *key))
						.collect();
					let gone: HashSet<String> = self
						.rows
						.iter()
						.filter(|(row, (list, _))| list == k && !keys.contains(*row))
						.map(|(row, _)| row.clone())
						.collect();
					if self.nodes.len() + self.rows.len() + keys.len() > MAX_NODES + gone.len() {
						return Err("UI node budget exceeded".into());
					}
					self.retire(gone);
					for row in keys {
						self
							.rows
							.entry(row)
							.or_insert_with(|| (k.to_owned(), Vec::new()));
					}
					let (_, props) = self.nodes.get_mut(k).unwrap();
					match props.iter_mut().find(|old| op.property(old)) {
						Some(old) => *old = op.clone(),
						None => props.push(op.clone()),
					}
				},
				_ => {
					let props = self.props(k).ok_or_else(|| format!("unknown UI key {k}"))?;
					if let Some(old) = props.iter_mut().find(|old| op.property(old)) {
						*old = op.clone();
					} else if props.len() < 128 {
						props.push(op.clone());
					} else {
						return Err("UI property budget exceeded".into());
					}
				},
			}
		}
		Ok(())
	}

	fn has(&self, k: &str) -> bool {
		self.nodes.contains_key(k) || self.rows.contains_key(k)
	}

	fn props(&mut self, k: &str) -> Option<&mut Vec<UiOp>> {
		match self.nodes.get_mut(k) {
			Some((_, props)) => Some(props),
			None => self.rows.get_mut(k).map(|(_, props)| props),
		}
	}

	/// Drop `gone` (node or row keys) with every descendant, including the
	/// rows of lists inside them.
	fn retire(&mut self, mut gone: HashSet<String>) {
		let rows = &self.rows;
		let dead = |gone: &HashSet<String>, p: &String| {
			gone.contains(p) || rows.get(p).is_some_and(|(list, _)| gone.contains(list))
		};
		let nodes = &mut self.nodes;
		let budget = &mut self.budget;
		self.order.retain(|key| {
			if gone.contains(key) || nodes.get(key).is_some_and(|(p, _)| dead(&gone, p)) {
				gone.insert(key.clone());
				nodes.remove(key);
				budget.forget(key);
				false
			} else {
				true
			}
		});
		self.rows.retain(|row, (list, _)| {
			let keep = !gone.contains(row) && !gone.contains(list);
			if !keep {
				self.budget.forget(row);
			}
			keep
		});
	}

	/// Emit parents before descendants (a list's window right after the list,
	/// before anything inside its rows), then current properties.
	pub fn checkpoint(&self) -> Vec<UiOp> {
		let window = |k: &String| {
			self.nodes[k].1[1..]
				.iter()
				.find(|op| matches!(op, UiOp::Rows(..)))
				.cloned()
		};
		let mut out: Vec<UiOp> = self
			.order
			.iter()
			.flat_map(|k| std::iter::once(self.nodes[k].1[0].clone()).chain(window(k)))
			.collect();
		for k in &self.order {
			out.extend(
				self.nodes[k].1[1..]
					.iter()
					.filter(|op| !matches!(op, UiOp::Rows(..)))
					.cloned(),
			);
			if let Some(UiOp::Rows(_, w)) = window(k) {
				for (key, _) in &w.keys {
					if let Some((_, props)) = self.rows.get(&rows::Window::node_key(k, *key)) {
						out.extend(props.iter().cloned());
					}
				}
			}
		}
		out
	}
}

/// A host-authorized endpoint for exactly one pane and instance epoch.
pub type ServiceSink = Rc<dyn Fn(&UiEvent)>;
#[derive(Default)]
struct Mailbox {
	sink:    RefCell<Option<ServiceSink>>,
	pending: RefCell<Vec<UiEvent>>,
}
impl Mailbox {
	fn deliver(&self, ev: &UiEvent) {
		if let Some(s) = self.sink.borrow().as_ref() {
			s(ev);
		} else {
			let mut q = self.pending.borrow_mut();
			if q.len() < MAX_NODES {
				q.push(ev.clone());
			}
		}
	}

	fn take(&self) -> Vec<UiEvent> {
		std::mem::take(&mut *self.pending.borrow_mut())
	}

	fn install(&self, sink: ServiceSink) {
		for ev in self.take() {
			sink(&ev);
		}
		*self.sink.borrow_mut() = Some(sink);
	}
}
type Events = Rc<Mailbox>;
#[derive(Default)]
struct Debouncer {
	delay:      u16,
	generation: u64,
}
type Listener = Rc<dyn Fn(&mut Document, &UiEvent)>;
/// Whether `n` holds element children the script authored: generated
/// `::before`/`::after` boxes (a `content: '%'` after a value) are styling,
/// not content a text update would replace.
pub(crate) fn holds_elements(doc: &Document, n: NodeId) -> bool {
	doc.children(n).iter().any(|&c| {
		let node = doc.node(c);
		node.pseudo.is_none() && node.tag().is_some()
	})
}
/// Hand an event to the instance's script, or straight to its service.
fn emit(doc: &mut Document, events: &Events, listener: &Option<Listener>, ev: &UiEvent) {
	if let Some(f) = listener {
		f(doc, ev);
	} else {
		events.deliver(ev);
	}
}
struct Bound {
	chords:     Option<events::Chords>,
	exit:       u16,
	node:       NodeId,
	classes:    String,
	events:     HashMap<String, Rc<std::cell::Cell<bool>>>,
	debounce:   Option<Rc<RefCell<Debouncer>>>,
	primitives: primitives::Bound,
}
impl Bound {
	fn new(node: NodeId) -> Self {
		Self {
			chords: None,
			exit: 0,
			node,
			classes: String::new(),
			events: HashMap::new(),
			debounce: None,
			primitives: Default::default(),
		}
	}
}
/// Keyed native nodes. A complete image removes absent keys; repeated images
/// preserve NodeIds.
pub struct Tree {
	root:     NodeId,
	nodes:    HashMap<String, Bound>,
	events:   Events,
	listener: Option<Listener>,
	grants:   leases::Grants,
	budget:   limits::Budget,
	kit:      primitives::Shared,
	/// Pointer moves (and canvas hovers) waiting for the next delivery.
	moves:    Rc<events::Moves>,
}
impl Tree {
	/// Create an empty, grant-free replica subtree.
	pub fn mount(doc: &mut Document, parent: NodeId) -> Self {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "plugin-ui");
		doc.append(parent, root);
		// The instance's edge for the canonical popup's typed answers (one
		// receiver per instance, replaced answer per open popup).
		doc.receive_action::<aiden_kit::popup::PopupAction>(root, modal::on_popup_action);
		Self {
			root,
			nodes: HashMap::new(),
			events: Rc::default(),
			listener: None,
			grants: Default::default(),
			budget: Default::default(),
			kit: primitives::Shared::new(None, None),
			moves: Rc::new(events::Moves::new(root)),
		}
	}

	/// The node that owns all replica resources and bindings.
	pub fn root(&self) -> NodeId {
		self.root
	}

	/// Resolve an authored key within this instance only.
	pub fn node(&self, key: &str) -> Option<NodeId> {
		self.nodes.get(key).map(|b| b.node)
	}

	/// Take events buffered before this replica obtained a service endpoint.
	pub fn drain_service_events(&self) -> Vec<UiEvent> {
		self.events.take()
	}

	/// Bind the pane's epoch-pinned service endpoint and flush buffered events.
	pub fn set_service_sink(&self, sink: ServiceSink) {
		self.events.install(sink);
	}

	/// Reconcile a complete image, preserving surviving keyed nodes.
	pub fn apply(&mut self, doc: &mut Document, image: &[UiOp]) -> Result<(), String> {
		let mut wanted: HashSet<std::borrow::Cow<'_, str>> = HashSet::new();
		for op in image {
			match op {
				UiOp::El(k, ..) => {
					wanted.insert(k.as_str().into());
				},
				UiOp::Rows(list, w) => {
					wanted.extend(
						w.keys
							.iter()
							.map(|(key, _)| rows::Window::node_key(list, *key).into()),
					);
				},
				_ => {},
			}
		}
		// Move retained children out of retiring parents first; losing a delta
		// must not turn a moved focused field into a fresh element.
		for op in image {
			// A list's window precedes everything inside its rows.
			if let UiOp::Rows(..) = op {
				self.patch(doc, std::slice::from_ref(op))?;
				continue;
			}
			if let UiOp::El(k, p, t) = op {
				let parent = if p.is_empty() {
					self.root
				} else {
					self.node(p).ok_or("unknown UI parent")?
				};
				if let Some(n) = self.node(k)
					&& doc.node(n).tag().is_some_and(|tag| tag.name() == t)
				{
					if doc.parent(n) != Some(parent) {
						doc.append(parent, n);
					}
				} else {
					if let Some(old) = self.nodes.get(k.as_str()).map(|b| b.node) {
						self.release_under(doc, old);
						self.remove_authored(doc, old);
						self.reap(doc);
					}
					self.patch(doc, std::slice::from_ref(op))?;
				}
			}
		}
		let retiring: Vec<_> = self
			.nodes
			.iter()
			.filter(|(k, b)| !b.primitives.row && !wanted.contains(k.as_str()))
			.map(|(_, b)| b.node)
			.collect();
		for node in retiring {
			if doc.contains(node) {
				self.release_under(doc, node);
				self.remove_authored(doc, node);
			}
		}
		self.reap(doc);
		let attrs: HashSet<_> = image
			.iter()
			.filter_map(|op| {
				if let UiOp::Attr(k, a, _) = op {
					Some((k.as_str(), a.as_str()))
				} else {
					None
				}
			})
			.collect();
		self.budget.missing_attrs(&attrs, |key, name| {
			let n = self.nodes[key].node;
			if name.starts_with("--") {
				doc.style(n).clear_var(name);
			} else {
				doc.remove_attr(n, name);
			}
		});
		let bindings: HashSet<_> = image
			.iter()
			.filter_map(|op| {
				if let UiOp::Bind(k, e) = op {
					Some((k.as_str(), e.as_str()))
				} else {
					None
				}
			})
			.collect();
		for (k, b) in &self.nodes {
			for (ev, active) in &b.events {
				active.set(bindings.contains(&(k.as_str(), ev.as_str())));
			}
		}
		let mut next = HashMap::<NodeId, (usize, Option<NodeId>)>::new();
		for op in image.iter().rev() {
			if let UiOp::El(k, ..) = op {
				let n = self.node(k).ok_or("missing UI element")?;
				let p = doc.parent(n).ok_or("detached UI element")?;
				// Content stays ahead of a generated `::after`, which is always
				// last.
				let (at, before) = next.entry(p).or_insert_with(|| {
					let children = doc.children(p);
					let after = children.last().is_some_and(|&c| {
						doc.node(c).pseudo == Some(aiden_ui::css::PseudoElement::After)
					});
					(children.len() - usize::from(after), None)
				});
				if *at > 0 && doc.children(p)[*at - 1] == n {
					*at -= 1;
				} else {
					doc.insert_before(p, n, *before);
					*at = doc.children(p).iter().position(|&i| i == n).unwrap();
				}
				*before = Some(n);
			}
		}
		self.clear_shortcuts();
		self.clear_follows(doc);
		for op in image {
			if !matches!(op, UiOp::El(..)) {
				self.patch(doc, std::slice::from_ref(op))?;
			}
		}
		Ok(())
	}

	/// Apply an ordered delta to this instance's live document nodes.
	pub fn patch(&mut self, doc: &mut Document, ops: &[UiOp]) -> Result<(), String> {
		if ops.len() > MAX_BATCH {
			return Err("UI operation budget exceeded".into());
		}
		for op in ops {
			let k = op.key();
			if k.is_empty() || k.len() > 128 {
				return Err("invalid UI key".into());
			}
			self.budget.account(op)?;
			if let UiOp::El(_, p, t) = op {
				let parent = if p.is_empty() {
					self.root
				} else {
					self.node(p).ok_or_else(|| format!("unknown parent: {p}"))?
				};
				let tag = Tag::from_name(t)
					.filter(|tag| !matches!(tag, Tag::Html | Tag::Body) && tag.name() != "style")
					.ok_or_else(|| format!("unsupported tag: {t}"))?;
				if doc
					.inclusive_ancestors(parent)
					.take_while(|&a| a != self.root)
					.nth(128)
					.is_some()
				{
					return Err("UI tree exceeds depth limit".into());
				}
				if let Some(n) = self.node(k) {
					if doc.node(n).tag() != Some(tag) || doc.parent(n) != Some(parent) {
						return Err(format!("conflicting UI key: {k}"));
					}
					continue;
				}
				if self.nodes.len() >= MAX_NODES {
					return Err("UI node budget exceeded".into());
				}
				let node = doc.create(tag);
				doc.append(parent, node);
				doc.set_state(node, events::KeyOf(Rc::from(k)));
				self.nodes.insert(k.into(), Bound::new(node));
				continue;
			}
			if matches!(op, UiOp::Remove(_) | UiOp::Insert(..))
				&& self.nodes.get(k).is_some_and(|b| b.primitives.row)
			{
				return Err(format!("rows are placed and retired by their list: {k}"));
			}
			if let UiOp::Remove(k) = op {
				if let Some(n) = self.nodes.get(k.as_str()).map(|b| b.node) {
					self.release_under(doc, n);
					let n = self.nodes.remove(k).unwrap();
					self.retire(doc, n);
					self.reap(doc);
				}
				continue;
			}
			if let UiOp::Insert(_, p, before) = op {
				let n = self.node(k).ok_or("unknown inserted node")?;
				let p = if p.is_empty() {
					self.root
				} else {
					self.node(p).ok_or("unknown UI parent")?
				};
				let before = before
					.as_ref()
					.map(|b| self.node(b).ok_or("unknown insertion point"))
					.transpose()?;
				if doc.inclusive_ancestors(p).any(|a| a == n)
					|| before.is_some_and(|b| doc.parent(b) != Some(p))
				{
					return Err("invalid insertion point".into());
				}
				if before != Some(n) {
					doc.insert_before(p, n, before);
				}
				continue;
			}
			if self.primitive(doc, op)? || self.interaction(doc, op)? {
				continue;
			}
			let b = self
				.nodes
				.get_mut(k)
				.ok_or_else(|| format!("unknown UI key: {k}"))?;
			let n = b.node;
			match op {
				UiOp::Text(_, v) => {
					if holds_elements(doc, n) {
						return Err(format!("text would replace child elements: {k}"));
					}
					doc.set_text(n, v);
				},
				UiOp::Attr(_, name, v) => {
					if name.len() > 128
						|| name.eq_ignore_ascii_case("src")
						|| name.eq_ignore_ascii_case("style")
						|| name.to_ascii_lowercase().ends_with("href") && !v.starts_with('#')
					{
						return Err(format!("unsupported resource attribute: {name}"));
					}
					let mut external = false;
					let _ = aiden_ui::css::rewrite_urls(v, &mut |url| {
						external |= !url.starts_with('#');
						None
					});
					if external {
						return Err("external UI resource URL".into());
					}
					if name.starts_with("--") {
						doc.style(n).var(name, v.as_str());
					} else {
						doc.set_attr(n, name, v.clone());
					}
				},
				UiOp::Classes(_, v) => {
					if b.classes != *v {
						for old in b.classes.split_ascii_whitespace() {
							doc.remove_class(n, old);
						}
						for c in v.split_ascii_whitespace() {
							doc.add_class(n, c);
						}
						b.classes.clone_from(v);
					}
				},
				UiOp::Field(_, v) => {
					if !matches!(doc.node(n).tag(), Some(Tag::Input | Tag::Textarea)) {
						return Err("field requires input or textarea".into());
					}
					doc.sync_input_value(n, None, v);
				},
				UiOp::Unset(_, attr) => {
					if attr.starts_with("--") {
						doc.style(n).clear_var(attr);
					} else {
						doc.remove_attr(n, attr);
					}
				},
				UiOp::Fragment(_) => doc.set_retention(n, Retention::FRAGMENT),
				UiOp::Scroll(_, x, y) => doc.set_scroll(n, *x as f32, *y as f32),
				UiOp::Debounce(_, delay) => {
					if !matches!(doc.node(n).tag(), Some(Tag::Input | Tag::Textarea)) {
						return Err("debounce requires a field".into());
					}
					b.debounce.get_or_insert_default().borrow_mut().delay = *delay;
				},
				_ => unreachable!("structural, primitive and interaction ops handled first"),
			}
		}
		self.repin(doc);
		Ok(())
	}

	/// Retire the subtree and release borrowed native leaves.
	pub fn unmount(self, doc: &mut Document) {
		self.release_rows(doc);
		if doc.contains(self.root) {
			doc.remove(self.root);
		}
	}
}
