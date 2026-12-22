//! Floating block cards: retained pane hosts and mounted cards share chrome and
//! hooks.

use aiden_i18n::tr;
use aiden_kit::{AttachedPopover, Kbd, Popover, PopoverDismiss};
use aiden_ui::{Document, Event, EventKind, NodeId, PointerButton, ui};
use aiden_studio_icons::Icon;

use super::{Aiden, defer, defer_tracked};

/// A mounted card and its body slot.
pub struct Card {
	pub root: NodeId,
	pub body: NodeId,
}

/// Classes for a mounted card's shell and content slots.
pub struct Skin<'a> {
	pub root: &'a [&'a str],
	pub body: &'a str,
	pub foot: &'a str,
}

/// Mounts a card shell around caller-provided header, body and footer slots.
pub fn mount(
	ui: &mut Document,
	parent: NodeId,
	role: &str,
	label: &str,
	skin: Skin<'_>,
	header: impl FnOnce(&mut Document, NodeId),
) -> Card {
	let root = ui!(retain ui, parent =>
		<div class="tn-float-card" role={role} aria-label={label}/>
	);
	for &class in skin.root {
		ui.add_class(root, class);
	}
	header(ui, root);
	let body = ui!(retain ui, root => <div class={skin.body}/>);
	ui!(retain ui, root => <div class={skin.foot}/>);
	Card { root, body }
}

/// Actions provided by a retained pane's host when it becomes a glimpse
/// (`beside`, `tab`) or is summoned (`later`, `visit`).
pub struct PaneActions {
	pub beside: fn(&mut Aiden),
	pub tab:    fn(&mut Aiden),
	pub later:  fn(&mut Aiden),
	pub visit:  fn(&mut Aiden),
}

#[derive(Clone, Copy)]
enum PaneAction {
	Beside,
	Tab,
	Visit,
	Later,
}

/// Installs floating chrome in an existing pane, preserving its body and header
/// slots.
pub fn pane(ui: &mut Document, root: NodeId, actions: PaneActions) {
	ui.add_class(root, "tn-float-card");
	let Some(header) = ui
		.children(root)
		.iter()
		.copied()
		.find(|&n| ui.has_class(n, "tn-head"))
	else {
		return;
	};
	let first = ui
		.children(header)
		.iter()
		.copied()
		.find(|&n| ui.has_class(n, "tn-glyph"));
	let close = ui
		.children(header)
		.iter()
		.copied()
		.find(|&n| ui.has_class(n, "tn-close"));
	let grip = ui!(retain ui, header =>
		<span class="tn-gl-grip" aria-hidden="true"
			title={tr!("stage.card.drag_onto_a_block_a_tab_or")}><i:grip/></span>
	);
	ui.insert_before(header, grip, first);
	ui.on_action::<PaneAction>(header, move |doc, action| {
		let run = match action {
			PaneAction::Beside => actions.beside,
			PaneAction::Tab => actions.tab,
			PaneAction::Visit => actions.visit,
			PaneAction::Later => actions.later,
		};
		defer(doc, run);
		true
	});
	// Each action has its own retained site in the pane's existing header.
	macro_rules! button {
		($class:literal, $title:expr, $icon:expr, $action:expr) => {{
			let title = $title;
			let button = ui!(retain ui, header =>
				<button class={$class} title={title.as_ref()} aria-label={title.as_ref()}
					on:pointerdown={|_, ev| ev.stop()}
					on:click={$action}><i:{$icon}/></button>
			);
			ui.insert_before(header, button, close);
		}};
	}
	button!("icon-btn tn-hb tn-gl", tr!("stage.card.keep_beside"), Icon::Split, PaneAction::Beside);
	button!(
		"icon-btn tn-hb tn-gl",
		tr!("stage.card.keep_in_a_new_tab"),
		Icon::TabsH,
		PaneAction::Tab
	);
	button!("icon-btn tn-hb tn-sm", tr!("stage.card.go_to_its_tab"), Icon::Open, PaneAction::Visit);
	button!("icon-btn tn-hb tn-sm", tr!("stage.card.answer_later"), Icon::Bell, PaneAction::Later);
	ui!(retain ui, root =>
		<footer class="tn-gl-foot">{tr!("stage.card.click_outside_or_press")}<Kbd key="esc"/>{tr!("stage.card.to_close_drag_the_header_to_keep")}</footer>
	);
	ui!(retain ui, root =>
		<footer class="tn-sm-foot">{tr!("stage.card.answer_it_and_it_goes_back_or_press")}<Kbd key="esc"/>{tr!("stage.card.to_leave_it_in_the_inbox")}</footer>
	);
}

/// Pointer and gesture hooks supplied by a floating card's host. Hooks
/// patch the card directly and request a render for changes to other views.
pub struct Interactions {
	pub press:        fn(&mut Aiden, u64, &mut Event),
	pub drag:         fn(&mut Aiden, u64, &mut Event),
	pub release:      fn(&mut Aiden, u64, &mut Event),
	pub cancel:       fn(&mut Aiden, u64),
	pub double_click: fn(&mut Aiden, u64, &mut Event),
	pub enter:        fn(&mut Aiden, u64),
	pub leave:        fn(&mut Aiden, u64),
	pub magnify:      fn(&mut Aiden, u64, &mut Event),
}

/// Binds the shared card pointer lifecycle to host-owned drag and docking
/// behavior.
pub fn interactions(ui: &mut Document, root: NodeId, id: u64, hooks: Interactions) {
	for (kind, hook) in [
		(EventKind::PointerDown, hooks.press),
		(EventKind::PointerMove, hooks.drag),
		(EventKind::PointerUp, hooks.release),
		(EventKind::DblClick, hooks.double_click),
		(EventKind::Magnify, hooks.magnify),
	] {
		ui.on_event(root, kind, move |doc, ev| {
			if !doc.has_class(root, "pip") || doc.has_class(root, "summoned") {
				return;
			}
			// Claim the live event before bubbling reaches the window's zoom
			// and drag handlers. The host needs the original target and payload.
			let guest = doc.has_class(root, "pip-guest");
			match kind {
				EventKind::PointerDown => {
					if !guest && !doc.has_class(root, "pip-glance") {
						return;
					}
					ev.stop();
					if !guest
						&& (ev.button == PointerButton::Secondary
							|| (cfg!(target_os = "macos") && ev.mods.secondary))
					{
						ev.prevent();
					}
				},
				EventKind::Magnify | EventKind::DblClick => {
					if guest {
						return;
					}
					ev.stop();
					if kind == EventKind::Magnify {
						ev.prevent();
					}
				},
				EventKind::PointerMove if doc.has_class(root, "pip-dragging") => ev.stop(),
				EventKind::PointerUp if ev.button != PointerButton::Primary => return,
				EventKind::PointerUp if ev.target == root && doc.has_class(root, "pip-lift") => {
					ev.stop();
				},
				_ => {},
			}
			let mut event = ev.clone();
			defer_tracked(doc, move |app| hook(app, id, &mut event));
		});
	}
	for (kind, hook) in [
		(EventKind::PointerCancel, hooks.cancel),
		(EventKind::LostPointerCapture, hooks.cancel),
		(EventKind::PointerEnter, hooks.enter),
		(EventKind::PointerLeave, hooks.leave),
	] {
		ui.on_event(root, kind, move |doc, _| {
			if matches!(kind, EventKind::PointerEnter | EventKind::PointerLeave)
				&& !doc.has_class(root, "pip")
			{
				return;
			}
			defer_tracked(doc, move |app| hook(app, id));
		});
	}
}

/// Registers a card as a light-dismissable layer while the host retains its
/// node.
pub fn dismissible(
	ui: &mut Document,
	root: NodeId,
	invoker: Option<NodeId>,
	on_dismiss: impl Fn(&mut Aiden) + Copy + 'static,
	on_escape: impl Fn(&mut Aiden) + Copy + 'static,
) -> AttachedPopover {
	Popover::new()
		.layer(
			aiden_ui::top_layer::LayerTier::StageOverlay,
			aiden_ui::top_layer::InputTrap::OverStage,
		)
		.dismiss(PopoverDismiss::Light { invoker })
		.attach_with_light(
			ui,
			root,
			move |doc| defer(doc, on_escape),
			move |doc| {
				defer(doc, on_dismiss);
			},
		)
}
