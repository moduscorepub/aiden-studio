//! Where a card sits in its owner's frame: looks read from CSS, framing, sizes,
//! corners, tilts and transforms.

use super::*;

/// A degree custom property of `node`'s computed style (`8deg` or `8`).
pub(super) fn var_deg(ui: &Document, node: NodeId, name: &str) -> Option<f32> {
	let text = ui.node(node).style().computed.var(name)?.trim().to_owned();
	text
		.strip_suffix("deg")
		.unwrap_or(&text)
		.trim()
		.parse()
		.ok()
}

/// A px custom property of `node`'s computed style.
pub(super) fn var_px(ui: &Document, node: NodeId, name: &str) -> Option<f32> {
	let text = ui.node(node).style().computed.var(name)?.trim().to_owned();
	text.strip_suffix("px").unwrap_or(&text).trim().parse().ok()
}

/// The stage's `PiP` lengths.
pub(super) fn looks(app: &Aiden) -> Looks {
	let stage = app.stage.root();
	// The owners' headers follow the font size (stage.css).
	let head =
		var_px(&app.ui, stage, "--pip-head-top").unwrap_or(0.0) * crate::view::zoom::factor(app);
	Looks {
		inset: var_px(&app.ui, stage, "--pip-inset").unwrap_or(12.0),
		head:  head.max(var_px(&app.ui, stage, "--pip-head-min").unwrap_or(0.0)),
		r:     var_px(&app.ui, stage, "--pip-r").unwrap_or(12.0),
		tilt:  (
			var_deg(&app.ui, stage, "--pip-tilt-y").unwrap_or(TILT_Y),
			var_deg(&app.ui, stage, "--pip-tilt-x").unwrap_or(TILT_X),
		),
		lean:  var_deg(&app.ui, stage, "--pip-lean").unwrap_or(LEAN),
	}
}

/// Owner rectangle `o`'s frame on a stage of `size` px (below its header
/// when `head`), or the stage when that leaves no room for a `PiP`.
pub(super) fn framing(o: Rect, size: aiden_math::Size, l: Looks, head: bool) -> Framing {
	let (sw, sh) = (size.w, size.h);
	let top = if head { l.head } else { 0.0 };
	let px = gfx::Rect::new(o.x * sw, o.y * sh + top, o.w * sw, (o.h * sh - top).max(0.0));
	if px.w < MIN_SIZE.w + 2.0 * l.inset || px.h < MIN_SIZE.h + 2.0 * l.inset {
		return Framing {
			px:    gfx::Rect::new(0.0, 0.0, sw, sh),
			fx:    (0.0, 1.0),
			fy:    (0.0, 1.0),
			stage: true,
			tilt:  l.tilt,
			lean:  l.lean,
			r:     l.r,
		};
	}
	Framing {
		px,
		fx: (o.x, o.x + o.w),
		fy: (o.y, o.y + o.h),
		stage: false,
		tilt: l.tilt,
		lean: l.lean,
		r: l.r,
	}
}

/// Whether the frame leaves room for a `PiP` at all.
pub(super) fn roomy(f: &Framing, l: Looks) -> bool {
	f.px.w >= MIN_SIZE.w + 2.0 * l.inset && f.px.h >= MIN_SIZE.h + 2.0 * l.inset
}

/// `size` clamped to a `PiP`'s minimum and to its share of frame `f` in
/// `mode`, keeping an intrinsic aspect when given. Its height then rounds
/// up, so the content is bound by the card's whole-px width.
///
/// The aspect wins over the minimum, down to [`MIN_ASPECT`]: a tall page
/// in a short frame makes a narrow card rather than one with dead space
/// beside its page.
pub(super) fn clamp_size(want: Size, f: &Framing, mode: Mode, aspect: Option<Aspect>) -> Size {
	let share = if mode == Mode::Glance {
		GLANCE_SHARE
	} else {
		MAX_SHARE
	};
	let max = (f.px.size() * share).max(MIN_SIZE);
	let w = want.w.clamp(MIN_SIZE.w, max.w);
	let h = want.h.clamp(MIN_SIZE.h, max.h);
	let Some(a) = aspect.filter(|a| a.ratio > 0.0) else {
		return Size::new(w, h).round();
	};
	let h = a.height(w).clamp(MIN_ASPECT.h, max.h);
	let w = a.width(h).clamp(MIN_ASPECT.w, max.w).round();
	Size::new(w, a.height(w).clamp(MIN_ASPECT.h, max.h).ceil())
}

/// The box of a `w`×`h` card `off` px along its column in `corner` of `f`.
pub(super) fn corner_box(
	f: &Framing,
	corner: Corner,
	size: Size,
	off: f32,
	inset: f32,
) -> gfx::Rect {
	let (w, h) = (size.w, size.h);
	let x = if corner.right() {
		f.px.x + f.px.w - inset - w
	} else {
		f.px.x + inset
	};
	let y = if corner.bottom() {
		f.px.y + f.px.h - inset - h - off
	} else {
		f.px.y + inset + off
	};
	gfx::Rect::new(x, y, w, h)
}

/// The glance tilt of box `b` in frame `f`: (`rotateY`, `rotateX`) degrees,
/// facing the frame's center, from the card's place in it.
pub(super) fn tilt(b: gfx::Rect, f: &Framing) -> (f32, f32) {
	let side = |c: f32, f0: f32, fw: f32, w: f32| {
		let half = ((fw - w) / 2.0).max(1.0);
		((c - (f0 + fw / 2.0)) / half).clamp(-1.0, 1.0)
	};
	let sx = side(b.center().x, f.px.x, f.px.w, b.w);
	let sy = side(b.center().y, f.px.y, f.px.h, b.h);
	// It faces the owner's center like a wraparound side monitor: the outer
	// edges come toward the viewer and the inner ones recede. A right-side
	// card turns its right edge forward (rotateY < 0 in the engine, y
	// down), a bottom card its bottom edge (rotateX > 0).
	(-f.tilt.0 * sx, f.tilt.1 * sy)
}

/// The tilt a card in `mode` rests at.
pub(super) fn rest_tilt(p: &Placed) -> (f32, f32) {
	if p.mode == Mode::Glance {
		tilt(p.bx, &p.frame)
	} else {
		(0.0, 0.0)
	}
}

/// Tilt `t` plus `PiP` `pane`'s lean toward the pointer (deg). The edge under
/// the pointer comes forward, as the glance tilt turns an outer edge: a
/// pointer right of center gives `rotateY < 0`, below it `rotateX > 0`.
pub(super) fn leaned(app: &Aiden, pane: u64, (yaw, pitch): (f32, f32)) -> (f32, f32) {
	app.pip
		.leans
		.iter()
		.find(|l| l.pane == pane)
		.map_or((yaw, pitch), |l| {
			#[expect(clippy::cast_possible_truncation, reason = "a lean in -1..1")]
			let (x, y) = (l.x.x as f32, l.y.x as f32);
			(yaw - l.deg * x, pitch + l.deg * y)
		})
}

/// A deck peek's lift and scale.
pub(super) fn peek_of(deck: Deck, bottom: bool) -> Option<(f32, f32)> {
	match deck {
		Deck::Peek(n) => {
			let i = usize::from(n).clamp(1, 3);
			let dy = PEEK * f32::from(n) * if bottom { -1.0 } else { 1.0 };
			Some((dy, PEEK_SCALES[i - 1]))
		},
		Deck::Whole | Deck::Hidden => None,
	}
}

/// A card's transform: offset (px), deck peek, tilt (empty is `none`).
pub(super) fn transform_of(
	offset: DVec2,
	(yaw, pitch): (f32, f32),
	peek: Option<(f32, f32)>,
) -> Transform {
	let flat = yaw.abs() < 0.01 && pitch.abs() < 0.01;
	if flat && peek.is_none() && offset.x.abs() < 0.005 && offset.y.abs() < 0.005 {
		return Transform::default();
	}
	let translate = Transform::translate(offset.x, offset.y);
	// Keep the lift separate so keyframes pair each translation in order.
	let peek = peek.map(|(lift, scale)| [Transform::translate_y(lift), Transform::scale(scale)]);
	if flat {
		return match peek {
			Some([lift, scale]) => [translate, lift, scale].into(),
			None => translate,
		};
	}
	// Turned about its outer edges, which stay where the flat card has
	// them (its inset from the frame kept, nothing spilling past the
	// owner), while the inner edges recede. Percentages are of the card's
	// own box, from its transform origin: the center, or the edge a deck
	// peek scales from (the inner one).
	let reach = if peek.is_some() { 100.0 } else { 50.0 };
	let side = |a: f32| if a.abs() < 0.01 { 0.0 } else { a.signum() };
	let (px, py) = (-side(yaw) * 50.0, side(pitch) * reach);
	Transform::from_iter(
		std::iter::once(translate)
			.chain(peek.into_iter().flatten())
			.chain([
				Transform::perspective(PERSPECTIVE),
				Transform::translate(Length::Percent(px), Length::Percent(py)),
				Transform::rotate_y(yaw),
				Transform::rotate_x(pitch),
				Transform::translate(Length::Percent(-px), Length::Percent(-py)),
			]),
	)
}

/// `calc(<frac>% ± <px>px)`: stage-relative anchoring.
pub(super) fn anchor(frac: f32, px: f32) -> Length {
	Length::Calc(CssBox::new(Calc::Sum(
		CssBox::new(Calc::Leaf(Length::Percent(frac * 100.0))),
		CssBox::new(Calc::Leaf(Length::Px(px))),
	)))
}

/// Box `b` anchored to its frame's `corner` edges on a stage of `size`, as
/// `left/top/width/height`.
pub(super) fn box_style(
	b: gfx::Rect,
	f: &Framing,
	corner: Corner,
	size: aiden_math::Size,
) -> InlineStyle {
	let fx = if corner.right() { f.fx.1 } else { f.fx.0 };
	let fy = if corner.bottom() { f.fy.1 } else { f.fy.0 };
	InlineStyle::new()
		.with(Property::Left, anchor(fx, b.x - fx * size.w))
		.with(Property::Top, anchor(fy, b.y - fy * size.h))
		.with(Property::Width, b.w.round())
		.with(Property::Height, b.h.round())
}

/// Linear interpolation between rects.
pub(super) fn lerp_rect(a: gfx::Rect, b: gfx::Rect, x: f64) -> gfx::Rect {
	#[expect(clippy::cast_possible_truncation, reason = "CSS px")]
	let l = |p: f32, q: f32| (f64::from(p) + (f64::from(q) - f64::from(p)) * x) as f32;
	gfx::Rect::new(l(a.x, b.x), l(a.y, b.y), l(a.w, b.w), l(a.h, b.h))
}

// ------------------------------------------------------------ planning

/// The tree panes shown in the active tab, as stage fractions.
pub(in crate::view) fn laid_rects(tab: &crate::session::Tab) -> Vec<(u64, Rect)> {
	if tab.zoomed {
		vec![(tab.focused_leaf(), crate::layout::FULL)]
	} else {
		tab.root.layout(crate::layout::FULL).0
	}
}

/// Whether owners show a header the frame starts below (Preferences ›
/// Panes).
pub(super) const fn heads(app: &Aiden, multi: bool) -> bool {
	app.session.settings.pane_headers.shows(multi)
}

/// `PiP` `pane`'s content aspect in `mode`, when its content has one: a
/// browser's page (inside the hairline, under the strip and, focused, the
/// toolbar) or a file's intrinsic size (under the strip).
pub(super) fn aspect(app: &Aiden, pane: u64, mode: Mode) -> Option<Aspect> {
	let z = crate::view::zoom::factor(app);
	if let Some(natural) = natural(app, pane) {
		let bar = if mode == Mode::Glance { 0.0 } else { KIT_BAR };
		return Some(Aspect {
			ratio: natural.w / natural.h,
			pad:   Size::new(2.0 * EDGE, (STRIP + bar).mul_add(z, EDGE)),
		});
	}
	let size = app
		.stage
		.registered::<aiden_editor::FileHandle>(pane)?
		.view(&app.ui)?
		.intrinsic(&app.ui)?;
	(size.h > 0.0).then(|| Aspect { ratio: size.w / size.h, pad: Size::new(0.0, STRIP * z) })
}

/// A browser `PiP`'s page layout size (CSS px) while it glances or is
/// focused: kept from its split size (or [`NATURAL`] when born floating, or
/// what scripts set); the page is scaled to the card. Expanded, the page
/// fills its card instead ([`page_vars`]).
pub(super) fn natural(app: &Aiden, pane: u64) -> Option<Size> {
	app.stage
		.registered::<aiden_kit::browser::Browser>(pane)?;
	Some(
		app.session
			.pip(pane)
			.and_then(|p| p.natural)
			.unwrap_or(NATURAL),
	)
}

/// How `PiP` `pane` is used in this window.
pub(super) fn mode_of(app: &Aiden, pane: u64) -> Mode {
	if app.session.focus_id() != Some(pane) {
		Mode::Glance
	} else if app.pip.expanded == Some(pane) {
		Mode::Expanded
	} else {
		Mode::Focus
	}
}
