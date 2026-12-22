//! External render nodes ([`Scene::node`](crate::Scene::node)): GPU work an
//! app encodes itself, rendered offscreen into an image the draw composites
//! like [`Scene::image`](crate::Scene::image) (`aiden-model`'s 3D views).
//! A render is kept while the node's [`RenderNode::version`] and the draw's
//! device size and scale hold; otherwise the node uploads
//! ([`RenderNode::prepare`]) while its canvas plans, on the caller's thread,
//! and encodes ([`RenderNode::encode`]) ahead of the canvas's passes, so
//! every canvas samples finished renders in the same submission. A node
//! draws with gfx's own GPU layer ([`gpu`]).
//!
//! Nodes of one kind keep what they share per renderer (pipelines, uploads
//! several nodes draw, attachments) in a [`NodeState`] the renderer holds
//! ([`NodeUpload::state`]), told of every frame start so it can let go of
//! what went undrawn.

use std::{
	any::{Any, TypeId},
	sync::{Arc, Weak},
};

use aiden_hash::HashMap;

use crate::{
	Gpu,
	canvas::Canvas,
	damage::mix,
	gpu::{self, Format},
	renderer::{Shared, TARGET_FORMAT},
	scene::Scene,
};

/// Frames a node's renders survive without being drawn while its `Arc`
/// lives (a node scrolled away, a layer reusing its raster).
const IDLE_FRAMES: u64 = 600;
/// Frames a render survives undrawn: plans alternating between sizes (a
/// window and its snapshots) each keep theirs.
const RENDER_FRAMES: u64 = 120;
/// Most renders kept per node; the least recently drawn go first.
const MAX_RENDERS: usize = 3;

/// GPU work an app draws into a scene ([`Scene::node`](crate::Scene::node)):
/// 3D views, video, anything gfx has no command for.
pub trait RenderNode: Send + Sync + 'static {
	/// What the node shows: a render is drawn again only when this or the
	/// device size or scale changed.
	fn version(&self) -> u64;
	/// Uploads what the next [`Self::encode`] reads, on the thread planning
	/// the frame, before any of the frame's work is submitted.
	fn prepare(&self, cx: &mut NodeUpload<'_>);
	/// Records the render into `target` (`px` device px of
	/// [`NodeEncode::format`], premultiplied sRGB-encoded values), drawing
	/// all of it: it holds an older render.
	fn encode(&self, cx: &mut NodeEncode<'_>, target: &gpu::Texture, px: [u32; 2]);
}

/// What a kind of node keeps per renderer ([`NodeUpload::state`]): created
/// on first use, dropped with the renderer.
pub trait NodeState: Any + std::fmt::Debug {
	/// A frame starts (`frame` as [`NodeUpload::frame`] counts); `drawn`
	/// tells the last frame a render ([`NodeUpload::render`]) was drawn in,
	/// None once the renderer let it go.
	fn begin_frame(&mut self, frame: u64, drawn: &dyn Fn(u64) -> Option<u64>);
	/// The renderer drops every node render (its caches reset).
	fn clear(&mut self);
}

/// A renderer's [`NodeState`]s (they share its threads off wasm32).
#[cfg(native)]
type BoxedState = Box<dyn NodeState + Send + Sync>;
/// A renderer's [`NodeState`]s.
#[cfg(wasm)]
type BoxedState = Box<dyn NodeState>;

/// Every [`NodeState`] of a renderer, by type.
pub type NodeStates = HashMap<TypeId, BoxedState>;

/// Immutable render-node resources built by the Direct3D warm-up, by type.
#[cfg(windows)]
pub type NodePipelines = HashMap<TypeId, Box<dyn Any + Send + Sync>>;

#[cfg(windows)]
type Build = Arc<dyn Fn(&gpu::Device) -> Box<dyn Any + Send + Sync> + Send + Sync>;

#[cfg(windows)]
static BUILDERS: parking_lot::Mutex<Vec<(TypeId, Build)>> = parking_lot::Mutex::new(Vec::new());

/// Registers a render node's fixed resources before the GPU worker starts
/// [`Gpu::warm`]. Direct3D builds them once per device instead of invoking
/// FXC on the first frame with the node ([`NodeUpload::warmed`]).
#[cfg(windows)]
pub fn register_node_pipelines<T: Any + Send + Sync>(build: fn(&gpu::Device) -> T) {
	let id = TypeId::of::<T>();
	let mut builders = BUILDERS.lock();
	if !builders.iter().any(|&(key, _)| key == id) {
		builders.push((id, Arc::new(move |device| Box::new(build(device)))));
	}
}

#[cfg(windows)]
pub fn warm(device: &gpu::Device) -> NodePipelines {
	// Build outside the registry lock; an app may be booting at the same time.
	let builders = BUILDERS.lock().clone();
	builders
		.into_iter()
		.map(|(id, build)| (id, build(device)))
		.collect()
}

/// What [`RenderNode::prepare`] uploads with.
#[derive(Debug)]
pub struct NodeUpload<'a> {
	/// The renderer's device: its writes land before the frame's commands
	/// run.
	pub device: &'a gpu::Device,
	/// Format of the render's target.
	pub format: Format,
	/// The renderer's frame counter.
	pub frame:  u64,
	/// The render being drawn: unique among the renderer's live renders,
	/// the same for its [`RenderNode::encode`] ([`NodeEncode::render`]).
	pub render: u64,
	/// Device px of the render.
	pub px:     [u32; 2],
	/// Device px per CSS px of the render.
	pub scale:  f32,
	states:     &'a mut NodeStates,
	#[cfg(windows)]
	pipelines:  Option<&'a NodePipelines>,
}

#[cfg(windows)]
impl<'a> NodeUpload<'a> {
	/// The resources [`register_node_pipelines`] built for this device, if
	/// the app warmed it on Direct3D.
	pub fn warmed<T: Any>(&self) -> Option<&'a T> {
		self.pipelines?.get(&TypeId::of::<T>())?.downcast_ref()
	}
}

impl NodeUpload<'_> {
	/// The renderer's state of type `T`, created on first use.
	pub fn state<T: NodeState + Default + gpu::Threaded>(&mut self) -> &mut T {
		let state = self
			.states
			.entry(TypeId::of::<T>())
			.or_insert_with(|| Box::new(T::default()));
		let any: &mut dyn Any = &mut **state;
		any.downcast_mut::<T>()
			.expect("states are keyed by their type")
	}
}

/// What [`RenderNode::encode`] records with.
#[derive(Debug)]
pub struct NodeEncode<'a> {
	/// The renderer's device.
	pub device:   &'a gpu::Device,
	/// The frame's recorder, ahead of the passes sampling the render.
	pub commands: &'a mut gpu::Commands,
	/// Format of the target.
	pub format:   Format,
	/// The render being drawn ([`NodeUpload::render`]).
	pub render:   u64,
	states:       &'a NodeStates,
}

impl<'a> NodeEncode<'a> {
	/// The renderer's state of type `T` ([`NodeUpload::state`]); None
	/// before any node created it.
	pub fn state<T: NodeState>(&self) -> Option<&'a T> {
		let states: &'a NodeStates = self.states;
		let state: &'a BoxedState = states.get(&TypeId::of::<T>())?;
		let any: &'a dyn Any = &**state;
		any.downcast_ref::<T>()
	}
}

/// A node as a scene holds it ([`Cmd::Node`](crate::scene::Cmd::Node)).
#[derive(Clone)]
pub struct NodeRef(pub(crate) Arc<dyn RenderNode>);

impl NodeRef {
	/// The node's identity: its allocation, which a [`NodeGpu`]'s `Weak`
	/// keeps from being reused.
	pub(crate) fn key(&self) -> usize {
		Arc::as_ptr(&self.0).cast::<()>() as usize
	}
}

impl std::fmt::Debug for NodeRef {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_tuple("NodeRef").field(&self.key()).finish()
	}
}

/// A node's renders, by [`NodeRef::key`] in [`Shared::nodes`].
#[derive(Debug)]
pub struct NodeGpu {
	source:  Weak<dyn RenderNode>,
	renders: Vec<NodeRender>,
	/// Last frame that drew it.
	used:    u64,
}

/// One render of a node: an image of `size` at `scale` showing `version`.
#[derive(Debug)]
struct NodeRender {
	size:    [u32; 2],
	scale:   f32,
	version: u64,
	image:   u64,
	used:    u64,
}

/// A render [`Canvas::encode_nodes`] draws this frame.
#[derive(Debug)]
pub struct NodePass {
	/// The node, which the frame's scene holds: the canvas keeps its passes
	/// until its next plan, past the scene, so they keep neither the node
	/// nor what it draws alive.
	node:  Weak<dyn RenderNode>,
	image: u64,
	px:    [u32; 2],
}

/// Appends every node `scene` draws, referenced fragments' included.
pub fn collect(scene: &Scene, out: &mut Vec<Weak<dyn RenderNode>>) {
	scene.collect_nodes(out);
}

/// Hash of the versions of `nodes` (a dropped one counts as 0): what a
/// fragment canvas drawing them shows besides its recording.
pub fn versions(nodes: &[Weak<dyn RenderNode>]) -> u64 {
	nodes
		.iter()
		.fold(0, |h, n| mix(h, n.upgrade().map_or(0, |n| n.version())))
}

impl Canvas {
	/// The image showing `node` at `size` device px (`scale` per CSS px):
	/// the last render while its version holds, else a render recorded for
	/// [`Self::encode_nodes`] (after the node's [`RenderNode::prepare`])
	/// into a render of that size and scale not drawn this frame (its image
	/// version bumped) or a new one.
	pub(crate) fn render_node(
		&mut self,
		sh: &mut Shared,
		gpu: &Gpu,
		node: &NodeRef,
		size: [u32; 2],
		scale: f32,
	) -> Option<u64> {
		if size[0] == 0 || size[1] == 0 {
			return None;
		}
		let frame = sh.frame;
		let version = node.0.version();
		let data = sh.nodes.entry(node.key()).or_insert_with(|| NodeGpu {
			source:  Arc::downgrade(&node.0),
			renders: Vec::new(),
			used:    frame,
		});
		data.used = frame;
		let fits = |r: &NodeRender| r.size == size && r.scale.to_bits() == scale.to_bits();
		if let Some(render) = data
			.renders
			.iter_mut()
			.find(|r| fits(r) && r.version == version)
		{
			render.used = frame;
			return Some(render.image);
		}
		let image = if let Some(render) = data.renders.iter_mut().find(|r| fits(r) && r.used < frame)
		{
			render.version = version;
			render.used = frame;
			let image = render.image;
			if let Some(entry) = sh.images.get_mut(&image) {
				entry.version += 1;
				sh.image_epoch = sh.image_epoch.wrapping_add(1);
			}
			image
		} else {
			let image = sh.insert_render_image(&gpu.device, size);
			self.timings.created += 1;
			if let Some(data) = sh.nodes.get_mut(&node.key()) {
				data
					.renders
					.push(NodeRender { size, scale, version, image, used: frame });
			}
			image
		};
		node.0.prepare(&mut NodeUpload {
			device: &gpu.device,
			format: TARGET_FORMAT,
			frame,
			render: image,
			px: size,
			scale,
			states: &mut sh.node_states,
			#[cfg(windows)]
			pipelines: sh.pipes.node_pipelines(),
		});
		self
			.bufs
			.node_passes
			.push(NodePass { node: Arc::downgrade(&node.0), image, px: size });
		Some(image)
	}

	/// Encodes this canvas's node renders in planning order. Returns how
	/// many it encoded.
	pub(crate) fn encode_nodes(
		&self,
		sh: &Shared,
		device: &gpu::Device,
		commands: &mut gpu::Commands,
	) -> u32 {
		let mut encoded = 0;
		for pass in &self.bufs.node_passes {
			let Some(node) = pass.node.upgrade() else {
				continue;
			};
			let Some(image) = sh.images.get(&pass.image) else {
				continue;
			};
			let mut cx = NodeEncode {
				device,
				commands: &mut *commands,
				format: TARGET_FORMAT,
				render: pass.image,
				states: &sh.node_states,
			};
			node.encode(&mut cx, &image.texture, pass.px);
			encoded += 1;
		}
		encoded
	}
}

impl crate::Renderer {
	/// The renderer's state of type `T` ([`NodeUpload::state`]): what a
	/// kind of node keeps per renderer, for inspection; None before any
	/// node created it.
	pub fn node_state<T: NodeState>(&self) -> Option<&T> {
		let state = self.sh.node_states.get(&TypeId::of::<T>())?;
		let any: &dyn Any = &**state;
		any.downcast_ref::<T>()
	}
}

impl Shared {
	/// Releases the renders of nodes whose `Arc` died or that went undrawn
	/// for [`IDLE_FRAMES`], and renders undrawn for [`RENDER_FRAMES`] or
	/// beyond a node's [`MAX_RENDERS`] most recently drawn, then starts the
	/// frame of every [`NodeState`]. Runs at the start of every frame.
	pub(crate) fn retire_nodes(&mut self) {
		let frame = self.frame;
		let images = &mut self.images;
		self.nodes.retain(|_, data| {
			let alive =
				data.source.strong_count() > 0 && frame.saturating_sub(data.used) < IDLE_FRAMES;
			data
				.renders
				.sort_unstable_by_key(|r| std::cmp::Reverse(r.used));
			let mut kept = 0;
			data.renders.retain(|r| {
				let keep = alive && kept < MAX_RENDERS && frame.saturating_sub(r.used) < RENDER_FRAMES;
				if keep {
					kept += 1;
				} else {
					images.remove(&r.image);
				}
				keep
			});
			alive
		});
		if self.node_states.is_empty() {
			return;
		}
		let used = &mut self.drawn;
		used.clear();
		used.extend(
			self
				.nodes
				.values()
				.flat_map(|data| &data.renders)
				.map(|r| (r.image, r.used)),
		);
		let drawn = |image: u64| used.get(&image).copied();
		for state in self.node_states.values_mut() {
			state.begin_frame(frame, &drawn);
		}
	}

	/// Drops every node's renders and clears every [`NodeState`].
	pub(crate) fn drop_nodes(&mut self) {
		for (_, data) in self.nodes.drain() {
			for render in data.renders {
				if self.images.remove(&render.image).is_some() {
					self.image_epoch = self.image_epoch.wrapping_add(1);
				}
			}
		}
		for state in self.node_states.values_mut() {
			state.clear();
		}
	}
}
