//! The cards' motion: aiming and leaning tilts, flights, eases, lifts,
//! arrivals, departures and morphs.

use super::*;

/// The pointer at viewport (`x`, `y`) moves over `PiP` `id` (not held): a calm
/// glance card leans toward it.
pub(super) fn aim(app: &mut Aiden, id: u64, x: f32, y: f32) {
	let Some(p) = app
		.pip
		.laid
		.iter()
		.find(|p| p.pane == id)
		.filter(|p| calm(app, p))
	else {
		return;
	};
	let o = app.ui.rect(app.stage.root()).raw();
	let b = p.bx;
	let along =
		|at: f32, lo: f32, len: f32| ((at - lo - len / 2.0) / (len / 2.0).max(1.0)).clamp(-1.0, 1.0);
	let to = Vec2::new(along(x - o.x, b.x, b.w), along(y - o.y, b.y, b.h));
	let (deg, now) = (p.frame.lean, app.ui.now);
	match app.pip.leans.iter_mut().find(|l| l.pane == id) {
		Some(l) => {
			l.to = to;
			l.deg = deg;
		},
		None => app.pip.leans.push(Lean {
			pane: id,
			to,
			x: Spring::default(),
			y: Spring::default(),
			deg,
			last: now,
		}),
	}
}

/// The pointer left (or pressed) `PiP` `id`: its lean eases back.
pub(super) fn unaim(app: &mut Aiden, id: u64) {
	if let Some(l) = app.pip.leans.iter_mut().find(|l| l.pane == id) {
		l.to = Vec2::ZERO;
	}
}

/// Steps the leans one frame and shows them, on the card's resting
/// transform or, while it is dragged, on the drag's. Drops those back at
/// rest and those of cards no longer laid out. True while one still moves.
pub(super) fn step_leans(app: &mut Aiden) -> bool {
	if app.pip.leans.is_empty() {
		return false;
	}
	let now = app.ui.now;
	let spring = lean_spring();
	let mut moving = false;
	let mut i = 0;
	let calm_laid: HashMap<u64, usize> = app
		.pip
		.laid
		.iter()
		.enumerate()
		.filter(|(_, p)| calm(app, p))
		.map(|(i, p)| (p.pane, i))
		.collect();
	while let Some(l) = app.pip.leans.get_mut(i) {
		let dt = ((now - l.last) / 1000.0).clamp(0.0, 0.05);
		l.last = now;
		let (tx, ty) = (f64::from(l.to.x), f64::from(l.to.y));
		l.x.step(tx, spring.k, spring.c, dt);
		l.y.step(ty, spring.k, spring.c, dt);
		let near = |s: Spring, t: f64| (s.x - t).abs() < 1e-3 && s.v.abs() < 1e-2;
		let settled = near(l.x, tx) && near(l.y, ty);
		if settled {
			(l.x, l.y) = (Spring::at(tx), Spring::at(ty));
		}
		let (pane, home) = (l.pane, l.to == Vec2::ZERO);
		#[expect(clippy::cast_possible_truncation, reason = "a lean in -1..1")]
		let (lx, ly) = if settled && home {
			(0.0_f32, 0.0_f32)
		} else {
			(l.x.x as f32, l.y.x as f32)
		};
		let deg = l.deg;
		moving |= !settled;
		let drag = app
			.pip
			.drag
			.as_ref()
			.filter(|d| d.pane == pane && d.lifted)
			.map(|d| (d.root, d.offset, d.tilt));
		let placed = calm_laid.get(&pane).map(|&idx| app.pip.laid[idx].clone());
		if (settled && home) || (drag.is_none() && placed.is_none()) {
			app.pip.leans.swap_remove(i);
		} else {
			i += 1;
		}
		if let Some((root, offset, mut tilt)) = drag {
			tilt.0 -= deg * lx;
			tilt.1 += deg * ly;
			if let Some(d) = app.pip.drag.as_mut() {
				d.transform = transform_of(offset, tilt, None);
				let t = d.transform.clone();
				app.ui.style(root).set(Property::Transform, t);
			}
		} else if let Some(p) = placed
			&& let Some(root) = app.stage.pane_root(pane)
		{
			let mut tilt = rest_tilt(&p);
			tilt.0 -= deg * lx;
			tilt.1 += deg * ly;
			rest_with(app, root, &p, tilt);
		}
	}
	moving
}

/// Carries card `p` from where it showed (`from`, stage px) into its box on
/// `spring` with initial velocity `v` (px/s), tilting as it goes.
pub(super) fn fly(
	app: &mut Aiden,
	root: NodeId,
	p: &Placed,
	from: gfx::Rect,
	v: DVec2,
	spring: SpringParams,
) {
	catch(app, p.pane);
	rest(app, root, p);
	let x0 = (from.origin() - p.bx.origin()).as_dvec2();
	// Nothing to travel: it rests now (and settles).
	if x0.x.abs() < 0.5 && x0.y.abs() < 0.5 && v.x.abs() < 1.0 && v.y.abs() < 1.0 {
		lift(app, root, p.pane, 0.0);
		return;
	}
	let (bx, frame, mode, peek) = (p.bx, p.frame, p.mode, peek_of(p.deck, p.corner.bottom()));
	let (keys, ms) = fling::spring_frames_from(spring, x0, v, HZ, |offset| {
		let at = bx + offset.as_vec2();
		let t = if mode == Mode::Glance {
			tilt(at, &frame)
		} else {
			(0.0, 0.0)
		};
		Keyframe::new().set(Property::Transform, transform_of(offset, t, peek))
	});
	let anim = app
		.ui
		.animate(root, keys, timing(ms, TimingFunction::Linear, Fill::Backwards));
	lift(app, root, p.pane, ms);
	app.pip.flights.push(Flight {
		pane: p.pane,
		anim,
		t0: app.ui.now,
		x0,
		v0: v,
		spring: Some(spring),
		ms,
		end: DVec2::ZERO,
	});
}

/// Carries card `p` from `from` into its box on the stage motion's own
/// timing (`ms` on `--out`), as its owner moves.
pub(super) fn ease(app: &mut Aiden, root: NodeId, p: &Placed, from: gfx::Rect, ms: f64) {
	catch(app, p.pane);
	rest(app, root, p);
	let x0 = (from.origin() - p.bx.origin()).as_dvec2();
	if x0.x.abs() < 0.5 && x0.y.abs() < 0.5 {
		return;
	}
	let t0 = if p.mode == Mode::Glance {
		tilt(from, &p.frame)
	} else {
		(0.0, 0.0)
	};
	let peek = peek_of(p.deck, p.corner.bottom());
	let keys = vec![
		Keyframe::new().set(Property::Transform, transform_of(x0, t0, peek)),
		Keyframe::new().set(Property::Transform, transform_of(DVec2::ZERO, rest_tilt(p), peek)),
	];
	let anim = app
		.ui
		.animate(root, keys, timing(ms, aiden_kit::motion::OUT, Fill::Backwards));
	lift(app, root, p.pane, ms);
	app.pip.flights.push(Flight {
		pane: p.pane,
		anim,
		t0: app.ui.now,
		x0,
		v0: DVec2::ZERO,
		spring: None,
		ms,
		end: DVec2::ZERO,
	});
}

/// Marks `root` moving and layered (its raster cached while it travels) for
/// `ms`, then settles it.
pub(super) fn lift(app: &mut Aiden, root: NodeId, pane: u64, ms: f64) {
	app.ui.add_class(root, "pip-lift");
	app.ui.add_class(root, "pip-moving");
	app.ui.after_for(root, ms, move |doc| {
		super::super::defer(doc, move |app| settle(app, root, pane));
	});
}

/// [`lift`] until morph `anim` finishes (its start waits for the frame that
/// lays the card out, so its end is not known up front).
pub(super) fn lift_until(app: &mut Aiden, root: NodeId, pane: u64, anim: AnimId) {
	app.ui.add_class(root, "pip-lift");
	app.ui.add_class(root, "pip-moving");
	app.ui.on_finish(anim, move |doc| {
		super::super::defer(doc, move |app| settle(app, root, pane));
	});
}

/// A lifted card's motion ended: unless another flight or the pointer
/// carries it, it stops moving, and stays layered a moment longer.
pub(super) fn settle(app: &mut Aiden, root: NodeId, pane: u64) {
	let flying = app
		.pip
		.flights
		.iter()
		.any(|f| f.pane == pane && app.ui.now < f.t0 + f.ms - 1.0);
	let held = app.pip.drag.as_ref().is_some_and(|d| d.pane == pane);
	if !app.ui.contains(root) || flying || held {
		return;
	}
	app.ui.remove_class(root, "pip-moving");
	app.ui.after_for(root, LIFT_LINGER_MS, move |doc| {
		if !doc.has_class(root, "pip-moving") {
			doc.remove_class(root, "pip-lift");
		}
	});
}

/// A card coming into sight: from its stash tab, out of a split (pop out),
/// or faded in (new, or its owner shown again).
pub(super) fn arrive(app: &mut Aiden, root: NodeId, p: &Placed) {
	if app.pip.unstash == Some(p.pane) {
		let off = off_edge(p, p.corner.side());
		fly(app, root, p, off, DVec2::ZERO, landing());
		return;
	}
	if let Some(&(_, r)) = app.pip.popped.iter().find(|(id, _)| *id == p.pane) {
		pop_out(app, root, p, r);
		return;
	}
	rest(app, root, p);
	let keys = vec![
		Keyframe::new()
			.set(Property::Opacity, 0.0_f32)
			.set(Property::Scale, Transform::scale(0.96)),
		Keyframe::new()
			.set(Property::Opacity, 1.0_f32)
			.set(Property::Scale, Transform::scale(1.0)),
	];
	// Its first frame lays out the new card: the fade starts after it.
	let anim =
		app.ui
			.animate(root, keys, timing(FADE_MS * 2.0, aiden_kit::motion::OUT, Fill::Backwards));
	app.ui.anim_defer_start(anim);
}

/// The rect card `p` slides to when stashed against `side`: just past its
/// frame's edge.
pub(super) fn off_edge(p: &Placed, side: Side) -> gfx::Rect {
	let x = match side {
		Side::Left => p.frame.px.x - p.bx.w - 8.0,
		Side::Right => p.frame.px.x + p.frame.px.w + 8.0,
	};
	gfx::Rect::new(x, p.bx.y, p.bx.w, p.bx.h)
}

/// A card leaving sight: stashed (slides past its frame's edge), or its
/// owner hidden (fades); it stays drawn at its box until the motion ends.
pub(super) fn leave(app: &mut Aiden, b: &Placed, tabs: &[Stashed]) {
	let Some(root) = app.stage.pane_root(b.pane) else {
		return;
	};
	let stashed = tabs.iter().find(|t| t.pane == b.pane).map(|t| t.side);
	let from = app
		.pip
		.landing
		.filter(|l| l.pane == b.pane)
		.map_or_else(|| visual(app, b), |l| l.from);
	let v = app
		.pip
		.landing
		.filter(|l| l.pane == b.pane)
		.map_or_default(|l| l.v);
	app.pip.landing = None;
	catch(app, b.pane);
	let (anim, ms) = if let Some(side) = stashed {
		let to = off_edge(b, side);
		let end = (to.origin() - b.bx.origin()).as_dvec2();
		let x0 = (from.origin() - b.bx.origin()).as_dvec2();
		let spring = landing();
		let rel = x0 - end;
		let (bx, frame) = (b.bx, b.frame);
		let (keys, ms) = fling::spring_frames_from(spring, rel, v, HZ, |offset| {
			let offset = offset + end;
			let at = bx + offset.as_vec2();
			Keyframe::new().set(Property::Transform, transform_of(offset, tilt(at, &frame), None))
		});
		(
			app.ui
				.animate(root, keys, timing(ms, TimingFunction::Linear, Fill::Forwards)),
			ms,
		)
	} else {
		let keys = vec![
			Keyframe::new().set(Property::Opacity, 1.0_f32),
			Keyframe::new().set(Property::Opacity, 0.0_f32),
		];
		(
			app.ui
				.animate(root, keys, timing(FADE_MS, TimingFunction::Linear, Fill::Forwards)),
			FADE_MS,
		)
	};
	let pane = b.pane;
	app.ui.after_for(root, ms, move |doc| {
		super::super::defer(doc, move |app| {
			if let Some(at) = app.pip.exits.iter().position(|e| e.pane == pane) {
				let exit = app.pip.exits.remove(at);
				app.ui.anim_cancel(exit.anim);
			}
			app.render();
		});
	});
	app.pip.exits.push(Exit { pane: b.pane, anim });
}

/// A glance ↔ focus ↔ expanded change: the box is laid out at the larger
/// size and shown as a rectangle growing from (or shrinking to) the
/// anchored corner, the tilt easing with it. A terminal reflows once, in
/// the frame before the motion starts (a deferred start: the time that
/// frame takes never shows as a jump).
pub(super) fn morph_size(app: &mut Aiden, root: NodeId, b: &Placed, p: &Placed) {
	catch(app, p.pane);
	if let Some(at) = app.pip.morphs.iter().position(|m| m.pane == p.pane) {
		let m = app.pip.morphs.remove(at);
		app.ui.anim_cancel(m.anim);
	}
	rest(app, root, p);
	let grows = p.bx.w >= b.bx.w && p.bx.h >= b.bx.h;
	let layout = if grows { p.bx } else { b.bx };
	let pin = (
		if p.corner.right() {
			Pin::End
		} else {
			Pin::Start
		},
		if p.corner.bottom() {
			Pin::End
		} else {
			Pin::Start
		},
	);
	let (t_from, t_to) = (rest_tilt(b), rest_tilt(p));
	let radius = var_px(&app.ui, app.stage.root(), "--pip-r").unwrap_or(12.0);
	let (from, to) = (b.bx, p.bx);
	let spring = STACK;
	let (keys, ms) = aiden_kit::motion::spring_frames(spring.k, spring.c, |x, _, _| {
		let v = lerp_rect(from, to, x);
		let (offset, aiden_math::DInsets { top, right, bottom, left }) =
			reveal_geometry(layout, v, pin);
		#[expect(clippy::cast_possible_truncation, reason = "degrees")]
		let t =
			(t_from.0 + (t_to.0 - t_from.0) * x as f32, t_from.1 + (t_to.1 - t_from.1) * x as f32);
		Keyframe::new()
			.set(Property::Transform, transform_of(offset, t, None))
			.set(Property::ClipPath, inset(top, right, bottom, left, f64::from(radius)))
	});
	let anim = app
		.ui
		.animate(root, keys, timing(ms, TimingFunction::Linear, Fill::Backwards));
	app.ui.anim_defer_start(anim);
	if !grows {
		// Held at its old size until it lands, then laid out once smaller.
		write_held(app, root, p, layout);
	}
	freeze(app, p.pane, true);
	let pane = p.pane;
	app.ui.on_finish(anim, move |doc| {
		super::super::defer(doc, move |app| {
			if let Some(at) = app.pip.morphs.iter().position(|m| m.anim == anim) {
				app.pip.morphs.remove(at);
			} else {
				return;
			}
			freeze(app, pane, false);
			// A shrink lays the card out at its new size now.
			if !grows {
				app.render();
			}
		});
	});
	lift_until(app, root, pane, anim);
	app.pip
		.morphs
		.push(Morph { pane, hold: (!grows).then_some(layout), anim });
}

/// Writes card `p`'s box held at `hold` (a shrink showing).
pub(super) fn write_held(app: &mut Aiden, root: NodeId, p: &Placed, hold: gfx::Rect) {
	let s = box_style(hold, &p.frame, p.corner, app.pip.stage).with(Property::ZIndex, p.z);
	let s = page_vars(app, s, hold, p);
	app.ui.set_style(root, s.clone());
	if let Some(entry) = app.pip.styles.iter_mut().find(|(id, ..)| *id == p.pane) {
		entry.1 = s;
		entry.2 = None;
	}
	rest(app, root, p);
}

/// Pop out: the pane keeps its split box and scales down into its corner,
/// cropped to the `PiP`'s aspect, then lays out once at `PiP` size.
pub(super) fn pop_out(app: &mut Aiden, root: NodeId, p: &Placed, r: Rect) {
	let (sw, sh) = (app.pip.stage.w, app.pip.stage.h);
	let from = gfx::Rect::new(r.x * sw, r.y * sh, r.w * sw, r.h * sh);
	if from.w <= 0.0 || from.h <= 0.0 {
		rest(app, root, p);
		return;
	}
	let to = p.bx;
	let s = (to.w / from.w).min(to.h / from.h);
	let (cw, ch) = (to.w / s, to.h / s);
	let radius = var_px(&app.ui, app.stage.root(), "--pip-r").unwrap_or(12.0);
	write_held(app, root, p, from);
	app.ui.style(root).set(
		Property::TransformOrigin,
		Value::Position(Position { x: Length::ZERO, y: Length::ZERO }),
	);
	let spring = STACK;
	let (keys, ms) = aiden_kit::motion::spring_frames(spring.k, spring.c, |x, _, _| {
		let q = x as f32;
		let scale = 1.0 + (s - 1.0) * q;
		let d = (to.origin() - from.origin()) * q;
		let crop = (from.size() - Size::new(cw, ch)) * q;
		Keyframe::new()
			.set(Property::Transform, [Transform::translate(d.x, d.y), Transform::scale(scale)])
			.set(
				Property::ClipPath,
				inset(
					0.0,
					f64::from(crop.w),
					f64::from(crop.h),
					0.0,
					f64::from(radius * q / scale.max(0.01)),
				),
			)
	});
	let anim = app
		.ui
		.animate(root, keys, timing(ms, TimingFunction::Linear, Fill::Forwards));
	app.ui.anim_defer_start(anim);
	freeze(app, p.pane, true);
	let pane = p.pane;
	app.ui.on_finish(anim, move |doc| {
		super::super::defer(doc, move |app| {
			if let Some(at) = app
				.pip
				.morphs
				.iter()
				.position(|m| m.pane == pane && m.anim == anim)
			{
				app.pip.morphs.remove(at);
				app.ui.anim_cancel(anim);
			} else {
				return;
			}
			if let Some(root) = app.stage.pane_root(pane) {
				app.ui
					.style(root)
					.set(Property::TransformOrigin, Value::Position(Position::center()));
				// Laid out at PiP size now: the tilt comes in from flat.
				if let Some(p) = app.pip.laid.iter().find(|p| p.pane == pane).cloned() {
					tilt_in(app, root, &p);
				}
			}
			freeze(app, pane, false);
			app.render();
		});
	});
	lift_until(app, root, pane, anim);
	app.pip.morphs.push(Morph { pane, hold: Some(from), anim });
}

/// Eases card `p`'s tilt in from flat (after a morph that showed it flat).
pub(super) fn tilt_in(app: &mut Aiden, root: NodeId, p: &Placed) {
	rest(app, root, p);
	if p.mode != Mode::Glance {
		return;
	}
	let keys = vec![
		Keyframe::new().set(Property::Transform, Transform::default()),
		Keyframe::new().set(Property::Transform, transform_of(DVec2::ZERO, rest_tilt(p), None)),
	];
	// It comes with the relayout at the card's new size.
	let anim = app
		.ui
		.animate(root, keys, timing(220.0, aiden_kit::motion::OUT, Fill::Backwards));
	app.ui.anim_defer_start(anim);
}

/// Dock: the pane, now a split pane laid out at its split size at once, is
/// shown scaled down into where it floated and grows into its split
/// rectangle, cropped to the card's aspect from its top left (where its
/// content starts), its corners squaring as it lands. What docks is the
/// pane's own content all the way: never an empty box.
pub(super) fn dock_reveal(app: &mut Aiden, b: &Placed) {
	let Some(root) = app.stage.pane_root(b.pane) else {
		return;
	};
	let from = visual(app, b);
	catch(app, b.pane);
	unfloat(app, root, b.pane);
	let Some(tab) = app.session.tab() else {
		return;
	};
	let (sw, sh) = (app.pip.stage.w, app.pip.stage.h);
	let Some(&(_, r)) = laid_rects(tab).iter().find(|(id, _)| *id == b.pane) else {
		return;
	};
	let to = gfx::Rect::new(r.x * sw, r.y * sh, r.w * sw, r.h * sh);
	if to.w <= 0.0 || to.h <= 0.0 {
		return;
	}
	let radius = var_px(&app.ui, app.stage.root(), "--pip-r").unwrap_or(12.0);
	app.ui.style(root).set(
		Property::TransformOrigin,
		Value::Position(Position { x: Length::ZERO, y: Length::ZERO }),
	);
	let (keys, ms) = aiden_kit::motion::spring_frames(STACK.k, STACK.c, |x, _, _| {
		let v = lerp_rect(from, to, x);
		// Scaled to cover the card, the rest cropped off its right and
		// bottom (in the pane's own, unscaled px).
		let scale = (v.w / to.w).max(v.h / to.h).max(0.01);
		let crop = Size::new((to.w - v.w / scale).max(0.0), (to.h - v.h / scale).max(0.0));
		let d = v.origin() - to.origin();
		#[expect(clippy::cast_possible_truncation, reason = "a fraction")]
		let k = (1.0 - x) as f32;
		Keyframe::new()
			.set(Property::Transform, [Transform::translate(d.x, d.y), Transform::scale(scale)])
			.set(
				Property::ClipPath,
				inset(0.0, f64::from(crop.w), f64::from(crop.h), 0.0, f64::from(radius * k / scale)),
			)
	});
	let anim = app
		.ui
		.animate(root, keys, timing(ms, TimingFunction::Linear, Fill::Backwards));
	app.ui.anim_defer_start(anim);
	freeze(app, b.pane, true);
	let pane = b.pane;
	app.ui.on_finish(anim, move |doc| {
		super::super::defer(doc, move |app| {
			if let Some(root) = app.stage.pane_root(pane) {
				app.ui
					.style(root)
					.set(Property::TransformOrigin, Value::Position(Position::center()));
			}
			freeze(app, pane, false);
			app.render();
		});
	});
}

/// Shows (`on`) a still of `PiP` `pane`'s page in place of its native web
/// view while a morph scales or crops it; back to the live page after.
pub(super) fn freeze(app: &mut Aiden, pane: u64, on: bool) {
	let Aiden { ui, stage, .. } = app;
	if let Some(&web) = stage.registered::<aiden_kit::browser::Browser>(pane) {
		web.with(ui, |ui, view| {
			if on {
				view.freeze(ui);
			} else {
				view.thaw(ui);
			}
		});
	}
}
