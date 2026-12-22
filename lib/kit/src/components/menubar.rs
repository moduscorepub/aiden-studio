//! Keyboard navigation for host-owned menu bars.

use std::rc::Rc;

use aiden_ui::{Document, EventKind, Key, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`MenuBar`] component sheet (`:host`/`::part`).
pub const MENUBAR_SHEET: Sheet = sheet!("kit-menubar.css", "../../styles/menubar.css");

/// Action emitted by [`MenuBar`] when a menu bar title is activated via
/// keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuBarAction {
	/// Open the menu associated with this title node.
	Open(NodeId),
}

struct MenuBarKeys;
struct MenuBarOpen(Rc<dyn Fn(&mut Document, NodeId)>);

fn dispatch_menubar_open(doc: &mut Document, root: NodeId, action: &MenuBarAction) -> bool {
	let MenuBarAction::Open(title) = *action;
	let Some(open) = doc.state::<MenuBarOpen>(root).map(|s| Rc::clone(&s.0)) else {
		return false;
	};
	open(doc, title);
	true
}

/// A menu bar whose titles and popovers are supplied by its host.
pub struct MenuBar;

impl MenuBar {
	/// Marks a host-created title as a menu button and a member of this bar.
	pub fn title(doc: &mut Document, title: NodeId, first: bool) {
		doc.set_attr(title, "role", "menuitem");
		doc.set_attr(title, "aria-haspopup", "menu");
		doc.set_attr(title, "part", "title");
		doc.set_attr(title, "tabindex", if first { "0" } else { "-1" });
		doc.set_attr(title, "data-menubar-title", "true");
	}

	/// Attaches roving horizontal navigation and emits [`MenuBarAction::Open`]
	/// on activation.
	///
	/// The host marks the bar `.open` while a popup is shown; arrow navigation
	/// then switches the open popup. The host owns popup and pointer
	/// interaction.
	pub fn attach(doc: &mut Document, root: NodeId) {
		doc.attach_component::<MenuBar>(root, ());
		doc.set_attr(root, "role", "menubar");
		doc.bind_event::<MenuBarKeys, _>(root, EventKind::KeyDown, move |doc, ev| {
			if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
				return;
			}
			let mut stack: Vec<_> = doc.children(root).iter().rev().copied().collect();
			let mut titles = Vec::new();
			while let Some(node) = stack.pop() {
				if doc.attr(node, "data-menubar-title").is_some() {
					titles.push(node);
				} else {
					stack.extend(doc.children(node).iter().rev().copied());
				}
			}
			let Some(index) = titles.iter().position(|&n| n == ev.target) else {
				return;
			};
			match ev.key {
				Some(Key::Left | Key::Right) => {
					let next = if ev.key == Some(Key::Right) {
						(index + 1) % titles.len()
					} else {
						(index + titles.len() - 1) % titles.len()
					};
					for (i, &title) in titles.iter().enumerate() {
						doc.set_attr(title, "tabindex", if i == next { "0" } else { "-1" });
					}
					doc.focus(titles[next]);
					if doc.has_class(root, "open") {
						doc.emit(root, MenuBarAction::Open(titles[next]));
					}
				},
				Some(Key::Down | Key::Enter) => {
					doc.emit(root, MenuBarAction::Open(titles[index]));
				},
				_ => return,
			}
			ev.prevent();
			ev.stop();
		});
	}

	/// Attaches roving horizontal navigation and calls `open` on activation.
	pub fn attach_with(
		doc: &mut Document,
		root: NodeId,
		open: impl Fn(&mut Document, NodeId) + 'static,
	) {
		Self::attach(doc, root);
		doc.set_state(root, MenuBarOpen(Rc::new(open)));
		doc.receive_action::<MenuBarAction>(root, dispatch_menubar_open);
	}
}

impl RetainedComponent for MenuBar {
	type Action = MenuBarAction;
	type Props<'a> = ();
	type State = ();

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("menubar", &MENUBAR_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, (): ()) -> (NodeId, ()) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		Self::attach(doc, root);
		(root, ())
	}

	fn patch(_doc: &mut Document, _root: NodeId, _state: &mut (), (): ()) {}
}
