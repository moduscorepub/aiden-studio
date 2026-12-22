//! Memory: what the inspected document holds.
//!
//! A snapshot taken on request ([`Request::Snapshot`]) counts its nodes
//! (elements, text, pseudo-element boxes; attached to the root or not),
//! per-tag counts, event listeners,
//! images, stylesheets and `@keyframes`, and the roots of detached subtrees
//! (nodes still in the arena but cut off from the document: leaks when they
//! pile up). The devtools' own overlay is left out. Each snapshot is
//! compared with the one before it. It also holds what the renderer drawing
//! the document held on the GPU then ([`GpuSnapshot`]): its canvases by
//! kind and the largest by the element each draws.

pub mod view;

use std::borrow::Cow;

use aiden_hash::{HashMap, HashSet};
use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, NodeKind, gfx::CanvasMemory};

use crate::{agent::Cx, node};

/// Detached roots a snapshot lists (largest first).
const ROOTS: usize = 200;
/// Fragment canvases a snapshot lists (largest first).
const CANVASES: usize = 40;

/// One tag's count in a [`Snapshot`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TagCount {
	/// The tag's name (`div`).
	#[serde(deserialize_with = "node::tag_name")]
	pub tag:      Cow<'static, str>,
	/// Elements with it.
	pub count:    usize,
	/// Of those, how many are detached.
	pub detached: usize,
}

/// The root of a detached subtree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Detached {
	/// The root node.
	pub node:        NodeId,
	/// Nodes in its subtree (itself included).
	pub size:        usize,
	/// `div.card` (see [`node::describe`]).
	pub description: String,
	/// Its text content, shortened.
	pub text:        String,
}

/// A fragment canvas in a [`GpuSnapshot`]: the GPU memory one element's
/// retained recording holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GpuCanvas {
	/// The element it draws (`None`: a recording no element of the
	/// document records, such as a tab's still).
	pub node:        Option<NodeId>,
	/// `div.tv-block` (see [`node::describe`]), or what draws it.
	pub description: String,
	/// Its frame target, device px.
	pub px:          [u32; 2],
	/// The last window frame drew it.
	pub on_screen:   bool,
	/// It records only a window of its element around what shows
	/// ([`aiden_ui::retention::Recording::Windowed`]).
	pub windowed:    bool,
	/// What it holds.
	pub bytes:       CanvasMemory,
}

/// The GPU memory the renderer drawing the document held at a snapshot
/// ([`aiden_ui::gfx::Renderer::memory`]), in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GpuSnapshot {
	/// What the device holds for the whole process, driver padding and
	/// drawables included (`None` off Metal).
	pub device:      Option<u64>,
	/// The window's own canvas.
	pub root:        CanvasMemory,
	/// Side renders' canvases.
	pub scratch:     CanvasMemory,
	/// Fragment canvases the last frame drew.
	pub shown:       CanvasMemory,
	/// Fragment canvases kept warm for when they show again.
	pub hidden:      CanvasMemory,
	/// Free targets kept for any canvas to take.
	pub recycler:    u64,
	/// The glyph atlas.
	pub glyphs:      u64,
	/// Uploaded images.
	pub images:      u64,
	/// Freed image textures kept for reuse.
	pub free_images: u64,
	/// Fragment canvases holding the most, largest first.
	pub largest:     Vec<GpuCanvas>,
}

impl GpuSnapshot {
	/// Every canvas's memory together.
	pub fn canvases(&self) -> CanvasMemory {
		let mut all = self.root;
		for group in [&self.scratch, &self.shown, &self.hidden] {
			all.add(group);
		}
		all
	}

	/// Everything the renderer counts.
	pub fn counted(&self) -> u64 {
		self.canvases().total() + self.recycler + self.glyphs + self.images + self.free_images
	}

	/// What holds the counted bytes, by kind's translation key.
	pub fn kinds(&self) -> [(&'static str, u64); 9] {
		let c = self.canvases();
		[
			("memory.frame_targets", c.frames),
			("memory.layer_caches", c.cache),
			("memory.pool_targets", c.pool),
			("memory.free_targets", self.recycler),
			("memory.glyph_atlas", self.glyphs),
			("memory.images", self.images + self.free_images),
			("memory.frame_data", c.frame_data),
			("memory.backdrops", c.backdrops),
			("memory.msaa", c.msaa),
		]
	}

	/// What the device holds beyond the renderer's count: drawables, models,
	/// the driver's own (`None` off Metal).
	pub fn uncounted(&self) -> Option<u64> {
		self.device.map(|d| d.saturating_sub(self.counted()))
	}
}

/// What the inspected document held at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Snapshot {
	/// Which snapshot this is (1 for the first).
	pub id:           u32,
	/// Live nodes, overlay excluded.
	pub nodes:        usize,
	/// Elements (pseudo-element boxes excluded).
	pub elements:     usize,
	/// Text nodes.
	pub texts:        usize,
	/// Boxes the style stage generates for `::before`, `::after`, `::marker`,
	/// and the text inside them.
	pub pseudo:       usize,
	/// Nodes connected to the document root.
	pub attached:     usize,
	/// Nodes cut off from it.
	pub detached:     usize,
	/// Elements per tag, most frequent first.
	pub tags:         Vec<TagCount>,
	/// Event handlers on attached elements.
	pub listeners:    usize,
	/// Attached elements with at least one handler.
	pub listening:    usize,
	/// Registered images.
	pub images:       usize,
	/// Their pixel bytes.
	pub image_bytes:  u64,
	/// Stylesheets (the user-agent sheet included).
	pub sheets:       usize,
	/// Rules they filed.
	pub rules:        usize,
	/// Their source text, in bytes.
	pub source_bytes: usize,
	/// Registered `@keyframes` names.
	pub keyframes:    usize,
	/// Roots of detached subtrees, largest first (at most 200).
	pub roots:        Vec<Detached>,
	/// Detached roots in all (the list may be shortened).
	pub root_count:   usize,
	/// The GPU memory of the renderer drawing it (`None` without one).
	pub gpu:          Option<GpuSnapshot>,
}

impl Snapshot {
	/// The count of `tag`, 0 when it has none.
	pub fn tag(&self, tag: &str) -> usize {
		self
			.tags
			.iter()
			.find(|t| t.tag == tag)
			.map_or_default(|t| t.count)
	}
}

/// What the Memory panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// The latest snapshot.
	pub current:  Option<Snapshot>,
	/// The one before it, for the deltas.
	pub previous: Option<Snapshot>,
}

/// What the Memory panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Takes a snapshot.
	Snapshot,
	/// Forgets the snapshots.
	Clear,
}

/// The agent's Memory state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// Snapshots taken so far.
	taken: u32,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Snapshot => {
			state.taken += 1;
			let mut snapshot = take(cx);
			snapshot.id = state.taken;
			model.previous = model.current.replace(snapshot);
		},
		Request::Clear => {
			model.current = None;
			model.previous = None;
		},
	}
	cx.bump(&mut model.version);
}

/// Snapshots are taken on request only.
pub(crate) const fn publish(_state: &mut State, _cx: &mut Cx<'_>, _model: &mut Model) {}

/// Walks the inspected document into a [`Snapshot`].
fn take(cx: &mut Cx<'_>) -> Snapshot {
	let overlay = cx.core.overlay.root();
	let doc = cx.target.document();
	let skip: HashSet<NodeId> = overlay
		.map_or_default(|root| subtree(doc, root))
		.into_iter()
		.collect();
	let attached: HashSet<NodeId> = subtree(doc, doc.root())
		.into_iter()
		.filter(|n| !skip.contains(n))
		.collect();
	let mut out = Snapshot::default();
	let mut tags: HashMap<&'static str, (usize, usize)> = HashMap::default();
	let mut roots = Vec::new();
	let mut listening = Vec::new();
	for (id, n) in doc.nodes.iter() {
		if skip.contains(&id) {
			continue;
		}
		out.nodes += 1;
		let on = attached.contains(&id);
		if on {
			out.attached += 1;
		} else {
			out.detached += 1;
			if n.parent.is_none() {
				roots.push(id);
			}
		}
		match &n.kind {
			NodeKind::Text(_) if n.parent.is_some_and(|p| doc.node(p).pseudo.is_some()) => {
				out.pseudo += 1;
			},
			NodeKind::Text(_) => out.texts += 1,
			NodeKind::Element(_) if n.pseudo.is_some() => out.pseudo += 1,
			NodeKind::Element(tag) => {
				out.elements += 1;
				let entry = tags.entry(tag.name()).or_default();
				entry.0 += 1;
				if !on {
					entry.1 += 1;
				}
				if on {
					listening.push(id);
				}
			},
		}
	}
	out.tags = tags
		.into_iter()
		.map(|(tag, (count, detached))| TagCount { tag: tag.into(), count, detached })
		.collect();
	out.tags
		.sort_by(|a, b| b.count.cmp(&a.count).then(a.tag.cmp(&b.tag)));
	out.images = doc.images.len();
	out.image_bytes = doc
		.images
		.values()
		.map(|image| {
			let pixels = u64::from(image.size[0]) * u64::from(image.size[1]);
			pixels * u64::try_from(image.format.bytes_per_pixel()).unwrap_or(4)
		})
		.sum();
	for sheet in doc.sheets() {
		out.sheets += 1;
		out.rules += sheet.rules;
		out.source_bytes += sheet.source.len();
	}
	out.keyframes = doc.styles().keyframes_len();
	let mut sized: Vec<(NodeId, usize)> = roots
		.into_iter()
		.map(|root| (root, subtree(doc, root).len()))
		.collect();
	sized.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
	out.root_count = sized.len();
	out.roots = sized
		.into_iter()
		.take(ROOTS)
		.map(|(root, size)| Detached {
			node: root,
			size,
			description: node::describe(doc, root),
			text: short(&doc.text_content(root)),
		})
		.collect();
	for element in listening {
		let n = cx.target.listeners(element).len();
		if n > 0 {
			out.listeners += n;
			out.listening += 1;
		}
	}
	out.gpu = cx.target.gpu_memory(CANVASES).map(|m| {
		let doc = cx.target.document();
		gpu(doc, m)
	});
	out
}

/// `memory` as a snapshot shows it: each listed canvas named by the element
/// that records it.
fn gpu(doc: &Document, memory: aiden_window::GpuMemory) -> GpuSnapshot {
	let roots = doc.fragment_roots();
	let m = memory.renderer;
	let largest = m
		.largest
		.iter()
		.take(CANVASES)
		.map(|f| {
			let root = roots
				.iter()
				.find(|(_, id, _)| *id == f.id)
				.filter(|(node, ..)| doc.contains(*node));
			GpuCanvas {
				node:        root.map(|r| r.0),
				description: root
					.map_or_else(|| tr!("memory.no_element").into_owned(), |r| node::describe(doc, r.0)),
				px:          f.px,
				on_screen:   f.on_screen,
				windowed:    root.is_some_and(|r| r.2),
				bytes:       f.bytes,
			}
		})
		.collect();
	GpuSnapshot {
		device: memory.device,
		root: m.root,
		scratch: m.scratch,
		shown: m.shown,
		hidden: m.hidden,
		recycler: m.recycler,
		glyphs: m.glyphs,
		images: m.images,
		free_images: m.free_images,
		largest,
	}
}

/// `root` and every node under it.
fn subtree(doc: &Document, root: NodeId) -> Vec<NodeId> {
	let mut out = Vec::new();
	if !doc.contains(root) {
		return out;
	}
	let mut stack = vec![root];
	while let Some(node) = stack.pop() {
		out.push(node);
		stack.extend(doc.children(node).iter().rev());
	}
	out
}

/// `text` with runs of whitespace collapsed, cut at 60 characters.
fn short(text: &str) -> String {
	let mut out = String::new();
	for word in text.split_whitespace() {
		if !out.is_empty() {
			out.push(' ');
		}
		out.push_str(word);
		if out.chars().count() > 60 {
			let cut: String = out.chars().take(60).collect();
			return format!("{cut}…");
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use aiden_ui::{EventKind, Tag};
	use aiden_window::Driver as _;

	use super::Request;
	use crate::{Request as Top, link::Highlight, testing::Pair};

	#[test]
	fn a_snapshot_counts_nodes_tags_and_listeners_without_the_overlay() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let body = doc.body();
		let list = doc.create(Tag::Ul);
		doc.append(body, list);
		for i in 0..3 {
			let item = doc.create(Tag::Li);
			doc.append_text(item, &format!("item {i}"));
			doc.append(list, item);
		}
		p.target.app.ui.on(list, EventKind::Click, |_, _| {});
		// The highlight draws the overlay, which no count may include.
		p.send(Top::Highlight(Some(Highlight::Rect {
			rect:  aiden_math::Rect::new(0.0, 0.0, 10.0, 10.0),
			label: "x".into(),
		})));
		p.settle();
		let overlay = p
			.target
			.document()
			.query_all("[data-devtools=overlay] *")
			.unwrap();
		assert!(!overlay.is_empty(), "the overlay is drawn");
		p.send(Top::Memory(Request::Snapshot));
		p.settle();
		let model = p.front.model();
		let s = model.memory.current.as_ref().expect("a snapshot");
		assert_eq!(s.tag("li"), 3);
		assert_eq!(s.tag("ul"), 1);
		assert_eq!(s.texts, 3);
		assert_eq!(s.tag("div"), 0, "the overlay's divs are left out");
		assert_eq!((s.detached, s.root_count), (0, 0));
		assert_eq!(s.attached, s.nodes);
		assert_eq!(s.listeners, 1);
		assert_eq!(s.listening, 1);
		assert!(s.sheets >= 1, "the user-agent sheet");
	}

	#[test]
	fn detached_subtrees_are_found_and_compared_with_the_last_snapshot() {
		let mut p = Pair::default();
		p.send(Top::Memory(Request::Snapshot));
		p.settle();
		let doc = p.target.document();
		let card = doc.create(Tag::Section);
		doc.add_class(card, "card");
		let child = doc.create(Tag::P);
		doc.append_text(child, "kept alive");
		doc.append(card, child);
		let body = doc.body();
		let attached = doc.create(Tag::Div);
		doc.append(body, attached);
		p.send(Top::Memory(Request::Snapshot));
		p.settle();
		let model = p.front.model();
		let (now, before) =
			(model.memory.current.as_ref().unwrap(), model.memory.previous.as_ref().unwrap());
		assert_eq!((before.id, now.id), (1, 2));
		assert_eq!(now.detached, 3, "the section, its paragraph and its text");
		assert_eq!(now.root_count, 1);
		let root = &now.roots[0];
		assert_eq!(root.node, card);
		assert_eq!(root.size, 3);
		assert_eq!(root.description, "section.card");
		assert_eq!(root.text, "kept alive");
		assert_eq!(
			now.tags
				.iter()
				.find(|t| t.tag == "section")
				.unwrap()
				.detached,
			1
		);
		assert_eq!(now.tag("div") - before.tag("div"), 1);
		assert_eq!(now.nodes - before.nodes, 4);
	}

	/// A snapshot names each listed canvas by the element recording it
	/// (a recording no element records, by none) and counts what the device
	/// holds beyond the renderer's count as not counted.
	#[test]
	fn gpu_canvases_are_named_by_their_elements() {
		use aiden_ui::gfx::{CanvasMemory, FragmentId, FragmentMemory, Memory};
		use aiden_window::GpuMemory;
		let mut p = Pair::default();
		let doc = p.target.document();
		let pane = doc.create(Tag::Section);
		doc.add_class(pane, "pane");
		let body = doc.body();
		doc.append(body, pane);
		doc.set_retention(pane, aiden_ui::Retention::WINDOWED);
		let id = doc.fragment_roots()[0].1;
		let canvas = |id, frames| FragmentMemory {
			id,
			px: [800, 600],
			scale: 1.0,
			on_screen: true,
			bytes: CanvasMemory { count: 1, frames, ..CanvasMemory::default() },
		};
		let shown = CanvasMemory { count: 2, frames: 3_000, ..CanvasMemory::default() };
		p.target.gpu = Some(GpuMemory {
			renderer: Memory {
				shown,
				glyphs: 500,
				largest: vec![canvas(id, 2_000), canvas(FragmentId::next(), 1_000)],
				..Memory::default()
			},
			device:   Some(10_000),
		});
		p.send(Top::Memory(Request::Snapshot));
		p.settle();
		let model = p.front.model();
		let gpu = model
			.memory
			.current
			.as_ref()
			.unwrap()
			.gpu
			.as_ref()
			.expect("gpu memory");
		let [named, still] = [&gpu.largest[0], &gpu.largest[1]];
		assert_eq!((named.node, named.description.as_str()), (Some(pane), "section.pane"));
		assert!(named.windowed);
		assert_eq!((still.node, still.description.as_str()), (None, "(no element)"));
		assert_eq!(gpu.counted(), 3_500);
		let kinds = gpu.kinds();
		let of = |kind: &str| kinds.iter().find(|(k, _)| *k == kind).unwrap().1;
		assert_eq!(of("memory.frame_targets"), 3_000);
		assert_eq!(gpu.uncounted(), Some(6_500));
	}
}
