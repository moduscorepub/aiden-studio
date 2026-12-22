//! Element extensions own CSS longhands and hook into the UI pipeline.
//!
//! These per-element feature modules hook into restyling, frame ticks,
//! animation seeks, paint, ink bounds and node removal, registered
//! ([`register_extension`]) instead of patched into the pipeline.
//!
//! The cascade calls an extension for a restyled element only when one of
//! its longhands differs from the undeclared style's, compared only where a
//! value group holding them is not the undeclared style's (one pointer
//! compare per group), or the extension tracks the element (a bit on the
//! node, [`Interest::Track`]): elements declaring none of its longhands cost
//! those pointer compares and nothing more. Paint calls it for boxes whose
//! cached paint look has its bit, derived once per computed style from
//! [`ExtensionDesc::paints`] and [`ExtensionDesc::transforms`].
//!
//! An extension whose effects reach past the boxes that declare it (text
//! effects inherited by descendants) says so with
//! [`ElementExtension::reaches`]; the document asks the reach hooks only
//! while some extension reaches, so documents without such state pay one
//! bitset test per query.
//!
//! The table is process-wide and append-only: a row never changes or moves
//! once registered and the count of rows is published after it, so styles
//! and documents read it without locks and registration stays open (a
//! plugin may register after windows exist). A document instantiates each
//! extension registered before it was created, once, and the instance holds
//! the extension's state for that document; documents created earlier
//! ignore a later extension (their styles may carry its paint and transform
//! bits, which they skip).
//!
//! ```ignore
//! struct Glow;
//! impl ElementExtension for Glow {
//!     fn paint(&self, cx: &mut PaintCx<'_>) { /* draw around cx.content */ }
//! }
//! static GLOW: LazyLock<Property> =
//!     LazyLock::new(|| register_property(PropertyDesc { name: "-app-glow", .. }));
//! register_extension(ExtensionDesc {
//!     name: "glow",
//!     properties: vec![*GLOW],
//!     paints: Some(|style| style.get(*GLOW) != &Value::Number(0.0)),
//!     transforms: None,
//!     prepare: None,
//!     finish: None,
//!     create: |_| -> Box<dyn ElementExtension> { Box::new(Glow) },
//! });
//! ```

use std::{
	any::Any,
	rc::Rc,
	sync::{
		OnceLock,
		atomic::{AtomicU64, AtomicUsize, Ordering},
	},
};

use parking_lot::Mutex;
use aiden_math::{Affine2, Mat4, Vec2};

use crate::{ComputedStyle, Document, InlinePaintCx, NodeId, PaintCx, css::Property, gfx, text};

/// How many extensions a process can register: per-node and per-look sets
/// of them are `u64` bitsets.
pub const MAX_EXTENSIONS: usize = 64;

/// A registered extension ([`register_extension`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExtensionId(u8);

impl ExtensionId {
	/// Its bit in per-node and per-look extension sets.
	pub const fn bit(self) -> u64 {
		1 << self.0
	}

	/// Its index in registration order.
	pub const fn index(self) -> usize {
		self.0 as usize
	}

	/// Its name ([`ExtensionDesc::name`]).
	pub fn name(self) -> &'static str {
		entry(self.index()).name
	}
}

/// Whether an extension keeps hearing about an element after a style change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interest {
	/// Called again once the element declares one of its longhands.
	Ignore,
	/// Called on every style change of the element, and when it is removed,
	/// until it answers [`Interest::Ignore`].
	Track,
}

/// A per-element feature module, one instance per document holding the
/// extension's state for it.
///
/// Hooks taking `&mut Document` run with the extension moved out of the
/// document: [`Document::extension`] finds nothing for it meanwhile. After
/// each of them the document asks [`Self::reaches`] again.
pub trait ElementExtension: Any {
	/// `node`'s computed style changed to `style` while one of the
	/// extension's longhands differs from the undeclared style's or the
	/// extension tracks `node`.
	fn style_changed(
		&mut self,
		_doc: &mut Document,
		_node: NodeId,
		_style: &ComputedStyle,
	) -> Interest {
		Interest::Ignore
	}

	/// Advances time-driven state when [`Document::update`] has moved the
	/// clock, before styles and layout are brought up to date.
	fn tick(&mut self, _doc: &mut Document) {}

	/// After each layout pass.
	fn laid_out(&mut self, _doc: &mut Document) {}

	/// After [`Document::update`] or an intervening geometry read publishes
	/// a layout, with styles and geometry current.
	fn flushed(&mut self, _doc: &mut Document) {}

	/// [`Document::seek_animations`] to `ms` into every motion, after styles
	/// are current and before CSS animations are sought.
	fn seek(&mut self, _doc: &mut Document, _ms: f64) {}

	/// Whether the document needs a frame on every refresh for it.
	fn active(&self, _doc: &Document) -> bool {
		false
	}

	/// When active motion next needs a frame: [`Document::now`] for the next
	/// display refresh, a later time for paced motion, or `None` when idle.
	/// Extensions owning independent node effects can combine the requests
	/// from [`Document::next_extension_sample`] for those nodes.
	fn motion_due(&self, doc: &Document) -> Option<f64> {
		self.active(doc).then(|| doc.next_extension_sample(None))
	}

	/// The document went out of sight ([`Document::set_occluded`]): it
	/// paints nothing until it shows again.
	fn hidden(&mut self, _doc: &mut Document) {}

	/// Whether the next [`Document::scene`] captures the frame for it (a
	/// screen transition's [`ExtensionDesc::finish`]): drivers that do not
	/// paint every frame paint then ([`Document::capture_pending`]), and
	/// [`Document::after_capture`](crate::Document::after_capture) callbacks
	/// wait for it.
	fn capture_pending(&self) -> bool {
		false
	}

	/// Paints `cx.node`'s content, above its background and below its
	/// painter and children, for styles [`ExtensionDesc::paints`] accepts.
	fn paint(&self, _cx: &mut PaintCx<'_>) {}

	/// Ink `paint` may draw for `node` with `style` and content box `content`
	/// (border-box coordinates), past its ordinary content.
	fn ink(
		&self,
		_doc: &Document,
		_node: NodeId,
		_style: &ComputedStyle,
		_content: gfx::Rect,
	) -> Option<gfx::Rect> {
		None
	}

	/// The transform `node` takes before its authored CSS transform, about
	/// its transform origin `origin` (border-box px), for styles
	/// [`ExtensionDesc::transforms`] accepts; `None` is the identity.
	fn transform(&self, _doc: &Document, _node: NodeId, _origin: Vec2) -> Option<Mat4> {
		None
	}

	/// Optional border-box radii in local pixels for an extension transform.
	/// Matched geometry uses this to keep its visual corners circular under
	/// nonuniform scaling. Invalidate the node's paint when they change.
	fn local_radii(&self, _doc: &Document, _node: NodeId) -> Option<gfx::Radii> {
		None
	}

	/// A tracked element was removed from the document.
	fn removed(&mut self, _doc: &mut Document, _node: NodeId) {}

	/// Appends to the scene [`Document::scene`] built, after its subtree
	/// captures ([`crate::snapshot`]) and before the
	/// [`ExtensionDesc::finish`] hooks; `scene` is out of the document
	/// meanwhile.
	fn end_scene(&mut self, _doc: &mut Document, _scene: &mut gfx::Scene) {}

	/// Whether its effects currently reach past the boxes whose looks name
	/// it, so the document must ask [`Self::affects_subtree`] and
	/// [`Self::ink_reach`].
	fn reaches(&self) -> bool {
		false
	}

	/// While it reaches: visits each owner of clock-driven paint and the
	/// element anchoring its output. Both must be inside a fragment before
	/// promotion can isolate the repaint; such paint may spill outside its box.
	fn visit_timed_paint(&self, _visit: &mut dyn FnMut(NodeId, NodeId)) {}

	/// While it reaches: whether paint must not cull `node` or the text in
	/// it, as ink the extension displaces may lie inside, above or anchored
	/// at it.
	fn affects_subtree(&self, _doc: &Document, _node: NodeId) -> bool {
		false
	}

	/// While it reaches: `node`'s ink `base` (its local coordinates) grown
	/// by what the extension displaces there.
	fn ink_reach(&self, _doc: &Document, _node: NodeId, base: gfx::Rect) -> gfx::Rect {
		base
	}

	/// While it reaches: whether IFC root `node` must paint its inline
	/// content although it has none of its own, for ink the extension
	/// anchors there ([`Self::paint_inline`]).
	fn anchors_inline(&self, _doc: &Document, _node: NodeId) -> bool {
		false
	}

	/// While it reaches: fills `out` (cleared first) with an effect per
	/// glyph of `run`, a shaped run of text span `span` in a paragraph of
	/// IFC root `holder`. `pens` maps glyph origins `(glyph.x, glyph.y)`
	/// from the paragraph's inline/block axes to holder border-box px;
	/// `false` paints the run as shaped.
	/// `memo` is the span's, kept with its retained paint across builds.
	fn run_effects(
		&self,
		_doc: &Document,
		_holder: NodeId,
		_span: NodeId,
		_memo: &mut SpanMemo,
		_run: &text::GlyphRun,
		_pens: Affine2,
		_out: &mut Vec<gfx::GlyphEffect>,
	) -> bool {
		false
	}

	/// While it reaches: paints over IFC root `cx.root`'s inline content,
	/// after its glyph runs, in its scene space.
	fn paint_inline(&self, _cx: &mut InlinePaintCx<'_>) {}

	/// While it reaches: `node` was linked under `parent`.
	fn linked(&mut self, _doc: &mut Document, _node: NodeId, _parent: NodeId) {}

	/// While it reaches: `node` left `parent`, its subtree kept for
	/// re-insertion when `live` ([`Document::detach`], [`Document::lift`])
	/// or about to be freed ([`Document::remove`]).
	fn unlinked(&mut self, _doc: &mut Document, _node: NodeId, _parent: NodeId, _live: bool) {}

	/// While it reaches: the text of `node` (a text node, or an element whose
	/// children [`Document::commit_text`] replaces) changed.
	fn text_changed(&mut self, _doc: &mut Document, _node: NodeId) {}

	/// What [`Document::set_text`] asks before committing new text itself,
	/// in documents whose styles declare one of the extension's longhands
	/// (sheets, keyframes or inline styles).
	fn replace_text(&self) -> Option<ReplaceText> {
		None
	}

	/// As [`Self::replace_text`], for [`Document::set_frame_text`]. May
	/// choose the effect at flush instead of resolving pending styles now.
	fn replace_frame_text(&self) -> Option<ReplaceText> {
		self.replace_text()
	}
}

/// Replaces text for [`Document::set_text`].
///
/// [`ElementExtension::replace_text`] is called with the extension's id, the
/// node and its new text, with the extension in the document (it may flush
/// and use [`Document::with_extension`]); returns whether it set the text
/// (through [`Document::commit_text`]).
pub type ReplaceText = fn(&mut Document, ExtensionId, NodeId, &str) -> bool;

/// What text paint keeps per span across builds for
/// [`ElementExtension::run_effects`].
///
/// This lets the extension find the span's state
/// again without walking its ancestors: the extension keys it and checks the
/// key before trusting `node`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanMemo {
	/// The extension, the span and the extension's own generation `node`
	/// was found at.
	pub key:  Option<(ExtensionId, NodeId, u64)>,
	/// What the extension found for the span.
	pub node: Option<NodeId>,
}

/// Creates a document's instance of the extension registered as the id.
pub type CreateExtension = fn(ExtensionId) -> Box<dyn ElementExtension>;

/// What [`register_extension`] adds.
pub struct ExtensionDesc {
	/// Names it in traces and panics.
	pub name:       &'static str,
	/// Longhands whose declaration brings an element to
	/// [`ElementExtension::style_changed`].
	pub properties: Vec<Property>,
	/// Whether a computed style paints through [`ElementExtension::paint`]
	/// and [`ElementExtension::ink`]; asked once per style.
	pub paints:     Option<fn(&ComputedStyle) -> bool>,
	/// Whether a computed style takes [`ElementExtension::transform`] (and a
	/// transform space, as a CSS transform would); asked once per style.
	pub transforms: Option<fn(&ComputedStyle) -> bool>,
	/// Runs at the start of every scene build, before anything paints,
	/// with the instance left in place (reach it with
	/// [`Document::extension`]; hold no borrow of it across document calls):
	/// GPU work the build then paints, such as subtree rasters.
	pub prepare:    Option<PrepareExtension>,
	/// Runs at the end of every [`Document::scene`], after the build, its
	/// subtree captures and every [`ElementExtension::end_scene`], before a
	/// requested screenshot, in id order, with the instance left in place
	/// and the finished scene out of the document: GPU work over the whole
	/// frame, such as capturing it for a screen transition.
	pub finish:     Option<FinishExtension>,
	/// Creates a document's instance.
	pub create:     CreateExtension,
}

/// An [`ExtensionDesc::prepare`] hook: the extension's id, the document and
/// the build's GPU and renderer.
pub type PrepareExtension = fn(ExtensionId, &mut Document, &gfx::Gpu, &mut gfx::Renderer);

/// An [`ExtensionDesc::finish`] hook: the extension's id, the document, the
/// finished scene (out of the document meanwhile) and the build's GPU and
/// renderer.
pub type FinishExtension =
	fn(ExtensionId, &mut Document, &mut gfx::Scene, &gfx::Gpu, &mut gfx::Renderer);

/// A registered extension's row.
struct Entry {
	/// [`ExtensionDesc::name`].
	name:       &'static str,
	/// The value groups of [`ExtensionDesc::properties`]
	/// ([`crate::style::group_mask`]).
	groups:     u64,
	/// [`ExtensionDesc::properties`].
	properties: Vec<Property>,
	/// [`ExtensionDesc::paints`].
	paints:     Option<fn(&ComputedStyle) -> bool>,
	/// [`ExtensionDesc::transforms`].
	transforms: Option<fn(&ComputedStyle) -> bool>,
	/// [`ExtensionDesc::prepare`].
	prepare:    Option<PrepareExtension>,
	/// [`ExtensionDesc::finish`].
	finish:     Option<FinishExtension>,
	/// [`ExtensionDesc::create`].
	create:     CreateExtension,
}

/// Registered extensions by id, each set once ([`register_extension`]).
static TABLE: [OnceLock<Entry>; MAX_EXTENSIONS] = [const { OnceLock::new() }; MAX_EXTENSIONS];

/// How many rows of [`TABLE`] are set: stored (release) after the row, so a
/// reader that loads it (acquire) finds every row below it.
static COUNT: AtomicUsize = AtomicUsize::new(0);

/// The extensions owning each longhand ([`ExtensionDesc::properties`]), by
/// [`Property::index`], as [`ExtensionId::bit`] sets.
static OWNERS: [AtomicU64; Property::LONGHAND_CAPACITY] =
	[const { AtomicU64::new(0) }; Property::LONGHAND_CAPACITY];

/// Style group masks of registered extensions with `paints`/`transforms` hooks,
/// plus masks for extensions whose hooks inspect built-in properties (`groups
/// == 0`).
static PAINTING_GROUPS: AtomicU64 = AtomicU64::new(0);
static PAINTING_ALWAYS: AtomicU64 = AtomicU64::new(0);
static TRANSFORMING_GROUPS: AtomicU64 = AtomicU64::new(0);
static TRANSFORMING_ALWAYS: AtomicU64 = AtomicU64::new(0);

/// Serializes [`register_extension`].
static REGISTER: Mutex<()> = Mutex::new(());

/// The row of extension `i`, which registration handed out.
fn entry(i: usize) -> &'static Entry {
	match TABLE[i].get() {
		Some(entry) => entry,
		None => unreachable!("extension ids come from registration"),
	}
}

/// The extensions registered so far, in id order.
fn registered() -> impl Iterator<Item = &'static Entry> {
	TABLE[..COUNT.load(Ordering::Acquire)]
		.iter()
		.filter_map(OnceLock::get)
}

/// Registers an element extension, returning its id. Apps, effect crates
/// and plugins call this at any time, after registering the longhands it
/// owns; documents created from then on instantiate it.
///
/// # Panics
/// On a name that is taken, and when [`MAX_EXTENSIONS`] are registered.
pub fn register_extension(desc: ExtensionDesc) -> ExtensionId {
	let _register = REGISTER.lock();
	let name = desc.name;
	let count = COUNT.load(Ordering::Relaxed);
	assert!(!registered().any(|e| e.name == name), "extension `{name}` is already registered");
	assert!(
		count < MAX_EXTENSIONS,
		"cannot register `{name}`: all {MAX_EXTENSIONS} extension ids are taken"
	);
	let id = ExtensionId(count as u8);
	for p in &desc.properties {
		OWNERS[p.index()].fetch_or(id.bit(), Ordering::Relaxed);
	}
	let groups = desc
		.properties
		.iter()
		.fold(0, |set, &p| set | crate::style::group_mask(p));
	let entry = Entry {
		name,
		groups,
		properties: desc.properties,
		paints: desc.paints,
		transforms: desc.transforms,
		prepare: desc.prepare,
		finish: desc.finish,
		create: desc.create,
	};
	if entry.paints.is_some() {
		if groups == 0 {
			PAINTING_ALWAYS.fetch_or(id.bit(), Ordering::Relaxed);
		} else {
			PAINTING_GROUPS.fetch_or(groups, Ordering::Relaxed);
		}
	}
	if entry.transforms.is_some() {
		if groups == 0 {
			TRANSFORMING_ALWAYS.fetch_or(id.bit(), Ordering::Relaxed);
		} else {
			TRANSFORMING_GROUPS.fetch_or(groups, Ordering::Relaxed);
		}
	}
	if TABLE[count].set(entry).is_err() {
		unreachable!("extension ids are handed out once, under the lock");
	}
	COUNT.store(count + 1, Ordering::Release);
	id
}

/// The extensions owning longhand `p` ([`ExtensionDesc::properties`]), by
/// [`ExtensionId::bit`]: one relaxed load.
pub(crate) fn owning(p: Property) -> u64 {
	OWNERS
		.get(p.index())
		.map_or(0, |owners| owners.load(Ordering::Relaxed))
}

/// The set bits of `set`, lowest first.
fn bits(mut set: u64) -> impl Iterator<Item = usize> {
	std::iter::from_fn(move || {
		(set != 0).then(|| {
			let i = set.trailing_zeros() as usize;
			set &= set - 1;
			i
		})
	})
}

/// Stands in for an extension while one of its hooks runs.
struct Vacant;

impl ElementExtension for Vacant {}

/// A document's extension instances.
pub(crate) struct Extensions {
	/// Instances by id: the extensions registered when the document was
	/// created.
	slots:      Box<[Box<dyn ElementExtension>]>,
	/// Their rows.
	table:      Box<[&'static Entry]>,
	/// What an element declaring nothing computes: groups shared with it
	/// hold no declared longhand.
	undeclared: Rc<ComputedStyle>,
	/// The extensions that [`ElementExtension::reaches`].
	reach:      u64,
}

impl Extensions {
	/// Instantiates every extension registered so far.
	pub(crate) fn new() -> Self {
		let table: Box<[&'static Entry]> = registered().collect();
		let slots: Box<[Box<dyn ElementExtension>]> = table
			.iter()
			.enumerate()
			.map(|(i, entry)| (entry.create)(ExtensionId(i as u8)))
			.collect();
		let reach = slots
			.iter()
			.enumerate()
			.filter(|(_, extension)| extension.reaches())
			.fold(0, |set, (i, _)| set | (1 << i));
		Self { slots, table, undeclared: crate::style::undeclared_style(), reach }
	}

	/// Takes the undeclared style again: the restyle that calls this rebuilt
	/// it for longhands registered since.
	pub(crate) fn refresh_undeclared(&mut self) {
		self.undeclared = crate::style::undeclared_style();
	}

	/// The extensions registered so far painting `style`
	/// ([`ExtensionDesc::paints`]); a document skips those it predates.
	pub(crate) fn painting(style: &ComputedStyle) -> u64 {
		let groups = PAINTING_GROUPS.load(Ordering::Relaxed);
		let always = PAINTING_ALWAYS.load(Ordering::Relaxed);
		if groups == 0 && always == 0 {
			return 0;
		}
		if always == 0 && !crate::style::departs_undeclared(style, groups) {
			return 0;
		}
		registered()
			.enumerate()
			.filter(|(_, entry)| {
				entry.paints.is_some_and(|paints| {
					(entry.groups == 0 || crate::style::departs_undeclared(style, entry.groups))
						&& paints(style)
				})
			})
			.fold(0, |set, (i, _)| set | (1 << i))
	}

	/// The extensions registered so far transforming `style`
	/// ([`ExtensionDesc::transforms`]); a document skips those it predates.
	pub(crate) fn transforming(style: &ComputedStyle) -> u64 {
		let groups = TRANSFORMING_GROUPS.load(Ordering::Relaxed);
		let always = TRANSFORMING_ALWAYS.load(Ordering::Relaxed);
		if groups == 0 && always == 0 {
			return 0;
		}
		if always == 0 && !crate::style::departs_undeclared(style, groups) {
			return 0;
		}
		registered()
			.enumerate()
			.filter(|(_, entry)| {
				entry.transforms.is_some_and(|transforms| {
					(entry.groups == 0 || crate::style::departs_undeclared(style, entry.groups))
						&& transforms(style)
				})
			})
			.fold(0, |set, (i, _)| set | (1 << i))
	}

	/// The extensions that currently reach ([`ElementExtension::reaches`]).
	pub(crate) const fn reach(&self) -> u64 {
		self.reach
	}
}

/// Runs `hook` on extension `i` with the document, the extension moved out
/// of it meanwhile, then notes whether it reaches.
fn with<R>(
	doc: &mut Document,
	i: usize,
	hook: impl FnOnce(&mut dyn ElementExtension, &mut Document) -> R,
) -> R {
	let mut extension = std::mem::replace(&mut doc.extensions.slots[i], Box::new(Vacant));
	let out = crate::style::extension_hook(doc, |doc| hook(&mut *extension, doc));
	let extensions = &mut doc.extensions;
	if extension.reaches() {
		extensions.reach |= 1 << i;
	} else {
		extensions.reach &= !(1 << i);
	}
	extensions.slots[i] = extension;
	out
}

/// Runs `hook` on every extension in id order.
fn each(doc: &mut Document, mut hook: impl FnMut(&mut dyn ElementExtension, &mut Document)) {
	for i in 0..doc.extensions.slots.len() {
		with(doc, i, &mut hook);
	}
}

/// Tells the extensions concerned that `node`'s computed style changed to
/// `style` (restyle finalization): those tracking `node`, and those with a
/// longhand whose value differs from the undeclared style's, looked at only
/// in value groups `style` does not share with it (registered longhands
/// share groups between registrants).
pub(crate) fn style_changed(doc: &mut Document, node: NodeId, style: &ComputedStyle) {
	let extensions = &doc.extensions;
	let undeclared = &*extensions.undeclared;
	let mut call = doc.nodes[node].tracked;
	for (i, entry) in extensions.table.iter().enumerate() {
		if entry.groups != 0
			&& style.departs(undeclared, entry.groups)
			&& entry
				.properties
				.iter()
				.any(|&p| style.get(p) != undeclared.get(p))
		{
			call |= 1 << i;
		}
	}
	for i in bits(call) {
		let interest = with(doc, i, |extension, doc| extension.style_changed(doc, node, style));
		let tracked = &mut doc.nodes[node].tracked;
		match interest {
			Interest::Track => *tracked |= 1 << i,
			Interest::Ignore => *tracked &= !(1 << i),
		}
	}
}

/// Tells the extensions tracking `node` ([`crate::Node::tracked`]) that it
/// was removed.
pub(crate) fn removed(doc: &mut Document, node: NodeId, tracked: u64) {
	for i in bits(tracked) {
		with(doc, i, |extension, doc| extension.removed(doc, node));
	}
}

/// [`ElementExtension::tick`] of every extension.
pub(crate) fn tick(doc: &mut Document) {
	each(doc, |extension, doc| extension.tick(doc));
}

/// [`ElementExtension::laid_out`] of every extension.
pub(crate) fn laid_out(doc: &mut Document) {
	each(doc, |extension, doc| extension.laid_out(doc));
}

/// [`ExtensionDesc::prepare`] of the extensions having one, in id order; a
/// test of the table per build when none has.
pub(crate) fn prepare(doc: &mut Document, gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) {
	for i in 0..doc.extensions.table.len() {
		if let Some(prepare) = doc.extensions.table[i].prepare {
			prepare(ExtensionId(i as u8), doc, gpu, renderer);
		}
	}
}

/// [`ElementExtension::end_scene`] of every extension, then
/// [`ExtensionDesc::finish`] of those having one in id order (a test of the
/// table per build when none has), the document's scene taken out
/// meanwhile.
pub(crate) fn end_scene(doc: &mut Document, gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) {
	let mut scene =
		std::mem::replace(&mut doc.paint.scene, gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT));
	each(doc, |extension, doc| extension.end_scene(doc, &mut scene));
	for i in 0..doc.extensions.table.len() {
		if let Some(finish) = doc.extensions.table[i].finish {
			finish(ExtensionId(i as u8), doc, &mut scene, gpu, renderer);
		}
	}
	doc.paint.scene = scene;
}

/// Whether an extension waits for the next scene to capture the frame
/// ([`ElementExtension::capture_pending`]).
pub(crate) fn capture_pending(doc: &Document) -> bool {
	doc.extensions
		.slots
		.iter()
		.any(|extension| extension.capture_pending())
}

/// [`ElementExtension::flushed`] of every extension.
pub(crate) fn flushed(doc: &mut Document) {
	each(doc, |extension, doc| extension.flushed(doc));
}

/// [`ElementExtension::hidden`] of every extension.
pub(crate) fn hidden(doc: &mut Document) {
	each(doc, |extension, doc| extension.hidden(doc));
}

/// [`ElementExtension::seek`] of every extension.
pub(crate) fn seek(doc: &mut Document, ms: f64) {
	each(doc, |extension, doc| extension.seek(doc, ms));
}

/// Whether some extension needs a frame on every refresh.
pub(crate) fn active(doc: &Document) -> bool {
	doc.extensions
		.slots
		.iter()
		.any(|extension| extension.active(doc))
}

/// The earliest frame any extension requests. A display-rate request wins.
pub(crate) fn motion_due(doc: &Document) -> Option<f64> {
	let mut next: Option<f64> = None;
	for extension in &doc.extensions.slots {
		if let Some(at) = extension.motion_due(doc) {
			if at <= doc.now {
				return Some(at);
			}
			next = Some(next.map_or(at, |next| at.min(next)));
		}
	}
	next
}

/// Paints the content of the extensions in `set` for `cx.node` (those the
/// document has).
pub(crate) fn paint(cx: &mut PaintCx<'_>, set: u64) {
	let doc = cx.doc;
	for i in bits(set) {
		if let Some(extension) = doc.extensions.slots.get(i) {
			extension.paint(cx);
		}
	}
}

/// The union of the ink the extensions in `set` report for `node`.
pub(crate) fn ink(
	doc: &Document,
	node: NodeId,
	style: &ComputedStyle,
	content: gfx::Rect,
	set: u64,
) -> Option<gfx::Rect> {
	bits(set)
		.filter_map(|i| doc.extensions.slots.get(i)?.ink(doc, node, style, content))
		.reduce(|a, b| a.union(&b))
}

/// Corrected corner geometry, if a transforming extension supplies it.
pub(crate) fn local_radii(doc: &Document, node: NodeId, set: u64) -> Option<gfx::Radii> {
	bits(set).find_map(|i| doc.extensions.slots.get(i)?.local_radii(doc, node))
}

/// The transforms of the extensions in `set` for `node`, composed in id
/// order (the lowest applies last); `None` when all are the identity.
pub(crate) fn transform(doc: &Document, node: NodeId, origin: Vec2, set: u64) -> Option<Mat4> {
	bits(set)
		.filter_map(|i| doc.extensions.slots.get(i)?.transform(doc, node, origin))
		.reduce(|outer, inner| outer * inner)
}

/// Whether a reaching extension affects `node`'s subtree
/// ([`ElementExtension::affects_subtree`]): one bitset test while none
/// reaches.
pub(crate) fn affects_subtree(doc: &Document, node: NodeId) -> bool {
	let reach = doc.extensions.reach;
	reach != 0 && bits(reach).any(|i| doc.extensions.slots[i].affects_subtree(doc, node))
}

/// Visits the owners and anchors of clock-driven paint in reaching extensions.
pub(crate) fn visit_timed_paint(doc: &Document, mut visit: impl FnMut(NodeId, NodeId)) {
	for i in bits(doc.extensions.reach) {
		doc.extensions.slots[i].visit_timed_paint(&mut visit);
	}
}

/// `base`, `node`'s ink, grown by the reaching extensions
/// ([`ElementExtension::ink_reach`]).
pub(crate) fn ink_reach(doc: &Document, node: NodeId, base: gfx::Rect) -> gfx::Rect {
	let reach = doc.extensions.reach;
	if reach == 0 {
		return base;
	}
	bits(reach).fold(base, |ink, i| doc.extensions.slots[i].ink_reach(doc, node, ink))
}

/// Whether a reaching extension anchors ink at IFC root `node`
/// ([`ElementExtension::anchors_inline`]).
pub(crate) fn anchors_inline(doc: &Document, node: NodeId) -> bool {
	let reach = doc.extensions.reach;
	reach != 0 && bits(reach).any(|i| doc.extensions.slots[i].anchors_inline(doc, node))
}

/// The first reaching extension's effects for a glyph run
/// ([`ElementExtension::run_effects`]); `false` paints it as shaped.
pub(crate) fn run_effects(
	doc: &Document,
	holder: NodeId,
	span: NodeId,
	memo: &mut SpanMemo,
	run: &text::GlyphRun,
	pens: Affine2,
	out: &mut Vec<gfx::GlyphEffect>,
) -> bool {
	let reach = doc.extensions.reach;
	reach != 0
		&& bits(reach)
			.any(|i| doc.extensions.slots[i].run_effects(doc, holder, span, memo, run, pens, out))
}

/// [`ElementExtension::paint_inline`] of the reaching extensions.
pub(crate) fn paint_inline(cx: &mut InlinePaintCx<'_>) {
	let doc = cx.doc;
	for i in bits(doc.extensions.reach) {
		doc.extensions.slots[i].paint_inline(cx);
	}
}

/// [`ElementExtension::linked`] of the reaching extensions.
pub(crate) fn linked(doc: &mut Document, node: NodeId, parent: NodeId) {
	for i in bits(doc.extensions.reach) {
		with(doc, i, |extension, doc| extension.linked(doc, node, parent));
	}
}

/// [`ElementExtension::unlinked`] of the reaching extensions.
pub(crate) fn unlinked(doc: &mut Document, node: NodeId, parent: NodeId, live: bool) {
	for i in bits(doc.extensions.reach) {
		with(doc, i, |extension, doc| extension.unlinked(doc, node, parent, live));
	}
}

/// [`ElementExtension::text_changed`] of the reaching extensions.
pub(crate) fn text_changed(doc: &mut Document, node: NodeId) {
	for i in bits(doc.extensions.reach) {
		with(doc, i, |extension, doc| extension.text_changed(doc, node));
	}
}

/// Lets the extensions whose longhands the document's styles declare
/// replace `node`'s text ([`ElementExtension::replace_text`]), in id order:
/// whether one did. One bitset test in documents declaring none.
pub(crate) fn replace_text(doc: &mut Document, node: NodeId, text: &str, frame: bool) -> bool {
	bits(doc.styles.declared_extensions()).any(|i| {
		let Some(replace) = doc.extensions.slots.get(i).and_then(|e| {
			if frame {
				e.replace_frame_text()
			} else {
				e.replace_text()
			}
		}) else {
			return false;
		};
		replace(doc, ExtensionId(i as u8), node, text)
	})
}

impl Document {
	/// The document's instance of extension `id` as `E`; `None` for another
	/// type or while one of its own hooks runs.
	pub fn extension<E: ElementExtension>(&self, id: ExtensionId) -> Option<&E> {
		let extension: &dyn Any = &**self.extensions.slots.get(id.index())?;
		extension.downcast_ref()
	}

	/// Runs `f` on the document's instance of extension `id` as `E` with the
	/// document, the instance moved out of it meanwhile (as during its
	/// hooks); `None` for another type or while one of its hooks runs.
	pub fn with_extension<E: ElementExtension, R>(
		&mut self,
		id: ExtensionId,
		f: impl FnOnce(&mut E, &mut Self) -> R,
	) -> Option<R> {
		let i = id.index();
		let slot: &dyn Any = &**self.extensions.slots.get(i)?;
		if !slot.is::<E>() {
			return None;
		}
		let out = with(self, i, |extension, doc| {
			let extension: &mut dyn Any = extension;
			match extension.downcast_mut::<E>() {
				Some(extension) => f(extension, doc),
				None => unreachable!("checked before moving it out"),
			}
		});
		// Even a callback that flushed while the slot was vacant can leave
		// private extension state to publish when geometry is next read.
		self.flush_stamp = None;
		Some(out)
	}

	/// Notes that an extension's transform of `node`
	/// ([`ElementExtension::transform`]) changed: its geometry, hit testing
	/// and accessibility bounds refresh and its layer recomposites, without
	/// layout or raster work.
	pub fn extension_transform_changed(&mut self, node: NodeId) {
		self.moved(node);
		self.input.moved(node);
		self.recomposite(node);
	}

	/// Whether extension `id` tracks `node` ([`Interest::Track`]).
	pub fn extension_tracks(&self, id: ExtensionId, node: NodeId) -> bool {
		self.contains(node) && self.node(node).tracked & id.bit() != 0
	}

	/// Makes extension `id` track `node` outside a style change (state it
	/// holds for the node by other means): it hears the node's style
	/// changes and removal until it answers [`Interest::Ignore`]. Does
	/// nothing for an extension registered after the document was created.
	pub fn track_extension(&mut self, id: ExtensionId, node: NodeId) {
		if self.contains(node) && id.index() < self.extensions.slots.len() {
			self.nodes[node].tracked |= id.bit();
		}
	}
}
