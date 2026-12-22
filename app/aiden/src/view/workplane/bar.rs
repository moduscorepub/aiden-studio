//! The dispatcher: a glass prompt bar that starts an agent at a place on a
//! Workplane's plane.
//!
//! A double-click on the plane (or `N`) opens it there; Return dispatches
//! the prompt as a new sheet at that place ([`dispatch`]), the bar
//! condensing onto the sheet's head while the camera flies to it. Escape
//! or input outside it closes it. Its material and arrival are CSS
//! (`.tn-wp-bar`, workplane.css).

use aiden_i18n::tr;
use aiden_kit::{
	Composer, ComposerAction, ToastLevel,
	motion::{Keyframe, plane::Cam, spring_animate, timing},
};
use aiden_math::Vec2;
use aiden_ui::{
	Document, Event, EventKind, InlineStyle, Key, NodeId, Tag,
	anim::Fill,
	css::{Length, Position, Property, TimingFunction, Transform, Value as Css},
	top_layer::{InputTrap, LayerTier},
	ui,
};
use aiden_studio_icons::Icon;

use super::Aiden;
use crate::session::Toast;

/// The bar's height (`.tn-wp-bar`).
const H: f32 = 58.0;
/// Its width, where the surface has the room.
const W: f32 = 600.0;
/// The margin it keeps to the surface's edges.
const EDGE: f32 = 20.0;
/// How long it takes to fade once dismissed (ms; `tn-wp-dismiss`).
const DISMISS_MS: f64 = 140.0;
/// How long it takes to condense onto its sheet and go (ms).
const CONDENSE_MS: f64 = 880.0;
/// Where a sheet's head line starts from its corner (plane px): the bar's
/// text lands there.
const HEAD: Vec2 = Vec2::new(14.0, 15.0);
/// The size of the text it lands on, to the bar's own (13px to 17px).
const HEAD_TEXT: f32 = 13.0 / 17.0;

/// The open dispatcher.
#[derive(Clone, Copy, Debug)]
pub(super) struct Open {
	/// `.tn-wp-bar`.
	node: NodeId,
	/// The plane point it was opened at: the new sheet's place.
	at:   Vec2,
}

/// Opens Workplane `id`'s dispatcher centered on surface point `at` (px
/// from its corner; kept inside the surface), holding `preset`, and gives
/// it the keys. One already open is replaced at once.
pub(super) fn open(app: &mut Aiden, id: u64, at: Vec2, preset: &str) {
	close(app, id, true);
	let sheets = super::tab_of(app, id).is_some_and(|tab| !tab.sheets.is_empty());
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	else {
		return;
	};
	let ui = &mut app.ui;
	let w = W.min(view.v.w - 2.0 * EDGE).round();
	// The far edge gives way to the near one on a surface too small.
	let inside = |v: f32, len: f32, room: f32| v.min(room - len - EDGE).max(EDGE);
	let left = inside(at.x - w / 2.0, w, view.v.w) + view.origin.x;
	let top = inside(at.y - H / 2.0, H, view.v.h) + view.origin.y;
	let (node, input) = mount(ui, view.over, id, preset, sheets);
	ui.set_style(
		node,
		InlineStyle::new()
			.with(Property::Left, Length::Px(left.round()))
			.with(Property::Top, Length::Px(top.round()))
			.with(Property::Width, Length::Px(w)),
	);
	ui.focus(input);
	ui.show_top_layer(node, LayerTier::Popover, InputTrap::None);
	ui.set_layer_light_dismiss(node, None);
	ui.on_layer_dismiss(node, move |doc| {
		doc.emit(node, BarAction::Dismiss);
	});
	view.bar = Some(Open { node, at: view.to_plane(at) });
	super::hint(app, id);
}

#[derive(Clone, Copy)]
enum BarAction {
	Submit,
	Dismiss,
}

/// Mounts the bar in `over`: the glass, its prompt field, the orb before
/// it (and the "new agent" chip once `sheets` lie on the plane) and the
/// send button after it.
fn mount(ui: &mut Document, over: NodeId, id: u64, preset: &str, sheets: bool) -> (NodeId, NodeId) {
	// A dismissing or condensing bar may still be animating in this layer.
	// Its removal timer must never own the next bar's field.
	let node = ui.create(Tag::Div);
	ui.append(over, node);
	let mut composer_node: Option<NodeId> = None;
	ui!(patch ui, node =>
		<div class="tn-wp-bar" class:empty={preset.is_empty()}
			on:pointermove={|doc: &mut Document, ev: &mut Event| glint(doc, ev)}
			on:pointerdown={|_: &mut Document, ev: &mut Event| ev.stop()}
			on:dblclick={|_: &mut Document, ev: &mut Event| ev.stop()}>
			<div class="tn-wp-wash" aria-hidden="true"/>
			<div class="tn-wp-spec" aria-hidden="true"/>
			<Composer value={preset}
				label={tr!("stage.workplane.prompt")}
				placeholder={tr!("stage.workplane.prompt_placeholder")}
				spellcheck={false}
				ref={&mut composer_node}/>
		</div>
	);
	let composer_node = composer_node.expect("the bar's composer mounted");
	ui.attach_component_sheets(composer_node, "composer", &[super::WORKPLANE]);
	let area = ui
		.component_state::<Composer>(composer_node)
		.expect("the bar's composer mounted")
		.area();
	let input = area.input;
	ui.on_action(composer_node, move |doc, action: &ComposerAction| {
		match action {
			ComposerAction::Input(text) => {
				doc.toggle_class(node, "empty", text.is_empty());
				if doc.attr(input, "aria-invalid").is_some() {
					doc.remove_attr(input, "aria-invalid");
					doc.set_attr(input, "placeholder", tr!("stage.workplane.prompt_placeholder"));
				}
			},
			ComposerAction::Submit(_) => {
				doc.emit(node, BarAction::Submit);
			},
			ComposerAction::Trigger(_) | ComposerAction::TriggerEnd => {},
		}
		false
	});
	ui.on_action::<BarAction>(node, move |doc, action| {
		let action = *action;
		super::super::defer(doc, move |app| {
			let open = app
				.stage
				.registered::<super::WorkplaneView>(id)
				.and_then(|v| v.bar);
			let Some(bar) = open.filter(|bar| bar.node == node) else {
				return;
			};
			match action {
				BarAction::Submit => submit(app, id, bar, input),
				BarAction::Dismiss => close(app, id, false),
			}
		});
		true
	});
	ui.on_event(input, EventKind::KeyDown, move |doc, ev| {
		if ev.key == Some(Key::Escape) {
			ev.prevent();
			ev.stop();
			doc.emit(node, BarAction::Dismiss);
		}
	});
	ui!(retain ui, area.prefix => <i class="tn-wp-orb" aria-hidden="true"></i>);
	if sheets {
		ui!(retain ui, area.prefix =>
			<span class="tn-wp-to">{tr!("stage.workplane.new_agent")}</span>
		);
	}
	ui!(retain ui, area.suffix =>
		<button class="tn-wp-send" aria-label={tr!("stage.workplane.dispatch")}
			title={tr!("stage.workplane.dispatch_hint")}
			on:click={BarAction::Submit}><i:send/></button>
	);
	ui.add_class(area.root, "row");
	(node, input)
}

/// Moves the bar's highlight under the pointer (`--mx`).
fn glint(doc: &mut Document, ev: &Event) {
	let r = doc.rect_now(ev.current).raw();
	if r.w > 0.0 {
		let at = ((ev.x - r.x) / r.w * 1000.0).round() / 10.0;
		doc.style(ev.current).var("--mx", Length::Percent(at));
	}
}

/// Dismisses Workplane `id`'s dispatcher with a brief fade, or at once.
pub(super) fn close(app: &mut Aiden, id: u64, instant: bool) {
	let Some(bar) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
		.and_then(|v| v.bar.take())
	else {
		return;
	};
	let node = bar.node;
	if instant {
		app.ui.hide_top_layer(node);
		app.ui.remove(node);
		return;
	}
	app.ui.retire_top_layer(node);
	app.ui.add_class(node, "closing");
	app.ui.after_for(node, DISMISS_MS, move |doc| {
		doc.remove(node);
	});
	super::hint(app, id);
	hand_keys_back(app, node);
}

/// Gives the keys back to the focused block when the dispatcher goes.
fn hand_keys_back(app: &mut Aiden, node: NodeId) {
	if app
		.ui
		.focused()
		.is_some_and(|f| app.ui.inclusive_ancestors(f).any(|n| n == node))
	{
		app.ui.blur();
	}
	crate::view::stage::focus_grid(app);
}

/// Dispatches the prompt in Workplane `id`'s dispatcher: an agent starts
/// as a new sheet where the bar was opened, and the bar condenses onto it.
/// An empty prompt, or an agent that cannot start, is said in the field.
fn submit(app: &mut Aiden, id: u64, bar: Open, input: NodeId) {
	let text = app.ui.input_value(input).trim().to_owned();
	if text.is_empty() {
		// Said in the field itself, which keeps the keys.
		app.ui.set_attr(input, "aria-invalid", "true");
		app.ui
			.set_attr(input, "placeholder", tr!("stage.workplane.prompt_missing"));
		app.ui.focus(input);
		return;
	}
	match dispatch(app, id, bar.at, &text) {
		Ok(pane) => {
			if let Some(view) = app
				.stage
				.registered_mut::<crate::view::workplane::WorkplaneView>(id)
			{
				view.bar = None;
			}
			condense(app, id, bar.node, input, pane);
		},
		// The prompt stays for another try.
		Err(why) => app.session.out.toast(Toast {
			level: ToastLevel::Error,
			text:  tr!("stage.workplane.cannot_dispatch").into_owned(),
			sub:   why,
			pane:  Some(id),
		}),
	}
}

/// Dispatches an agent on `prompt` from Workplane `id`: a new sheet at the
/// free place nearest plane point `at`, which takes the focus and which
/// the camera flies to ([`super::sync`]). Its pane.
///
/// # Errors
/// A blank prompt or agent command.
pub(super) fn dispatch(app: &mut Aiden, id: u64, at: Vec2, prompt: &str) -> Result<u64, String> {
	let pane = crate::plugins::ops::agents::dispatch(app, id, at, prompt.to_owned())?;
	if let Some(view) = app
		.stage
		.registered_mut::<crate::view::workplane::WorkplaneView>(id)
	{
		view.used = true;
	}
	app.render();
	Ok(pane)
}

/// The bar condenses onto the head of the sheet `pane` it started while
/// the camera flies there: it springs to where the sheet's head line shows
/// once the camera arrives, shrinking to that line's size, and fades. The
/// keys go to the sheet.
fn condense(app: &mut Aiden, id: u64, node: NodeId, input: NodeId, pane: u64) {
	let corner = super::tab_of(app, id)
		.and_then(|tab| tab.sheet(pane))
		.map(|sheet| sheet.frame().origin());
	let stage = app.ui.rect_now(app.stage.root()).raw();
	let Some((view, corner)) = app
		.stage
		.registered::<crate::view::workplane::WorkplaneView>(id)
		.zip(corner)
	else {
		app.ui.remove(node);
		return;
	};
	// Where the head line shows once the camera has arrived.
	let to: Cam = view.heading();
	let land = view.stage_point(&to, corner) + HEAD * to.k;
	let ui = &mut app.ui;
	ui.add_class(node, "submitted");
	ui.set_attr(input, "readonly", true);
	let (bar_at, text_at) = (ui.rect_now(node).raw(), ui.rect_now(input).raw());
	let by =
		Vec2::new(land.x - (text_at.x - stage.x), land.y - (text_at.y - stage.y + text_at.h / 2.0));
	let shrink = to.k * HEAD_TEXT;
	ui.style(node).set(
		Property::TransformOrigin,
		Css::Position(Position { x: Length::Px(text_at.x - bar_at.x), y: Length::Percent(50.0) }),
	);
	spring_animate(ui, node, 110.0, 17.0, Fill::Forwards, move |x, _, _| {
		let (x, s) = (x as f32, 1.0 + (shrink - 1.0) * (x as f32).clamp(0.0, 1.1));
		Keyframe::new()
			.set(Property::Transform, [Transform::translate(by.x * x, by.y * x), Transform::scale(s)])
	});
	ui.animate(
		node,
		vec![
			Keyframe::new().set(Property::Opacity, 1.0_f32),
			Keyframe::new().at(0.5).set(Property::Opacity, 1.0_f32),
			Keyframe::new().set(Property::Opacity, 0.0_f32),
		],
		timing(820.0, TimingFunction::CubicBezier(0.4, 0.0, 0.8, 0.6), Fill::Forwards),
	);
	ui.after_for(node, CONDENSE_MS, move |doc| {
		doc.remove(node);
	});
	hand_keys_back(app, node);
}
