//! The dock's own motion: exits kept as [`Ghost`]s, arrivals revealed and
//! the glide of `main` and the dock's rows they cause ([`Flip`]), and
//! swapped text.

use aiden_kit::motion::inset;
use aiden_ui::css::{ClipBox, ClipPath, ClipShape, CssBox, InsetRect, Length, Transform, Value};

use super::*;

/// A spring of `ms` plays out over this many times its duration (a smooth
/// spring has settled by then).
const SPRING_TAIL: f64 = 1.25;

/// How long a swapped text takes to narrow to a shorter one ([`swap_text`]),
/// as a smooth spring's duration (ms).
const SWAP_GLIDE_MS: f64 = 300.0;

/// Fits and ticks a [`Flip`] waits for the host to move `main` before it
/// lets go.
const FLIP_TRIES: u8 = 4;

/// How deep under the dock a [`Flip`] looks for rows to glide: the dock's
/// children, theirs, and theirs (a prompt box's attachments over the room a
/// mode chip takes, Console).
const ROW_DEPTH: usize = 3;

/// Custom property `name` of `el` as a time in ms (`120ms`, `.3s`); `None`
/// unless set and positive.
fn var_ms(ui: &aiden_ui::Document, el: NodeId, name: &str) -> Option<f64> {
	let text = ui.node(el).style().computed.var(name)?.trim();
	let ms = match text.strip_suffix("ms") {
		Some(ms) => ms.trim().parse::<f64>().ok()?,
		None => text.strip_suffix('s')?.trim().parse::<f64>().ok()? * 1000.0,
	};
	(ms > 0.0).then_some(ms)
}

/// Whether dropped `el` leaves as a [`Ghost`]: it declares an exit
/// (`--sf-exit`, zero under reduced motion) and is laid out in the dock or
/// the layer (a sheet such as a phone picker) of a view in sight
/// ([`State::out_of_sight`]). How long it takes is the stylesheet's alone.
pub(super) fn exits(ui: &aiden_ui::Document, st: &State, el: NodeId) -> bool {
	!st.out_of_sight()
		&& ui.contains(el)
		&& ui.node(el).layout().has_box
		&& var_ms(ui, el, "--sf-exit").is_some()
		&& ui
			.ancestors(el)
			.any(|a| a == st.regions[1] || a == st.regions[2])
}

/// Turns dropped node `id`'s element `el` into a [`Ghost`]: the engine
/// plays its exit (`.sf-ghost`, whose rules play it out) and removes it
/// once they have, or once its `--sf-exit` is over, whichever comes first:
/// what else still plays in it (an entrance under way) never keeps it
/// longer than it declares ([`reap`]). A ghost that held up what follows
/// (`--sf-glide-out`) asks, as it goes, for `main` and the rows above it to
/// glide from where they showed then.
pub(super) fn ghost(ui: &mut aiden_ui::Document, st: &mut State, id: &str, el: NodeId) {
	let glide = var_ms(ui, el, "--sf-glide-out");
	let until = ui.now + var_ms(ui, el, "--sf-exit").unwrap_or_default();
	ui.remove_attr(el, "data-id");
	ui.set_attr(el, "aria-hidden", "true");
	let [main, dock, _] = st.regions;
	let gone = Rc::clone(&st.dock_motion.gone);
	ui.exit_then(el, ExitTransition::class("sf-ghost"), move |doc| {
		leave(doc, el, [main, dock], glide, &gone);
	});
	if ui.contains(el) {
		st.dock_motion
			.ghosts
			.push(Ghost { id: id.to_owned(), el, pass: st.walk.pass, until, glide });
		let now = ui.now;
		ui.wake_at(until.max(now));
	}
}

/// Removes ghost `el`, its exit over: what it held up (`glide`) glides from
/// where `main` and the dock's rows above it show as it goes (the removal is
/// not laid out yet).
fn leave(
	doc: &mut aiden_ui::Document,
	el: NodeId,
	[main, dock]: [NodeId; 2],
	glide: Option<f64>,
	gone: &RefCell<Vec<(Shown, f64)>>,
) {
	if let Some(ms) = glide.filter(|_| doc.node(el).layout().has_box)
		&& doc.contains(main)
	{
		gone.borrow_mut().push((shown(doc, main, dock), ms));
	}
	doc.remove(el);
	let now = doc.now;
	doc.wake_at(now);
}

/// Ends the exit of a [`Ghost`] of node `id` begun in an earlier sync (one
/// begun in this sync is the old element of a node drawn anew under its id,
/// its kind changed: it keeps leaving): removes it. True when it still took
/// room, which the new element takes over (no reveal, nothing moves).
pub(super) fn revive(ui: &mut aiden_ui::Document, st: &mut State, id: &str) -> bool {
	let Some(at) = st
		.dock_motion
		.ghosts
		.iter()
		.position(|g| g.pass != st.walk.pass && g.id == id)
	else {
		return false;
	};
	let g = st.dock_motion.ghosts.swap_remove(at);
	if !ui.contains(g.el) {
		return false;
	}
	let took = ui.node(g.el).layout().has_box;
	ui.remove(g.el);
	took
}

/// Where `main` and the dock's rows show now: the dock's elements down to
/// [`ROW_DEPTH`], in tree order, so a row comes before what it holds.
fn shown(ui: &aiden_ui::Document, main: NodeId, dock: NodeId) -> Shown {
	let mut rows = Vec::new();
	let mut stack: Vec<(NodeId, usize)> = ui.children(dock).iter().rev().map(|&c| (c, 1)).collect();
	while let Some((row, depth)) = stack.pop() {
		let node = ui.node(row);
		if node.pseudo.is_some() || matches!(node.kind, NodeKind::Text(_)) || !node.layout().has_box {
			continue;
		}
		let r = ui.rect_now(row).raw();
		rows.push((row, r.y + r.h));
		if depth < ROW_DEPTH {
			stack.extend(ui.children(row).iter().rev().map(|&c| (c, depth + 1)));
		}
	}
	Shown { main: ui.rect_now(main).raw().y, rows }
}

/// Arms a [`Flip`] of `main` and the dock's rows from where they show now
/// (the last layout, a running flip included, which this one takes over).
/// None while `main` shows nowhere to glide from: its view is out of sight
/// ([`State::out_of_sight`]), or that layout gave it no box (a pane just
/// laid out again, whose transcript would glide in from the window's top).
pub(super) fn arm_flip(ui: &mut aiden_ui::Document, st: &mut State, ms: Option<f64>) {
	let from = shown(ui, st.regions[0], st.regions[1]);
	arm_flip_from(ui, st, from, ms);
}

impl DockMotion {
	/// Stop both a pending glide and one already moving the transcript.
	pub(super) fn cancel_flip(&mut self, ui: &mut aiden_ui::Document) {
		self.flip = None;
		for anim in self.flip_anims.drain(..) {
			ui.anim_cancel(anim);
		}
	}
}

/// [`arm_flip`] from `from`, where they showed.
fn arm_flip_from(ui: &mut aiden_ui::Document, st: &mut State, from: Shown, ms: Option<f64>) {
	let main = st.regions[0];
	if st.out_of_sight() || !ui.node(main).layout().has_box {
		return;
	}
	st.dock_motion.cancel_flip(ui);
	st.dock_motion.flip = Some(Flip { from, ms, tries: FLIP_TRIES });
}

/// Plays an armed [`Flip`] once the host has moved `main` or a row (read
/// from the layout as it is, never forcing one): each slides from where it
/// showed to its new place on transforms alone, `main` on `transform`, a
/// row on `translate`. A row moves by its bottom, so one that holds the
/// change, grown or shrunk at its top, stays; what a moved row holds moves
/// with it. A row a layout transition owns glides with its container's run
/// instead ([`crate::transition`]), and one leaving plays its exit where it
/// is. True while it still waits.
pub(super) fn settle_flip(ui: &mut aiden_ui::Document, st: &mut State) -> bool {
	let Some(mut flip) = st.dock_motion.flip.take() else {
		return false;
	};
	let Some(ms) = flip.ms else {
		// Its arrivals' CSS is read once they are laid out ([`glide_in`]),
		// which a tick before that fit must not cut short.
		st.dock_motion.flip = Some(flip);
		return false;
	};
	let main = st.regions[0];
	let by = flip.from.main - ui.rect_now(main).raw().y;
	// Rows come before what they hold: one under a row that moves (or that
	// moves on its own) goes with it.
	let mut rows: Vec<(NodeId, f32)> = Vec::new();
	let mut owned: Vec<NodeId> = Vec::new();
	for &(row, bottom) in &flip.from.rows {
		if !ui.contains(row)
			|| !ui.node(row).layout().has_box
			|| ui.ancestors(row).any(|a| owned.contains(&a))
		{
			continue;
		}
		if ui.is_exiting(row) || st.chrome.transitions.keyed(row) {
			owned.push(row);
			continue;
		}
		let r = ui.rect_now(row).raw();
		let by = bottom - (r.y + r.h);
		if by.abs() >= 0.5 {
			owned.push(row);
			rows.push((row, by));
		}
	}
	if by.abs() < 0.5 && rows.is_empty() {
		flip.tries = flip.tries.saturating_sub(1);
		st.dock_motion.flip = (flip.tries > 0).then_some(flip);
		return st.dock_motion.flip.is_some();
	}
	if !st.out_of_sight() {
		#[expect(clippy::cast_possible_truncation, reason = "a spring's duration in seconds")]
		let easing = TimingFunction::Spring { duration: (ms / 1000.0) as f32, bounce: 0.0 };
		let run = timing(ms * SPRING_TAIL, easing, Fill::None);
		if by.abs() >= 0.5 {
			let by = st.css(by);
			let anim = ui.animate(
				main,
				vec![
					Keyframe::new().set(Property::Transform, Transform::translate_y(by)),
					Keyframe::new().set(Property::Transform, Transform::translate_y(0.0_f32)),
				],
				run,
			);
			st.dock_motion.flip_anims.push(anim);
		}
		for (row, by) in rows {
			let by = st.css(by);
			let anim = ui.animate(
				row,
				vec![
					Keyframe::new().set(Property::Translate, Transform::translate_y(by)),
					Keyframe::new().set(Property::Translate, Transform::translate(0.0_f32, 0.0_f32)),
				],
				run,
			);
			st.dock_motion.flip_anims.push(anim);
		}
	}
	false
}

/// Ends the [`Ghost`]s whose `--sf-exit` is over while the engine still
/// keeps them, forgets those it removed (or whose element went with its
/// parent), arms the glide of what the last ones held up from where `main`
/// showed as they went and plays a [`Flip`] the host's layout has made due;
/// returns when the next is due (document ms).
pub(super) fn reap(ui: &mut aiden_ui::Document, st: &mut State, now: f64) -> Option<f64> {
	let mut next: Option<f64> = None;
	let mut due = |t: f64| next = Some(next.map_or(t, |n: f64| n.min(t)));
	let [main, dock, _] = st.regions;
	for g in &st.dock_motion.ghosts {
		if !ui.contains(g.el) {
			continue;
		}
		if g.until > now {
			due(g.until);
		} else if ui.cancel_exit(g.el) {
			leave(ui, g.el, [main, dock], g.glide, &st.dock_motion.gone);
		}
	}
	st.dock_motion.ghosts.retain(|g| ui.contains(g.el));
	// What the gone ghosts held up glides down from where it showed as the
	// first of them went, on the longest of their springs.
	let gone = std::mem::take(&mut *st.dock_motion.gone.borrow_mut());
	let ms = gone.iter().map(|&(_, ms)| ms).reduce(f64::max);
	if let (Some((from, _)), Some(ms)) = (gone.into_iter().next(), ms) {
		arm_flip_from(ui, st, from, Some(ms));
	}
	if settle_flip(ui, st) || st.dock_motion.flip.is_some() {
		due(now);
	}
	next
}

/// Reveals the dock's new children that declare `--sf-glide-in`, now laid
/// out, upward from their bottom edge (`clip-path` and `transform`, their
/// layout boxes put), and gives the [`Flip`] armed when they arrived its
/// spring, so what they pushed up glides there. A new element deeper in
/// the dock declaring it only gives the spring: its entrance is its own.
pub(super) fn glide_in(cx: &mut Cx<'_>) {
	let mut ms = None;
	for el in std::mem::take(&mut cx.st.dock_motion.arrivals) {
		let ui = &mut *cx.ui;
		if !ui.contains(el) || !ui.node(el).layout().has_box {
			continue;
		}
		let Some(glide) = var_ms(ui, el, "--sf-glide-in") else {
			continue;
		};
		ms = Some(ms.map_or(glide, |m: f64| m.max(glide)));
		if cx.st.out_of_sight() || ui.parent(el) != Some(cx.st.regions[1]) {
			continue;
		}
		let h = cx.st.css(ui.node(el).layout().height);
		#[expect(clippy::cast_possible_truncation, reason = "a spring's duration in seconds")]
		let easing = TimingFunction::Spring { duration: (glide / 1000.0) as f32, bounce: 0.0 };
		ui.animate(
			el,
			vec![
				Keyframe::new()
					.set(Property::Transform, Transform::translate_y((h * 0.25).min(4.0)))
					.set(
						Property::ClipPath,
						Value::ClipPath(CssBox::new(ClipPath {
							reference: ClipBox::Border,
							shape:     Some(ClipShape::Inset(InsetRect {
								top:    Length::Percent(100.0),
								right:  Length::ZERO,
								bottom: Length::ZERO,
								left:   Length::ZERO,
								radii:  InsetRect::SQUARE,
							})),
						})),
					),
				Keyframe::new()
					.set(Property::Transform, Transform::translate_y(0.0_f32))
					.set(Property::ClipPath, inset(0.0, 0.0, 0.0, 0.0, 0.0)),
			],
			timing(glide * SPRING_TAIL, easing, Fill::None),
		);
	}
	match (&mut cx.st.dock_motion.flip, ms) {
		(Some(flip), Some(ms)) if flip.ms.is_none() => flip.ms = Some(ms),
		(Some(flip), None) if flip.ms.is_none() => cx.st.dock_motion.flip = None,
		_ => {},
	}
	settle_flip(cx.ui, cx.st);
}

/// Starts a text swap on `el` where its CSS sets `--sf-swap` (a time): its
/// children move into a `span.sf-was` laid over what the caller draws next,
/// and `.sf-swap-a`/`.sf-swap-b` flip, so the CSS plays the old text out and
/// the new one in (an animation restarts on its new name). A shorter new
/// text narrows `el` on a smooth spring of [`SWAP_GLIDE_MS`] rather than at
/// once, so what sits beside it glides. A swap still under way is cut
/// short. The `span.sf-was` is the engine's to remove: once laid out (it
/// has a box to play out from), it leaves as an exit that ends when the
/// stylesheet's swap animation in it has settled
/// ([`ExitTransition::class`]); removing it first (the next swap) cancels
/// that. False, `el` untouched, where the CSS asks for no swap.
pub fn swap_text(ui: &mut aiden_ui::Document, el: NodeId) -> bool {
	// Not rendered (its pane out of sight, or in contents skipped for
	// being off screen): nothing showed the previous text, so neither a
	// width glide nor a cross-fade should play once it shows.
	if !ui.rendered(el) || var_ms(ui, el, "--sf-swap").is_none() {
		return false;
	}
	let node = ui.node(el);
	// Layout is in window px; the region's zoom (`--sf-zoom`) unzooms it.
	let zoom = node
		.style()
		.computed
		.var("--sf-zoom")
		.and_then(|z| z.trim().parse::<f32>().ok())
		.filter(|z| *z > 0.0)
		.unwrap_or(1.0);
	let width = node.layout().width / zoom;
	if width > 0.0 {
		#[expect(clippy::cast_possible_truncation, reason = "a spring's duration in seconds")]
		let easing =
			TimingFunction::Spring { duration: (SWAP_GLIDE_MS / 1000.0) as f32, bounce: 0.0 };
		ui.animate(
			el,
			vec![
				Keyframe::new().set(Property::MinWidth, width),
				Keyframe::new().set(Property::MinWidth, 0.0_f32),
			],
			timing(SWAP_GLIDE_MS * SPRING_TAIL, easing, Fill::None),
		);
	}
	let was = ui.create(Tag::Span);
	ui.add_class(was, "sf-was");
	for kid in ui.children(el).to_vec() {
		if ui.node(kid).pseudo.is_some() {
			continue;
		}
		if ui.has_class(kid, "sf-was") {
			ui.remove(kid);
		} else {
			ui.lift(kid);
			ui.append(was, kid);
		}
	}
	ui.append(el, was);
	ui.set_attr(was, "aria-hidden", "true");
	ui.after_layout(was, move |doc| doc.exit_node(was, ExitTransition::class("sf-was")));
	let a = ui.has_class(el, "sf-swap-a");
	ui.toggle_class(el, "sf-swap-a", !a);
	ui.toggle_class(el, "sf-swap-b", a);
	true
}

impl State {
	/// Whether the view is out of sight ([`Env::visible`]), or catching up in
	/// the frame that shows it again ([`crate::View::away`]): a host lays it out
	/// only for a picture of it, or shows it for the first time since
	/// output arrived, so it plays none of its own motion (the dock's folds,
	/// reveals and glides, layout transitions, arrivals, typing) and what
	/// arrived shows as arrived.
	pub(crate) const fn out_of_sight(&self) -> bool {
		!self.host.visible || self.host.back.is_some()
	}
}
