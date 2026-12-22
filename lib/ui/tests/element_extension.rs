//! Element extensions through a real Document: restyle dispatch gated by the
//! extension's value groups, tracking, removal, frame hooks and paint, and
//! registration after documents exist.
//!
//! The extension and property tables are process-wide and append-only, so
//! each test registers extensions and longhands of its own.

use std::{cell::Cell, sync::LazyLock};

use aiden_color::{Rgba, Rgba8};
use aiden_ui::{
	ComputedStyle, Document, ElementExtension, ExtensionDesc, ExtensionId, Interest, NodeId,
	PaintCx, Tag,
	css::{Invalidation, Property, PropertyDesc, Syntax, Value, register_property},
	gfx, register_extension,
};

/// A paint-only number longhand named `name`, initially 0.
fn number_longhand(name: &'static str) -> Property {
	register_property(PropertyDesc {
		name,
		syntax: Syntax::Number,
		initial: "0",
		inherited: false,
		animatable: true,
		invalidation: Invalidation::Paint,
	})
}

/// The first test's longhand, registered at its start.
static GLOW: LazyLock<Property> = LazyLock::new(|| number_longhand("-test-glow"));
/// The late test's longhand, registered after its first document.
static LATE_GLOW: LazyLock<Property> = LazyLock::new(|| number_longhand("-test-late-glow"));

/// `p` of `style` as a number.
fn number(style: &ComputedStyle, p: Property) -> f32 {
	match style.get(p) {
		Value::Number(n) => *n,
		_ => 0.0,
	}
}

/// Records every hook call; interested in elements whose `property` is
/// above 0.
struct Probe {
	property: Property,
	changed:  Vec<NodeId>,
	removed:  Vec<NodeId>,
	ticks:    usize,
	flushes:  usize,
	paints:   Cell<usize>,
}

impl Probe {
	const fn new(property: Property) -> Self {
		Self {
			property,
			changed: Vec::new(),
			removed: Vec::new(),
			ticks: 0,
			flushes: 0,
			paints: Cell::new(0),
		}
	}
}

impl ElementExtension for Probe {
	fn style_changed(
		&mut self,
		_doc: &mut Document,
		node: NodeId,
		style: &ComputedStyle,
	) -> Interest {
		self.changed.push(node);
		if number(style, self.property) > 0.0 {
			Interest::Track
		} else {
			Interest::Ignore
		}
	}

	fn tick(&mut self, _doc: &mut Document) {
		self.ticks += 1;
	}

	fn flushed(&mut self, _doc: &mut Document) {
		self.flushes += 1;
	}

	fn paint(&self, cx: &mut PaintCx<'_>) {
		self.paints.set(self.paints.get() + 1);
		cx.scene.fill(
			cx.content.raw(),
			gfx::Radii::ZERO,
			&gfx::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)),
		);
	}

	fn ink(
		&self,
		_doc: &Document,
		_node: NodeId,
		_style: &ComputedStyle,
		content: gfx::Rect,
	) -> Option<gfx::Rect> {
		Some(content)
	}

	fn removed(&mut self, _doc: &mut Document, node: NodeId) {
		self.removed.push(node);
	}
}

/// A document with `css`, 100 × 100.
fn document(css: &str) -> Document {
	let mut doc = Document::new();
	doc.set_viewport(100.0, 100.0, 1.0);
	let errors = doc.add_sheet("extension.css", css);
	assert!(errors.is_empty(), "{errors:?}");
	doc
}

/// Appends a `div` with `class` to `parent`.
fn element(doc: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let node = doc.create(Tag::Div);
	doc.add_class(node, class);
	doc.append(parent, node);
	node
}

/// The document's probe for extension `id`.
fn probe(doc: &Document, id: ExtensionId) -> &Probe {
	doc.extension::<Probe>(id).expect("the probe")
}

/// The document rendered, when a GPU is available.
fn render(doc: &mut Document) -> Option<gfx::Image> {
	let gpu = gfx::Gpu::new().ok()?;
	let mut renderer = gfx::Renderer::new(&gpu);
	doc.update(doc.now);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	Some(renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 100, 100, 1.0, Rgba::WHITE))
}

#[test]
fn extensions_hear_only_declaring_or_tracked_elements_and_paint_their_looks() {
	let property = *GLOW;
	let id = register_extension(ExtensionDesc {
		name:       "test-glow",
		properties: vec![property],
		paints:     Some(|style| number(style, *GLOW) > 0.0),
		transforms: None,
		prepare:    None,
		finish:     None,
		create:     |_| -> Box<dyn ElementExtension> { Box::new(Probe::new(*GLOW)) },
	});
	assert_eq!(id.name(), "test-glow");

	let mut doc = document(
		"body{margin:0} div{width:20px;height:20px}
		 .glow{-test-glow:1} .off{-test-glow:0} .red{color:red}",
	);
	let body = doc.body();
	let lit = element(&mut doc, body, "glow");
	let plain = element(&mut doc, body, "plain");
	doc.update(0.0);
	let changed = probe(&doc, id).changed.len();
	assert!(changed > 0, "the declaring element is dispatched");
	assert!(
		probe(&doc, id).changed.iter().all(|&node| node == lit),
		"only the declaring element is dispatched"
	);
	assert!(doc.extension_tracks(id, lit));
	assert!(!doc.extension_tracks(id, plain));
	assert_eq!(probe(&doc, id).ticks, 1, "update ticks every extension");
	assert!(probe(&doc, id).flushes >= 1, "flush reaches every extension");

	// A restyle that declares none of its longhands does not reach it.
	doc.add_class(plain, "red");
	doc.update(doc.now);
	assert_eq!(probe(&doc, id).changed.len(), changed);
	// A tracked element hears every change, also one leaving its longhands
	// at their initial values, and stops being tracked when the extension
	// loses interest.
	doc.add_class(lit, "red");
	doc.update(doc.now);
	assert_eq!(probe(&doc, id).changed.len(), changed + 1);
	doc.add_class(lit, "off");
	doc.update(doc.now);
	assert_eq!(probe(&doc, id).changed.len(), changed + 2);
	assert!(!doc.extension_tracks(id, lit));
	doc.add_class(lit, "red");
	doc.remove_class(lit, "red");
	doc.update(doc.now);
	assert_eq!(probe(&doc, id).changed.len(), changed + 2, "untracked and undeclared again");
	doc.remove_class(lit, "off");
	doc.update(doc.now);
	assert!(doc.extension_tracks(id, lit));

	// Paint and ink reach boxes whose look the extension paints.
	if let Some(image) = render(&mut doc) {
		assert!(probe(&doc, id).paints.get() >= 1);
		assert_eq!(image.pixel(10, 10), Rgba8([255, 0, 0, 255]), "the extension painted the box");
		assert_eq!(image.pixel(10, 30), Rgba8([255, 255, 255, 255]), "not the plain box");
	}

	// Removal reaches only the extensions tracking the element.
	doc.remove(plain);
	doc.remove(lit);
	assert_eq!(probe(&doc, id).removed, [lit]);
}

#[test]
fn an_extension_registered_after_a_document_exists_runs_in_documents_created_later() {
	const CSS: &str = "body{margin:0} div{width:20px;height:20px} .lit{-test-late-glow:1}";
	let mut early = document("body{margin:0} div{width:20px;height:20px}");
	let body = early.body();
	let before = element(&mut early, body, "lit");
	early.update(0.0);

	let property = *LATE_GLOW;
	let id = register_extension(ExtensionDesc {
		name:       "test-late-glow",
		properties: vec![property],
		paints:     Some(|style| number(style, *LATE_GLOW) > 0.0),
		transforms: None,
		prepare:    None,
		finish:     None,
		create:     |_| -> Box<dyn ElementExtension> { Box::new(Probe::new(*LATE_GLOW)) },
	});

	// The earlier document reads the new longhand (initial on the styles it
	// computed before, declared by sheets parsed after) and skips the
	// extension it predates.
	assert_eq!(number(&early.node(before).style().computed, property), 0.0);
	let errors = early.add_sheet("late.css", CSS);
	assert!(errors.is_empty(), "{errors:?}");
	early.update(16.0);
	assert_eq!(number(&early.node(before).style().computed, property), 1.0);
	assert!(early.extension::<Probe>(id).is_none(), "not instantiated in the earlier document");
	early.track_extension(id, before);
	assert!(!early.extension_tracks(id, before));
	if let Some(image) = render(&mut early) {
		assert_eq!(image.pixel(10, 10), Rgba8([255, 255, 255, 255]), "nothing paints for it");
	}

	// A document created after the registration runs it.
	let mut doc = document(CSS);
	let body = doc.body();
	let lit = element(&mut doc, body, "lit");
	let plain = element(&mut doc, body, "plain");
	doc.update(0.0);
	let changed = &probe(&doc, id).changed;
	assert!(!changed.is_empty(), "the declaring element is dispatched");
	assert!(changed.iter().all(|&node| node == lit), "only the declaring element is dispatched");
	assert!(doc.extension_tracks(id, lit));
	assert!(!doc.extension_tracks(id, plain));
	if let Some(image) = render(&mut doc) {
		assert_eq!(image.pixel(10, 10), Rgba8([255, 0, 0, 255]), "the extension painted the box");
		assert_eq!(image.pixel(10, 30), Rgba8([255, 255, 255, 255]), "not the plain box");
	}
}
