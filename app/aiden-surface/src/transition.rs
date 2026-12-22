//! Layout transitions: the common props `transition`, `transitionMs` and
//! `motionKey` (`docs/src/elements/index.md`).
//!
//! A node whose `transition` is `"layout"` is a container. Its descendants
//! with a `motionKey` (those of a nested container are that one's) are its
//! keyed boxes, known by that key whatever parent they sit under: a node the
//! program rebuilds under another parent (a new id, a new element) is the
//! same box. Boxes are in the container's px (its border box's top-left).
//!
//! When a sync changes the document, [`before`] takes the box each keyed
//! node shows (one a run under way moves: where the run shows it now,
//! [`LayoutRun::current`]). A keyed element the sync lets go of is held
//! ([`leave`]) until [`collect`] lists the boxes drawn now: one whose key
//! came back elsewhere in its container goes at once (its new element
//! travels), one whose key is gone fades out laid over the container where
//! it showed (`.sf-leaving`: out of flow, inert, hidden from assistive
//! technology). Once the host laid the frame out, [`play`] has every keyed
//! box travel from the box it showed to its new layout box on `transform`
//! alone (a translation and a scale, its other element children
//! counter-scaled so text keeps its size), and new keys fade in where they
//! are. An update landing mid-run starts the next run from where the boxes
//! show. Keys drawn twice in one container animate none of them (logged
//! once per key). A view out of sight runs nothing
//! ([`State::out_of_sight`]).
//!
//! The document is current at once: ids, events, focus and the DOM are the
//! new view's; only what is painted catches up.

use aiden_hash::{HashMap, HashSet};
use aiden_kit::motion::{
	Keyframe,
	layout::{self, Carrier, LAYOUT_MS, LAYOUT_MS_MAX, LayoutRun, Travel},
	origin, timing,
};
use aiden_term::{Document, Node, surface::EpochId};
use aiden_ui::{
	Document as UiDocument, ExitTransition, InlineStyle, NodeId, NodeKind,
	anim::{AnimId, Fill},
	css::{Length, Property, TimingFunction, Transform},
	gfx::Rect,
};

use crate::{
	props::Props,
	view::{Cx, State},
};

/// The view's layout transitions.
#[derive(Default)]
pub struct Transitions {
	/// Containers drawn, by node id.
	containers: HashSet<String>,
	/// Drawn nodes' `motionKey`s, by node id.
	keys:       HashMap<String, String>,
	/// What [`collect`] listed, by container id.
	scopes:     HashMap<String, Scope>,
	/// The container id and key of each keyed element [`collect`] listed.
	owners:     HashMap<NodeId, (String, String)>,
	/// The boxes [`before`] took, by container id then key, until [`play`].
	before:     Option<HashMap<String, HashMap<String, Rect>>>,
	/// Keyed elements the sync let go of ([`leave`]): container id, key and
	/// element.
	held:       Vec<(String, String, NodeId)>,
	/// Runs under way, by container id.
	runs:       HashMap<String, Run>,
	/// Duplicate keys logged, by container id and key.
	warned:     HashSet<(String, String)>,
	/// The document version [`collect`] last listed.
	version:    Option<EpochId>,
}

impl Transitions {
	/// Whether a change waits for [`play`].
	pub const fn pending(&self) -> bool {
		self.before.is_some()
	}

	/// Drops a change waiting for [`play`] (the view shows nothing to move).
	pub fn skip(&mut self) {
		self.before = None;
	}

	/// Whether element `el` is a container's keyed box, which its runs move
	/// ([`collect`]).
	pub fn keyed(&self, el: NodeId) -> bool {
		self.owners.contains_key(&el)
	}
}

/// A container as [`collect`] listed it.
struct Scope {
	/// Its element.
	el:         NodeId,
	/// Its `transitionMs`.
	ms:         f64,
	/// Its keyed elements by key, keys drawn twice left out.
	keyed:      HashMap<String, NodeId>,
	/// Keys drawn more than once.
	duplicates: HashSet<String>,
}

/// A container's run under way.
struct Run {
	/// Its travels and clock.
	layout: LayoutRun<String>,
	/// Its animations, counter-scales included.
	anims:  Vec<AnimId>,
}

/// Whether `node` is a container, and its duration (ms).
fn container_ms(node: &Node) -> Option<f64> {
	let p = Props(node.props());
	(p.str("transition") == Some("layout")).then(|| {
		p.num("transitionMs")
			.map_or(LAYOUT_MS, |ms| ms.clamp(0.0, LAYOUT_MS_MAX))
	})
}

/// Records `node`'s transition props when [`crate::view`] applies its common
/// props; true when it is a container (its element holds leaving boxes:
/// `.sf-transition`).
pub fn note(st: &mut State, node: &Node) -> bool {
	let t = &mut st.chrome.transitions;
	let id = node.id();
	let container = container_ms(node).is_some();
	if container {
		if !t.containers.contains(id) {
			t.containers.insert(id.to_owned());
		}
	} else {
		t.containers.remove(id);
	}
	match Props(node.props())
		.str("motionKey")
		.filter(|k| !k.is_empty())
	{
		Some(key) if t.keys.get(id).is_some_and(|k| k == key) => {},
		Some(key) => {
			t.keys.insert(id.to_owned(), key.to_owned());
		},
		None => {
			t.keys.remove(id);
		},
	}
	container
}

/// Forgets dropped node `id`.
pub fn forget(st: &mut State, id: &str) {
	st.chrome.transitions.containers.remove(id);
	st.chrome.transitions.keys.remove(id);
}

/// `r` in the px of a container whose border box is at `origin`.
fn local(r: Rect, origin: Rect) -> Rect {
	r - origin.origin()
}

/// Element `el`'s laid-out box (window px), when it has a size.
fn sized(ui: &UiDocument, el: NodeId) -> Option<Rect> {
	if !ui.contains(el) || !ui.node(el).layout().has_box {
		return None;
	}
	Some(ui.rect_now(el).raw()).filter(|r| r.w > 0.0 && r.h > 0.0)
}

/// Takes the boxes the keyed nodes show before the sync changes the
/// document (see the module docs). Reads the layout as last flushed.
pub fn before(cx: &mut Cx<'_>) {
	let ui = &*cx.ui;
	let version = Some(cx.surface.doc().epoch());
	let off = cx.st.out_of_sight();
	let t = &mut cx.st.chrome.transitions;
	if t.scopes.is_empty() || t.before.is_some() || t.version == version || off {
		return;
	}
	let now = ui.now;
	let mut all = HashMap::default();
	for (id, scope) in &t.scopes {
		let Some(origin) = sized(ui, scope.el) else {
			continue;
		};
		let run = t.runs.get(id).filter(|r| r.layout.active(now));
		let boxes = scope
			.keyed
			.iter()
			.filter_map(|(key, &el)| {
				let shown = match run.and_then(|r| r.layout.current(key, now)) {
					Some(shown) => shown,
					None => local(sized(ui, el)?, origin),
				};
				(shown.w > 0.0 && shown.h > 0.0).then(|| (key.clone(), shown))
			})
			.collect();
		all.insert(id.clone(), boxes);
	}
	t.before = Some(all);
}

/// Holds keyed element `el`, which the sync lets go of, for [`collect`]:
/// true when it is held (the caller leaves it alone).
pub fn leave(ui: &mut UiDocument, st: &mut State, el: NodeId) -> bool {
	let t = &mut st.chrome.transitions;
	if t.before.is_none() || ui.parent(el).is_none() {
		return false;
	}
	let Some((scope, key)) = t.owners.get(&el) else {
		return false;
	};
	t.held.push((scope.clone(), key.clone(), el));
	ui.lift(el);
	true
}

/// The nearest container above node `id`.
fn container_of<'a>(doc: &Document, containers: &'a HashSet<String>, id: &str) -> Option<&'a str> {
	let mut at = doc.get(id)?.parent();
	while let Some(parent) = at {
		if let Some(found) = containers.get(parent) {
			return Some(found.as_str());
		}
		at = doc.get(parent)?.parent();
	}
	None
}

/// Lists the containers and keyed boxes drawn now, once a sync drew the
/// regions or a fit mounted `main`'s window, and settles the held elements
/// (see the module docs).
pub fn collect(cx: &mut Cx<'_>) {
	let doc = cx.surface.doc();
	let off = cx.st.out_of_sight();
	let t = &mut cx.st.chrome.transitions;
	t.version = Some(doc.epoch());
	if t.containers.is_empty() && t.scopes.is_empty() && t.held.is_empty() && t.runs.is_empty() {
		return;
	}
	let mut scopes: HashMap<String, Scope> = t
		.containers
		.iter()
		.filter_map(|id| {
			let el = cx.st.nodes.get(id)?.el;
			let ms = container_ms(doc.get(id)?)?;
			Some((id.clone(), Scope {
				el,
				ms,
				keyed: HashMap::default(),
				duplicates: HashSet::default(),
			}))
		})
		.collect();
	for (id, key) in &t.keys {
		let Some(m) = cx.st.nodes.get(id) else {
			continue;
		};
		let Some(scope) = container_of(doc, &t.containers, id).and_then(|c| scopes.get_mut(c)) else {
			continue;
		};
		if scope.duplicates.contains(key) {
			continue;
		}
		if scope.keyed.insert(key.clone(), m.el).is_some() {
			scope.keyed.remove(key);
			scope.duplicates.insert(key.clone());
		}
	}
	t.owners.clear();
	for (id, scope) in &scopes {
		for key in &scope.duplicates {
			if t.warned.insert((id.clone(), key.clone())) {
				tracing::warn!(
					container = %id,
					key = %key,
					"duplicate motionKey: none of them animates"
				);
			}
		}
		for (key, &el) in &scope.keyed {
			t.owners.insert(el, (id.clone(), key.clone()));
		}
	}
	// A change under way: the runs it interrupts stop now (`before` took
	// where they show), so what the host lays out next measures as is.
	let ui = &mut *cx.ui;
	if t.before.is_some() || off {
		for (_, run) in t.runs.drain() {
			for anim in run.anims {
				ui.anim_cancel(anim);
			}
		}
	}
	// A container gone (or no longer one) lets its run play out unwatched.
	t.runs.retain(|id, _| scopes.contains_key(id));
	let mut lingering = Vec::new();
	for (scope_id, key, el) in std::mem::take(&mut t.held) {
		let scope = scopes.get(&scope_id);
		let from = t
			.before
			.as_ref()
			.and_then(|all| all.get(&scope_id))
			.and_then(|boxes| boxes.get(&key));
		match (scope, from) {
			(Some(scope), Some(&from))
				if !off
					&& scope.ms > 0.0
					&& !scope.keyed.contains_key(&key)
					&& !scope.duplicates.contains(&key)
					&& ui.contains(scope.el) =>
			{
				lingering.push((el, scope.el, from, scope.ms));
			},
			// Its key came back elsewhere (its new element travels), or
			// nothing fades.
			_ => ui.remove(el),
		}
	}
	t.scopes = scopes;
	for (el, container, from, ms) in lingering {
		fade_out(cx.ui, cx.st, el, container, from, ms);
	}
}

/// Lays held element `el` over `container` where it showed (`from`, the
/// container's px) and has the engine fade it out over `ms`, inert, and
/// remove it ([`ExitTransition::fade`]): placement leaves an exiting
/// element where it is.
fn fade_out(
	ui: &mut UiDocument,
	st: &mut State,
	el: NodeId,
	container: NodeId,
	from: Rect,
	ms: f64,
) {
	// Absolute boxes are placed from the padding box.
	let border = ui.node(container).layout().border;
	let (top, left) = (border.top, border.left);
	ui.remove_attr(el, "data-id");
	ui.set_attr(el, "aria-hidden", "true");
	ui.add_class(el, "sf-ghost");
	ui.add_class(el, "sf-leaving");
	ui.set_style(
		el,
		InlineStyle::new()
			.with(Property::Left, Length::Px(st.css(from.x - left)))
			.with(Property::Top, Length::Px(st.css(from.y - top)))
			.with(Property::Width, Length::Px(st.css(from.w)))
			.with(Property::Height, Length::Px(st.css(from.h))),
	);
	ui.append(container, el);
	ui.exit_node(el, ExitTransition::fade(ms));
}

/// One keyed box of a run.
struct Mover {
	/// Its element.
	el:      NodeId,
	/// Its travel.
	travel:  Travel,
	/// What carries it.
	carrier: Carrier,
	/// It is new: it fades in.
	enters:  bool,
}

/// Plays the change [`before`] took, now that the host laid it out (see the
/// module docs).
pub fn play(cx: &mut Cx<'_>) {
	let Some(before) = cx.st.chrome.transitions.before.take() else {
		return;
	};
	if cx.st.out_of_sight() {
		return;
	}
	// Window px into the regions' px, which transforms move by.
	let unzoom = f64::from(cx.st.css(1.0));
	let ui = &mut *cx.ui;
	let t = &mut cx.st.chrome.transitions;
	let now = ui.now;
	// Containers keyed in an outer one move but keep their new size: their
	// own boxes travel inside them unscaled.
	let containers: HashSet<NodeId> = t.scopes.values().map(|s| s.el).collect();
	let mut plays = Vec::new();
	for (id, scope) in &t.scopes {
		let Some(was) = before.get(id) else {
			continue;
		};
		if scope.ms <= 0.0 {
			continue;
		}
		let Some(origin) = sized(ui, scope.el) else {
			continue;
		};
		let after: Vec<(String, Rect)> = scope
			.keyed
			.iter()
			.filter_map(|(key, &el)| Some((key.clone(), local(sized(ui, el)?, origin))))
			.collect();
		let plan = layout::plan(was, &after);
		if plan.enters.is_empty() && plan.moves.iter().all(|(_, travel)| travel.is_still()) {
			continue;
		}
		let mut travels: HashMap<NodeId, (String, Travel, bool)> = HashMap::default();
		for (key, mut travel) in plan.moves {
			let el = scope.keyed[&key];
			if containers.contains(&el) {
				travel.from.w = travel.to.w;
				travel.from.h = travel.to.h;
			}
			travels.insert(el, (key, travel, false));
		}
		for (key, at) in plan.enters {
			travels.insert(scope.keyed[&key], (key, Travel::still(at), true));
		}
		let movers: Vec<Mover> = travels
			.iter()
			.map(|(&el, &(_, travel, enters))| {
				let mut below = el;
				let mut carrier = Carrier::Still;
				for a in ui.ancestors(el) {
					if a == scope.el {
						break;
					}
					if let Some((_, p, _)) = travels.get(&a) {
						carrier = if below == el {
							Carrier::Child(*p)
						} else {
							sized(&*ui, below)
								.map_or(Carrier::Child(*p), |w| Carrier::Below(*p, local(w, origin)))
						};
						break;
					}
					below = a;
				}
				Mover { el, travel, carrier, enters }
			})
			.collect();
		let run = travels
			.into_values()
			.map(|(key, travel, _)| (key, travel))
			.collect();
		plays.push((id.clone(), scope.ms, movers, run));
	}
	for (id, ms, movers, run) in plays {
		let anims = animate(ui, &movers, ms, unzoom);
		t.runs
			.insert(id, Run { layout: LayoutRun::new(now, ms, run), anims });
	}
}

/// Starts a run's animations: each mover's transform (and fade), and the
/// counter-scale of the other element children of each that scales.
fn animate(ui: &mut UiDocument, movers: &[Mover], ms: f64, unzoom: f64) -> Vec<AnimId> {
	let samples = layout::samples(ms);
	let at = timing(ms, TimingFunction::Linear, Fill::None);
	let moving: HashSet<NodeId> = movers.iter().map(|m| m.el).collect();
	let mut anims = Vec::new();
	for m in movers {
		let places: Vec<_> = samples
			.iter()
			.map(|&e| layout::place(m.travel, m.carrier, e))
			.collect();
		let idle = places.iter().all(|(offset, scale)| {
			offset.x.abs() < 0.25
				&& offset.y.abs() < 0.25
				&& (scale.x - 1.0).abs() < 1e-4
				&& (scale.y - 1.0).abs() < 1e-4
		});
		if !idle || m.enters {
			let keys = places.iter().zip(&samples).map(|((offset, scale), &e)| {
				let frame = Keyframe::new()
					.set(Property::TransformOrigin, origin(0.0, 0.0))
					.set(Property::Transform, [
						Transform::translate(offset.x * unzoom, offset.y * unzoom),
						Transform::scale3d(scale.x as f32, scale.y as f32, 1.0),
					]);
				if m.enters {
					frame.set(Property::Opacity, e)
				} else {
					frame
				}
			});
			anims.push(ui.animate(m.el, keys.collect(), at));
		}
		if !m.travel.resizes() {
			continue;
		}
		let counter: Vec<_> = samples
			.iter()
			.map(|&e| {
				let scale = m.travel.scale(e);
				Keyframe::new()
					.set(Property::TransformOrigin, origin(0.0, 0.0))
					.set(
						Property::Transform,
						Transform::scale3d((1.0 / scale.x) as f32, (1.0 / scale.y) as f32, 1.0),
					)
			})
			.collect();
		let kids: Vec<NodeId> = ui
			.children(m.el)
			.iter()
			.copied()
			.filter(|&c| {
				let node = ui.node(c);
				node.pseudo.is_none() && !matches!(node.kind, NodeKind::Text(_)) && !moving.contains(&c)
			})
			.collect();
		for kid in kids {
			anims.push(ui.animate(kid, counter.clone(), at));
		}
	}
	anims
}
