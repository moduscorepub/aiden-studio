//! The profiler on the phone (`styles/profiler-phone.css`): a full-width
//! flame graph pushed over the process monitor it came from.
//!
//! A page header names it (`Profile · aiden`, the pid and samples under) with
//! Fit 100% (the pinch's twin) and ⋯ (top down or bottom up, idle samples,
//! profile again); the thread chip and the search sit under it. A tap on a
//! box outlines it ([`tap_at`], a selection haptic) and pins the frame readout
//! at the foot: the full, untruncated symbol, its share and samples, its
//! thread or binary, Zoom Subtree and Copy Symbol; the readout cross-fades
//! from blur when the frame changes. With nothing picked a hint says how.
//! Back ([`crumbs`]) names where it came from: the process's page, or
//! Processes.

use aiden_i18n::tr;
use aiden_kit::{MenuItem, ToastLevel};
use aiden_ui::{Document, NodeId};
use aiden_studio_icons::Icon;

use super::{ProfilerView, Show, input};
use crate::{
	session::{Pane, profiler::ProfileBlock},
	view::{
		Aiden, menus,
		phone_nav::Crumb,
		touch::{self, Haptic},
	},
};

/// How much taller the graph's rows are on the phone, for a finger.
pub const ROWS: f32 = 1.3;

/// The header names the current device process, including while a take is
/// running.
#[derive(Default)]
pub struct Header {
	pub title: String,
	pub sub:   String,
}

pub fn head(view: &ProfilerView, block: &ProfileBlock) -> Header {
	let title =
		tr!("widgets.profiler_phone.profile", value = aiden_i18n::Arg::display(&block.process),);
	let mut sub = Vec::new();
	if block.pid != 0 {
		sub.push(tr!("widgets.profiler_phone.pid", value = aiden_i18n::Arg::display(&block.pid)));
	}
	if view.show == Show::Ready {
		let whole = view.whole();
		sub.push(tr!("widgets.profiler_phone.samples", whole = aiden_i18n::Arg::display(&whole)));
	}
	Header { title, sub: sub.join(" · ") }
}

/// A tap on the graph on the phone: outlines the box under it and pins its
/// readout (off the boxes: clears), with a selection tick.
pub fn tap_at(app: &mut Aiden, id: u64, x: f32, y: f32) {
	if !super::super::phone::on(app) {
		return;
	}
	let Some(view) = app
		.stage
		.registered::<crate::view::profiler::ProfilerView>(id)
		.filter(|v| v.show == Show::Ready)
	else {
		return;
	};
	let canvas = view.canvas(&app.ui);
	view.flame.borrow_mut().advance(app.ui.now);
	let r = app.ui.rect(canvas).raw();
	let hit = view.flame.borrow().hit(x - r.x, y - r.y);
	let was = view.flame.borrow().selected;
	input::select(app, id, hit);
	if hit.is_some() && hit != was {
		touch::haptic(app, Haptic::Selection);
	}
}

/// Fit 100%: the whole profile, as a pinch out all the way.
pub(super) fn fit(app: &mut Aiden, id: u64) {
	input::zoom(app, id, 0);
	touch::haptic(app, Haptic::Selection);
}

/// Copy Symbol: the picked frame's full name.
pub(super) fn copy(app: &mut Aiden, id: u64) {
	if super::copy(app, id) {
		aiden_kit::toast_level(
			&mut app.ui,
			ToastLevel::Success,
			&tr!("widgets.profiler_phone.copied_the_symbol"),
			"",
		);
	}
}

/// ⋯ (`anchor`): top down or bottom up, idle samples, profile again.
pub(super) fn more(app: &mut Aiden, id: u64, anchor: NodeId) {
	let Some(block) = app.session.pane(id).and_then(Pane::profile).cloned() else {
		return;
	};
	let check = |item: MenuItem, on: bool| if on { item.lead(Icon::Check) } else { item };
	let mut items = vec![
		check(
			MenuItem::new(tr!("widgets.profiler_phone.top_down")).on_click(
				move |doc: &mut Document| {
					crate::view::defer(doc, move |app| {
						app.session.set_profile_inverted(id, false);
						app.render();
					});
				},
			),
			!block.inverted,
		),
		check(
			MenuItem::new(tr!("widgets.profiler_phone.bottom_up")).on_click(
				move |doc: &mut Document| {
					crate::view::defer(doc, move |app| {
						app.session.set_profile_inverted(id, true);
						app.render();
					});
				},
			),
			block.inverted,
		),
		MenuItem::separator(),
		check(
			MenuItem::new(tr!("widgets.profiler_phone.show_idle")).on_click(
				move |doc: &mut Document| {
					crate::view::defer(doc, move |app| input::toggle_idle(app, id));
				},
			),
			block.show_idle,
		),
	];
	if block.pid != 0 {
		items.push(MenuItem::separator());
		items.push(
			MenuItem::new(tr!("widgets.profiler_phone.profile_again"))
				.lead(Icon::Repeat)
				.on_click(move |doc: &mut Document| {
					crate::view::defer(doc, move |app| super::again(app, id));
				}),
		);
	}
	menus::toggle_below(app, anchor, items);
}

/// The levels above profile block `id`: the process monitor it was
/// recorded from and, when one was pushed there, the process's page.
pub fn crumbs(app: &Aiden, id: u64) -> Vec<Crumb> {
	let Some(&origin) = app.profiles.origins.get(&id) else {
		return Vec::new();
	};
	if app.session.pane(origin).and_then(Pane::procs).is_none() {
		return Vec::new();
	}
	let mut crumbs = super::super::procs::phone_crumbs(app, origin);
	let here = super::super::procs::phone_page(app, origin)
		.unwrap_or_else(|| String::from(crate::session::procs::TITLE));
	crumbs.push(Crumb { label: here });
	crumbs
}

/// Goes up `levels` from profile block `id`: it closes (a recording is
/// given up) and the process monitor it came from shows again, up as many
/// more levels as asked.
pub fn pop(app: &mut Aiden, id: u64, levels: usize) {
	let Some(origin) = app.profiles.origins.remove(&id) else {
		return;
	};
	super::cancel(app, id);
	if app.session.pane(origin).is_none() {
		return;
	}
	app.session.focus(origin);
	if levels > 1 {
		super::super::procs::phone_pop(app, origin, levels - 1);
	}
	app.render();
}
