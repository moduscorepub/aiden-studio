//! Switches (`docs/src/elements/input.md`): `switch`, an on/off setting the
//! pointer flips, in three looks.
//!
//! The canonical kit [`Switch`] is mounted into the node's own element
//! ([`Switch::mount_into`]) with a [`SwitchSkin`] naming the surface's
//! classes, so `styles/switch.css` is unchanged: `div.sf.sf-switch
//! [data-variant][.on][.disabled][.row]` (role `switch`, `aria-checked`)
//! holding, in the variant's order, `span.sf-switch-text` (with
//! `span.sf-switch-label` and `span.sf-switch-hint`, when labeled) and the
//! control: `span.sf-switch-track` with `span.sf-switch-knob` (default,
//! compact) or `span.sf-switch-seg` with `span.sf-switch-thumb`,
//! `span.sf-switch-opt.off` and `span.sf-switch-opt.on` (segment). `default`
//! puts the label left and the switch right (a settings row); `compact` is
//! the small switch with its label right (the sheet reverses the row);
//! `segment` an Off | On segmented control right of the label.
//!
//! Like `el` checkboxes a switch is pointer-only and never takes focus
//! (`pointer_only`): a click on it or its label flips it at once (a segment
//! click picks that side), remembered by sibling-scoped `key` (else id) in
//! [`Local::checks`](crate::view::Local::checks), and queues `change {value}`
//! when the kit's [`SwitchAction::Changed`] bubbles. A change of the `on`
//! prop drops the local state, so a program mirroring `change` into `on`
//! stays the owner. Disabled switches and surfaces that do not listen take
//! clicks without flipping (the kit's optimistic flip is redrawn away).

use serde_json::json;
use aiden_i18n::tr;
use aiden_kit::{Switch, SwitchAction, SwitchLayout, SwitchSkin};
use aiden_term::Node;

use crate::{
	kinds::button::disabled,
	props::Props,
	view::{Cx, LocalKey, Mounted, Pass, local_key},
};

/// What a switch shows besides its state.
#[derive(Default, PartialEq, Eq)]
struct Look {
	variant: &'static str,
	label:   String,
	hint:    String,
	words:   [String; 2],
}

/// A drawn switch, as its action handler reads it.
#[derive(Default)]
struct Sw {
	/// The `on` prop last drawn.
	prop:     Option<bool>,
	/// The on/off state last drawn (the local override or the prop).
	shown:    Option<bool>,
	key:      Option<LocalKey<'static>>,
	disabled: bool,
}

/// Reads the look props; unknown variants read as `default`.
fn look(p: Props<'_>) -> Look {
	let words = p.arr("labels");
	let word = |i: usize, or: &str| {
		words
			.get(i)
			.and_then(serde_json::Value::as_str)
			.unwrap_or(or)
			.to_owned()
	};
	Look {
		variant: match p.str("variant") {
			Some("compact") => "compact",
			Some("segment") => "segment",
			_ => "default",
		},
		label:   p.str("label").unwrap_or_default().to_owned(),
		hint:    p.str("hint").unwrap_or_default().to_owned(),
		words:   [word(0, &tr!("switch.off")), word(1, &tr!("switch.on"))],
	}
}

/// The skin naming the surface's classes for the kit switch's parts, so
/// `styles/switch.css` styles it unchanged.
fn skin() -> SwitchSkin {
	SwitchSkin {
		root:  "sf-switch".to_owned(),
		label: "sf-switch-label".to_owned(),
		knob:  "sf-switch-knob".to_owned(),
		parts: [
			"sf-switch-text".to_owned(),
			"sf-switch-label".to_owned(),
			"sf-switch-hint".to_owned(),
			"sf-switch-track".to_owned(),
			"sf-switch-knob".to_owned(),
			"sf-switch-seg".to_owned(),
			"sf-switch-thumb".to_owned(),
			"sf-switch-opt".to_owned(),
		],
	}
}

/// Builds or patches a `switch` node on the kit's retained [`Switch`].
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let p = Props(node.props());
	let new = look(p);
	let prop = p.flag("on");
	let reason = disabled(p);
	let key = local_key(node);
	let sw = m.state::<Sw>();
	// The program's change of `on` wins over the user's flips.
	if sw.prop.is_some_and(|was| was != prop) {
		cx.st.local.checks.remove(&key);
	}
	sw.prop = Some(prop);
	sw.key = Some(key.clone().into_owned());
	sw.disabled = reason.is_some();
	let on = cx.st.local.checks.get(&key).copied().unwrap_or(prop);
	sw.shown = Some(on);
	// A compact switch is the row (label + track) the sheet reverses.
	let layout = match new.variant {
		"segment" => SwitchLayout::Segment,
		_ => SwitchLayout::Row,
	};
	let variant = new.variant;
	let row = !new.label.is_empty();
	let mut props = Switch::<()>::default()
		.checked(on)
		.label(new.label)
		.disabled(reason.is_some())
		.layout(layout)
		.hint(new.hint)
		.words(new.words)
		.pointer_only(true)
		.skin(skin());
	if let Some(title) = reason.filter(|r| !r.is_empty()).or_else(|| p.str("title")) {
		props = props.title(title);
	}
	let el = m.el;
	if pass.first {
		props.mount_into(cx.ui, el);
		let id = node.id().to_owned();
		cx.on_action::<SwitchAction>(el, move |st, _ui, action: &SwitchAction| {
			let SwitchAction::Changed(next) = *action;
			let (key, disabled, shown) = {
				let Some(sw) = st.nodes.get(&id).and_then(|m| m.get::<Sw>()) else {
					return false;
				};
				(sw.key.clone(), sw.disabled, sw.shown)
			};
			let Some(key) = key else {
				return false;
			};
			// A no-op flip (the active segment clicked) reports nothing.
			if shown == Some(next) {
				return true;
			}
			// The kit flipped itself: a surface that does not listen, or a
			// disabled switch, shows the program's value again. Its props are
			// unchanged, so the next sync must render it anyway to patch the
			// kit's state back.
			if !st.host.listens || disabled {
				if let Some(m) = st.nodes.get_mut(&id) {
					m.version = None;
				}
				st.redraw(&id);
				return true;
			}
			// The kit shows the flip; no sync renders the kind again until
			// its props change, so record what shows now.
			if let Some(m) = st.nodes.get_mut(&id) {
				m.state::<Sw>().shown = Some(next);
			}
			st.local.checks.insert(key, next);
			st.event(json!({ "ev": "change", "id": id, "value": next }));
			st.dirty = true;
			true
		});
	} else {
		cx.ui.patch_component::<Switch<()>>(el, props);
	}
	cx.ui.set_attr(el, "data-variant", variant);
	cx.ui.toggle_class(el, "row", row);
	cx.ui.toggle_class(el, "disabled", reason.is_some());
}
