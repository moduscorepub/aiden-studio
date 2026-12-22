//! Host-built popups a restricted UI asks for by data, never by markup: an
//! anchored menu and a confirmation alert. The host draws them with the
//! kit's menu and alert vocabulary (`.pop`/`.mi`/`.sep`, `.mdl-layer.alert`)
//! on the engine's top layer, owns their focus, keyboard and dismissal, and
//! answers with one typed event at the anchor key: `menu` with the chosen
//! id (`""` when dismissed) or `confirm` with `confirm`/`cancel`. One popup
//! per instance; opening another, or retiring the anchor, cancels the first.
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use aiden_kit::popup::{
	AlertSpec, MenuItemSpec, MenuRow, MenuSpec, PopupAction, PopupHandle, PopupPlace,
};
use aiden_ui::{
	Document, NodeId,
	gfx::Vec2,
	placement::Side,
	top_layer::{Anchor, AnchorPlacement, InputTrap, LayerTier},
};

use super::{Tree, UiEvent, emit, input::NAME_LIMIT};

/// Most rows one menu may hold.
const MENU_ROWS: usize = 64;
/// Longest label, detail or message.
const TEXT_LIMIT: usize = 1024;

/// One menu row; an empty `id` is a separator.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuEntry {
	/// What the result names.
	pub id:          String,
	/// The row's text.
	pub label:       String,
	/// A keymap chord shown as keycaps (display only).
	pub keys:        String,
	/// Shown dimmed and skipped.
	pub disabled:    bool,
	/// Drawn as destructive.
	pub destructive: bool,
}

/// A confirmation alert.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Confirm {
	/// The question.
	pub title:          String,
	/// What follows from it.
	pub message:        String,
	/// The confirming button's label.
	pub confirm:        String,
	/// The cancelling button's label.
	pub cancel:         String,
	/// The confirming button is destructive.
	pub destructive:    bool,
	/// Return and the initial focus go to Cancel instead of the confirming
	/// button.
	pub default_cancel: bool,
}

/// What a script asked to pop up at a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Popup {
	/// A menu below the key's node, or at a viewport point.
	Menu {
		/// Viewport CSS px (a context menu at the pointer).
		at:     Option<(i32, i32)>,
		/// Rows.
		items:  Vec<MenuEntry>,
		/// The row focused first (the first enabled one otherwise).
		select: Option<String>,
	},
	/// A modal alert.
	Confirm(Confirm),
}
impl Popup {
	/// Reject what no host should draw.
	pub(crate) fn check(&self) -> Result<(), String> {
		let text = |s: &str| s.len() <= TEXT_LIMIT;
		let ok = match self {
			Self::Menu { items, select, .. } => {
				items.len() <= MENU_ROWS
					&& items.iter().any(|i| !i.id.is_empty() && !i.disabled)
					&& items
						.iter()
						.all(|i| i.id.len() <= NAME_LIMIT && text(&i.label) && i.keys.len() <= NAME_LIMIT)
					&& select.as_ref().is_none_or(|s| s.len() <= NAME_LIMIT)
			},
			Self::Confirm(c) => {
				!c.title.is_empty()
					&& !c.confirm.is_empty()
					&& !c.cancel.is_empty()
					&& [&c.title, &c.message, &c.confirm, &c.cancel]
						.iter()
						.all(|s| text(s))
			},
		};
		ok.then_some(()).ok_or_else(|| "invalid UI popup".into())
	}

	/// Bytes charged to the operation budget.
	#[cfg(native)]
	pub(crate) fn cost(&self) -> usize {
		match self {
			Self::Menu { items, .. } => items
				.iter()
				.map(|i| 16 + i.id.len() + i.label.len() + i.keys.len())
				.sum(),
			Self::Confirm(c) => c.title.len() + c.message.len() + c.confirm.len() + c.cancel.len(),
		}
	}
}

/// The open popup of an instance (state on its root).
struct Open {
	root:   NodeId,
	anchor: NodeId,
	handle: PopupHandle,
	key:    Rc<str>,
	name:   &'static str,
}

/// How an instance answers its open popup (state on its root while one is
/// open): the popup's typed [`PopupAction`] maps to the instance's `menu` or
/// `confirm` event.
struct Answer(Rc<dyn Fn(&mut Document, PopupAction)>);

/// Delivers an open popup's typed answer to the instance that opened it
/// (registered once per instance by [`Tree::mount`]).
pub(super) fn on_popup_action(doc: &mut Document, node: NodeId, action: &PopupAction) -> bool {
	let Some(answer) = doc.state::<Answer>(node).map(|a| Rc::clone(&a.0)) else {
		return false;
	};
	answer(doc, action.clone());
	true
}

impl Tree {
	/// Open `popup` for the node at `key`, cancelling any open one.
	pub(super) fn popup(&self, doc: &mut Document, key: &str, popup: &Popup) -> Result<(), String> {
		popup.check()?;
		let anchor = self
			.node(key)
			.ok_or_else(|| format!("unknown UI key: {key}"))?;
		self.cancel_popup(doc, None);
		let host = self.root;
		let name = match popup {
			Popup::Menu { .. } => "menu",
			Popup::Confirm(_) => "confirm",
		};
		let base = PopupPlace {
			owner:   host,
			home:    host,
			tier:    LayerTier::Menu,
			trap:    InputTrap::OverStage,
			place:   None,
			invoker: None,
			confine: None,
		};
		// Where focus goes back to once the popup answers: what had it as the
		// popup opened, else the anchor.
		let back = doc.focused().unwrap_or(anchor);
		// Kit draws and drives the popup; the instance only hears its answer.
		let handle = match popup {
			Popup::Menu { at, items, select } => {
				let rows: Vec<MenuItemSpec> = items
					.iter()
					.map(|item| {
						if item.id.is_empty() {
							return MenuItemSpec::Separator;
						}
						MenuItemSpec::Row(MenuRow {
							key: item.id.clone(),
							label: item.label.clone(),
							keys: (!item.keys.is_empty()).then(|| item.keys.clone()),
							disabled: item.disabled,
							danger: item.destructive,
							..MenuRow::default()
						})
					})
					.collect();
				let placement = match at {
					Some((x, y)) => AnchorPlacement {
						anchor: Anchor::Point(Vec2::new(*x as f32, *y as f32)),
						prefer: Side::Below,
						gap:    0.0,
						margin: 8.0,
					},
					None => AnchorPlacement {
						anchor: Anchor::Node(anchor),
						prefer: Side::Below,
						gap:    4.0,
						margin: 8.0,
					},
				};
				let place = PopupPlace { place: Some(placement), invoker: Some(anchor), ..base };
				// The kit counts built rows: separators are not rows.
				let select = select
					.as_deref()
					.filter(|key| !key.is_empty())
					.and_then(|key| {
						items
							.iter()
							.filter(|item| !item.id.is_empty())
							.position(|item| item.id == key)
					});
				let spec = MenuSpec { items: rows, select, ..MenuSpec::default() };
				aiden_kit::popup::open_menu(doc, place, &spec)
			},
			Popup::Confirm(c) => {
				let alert = AlertSpec {
					title:          c.title.clone(),
					message:        c.message.clone(),
					confirm:        c.confirm.clone(),
					cancel:         c.cancel.clone(),
					danger:         c.destructive,
					default_cancel: c.default_cancel,
				};
				let place = PopupPlace { tier: LayerTier::Modal, trap: InputTrap::Modal, ..base };
				aiden_kit::popup::show_alert(doc, place, &alert)
			},
		};
		// The popup answers with a typed action at its owner; map it once to
		// the instance's event, then forget the popup.
		let key: Rc<str> = Rc::from(key);
		let (events, listener, answer_key) =
			(self.events.clone(), self.listener.clone(), Rc::clone(&key));
		let popup_root = handle.root;
		let answer = Rc::new(move |doc: &mut Document, action: PopupAction| {
			// Only choices answer: the dimmed scope's press is the host's own
			// policy (a replica form does nothing with it).
			let value = match action {
				PopupAction::Menu(key) => key,
				// A menu dismissed without a choice answers `""`, as one
				// closed by its own card does.
				PopupAction::MenuClosed => {
					if name == "menu" {
						String::new()
					} else {
						return;
					}
				},
				PopupAction::MenuHighlight(..) | PopupAction::BackdropPressed => return,
				PopupAction::Confirm => "confirm".to_owned(),
				PopupAction::Cancel => "cancel".to_owned(),
			};
			if doc.take_state::<Open>(host).is_none() {
				return;
			}
			// A menu answers before its closing exit hands focus back: give it
			// back first, so whatever the answer opens (a confirmation) returns
			// focus there too, never to the menu row leaving the document.
			if doc
				.focused()
				.is_some_and(|f| doc.inclusive_ancestors(f).any(|a| a == popup_root))
			{
				let to = if doc.contains(back) { back } else { anchor };
				if doc.contains(to) {
					doc.focus(to);
				}
			}
			let ev = UiEvent::named(&answer_key, name, &value);
			emit(doc, &events, &listener, &ev);
		});
		doc.set_state(host, Answer(answer));
		doc.set_state(host, Open { root: handle.root, anchor, handle, key, name });
		Ok(())
	}

	/// Cancel the open popup, or only the one anchored inside `gone`.
	/// Answers on the next turn: a patch is running the script.
	pub(super) fn cancel_popup(&self, doc: &mut Document, gone: Option<NodeId>) {
		let Some(open) = doc.state::<Open>(self.root) else {
			return;
		};
		let (root, anchor, handle) = (open.root, open.anchor, open.handle);
		let (key, name) = (Rc::clone(&open.key), open.name);
		if gone.is_some_and(|g| !doc.inclusive_ancestors(anchor).any(|a| a == g)) {
			return;
		}
		let cancelled = if doc.has_class(root, "pop") {
			""
		} else {
			"cancel"
		};
		doc.take_state::<Open>(self.root);
		doc.take_state::<Answer>(self.root);
		handle.close_silent(doc);
		let (events, listener) = (self.events.clone(), self.listener.clone());
		doc.after_for(self.root, 0.0, move |doc| {
			let ev = UiEvent::named(&key, name, cancelled);
			emit(doc, &events, &listener, &ev);
		});
	}
}
