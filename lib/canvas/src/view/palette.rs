//! The Apple Pencil palette (a squeeze, or a double tap for people who
//! prefer it), as iPadOS draws it: a dark arc band curving around the
//! Pencil's tip. From its lower end: Undo and Redo, the instruments drawn as
//! real tools standing in the band (eraser, pen, highlighter, lasso, laser
//! pointer; the active one raised past its rim on a spring, the pens' tips
//! in their live ink), the color ring (the colors flyout: the 16 slots,
//! a spectrum and recent custom colors) and "…" (the active instrument's
//! options, which a tap on the active instrument opens too, beside it, as
//! on iPadOS: the pen's types and sizes, the highlighter's sizes, the
//! eraser's mode and sizes).
//!
//! The band stays a dark tray in both themes, as on iPadOS: the tools are
//! illustrated objects whose highlights read on a dark ground, and the tray
//! keeps its look whatever the paper. The flyouts are the house glass and
//! follow the theme.
//!
//! It opens around the Pencil's hover point, turned (up, down, right, left)
//! to stay inside the canvas, else shifted, and scaled down in views too
//! small for it. It stays open while instruments change (as on iPadOS) and
//! closes on input outside it (top-layer light dismiss: the pen touching the
//! canvas, a press, scroll or pinch elsewhere; presses on its band, between
//! the buttons, are its own), on Esc (an open flyout first) and when the
//! canvas loses focus.

use std::f64::consts::PI;

use aiden_color::{Rgba, Rgba8};
use aiden_gfx as gfx;
use aiden_i18n::tr;
use aiden_icons::{Icon, IconHandle};
use aiden_kit::{
	Button, ColorPicker, ColorSpectrum, ColorSpectrumClasses, ColorSpectrumHandle, Segmented,
	SegmentedAction, SegmentedHandle, SpectrumAction,
};
use aiden_math::{DVec2, Vec2};
use aiden_path::PathBuilder;
use aiden_ui::{
	Bound, Document, Event, EventKind, Key, NodeId, PaintCx, Painted, Tag,
	css::{Length, Position, Property as P, Transform, Value},
	top_layer::{InputTrap, LayerTier},
	ui,
};

use super::{
	CanvasView, Inner,
	chrome::{BRUSHES, ERASERS, INKS, dots, mark, same, title},
	inner_of,
};
use crate::{
	editor::{Command, EraseMode, StyleEdit, Tool},
	ink::Brush,
	model::{Color, Swatch},
	theme::InkColor,
};

/// The band's center-line radius, design px.
const RADIUS: f64 = 176.0;
/// The band's thickness, design px.
const BAND: f64 = 54.0;
/// Degrees between neighboring slots.
const STEP: f64 = 15.6;
/// The first slot's angle, degrees clockwise from straight up.
const START: f64 = -72.0;
/// The round buttons' diameter, design px.
const BUTTON: f64 = 38.0;
/// An instrument's clip: width and length out from its base, design px
/// (`canvas.css` `.cv-pal-tool`). Its illustration (28×72, tip up) shows 44
/// px above the base, inside the band; the active one rises 22 more, its
/// tip about 12 past the band's outer edge.
const TOOL: DVec2 = DVec2::new(28.0, 72.0);
/// Where instruments stand: the band's inner edge, design px from the
/// center.
const BASE: f64 = RADIUS - BAND / 2.0;
/// Room kept to the canvas edges, view px.
const MARGIN: f64 = 8.0;
/// Room between a flyout and the band, design px.
const GAP: f64 = 8.0;
/// How far the band's node reaches past the palette's box on every side, so
/// its drop shadow is not cut off (`canvas.css` `.cv-pal-band` `inset`).
const SHADOW: f64 = 40.0;
/// Custom colors remembered.
const RECENT: usize = 6;
/// Hue steps around the color ring.
const HUES: u16 = 60;
/// Turns the palette tries, in order: (degrees clockwise, slot direction).
/// Up first; down mirrored so Undo stays left; right and left with Undo
/// lowest.
const TURNS: [(f64, f64); 4] = [(0.0, 1.0), (180.0, -1.0), (90.0, -1.0), (-90.0, 1.0)];

/// What sits along the arc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
	/// Undo.
	Undo,
	/// Redo.
	Redo,
	/// An instrument.
	Tool(Tool),
	/// The color ring.
	Color,
	/// The instrument's options.
	More,
}

/// The slots from the arc's lower end.
const SLOTS: [Slot; 9] = [
	Slot::Undo,
	Slot::Redo,
	Slot::Tool(Tool::Eraser),
	Slot::Tool(Tool::Draw),
	Slot::Tool(Tool::Highlight),
	Slot::Tool(Tool::Lasso),
	Slot::Tool(Tool::Laser),
	Slot::Color,
	Slot::More,
];

/// The color ring's slot.
const COLOR_SLOT: usize = 7;
/// The "…" slot.
const MORE_SLOT: usize = 8;

/// An instrument's illustration and name.
const fn instrument(tool: Tool) -> (Icon, &'static str) {
	match tool {
		Tool::Eraser => (Icon::InstEraser, "chrome.eraser"),
		Tool::Highlight => (Icon::InstMarker, "chrome.highlighter"),
		Tool::Lasso => (Icon::InstLasso, "chrome.lasso"),
		Tool::Laser => (Icon::InstLaser, "chrome.laser_pointer"),
		_ => (Icon::InstPen, "chrome.pen"),
	}
}

/// What the palette keeps between openings.
#[derive(Debug, Default)]
pub(super) struct Local {
	/// The open palette.
	open:             Option<Palette>,
	/// Where the latest Pencil gesture hovered, view px.
	pub(super) hover: Option<DVec2>,
	/// Custom colors picked, newest first.
	recent:           Vec<Rgba8>,
	/// The spectrum point last picked: hue (degrees), lightness.
	field:            Option<Vec2>,
	/// A custom color being dragged out on the spectrum (shown, not yet set).
	preview:          Option<Rgba8>,
}

/// An open palette's nodes and placement.
#[derive(Debug)]
struct Palette {
	/// `.cv-pal`.
	root:  NodeId,
	/// Where it sits.
	arc:   Placement,
	/// The root's top-left corner, view px.
	lo:    DVec2,
	/// The Pencil's point it opened around, view px.
	pen:   DVec2,
	/// The arc's buttons in slot order (keyboard order).
	items: Vec<NodeId>,
	/// Undo.
	undo:  NodeId,
	/// Redo.
	redo:  NodeId,
	/// Instrument buttons and their illustrations.
	tools: Vec<(Tool, NodeId, NodeId)>,
	/// The color ring button.
	color: NodeId,
	/// The ring's center: the current color.
	dot:   NodeId,
	/// "…".
	more:  NodeId,
	/// The open flyout and the button it was opened from (its slot).
	fly:   Option<(Fly, usize)>,
	/// What it shows; `None` forces a refresh.
	shown: Option<Shown>,
}

/// Where an open palette sits.
#[derive(Clone, Copy, Debug)]
struct Placement {
	/// The band's center (the pen point unless shifted), view px.
	center: DVec2,
	/// Degrees the arc is turned clockwise from opening upward.
	spin:   f64,
	/// 1 when slots run clockwise, -1 when mirrored.
	turn:   f64,
	/// View px per design px.
	scale:  f64,
}

impl Placement {
	/// Slot `i`'s angle, degrees clockwise from up.
	const fn angle(self, i: usize) -> f64 {
		self.spin + self.turn * (START + STEP * i as f64)
	}
}

/// An open flyout.
#[derive(Debug)]
enum Fly {
	/// The colors.
	Colors(Colors),
	/// The instrument's options.
	Options(ToolOptions),
}

impl Fly {
	/// `.cv-pal-fly`.
	const fn root(&self) -> NodeId {
		match self {
			Self::Colors(c) => c.root,
			Self::Options(o) => o.root,
		}
	}
}

/// The colors flyout's nodes.
#[derive(Debug)]
struct Colors {
	/// `.cv-pal-fly`.
	root:     NodeId,
	/// The 16 slots.
	swatches: Vec<NodeId>,
	/// The color picker.
	picker:   ColorSpectrumHandle,
	/// The chips shown, newest first.
	shown:    Vec<(Rgba8, NodeId)>,
}

/// The options flyout's nodes.
#[derive(Debug)]
struct ToolOptions {
	/// `.cv-pal-fly`.
	root:          NodeId,
	/// The instrument it was built for.
	tool:          Tool,
	/// Size presets.
	sizes:         Vec<(f32, NodeId)>,
	/// Erase modes (the eraser's).
	modes:         Vec<(EraseMode, NodeId)>,
	/// Erase mode selector.
	mode_selector: Option<SegmentedHandle>,
	/// Pen types (the pen's).
	brushes:       Vec<(Brush, NodeId)>,
}

/// The facts the palette shows.
#[derive(Clone, Debug, PartialEq)]
struct Shown {
	/// The tool.
	tool:   Tool,
	/// Undo is possible.
	undo:   bool,
	/// Redo is possible.
	redo:   bool,
	/// The pen's ink as shown.
	ink:    Color,
	/// The highlighter's as shown.
	marker: Color,
	/// The color the ring and the swatches mark.
	color:  Color,
	/// The active pen's diameter.
	size:   f32,
	/// The pen's type.
	brush:  Brush,
	/// The eraser's diameter.
	eraser: f32,
	/// What the eraser removes.
	erase:  EraseMode,
	/// The spectrum knob, when it marks the color.
	knob:   Option<Vec2>,
	/// The flyout open, if any (0 colors, 1 options), the instrument it is
	/// for and the slot of the button that opened it.
	fly:    Option<(u8, Tool, usize)>,
}

/// The unit vector `deg` clockwise from up (y down).
fn dir(deg: f64) -> DVec2 {
	let a = deg.to_radians();
	DVec2::new(a.sin(), -a.cos())
}

/// The design-px box around the center an arc turned `spin` with slot
/// direction `turn` covers: the band with its caps and the instruments'
/// clips.
fn bounds(spin: f64, turn: f64) -> (DVec2, DVec2) {
	let arc = Placement { center: DVec2::ZERO, spin, turn, scale: 1.0 };
	let mut lo = DVec2::splat(f64::MAX);
	let mut hi = DVec2::splat(f64::MIN);
	let mut add = |p: DVec2| {
		lo = lo.min(p);
		hi = hi.max(p);
	};
	let (first, last) = (arc.angle(0), arc.angle(SLOTS.len() - 1));
	for k in 0..=64 {
		let a = first + (last - first) * f64::from(k) / 64.0;
		add(dir(a) * (RADIUS - BAND / 2.0));
		add(dir(a) * (RADIUS + BAND / 2.0));
	}
	for a in [first, last] {
		let end = dir(a) * RADIUS;
		add(end - BAND / 2.0);
		add(end + BAND / 2.0);
	}
	for (i, slot) in SLOTS.iter().enumerate() {
		if matches!(slot, Slot::Tool(_)) {
			let a = arc.angle(i);
			let side = dir(a + 90.0) * (TOOL.x / 2.0);
			let top = dir(a) * (BASE + TOOL.y);
			add(top + side);
			add(top - side);
		}
	}
	(lo, hi)
}

/// How far the box `lo`..`hi` (view px) reaches past the view's margins.
fn overflow(lo: DVec2, hi: DVec2, view: DVec2) -> DVec2 {
	let under = (DVec2::splat(MARGIN) - lo).max(DVec2::ZERO);
	let over = (hi - (view - MARGIN)).max(DVec2::ZERO);
	under + over
}

/// Places the palette around view point `at` in a view of `view` px whose
/// chrome draws `zoom` view px per CSS px: the first turn that fits, else
/// the one reaching out least, scaled down to fit the view and shifted into
/// it. The arc and its box's top-left corner and size, view px.
fn place(at: DVec2, view: DVec2, zoom: f64) -> (Placement, DVec2, DVec2) {
	let fits = TURNS.iter().find_map(|&(spin, turn)| {
		let (lo, hi) = bounds(spin, turn);
		let o = overflow(at + lo * zoom, at + hi * zoom, view);
		(o == DVec2::ZERO).then_some((spin, turn, lo, hi))
	});
	let (spin, turn, lo, hi) = fits.unwrap_or_else(|| {
		let reach = |&(spin, turn): &(f64, f64)| {
			let (lo, hi) = bounds(spin, turn);
			let o = overflow(at + lo * zoom, at + hi * zoom, view);
			o.element_sum()
		};
		let &(spin, turn) = TURNS
			.iter()
			.min_by(|a, b| reach(a).total_cmp(&reach(b)))
			.unwrap_or(&TURNS[0]);
		let (lo, hi) = bounds(spin, turn);
		(spin, turn, lo, hi)
	});
	let room = (view - 2.0 * MARGIN).max(DVec2::ONE);
	let fit = (room / ((hi - lo) * zoom)).min_element().min(1.0);
	let scale = zoom * fit;
	let size = (hi - lo) * scale;
	let mut corner = at + lo * scale;
	let under = (DVec2::splat(MARGIN) - corner).max(DVec2::ZERO);
	let over = (corner + size - (view - MARGIN)).max(DVec2::ZERO);
	corner += under - over;
	let center = corner - lo * scale;
	(Placement { center, spin, turn, scale }, corner, size)
}

/// An sRGB color at hue `h` (degrees), saturation `s` and lightness `l`.
fn hsl(h: f32, s: f32, l: f32) -> Rgba8 {
	let h = h.rem_euclid(360.0) / 60.0;
	let c = s * (1.0 - (2.0 * l - 1.0).abs());
	let x = c * (1.0 - (h % 2.0 - 1.0).abs());
	let (r, g, b) = match h as u8 {
		0 => (c, x, 0.0),
		1 => (x, c, 0.0),
		2 => (0.0, c, x),
		3 => (0.0, x, c),
		4 => (x, 0.0, c),
		_ => (c, 0.0, x),
	};
	let m = l - c / 2.0;
	let byte = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
	Rgba8([byte(r), byte(g), byte(b), 255])
}

/// Appends an arc of radius `r` around `c` from screen angle `a0` to `a1`
/// (radians, clockwise from +x as y points down) as cubics, moving to its
/// start when `first`, else drawing a line there.
fn arc_to(pb: &mut PathBuilder, c: DVec2, r: f64, a0: f64, a1: f64, first: bool) {
	let at = |a: f64| c + DVec2::new(a.cos(), a.sin()) * r;
	let p = at(a0);
	if first {
		pb.move_to(p.as_vec2());
	} else {
		pb.line_to(p.as_vec2());
	}
	let n = ((a1 - a0).abs() / (PI / 2.0)).ceil().max(1.0);
	let d = (a1 - a0) / n;
	let k = 4.0 / 3.0 * (d / 4.0).tan() * r;
	for i in 0..n as usize {
		let s = a0 + d * i as f64;
		let (p0, p3) = (at(s), at(s + d));
		let t0 = DVec2::new(-s.sin(), s.cos()) * k;
		let t1 = DVec2::new(-(s + d).sin(), (s + d).cos()) * k;
		let (p1, p2) = (p0 + t0, p3 - t1);
		pb.cubic_to(p1.as_vec2(), p2.as_vec2(), p3.as_vec2());
	}
}

/// The band: the arc with round caps around `center` (design px in a
/// palette box `width` design px wide; the node reaches [`SHADOW`] past it)
/// from slot angle `lo` to `hi` (degrees clockwise from up), filled with
/// the node's `color` and edged with its `--cv-pal-rim`; CSS adds the
/// shadow.
struct Band {
	/// The arc's center, design px.
	center: DVec2,
	/// The first slot's angle, degrees clockwise from up.
	lo:     f64,
	/// The last slot's angle.
	hi:     f64,
	/// The palette box's width, design px.
	width:  f64,
}

impl Painted for Band {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let Self { center, lo, hi, width } = *self;
		let s = f64::from(cx.content.raw().w) / (width + 2.0 * SHADOW);
		let corner = cx.content.raw().origin().as_dvec2();
		let c = corner + (center + SHADOW) * s;
		let (a0, a1) = ((lo - 90.0).to_radians(), (hi - 90.0).to_radians());
		let end = |a: f64| c + DVec2::new(a.cos(), a.sin()) * RADIUS * s;
		let half = BAND / 2.0 * s;
		let mut pb = PathBuilder::new();
		arc_to(&mut pb, c, RADIUS * s + half, a0, a1, true);
		arc_to(&mut pb, end(a1), half, a1, a1 + PI, false);
		arc_to(&mut pb, c, RADIUS * s - half, a1, a0, false);
		arc_to(&mut pb, end(a0), half, a0 + PI, a0 + 2.0 * PI, false);
		pb.close();
		let Some(path) = pb.finish() else {
			return;
		};
		let fill = gfx::Paint::Solid(cx.style.color(P::Color));
		let id = aiden_math::Affine2::IDENTITY;
		cx.scene.fill_path(&path, gfx::FillRule::NonZero, id, &fill);
		if let Some(rim) = cx.style.var_color("--cv-pal-rim") {
			let stroke = gfx::StrokeStyle { width: 1.0, ..gfx::StrokeStyle::default() };
			cx.scene
				.stroke_path(&path, &stroke, id, &gfx::Paint::Solid(rim));
		}
	}

	/// Never culled: the rim's stroke may reach past the box.
	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// The band's center line as an SVG path (design px): the arc of radius
/// [`RADIUS`] around `center` from slot angle `lo` to `hi` (degrees
/// clockwise from up). Stroked [`BAND`] wide with round caps (invisibly) it
/// covers the band, so presses between the buttons land in the palette.
fn band_line(center: DVec2, lo: f64, hi: f64) -> String {
	let (a, b) = (center + dir(lo) * RADIUS, center + dir(hi) * RADIUS);
	let large = u8::from(hi - lo > 180.0);
	format!("M{:.2} {:.2}A{RADIUS} {RADIUS} 0 {large} 1 {:.2} {:.2}", a.x, a.y, b.x, b.y)
}

/// The color ring: a hue wheel around the node's edge in iPadOS's order
/// (yellow at the top, hue decreasing clockwise: red right, blue at the
/// bottom, green left), softened as there.
struct Ring;

impl Painted for Ring {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let r = cx.content.raw();
		let c = r.center().as_dvec2();
		let width = f64::from(r.w) * 0.105;
		let radius = f64::from(r.w) / 2.0 - width / 2.0;
		let step = 2.0 * PI / f64::from(HUES);
		let stroke = gfx::StrokeStyle {
			width: width as f32,
			cap: gfx::LineCap::Butt,
			..gfx::StrokeStyle::default()
		};
		for i in 0..HUES {
			let a = f64::from(i) * step - PI / 2.0;
			let mut pb = PathBuilder::new();
			// A hair past the next part, so no seams show.
			arc_to(&mut pb, c, radius, a, a + step * 1.15, true);
			let Some(path) = pb.finish() else {
				continue;
			};
			let hue = 60.0 - f32::from(i) * 360.0 / f32::from(HUES);
			let paint = gfx::Paint::Solid(Rgba::from(hsl(hue, 0.67, 0.6)));
			cx.scene
				.stroke_path(&path, &stroke, aiden_math::Affine2::IDENTITY, &paint);
		}
	}
}

/// Node state linking a spectrum or segmented control back to `.cv`.
#[derive(Clone, Copy)]
struct PaletteOwner(NodeId);

/// Routes `SpectrumAction` from a palette's color spectrum to the canvas view.
fn on_spectrum_action(doc: &mut Document, root: NodeId, action: &SpectrumAction) -> bool {
	let Some(PaletteOwner(cv_root)) = doc.state::<PaletteOwner>(root).copied() else {
		return false;
	};
	let Some(inner) = inner_of(doc, cv_root) else {
		return false;
	};
	match action {
		SpectrumAction::Preview(point) => {
			{
				let mut st = inner.state.borrow_mut();
				st.palette.field = Some(*point);
				st.palette.preview = Some(hsl(point[0], 1.0, point[1]));
			}
			sync(doc, &inner);
		},
		SpectrumAction::Commit(point) => {
			inner.state.borrow_mut().palette.field = Some(*point);
			commit(doc, &inner, hsl(point[0], 1.0, point[1]));
		},
		SpectrumAction::Cancel => {
			inner.state.borrow_mut().palette.preview = None;
			if let Some(p) = inner.state.borrow_mut().palette.open.as_mut() {
				p.shown = None;
			}
			sync(doc, &inner);
		},
	}
	true
}

/// Routes `SegmentedAction` from a palette's erase-mode selector to the canvas
/// view.
fn on_erase_mode_action(doc: &mut Document, root: NodeId, action: &SegmentedAction) -> bool {
	let SegmentedAction::Select(value) = action;
	let Some(PaletteOwner(cv_root)) = doc.state::<PaletteOwner>(root).copied() else {
		return false;
	};
	let Some(view) = CanvasView::from_node(doc, cv_root) else {
		return false;
	};
	let mode = if value == "partial" {
		EraseMode::Partial
	} else {
		EraseMode::Object
	};
	view.set_style(doc, StyleEdit::EraseMode(mode));
	true
}

/// Palette positions and angles use hundredths of a design pixel or degree.
fn hundredth(v: f64) -> f32 {
	(v * 100.0).round_ties_even() as f32 / 100.0
}

fn transform_origin(point: DVec2) -> Value {
	Value::Position(Position {
		x: Length::Px(hundredth(point.x)),
		y: Length::Px(hundredth(point.y)),
	})
}

/// Opens the palette around view point `at` (or where the Pencil hovered),
/// replacing an open one.
pub(super) fn open(doc: &mut Document, inner: &Inner, at: DVec2) {
	remove(doc, inner);
	let cv_root = inner.root;
	let (at, view) = {
		let mut st = inner.state.borrow_mut();
		(st.palette.hover.take().unwrap_or(at), st.size)
	};
	let zoom = f64::from(doc.current_zoom(inner.root)).max(1e-6);
	let (arc, lo, size) = place(at, view, zoom);
	let design = size / arc.scale;
	let center = (arc.center - lo) / arc.scale;
	let origin = (at - lo) / arc.scale;
	let fit = arc.scale / zoom;
	// Scaled down only when the view is too small for it.
	let zoom = (fit < 0.999).then_some((fit * 10_000.0).round_ties_even() / 10_000.0);
	let (first, last) = (arc.angle(0), arc.angle(SLOTS.len() - 1));
	let (from, to) = (first.min(last), first.max(last));
	let (mut band, mut hit, mut bar) = Default::default();
	let root = doc.create(Tag::Div);
	doc.append(inner.root, root);
	ui!(patch doc, root =>
		<div class="cv-pal" role="dialog" aria-label={tr!("chrome.pencil_palette")}
			style:left={hundredth(lo.x / arc.scale)} style:top={hundredth(lo.y / arc.scale)}
			style:width={hundredth(design.x)} style:height={hundredth(design.y)}
			style:transform-origin={transform_origin(origin)} style:zoom={zoom}>
			<div ref={&mut band} class="cv-pal-band" aria-hidden="true"/>
			<svg ref={&mut hit} class="cv-pal-hit" aria-hidden="true" width={format!("{:.2}", design.x)}
				height={format!("{:.2}", design.y)}
				viewBox={format!("0 0 {:.2} {:.2}", design.x, design.y)}>
				<path d={band_line(center, from, to)} fill="none" stroke="transparent"
					stroke-width={format!("{BAND}")} stroke-linecap="round"/>
			</svg>
			<div ref={&mut bar} class="cv-pal-arc" role="toolbar" aria-label={tr!("chrome.pencil_tools")}/>
		</div>
	);
	doc.on_event(hit, EventKind::PointerDown, |_, ev| {
		ev.prevent();
		ev.stop();
	});
	doc.on_event(root, EventKind::KeyDown, move |doc, ev| {
		if let Some(inner) = inner_of(doc, cv_root) {
			arc_key(doc, &inner, ev);
		}
	});
	doc.on_event(root, EventKind::KeyUp, own_space);
	doc.set_painted(band, Band { center, lo: from, hi: to, width: design.x });
	doc.show_top_layer(root, LayerTier::Popover, InputTrap::None);
	doc.set_layer_light_dismiss(root, None);
	doc.on_event(root, EventKind::Dismiss, move |doc, ev| {
		if ev.target != root {
			return;
		}
		ev.prevent();
		doc.hide_top_layer(root);
		let Some(inner) = inner_of(doc, cv_root) else {
			return;
		};
		let open = inner.state.borrow().palette.open.as_ref().map(|p| p.root);
		if open == Some(root) {
			close(doc, &inner);
		}
	});
	let at_slot = |i: usize, radius: f64| center + dir(arc.angle(i)) * radius;
	let mut items = Vec::with_capacity(SLOTS.len());
	let mut tools = Vec::new();
	let (mut undo, mut redo, mut color, mut dot, mut more) = Default::default();
	for (i, &slot) in SLOTS.iter().enumerate() {
		let spot = || (at_slot(i, RADIUS) - BUTTON / 2.0, i);
		match slot {
			Slot::Undo | Slot::Redo => {
				let (icon, label, command) = if slot == Slot::Undo {
					(Icon::Undo, tr!("chrome.undo"), Command::Undo)
				} else {
					(Icon::Redo, tr!("chrome.redo"), Command::Redo)
				};
				let b = round_button(doc, bar, &label, &title(&label, command), spot(), move |doc| {
					if let Some(view) = CanvasView::from_node(doc, cv_root) {
						view.run(doc, command);
					}
				});
				IconHandle::mount(icon, doc, b);
				if slot == Slot::Undo {
					undo = b;
				} else {
					redo = b;
				}
				items.push(b);
			},
			Slot::Tool(tool) => {
				let (icon, label) = instrument(tool);
				let label = tr!(label);
				let a = arc.angle(i);
				let mid = at_slot(i, BASE + TOOL.y / 2.0) - TOOL / 2.0;
				let tip = title(&label, Command::Tool(tool));
				let mut pop = NodeId::default();
				let b = doc.create(Tag::Button);
				doc.append(bar, b);
				ui!(patch doc, b =>
					<button class="cv-pal-tool" aria-label={label}
						title={tip} style:left={hundredth(mid.x)} style:top={hundredth(mid.y)}
						style:transform={Transform::rotate(hundredth(a))} style:--i={i}>
						<span ref={&mut pop} class="cv-pal-pop"/>
					</button>
				);
				doc.on_event(b, EventKind::PointerDown, |_, ev| ev.keep_focus());
				doc.on_event(b, EventKind::Click, move |doc, _| {
					if let Some(inner) = inner_of(doc, cv_root) {
						choose(doc, &inner, tool, i);
					}
				});
				let body = IconHandle::mount(icon, doc, pop).root;
				doc.add_class(body, "cv-pal-body");
				tools.push((tool, b, body));
				items.push(b);
			},
			Slot::Color => {
				let label = tr!("chrome.colors");
				let b = round_button(doc, bar, &label, &label, spot(), move |doc| {
					if let Some(inner) = inner_of(doc, cv_root) {
						toggle(doc, &inner, true, COLOR_SLOT);
					}
				});
				doc.add_class(b, "cv-pal-color");
				doc.set_attr(b, "aria-haspopup", "dialog");
				let mut ring_dot = NodeId::default();
				let ring = doc.create(Tag::Span);
				doc.append(b, ring);
				ui!(patch doc, ring =>
					<span class="cv-pal-ring" aria-hidden="true"><span ref={&mut ring_dot} class="cv-pal-dot"/></span>
				);
				doc.set_painted(ring, Ring);
				color = b;
				dot = ring_dot;
				items.push(b);
			},
			Slot::More => {
				let label = tr!("chrome.options");
				let b = round_button(doc, bar, &label, &label, spot(), move |doc| {
					if let Some(inner) = inner_of(doc, cv_root) {
						toggle(doc, &inner, false, MORE_SLOT);
					}
				});
				doc.set_attr(b, "aria-haspopup", "dialog");
				IconHandle::mount(Icon::More, doc, b);
				more = b;
				items.push(b);
			},
		}
	}
	inner.state.borrow_mut().palette.open = Some(Palette {
		root,
		arc,
		lo,
		pen: at,
		items,
		undo,
		redo,
		tools,
		color,
		dot,
		more,
		fly: None,
		shown: None,
	});
	sync(doc, inner);
}

/// A round button on the band.
fn round_button(
	doc: &mut Document,
	parent: NodeId,
	label: &str,
	title: &str,
	(place, i): (DVec2, usize),
	action: impl Fn(&mut Document) + 'static,
) -> NodeId {
	let button = doc.mount_component::<Button>(parent, Button::default().title(title));
	doc.add_class(button, "cv-pal-btn");
	doc.set_attr(button, "aria-label", label.to_owned());
	doc.style(button)
		.set(P::Left, hundredth(place.x))
		.set(P::Top, hundredth(place.y))
		.var("--i", i);
	doc.on_event(button, EventKind::PointerDown, |_, ev| ev.keep_focus());
	doc.on_event(button, EventKind::Click, move |doc, _| action(doc));
	button
}

/// Whether the palette is open.
#[cfg(test)]
pub(super) fn is_open(inner: &Inner) -> bool {
	inner.state.borrow().palette.open.is_some()
}

/// Closes the palette with a quick fade; whether it was open. Focus inside
/// it goes back to the canvas.
pub(super) fn close(doc: &mut Document, inner: &Inner) -> bool {
	let Some(p) = inner.state.borrow_mut().palette.open.take() else {
		return false;
	};
	inner.state.borrow_mut().palette.preview = None;
	if let Some((fly, _)) = &p.fly {
		doc.hide_top_layer(fly.root());
	}
	doc.hide_top_layer(p.root);
	if doc
		.focused()
		.is_some_and(|f| f == p.root || doc.ancestors(f).any(|a| a == p.root))
	{
		doc.focus(inner.surface);
	}
	doc.add_class(p.root, "out");
	let root = p.root;
	doc.after_for(root, 140.0, move |doc| doc.remove(root));
	true
}

/// Removes the palette at once (unmounting, reopening).
pub(super) fn remove(doc: &mut Document, inner: &Inner) {
	let open = inner.state.borrow_mut().palette.open.take();
	if let Some(p) = open {
		if let Some((fly, _)) = &p.fly {
			doc.hide_top_layer(fly.root());
		}
		doc.hide_top_layer(p.root);
		doc.remove(p.root);
	}
}

/// Esc: closes the open flyout, else the palette; whether it did.
pub(super) fn escape(doc: &mut Document, inner: &Inner) -> bool {
	if close_fly(doc, inner, true) {
		return true;
	}
	close(doc, inner)
}

/// Chooses instrument `tool` (in slot `slot`); the palette stays open (as on
/// iPadOS) until the pen touches the canvas. A tap on the instrument already
/// chosen opens (or closes) its options beside it, as on iPadOS.
fn choose(doc: &mut Document, inner: &Inner, tool: Tool, slot: usize) {
	let active = inner.state.borrow().editor.tool() == tool;
	if active {
		toggle(doc, inner, false, slot);
	} else if let Some(view) = CanvasView::from_node(doc, inner.root) {
		view.run(doc, Command::Tool(tool));
	}
}

/// Applies `color` to the active instrument: the highlighter's marker while
/// it is active, else the pen's ink (and a selection's color); the eraser
/// and the laser hand over to the pen first.
fn pick(doc: &mut Document, inner: &Inner, color: Color) {
	let Some(view) = CanvasView::from_node(doc, inner.root) else {
		return;
	};
	let tool = view.editor().tool();
	if matches!(tool, Tool::Eraser | Tool::Laser) {
		view.run(doc, Command::Tool(Tool::Draw));
	}
	view.set_style(doc, StyleEdit::Color(color));
}

/// Opens (or closes) the colors (`colors`) or options flyout from the
/// button in slot `slot` (the ring, "…" or the active instrument), beside
/// it. Either way to the options toggles the same flyout.
fn toggle(doc: &mut Document, inner: &Inner, colors: bool, slot: usize) {
	let (same, opener, pal_root, tool) = {
		let st = inner.state.borrow();
		let Some(p) = &st.palette.open else {
			return;
		};
		let same = match &p.fly {
			Some((Fly::Colors(_), _)) => colors,
			Some((Fly::Options(_), _)) => !colors,
			None => false,
		};
		(same, p.items[slot], p.root, st.editor.tool())
	};
	if !colors && !has_options(tool) {
		return;
	}
	let keyboard = doc.focused() == Some(opener);
	close_fly(doc, inner, false);
	if same {
		return;
	}
	let (fly, first) = if colors {
		let mut c = colors_fly(doc, inner);
		let recent = inner.state.borrow().palette.recent.clone();
		fill_recent(doc, inner.root, &mut c, &recent);
		let first = c.swatches[0];
		(Fly::Colors(c), first)
	} else {
		let o = options_fly(doc, inner, tool);
		let first = o
			.modes
			.first()
			.map(|m| m.1)
			.or_else(|| o.sizes.first().map(|s| s.1))
			.unwrap_or(o.root);
		(Fly::Options(o), first)
	};
	let root = fly.root();
	{
		let mut st = inner.state.borrow_mut();
		if let Some(p) = st.palette.open.as_mut() {
			p.fly = Some((fly, slot));
			p.shown = None;
		}
	}
	place_fly(doc, inner, root, slot);
	let cv_root = inner.root;
	doc.show_top_layer(root, LayerTier::Popover, InputTrap::None);
	doc.set_layer_light_dismiss(root, Some(pal_root));
	doc.on_event(root, EventKind::Dismiss, move |doc, ev| {
		if ev.target != root {
			return;
		}
		ev.prevent();
		doc.hide_top_layer(root);
		if let Some(inner) = inner_of(doc, cv_root) {
			close_fly(doc, &inner, true);
		}
	});
	sync(doc, inner);
	if keyboard {
		doc.focus(first);
	}
}

/// Closes the open flyout; whether one was open. Focus in it goes back to
/// its button with `refocus`, else to the canvas.
fn close_fly(doc: &mut Document, inner: &Inner, refocus: bool) -> bool {
	let (fly, opener) = {
		let mut st = inner.state.borrow_mut();
		st.palette.preview = None;
		let Some(p) = st.palette.open.as_mut() else {
			return false;
		};
		let Some(fly) = p.fly.take() else {
			return false;
		};
		p.shown = None;
		let (fly, slot) = fly;
		(fly, p.items[slot])
	};
	let root = fly.root();
	let inside = doc
		.focused()
		.is_some_and(|f| f == root || doc.ancestors(f).any(|a| a == root));
	doc.hide_top_layer(root);
	doc.remove(root);
	if inside {
		doc.focus(if refocus { opener } else { inner.surface });
	}
	sync(doc, inner);
	true
}

/// Whether instrument `tool` has options for "…".
const fn has_options(tool: Tool) -> bool {
	matches!(tool, Tool::Draw | Tool::Highlight | Tool::Eraser)
}

/// Whether a box at `corner` of `size` (view px) comes within the band (and
/// [`GAP`]) of the palette at `arc`.
fn hits_band(arc: Placement, corner: DVec2, size: DVec2) -> bool {
	let reach = (BAND / 2.0 + GAP) * arc.scale;
	let (first, last) = (arc.angle(0), arc.angle(SLOTS.len() - 1));
	let steps = ((last - first).abs() / 4.0).ceil().max(1.0);
	(0..=steps as usize).any(|k| {
		let a = first + (last - first) * k as f64 / steps;
		let p = arc.center + dir(a) * RADIUS * arc.scale;
		p.clamp(corner, corner + size).distance(p) < reach
	})
}

/// Room a flyout keeps around the Pencil's point, view px.
const PEN_ROOM: f64 = 16.0;

/// The canvas chrome's floating bars (tool bar, view pill, style panel) as
/// view-px boxes (corner, size); hidden ones are left out.
fn chrome_boxes(doc: &mut Document, inner: &Inner) -> Vec<(DVec2, DVec2)> {
	let Some(chrome) = &inner.chrome else {
		return Vec::new();
	};
	let bars = [
		chrome.tools.first().and_then(|&(_, b)| doc.parent(b)),
		doc.parent(chrome.undo),
		Some(chrome.style.root),
	];
	let origin = doc.rect(inner.surface).raw();
	let origin = origin.origin().as_dvec2();
	bars
		.into_iter()
		.flatten()
		.filter_map(|bar| {
			let r = doc.rect(bar).raw();
			(r.w > 0.0 && r.h > 0.0).then(|| {
				let corner = r.origin().as_dvec2() - origin;
				(corner, DVec2::from(r.size().as_dsize()))
			})
		})
		.collect()
}

/// Whether boxes `a` and `b` (corner, size) overlap.
fn overlaps(a: (DVec2, DVec2), b: (DVec2, DVec2)) -> bool {
	(a.0.cmplt(b.0 + b.1) & b.0.cmplt(a.0 + a.1)).all()
}

/// Puts flyout `fly` beside slot `slot`'s button, inside the view and clear
/// of the band, the Pencil's point and the chrome bars: outside the arc,
/// else inside it, else above or below the whole palette; then the first
/// of those clear of the band alone; failing all, outside shifted into the
/// view.
fn place_fly(doc: &mut Document, inner: &Inner, fly: NodeId, slot: usize) {
	let (arc, lo, pen, view) = {
		let st = inner.state.borrow();
		let Some(p) = &st.palette.open else {
			return;
		};
		(p.arc, p.lo, p.pen, st.size)
	};
	let bars = chrome_boxes(doc, inner);
	// Lays the new flyout out to read its size.
	doc.rect(fly).raw();
	let size = DVec2::from(doc.box_size(fly).as_dsize());
	let u = dir(arc.angle(slot));
	let anchor = arc.center + u * RADIUS * arc.scale;
	// How far the box's center sits from its edge along `u`.
	let reach = f64::midpoint(u.x.abs() * size.x, u.y.abs() * size.y);
	// Clear of a raised instrument's tip, too.
	let lift = if matches!(SLOTS[slot], Slot::Tool(_)) {
		8.0
	} else {
		0.0
	};
	let off = (BAND / 2.0 + GAP + lift) * arc.scale + reach;
	let (outside, inward) = (anchor + u * off, anchor - u * off);
	// Above and below the palette's box, centered on the button as far as
	// the view allows.
	let (top, bottom) = {
		let (blo, bhi) = bounds(arc.spin, arc.turn);
		let gap = GAP * arc.scale + size.y / 2.0;
		(arc.center.y + blo.y * arc.scale - gap, arc.center.y + bhi.y * arc.scale + gap)
	};
	// Where the box's center may go to stay inside the view.
	let least = DVec2::splat(MARGIN) + size / 2.0;
	let most = (view - MARGIN - size / 2.0).max(least);
	let x = anchor.x.clamp(least.x, most.x);
	let fits = |c: DVec2| overflow(c - size / 2.0, c + size / 2.0, view) == DVec2::ZERO;
	let clear = |c: DVec2| fits(c) && !hits_band(arc, c - size / 2.0, size);
	// Off the pen's tip (with room) and the chrome bars too.
	let free = |c: DVec2| {
		let b = (c - size / 2.0, size);
		let tip = (pen - PEN_ROOM, DVec2::splat(2.0 * PEN_ROOM));
		clear(c) && !overlaps(b, tip) && !bars.iter().any(|&bar| overlaps(b, bar))
	};
	let candidates = [outside, inward, DVec2::new(x, top), DVec2::new(x, bottom)];
	let mid = candidates
		.into_iter()
		.find(|&c| free(c))
		.or_else(|| candidates.into_iter().find(|&c| clear(c)))
		.unwrap_or_else(|| outside.clamp(least, most));
	let corner = mid - size / 2.0;
	let local = (corner - lo) / arc.scale;
	let origin = (anchor - corner) / arc.scale;
	doc.style(fly)
		.set(P::Left, hundredth(local.x))
		.set(P::Top, hundredth(local.y))
		.set(P::TransformOrigin, transform_origin(origin));
}

/// Builds the colors flyout into the open palette.
fn colors_fly(doc: &mut Document, inner: &Inner) -> Colors {
	let cv_root = inner.root;
	let parent = inner
		.state
		.borrow()
		.palette
		.open
		.as_ref()
		.map_or(inner.root, |p| p.root);
	let spec_root = doc.mount_component::<ColorSpectrum<()>>(
		parent,
		ColorPicker::<()>::spectrum(ColorSpectrumClasses {
			root:         "cv-pal-fly cv-pal-colors",
			swatches:     "cv-colors",
			field:        "cv-pal-field",
			knob:         "cv-pal-knob",
			recent:       "cv-pal-recent",
			recent_label: "cv-lbl",
			chips:        "cv-pal-chips",
		}),
	);
	doc.set_state(spec_root, PaletteOwner(cv_root));
	doc.receive_action::<SpectrumAction>(spec_root, on_spectrum_action);
	let top = doc.children(spec_root);
	let swatches_node = top[0];
	let field = top[1];
	let recent = top[2];
	let knob = doc.children(field)[0];
	let r_children = doc.children(recent);
	let picker = ColorSpectrumHandle {
		root: spec_root,
		swatches: swatches_node,
		field,
		knob,
		recent,
		recent_label: r_children[0],
		chips: r_children[1],
	};
	if let Some(point) = inner.state.borrow().palette.field {
		picker.seed_point(doc, point);
	}
	let swatches = Swatch::ALL
		.iter()
		.map(|&s| {
			picker.swatch(
				doc,
				picker.swatches,
				&s.label(),
				Bound(InkColor(Color::Swatch(s))),
				"cv-sw",
				"cv-chip",
				move |doc| {
					if let Some(inner) = inner_of(doc, cv_root) {
						pick(doc, &inner, Color::Swatch(s));
					}
				},
			)
		})
		.collect();
	Colors { root: picker.root, swatches, picker, shown: Vec::new() }
}

/// Builds the options flyout for `tool` into the open palette.
fn options_fly(doc: &mut Document, inner: &Inner, tool: Tool) -> ToolOptions {
	let cv_root = inner.root;
	let parent = inner
		.state
		.borrow()
		.palette
		.open
		.as_ref()
		.map_or(inner.root, |p| p.root);
	let (_, name) = instrument(tool);
	let name = tr!(name);
	let fly = doc.create(Tag::Div);
	doc.append(parent, fly);
	ui!(patch doc, fly =>
		<div class="cv-pal-fly cv-pal-opts" role="dialog" aria-label={tr!("chrome.tool_options", name = &name)}>
			<div class="cv-pal-head">{name}</div>
		</div>
	);
	// The pen's types, illustrated, above its sizes (Freeform's top row).
	let mut brushes = Vec::new();
	if tool == Tool::Draw {
		let row = doc.create(Tag::Div);
		doc.append(fly, row);
		ui!(patch doc, row =>
			<div class="cv-pal-brushes" role="radiogroup" aria-label={tr!("chrome.pen_type")}/>
		);
		for &(brush, icon, label) in &BRUSHES {
			let label = tr!(label);
			let b = doc.create(Tag::Button);
			doc.append(row, b);
			ui!(patch doc, b =>
				<button class="cv-pal-brush" role="radio" aria-label={label.clone()}
					title={label}/>
			);
			doc.on_event(b, EventKind::PointerDown, |_, ev| ev.keep_focus());
			doc.on_event(b, EventKind::Click, move |doc, _| {
				if let Some(view) = CanvasView::from_node(doc, cv_root) {
					view.set_style(doc, StyleEdit::Brush(brush));
				}
			});
			IconHandle::mount(icon, doc, b);
			brushes.push((brush, b));
		}
	}
	let mut modes = Vec::new();
	let mode_selector = if tool == Tool::Eraser {
		let seg_root = doc.mount_component::<Segmented<()>>(
			fly,
			Segmented::<()>::default()
				.option("object", tr!("chrome.object"))
				.option("partial", tr!("chrome.partial"))
				.value("object"),
		);
		doc.set_state(seg_root, PaletteOwner(cv_root));
		doc.receive_action::<SegmentedAction>(seg_root, on_erase_mode_action);
		let thumb = doc.children(seg_root)[0];
		let seg = SegmentedHandle { root: seg_root, thumb };
		doc.add_class(seg.root, "cv-seg");
		doc.set_attr(seg.root, "aria-label", tr!("chrome.erase"));
		let buttons = doc.children(seg.root)[1..].to_vec();
		for (node, (mode, label, tip)) in buttons.into_iter().zip([
			(EraseMode::Object, tr!("chrome.object"), tr!("chrome.object_eraser_erases_whole_shapes")),
			(
				EraseMode::Partial,
				tr!("chrome.partial"),
				tr!("chrome.partial_eraser_erases_only_the_ink_under_it"),
			),
		]) {
			doc.add_class(node, "cv-tab");
			doc.set_attr(node, "aria-label", tr!("chrome.eraser_mode", label = label));
			doc.set_attr(node, "title", tip);
			doc.on_event(node, EventKind::PointerDown, |_, ev| ev.keep_focus());
			modes.push((mode, node));
		}
		Some(seg)
	} else {
		None
	};
	let eraser = tool == Tool::Eraser;
	let presets: &[f32] = if eraser { &ERASERS } else { &INKS };
	let edit: fn(f32) -> StyleEdit = if eraser {
		StyleEdit::Eraser
	} else {
		StyleEdit::InkSize
	};
	let (_, buttons) = dots(doc, fly, cv_root, &tr!("chrome.size"), presets, edit);
	let sizes = presets.iter().copied().zip(buttons).collect();
	ToolOptions { root: fly, tool, sizes, modes, mode_selector, brushes }
}

/// Space released on a palette button: kept from the canvas (whose Space
/// is the hand), not prevented, so the button still activates.
fn own_space(doc: &mut Document, ev: &mut Event) {
	if ev.key == Some(Key::Space) && doc.closest(ev.target, "button").is_some() {
		ev.stop();
	}
}

/// Sets custom `color`, remembering it among the recent ones.
fn commit(doc: &mut Document, inner: &Inner, color: Rgba8) {
	{
		let mut guard = inner.state.borrow_mut();
		let st = &mut *guard;
		let local = &mut st.palette;
		local.preview = None;
		local.recent.retain(|&c| c != color);
		local.recent.insert(0, color);
		local.recent.truncate(RECENT);
		if let Some(p) = local.open.as_mut()
			&& let Some((Fly::Colors(c), _)) = p.fly.as_mut()
		{
			fill_recent(doc, inner.root, c, &local.recent);
			p.shown = None;
		}
	}
	pick(doc, inner, Color::Rgba(color));
}

/// Arrow keys, Home and End move focus along the arc; Enter and Space stay
/// with the focused button (not the canvas's keys).
fn arc_key(doc: &mut Document, inner: &Inner, ev: &mut Event) {
	let Some(k) = ev.key else {
		return;
	};
	if matches!(k, Key::Enter | Key::Space) && doc.closest(ev.target, "button").is_some() {
		ev.stop();
		return;
	}
	let items = {
		let st = inner.state.borrow();
		let Some(p) = &st.palette.open else {
			return;
		};
		p.items.clone()
	};
	if !matches!(k, Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End) {
		return;
	}
	// Arrows inside the palette never reach the canvas (they would nudge
	// the selection).
	ev.prevent();
	ev.stop();
	let Some(at) = items.iter().position(|&n| n == ev.target) else {
		return;
	};
	let last = items.len() - 1;
	let to = match k {
		Key::Left | Key::Up => at.saturating_sub(1),
		Key::Right | Key::Down => (at + 1).min(last),
		Key::Home => 0,
		_ => last,
	};
	doc.focus(items[to]);
}

/// What the palette should show.
fn shown(inner: &Inner) -> Option<Shown> {
	let st = inner.state.borrow();
	let p = st.palette.open.as_ref()?;
	let editor = &st.editor;
	let tool = editor.tool();
	let style = editor.style();
	let preview = st.palette.preview.map(Color::Rgba);
	let marking = tool == Tool::Highlight;
	let ink = if marking {
		style.color
	} else {
		preview.unwrap_or(style.color)
	};
	let marker = if marking {
		preview.unwrap_or(style.marker)
	} else {
		style.marker
	};
	let color = if marking { marker } else { ink };
	let knob = st
		.palette
		.field
		.filter(|p| st.palette.preview.is_some() || color == Color::Rgba(hsl(p.x, 1.0, p.y)));
	let fly = p.fly.as_ref().map(|(f, slot)| match f {
		Fly::Colors(_) => (0, tool, *slot),
		Fly::Options(o) => (1, o.tool, *slot),
	});
	Some(Shown {
		tool,
		undo: editor.can(Command::Undo),
		redo: editor.can(Command::Redo),
		ink,
		marker,
		color,
		size: if marking {
			style.highlighter
		} else {
			style.ink
		},
		brush: style.brush,
		eraser: style.eraser,
		erase: style.erase,
		knob,
		fly,
	})
}

/// Brings the open palette up to date with the editor (instrument, tips,
/// ring, undo and redo, the open flyout's marks); cheap while nothing it
/// shows changed.
pub(super) fn sync(doc: &mut Document, inner: &Inner) {
	let Some(now) = shown(inner) else {
		return;
	};
	// The options belong to the instrument they were opened for: choosing
	// another closes them.
	if let Some((1, built, _)) = now.fly
		&& built != now.tool
	{
		close_fly(doc, inner, false);
		return;
	}
	let mut st = inner.state.borrow_mut();
	let Some(p) = st.palette.open.as_mut() else {
		return;
	};
	if p.shown.as_ref() == Some(&now) {
		return;
	}
	p.shown = Some(now.clone());
	let options = matches!(now.fly, Some((1, ..)));
	for &(tool, button, body) in &p.tools {
		let active = tool == now.tool;
		mark(doc, button, active);
		// The active instrument opens its options too.
		if has_options(tool) {
			let expanded = active && options;
			doc.set_attr(button, "aria-expanded", if expanded { "true" } else { "false" });
		}
		// The pens' tips and bands in their ink (`currentColor` in the
		// illustration).
		let ink = match tool {
			Tool::Draw => now.ink,
			Tool::Highlight => now.marker,
			_ => continue,
		};
		doc.style(body).bind(P::Color, InkColor(ink));
	}
	let dim = |doc: &mut Document, node: NodeId, off: bool| {
		doc.toggle_class(node, "dis", off);
		doc.set_attr(node, "aria-disabled", if off { "true" } else { "false" });
	};
	dim(doc, p.undo, !now.undo);
	dim(doc, p.redo, !now.redo);
	dim(doc, p.more, !has_options(now.tool));
	let (_, name) = instrument(now.tool);
	let name = tr!(name);
	let more = if has_options(now.tool) {
		tr!("chrome.tool_options", name = &name)
	} else {
		tr!("chrome.options").into_owned()
	};
	doc.set_attr(p.more, "title", more);
	doc.style(p.dot)
		.bind(P::BackgroundColor, InkColor(now.color));
	let expand = |doc: &mut Document, node: NodeId, on: bool| {
		doc.toggle_class(node, "on", on);
		doc.set_attr(node, "aria-expanded", if on { "true" } else { "false" });
	};
	expand(doc, p.color, matches!(now.fly, Some((0, ..))));
	// "…" lights only when it opened the options (not the instrument's tap).
	expand(doc, p.more, matches!(now.fly, Some((1, _, MORE_SLOT))));
	match p.fly.as_ref().map(|f| &f.0) {
		Some(Fly::Colors(c)) => sync_colors(doc, c, &now),
		Some(Fly::Options(o)) => {
			for &(s, node) in &o.sizes {
				let size = if o.tool == Tool::Eraser {
					now.eraser
				} else {
					now.size
				};
				let on = same(Some(size), s);
				mark(doc, node, on);
			}
			if let Some(selector) = o.mode_selector {
				let value = if now.erase == EraseMode::Partial {
					"partial"
				} else {
					"object"
				};
				selector.set_value(doc, value);
			}
			for &(brush, node) in &o.brushes {
				let on = brush == now.brush;
				mark(doc, node, on);
				doc.set_attr(node, "aria-checked", if on { "true" } else { "false" });
			}
		},
		None => {},
	}
}

/// Marks the colors flyout's swatches, recent chips and knob.
fn sync_colors(doc: &mut Document, c: &Colors, now: &Shown) {
	for (&s, &node) in Swatch::ALL.iter().zip(&c.swatches) {
		c.picker.select(doc, node, now.color == Color::Swatch(s));
	}
	for &(rgb, node) in &c.shown {
		c.picker.select(doc, node, now.color == Color::Rgba(rgb));
	}
	c.picker.set_point(doc, now.knob);
}

/// Rebuilds the colors flyout's recent chips for `recent`, newest first.
fn fill_recent(doc: &mut Document, cv_root: NodeId, c: &mut Colors, recent: &[Rgba8]) {
	for (_, node) in c.shown.drain(..) {
		doc.remove(node);
	}
	for &rgb in recent {
		let color = rgb.rgb();
		let name = tr!("chrome.custom_color", color = color.to_string());
		let node = c.picker.swatch(
			doc,
			c.picker.chips,
			&name,
			Rgba::from(color),
			"cv-sw",
			"cv-chip",
			move |doc| {
				if let Some(inner) = inner_of(doc, cv_root) {
					pick(doc, &inner, Color::Rgba(rgb));
				}
			},
		);
		c.shown.push((rgb, node));
	}
	// Its room is kept while empty, so the flyout never grows over the band.
	c.picker.set_recent_empty(doc, recent.is_empty());
}
