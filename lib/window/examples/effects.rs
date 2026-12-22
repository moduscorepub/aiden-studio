//! CSS-authored native P1–P9 gallery on the standard app runtime.
//!
//! `cargo run -p aiden-window --example effects -- shot --theme both --size
//! 1440x900` Repeat at `--size 1280x800`; `serve` / `ctl state` expose the same
//! document. Rust mounts DOM, changes classes/text, requests subtree
//! transitions and subscribes to corrected-FLIP milestones. All other visual
//! configuration is authored in CSS. `fx-start`, `fx-reverse`, `fx-cancel`,
//! `fx-seek`, `fx-snapshot`, `fx-caret` and `fx-assert` are deterministic
//! scenario commands; no secondary render harness.
use std::{
	cell::{Cell, RefCell},
	fmt,
	rc::Rc,
};

use serde_json::{Value, json};
use aiden_effects::{
	follow::DocumentFollow,
	glyph::DocumentGlyphEffects,
	mirror::DocumentMirrors,
	particles::DocumentParticles,
	snapshot::{DocumentTransitions, SnapshotPlayback},
};
use aiden_harness::{CommandError, Settle, scenario::World as WorldCommand};
use aiden_kit::{
	Theme,
	motion::{self, FlipRect, Spring, SpringAnimation, SpringCallbacks, SpringRun},
};
use aiden_ui::{
	AttrValue, CaretAnimation, Document, EventKind, Key, NodeId, Preferences, Tag, sheet,
	snapshot::{Snapshot, SnapshotStatus},
};
use aiden_window::{
	Doc, Mode,
	grammar::{Arg, Grammar},
};

const SAMPLE: &str = "Resolve cafe\u{301} · 👩🏽‍💻 · שלום";
const MORPHED: &str = "Resolved cafe\u{301} · 👩🏽‍💻 · مرحبا";

type Actions = Rc<RefCell<Vec<Box<dyn FnOnce(&mut Gallery)>>>>;

/// A retained CSS-authored document and its explicitly requested capture/FLIP
/// handles.
pub struct Gallery {
	ui:                 Document,
	theme:              Theme,
	system_dark:        Option<bool>,
	reduce_button:      NodeId,
	shapes:             [NodeId; 2],
	separated:          bool,
	colors:             [NodeId; 3],
	glyph:              NodeId,
	number:             NodeId,
	morph_new:          bool,
	numeric_up:         bool,
	caret_input:        NodeId,
	snapshot_stage:     NodeId,
	source:             Rc<Cell<Option<NodeId>>>,
	pending_snapshot:   Rc<RefCell<Option<Snapshot>>>,
	playback:           Rc<RefCell<Option<SnapshotPlayback>>>,
	mirror:             bool,
	capture_generation: Rc<Cell<u64>>,
	capture_error:      Rc<RefCell<Option<String>>>,
	bud:                NodeId,
	glow:               NodeId,
	ripple:             NodeId,
	particles:          [NodeId; 3],
	follow:             NodeId,
	spring:             NodeId,
	flip_node:          NodeId,
	flip_content:       NodeId,
	flip:               Option<SpringRun>,
	flip_endpoints:     Option<(FlipRect, FlipRect)>,
	expanded:           bool,
	perceptual:         Rc<Cell<usize>>,
	settled:            Rc<Cell<usize>>,
	cancelled:          usize,
	status:             NodeId,
	actions:            Actions,
}
impl Doc for Gallery {
	fn ui(&mut self) -> &mut Document {
		&mut self.ui
	}

	fn preferences(&mut self, system: Preferences) -> Preferences {
		if self.system_dark.replace(system.dark) != Some(system.dark) {
			self.set_theme(if system.dark {
				Theme::Dark
			} else {
				Theme::Light
			});
		}
		system
	}

	fn app_frame_pending(&self) -> bool {
		!self.actions.borrow().is_empty()
	}

	fn tick(&mut self, _now_ms: f64) -> bool {
		self.drain_actions();
		false
	}

	fn fit(&mut self, _now_ms: f64) -> bool {
		self.drain_actions();
		let pressed = if self.ui.reduced_motion {
			"true"
		} else {
			"false"
		};
		self
			.ui
			.set_attr(self.reduce_button, "aria-pressed", pressed);
		false
	}
}
fn node(ui: &mut Document, parent: NodeId, tag: Tag, class: &str, text: &str) -> NodeId {
	let n = ui.create(tag);
	for class in class.split_whitespace() {
		ui.add_class(n, class);
	}
	if !text.is_empty() {
		ui.append_text(n, text);
	}
	ui.append(parent, n);
	n
}
fn button(
	ui: &mut Document,
	actions: &Actions,
	parent: NodeId,
	id: impl Into<AttrValue>,
	label: &'static str,
	action: impl Fn(&mut Gallery) + 'static,
) -> NodeId {
	let n = node(ui, parent, Tag::Button, "btn sm", label);
	ui.set_attr(n, "id", id);
	ui.set_attr(n, "title", label);
	let actions = Rc::clone(actions);
	let action: Rc<dyn Fn(&mut Gallery)> = Rc::new(action);
	ui.on(n, EventKind::Click, move |_, _| {
		let action = Rc::clone(&action);
		actions.borrow_mut().push(Box::new(move |app| action(app)));
	});
	n
}
fn tile(ui: &mut Document, grid: NodeId, title: &str, detail: &str) -> (NodeId, NodeId) {
	let card = node(ui, grid, Tag::Section, "fx-tile", "");
	node(ui, card, Tag::H2, "", title);
	node(ui, card, Tag::P, "fx-detail", detail);
	let stage = node(ui, card, Tag::Div, "fx-stage", "");
	let tools = node(ui, card, Tag::Div, "fx-tools", "");
	(stage, tools)
}
fn options() -> aiden_platform::WindowOptions {
	aiden_platform::WindowOptions {
		title: "Aiden · CSS effects laboratory".into(),
		size: aiden_platform::Size::new(1440.0, 900.0),
		min_size: aiden_platform::Size::new(1000.0, 720.0),
		titlebar_height: 56.0,
		traffic_lights_x: 18.0,
		chrome: aiden_platform::Chrome::Integrated,
		..Default::default()
	}
}

/// Mounts exactly the same CSS effects in a native window and headless
/// scenario.
#[aiden_window::app(name="effects",id="ca.rbc.aidenstudio.effects",world=World,window=options,goldens="goldens/effects",default_shots=["overview","css-authoring","motion","snapshots","lifecycle","accessibility","caret"],appearances=[false,true],extensions=[aiden_kit::chrome::Chrome,aiden_devtools::Devtools,aiden_spelling::Spelling],plugins=[aiden_effects::Effects],state=Gallery::state)]
pub fn boot(_: &[String], _: Mode) -> Result<Gallery, String> {
	let mut ui = <Gallery as aiden_window::App>::new_ui();
	aiden_kit::install(&mut ui, &[&aiden_theme_rbc::GEIST]);
	ui.add_style(sheet!("effects/effects.css", effects));
	let actions = Actions::default();
	let body = ui.body();
	let top = node(&mut ui, body, Tag::Header, "fx-top", "");
	node(&mut ui, top, Tag::H1, "", "Effects laboratory");
	node(&mut ui, top, Tag::Span, "fx-subtitle", "CSS extensions / P1–P9");
	let tools = node(&mut ui, top, Tag::Div, "fx-main-tools", "");
	button(&mut ui, &actions, tools, "run-all", "Run all", |a| a.start("all"));
	button(&mut ui, &actions, tools, "reverse", "Reverse", Gallery::reverse);
	button(&mut ui, &actions, tools, "cancel", "Cancel · Esc", Gallery::cancel);
	button(&mut ui, &actions, tools, "seek", "Seek 300 ms", |a| a.seek(300.0));
	button(&mut ui, &actions, tools, "reset", "Reset", Gallery::reset);
	button(&mut ui, &actions, tools, "theme", "Light / dark", |a| a.set_theme(a.theme.toggled()));
	let reduce_button = button(&mut ui, &actions, tools, "reduced", "Reduce motion", |a| {
		let on = !a.ui.reduced_motion;
		a.ui.set_reduced_motion(on);
	});
	let grid = node(&mut ui, body, Tag::Main, "fx-grid", "");
	let (stage, t) = tile(
		&mut ui,
		grid,
		"01 / Joined geometry",
		"CSS shape-union · rounded + squircle · ten members",
	);
	let shape = node(&mut ui, stage, Tag::Div, "fx-union", "");
	button(&mut ui, &actions, t, "shape-toggle", "Join / separate", Gallery::toggle_shapes);
	let (stage, t) = tile(
		&mut ui,
		grid,
		"02 / Liquid glass",
		"CSS backdrop-filter: glass() · shaped by shape-union",
	);
	ui.add_class(stage, "fx-detail-backdrop");
	let glass = node(&mut ui, stage, Tag::Div, "fx-glass", "");
	button(&mut ui, &actions, t, "glass-toggle", "Change glass geometry", Gallery::toggle_shapes);
	let (stage, t) = tile(
		&mut ui,
		grid,
		"03 / Color in motion",
		"CSS color-field / mesh-gradient / perimeter-gradient",
	);
	ui.add_class(stage, "fx-colors");
	let colors =
		["fx-color-field", "fx-mesh", "fx-perimeter"].map(|c| node(&mut ui, stage, Tag::Div, c, ""));
	button(&mut ui, &actions, t, "colors-start", "Animate color", |a| a.start("colors"));
	let (stage, t) = tile(
		&mut ui,
		grid,
		"04 / Shaped glyphs",
		"CSS-selected reveal / set_text morph / numeric roll",
	);
	ui.add_class(stage, "fx-typography");
	let glyph = node(&mut ui, stage, Tag::Div, "fx-glyph", SAMPLE);
	let number = node(&mut ui, stage, Tag::Div, "fx-number", "1298");
	button(&mut ui, &actions, t, "glyph-reveal", "Reveal", |a| a.start("glyphs"));
	button(&mut ui, &actions, t, "glyph-morph", "Morph", |a| a.start("morph"));
	button(&mut ui, &actions, t, "glyph-roll", "Roll ±", |a| a.start("roll"));
	let (snapshot_stage, t) = tile(
		&mut ui,
		grid,
		"05 / CSS snapshot transitions",
		"Capture then remove · mirror-first-child background",
	);
	ui.add_class(snapshot_stage, "fx-snapshot-stage");
	for kind in ["fade", "blur", "wipe", "genie", "poof", "mirror"] {
		button(&mut ui, &actions, t, format!("snapshot-{kind}"), kind, move |a| a.capture(kind));
	}
	button(&mut ui, &actions, t, "filter-warp", "Warp", |a| a.start("warp"));
	button(&mut ui, &actions, t, "filter-dissolve", "Dust", |a| a.start("dissolve"));
	let (ripple, t) = tile(
		&mut ui,
		grid,
		"06 / Propagating ripple",
		"CSS ripple + animated -aiden-time · finite wave",
	);
	ui.add_class(ripple, "fx-ripple");
	node(&mut ui, ripple, Tag::Span, "fx-ripple-label", "A real content layer");
	button(&mut ui, &actions, t, "ripple-start", "Press ripple", |a| a.start("ripple"));
	let (stage, t) = tile(
		&mut ui,
		grid,
		"07 / Filter and blend",
		"CSS gradient-mask variable blur · alpha-matrix goo",
	);
	ui.add_class(stage, "fx-filter-stage");
	node(&mut ui, stage, Tag::Div, "fx-variable-blur fx-detail-backdrop", "");
	let goo = node(&mut ui, stage, Tag::Div, "fx-goo", "");
	node(&mut ui, goo, Tag::Span, "", "goo");
	node(&mut ui, goo, Tag::Div, "fx-goo-orb", "");
	let swatches = node(&mut ui, stage, Tag::Div, "fx-swatches", "");
	for (class, label) in [
		("contrast", "C"),
		("hue", "H"),
		("invert", "I"),
		("sepia", "S"),
		("alpha", "α"),
		("add", "+"),
		("ordered", "BC"),
		("reversed", "CB"),
	] {
		let s = node(&mut ui, swatches, Tag::Div, class, label);
		ui.set_attr(s, "title", class);
	}
	node(
		&mut ui,
		t,
		Tag::Span,
		"fx-caption",
		"C contrast · H hue · I invert · S sepia · + additive",
	);
	let (stage, t) = tile(
		&mut ui,
		grid,
		"08 / Seeded particles",
		"CSS particles(sparks / confetti / poof, 42, count)",
	);
	let particles = ["fx-particles sparks", "fx-particles confetti", "fx-particles poof"]
		.map(|c| node(&mut ui, stage, Tag::Div, c, ""));
	button(&mut ui, &actions, t, "particles-start", "Burst all", |a| a.start("particles"));
	button(&mut ui, &actions, t, "particles-stop", "Cancel particles", |a| {
		for n in a.particles {
			a.ui.remove_class(n, "run");
		}
	});
	let (stage, t) = tile(
		&mut ui,
		grid,
		"09 / Physical response",
		"CSS follow + squash + spring timing · corrected FLIP",
	);
	let follow = node(&mut ui, stage, Tag::Div, "fx-follow", "Follow");
	let spring = node(&mut ui, stage, Tag::Div, "fx-spring", "Spring");
	let flip_node = node(&mut ui, stage, Tag::Div, "fx-flip", "");
	let flip_content = node(&mut ui, flip_node, Tag::Span, "", "Unscaled type");
	button(&mut ui, &actions, t, "physics-start", "Follow / FLIP", |a| a.start("physics"));
	button(&mut ui, &actions, t, "physics-reverse", "Retarget", Gallery::reverse);
	let footer = node(&mut ui, body, Tag::Footer, "fx-footer", "");
	let status = node(&mut ui, footer, Tag::Span, "", "Idle · CSS authors every primary effect");
	ui.set_attr(status, "role", "status");
	let preview = node(&mut ui, footer, Tag::Div, "fx-compositions", "");
	let bud = node(&mut ui, preview, Tag::Div, "fx-mini fx-bud", "");
	let glow = node(&mut ui, preview, Tag::Div, "fx-mini fx-glow", "");
	for (label, kind) in [
		("Bud", "bud"),
		("Absorb", "absorb"),
		("Materialize", "materialize"),
		("Living color", "living"),
		("Rim glow", "rim"),
	] {
		button(&mut ui, &actions, footer, format!("effect-{kind}"), label, move |a| a.start(kind));
	}
	let caret_input = node(&mut ui, footer, Tag::Input, "fx-caret", "");
	for (name, value) in [
		("id", "caret-input"),
		("type", "text"),
		("placeholder", "Type to hold the caret"),
		("aria-label", "Breathing caret sample"),
		("title", "Breathing caret sample"),
	] {
		ui.set_attr(caret_input, name, value);
	}
	button(&mut ui, &actions, footer, "caret-breathe", "Caret", |a| a.caret("breathing"));
	let q = Rc::clone(&actions);
	ui.on(body, EventKind::KeyDown, move |_, e| {
		if e.key == Some(Key::Escape) {
			q.borrow_mut().push(Box::new(Gallery::cancel));
			e.prevent();
		}
	});
	let mut app = Gallery {
		ui,
		theme: Theme::Light,
		system_dark: None,
		reduce_button,
		shapes: [shape, glass],
		separated: false,
		colors,
		glyph,
		number,
		morph_new: false,
		numeric_up: false,
		caret_input,
		snapshot_stage,
		source: Rc::default(),
		pending_snapshot: Rc::default(),
		playback: Rc::default(),
		mirror: false,
		capture_generation: Rc::default(),
		capture_error: Rc::default(),
		bud,
		glow,
		ripple,
		particles,
		follow,
		spring,
		flip_node,
		flip_content,
		flip: None,
		flip_endpoints: None,
		expanded: false,
		perceptual: Rc::default(),
		settled: Rc::default(),
		cancelled: 0,
		status,
		actions,
	};
	app.restore_source();
	Ok(app)
}
impl Gallery {
	fn drain_actions(&mut self) {
		let actions = std::mem::take(&mut *self.actions.borrow_mut());
		for action in actions {
			action(self);
		}
	}

	fn set_theme(&mut self, theme: Theme) {
		self.theme = theme;
		self.theme.apply(&mut self.ui);
	}

	fn note(&mut self, text: &str) {
		self.ui.set_text(self.status, text);
	}

	fn restart(&mut self, node: NodeId, class: &str) {
		self.ui.remove_class(node, class);
		// Let CSS see the animation end before reapplying its class.
		self.ui.resolve_pending_styles(node);
		self.ui.add_class(node, class);
	}

	fn toggle_shapes(&mut self) {
		for n in self.shapes {
			self.ui.remove_class(n, "cancelled");
			self.ui.resolve_pending_styles(n);
		}
		self.separated = !self.separated;
		for n in self.shapes {
			self.ui.toggle_class(n, "separated", self.separated);
		}
	}

	fn start(&mut self, kind: &str) {
		if kind == "all" {
			for kind in ["colors", "glyphs", "roll", "particles", "physics", "bud", "rim", "ripple"] {
				self.start(kind);
			}
			return;
		}
		match kind {
			"colors" => {
				for n in self.colors {
					self.restart(n, "run");
				}
			},
			"glyphs" => {
				self.ui.remove_class(self.glyph, "morph");
				self.ui.remove_class(self.glyph, "reveal");
				self.ui.resolve_pending_styles(self.glyph);
				self.ui.set_text(self.glyph, SAMPLE);
				self.ui.add_class(self.glyph, "reveal");
			},
			"morph" => {
				self.ui.remove_class(self.glyph, "reveal");
				self.ui.add_class(self.glyph, "morph");
				self.morph_new = !self.morph_new;
				self
					.ui
					.set_text(self.glyph, if self.morph_new { MORPHED } else { SAMPLE });
			},
			"roll" => {
				self.ui.add_class(self.number, "numeric");
				self.numeric_up = !self.numeric_up;
				self
					.ui
					.set_text(self.number, if self.numeric_up { "1302" } else { "1298" });
			},
			"particles" => {
				for n in self.particles {
					self.restart(n, "run");
				}
			},
			"physics" => self.physics(),
			"bud" | "absorb" | "materialize" => {
				self.ui.remove_class(self.bud, "cancelled");
				self.ui.resolve_pending_styles(self.bud);
				for class in ["bud", "absorb", "materialize"] {
					if class != kind {
						self.ui.remove_class(self.bud, class);
					}
				}
				if kind == "materialize" {
					self.restart(self.bud, kind);
				} else {
					self.ui.add_class(self.bud, kind);
				}
			},
			"living" | "rim" => {
				for class in ["living", "rim"] {
					self.ui.remove_class(self.glow, class);
				}
				self.restart(self.glow, kind);
			},
			"ripple" => self.restart(self.ripple, "run"),
			"warp" | "dissolve" => {
				self.restore_source();
				let n = self.source.get().unwrap();
				self.ui.remove_class(n, "warp");
				self.ui.remove_class(n, "dissolve");
				self.restart(n, kind);
			},
			_ => unreachable!("validated effect"),
		}
		self.note(&format!("CSS {kind} · native motion-at / seek / cancel"));
	}

	fn callbacks(&self) -> SpringCallbacks {
		let (status, perceptual, settled) =
			(self.status, Rc::clone(&self.perceptual), Rc::clone(&self.settled));
		let (status2, status3) = (status, status);
		SpringCallbacks::default()
			.perceptual(move |doc| {
				perceptual.set(perceptual.get() + 1);
				doc.set_text(status2, "Perceptual completion · physical FLIP tail settling");
			})
			.settled(move |doc| {
				settled.set(settled.get() + 1);
				doc.set_text(status3, "Settled · finite CSS effects and FLIP");
			})
	}

	fn flip_rect(&mut self) -> FlipRect {
		use aiden_ui::css::{Property as P, Value};
		let rect = self.ui.rect(self.flip_node).raw();
		let style = &self.ui.node(self.flip_node).style().computed;
		let cx = style.length_context(rect.w);
		let radii = [
			P::BorderTopLeftRadius,
			P::BorderTopRightRadius,
			P::BorderBottomRightRadius,
			P::BorderBottomLeftRadius,
		]
		.map(|p| match style.get(p) {
			Value::Radius(x, _) | Value::Length(x) => f64::from(x.resolve(&cx)),
			_ => 0.0,
		});
		FlipRect { rect, radii: radii.into() }
	}

	fn physics(&mut self) {
		for node in [self.follow, self.spring] {
			self.ui.remove_class(node, "cancelled");
			self.ui.resolve_pending_styles(node);
		}
		self.expanded = !self.expanded;
		self.ui.toggle_class(self.follow, "expanded", self.expanded);
		self.ui.toggle_class(self.spring, "expanded", self.expanded);
		let target = if self.expanded { 1.0 } else { 0.0 };
		let callbacks = self.callbacks();
		if let (Some(run), Some((from, to))) = (&mut self.flip, self.flip_endpoints) {
			run.retarget_morph(
				&mut self.ui,
				self.flip_node,
				&[self.flip_content],
				from,
				to,
				SpringAnimation::snappy().from_state(Spring::at(0.0), target),
				callbacks,
			);
		} else {
			self.ui.remove_class(self.flip_node, "expanded");
			let from = self.flip_rect();
			self.ui.add_class(self.flip_node, "expanded");
			let to = self.flip_rect();
			self.flip_endpoints = Some((from, to));
			self.flip = Some(motion::flip_morph_spring(
				&mut self.ui,
				self.flip_node,
				&[self.flip_content],
				from,
				to,
				SpringAnimation::snappy().from_state(Spring::at(0.0), target),
				callbacks,
			));
		}
	}

	fn reverse(&mut self) {
		self.physics();
		self.start(if self.expanded { "bud" } else { "absorb" });
		self.start("morph");
		self.start("roll");
		self.note("CSS retarget + velocity-preserving corrected FLIP");
	}

	fn seek(&mut self, ms: f64) {
		self.ui.seek_animations(ms);
		self.note(&format!("Native document timeline · {ms:.0} ms"));
	}

	fn cancel(&mut self) {
		self
			.capture_generation
			.set(self.capture_generation.get() + 1);
		if let Some(s) = self.pending_snapshot.borrow_mut().take() {
			s.release();
		}
		if let Some(p) = self.playback.borrow_mut().take() {
			p.cancel();
		}
		self.mirror = false;
		self.ui.remove_class(self.snapshot_stage, "mirror");
		for n in self
			.colors
			.into_iter()
			.chain(self.particles)
			.chain([self.ripple])
		{
			self.ui.remove_class(n, "run");
		}
		self.ui.add_class(self.bud, "cancelled");
		for class in ["bud", "absorb", "materialize"] {
			self.ui.remove_class(self.bud, class);
		}
		for class in ["living", "rim"] {
			self.ui.remove_class(self.glow, class);
		}
		for class in ["morph", "reveal"] {
			self.ui.remove_class(self.glyph, class);
		}
		self.ui.remove_class(self.number, "numeric");
		if let Some(n) = self.source.get() {
			self.ui.remove_class(n, "warp");
			self.ui.remove_class(n, "dissolve");
		}
		for n in self.shapes {
			self.ui.add_class(n, "cancelled");
		}
		self.ui.add_class(self.follow, "cancelled");
		self.ui.add_class(self.spring, "cancelled");
		if let Some(mut run) = self.flip.take() {
			run.cancel(&mut self.ui);
		}
		self.cancelled += 1;
		self.note("Cancelled via CSS · no stale capture or milestone callback");
	}

	fn reset(&mut self) {
		self.cancel();
		self.ui.blur();
		self.ui.set_text(self.glyph, SAMPLE);
		self.ui.set_text(self.number, "1298");
		self.restore_source();
		self.separated = false;
		for n in self.shapes {
			self.ui.remove_class(n, "separated");
		}
		self.expanded = false;
		self.flip_endpoints = None;
		for n in [self.follow, self.spring, self.flip_node] {
			self.ui.remove_class(n, "expanded");
		}
		self.perceptual.set(0);
		self.settled.set(0);
		self.cancelled = 0;
		self.morph_new = false;
		self.numeric_up = false;
		*self.capture_error.borrow_mut() = None;
		self.note("Idle · CSS authors every primary effect");
	}

	fn caret(&mut self, kind: &str) {
		self.ui.set_caret_animation(match kind {
			"breathing" => CaretAnimation::BREATHING,
			"steady" => CaretAnimation::STEADY,
			_ => CaretAnimation::default(),
		});
		self.ui.focus(self.caret_input);
		self.note("Caret focused · typing restarts the visible hold");
	}

	fn restore_source(&mut self) {
		if self.source.get().is_some_and(|n| self.ui.contains(n)) {
			return;
		}
		let n = node(&mut self.ui, self.snapshot_stage, Tag::Div, "fx-source", "");
		self.ui.set_attr(n, "id", "snapshot-source");
		node(&mut self.ui, n, Tag::Span, "fx-source-title", "Captured subtree");
		node(&mut self.ui, n, Tag::Span, "", "Real glyphs · clipped child");
		node(&mut self.ui, n, Tag::Div, "fx-source-dot", "");
		self.source.set(Some(n));
	}

	fn capture(&mut self, kind: &str) {
		let generation = self.capture_generation.get() + 1;
		self.capture_generation.set(generation);
		if let Some(s) = self.pending_snapshot.borrow_mut().take() {
			s.release();
		}
		if let Some(p) = self.playback.borrow_mut().take() {
			p.cancel();
		}
		self.restore_source();
		self.mirror = kind == "mirror";
		self
			.ui
			.toggle_class(self.snapshot_stage, "mirror", self.mirror);
		if self.mirror {
			self.note("CSS mirror extension · retained first-child subtree");
			return;
		}
		let source = self.source.get().unwrap();
		for class in ["fade", "blur", "wipe", "genie", "poof", "warp", "dissolve"] {
			self.ui.remove_class(source, class);
		}
		self.ui.add_class(source, kind);
		*self.capture_error.borrow_mut() = None;
		let (cap_gen, pending_snap, playback_slot, source_slot, err_slot, status) = (
			Rc::clone(&self.capture_generation),
			Rc::clone(&self.pending_snapshot),
			Rc::clone(&self.playback),
			Rc::clone(&self.source),
			Rc::clone(&self.capture_error),
			self.status,
		);
		let snap = self
			.ui
			.transition_subtree_then(source, move |doc, snapshot| {
				if generation != cap_gen.get() {
					snapshot.release();
					return;
				}
				*pending_snap.borrow_mut() = None;
				if snapshot.status() != SnapshotStatus::Ready {
					*err_slot.borrow_mut() = Some(format!("{:?}", snapshot.status()));
					doc.set_text(status, "Capture failed · inspect state.capture_error");
					return;
				}
				doc.remove(source);
				source_slot.set(None);
				*playback_slot.borrow_mut() = doc.snapshot_playback(&snapshot);
				doc.set_text(status, "Source removed · CSS-described snapshot playback");
			});
		*self.pending_snapshot.borrow_mut() = Some(snap);
		self.note("Capture requested · transition reads source CSS");
	}

	fn running(&self) -> bool {
		self.pending_snapshot.borrow().is_some()
			|| self.ui.animating()
			|| self.ui.follow_active(self.follow)
			|| self.ui.glyph_effects_active(self.glyph)
			|| self.ui.glyph_effects_active(self.number)
			|| self.flip.as_ref().is_some_and(|r| r.is_active(&self.ui))
			|| self
				.playback
				.borrow()
				.as_ref()
				.is_some_and(SnapshotPlayback::active)
	}

	#[expect(clippy::needless_pass_by_ref_mut, reason = "the runtime's `state` hook signature")]
	fn state(&mut self) -> Value {
		json!({
			 "authoring":"css","alive":self.running(),"settled":!self.running(),"theme":self.theme.name(),"separated":self.separated,
			 "reduced_motion":self.ui.reduced_motion,"increased_contrast":self.ui.increased_contrast,
			 "glyphs_active":[self.ui.glyph_effects_active(self.glyph),self.ui.glyph_effects_active(self.number)],"glyph_text":self.ui.text_content(self.glyph),"number":self.ui.text_content(self.number),
			 "particle_configuration":{"seed":42,"counts":[32,64,32],"clock":"CSS -aiden-time"},
			 "live_particles":self.particles.map(|n|self.ui.css_particle_count(n)),
			 "follow":self.ui.follow_sample(self.follow).map(|s|json!({"position":s.position.to_array(),"velocity":s.velocity.to_array(),"acceleration":s.acceleration.to_array()})),
			 "source_present":self.source.get().is_some_and(|n|self.ui.contains(n)),"capture_error":&*self.capture_error.borrow(),
			 "snapshot_playback":self.playback.borrow().as_ref().map(|p|format!("{:?}",p.status())),
			 "resources":{"pending_capture":self.pending_snapshot.borrow().as_ref().map(|s|format!("{:?}",s.status())),"playing_snapshot":self.playback.borrow().as_ref().is_some_and(SnapshotPlayback::active),"mirror_enabled":self.mirror,"mirror_images":self.ui.background_extension_images(),"mirror_captures":self.ui.background_extension_captures()},
			 "callbacks":{"perceptual":self.perceptual.get(),"settled":self.settled.get()},"cancellations":self.cancelled,
			 "flip":self.flip.as_ref().map(|s|{let p=s.sample(&self.ui);json!({"position":p.x,"velocity":p.v,"duration_ms":s.duration_ms()})}),
			 "caret_focused":self.ui.focused()==Some(self.caret_input),"caret_text":self.ui.input_value(self.caret_input)
		})
	}
}
/// Fixed scenario/control commands; failed assertions stop the native runner.
#[derive(Grammar)]
pub enum World {
	/// Starts the named CSS-authored effect family (default all).
	#[op("fx-start [{family}]")]
	Start(Option<Family>),
	/// Retargets the current shape and motion toward their opposite state.
	#[op("fx-reverse")]
	Reverse,
	/// Cancels active effects and releases their transient state.
	#[op("fx-cancel")]
	Cancel,
	/// Releases a subtree capture before its next paint.
	#[op("fx-capture-cancel")]
	CancelCapture,
	/// Restores the gallery's initial content and styling.
	#[op("fx-reset")]
	Reset,
	/// Seeks running effects to elapsed document milliseconds.
	#[op("fx-seek {ms}")]
	Seek(Ms),
	/// Captures and plays the named CSS-described snapshot transition.
	#[op("fx-snapshot {transition}")]
	Snapshot(Transition),
	/// Drives the caret field's focus, content or timing.
	#[op("fx-caret {preset}")]
	Caret(Preset),
	/// Checks a named observable gallery-state invariant.
	#[op("fx-assert {check}")]
	Assert(Check),
}

/// A CSS-authored effect family.
#[derive(Clone, Copy, Grammar)]
pub enum Family {
	/// Every family.
	#[op("all")]
	All,
	/// Color transitions.
	#[op("colors")]
	Colors,
	/// Glyph transitions.
	#[op("glyphs")]
	Glyphs,
	/// Text morphing.
	#[op("morph")]
	Morph,
	/// Rolling digits.
	#[op("roll")]
	Roll,
	/// Particles.
	#[op("particles")]
	Particles,
	/// Physics.
	#[op("physics")]
	Physics,
	/// Budding.
	#[op("bud")]
	Bud,
	/// Absorbing.
	#[op("absorb")]
	Absorb,
	/// Materializing.
	#[op("materialize")]
	Materialize,
	/// Living surfaces.
	#[op("living")]
	Living,
	/// Rim light.
	#[op("rim")]
	Rim,
	/// Ripples.
	#[op("ripple")]
	Ripple,
	/// Warps.
	#[op("warp")]
	Warp,
	/// Dissolving.
	#[op("dissolve")]
	Dissolve,
}

/// A CSS-described snapshot transition.
#[derive(Clone, Copy, Grammar)]
pub enum Transition {
	/// Fade.
	#[op("fade")]
	Fade,
	/// Blur.
	#[op("blur")]
	Blur,
	/// Wipe.
	#[op("wipe")]
	Wipe,
	/// Genie.
	#[op("genie")]
	Genie,
	/// Poof.
	#[op("poof")]
	Poof,
	/// Mirror.
	#[op("mirror")]
	Mirror,
}

/// A caret field preset.
#[derive(Clone, Copy, Grammar)]
pub enum Preset {
	/// A breathing caret.
	#[op("breathing")]
	Breathing,
	/// A steady caret.
	#[op("steady")]
	Steady,
	/// The default caret.
	#[op("default")]
	Default,
}

/// An observable gallery-state invariant.
#[derive(Clone, Copy, Grammar)]
pub enum Check {
	/// Nothing runs.
	#[op("idle")]
	Idle,
	/// Something runs.
	#[op("active")]
	Active,
	/// Snapshots and mirrors are released.
	#[op("released")]
	Released,
	/// The source is gone.
	#[op("removed")]
	Removed,
	/// The source is in the document.
	#[op("source")]
	Source,
	/// One mirror is drawn.
	#[op("mirror")]
	Mirror,
	/// Both callbacks fired once.
	#[op("callbacks")]
	Callbacks,
	/// Effects were cancelled without callbacks.
	#[op("cancelled")]
	Cancelled,
	/// The capture finished cleanly.
	#[op("captured")]
	Captured,
}

/// Elapsed document milliseconds: finite and not negative.
#[derive(Clone, Copy)]
pub struct Ms(f64);

impl std::str::FromStr for Ms {
	type Err = &'static str;

	fn from_str(text: &str) -> Result<Self, Self::Err> {
		text
			.parse()
			.ok()
			.filter(|ms: &f64| ms.is_finite() && *ms >= 0.0)
			.map(Self)
			.ok_or("expected finite nonnegative milliseconds")
	}
}

impl fmt::Display for Ms {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		self.0.fmt(f)
	}
}

impl Arg for Ms {}

impl WorldCommand for World {
	type App = Gallery;

	fn run(&self, a: &mut Gallery) -> Result<Settle<Gallery>, CommandError> {
		match self {
			Self::Start(family) => a.start(&family.unwrap_or(Family::All).to_string()),
			Self::Reverse => a.reverse(),
			Self::Cancel => a.cancel(),
			Self::CancelCapture => {
				a.capture("genie");
				a.cancel();
			},
			Self::Reset => a.reset(),
			Self::Seek(Ms(ms)) => a.seek(*ms),
			Self::Snapshot(transition) => a.capture(&transition.to_string()),
			Self::Caret(preset) => a.caret(&preset.to_string()),
			Self::Assert(check) => {
				let ok = match check {
					Check::Idle => !a.running(),
					Check::Active => a.running(),
					Check::Released => {
						a.pending_snapshot.borrow().is_none()
							&& !a.mirror
							&& a.ui.background_extension_images() == 0
							&& !a
								.playback
								.borrow()
								.as_ref()
								.is_some_and(SnapshotPlayback::active)
					},
					Check::Removed => a.source.get().is_none(),
					Check::Source => a.source.get().is_some_and(|n| a.ui.contains(n)),
					Check::Mirror => a.mirror && a.ui.background_extension_images() == 1,
					Check::Callbacks => a.perceptual.get() == 1 && a.settled.get() == 1,
					Check::Cancelled => {
						a.cancelled > 0 && a.perceptual.get() == 0 && a.settled.get() == 0 && !a.running()
					},
					Check::Captured => {
						a.pending_snapshot.borrow().is_none()
							&& a.capture_error.borrow().is_none()
							&& a.source.get().is_none()
					},
				};
				if !ok {
					return Err(CommandError::Failed(format!("{self}: {}", a.state())));
				}
			},
		}
		Ok(Settle::NONE)
	}
}
