//! Pointer and keys on a card: press, drag, dock bands, release, hover, and
//! dodging the caret while typing.

use aiden_i18n::tr;

use super::*;

/// A press on `PiP` `id` (`head`: on its head strip): a glance card lifts
/// from anywhere, a focused one only by its strip; the secondary button
/// opens its menu.
pub fn press(app: &mut Aiden, id: u64, ev: &mut Event, head: bool) {
	// Summoned over another tab, it floats nowhere here.
	if !app.session.is_pip(id) || app.session.is_summoned(id) {
		return;
	}
	// A guest is an agent's page shown away from its tab: a click goes there.
	if let Some(owner) = app.pip.guest(id) {
		ev.stop();
		if ev.button == PointerButton::Primary {
			app.session.focus(owner);
			app.render();
		}
		return;
	}
	let mode = mode_of(app, id);
	if mode != Mode::Glance && !head {
		return;
	}
	let secondary =
		ev.button == PointerButton::Secondary || (cfg!(target_os = "macos") && ev.mods.secondary);
	ev.stop();
	if secondary {
		ev.prevent();
		pip_menu(app, id, None, ev.x, ev.y);
		return;
	}
	if ev.button != PointerButton::Primary {
		return;
	}
	let Some(root) = app.stage.pane_root(id) else {
		return;
	};
	let Some(placed) = app.pip.laid.iter().find(|p| p.pane == id).cloned() else {
		return;
	};
	// A card peeking out of a deck fans the deck instead.
	if matches!(placed.deck, Deck::Peek(_)) {
		fan(app, placed.owner, placed.corner);
		return;
	}
	let base = placed.bx;
	// The hand carries the card's lean into the drag, where it eases back.
	let lean = app
		.pip
		.leans
		.iter()
		.position(|l| l.pane == id)
		.map(|i| app.pip.leans.swap_remove(i));
	let caught = catch(app, id);
	if let Some(l) = lean {
		app.pip.leans.push(Lean { to: Vec2::ZERO, ..l });
	}
	let (grabbed, v) = caught.unwrap_or_default();
	let mut tracker = VelocityTracker::default();
	tracker.seed(v);
	tracker.add(ev.time, f64::from(ev.x), f64::from(ev.y));
	let o = app.ui.rect(app.stage.root()).raw();
	app.pip.drag = Some(Drag {
		pane: id,
		root,
		start: Vec2::new(ev.x, ev.y),
		origin: o.origin(),
		base,
		grabbed,
		offset: grabbed,
		lifted: caught.is_some(),
		tracker,
		under: None,
		band: None,
		armed: None,
		mode,
		tilt: (0.0, 0.0),
		transform: Transform::default(),
	});
	// Layered before it moves, so the first move composites a cached raster.
	app.ui.add_class(root, "pip-lift");
	app.ui.set_pointer_capture(root);
	if caught.is_some() {
		lifted(app, root);
		follow(app, ev.x, ev.y, ev.mods.shift);
	}
}

/// The card leaves its place: moving, deeper shadow, grabbing cursor, top
/// of the z-order.
pub(super) fn lifted(app: &mut Aiden, root: NodeId) {
	app.ui.add_class(root, "pip-moving");
	app.ui.add_class(root, "pip-dragging");
	app.ui.style(root).set(Property::ZIndex, 27);
	// The drag writes its own z-index and transform: the landing rewrites
	// both, even when it rests where it was.
	let pane = app.pip.drag.as_ref().map(|d| d.pane);
	if let Some(entry) = app.pip.styles.iter_mut().find(|(id, ..)| Some(*id) == pane) {
		entry.1 = InlineStyle::new();
		entry.2 = None;
	}
	app.pip.fan = None;
	app.ui.toggle_class(app.pip.guides, "on", true);
}

/// The pointer moves over `PiP` `id` (captured while dragging).
pub(super) fn drag_move(app: &mut Aiden, id: u64, ev: &mut Event) {
	let _span = tracing::trace_span!("pip_drag", id).entered();
	let Some(d) = app.pip.drag.as_mut().filter(|d| d.pane == id) else {
		aim(app, id, ev.x, ev.y);
		return;
	};
	d.tracker.add(ev.time, f64::from(ev.x), f64::from(ev.y));
	if !d.lifted {
		if (Vec2::new(ev.x, ev.y) - d.start).length() < THRESHOLD {
			return;
		}
		d.lifted = true;
		let root = d.root;
		lifted(app, root);
	}
	ev.stop();
	follow(app, ev.x, ev.y, ev.mods.shift);
}

/// Moves the dragged card to the pointer at (`x`, `y`): 1:1, rubber-banded
/// past the stage, its tilt read off its place; updates the guides and the
/// dock band.
pub(super) fn follow(app: &mut Aiden, x: f32, y: f32, shift: bool) {
	let size = app.pip.stage;
	let now = app.ui.now;
	let Some(d) = app.pip.drag.as_ref() else {
		return;
	};
	let (pane, root, base, mode) = (d.pane, d.root, d.base, d.mode);
	let raw = d.grabbed + (Vec2::new(x, y) - d.start).as_dvec2();
	// Rubber band past the stage's edges.
	let band = |pos: f64, len: f64, lo: f64, hi: f64| -> f64 {
		if pos < lo {
			lo - fling::rubber_band(lo - pos, len)
		} else if pos + len > hi {
			hi - len + fling::rubber_band(pos + len - hi, len)
		} else {
			pos
		}
	};
	let (bx, by) = (f64::from(base.x), f64::from(base.y));
	let (bw, bh) = (f64::from(base.w), f64::from(base.h));
	let nx = band(bx + raw.x, bw, 0.0, f64::from(size.w));
	let ny = band(by + raw.y, bh, 0.0, f64::from(size.h));
	let offset = DVec2::new(nx - bx, ny - by);
	#[expect(clippy::cast_possible_truncation, reason = "CSS px")]
	let at = gfx::Rect::new(nx as f32, ny as f32, base.w, base.h);
	let local = Vec2::new(x, y) - d.origin;
	let under = frame_under(app, pane, local);
	let t = match (mode, under) {
		(Mode::Glance, Some((_, f))) => tilt(at, &f),
		_ => (0.0, 0.0),
	};
	let shown = leaned(app, pane, t);
	let Some(d) = app.pip.drag.as_mut() else {
		return;
	};
	d.tilt = t;
	d.transform = transform_of(offset, shown, None);
	let t = d.transform.clone();
	app.ui.style(root).set(Property::Transform, t);
	// The card's cached rest transform no longer shows: the landing writes it.
	if let Some(entry) = app.pip.styles.iter_mut().find(|(id, ..)| *id == pane) {
		entry.2 = None;
	}
	let v = d.tracker.velocity(now);
	// The corner the throw would take, previewed by the guides.
	let target = under.map(|(_, f)| thrown_corner(&f, at, v));
	let changed_frame = app
		.pip
		.drag
		.as_ref()
		.is_some_and(|d| d.under.map(|u| u.1) != under.map(|u| u.1));
	if let Some(d) = app.pip.drag.as_mut() {
		d.offset = offset;
		d.under = under;
	}
	let inset = looks(app).inset;
	let guide = under.map(|(_, f)| f.px.inset(&aiden_math::Insets::splat(inset)));
	if changed_frame && let Some(r) = guide {
		app.ui.set_style(
			app.pip.guides,
			InlineStyle::new()
				.with(Property::Left, r.x)
				.with(Property::Top, r.y)
				.with(Property::Width, r.w)
				.with(Property::Height, r.h),
		);
	}
	// One accent bracket turns and slides between corners by transform:
	// one restyle and no layout when the target changes, nothing otherwise.
	if changed_frame || app.pip.hot_corner != target {
		app.pip.hot_corner = target;
		let style = match (target, guide) {
			(Some(c), Some(r)) => {
				let x = if c.right() { r.w - BRACKET } else { 0.0 };
				let y = if c.bottom() { r.h - BRACKET } else { 0.0 };
				let turn = match c {
					Corner::TopLeft => 0.0,
					Corner::TopRight => 90.0,
					Corner::BottomRight => 180.0,
					Corner::BottomLeft => 270.0,
				};
				InlineStyle::new()
					.with(Property::Opacity, 1.0)
					.with(Property::Transform, [Transform::translate(x, y), Transform::rotate(turn)])
			},
			_ => InlineStyle::new().with(Property::Opacity, 0.0),
		};
		app.ui.set_style(app.pip.hot, style);
	}
	dock_band(app, local, v, shift, now);
}

/// The frame a card dragged by the pointer at `local` (stage px) would land
/// in: the tree pane under it, else its owner's.
pub(super) fn frame_under(app: &Aiden, pane: u64, local: Vec2) -> Option<(u64, Framing)> {
	let tab = app.session.tab()?;
	let rects = laid_rects(tab);
	let size = app.pip.stage;
	let l = looks(app);
	let head = heads(app, rects.len() > 1);
	let local = local / Vec2::from(size).max(Vec2::ONE);
	let owner = tab.pip(pane)?.owner;
	let hit = rects
		.iter()
		.find(|(_, r)| r.contains(local))
		.or_else(|| rects.iter().find(|(id, _)| *id == owner))?;
	Some((hit.0, framing(hit.1, size, l, head)))
}

/// The corner of frame `f` a card at `at` thrown at `v` (px/s) goes to:
/// the quadrant of `f` its center coasts into ([`fling::project`]). The
/// corner boxes are symmetric about the frame's center, so this is also
/// the nearest one, without depending on the card's size.
pub(super) fn thrown_corner(f: &Framing, at: gfx::Rect, v: DVec2) -> Corner {
	let px = fling::project(f64::from(at.center().x), v.x);
	let py = fling::project(f64::from(at.center().y), v.y);
	Corner::of(px > f64::from(f.px.center().x), py > f64::from(f.px.center().y))
}

/// Tracks the dock band under the pointer (`local`, stage px): resting in
/// the owner's band (with ⇧: any pane's, at once) arms docking there.
pub(super) fn dock_band(app: &mut Aiden, local: Vec2, v: DVec2, shift: bool, now: f64) {
	let Some(d) = app.pip.drag.as_ref() else {
		return;
	};
	let (pane, root) = (d.pane, d.root);
	let Some(tab) = app.session.tab() else {
		return;
	};
	let Some(owner) = tab.pip(pane).map(|p| p.owner) else {
		return;
	};
	let size = app.pip.stage;
	let rects = laid_rects(tab);
	let hit = rects
		.iter()
		.filter(|(id, _)| shift || *id == owner)
		.find_map(|&(id, r)| {
			let px = gfx::Rect::new(r.x * size.w, r.y * size.h, r.w * size.w, r.h * size.h);
			let (x, y) = (local.x, local.y);
			let mid_y = y >= px.y + px.h * 0.2 && y <= px.y + px.h * 0.8;
			let mid_x = x >= px.x + px.w * 0.2 && x <= px.x + px.w * 0.8;
			let inside = x >= px.x && x <= px.x + px.w && y >= px.y && y <= px.y + px.h;
			if !inside {
				return None;
			}
			let dir = if mid_y && x - px.x < BAND {
				Dir::Left
			} else if mid_y && px.x + px.w - x < BAND {
				Dir::Right
			} else if mid_x && y - px.y < BAND {
				Dir::Up
			} else if mid_x && px.y + px.h - y < BAND {
				Dir::Down
			} else {
				return None;
			};
			Some((id, dir, px))
		});
	let speed = v.length();
	let (base_w, base_h) = (d.base.w, d.base.h);
	let band = d.band;
	let armed_now = if let Some((id, dir, px)) = hit {
		let since = match band {
			Some((b, bd, t)) if b == id && bd == dir => t,
			_ => now,
		};
		if let Some(d) = app.pip.drag.as_mut() {
			d.band = Some((id, dir, since));
		}
		let rested = speed < DWELL_SPEED && now - since >= DWELL_MS;
		(shift || rested).then(|| {
			let share = match dir {
				Dir::Left | Dir::Right => (base_w / px.w).clamp(0.25, 0.5),
				Dir::Up | Dir::Down => (base_h / px.h).clamp(0.25, 0.5),
			};
			(id, dir, share)
		})
	} else {
		if let Some(d) = app.pip.drag.as_mut() {
			d.band = None;
		}
		None
	};
	// Resting without moving still arms: look again once the dwell is up.
	if hit.is_some() && armed_now.is_none() && band.is_none() {
		let at = local;
		app.ui.debounce(root, DWELL_MS + 8.0, move |doc| {
			super::super::defer(doc, move |app| {
				if app
					.pip
					.drag
					.as_ref()
					.is_some_and(|d| d.lifted && d.armed.is_none())
				{
					let now = app.ui.now;
					let v = app
						.pip
						.drag
						.as_ref()
						.map_or_default(|d| d.tracker.velocity(now));
					dock_band(app, at, v, false, now);
				}
			});
		});
	}
	set_armed(app, armed_now);
}

/// Arms (or disarms) docking: the `.tn-drop` preview fills the part the
/// docked block takes, and the card shrinks toward it.
pub(super) fn set_armed(app: &mut Aiden, armed: Option<(u64, Dir, f32)>) {
	let Some(d) = app.pip.drag.as_mut() else {
		return;
	};
	if d.armed == armed {
		return;
	}
	d.armed = armed;
	let root = d.root;
	app.ui.toggle_class(root, "pip-armed", armed.is_some());
	let zone = armed.and_then(|(id, dir, share)| {
		let tab = app.session.tab()?;
		let r = laid_rects(tab).into_iter().find(|(p, _)| *p == id)?.1;
		let z = match dir {
			Dir::Left => Rect { w: r.w * share, ..r },
			Dir::Right => Rect { x: r.x + r.w * (1.0 - share), w: r.w * share, ..r },
			Dir::Up => Rect { h: r.h * share, ..r },
			Dir::Down => Rect { y: r.y + r.h * (1.0 - share), h: r.h * share, ..r },
		};
		let label = match dir {
			Dir::Left => tr!("blocks.pip.dock_left"),
			Dir::Right => tr!("blocks.pip.dock_right"),
			Dir::Up => tr!("blocks.pip.dock_top"),
			Dir::Down => tr!("blocks.pip.dock_bottom"),
		};
		Some((z, label))
	});
	crate::view::panedrag::show_zone(
		app,
		zone.as_ref().map(|(rect, label)| (*rect, label.as_ref())),
	);
}

/// The press on `PiP` `id` ends: a click, or a throw that lands somewhere.
pub(super) fn release(app: &mut Aiden, id: u64, ev: &mut Event) {
	let Some(d) = app.pip.drag.take_if(|d| d.pane == id) else {
		return;
	};
	ev.stop();
	app.ui.remove_class(d.root, "pip-dragging");
	app.ui.remove_class(d.root, "pip-armed");
	app.ui.toggle_class(app.pip.guides, "on", false);
	crate::view::panedrag::show_zone(app, None);
	if !d.lifted {
		app.ui.remove_class(d.root, "pip-lift");
		return;
	}
	let mut tracker = d.tracker.clone();
	tracker.add(ev.time, f64::from(ev.x), f64::from(ev.y));
	let v = tracker.velocity(ev.time);
	#[expect(clippy::cast_possible_truncation, reason = "CSS px")]
	let at = gfx::Rect::new(
		d.base.x + d.offset.x as f32,
		d.base.y + d.offset.y as f32,
		d.base.w,
		d.base.h,
	);
	let local = Vec2::new(ev.x, ev.y) - d.origin;
	let target = decide(app, &d, at, v, local);
	commit(app, id, target, at, v);
}

/// Where a card released at `at` moving at `v` goes: an armed dock (unless
/// thrown), a side stash, the corner nearest its projection in the frame
/// under the pointer.
pub(super) fn decide(app: &Aiden, d: &Drag, at: gfx::Rect, v: DVec2, local: Vec2) -> Target {
	if let Some((pane, dir, share)) = d.armed
		&& v.length() <= THROW_SPEED
	{
		return Target::Dock(pane, dir, share);
	}
	let Some((owner, f)) = frame_under(app, d.pane, local) else {
		let fallback = app
			.session
			.pip(d.pane)
			.map_or((0, Corner::BottomRight), |p| (p.owner, p.corner));
		return Target::Corner(fallback.0, fallback.1);
	};
	let cx = f64::from(at.center().x);
	let px = fling::project(cx, v.x);
	// Mostly sideways (within ~27° of level): a diagonal throw means a corner.
	let horizontal = v.x.abs() > 2.0 * v.y.abs();
	let (left, right) = (f64::from(f.px.x), f64::from(f.px.right()));
	let out_left = (f.px.x - at.x).max(0.0) > at.w / 2.0;
	let out_right = (at.x + at.w - (f.px.x + f.px.w)).max(0.0) > at.w / 2.0;
	if (horizontal && px < left) || out_left {
		return Target::Stash(Side::Left);
	}
	if (horizontal && px > right) || out_right {
		return Target::Stash(Side::Right);
	}
	Target::Corner(owner, thrown_corner(&f, at, v))
}

/// Commits a release to the session once (one render, one publish) and
/// leaves the flight from `at` to the next sync.
pub(super) fn commit(app: &mut Aiden, id: u64, target: Target, at: gfx::Rect, v: DVec2) {
	app.pip.commits += 1;
	app.pip.landing = Some(Landing { pane: id, from: at, v });
	let docked = match target {
		Target::Corner(owner, corner) => {
			if !app.session.place_pip(id, owner, corner) {
				// Nothing changed (it lands where it was): still fly home.
				app.session.raise_pip(id);
			}
			None
		},
		Target::Stash(side) => {
			app.session.stash_pip(id, Some(side));
			None
		},
		Target::Dock(pane, dir, share) => {
			app.pip.landing = None;
			app.session
				.dock_pip(id, Some(pane), Some(dir), Some(share))
				.then_some((pane, dir))
		},
	};
	note_moved(app, id, docked);
	app.render();
}

/// Tells the plugins where `PiP` `id` went once a drag let it go
/// (`float_moved`): the corner it snapped to and the edge it stashed
/// against, or (`docked`: beside that block, on that side) into the tree.
pub(super) fn note_moved(app: &mut Aiden, id: u64, docked: Option<(u64, Dir)>) {
	use crate::plugins::Event;

	let Some(at) = app.session.tab_of(id) else {
		return;
	};
	let tab = app.session.tabs[at].id;
	let event = match (docked, app.session.tabs[at].pip(id)) {
		(Some((over, dir)), _) => {
			Event::FloatMoved { pane: id, tab, over, corner: None, stashed: None, docked: Some(dir) }
		},
		(None, Some(p)) => Event::FloatMoved {
			pane: id,
			tab,
			over: p.owner,
			corner: Some(p.corner),
			stashed: p.stashed,
			docked: None,
		},
		(None, None) => return,
	};
	app.session.plugin.events.push(event);
}

/// The press ended without a release (canceled, capture lost): the card
/// springs back to its place.
pub(super) fn cancel(app: &mut Aiden, id: u64) {
	let Some(d) = app.pip.drag.take_if(|d| d.pane == id) else {
		return;
	};
	app.ui.remove_class(d.root, "pip-dragging");
	app.ui.remove_class(d.root, "pip-armed");
	app.ui.toggle_class(app.pip.guides, "on", false);
	crate::view::panedrag::show_zone(app, None);
	if d.lifted
		&& let Some(p) = app.pip.laid.iter().find(|p| p.pane == id).cloned()
	{
		#[expect(clippy::cast_possible_truncation, reason = "CSS px")]
		let at = gfx::Rect::new(
			d.base.x + d.offset.x as f32,
			d.base.y + d.offset.y as f32,
			d.base.w,
			d.base.h,
		);
		write_style(app, d.root, &p);
		fly(app, d.root, &p, at, DVec2::ZERO, landing());
	}
}

/// A double-click: a glance card takes focus (interactive, grown); on a
/// focused card's strip it expands or restores.
pub(super) fn dblclick(app: &mut Aiden, id: u64, ev: &mut Event) {
	if !app.session.is_pip(id) || app.session.is_summoned(id) || app.pip.guest(id).is_some() {
		return;
	}
	ev.stop();
	match mode_of(app, id) {
		Mode::Glance => {
			app.session.focus(id);
			app.render();
		},
		Mode::Focus | Mode::Expanded => {
			let on_strip = app.stage.pane_root(id).is_some_and(|root| {
				app.ui
					.ancestors(ev.target)
					.any(|a| app.ui.has_class(a, "tn-head"))
					&& app.ui.contains(root)
			});
			if on_strip {
				toggle_expand(app);
			}
		},
	}
}

/// The pointer enters (`Some`) or leaves a `PiP`, or [`sync`] rechecks the
/// one under it: the hovered `PiP`'s owner wears a ring, and the pane that
/// wore it last drops it. The ring's pane is tracked on its own, so a `PiP`
/// docked, closed or rebound under the pointer (no leave follows, or it
/// comes once the `PiP` is gone) never strands it.
pub(super) fn hover(app: &mut Aiden, id: Option<u64>) {
	app.pip.hover = id.filter(|&i| app.session.is_pip(i));
	let owner = app
		.pip
		.hover
		.and_then(|i| app.session.pip(i))
		.map(|p| p.owner);
	let old = std::mem::replace(&mut app.pip.ring, owner);
	if old == owner {
		return;
	}
	if let Some(root) = old.and_then(|o| app.stage.pane_root(o)) {
		app.ui.remove_class(root, "pip-owner");
	}
	if let Some(root) = owner.and_then(|o| app.stage.pane_root(o)) {
		app.ui.add_class(root, "pip-owner");
	}
}

/// The pointer moves anywhere: a see-through card stays so until the
/// pointer leaves its rectangle; the float layout's strips come back.
pub(super) fn body_move(app: &mut Aiden, x: f32, y: f32, alt: bool) {
	if app.pip.typing {
		set_typing(app, false);
	}
	let Some(see) = app.pip.see else {
		return;
	};
	let inside = app.stage.pane_root(see).is_some_and(|root| {
		let r = app.ui.rect(root).raw();
		x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
	});
	if !inside || !alt {
		set_see(app, None);
	}
}

/// ⌥ went down (`down`) or up: a glance card under the pointer turns
/// see-through (22 %, click-through) while it is held.
pub fn option(app: &mut Aiden, down: bool) {
	let want = if down {
		app.pip.hover.filter(|&id| mode_of(app, id) == Mode::Glance)
	} else {
		None
	};
	set_see(app, want);
}

/// Makes `PiP` `see` see-through (and the previous one solid again).
pub(super) fn set_see(app: &mut Aiden, see: Option<u64>) {
	if app.pip.see == see {
		return;
	}
	for id in [app.pip.see, see].into_iter().flatten() {
		if let Some(root) = app.stage.pane_root(id) {
			app.ui.toggle_class(root, "pip-see", Some(id) == see);
		}
	}
	app.pip.see = see;
}

/// Typing in block `id`: the float layout's `PiP` strips fade with its pill.
///
/// A glance `PiP` over the owner's caret ([`crate::view::stage::Stage::caret`])
/// fades aside (28 %, click-through) until typing pauses or the caret leaves
/// it. It never moves on its own.
pub fn typed(app: &mut Aiden, id: u64) {
	if crate::view::shell::chrome(app) == Layout::Float {
		set_typing(app, true);
	}
	let now = app.ui.now;
	let caret = {
		let Aiden { ui, session, stage, .. } = app;
		let term = session.pane(id).and_then(|p| p.term.as_ref());
		term.and_then(|t| stage.caret(ui, id, t))
	};
	let Some(c) = caret else {
		return;
	};
	let c = c.outset(8.0);
	let over = app
		.pip
		.laid
		.iter()
		.filter(|p| p.owner == id && p.mode == Mode::Glance && p.deck != Deck::Hidden)
		.map(|p| p.pane)
		.find(|&pane| {
			app.stage.pane_root(pane).is_some_and(|root| {
				let r = app.ui.rect(root).raw();
				r.x < c.x + c.w && c.x < r.x + r.w && r.y < c.y + c.h && c.y < r.y + r.h
			})
		});
	let old = app.pip.dodge.map(|(p, _)| p);
	match over {
		Some(pane) => {
			app.pip.dodge = Some((pane, now + DODGE_MS));
			if let Some(root) = app.stage.pane_root(pane) {
				app.ui.debounce(root, DODGE_MS + 16.0, |doc| {
					super::super::defer(doc, |app| {
						if app.pip.dodge.is_some_and(|(_, until)| app.ui.now >= until) {
							set_dodge(app, None);
						}
					});
				});
			}
		},
		None => app.pip.dodge = None,
	}
	if old != over {
		for id in [old, over].into_iter().flatten() {
			if let Some(root) = app.stage.pane_root(id) {
				app.ui.toggle_class(root, "pip-dodge", Some(id) == over);
			}
		}
	}
}

/// Ends (or moves) the typing dodge.
pub(super) fn set_dodge(app: &mut Aiden, dodge: Option<u64>) {
	let old = app.pip.dodge.map(|(p, _)| p);
	if old == dodge {
		return;
	}
	for id in [old, dodge].into_iter().flatten() {
		if let Some(root) = app.stage.pane_root(id) {
			app.ui.toggle_class(root, "pip-dodge", Some(id) == dodge);
		}
	}
	app.pip.dodge = dodge.map(|p| (p, app.ui.now + DODGE_MS));
}

/// Shows or hides the float layout's `PiP` strips (typing).
pub(super) fn set_typing(app: &mut Aiden, on: bool) {
	app.pip.typing = on;
	for p in app.pip.laid.clone() {
		if let Some(root) = app.stage.pane_root(p.pane) {
			app.ui.toggle_class(root, "pip-typing", on);
		}
	}
}
