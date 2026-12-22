//! Interactive horizontal address-space navigation band (`.da-navband`).
//!
//! Renders a sleek 6px GPU-painted overview strip directly beneath `.da-head`
//! showing code, library functions, data, strings, externals, unexplored
//! regions, and segment boundaries across the binary's mapped virtual address
//! space in a muted Geist palette, with real-time hover inspection and
//! click-drag scrubbing.

use std::{cell::RefCell, rc::Rc};

use aiden_disasm::{NavBand, NavBandKind};
use aiden_ui::{
	Document, Event, EventKind, NodeId, PaintCx, Painted, PointerButton, RetainedComponent,
	VarColor,
	color::Rgba,
	css::{Length, Property as P, Scheme},
	gfx, ui,
};

use super::DisasmView;
use crate::view::Aiden;

/// Number of semantic bucket kinds mapped to `--da-nav-*` custom properties.
const KIND_COUNT: usize = 8;

/// CSS custom properties corresponding to [`NavBandKind`] indices.
const KIND_VARS: [&str; KIND_COUNT] = [
	"--da-nav-lib",
	"--da-nav-func",
	"--da-nav-insn",
	"--da-nav-data",
	"--da-nav-str",
	"--da-nav-ext",
	"--da-nav-unexp",
	"--da-nav-hole",
];

/// Muted Geist dark-theme fallback RGBA colors when a `--da-nav-*` custom
/// property is unset: harmonious desaturated tones (slate-blue for functions,
/// soft sage for library funcs, cool slate for instructions, soft amber for
/// data, muted eucalyptus for strings, muted violet for externs, dark charcoal
/// for unexplored).
const KIND_FALLBACKS_DARK: [Rgba; KIND_COUNT] = [
	Rgba::new(0.42, 0.56, 0.50, 0.85), // LibraryFunc: soft sage
	Rgba::new(0.41, 0.52, 0.68, 0.88), // RegularFunc: slate-blue
	Rgba::new(0.48, 0.56, 0.67, 0.72), // Instruction: cool slate
	Rgba::new(0.67, 0.58, 0.43, 0.80), // Data: soft amber
	Rgba::new(0.47, 0.60, 0.50, 0.78), // String: muted eucalyptus
	Rgba::new(0.58, 0.49, 0.66, 0.82), // External: muted violet
	Rgba::new(0.28, 0.29, 0.32, 0.55), // Unexplored: dark charcoal
	Rgba::new(0.14, 0.14, 0.16, 0.28), // Hole: quiet recess
];

/// Muted Geist light-theme fallback RGBA colors when a `--da-nav-*` custom
/// property is unset.
const KIND_FALLBACKS_LIGHT: [Rgba; KIND_COUNT] = [
	Rgba::new(0.36, 0.53, 0.47, 0.78), // LibraryFunc: soft sage
	Rgba::new(0.34, 0.47, 0.66, 0.82), // RegularFunc: slate-blue
	Rgba::new(0.46, 0.56, 0.68, 0.64), // Instruction: cool slate
	Rgba::new(0.66, 0.55, 0.37, 0.74), // Data: soft amber
	Rgba::new(0.40, 0.56, 0.44, 0.72), // String: muted eucalyptus
	Rgba::new(0.54, 0.44, 0.63, 0.76), // External: muted violet
	Rgba::new(0.26, 0.27, 0.30, 0.18), // Unexplored: soft charcoal tint
	Rgba::new(0.12, 0.12, 0.14, 0.05), // Hole: whisper recess
];

/// Maps a [`NavBandKind`] to its palette slot index.
const fn kind_slot(kind: NavBandKind) -> usize {
	match kind {
		NavBandKind::LibraryFunc => 0,
		NavBandKind::RegularFunc => 1,
		NavBandKind::Instruction => 2,
		NavBandKind::Data => 3,
		NavBandKind::String => 4,
		NavBandKind::External => 5,
		NavBandKind::Unexplored => 6,
		NavBandKind::Hole => 7,
	}
}

/// Shared painter state for one block's navigation band.
#[derive(Default)]
struct NavBandPaint {
	band:      NavBand,
	cursor_ea: u64,
	hover_ea:  Option<u64>,
	dragging:  bool,
	fills:     [VarColor; KIND_COUNT],
	tick:      VarColor,
	needle:    VarColor,
	needle_bg: VarColor,
	hover:     VarColor,
}

impl NavBandPaint {
	/// Effective `(min_ea, max_ea)` span covered by this band.
	fn span(&self) -> Option<(u64, u64)> {
		if self.band.max_ea > self.band.min_ea {
			return Some((self.band.min_ea, self.band.max_ea));
		}
		let min = self
			.band
			.segments
			.iter()
			.map(|s| s.start_ea)
			.chain(self.band.buckets.iter().map(|b| b.start_ea))
			.min()?;
		let max = self
			.band
			.segments
			.iter()
			.map(|s| s.end_ea)
			.chain(self.band.buckets.iter().map(|b| b.end_ea))
			.max()?;
		(max > min).then_some((min, max))
	}
}

/// `Painted` wrapper over [`NavBandPaint`] installed on `.da-navband-canvas`.
struct NavBandCanvas(Rc<RefCell<NavBandPaint>>);

impl Painted for NavBandCanvas {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let mut st = self.0.borrow_mut();
		let content = cx.content.raw();
		if content.w <= 0.0 || content.h <= 0.0 {
			return;
		}
		for (slot, name) in st.fills.iter_mut().zip(KIND_VARS) {
			slot.sync(cx.style, name);
		}
		st.tick.sync(cx.style, "--l4");
		st.needle.sync(cx.style, "--accent");
		st.needle_bg.sync(cx.style, "--tv-bg");
		st.hover.sync(cx.style, "--t1");

		let fallbacks = match cx.style.scheme() {
			Scheme::Dark => &KIND_FALLBACKS_DARK,
			Scheme::Light => &KIND_FALLBACKS_LIGHT,
		};

		let scale = cx.scale.max(1.0);
		let px = 1.0 / scale;
		let snap = |v: f32| (v * scale).round() / scale;

		cx.scene.push_clip(content, gfx::Radii::ZERO);

		// Base background (hole / unmapped address space).
		let hole_slot = kind_slot(NavBandKind::Hole);
		let hole_col = st.fills[hole_slot].get(fallbacks[hole_slot]);
		cx.scene
			.fill(content, gfx::Radii::ZERO, &gfx::Paint::Solid(hole_col));

		let Some((min_ea, max_ea)) = st.span() else {
			cx.scene.pop_clip();
			return;
		};
		let span = (max_ea - min_ea) as f64;
		let ea_to_x = |ea: u64| -> f32 {
			let t = (ea.saturating_sub(min_ea) as f64 / span).clamp(0.0, 1.0);
			#[expect(clippy::cast_possible_truncation, reason = "screen coordinates fit in f32")]
			let dx = (t * f64::from(content.w)) as f32;
			content.x + dx
		};

		// Paint address-space classification buckets.
		let bucket_count = st.band.buckets.len();
		for (idx, bucket) in st.band.buckets.iter().enumerate() {
			if bucket.kind == NavBandKind::Hole {
				continue;
			}
			let (x0, x1) = if bucket.end_ea > bucket.start_ea {
				(ea_to_x(bucket.start_ea), ea_to_x(bucket.end_ea))
			} else if bucket_count > 0 {
				let t0 = idx as f64 / bucket_count as f64;
				let t1 = (idx + 1) as f64 / bucket_count as f64;
				#[expect(clippy::cast_possible_truncation, reason = "screen coordinates fit in f32")]
				(
					content.x + (t0 * f64::from(content.w)) as f32,
					content.x + (t1 * f64::from(content.w)) as f32,
				)
			} else {
				continue;
			};
			let sx0 = snap(x0).max(content.x);
			let sx1 = snap(x1).max(sx0 + px).min(content.right());
			let w = sx1 - sx0;
			if w <= 0.0 {
				continue;
			}
			let slot = kind_slot(bucket.kind);
			let col = st.fills[slot].get(fallbacks[slot]);
			let rect = gfx::Rect::new(sx0, content.y, w, content.h);
			cx.scene
				.fill(rect, gfx::Radii::ZERO, &gfx::Paint::Solid(col));
		}

		// Subtle 1px segment boundary ticks.
		let tick_col = st.tick.get(Rgba::new(1.0, 1.0, 1.0, 0.16)).fade(0.75);
		for seg in &st.band.segments {
			if seg.start_ea <= min_ea || seg.start_ea >= max_ea {
				continue;
			}
			let x = snap(ea_to_x(seg.start_ea));
			let tick = gfx::Rect::new(x, content.y, 1.0, content.h);
			cx.scene
				.fill(tick, gfx::Radii::ZERO, &gfx::Paint::Solid(tick_col));
		}

		// Translucent hover hairline.
		if let Some(hover_ea) = st.hover_ea
			&& hover_ea >= min_ea
			&& hover_ea <= max_ea
		{
			let x = snap(ea_to_x(hover_ea)).clamp(content.x, content.right() - 1.0);
			let hover_col = st.hover.get(Rgba::new(1.0, 1.0, 1.0, 0.9)).fade(0.35);
			let line = gfx::Rect::new(x, content.y, 1.0, content.h);
			cx.scene
				.fill(line, gfx::Radii::ZERO, &gfx::Paint::Solid(hover_col));
		}

		// Crisp cursor needle at `cursor_ea`.
		if st.cursor_ea >= min_ea && st.cursor_ea <= max_ea {
			let cx_pos = snap(ea_to_x(st.cursor_ea)).clamp(content.x + 1.0, content.right() - 2.0);
			let halo = st.needle_bg.get(Rgba::new(0.0, 0.0, 0.0, 0.85)).fade(0.65);
			let accent = st.needle.get(Rgba::new(0.35, 0.56, 0.88, 1.0));

			// Subtle halo behind needle so it reads clearly on every bucket tone.
			let bg_rect = gfx::Rect::new(cx_pos - 1.0, content.y, 3.0, content.h);
			cx.scene
				.fill(bg_rect, gfx::Radii::ZERO, &gfx::Paint::Solid(halo));

			if content.h < 10.0 {
				// Sleek 6px strip: razor-clean full-height accent needle.
				let needle_rect = gfx::Rect::new(cx_pos, content.y, 1.5, content.h);
				cx.scene
					.fill(needle_rect, gfx::Radii::ZERO, &gfx::Paint::Solid(accent));
			} else {
				let core = st.hover.get(Rgba::new(1.0, 1.0, 1.0, 0.96));
				let needle_rect = gfx::Rect::new(cx_pos - 0.5, content.y, 2.0, content.h);
				cx.scene
					.fill(needle_rect, gfx::Radii::ZERO, &gfx::Paint::Solid(core));

				let cap = gfx::Rect::new(cx_pos - 1.5, content.y, 4.0, 2.5);
				cx.scene
					.fill(cap, gfx::Radii::all(1.0), &gfx::Paint::Solid(accent));
			}
		}

		cx.scene.pop_clip();
	}

	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// Retained DOM component for the navigation band (`.da-navband`).
pub(super) struct NavBandPane;

pub(super) struct NavBandState {
	canvas: NodeId,
	tip:    NodeId,
}

impl RetainedComponent for NavBandPane {
	type Action = std::convert::Infallible;
	type Props<'a> = ();
	type State = NavBandState;

	fn mount(doc: &mut Document, parent: NodeId, _props: ()) -> (NodeId, NavBandState) {
		let mut canvas = NodeId::default();
		let mut tip = NodeId::default();
		let root = ui!(retain doc, parent =>
			<div class="da-navband" role="slider" aria-label="Address space navigation band">
				<div ref={&mut canvas} class="da-navband-canvas"/>
				<div ref={&mut tip} class="da-navband-tip hidden"/>
			</div>
		);
		(root, NavBandState { canvas, tip })
	}

	fn patch(_doc: &mut Document, _root: NodeId, _state: &mut NavBandState, _props: ()) {}

	fn render(_doc: &mut Document, _root: NodeId, _state: &mut NavBandState) {}
}

/// Mounts the navigation band under `parent`, returning its component `root`.
pub fn mount(ui: &mut Document, parent: NodeId, id: u64) -> NodeId {
	let root = ui.mount_component::<NavBandPane>(parent, ());
	let (canvas, tip) = ui
		.component_state::<NavBandPane>(root)
		.map(|s| (s.canvas, s.tip))
		.expect("mounted navband");

	let state = Rc::new(RefCell::new(NavBandPaint::default()));
	ui.set_painted(canvas, NavBandCanvas(Rc::clone(&state)));

	let st_down = Rc::clone(&state);
	ui.on(canvas, EventKind::PointerDown, move |doc, ev: &mut Event| {
		let x = ev.x;
		let y = ev.y;
		if ev.button == PointerButton::Secondary {
			ev.prevent();
			ev.stop();
			crate::view::defer(doc, move |app| {
				let ea = update_hover(app, id, root, canvas, tip, x).unwrap_or_else(|| {
					app.stage
						.registered::<crate::view::disasm::DisasmView>(id)
						.map_or(0, |v| v.cursor_ea)
				});
				super::menus::navband(app, id, x, y, ea);
			});
			return;
		}
		if ev.button != PointerButton::Primary {
			return;
		}
		ev.prevent();
		ev.stop();
		st_down.borrow_mut().dragging = true;
		doc.set_pointer_capture(canvas);
		crate::view::defer(doc, move |app| {
			if let Some(ea) = update_hover(app, id, root, canvas, tip, x) {
				super::jump_to(app, id, ea);
			}
		});
	});

	let st_move = Rc::clone(&state);
	ui.on(canvas, EventKind::PointerMove, move |doc, ev: &mut Event| {
		let x = ev.x;
		let dragging = st_move.borrow().dragging;
		crate::view::defer(doc, move |app| {
			let Some(ea) = update_hover(app, id, root, canvas, tip, x) else {
				return;
			};
			if dragging {
				scrub_to(app, id, ea);
			}
		});
	});

	let st_up = Rc::clone(&state);
	ui.on(canvas, EventKind::PointerUp, move |doc, _ev: &mut Event| {
		if st_up.borrow().dragging {
			st_up.borrow_mut().dragging = false;
			doc.release_pointer_capture();
		}
	});

	let st_lost = Rc::clone(&state);
	ui.on(canvas, EventKind::LostPointerCapture, move |doc, _ev: &mut Event| {
		if st_lost.borrow().dragging {
			st_lost.borrow_mut().dragging = false;
			crate::view::defer(doc, move |app| clear_hover(app, id, canvas, tip));
		}
	});

	let st_leave = Rc::clone(&state);
	ui.on(canvas, EventKind::PointerLeave, move |doc, _ev: &mut Event| {
		if !st_leave.borrow().dragging {
			crate::view::defer(doc, move |app| clear_hover(app, id, canvas, tip));
		}
	});

	root
}

/// Synchronizes the painted navigation band with [`DisasmView`].
pub fn sync(ui: &mut Document, view: &mut DisasmView) {
	let Some(canvas) = ui
		.component_state::<NavBandPane>(view.navband_root)
		.map(|s| s.canvas)
	else {
		return;
	};
	let changed = ui
		.painted_mut::<NavBandCanvas>(canvas)
		.is_some_and(|canvas| {
			let mut st = canvas.0.borrow_mut();
			let diff = st.cursor_ea != view.cursor_ea
				|| st.hover_ea != view.nav_hover_ea
				|| st.band != view.nav_band;
			if diff {
				st.cursor_ea = view.cursor_ea;
				st.hover_ea = view.nav_hover_ea;
				st.band = view.nav_band.clone();
			}
			diff
		});
	if changed {
		ui.mark_paint(canvas);
	}
}

/// Computes the EA under viewport x-coordinate `vx`, updates hover state and
/// tip readout.
fn update_hover(
	app: &mut Aiden,
	id: u64,
	root: NodeId,
	canvas: NodeId,
	tip: NodeId,
	vx: f32,
) -> Option<u64> {
	let rect = app.ui.rect(canvas).raw();
	if rect.w <= 0.0 {
		return None;
	}
	let t = f64::from(((vx - rect.x) / rect.w).clamp(0.0, 1.0));
	let (ea, label) = {
		let view = app
			.stage
			.registered_mut::<crate::view::disasm::DisasmView>(id)?;
		let (min_ea, max_ea) = band_span(view)?;
		let span = max_ea.saturating_sub(min_ea);
		#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "t in 0..=1")]
		let offset = (span as f64 * t).round() as u64;
		let ea = min_ea.saturating_add(offset).min(max_ea.saturating_sub(1));
		view.nav_hover_ea = Some(ea);
		let label = format_tip(view, ea);
		(ea, label)
	};

	if let Some(p) = app.ui.painted_mut::<NavBandCanvas>(canvas) {
		p.0.borrow_mut().hover_ea = Some(ea);
	}
	app.ui.mark_paint(canvas);
	app.ui.set_text(tip, &label);
	app.ui.toggle_class(tip, "hidden", false);

	let tip_size = app.ui.box_size(tip);
	let root_rect = app.ui.rect(root).raw();
	let rel_x =
		(vx - root_rect.x - tip_size.w * 0.5).clamp(4.0, (root_rect.w - tip_size.w - 4.0).max(4.0));
	let z = app.ui.zoom_of(root).at_least(0.01);
	app.ui.style(tip).set(P::Left, Length::Px(z.local(rel_x)));
	Some(ea)
}

/// Scrubs to `ea` during a pointer drag without flooding the back-navigation
/// stack.
fn scrub_to(app: &mut Aiden, id: u64, ea: u64) {
	let prev = {
		let Some(view) = app.stage.registered::<crate::view::disasm::DisasmView>(id) else {
			return;
		};
		if view.cursor_ea == ea {
			return;
		}
		view.nav_back.clone()
	};
	super::jump_to(app, id, ea);
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::disasm::DisasmView>(id)
	{
		view.nav_back = prev;
	}
}

/// Clears hover state and hides the tooltip readout.
fn clear_hover(app: &mut Aiden, id: u64, canvas: NodeId, tip: NodeId) {
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::disasm::DisasmView>(id)
	{
		view.nav_hover_ea = None;
	}
	if let Some(p) = app.ui.painted_mut::<NavBandCanvas>(canvas) {
		p.0.borrow_mut().hover_ea = None;
	}
	app.ui.mark_paint(canvas);
	app.ui.toggle_class(tip, "hidden", true);
}

/// Returns the active `(min_ea, max_ea)` span from `nav_band`, segments, or
/// metadata.
fn band_span(view: &DisasmView) -> Option<(u64, u64)> {
	if view.nav_band.max_ea > view.nav_band.min_ea {
		return Some((view.nav_band.min_ea, view.nav_band.max_ea));
	}
	if view.meta.max_ea > view.meta.min_ea {
		return Some((view.meta.min_ea, view.meta.max_ea));
	}
	let segs = if !view.nav_band.segments.is_empty() {
		&view.nav_band.segments
	} else {
		&view.sidebar.segments
	};
	let min = segs.iter().map(|s| s.start_ea).min()?;
	let max = segs.iter().map(|s| s.end_ea).max()?;
	(max > min).then_some((min, max))
}

/// Formats the floating hover readout (`0x400100 · .text · start`).
fn format_tip(view: &DisasmView, ea: u64) -> String {
	let segs = if !view.nav_band.segments.is_empty() {
		&view.nav_band.segments
	} else {
		&view.sidebar.segments
	};
	let seg_name = segs
		.iter()
		.find(|s| ea >= s.start_ea && ea < s.end_ea)
		.map(|s| s.name.as_str());
	let func_name = view.find_func_containing(ea).and_then(|fea| {
		view
			.sidebar
			.functions
			.iter()
			.find(|f| f.ea == fea)
			.map(|f| f.demangled.as_deref().unwrap_or(f.name.as_str()))
	});

	let mut out = view.fmt_ea(ea);
	if let Some(seg) = seg_name
		&& !seg.is_empty()
	{
		out.push_str(" · ");
		out.push_str(seg);
	}
	if let Some(func) = func_name
		&& !func.is_empty()
	{
		out.push_str(" · ");
		out.push_str(func);
	}
	out
}
