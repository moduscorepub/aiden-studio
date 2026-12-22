//! Rendering: what the drawer's Rendering tab turns on in the inspected
//! window.
//!
//! Paint flashing (green over elements restyled or re-laid-out since the
//! last serve), layout flashing (blue over boxes whose layout
//! ran), layer borders (every compositing layer outlined), a frame-rate HUD
//! in the top-right corner, and emulated media features
//! ([`Driver::emulate`](aiden_window::Driver::emulate)).
//!
//! Flashes come from the document's [`WorkTrace`](aiden_ui::WorkTrace), which
//! the domain turns on while a flashing option is on (and off again unless
//! something else had it on). A flash is drawn over the deepest changed
//! elements only — an edit restyles its ancestor chain too, which would
//! otherwise cover the window — and fades out over [`FLASH_MS`]. Everything is
//! drawn as overlay marks; [`detach`] removes them and restores the media.

pub mod view;

use std::{borrow::Cow, collections::VecDeque};

use aiden_hash::HashSet;
use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, gfx::Rect};
use aiden_window::Emulation;

use crate::{
	agent::Cx,
	overlay::{Mark, Overlay},
	perf,
	target::FrameStats,
};

/// How long a flash takes to fade out, in ms.
pub const FLASH_MS: f64 = 300.0;
/// Most flashes shown at once (the oldest go first).
const FLASHES: usize = 400;
/// Changed elements considered per serve.
const CHANGED: usize = 2000;
/// Interval of the fade's redraws, in ms.
const FADE_EVERY: f64 = 33.0;
/// Interval of the HUD's and the layer borders' updates, in ms.
const SLOW_EVERY: f64 = 250.0;
/// Overlay layer of paint flashes.
const PAINT_LAYER: &str = "rendering-paint";
/// Overlay layer of layout flashes.
const LAYOUT_LAYER: &str = "rendering-layout";
/// Overlay layer of layer borders.
const BORDER_LAYER: &str = "rendering-layers";
/// Overlay layer of the frame-rate HUD.
const HUD_LAYER: &str = "rendering-hud";

/// What the Rendering tab can turn on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Flag {
	/// Green flashes over repainted elements.
	PaintFlashing,
	/// Blue flashes over re-laid-out boxes.
	LayoutFlashing,
	/// Outlines of the compositing layers.
	LayerBorders,
	/// The frame-rate HUD.
	FrameStats,
}

impl Flag {
	/// Every flag, in the tab's order.
	pub const ALL: [Self; 4] =
		[Self::PaintFlashing, Self::LayoutFlashing, Self::LayerBorders, Self::FrameStats];

	/// Its label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::PaintFlashing => tr!("rendering.paint_flashing"),
			Self::LayoutFlashing => tr!("rendering.layout_flashing"),
			Self::LayerBorders => tr!("rendering.layer_borders"),
			Self::FrameStats => tr!("rendering.frame_rendering_stats"),
		}
	}

	/// What it shows.
	pub fn description(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::PaintFlashing => {
				tr!("rendering.paint_flashing_description")
			},
			Self::LayoutFlashing => tr!("rendering.flashes_blue_over_boxes_whose_layout_ran_again"),
			Self::LayerBorders => tr!("rendering.outlines_every_compositing_layer_in_orange"),
			Self::FrameStats => {
				tr!("rendering.shows_the_frame_rate_and_frame_time_in_the_top_right_corner_of_the_window")
			},
		}
	}
}

/// The options that are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Flags {
	/// [`Flag::PaintFlashing`].
	pub paint:  bool,
	/// [`Flag::LayoutFlashing`].
	pub layout: bool,
	/// [`Flag::LayerBorders`].
	pub layers: bool,
	/// [`Flag::FrameStats`].
	pub stats:  bool,
}

impl Flags {
	/// Whether `flag` is on.
	pub const fn get(self, flag: Flag) -> bool {
		match flag {
			Flag::PaintFlashing => self.paint,
			Flag::LayoutFlashing => self.layout,
			Flag::LayerBorders => self.layers,
			Flag::FrameStats => self.stats,
		}
	}

	/// Turns `flag` on or off.
	pub const fn set(&mut self, flag: Flag, on: bool) {
		match flag {
			Flag::PaintFlashing => self.paint = on,
			Flag::LayoutFlashing => self.layout = on,
			Flag::LayerBorders => self.layers = on,
			Flag::FrameStats => self.stats = on,
		}
	}
}

/// What the Rendering tab shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version: u64,
	/// The options that are on.
	pub flags:   Flags,
	/// The emulated media features.
	pub media:   Emulation,
}

/// What the Rendering tab asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Turns an option on or off.
	Set(Flag, bool),
	/// Emulates media features (`None` fields follow the system).
	Emulate(Emulation),
}

/// A fading flash.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Flash {
	/// Where, in viewport CSS px.
	rect: Rect,
	/// When it started (ms).
	at:   f64,
}

/// The agent's Rendering state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// The options that are on.
	flags:      Flags,
	/// The emulated media.
	media:      Emulation,
	/// The domain turned the document's work trace on (and turns it off).
	owns_trace: bool,
	/// Paint flashes fading out.
	paint:      Vec<Flash>,
	/// Layout flashes fading out.
	layout:     Vec<Flash>,
	/// When the flashes were last drawn.
	faded:      f64,
	/// When the HUD was last updated.
	hud:        f64,
	/// When the layer borders were last updated.
	borders:    f64,
	/// The display list they show (`None`: not drawn since turned on).
	bordered:   Option<u64>,
	/// The last second's frames: when each ran and its cost.
	frames:     VecDeque<(f64, f64)>,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Set(flag, on) => {
			state.flags.set(flag, on);
			model.flags = state.flags;
			if on {
				// Draw at once.
				state.hud = f64::NEG_INFINITY;
				state.bordered = None;
			} else {
				let doc = cx.target.document();
				let overlay = &mut cx.core.overlay;
				match flag {
					Flag::PaintFlashing => {
						state.paint.clear();
						overlay.marks(doc, PAINT_LAYER, &[]);
					},
					Flag::LayoutFlashing => {
						state.layout.clear();
						overlay.marks(doc, LAYOUT_LAYER, &[]);
					},
					Flag::LayerBorders => overlay.marks(doc, BORDER_LAYER, &[]),
					Flag::FrameStats => overlay.marks(doc, HUD_LAYER, &[]),
				}
			}
			trace(state, cx.target.document());
		},
		Request::Emulate(media) => {
			state.media = media;
			model.media = media;
			cx.target.emulate(&media);
		},
	}
	cx.bump(&mut model.version);
}

/// Turns the document's work trace on while a flashing option is on.
fn trace(state: &mut State, doc: &mut Document) {
	let want = state.flags.paint || state.flags.layout;
	if want && doc.work_trace().is_none() {
		doc.set_work_trace(true);
		state.owns_trace = true;
	} else if !want && state.owns_trace {
		doc.set_work_trace(false);
		state.owns_trace = false;
	}
}

/// Draws what is on: new flashes from the work trace, the fade, the layer
/// borders and the HUD.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, _model: &mut Model) {
	let flags = state.flags;
	if flags.paint || flags.layout {
		flash(state, cx);
	}
	if flags.layers {
		borders(state, cx);
	}
	if flags.stats && cx.due(&mut state.hud, SLOW_EVERY) {
		let [fps, ms] = hud(state, cx.now);
		let doc = cx.target.document();
		let x = (doc.viewport.w - 172.0).max(0.0);
		let mark = Mark {
			rect:    Rect::new(x, 8.0, 164.0, 18.0),
			fill:    Some(Cow::Borrowed("rgba(16,16,20,.82)")),
			outline: Some(Cow::Borrowed("rgba(255,255,255,.16)")),
			dashed:  false,
			label:   Some(tr!(
				"rendering.frame_stats",
				fps = format!("{fps:.0}"),
				duration = perf::view::ms(ms)
			)),
			round:   false,
		};
		cx.core.overlay.marks(doc, HUD_LAYER, &[mark]);
	}
}

/// Outlines the layers of the latest display list: at once for the first
/// one since turned on, then at most every [`SLOW_EVERY`] ms while the
/// document repaints (paints that change no layout wake no serve, so it
/// looks again that often).
fn borders(state: &mut State, cx: &mut Cx<'_>) {
	cx.again(SLOW_EVERY);
	let built = cx.doc().painted_frames();
	if state.bordered == Some(built) {
		return;
	}
	let first = state.bordered.is_none_or(|b| b == 0);
	if !first && !cx.due(&mut state.borders, SLOW_EVERY) {
		return;
	}
	state.bordered = Some(built);
	state.borders = cx.now;
	let doc = cx.target.document();
	let marks: Vec<Mark> = crate::layers::viewport_rects(doc)
		.into_iter()
		.filter(|r| r.w > 0.0 && r.h > 0.0)
		.map(|rect| Mark {
			rect,
			fill: None,
			outline: Some(Cow::Borrowed("rgba(255,153,0,.9)")),
			dashed: false,
			label: None,
			round: false,
		})
		.collect();
	cx.core.overlay.marks(doc, BORDER_LAYER, &marks);
}

/// The HUD's numbers: frames in the second before `now` and their mean cost.
fn hud(state: &mut State, now: f64) -> [f64; 2] {
	while state
		.frames
		.pop_front_if(|(at, _)| *at <= now - 1000.0)
		.is_some()
	{}
	let n = perf::float(state.frames.len());
	let ms = if n > 0.0 {
		state.frames.iter().map(|(_, ms)| ms).sum::<f64>() / n
	} else {
		0.0
	};
	[n, ms]
}

/// Takes the work trace's elements as new flashes and draws the flashes
/// still fading.
fn flash(state: &mut State, cx: &mut Cx<'_>) {
	let now = cx.now;
	let doc = cx.target.document();
	let traced = doc.take_work_trace().unwrap_or_default();
	let overlay = &cx.core.overlay;
	if state.flags.paint {
		let mut changed = traced.restyled;
		changed.extend(&traced.emitted);
		add(&mut state.paint, doc, overlay, &changed, now);
	}
	if state.flags.layout {
		add(&mut state.layout, doc, overlay, &traced.laid_out, now);
	}
	state.paint.retain(|f| now - f.at < FLASH_MS);
	state.layout.retain(|f| now - f.at < FLASH_MS);
	let fresh = state.faded < now - FADE_EVERY
		|| state
			.paint
			.iter()
			.chain(&state.layout)
			.any(|f| f.at >= state.faded);
	if !fresh {
		cx.again(FADE_EVERY);
		return;
	}
	state.faded = now;
	let overlay = &mut cx.core.overlay;
	let paint = marks(&state.paint, now, [0, 200, 70]);
	overlay.marks(doc, PAINT_LAYER, &paint);
	let layout = marks(&state.layout, now, [40, 120, 255]);
	overlay.marks(doc, LAYOUT_LAYER, &layout);
	if !state.paint.is_empty() || !state.layout.is_empty() {
		cx.again(FADE_EVERY);
	}
}

/// Adds a flash over each of the deepest `nodes` that shows in the
/// viewport (restarting one already over the same rect).
fn add(flashes: &mut Vec<Flash>, doc: &Document, overlay: &Overlay, nodes: &[NodeId], now: f64) {
	for node in deepest(doc, overlay, nodes) {
		let rect = doc.rect_now(node).raw();
		let aiden_ui::gfx::Size { w: vw, h: vh } = doc.viewport;
		if rect.w <= 0.0
			|| rect.h <= 0.0
			|| rect.x >= vw
			|| rect.y >= vh
			|| rect.right() <= 0.0
			|| rect.bottom() <= 0.0
		{
			continue;
		}
		if let Some(f) = flashes.iter_mut().find(|f| f.rect == rect) {
			f.at = now;
		} else {
			flashes.push(Flash { rect, at: now });
		}
	}
	if flashes.len() > FLASHES {
		flashes.sort_by(|a, b| b.at.total_cmp(&a.at));
		flashes.truncate(FLASHES);
	}
}

/// The attached elements of `nodes` (outside the overlay) none of whose
/// descendants are among them.
fn deepest(doc: &Document, overlay: &Overlay, nodes: &[NodeId]) -> Vec<NodeId> {
	let set: HashSet<NodeId> = nodes
		.iter()
		.take(CHANGED)
		.copied()
		.filter(|n| doc.contains(*n) && doc.is_attached(*n) && !overlay.contains(doc, *n))
		.collect();
	let mut covered = HashSet::default();
	for node in &set {
		for above in doc.ancestors(*node) {
			if !covered.insert(above) {
				break;
			}
		}
	}
	let mut out: Vec<NodeId> = set.into_iter().filter(|n| !covered.contains(n)).collect();
	out.sort_unstable();
	out
}

/// `flashes` as marks in `rgb`. Only the outermost of nested flashes is
/// filled (the rest are outlined), so a stack of nested boxes does not add
/// up to an opaque block.
fn marks(flashes: &[Flash], now: f64, rgb: [u8; 3]) -> Vec<Mark> {
	flashes
		.iter()
		.enumerate()
		.map(|(i, f)| {
			let nested = flashes
				.iter()
				.enumerate()
				.any(|(j, g)| j != i && contains(g.rect, f.rect));
			mark(f, now, rgb, !nested)
		})
		.collect()
}

/// Whether rect `outer` contains rect `inner` (edges included).
fn contains(outer: Rect, inner: Rect) -> bool {
	outer.contains_rect(&inner)
}

/// `flash` as a mark in `rgb`, fading with its age; filled or outlined.
fn mark(flash: &Flash, now: f64, [r, g, b]: [u8; 3], filled: bool) -> Mark {
	let left = (1.0 - (now - flash.at) / FLASH_MS).clamp(0.0, 1.0);
	let fill = format!("rgba({r},{g},{b},{:.2})", 0.3 * left);
	let outline = format!("rgba({r},{g},{b},{:.2})", 0.9 * left);
	Mark {
		rect:    flash.rect,
		fill:    filled.then_some(Cow::Owned(fill)),
		outline: Some(Cow::Owned(outline)),
		dashed:  false,
		label:   None,
		round:   false,
	}
}

/// Counts one frame of the inspected window for the HUD.
pub(crate) fn frame(state: &mut State, stats: &FrameStats) {
	if !state.flags.stats {
		return;
	}
	while state
		.frames
		.pop_front_if(|(at, _)| *at <= stats.at - 1000.0)
		.is_some()
	{}
	state.frames.push_back((stats.at, perf::cost(stats)));
}

/// Undoes what the domain changed in the inspected document: the marks,
/// the work trace, the emulated media.
pub(crate) fn detach(state: &mut State, cx: &mut Cx<'_>) {
	let doc = cx.target.document();
	for layer in [PAINT_LAYER, LAYOUT_LAYER, BORDER_LAYER, HUD_LAYER] {
		cx.core.overlay.marks(doc, layer, &[]);
	}
	state.flags = Flags::default();
	trace(state, doc);
	if state.media != Emulation::default() {
		cx.target.emulate(&Emulation::default());
	}
	*state = State::default();
}

#[cfg(test)]
mod tests {
	use aiden_ui::Tag;
	use aiden_window::{Driver as _, Emulation};

	use super::{Flag, Request};
	use crate::{FrameStats, Request as Top, testing::Pair};

	/// Marks drawn in the inspected document's overlay (nothing else draws
	/// there in these tests).
	fn marks(p: &mut Pair) -> usize {
		p.target
			.document()
			.query_all("[data-devtools=overlay] > div")
			.unwrap()
			.len()
	}

	#[test]
	fn flashing_marks_changed_elements_and_turning_it_off_removes_them() {
		let mut p = Pair::default();
		let doc = p.target.document();
		let body = doc.body();
		let card = doc.create(Tag::Div);
		doc.set_style(card, "width:100px;height:40px");
		doc.append(body, card);
		p.settle();
		p.send(Top::Rendering(Request::Set(Flag::PaintFlashing, true)));
		p.settle();
		assert!(p.target.document().work_trace().is_some(), "the work trace records changes");
		p.target
			.document()
			.set_style(card, "width:120px;height:40px");
		p.settle();
		assert!(marks(&mut p) > 0, "the changed card flashes");
		p.send(Top::Rendering(Request::Set(Flag::PaintFlashing, false)));
		p.settle();
		assert_eq!(marks(&mut p), 0);
		assert!(p.target.document().work_trace().is_none(), "the trace is off again");
	}

	#[test]
	fn the_frame_stats_hud_shows_while_on() {
		let mut p = Pair::default();
		p.send(Top::Rendering(Request::Set(Flag::FrameStats, true)));
		p.inspector
			.frame(&FrameStats { at: 0.0, paint: 4.0, ..FrameStats::default() });
		p.settle();
		let overlay = p
			.target
			.document()
			.query_all("[data-devtools=overlay] > div")
			.unwrap();
		let text: String = overlay
			.iter()
			.map(|n| p.target.document().text_content(*n))
			.collect();
		assert!(text.contains("fps"), "the HUD shows: {text:?}");
		p.send(Top::Rendering(Request::Set(Flag::FrameStats, false)));
		p.settle();
		let overlay = p
			.target
			.document()
			.query_all("[data-devtools=overlay] > div")
			.unwrap();
		let text: String = overlay
			.iter()
			.map(|n| p.target.document().text_content(*n))
			.collect();
		assert!(!text.contains("fps"), "the HUD is gone: {text:?}");
	}

	#[test]
	fn emulated_media_reaches_the_target_and_detach_restores_it() {
		let mut p = Pair::default();
		let media = Emulation { dark: Some(true), reduce_motion: Some(true), ..Emulation::default() };
		p.send(Top::Rendering(Request::Emulate(media)));
		p.send(Top::Rendering(Request::Set(Flag::LayoutFlashing, true)));
		p.settle();
		assert_eq!(p.target.media, media);
		assert_eq!(p.front.model().rendering.media, media);
		assert!(p.front.model().rendering.flags.layout);
		p.inspector.detach(&mut p.target);
		assert_eq!(p.target.media, Emulation::default());
		assert!(p.target.document().work_trace().is_none());
	}
}
