//! Model fences: the text models an assistant writes in code fences tagged
//! `obj`, `ply`, `wrl` or `x3dv` (VRML), `stl` (ASCII STL), `gltf` (glTF JSON)
//! and `usda` or `usd` (USD text), drawn as 3D figures in place of their source
//! (kit markdown's `figure.m3d`). Images the source embeds (VRML
//! `PixelTexture`, glTF `data:` URI images) texture the model, decoded on the
//! worker; a fence loads no files, so maps naming image files leave their
//! materials untextured, the files a model names beside itself (glTF
//! buffers, USD layers, VRML `EXTERNPROTO`s and `Inline`s) stay missing and
//! VRML `Anchor`s open nothing. VRML `Text` draws with the app's fonts
//! ([`ModelFonts`]).
//!
//! A VRML fence runs its world on the stage ([`ModelStage::show_world`]):
//! it animates, navigates and answers its sensors like a model file does;
//! each streamed model that lands starts its world afresh.
//!
//! A fence's state outlives the DOM rebuilt on each append: it is kept per
//! markdown view root and fence position, like an SVG figure's
//! ([`aiden_diagram_view::figure`]), and owns the [`ModelStage`] each rebuild
//! mounts on its new element, so the camera stays where the user left it.
//!
//! - Streaming: a fence still being written parses ([`Input::Partial`]) and
//!   builds its GPU model in a job of the user pool, at most one job in flight
//!   per fence, the newest source replacing a queued one, and no more often
//!   than every [`STREAM_MS`] once something shows; the last model stays until
//!   the next lands, and a partial that yields nothing keeps it.
//! - Finished: a fence is decided once per source (cached by hash): one that
//!   does not parse, or holds no geometry, is code; one that does shows the
//!   model parsed for that decision, never parsed again — except that a model
//!   carrying encoded images is decided without them and then parsed once more
//!   in a pool job to decode them, its textured model replacing the decided
//!   one.
//! - Results land in the fence's state; a UI timer polling while a job is in
//!   flight shows them on the stage and in the header's facts.
//!   [`settle_models`] waits for pending jobs (offscreen captures): run the
//!   app's callbacks afterwards to show them. wasm32 has no threads: there a
//!   job runs when the poll collects it, one frame after the request.

#[cfg(native)]
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::{
	cell::RefCell,
	collections::VecDeque,
	hash::{Hash, Hasher},
	rc::{Rc, Weak},
	sync::Arc,
};

use aiden_diagram_view::figure::STREAM_MS;
use aiden_hash::HashMap;
use aiden_i18n::tr;
use aiden_mesh::{Files, Format, Input, MapSource, Mesh, Stats, Viewpoint, vrml::World};
#[cfg(native)]
use aiden_thread::Qos;
use aiden_ui::{Document, NodeId};

use crate::{Built, ModelFonts, ModelStage, Texture, Textures, Wheel, build};

/// Hash of `value` (fence keys).
fn hash(value: impl Hash) -> u64 {
	let mut hasher = aiden_hash::hasher();
	value.hash(&mut hasher);
	hasher.finish()
}

/// Height of a model fence's stage, CSS px: `.md .m3d-stage` in
/// `markdown.css` (the window estimates unbuilt fences with it).
pub const HEIGHT: f32 = 320.0;

/// Finished fences' decisions kept for fences mounted again (a view
/// scrolled back into its window, a transcript rebuilt).
const KEEP: usize = 48;

/// Widest texture kept (px): larger images are halved down to it.
const TEXTURE_MAX_PX: u32 = 2048;

/// A model ready to show: its GPU model and what it holds.
#[derive(Clone)]
struct Shape {
	/// The GPU model and its state.
	built:     Built,
	/// The images it was built with.
	textures:  Textures,
	/// A VRML scene's world, which the stage runs.
	world:     Option<World>,
	/// Its primitive counts.
	stats:     Stats,
	/// The author's camera, when the source names one.
	viewpoint: Option<Viewpoint>,
	/// It was built without the encoded images its materials carry.
	undecoded: bool,
}

/// The model of `text` parsed as `format` (a VRML scene's world too),
/// textured by the images it embeds — encoded ones (glTF `data:` URIs) only
/// with `decode`; `None` when it does not parse or holds no geometry.
fn shape(format: Format, text: &str, input: Input, decode: bool) -> Option<Shape> {
	let mut files = Files::default();
	files.set_fonts(ModelFonts::shared());
	let fails = |e: aiden_mesh::Error| {
		tracing::debug!(error = %e, bytes = text.len(), "a model fence does not parse");
	};
	let world = if format == Format::Vrml {
		Some(
			World::parse(text.as_bytes(), input, &files)
				.map_err(fails)
				.ok()?,
		)
	} else {
		None
	};
	let parsed;
	let mesh = if let Some(world) = &world {
		world.mesh()
	} else {
		parsed = aiden_mesh::parse(format, text.as_bytes(), input, &files)
			.map_err(fails)
			.ok()?;
		&parsed
	};
	// A bound Background draws without geometry.
	if mesh.is_empty() && mesh.environment.background.is_none() {
		return None;
	}
	let (textures, undecoded) = if decode {
		(decoded(mesh), false)
	} else {
		let encoded = mesh.materials.iter().any(|m| {
			m.maps()
				.any(|(_, map)| matches!(map.source, MapSource::Encoded { .. }))
		});
		(Textures::default(), encoded)
	};
	Some(Shape {
		built: build(mesh, &textures),
		textures,
		stats: mesh.stats,
		viewpoint: mesh.viewpoint.clone(),
		undecoded,
		world,
	})
}

/// The encoded images `mesh`'s materials carry, decoded once per image
/// (several slots and materials share one); images that do not decode leave
/// their slots untextured.
fn decoded(mesh: &Mesh) -> Textures {
	let mut textures = Textures::default();
	let mut seen: Vec<(&Arc<[u8]>, Option<Texture>)> = Vec::new();
	for (at, material) in mesh.materials.iter().enumerate() {
		for (slot, map) in material.maps() {
			let MapSource::Encoded { name, bytes } = &map.source else {
				continue;
			};
			let known = seen
				.iter()
				.find(|(b, _)| Arc::ptr_eq(b, bytes) || b[..] == bytes[..]);
			let texture = if let Some((_, texture)) = known {
				texture.clone()
			} else {
				let texture = Texture::decode(bytes, name, TEXTURE_MAX_PX)
					.inspect_err(|e| tracing::debug!(error = %e, "a model fence image does not decode"))
					.ok();
				seen.push((bytes, texture.clone()));
				texture
			};
			if let Some(texture) = texture {
				textures.insert(at, slot, texture);
			}
		}
	}
	textures
}

/// One fence's state, kept across rebuilds.
pub struct State {
	/// The markdown view root this fence belongs to.
	root:      NodeId,
	/// The fence text it was last built from.
	text:      String,
	/// Its hash with the format: the key of what it shows.
	key:       u64,
	/// The fence's format.
	format:    Format,
	/// The fence is still being written.
	partial:   bool,
	/// The finished model shown lacks the encoded images it carries: the
	/// worker decodes them.
	undecoded: bool,
	/// The stage drawing it.
	stage:     ModelStage,
	/// The header's `span.m3d-facts`.
	facts:     Option<NodeId>,
	/// Key of the source whose model is shown.
	shown:     Option<u64>,
	/// What the shown model holds.
	stats:     Stats,
	/// Id of the job in flight.
	flying:    Option<u64>,
	/// The model a finished job built, not shown yet, and its source's key.
	landed:    Option<(u64, Shape)>,
	/// Key of the last source sent (not sent again).
	tried:     Option<u64>,
	/// When the last job was sent (document ms).
	sent:      f64,
	/// A poll timer is scheduled.
	polling:   bool,
}

impl State {
	/// A state with nothing shown.
	fn fresh(format: Format, root: NodeId) -> Self {
		Self {
			root,
			text: String::new(),
			key: 0,
			format,
			partial: false,
			undecoded: false,
			stage: ModelStage::new(Wheel::Pass),
			facts: None,
			shown: None,
			stats: Stats::default(),
			flying: None,
			landed: None,
			tried: None,
			sent: f64::NEG_INFINITY,
			polling: false,
		}
	}

	/// Shows `shape`, the model of source `key`, on the stage and its counts
	/// in the facts.
	fn show(&mut self, doc: &mut Document, key: u64, shape: Shape) {
		match shape.world {
			Some(world) => self
				.stage
				.show_world(doc, world, shape.textures, shape.built),
			None => self.stage.show(doc, Some(shape.built), shape.viewpoint),
		}
		self.stats = shape.stats;
		self.undecoded = shape.undecoded;
		self.shown = Some(key);
		if let Some(facts) = self.facts.filter(|&f| doc.contains(f)) {
			doc.set_text(facts, &facts_text(&self.stats));
		}
	}
}

/// A request for the worker.
struct Job {
	/// The job's id.
	id:     u64,
	/// The source's key.
	key:    u64,
	/// The model's format.
	format: Format,
	/// The fence text so far.
	source: Arc<str>,
	/// Partial while the fence is being written; Complete to decode a
	/// finished model's images.
	input:  Input,
}

/// A finished job.
struct Done {
	/// The job's id.
	id:       u64,
	/// Its source's key and model; `None` when it yielded nothing.
	shape:    Option<(u64, Shape)>,
	/// It textured a finished source: its model replaces the decided one.
	complete: bool,
}

/// Runs a job: parses the source, decodes the images it carries and builds
/// its model.
fn run(job: Job) -> Done {
	let _span = tracing::trace_span!("model_fence", bytes = job.source.len()).entered();
	let shape = shape(job.format, &job.source, job.input, true).map(|s| (job.key, s));
	Done { id: job.id, shape, complete: job.input == Input::Complete }
}

/// Runs jobs in the user pool (the fence on screen waits for its model).
#[cfg(native)]
struct Worker {
	/// Cloned into each job to report back.
	finished: flume::Sender<Done>,
	/// Finished jobs.
	done:     flume::Receiver<Done>,
}

#[cfg(native)]
impl Worker {
	/// No job yet.
	fn new() -> Self {
		let (finished, done) = flume::unbounded();
		Self { finished, done }
	}

	/// Starts `job` in the pool; always `true` (the wasm32 queue's
	/// signature).
	#[expect(clippy::needless_pass_by_ref_mut, reason = "same signature as the wasm32 queue")]
	fn send(&mut self, job: Job) -> bool {
		let finished = self.finished.clone();
		aiden_thread::pool(Qos::User).spawn(move || {
			let (id, complete) = (job.id, job.input == Input::Complete);
			// A job that panics still reports, as one that yielded nothing,
			// so nothing waits for it forever.
			let done = catch_unwind(AssertUnwindSafe(|| run(job))).unwrap_or(Done {
				id,
				shape: None,
				complete,
			});
			let _ = finished.send(done);
		});
		true
	}

	/// The next finished job, waiting for one with `block`.
	#[expect(clippy::needless_pass_by_ref_mut, reason = "same signature as the wasm32 queue")]
	fn recv(&mut self, block: bool) -> Option<Done> {
		if block {
			self.done.recv().ok()
		} else {
			self.done.try_recv().ok()
		}
	}
}

/// Jobs run on the UI thread when collected (wasm32 has no threads).
#[cfg(wasm)]
struct Worker {
	/// Jobs not run yet.
	queued: VecDeque<Job>,
}

#[cfg(wasm)]
impl Worker {
	/// An empty queue.
	const fn new() -> Self {
		Self { queued: VecDeque::new() }
	}

	/// Queues `job`.
	fn send(&mut self, job: Job) -> bool {
		self.queued.push_back(job);
		true
	}

	/// Runs the next queued job.
	fn recv(&mut self, _block: bool) -> Option<Done> {
		self.queued.pop_front().map(run)
	}
}

/// The model fences of this (UI) thread.
struct Models {
	/// Parses and builds streamed models.
	worker:  Worker,
	/// Jobs sent and not received yet.
	pending: usize,
	/// The next job id.
	next:    u64,
	/// Fence states by (markdown root, fence position).
	states:  HashMap<(NodeId, usize), Rc<RefCell<State>>>,
	/// Finished sources' models by key, `None` for one that is code.
	checked: HashMap<u64, Option<Shape>>,
	/// Keys of [`Self::checked`], oldest first.
	order:   VecDeque<u64>,
}

thread_local! {
	static MODELS: RefCell<Models> = RefCell::new(Models {
		worker:  Worker::new(),
		pending: 0,
		next:    0,
		states:  HashMap::default(),
		checked: HashMap::default(),
		order:   VecDeque::new(),
	});
}

impl Models {
	/// Takes finished jobs into their fences' states; with `block`, waits for
	/// every pending one. Returns whether any arrived.
	fn receive(&mut self, block: bool) -> bool {
		let mut any = false;
		loop {
			let waiting = block && self.pending > 0;
			let Some(done) = self.worker.recv(waiting) else {
				if waiting {
					// The worker is gone: nothing pending will arrive.
					self.pending = 0;
				}
				return any;
			};
			self.pending = self.pending.saturating_sub(1);
			if done.complete
				&& let Some((key, shape)) = &done.shape
				&& let Some(decided) = self.checked.get_mut(key)
			{
				*decided = Some(shape.clone());
			}
			if let Some(state) = self
				.states
				.values()
				.find(|s| s.borrow().flying == Some(done.id))
			{
				let mut st = state.borrow_mut();
				st.flying = None;
				// A source that yielded nothing keeps the model shown.
				if let Some(shape) = done.shape {
					st.landed = Some(shape);
				}
			}
			any = true;
		}
	}

	/// Asks the worker for the model of `source` (`input`: whether it is
	/// finished); its job id, `None` when the worker is gone.
	fn send(&mut self, key: u64, format: Format, source: Arc<str>, input: Input) -> Option<u64> {
		let id = self.next;
		self.next += 1;
		if !self.worker.send(Job { id, key, format, source, input }) {
			return None;
		}
		self.pending += 1;
		Some(id)
	}

	/// The model of finished source `text` (key `key`), parsed once per key.
	fn check(&mut self, key: u64, format: Format, text: &str) -> Option<Shape> {
		if let Some(shape) = self.checked.get(&key) {
			return shape.clone();
		}
		let shape = shape(format, text, Input::Complete, false);
		self.checked.insert(key, shape.clone());
		self.order.push_back(key);
		while self.order.len() > KEEP {
			if let Some(old) = self.order.pop_front() {
				self.checked.remove(&old);
			}
		}
		shape
	}
}

/// Blocks until every model fence job requested so far is done; hosts call
/// it before capturing a frame so every model is in it.
///
/// Returns whether any was pending: the app's callbacks
/// ([`Document::run_callbacks`](aiden_ui::Document::run_callbacks)) then show
/// them.
pub fn settle_models() -> bool {
	MODELS.with_borrow_mut(|m| m.receive(true))
}

/// Whether model fence `text` in `format` draws as its code block: finished
/// (not `partial`) and holding no model, decided as [`fence`] decides it
/// (parsed once per source). The markdown window sizes such a fence as the
/// code it shows, not as a stage.
pub fn is_code(format: Format, text: &str, partial: bool) -> bool {
	!partial && MODELS.with_borrow_mut(|m| m.check(hash((format, text)), format, text).is_none())
}

/// What a fence draws as.
pub enum Fence {
	/// A model figure, its state for [`mount`].
	Model(Rc<RefCell<State>>),
	/// Its source, as code: a finished source without a model.
	Code,
}

/// What model fence `text` (in `format`) at position `at` of the markdown
/// view rooted at `root` draws as, `partial` while the fence is still being
/// written. A finished source is decided (parsed) here, once per source; a
/// partial one asks the worker for its model.
pub fn fence(
	doc: &mut Document,
	root: NodeId,
	at: usize,
	format: Format,
	text: &str,
	partial: bool,
) -> Fence {
	let key = hash((format, text));
	let finished = if partial {
		None
	} else {
		match MODELS.with_borrow_mut(|m| m.check(key, format, text)) {
			Some(shape) => Some(shape),
			None => return Fence::Code,
		}
	};
	let state = MODELS.with_borrow_mut(|m| {
		m.states.retain(|(r, _), _| doc.contains(*r));
		let state = m
			.states
			.entry((root, at))
			.or_insert_with(|| Rc::new(RefCell::new(State::fresh(format, root))));
		// Another model took this place (the source was replaced, not
		// appended to): nothing of the old one stands in.
		let replaced = {
			let st = state.borrow();
			st.format != format || !text.starts_with(st.text.as_str())
		};
		if replaced {
			*state = Rc::new(RefCell::new(State::fresh(format, root)));
		}
		Rc::clone(state)
	});
	{
		let mut st = state.borrow_mut();
		text.clone_into(&mut st.text);
		st.key = key;
		st.partial = partial;
		if let Some(shape) = finished
			&& st.shown != Some(key)
		{
			st.show(doc, key, shape);
		}
	}
	let working = partial || state.borrow().undecoded;
	if working {
		step(doc, &state);
	}
	Fence::Model(state)
}

/// The model fence drawn by the figure `el` is in.
///
/// The figure is `figure.m3d` or inside
/// it. Returns its language as written, lowercased (`obj`, `wrl`), and its
/// source; `None` outside a model figure. A host showing the model large (a tap
/// on the figure on a phone) reads it here ([`crate::fence_source`]), as SVG
/// figures' are read from [`aiden_diagram_view::figure::source_at`].
pub fn source_at(doc: &Document, el: NodeId) -> Option<(String, String)> {
	let fig = doc.closest(el, ".m3d")?;
	let lang = doc.attr(fig, "data-lang")?.text()?.into_owned();
	let stage = stage_in(doc, fig)?;
	let text = MODELS.with_borrow(|m| {
		m.states
			.values()
			.find(|s| s.borrow().stage.node() == Some(stage))
			.map(|s| s.borrow().text.clone())
	})?;
	Some((lang, text))
}

/// The stage element (`.m3d-stage`) under `node`.
fn stage_in(doc: &Document, node: NodeId) -> Option<NodeId> {
	if doc.has_class(node, "m3d-stage") {
		return Some(node);
	}
	doc.children(node)
		.iter()
		.find_map(|&child| stage_in(doc, child))
}

/// Makes `stage` draw the model of `state` and `facts` show its counts.
pub fn mount(doc: &mut Document, state: &RefCell<State>, stage: NodeId, facts: NodeId) {
	let mut st = state.borrow_mut();
	st.stage.mount(doc, stage);
	st.facts = Some(facts);
	doc.set_text(facts, &facts_text(&st.stats));
}

/// The stage of `state` (the header's reset button flies it home).
pub fn stage(state: &RefCell<State>) -> ModelStage {
	state.borrow().stage.clone()
}

/// Shows what landed for `state` and sends its newest partial source when
/// due, or its finished source to decode the images it carries; polls again
/// while a job is in flight or a send waits for its time.
fn step(doc: &mut Document, state: &Rc<RefCell<State>>) {
	MODELS.with_borrow_mut(|m| m.receive(false));
	let mut st = state.borrow_mut();
	// A fence still being written shows what landed; a finished one shows
	// the model it was decided with, or that model textured.
	if let Some((key, shape)) = st.landed.take()
		&& (st.partial || key == st.key)
	{
		st.show(doc, key, shape);
	}
	let wanted = if st.partial {
		st.shown != Some(st.key)
	} else {
		st.undecoded
	};
	if wanted && st.flying.is_none() && st.tried != Some(st.key) {
		let now = doc.now;
		let due = if st.partial && st.shown.is_some() {
			st.sent + STREAM_MS
		} else {
			now
		};
		if now < due {
			let owner = st.root;
			drop(st);
			schedule(doc, owner, state, due - now);
			return;
		}
		let (key, format, source) = (st.key, st.format, Arc::from(st.text.as_str()));
		let input = if st.partial {
			Input::Partial
		} else {
			Input::Complete
		};
		if let Some(id) = MODELS.with_borrow_mut(|m| m.send(key, format, source, input)) {
			st.flying = Some(id);
			st.tried = Some(key);
			st.sent = now;
		}
	}
	if st.flying.is_some() {
		let owner = st.root;
		drop(st);
		schedule(doc, owner, state, 0.0);
	}
}

/// Runs [`step`] for `state` after `delay` ms, unless a poll is scheduled.
fn schedule(doc: &mut Document, owner: NodeId, state: &Rc<RefCell<State>>, delay: f64) {
	if std::mem::replace(&mut state.borrow_mut().polling, true) {
		return;
	}
	let weak: Weak<RefCell<State>> = Rc::downgrade(state);
	doc.after_for(owner, delay, move |doc: &mut Document| {
		// A replaced fence's poll ends with it.
		let Some(state) = weak.upgrade() else {
			return;
		};
		state.borrow_mut().polling = false;
		step(doc, &state);
	});
}

/// What a model holds, as a fence header says it: its most numerous kind of
/// primitive, thousands separated (`1,204 triangles`, `8,000 points`);
/// empty before anything arrived.
fn facts_text(stats: &Stats) -> String {
	// Ties go to the later kind: triangles over lines over points.
	let kinds = [
		(stats.points, "fence.points"),
		(stats.lines, "fence.lines"),
		(stats.triangles, "fence.triangles"),
	];
	let Some((count, key)) = kinds
		.into_iter()
		.filter(|&(n, _)| n > 0)
		.max_by_key(|&(n, _)| n)
	else {
		return String::new();
	};
	tr!(key, count = count)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn vrml_fences_run_their_world_and_draw_text() {
		let mut doc = Document::new();
		let root = doc.body();
		let wrl = "#VRML V2.0 utf8\nViewpoint { description \"Front\" }\nShape { geometry Box {} }\n";
		let Fence::Model(state) = fence(&mut doc, root, 0, Format::Vrml, wrl, false) else {
			panic!("a model");
		};
		let live = stage(&state);
		assert_eq!(live.viewpoints(), [(0, String::from("Front"))], "the stage runs the world");
		assert!(live.modes().len() > 1, "no NavigationInfo: WALK, then any mode");
		// Text alone is a model: the app's fonts draw it.
		aiden_theme_rbc::GEIST
			.register_fonts(&mut doc.fonts)
			.expect("the Geist faces parse");
		crate::adopt_fonts(&doc.fonts);
		let wrl = "#VRML V2.0 utf8\nShape { geometry Text { string \"Hi\" } }\n";
		let Fence::Model(state) = fence(&mut doc, root, 1, Format::Vrml, wrl, false) else {
			panic!("text draws");
		};
		assert!(state.borrow().stats.triangles > 0);
		// A fence still being written shows what has arrived.
		let partial = "#VRML V2.0 utf8\nShape { geometry Box {} }\nShape { geometry Sph";
		assert!(
			shape(Format::Vrml, partial, Input::Partial, true).is_some_and(|s| s.world.is_some())
		);
	}

	#[test]
	fn a_vrml_fence_of_a_background_alone_shows() {
		let sky = "#VRML V2.0 utf8\nBackground { skyColor 0 0 1 }\n";
		let shown = shape(Format::Vrml, sky, Input::Complete, true).expect("a sky shows");
		assert!(shown.built.model.is_empty());
		assert!(shown.built.state.background.is_some());
		let nothing = "#VRML V2.0 utf8\nWorldInfo { title \"x\" }\n";
		assert!(shape(Format::Vrml, nothing, Input::Complete, true).is_none());
	}

	#[test]
	fn facts_name_the_most_numerous_kind() {
		aiden_i18n::with_locale(aiden_i18n::Locale::EN, || {
			let stats =
				|triangles, lines, points| Stats { triangles, lines, points, ..Stats::default() };
			assert_eq!(facts_text(&stats(0, 0, 0)), "");
			assert_eq!(facts_text(&stats(1204, 96, 0)), "1,204 triangles");
			assert_eq!(facts_text(&stats(0, 0, 8000)), "8,000 points");
			assert_eq!(facts_text(&stats(0, 96, 12)), "96 lines");
			assert_eq!(facts_text(&stats(1, 0, 0)), "1 triangle");
			assert_eq!(facts_text(&stats(0, 0, 1_234_567)), "1,234,567 points");
		});
	}

	#[test]
	fn facts_pseudo_localize_the_plural_message() {
		aiden_i18n::with_locale(aiden_i18n::Locale::EN_XA, || {
			let stats = Stats { triangles: 1204, ..Stats::default() };
			let text = facts_text(&stats);
			assert!(text.starts_with('['), "{text}");
			assert!(text.contains("1,204"), "{text}");
			assert!(!text.contains("triangles"), "{text}");
		});
	}
}
