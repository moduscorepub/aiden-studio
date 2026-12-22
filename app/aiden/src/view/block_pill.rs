//! The blocks' action pill on the phone (`styles/block-pill.css`): the one
//! place a block's next action lives.
//!
//! A 56px floating glass capsule at the foot of a data or tool block
//! (SQLite, notebook, board, processes), where omp's folded composer sits
//! in a chat. It holds up to three quiet buttons and one white primary pill
//! (Run SQL, + Record, Run, + Card, Mark done, Quit…); everything else goes
//! into the block's ⋯ sheet, long-press menus and swipe actions. The content
//! scrolls under it: a block pads its scroller's foot by `--bp-clear`.
//!
//! Over it, the change capsule ([`capsule`]) buds out while something waits
//! to be committed (an unwritten SQLite edit, unsaved pragmas): it names the
//! change, offers Undo (later Revert…) and carries the commit pill (Write,
//! Save); in the error tone it keeps the failure's message.
//!
//! The desktop never shows either (`display: none` outside `html.tn-phone`).
//! Its buttons carry the touch press feel ([`super::touch`]) and play no
//! haptic of their own: the action's outcome does.

use std::rc::Rc;

use aiden_i18n::tr;
use aiden_ui::{Document, EventKind, NodeId, PointerButton, RetainedComponent, Tag, ui};
use aiden_studio_icons::Icon;

/// Shared by the block hosts, including the process table's Luau toolbar.
/// Their scrollers inherit `--bp-clear` and can style their own controls.
pub(super) const BLOCK_PILL: aiden_ui::Sheet = aiden_ui::sheet!("../../styles/block-pill.css");

/// What a press on an action does.
type Press = Rc<dyn Fn(&mut Document)>;

/// The pill a block mounted ([`mount`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Pill {
	/// `.bp`: the dock holding the capsule over the pill.
	pub root: NodeId,
	/// `.bp-pill`: anchor for block menus and measurements.
	pub pill: NodeId,
}

/// One action in the pill: a quiet button, or the white primary pill.
pub struct Act {
	/// What it says (a quiet button with an icon may say nothing: then the
	/// label is its accessible name).
	label:   String,
	/// Its glyph.
	icon:    Option<Icon>,
	/// Shown as an icon alone (the label names it for assistive tech).
	bare:    bool,
	/// The white primary pill.
	primary: bool,
	/// A status line, not a button ("Updated live"): dim, at the far end.
	note:    bool,
	/// A timer's extra class and spoken duration, without live announcements.
	timer:   Option<(&'static str, String)>,
	/// Busy: the primary pill shows its label dimmed and ignores presses.
	busy:    bool,
	/// Can't be pressed now.
	off:     bool,
	/// `data-key`, for scenarios and goldens.
	key:     Option<String>,
	/// What a tap does.
	click:   Option<Press>,
	/// What a long press (a secondary press) does.
	hold:    Option<Press>,
}

impl Act {
	/// A quiet action saying `label`.
	pub fn new(label: impl Into<String>) -> Self {
		Self {
			label:   label.into(),
			icon:    None,
			bare:    false,
			primary: false,
			note:    false,
			timer:   None,
			busy:    false,
			off:     false,
			key:     None,
			click:   None,
			hold:    None,
		}
	}

	/// A status line saying `text`: not a button, dim, at the far end
	/// before the primary pill.
	pub fn note(text: impl Into<String>) -> Self {
		Self { note: true, ..Self::new(text) }
	}

	/// A clock note. Its accessible duration is available on demand, not
	/// spoken again every time it ticks.
	pub fn timer(text: String, class: &'static str, duration: String) -> Self {
		Self { timer: Some((class, duration)), ..Self::note(text) }
	}

	/// Leads with `icon`.
	pub const fn icon(mut self, icon: Icon) -> Self {
		self.icon = Some(icon);
		self
	}

	/// Shows the icon alone; the label stays its accessible name.
	pub const fn bare(mut self) -> Self {
		self.bare = true;
		self
	}

	/// The white primary pill (one per pill; it sits last).
	pub const fn primary(mut self) -> Self {
		self.primary = true;
		self
	}

	/// Busy: dimmed, ignoring presses (Write while it writes).
	pub const fn busy(mut self, busy: bool) -> Self {
		self.busy = busy;
		self
	}

	/// Disabled when `off`.
	pub const fn off(mut self, off: bool) -> Self {
		self.off = off;
		self
	}

	/// Its `data-key`.
	pub fn key(mut self, key: impl Into<String>) -> Self {
		self.key = Some(key.into());
		self
	}

	/// What a tap does.
	pub fn on_click(mut self, f: impl Fn(&mut Document) + 'static) -> Self {
		self.click = Some(Rc::new(f));
		self
	}

	/// What a long press does (Run's options).
	pub fn on_hold(mut self, f: impl Fn(&mut Document) + 'static) -> Self {
		self.hold = Some(Rc::new(f));
		self
	}

	fn identity(&self) -> String {
		self.key.as_ref().unwrap_or(&self.label).clone()
	}
}

/// The action and both of its callbacks follow the button's display key.
struct PillButton;

#[derive(Clone, Copy)]
enum Invoke {
	Tap,
	Hold,
}

impl RetainedComponent for PillButton {
	type Action = Invoke;
	type Props<'a> = Act;
	type State = Act;

	fn mount(doc: &mut Document, parent: NodeId, act: Act) -> (NodeId, Act) {
		let node = doc.create(Tag::Button);
		doc.append(parent, node);
		(node, act)
	}

	fn patch(_: &mut Document, _: NodeId, state: &mut Act, act: Act) {
		*state = act;
	}

	fn render(doc: &mut Document, node: NodeId, act: &mut Act) {
		let bare = act.bare && act.icon.is_some();
		let disabled = act.off || act.busy;
		let hold = !disabled && act.hold.is_some();
		ui!(patch doc, node =>
			<button class="tp-press tp-btn" type="button" class:bp-go={act.primary}
				class:bp-act={!act.primary} class:bare={bare} class:busy={act.busy}
				class:bp-hold={hold} aria-label={act.label.as_str()} data-key={act.key.as_deref()}
				aria-busy={act.busy.then_some("true")} disabled={disabled.then_some(true)}
				on:click={Invoke::Tap}
				on:pointerdown={move |doc, ev| {
					if hold && ev.button == PointerButton::Secondary {
						ev.prevent();
						ev.stop();
						doc.emit(ev.current, Invoke::Hold);
					}
				}}>
				if let Some(icon) = act.icon {
					<i:{icon} aria-hidden="true"/>
				}
				if !bare {
					<span class="bp-l">{act.label.as_str()}</span>
				}
			</button>
		);
	}

	fn action(doc: &mut Document, _: NodeId, act: &mut Act, invoke: &Invoke) -> bool {
		let press = match invoke {
			Invoke::Tap => &act.click,
			Invoke::Hold => &act.hold,
		};
		if !act.off
			&& !act.busy
			&& let Some(f) = press
		{
			f(doc);
		}
		true
	}
}

/// What the change capsule says and offers.
pub struct Capsule {
	/// The change it names ("Salt Drift (Live)", "2 pragmas").
	pub text:   String,
	/// A line under it (`name · tracks · 1 unsaved`), shown when there
	/// is no error.
	pub sub:    Option<String>,
	/// SQLite's message after a failed commit: the error tone.
	pub error:  Option<String>,
	/// The quiet button (Undo, Revert…, Reset) and what it does.
	pub undo:   Option<(String, Press)>,
	/// The commit pill (Write, Save) and what it does.
	pub commit: Option<(String, Press)>,
	/// The commit runs: its pill is busy.
	pub busy:   bool,
}

impl Capsule {
	/// A capsule naming `text`, offering nothing yet.
	pub fn new(text: impl Into<String>) -> Self {
		Self {
			text:   text.into(),
			sub:    None,
			error:  None,
			undo:   None,
			commit: None,
			busy:   false,
		}
	}

	/// The line under the text.
	#[expect(
		clippy::should_implement_trait,
		reason = "a builder setter for the sub line, not subtraction"
	)]
	pub fn sub(mut self, sub: impl Into<String>) -> Self {
		self.sub = Some(sub.into());
		self
	}

	/// The quiet button `label` doing `f`.
	pub fn undo(mut self, label: impl Into<String>, f: impl Fn(&mut Document) + 'static) -> Self {
		self.undo = Some((label.into(), Rc::new(f)));
		self
	}

	/// The commit pill `label` doing `f`.
	pub fn commit(mut self, label: impl Into<String>, f: impl Fn(&mut Document) + 'static) -> Self {
		self.commit = Some((label.into(), Rc::new(f)));
		self
	}

	/// The commit failed with `message`.
	pub fn error(mut self, message: impl Into<String>) -> Self {
		self.error = Some(message.into());
		self
	}

	/// The commit runs.
	pub const fn busy(mut self, busy: bool) -> Self {
		self.busy = busy;
		self
	}
}

/// Mounts an empty pill at the foot of `parent` (a block's root, which
/// must be positioned); fill it with [`set`].
pub fn mount(ui: &mut Document, parent: NodeId) -> Pill {
	let root = ui!(retain ui, parent =>
		<div class="bp" role="toolbar" aria-label={tr!("phone.block_pill.actions")}/>
	);
	let cap = capsule_slot(ui, root);
	let pill = ui!(retain ui, root => <div class="bp-pill"/>);
	ui.on_event(cap, EventKind::AnimationEnd, |doc, ev| {
		if ev.animation.as_deref() == Some("bpBud") {
			doc.remove_class(ev.current, "bp-bud");
		}
	});
	Pill { root, pill }
}

fn capsule_slot(doc: &mut Document, root: NodeId) -> NodeId {
	ui!(retain doc, root => <div class="bp-cap" role="status" hidden/>)
}

/// Replaces the pill's actions with `acts` (at most four: the quiet ones,
/// then the primary). Call it when what the block offers changes.
pub fn set(ui: &mut Document, pill: Pill, mut acts: Vec<Act>) {
	debug_assert!(acts.len() <= 4, "the action pill holds at most four actions");
	ui.toggle_class(pill.root, "empty", acts.is_empty());
	acts.sort_by_key(|a| (a.note || a.primary, a.primary));
	let quiet = acts.partition_point(|a| !a.note && !a.primary);
	let notes = acts.partition_point(|a| !a.primary) - quiet;
	let gap = quiet < acts.len();
	let mut actions = acts.into_iter();
	ui!(patch ui, pill.pill =>
		<div class="bp-pill">
			for act in actions.by_ref().take(quiet), key = act.identity() {
				<PillButton props={act}/>
			}
			if gap {
				<span class="bp-gap"/>
			}
			for (i, note) in actions.by_ref().take(notes).enumerate(), key = i {
				<span class="bp-note" class={note.timer.as_ref().map_or("", |t| t.0)}
					role="status" aria-live={note.timer.is_some().then_some("off")}
					aria-label={note.timer.as_ref().map(|t| t.1.as_str())}>{note.label}</span>
			}
			for act in actions, key = act.identity() {
				<PillButton props={act}/>
			}
		</div>
	);
}

/// Shows the change capsule `cap` over the pill, or hides it (`None`); it
/// buds out of the pill as it shows.
pub fn capsule(ui: &mut Document, pill: Pill, cap: Option<Capsule>) {
	let node = capsule_slot(ui, pill.root);
	let pending = cap.is_some();
	if pending && !ui.has_class(pill.root, "pending") {
		ui.add_class(node, "bp-bud");
	} else if !pending {
		ui.remove_class(node, "bp-bud");
	}
	ui.toggle_class(pill.root, "pending", pending);
	ui!(patch ui, node =>
		<div class="bp-cap" hidden={(!pending).then_some(true)}
			class:bad={cap.as_ref().is_some_and(|c| c.error.is_some())}>
			if let Some(c) = cap {
				<span class="bp-cap-t">
					<span class="bp-cap-l">{c.text}</span>
					if let Some(line) = c.error.or(c.sub) {
						<span class="bp-cap-e">{line}</span>
					}
				</span>
				if let Some((label, click)) = c.undo {
					<PillButton props={Act { click: Some(click), ..Act::new(label).key("undo") }}/>
				}
				if let Some((label, click)) = c.commit {
					<PillButton props={Act {
						click: Some(click),
						..Act::new(label).key("commit").primary().busy(c.busy)
					}}/>
				}
			}
		</div>
	);
}
