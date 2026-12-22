//! Chat messages (`docs/src/elements/work.md`): `message`, one message of a
//! conversation with its author, body, reactions and actions.
//!
//! DOM: `div.sf-message[data-variant=auto|bubble|flat][data-side=start|end]
//! [.continued][.has-av][.reveal][.pending](role=article) >
//! [div.sf-msg-av > [div.sf-msg-pic (the `avatar` child), span.sf-msg-stamp
//! (the time a continued flat row shows in the gutter on hover)],
//! div.sf-msg-head > [span.sf-msg-author, span.sf-msg-time],
//! div.sf-msg-body (the other children),
//! div.sf-msg-reacts > button.sf-msg-react[.on](aria-pressed) >
//! [span.sf-msg-emoji, span.sf-msg-count],
//! div.sf-msg-foot > [div.sf-msg-acts > button.sf-msg-act[data-act] > svg,
//! span.sf-msg-status[.sf-fx-shimmer]]]`, each part `.sf-hidden` while it
//! has nothing to show. The variant only changes the sheet's placement:
//! `auto` puts the local user's (`side:"end"`) body in an accent-tinted
//! bubble on the right and the others' plain under a small avatar and name;
//! `bubble` draws bubbles on both sides with the avatar beside the start
//! ones; `flat` draws Slack-like rows grouped by author.
//!
//! Actions run as a click on a node with that action does
//! ([`view::run_action`]): `copy` copies the message's text, the rest reach
//! the program as `action` events. A reaction chip flips at once, its count
//! following, remembered by the node's sibling-scoped `key` and the chip's
//! text ([`LocalKey::part`]); the program hears `change` with the chip's text
//! as `value` and `on`. A change of that reaction's `on` prop wins over the
//! local flip. A surface that does not listen draws the parts and does
//! nothing on a click.

use serde_json::{Value, json};
use aiden_i18n::tr;
use aiden_term::{Node, surface::Derived};
use aiden_ui::{Document, EventKind, NodeId, PointerButton, Tag};
use aiden_studio_icons::Icon;

use crate::{
	icons,
	kinds::chips,
	props::Props,
	view::{self, Cx, LocalKey, Mounted, Pass, State, local_key},
};

/// One reaction as the program sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Reaction {
	/// The emoji or glyph (`♥`, `👍`), also the reaction's identity.
	text:  String,
	/// How many reacted, the local user included when `on`.
	count: usize,
	/// The local user reacted.
	on:    bool,
}

/// One action of the hover row.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Action {
	/// The act it sends.
	act:   String,
	/// The icon name given (else the act's default).
	icon:  Option<String>,
	/// The tooltip and accessible name.
	title: String,
}

/// A drawn message.
#[derive(Default)]
struct Msg {
	/// The avatar child's slot.
	pic:       Option<NodeId>,
	/// The continued row's time in the gutter.
	stamp:     Option<NodeId>,
	/// The header row.
	head:      Option<NodeId>,
	/// The author's name.
	author:    Option<NodeId>,
	/// The time.
	time:      Option<NodeId>,
	/// The body (children slot).
	body:      Option<NodeId>,
	/// The reaction chips' row.
	reacts:    Option<NodeId>,
	/// The footer: actions and status.
	foot:      Option<NodeId>,
	/// The actions' row.
	acts:      Option<NodeId>,
	/// The status line.
	status:    Option<NodeId>,
	/// The node's sibling-scoped local-state identity.
	key:       LocalKey<'static>,
	/// The reactions as the program last sent them.
	reactions: Vec<Reaction>,
	/// The actions drawn.
	actions:   Vec<Action>,
	/// Props epoch last patched.
	props:     Derived<()>,
}

/// Builds or patches a `message` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	if pass.first {
		build(cx, node.id(), m);
	}
	let p = Props(node.props());
	let avatar = match p.get("avatar") {
		Some(Value::String(id)) if node.children().iter().any(|c| **c == **id) => Some(id.clone()),
		_ => None,
	};
	let epoch = cx.doc().node_epoch(node);
	let force = cx.st.look.force;
	let props_due = {
		let s = m.state::<Msg>();
		if force {
			s.props.clear();
		}
		if s.props.get(epoch).is_none() {
			s.props.set(epoch, ());
			true
		} else {
			false
		}
	};
	if props_due {
		patch(cx, node, m, p, avatar.is_some());
	}
	// Children: the avatar into its slot, the rest into the body.
	let (pic, body) = {
		let s = m.state::<Msg>();
		(s.pic, s.body)
	};
	let mut kids = Vec::new();
	if let Some(pic) = pic {
		// Without an avatar child the slot empties (the old one goes).
		kids.extend(cx.place_children(pic, avatar.as_slice()));
	}
	let rest: Vec<&str> = node
		.children()
		.iter()
		.map(|id| &**id)
		.filter(|id| avatar.as_deref() != Some(*id))
		.collect();
	if let Some(body) = body {
		kids.extend(cx.place_children(body, &rest));
		cx.ui.toggle_class(body, "sf-hidden", rest.is_empty());
	}
	m.kids = kids;
	m.slot = body;
}

/// Mounts the message's parts and their handlers.
fn build(cx: &mut Cx<'_>, id: &str, m: &mut Mounted) {
	let ui = &mut *cx.ui;
	let el = m.el;
	ui.set_attr(el, "role", "article");
	let av = part(ui, el, Tag::Div, "sf-msg-av");
	let pic = part(ui, av, Tag::Div, "sf-msg-pic");
	let stamp = part(ui, av, Tag::Span, "sf-msg-stamp");
	ui.set_attr(stamp, "aria-hidden", "true");
	let head = part(ui, el, Tag::Div, "sf-msg-head");
	let author = part(ui, head, Tag::Span, "sf-msg-author");
	let time = part(ui, head, Tag::Span, "sf-msg-time");
	let body = part(ui, el, Tag::Div, "sf-msg-body");
	let reacts = part(ui, el, Tag::Div, "sf-msg-reacts");
	ui.set_attr(reacts, "role", "group");
	ui.set_attr(reacts, "aria-label", tr!("message.reactions"));
	let foot = part(ui, el, Tag::Div, "sf-msg-foot");
	let acts = part(ui, foot, Tag::Div, "sf-msg-acts");
	ui.set_attr(acts, "role", "toolbar");
	ui.set_attr(acts, "aria-label", tr!("message.message_actions"));
	let status = part(ui, foot, Tag::Span, "sf-msg-status");
	for hidden in [head, reacts, foot, acts, status] {
		ui.add_class(hidden, "sf-hidden");
	}
	m.state = Some(Box::new(Msg {
		pic: Some(pic),
		stamp: Some(stamp),
		head: Some(head),
		author: Some(author),
		time: Some(time),
		body: Some(body),
		reacts: Some(reacts),
		foot: Some(foot),
		acts: Some(acts),
		status: Some(status),
		..Msg::default()
	}));
	// Pointer-only parts: a press leaves the keys with the program.
	for row in [reacts, acts] {
		cx.on(row, EventKind::PointerDown, |_: &mut State, _ui, ev| {
			if ev.button == PointerButton::Primary {
				ev.keep_focus();
			}
		});
	}
	let key = id.to_owned();
	cx.on(reacts, EventKind::Click, move |st: &mut State, ui, ev| {
		let Some(chip) = ui.closest(ev.target, ".sf-msg-react") else {
			return;
		};
		ev.stop();
		react(st, ui, &key, chip);
	});
	let key = id.to_owned();
	cx.on(acts, EventKind::Click, move |st: &mut State, ui, ev| {
		let Some(button) = ui.closest(ev.target, ".sf-msg-act") else {
			return;
		};
		ev.stop();
		let Some(act) = ui
			.attr(button, "data-act")
			.and_then(|v| v.text())
			.map(|a| a.into_owned())
		else {
			return;
		};
		if st.host.listens {
			view::run_action(st, ui, &key, &act, ev);
		}
	});
}

/// Applies `node`'s props to its drawn parts.
fn patch(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, p: Props<'_>, avatar: bool) {
	let el = m.el;
	let variant = match p.str("variant") {
		Some("bubble") => "bubble",
		Some("flat") => "flat",
		_ => "auto",
	};
	let side = if p.str("side") == Some("end") {
		"end"
	} else {
		"start"
	};
	let continued = p.flag("continued");
	let pending = p.flag("pending");
	let author = p.str("author").unwrap_or_default();
	let time = p.str("time").unwrap_or_default();
	let status = p.str("status").unwrap_or_default();
	let reactions = reactions(p);
	let actions = actions(p);
	let ui = &mut *cx.ui;
	ui.set_attr(el, "data-variant", variant);
	ui.set_attr(el, "data-side", side);
	ui.toggle_class(el, "continued", continued);
	ui.toggle_class(el, "has-av", avatar);
	ui.toggle_class(el, "reveal", p.str("reveal") == Some("always"));
	ui.toggle_class(el, "pending", pending);
	let s = m.state::<Msg>();
	s.key = local_key(node).into_owned();
	let (Some(head), Some(author_el), Some(time_el), Some(stamp)) =
		(s.head, s.author, s.time, s.stamp)
	else {
		return;
	};
	set_text(ui, author_el, author);
	set_text(ui, time_el, time);
	set_text(ui, stamp, time);
	ui.toggle_class(author_el, "sf-hidden", author.is_empty());
	ui.toggle_class(time_el, "sf-hidden", time.is_empty());
	// The local user's own messages carry no header outside the flat rows:
	// their time shows in the footer when no status takes its place.
	let headless = continued || (side == "end" && variant != "flat");
	ui.toggle_class(head, "sf-hidden", headless || (author.is_empty() && time.is_empty()));
	let status = if status.is_empty() && side == "end" && variant != "flat" {
		time
	} else {
		status
	};
	if let Some(status_el) = s.status {
		set_text(ui, status_el, status);
		ui.toggle_class(status_el, "sf-hidden", status.is_empty());
		ui.toggle_class(status_el, "sf-fx-shimmer", pending && !status.is_empty());
	}
	if s.actions != actions
		&& let Some(acts) = s.acts
	{
		draw_actions(ui, acts, &actions);
		ui.toggle_class(acts, "sf-hidden", actions.is_empty());
		s.actions = actions;
	}
	if let Some(foot) = s.foot {
		ui.toggle_class(foot, "sf-hidden", s.actions.is_empty() && status.is_empty());
	}
	// The program's change of a reaction's `on` wins over the user's flip.
	for r in &reactions {
		let was = s
			.reactions
			.iter()
			.find(|old| old.text == r.text)
			.map(|old| old.on);
		if was.is_some_and(|was| was != r.on) {
			cx.st.local.checks.remove(&s.key.part(&r.text));
		}
	}
	s.reactions = reactions;
	if let Some(reacts) = s.reacts {
		draw_reactions(cx.ui, &cx.st.local.checks, reacts, &s.key, &s.reactions);
	}
}

/// The `reactions` prop: entries without text are dropped.
fn reactions(p: Props<'_>) -> Vec<Reaction> {
	p.arr("reactions")
		.iter()
		.filter_map(|r| {
			let r = Props(r.as_object()?);
			let text = r.str("text").filter(|t| !t.is_empty())?;
			Some(Reaction {
				text:  text.to_owned(),
				count: r.count("count").unwrap_or(0),
				on:    r.flag("on"),
			})
		})
		.collect()
}

/// The `actions` prop: entries without an act are dropped.
fn actions(p: Props<'_>) -> Vec<Action> {
	p.arr("actions")
		.iter()
		.filter_map(|a| {
			let a = Props(a.as_object()?);
			let act = a.str("act").filter(|t| !t.is_empty())?;
			Some(Action {
				act:   act.to_owned(),
				icon:  a.str("icon").map(str::to_owned),
				title: a.str("title").map_or_else(|| label(act), str::to_owned),
			})
		})
		.collect()
}

/// The icon an act shows without one of its own.
fn default_icon(act: &str) -> Icon {
	match act {
		"copy" => Icon::Copy,
		"retry" | "regenerate" | "refresh" => Icon::Refresh,
		"edit" => Icon::Pen,
		"share" => Icon::Share,
		"rewind" => Icon::Rewind,
		_ => Icon::More,
	}
}

/// An act's tooltip without a `title`: the act, capitalized (`retry` →
/// `Retry`).
fn label(act: &str) -> String {
	let mut chars = act.chars();
	chars.next().map_or_default(|first| {
		first
			.to_uppercase()
			.chain(chars.map(|c| if c == '-' || c == '_' { ' ' } else { c }))
			.collect()
	})
}

/// Draws the action buttons into `row`.
fn draw_actions(ui: &mut Document, row: NodeId, actions: &[Action]) {
	ui.reconcile_children(
		row,
		actions.iter().enumerate().map(|(i, a)| (row, i, a)),
		|ui, parent, _, a| {
			let button = part(ui, parent, Tag::Button, "sf-msg-act");
			ui.set_attr(button, "data-act", a.act.clone());
			ui.set_attr(button, "title", a.title.clone());
			ui.set_attr(button, "aria-label", a.title.clone());
			let icon = a
				.icon
				.as_deref()
				.and_then(icons::named)
				.unwrap_or_else(|| default_icon(&a.act));
			chips::append_icon(ui, button, icon);
			button
		},
		|ui, button, _, a| {
			ui.set_attr(button, "data-act", a.act.clone());
			ui.set_attr(button, "title", a.title.clone());
			ui.set_attr(button, "aria-label", a.title.clone());
			let icon = a
				.icon
				.as_deref()
				.and_then(icons::named)
				.unwrap_or_else(|| default_icon(&a.act));
			chips::set_icon(ui, button, Some(icon));
		},
	);
}

/// Draws the reaction chips into `row`, each as the user's local flip (else
/// the program) has it.
fn draw_reactions(
	ui: &mut Document,
	checks: &view::LocalState,
	row: NodeId,
	key: &LocalKey<'_>,
	reactions: &[Reaction],
) {
	ui.toggle_class(row, "sf-hidden", reactions.is_empty());
	ui.reconcile_children(
		row,
		reactions.iter().enumerate().map(|(i, r)| {
			let on = checks.get(&key.part(&r.text)).copied().unwrap_or(r.on);
			(row, i, (r, on))
		}),
		|ui, parent, &i, (r, on)| {
			let chip = part(ui, parent, Tag::Button, "sf-msg-react");
			ui.set_attr(chip, "data-i", i);
			let emoji = part(ui, chip, Tag::Span, "sf-msg-emoji");
			ui.append_text(emoji, &r.text);
			let count = part(ui, chip, Tag::Span, "sf-msg-count");
			draw_chip(ui, chip, count, &r.text, shown_count(r, *on), *on);
			chip
		},
		|ui, chip, &i, (r, on)| {
			ui.set_attr(chip, "data-i", i);
			let kids = ui.children(chip);
			let (emoji, count) = (kids[0], kids[1]);
			set_text(ui, emoji, &r.text);
			draw_chip(ui, chip, count, &r.text, shown_count(r, *on), *on);
		},
	);
}

/// The count chip `r` shows while the user's flip has it `on`: the
/// program's, one more or one less for a flip it has not heard yet.
const fn shown_count(r: &Reaction, on: bool) -> usize {
	match (r.on, on) {
		(false, true) => r.count + 1,
		(true, false) => r.count.saturating_sub(1),
		_ => r.count,
	}
}

/// Draws chip `chip` (its count element `count`) on or off at `n`.
fn draw_chip(ui: &mut Document, chip: NodeId, count: NodeId, text: &str, n: usize, on: bool) {
	ui.toggle_class(chip, "on", on);
	ui.set_attr(chip, "aria-pressed", if on { "true" } else { "false" });
	ui.set_attr(chip, "aria-label", format!("{text} {n}"));
	set_text(ui, count, &if n > 0 { n.to_string() } else { String::new() });
	ui.toggle_class(count, "sf-hidden", n == 0);
}

/// A click on reaction chip `chip` of message `id`: flips it at once,
/// remembers the flip and tells the program.
fn react(st: &mut State, ui: &mut Document, id: &str, chip: NodeId) {
	if !st.host.listens {
		return;
	}
	let Some(i) = ui
		.attr(chip, "data-i")
		.and_then(|v| v.text())
		.and_then(|v| v.parse::<usize>().ok())
	else {
		return;
	};
	let Some((key, r)) = st
		.nodes
		.get(id)
		.and_then(|m| m.get::<Msg>())
		.and_then(|s| Some((s.key.clone(), s.reactions.get(i)?.clone())))
	else {
		return;
	};
	let chip_key = key.part(&r.text);
	let on = !st.local.checks.get(&chip_key).copied().unwrap_or(r.on);
	let Some(&count) = ui.children(chip).get(1) else {
		return;
	};
	draw_chip(ui, chip, count, &r.text, shown_count(&r, on), on);
	st.local.checks.insert(chip_key, on);
	st.event(json!({ "ev": "change", "id": id, "value": r.text, "on": on }));
	st.dirty = true;
}

/// Appends a `<tag>.<class>` to `parent`.
fn part(ui: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let el = ui.create(tag);
	ui.add_class(el, class);
	ui.append(parent, el);
	el
}

/// Sets `el`'s text when it differs.
fn set_text(ui: &mut Document, el: NodeId, text: &str) {
	if ui.text_content(el) != text {
		ui.set_text(el, text);
	}
}
