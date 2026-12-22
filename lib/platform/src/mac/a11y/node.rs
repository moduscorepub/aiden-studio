use std::cell::Cell;

use accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Orientation, Role, TreeId};
use dispatch2::{DispatchQueue, MainThreadBound};
use objc2::{
	DefinedClass, MainThreadOnly, Message, define_class, msg_send,
	rc::{Retained, Weak},
	runtime::{AnyObject, Sel},
};
use objc2_app_kit::{
	NSAccessibilityElement, NSAccessibilityOrientation, NSAccessibilityRoleDescription, NSWindow,
};
use objc2_foundation::{
	MainThreadMarker, NSArray, NSAttributedString, NSNumber, NSObject, NSPoint, NSRange, NSRect,
	NSString, NSURL, ns_string,
};

use super::{
	AidenView,
	roles::{self, Value},
	text::{MISSING, Text},
	to_screen, to_view,
	tree::Tree,
};
use crate::Event;

pub(super) struct Ivars {
	view:  Weak<AidenView>,
	id:    NodeId,
	valid: Cell<bool>,
}
type Elements = Retained<NSArray<AidenA11yNode>>;

define_class!(
	// SAFETY: NSAccessibilityElement supports subclassing. The view and its
	// proxies are only used by AppKit on the main thread.
	#[unsafe(super(NSAccessibilityElement,NSObject))]
	#[thread_kind=MainThreadOnly]
	#[ivars=Ivars]
	pub(super) struct AidenA11yNode;

	// SAFETY: signatures and object ownership match the NSAccessibility
	// selectors; no borrowed Rust state escapes a selector.
	impl AidenA11yNode {
		#[unsafe(method(isAccessibilityElement))]
		fn element(&self) -> bool {
			self.read(|_, t, id, n| t.exposed(id, n)).unwrap_or(false)
		}

		#[unsafe(method(accessibilityNotifiesWhenDestroyed))]
		fn notifies(&self) -> bool {
			true
		}

		#[unsafe(method_id(accessibilityParent))]
		fn parent(&self) -> Option<Retained<AnyObject>> {
			self.read(|view, tree, id, _| {
				tree.exposed_parent(id).map_or_else(
					|| {
						// SAFETY: the live NSView is an AppKit accessibility
						// object, even when ignored in the exposed hierarchy.
						unsafe { objc2_app_kit::NSAccessibilityUnignoredAncestor(view) }
					},
					|id| Some(view.accessibility().proxy(view, id).into()),
				)
			})
			.flatten()
		}

		#[unsafe(method_id(accessibilityChildren))]
		fn children(&self) -> Option<Elements> {
			self.list(List::Children)
		}

		#[unsafe(method_id(accessibilityChildrenInNavigationOrder))]
		fn navigation(&self) -> Option<Elements> {
			self.list(List::Children)
		}

		#[unsafe(method_id(accessibilityWindow))]
		fn window(&self) -> Option<Retained<NSWindow>> {
			self.read(|v, _, _, _| v.window()).flatten()
		}

		#[unsafe(method_id(accessibilityTopLevelUIElement))]
		fn top_level(&self) -> Option<Retained<NSWindow>> {
			self.read(|v, _, _, _| v.window()).flatten()
		}

		#[unsafe(method(accessibilityFrame))]
		fn frame(&self) -> NSRect {
			self
				.read(|v, t, id, _| t.bounds(id).map(|r| to_screen(v, r)))
				.flatten()
				.unwrap_or(NSRect::ZERO)
		}

		#[unsafe(method_id(accessibilityHitTest:))]
		fn hit(&self, p: NSPoint) -> Option<Retained<Self>> {
			self
				.read_full(|v, t, id, _| {
					let mut p = to_view(v, p)?;
					if let Some(parent) = t.parent(id) {
						p = t.transform(parent).inverse() * p;
					}
					t.hit(id, p).map(|hit| v.accessibility().proxy(v, hit))
				})
				.flatten()
		}

		#[unsafe(method_id(accessibilityFocusedUIElement))]
		fn focused_node(&self) -> Option<Retained<Self>> {
			self
				.read(|v, t, _, _| t.focused().map(|id| v.accessibility().proxy(v, id)))
				.flatten()
		}

		#[unsafe(method_id(accessibilityRole))]
		fn role(&self) -> Option<Retained<NSString>> {
			self.attr(|n| Some(roles::role(n).retain()))
		}

		#[unsafe(method_id(accessibilitySubrole))]
		fn subrole(&self) -> Option<Retained<NSString>> {
			self.attr(|n| roles::subrole(n).map(Message::retain))
		}

		#[unsafe(method_id(accessibilityRoleDescription))]
		fn role_description(&self) -> Option<Retained<NSString>> {
			self.attr(|n| {
				n.role_description()
					.map(NSString::from_str)
					.or_else(|| NSAccessibilityRoleDescription(roles::role(n), roles::subrole(n)))
			})
		}

		#[unsafe(method_id(accessibilityTitle))]
		fn title(&self) -> Option<Retained<NSString>> {
			self.attr(|n| roles::title(n).map(NSString::from_str))
		}

		#[unsafe(method_id(accessibilityValue))]
		fn value(&self) -> Option<Retained<AnyObject>> {
			self.attr(|n| {
				Some(match roles::value(n)? {
					Value::Number(v) => NSNumber::new_f64(v).into(),
					Value::State(v) => NSNumber::new_i32(v).into(),
					Value::Text(v) => NSString::from_str(v).into(),
				})
			})
		}

		#[unsafe(method_id(accessibilityHelp))]
		fn help(&self) -> Option<Retained<NSString>> {
			self.attr(|n| n.description().map(NSString::from_str))
		}

		#[unsafe(method_id(accessibilityPlaceholderValue))]
		fn placeholder(&self) -> Option<Retained<NSString>> {
			self.attr(|n| n.placeholder().map(NSString::from_str))
		}

		#[unsafe(method_id(accessibilityIdentifier))]
		fn identifier(&self) -> Option<Retained<NSString>> {
			self.attr(|n| n.author_id().map(NSString::from_str))
		}

		#[unsafe(method_id(accessibilityURL))]
		fn url(&self) -> Option<Retained<NSURL>> {
			self.attr(|n| NSURL::URLWithString(&NSString::from_str(n.url()?)))
		}

		#[unsafe(method(isAccessibilityEnabled))]
		fn enabled(&self) -> bool {
			self.read(|_, _, _, n| !n.is_disabled()).unwrap_or(false)
		}

		#[unsafe(method(isAccessibilityFocused))]
		fn focused(&self) -> bool {
			self
				.read(|_, t, id, _| t.focused() == Some(id))
				.unwrap_or(false)
		}

		#[unsafe(method(isAccessibilitySelected))]
		fn selected(&self) -> bool {
			self.attr(Node::is_selected).unwrap_or(false)
		}

		#[unsafe(method(isAccessibilityRequired))]
		fn required(&self) -> bool {
			self.read(|_, _, _, n| n.is_required()).unwrap_or(false)
		}

		#[unsafe(method(isAccessibilityModal))]
		fn modal(&self) -> bool {
			self.read(|_, _, _, n| n.is_modal()).unwrap_or(false)
		}

		#[unsafe(method(isAccessibilityExpanded))]
		fn expanded(&self) -> bool {
			self.attr(Node::is_expanded).unwrap_or(false)
		}

		#[unsafe(method(accessibilityDisclosureLevel))]
		fn level(&self) -> isize {
			self.attr(Node::level).unwrap_or(1).saturating_sub(1) as isize
		}

		#[unsafe(method_id(accessibilityMinValue))]
		fn min_value(&self) -> Option<Retained<NSNumber>> {
			self.attr(|n| n.min_numeric_value().map(NSNumber::new_f64))
		}

		#[unsafe(method_id(accessibilityMaxValue))]
		fn max_value(&self) -> Option<Retained<NSNumber>> {
			self.attr(|n| n.max_numeric_value().map(NSNumber::new_f64))
		}

		#[unsafe(method(accessibilityOrientation))]
		fn orientation(&self) -> NSAccessibilityOrientation {
			match self.attr(Node::orientation) {
				Some(Orientation::Horizontal) => NSAccessibilityOrientation::Horizontal,
				Some(Orientation::Vertical) => NSAccessibilityOrientation::Vertical,
				None => NSAccessibilityOrientation::Unknown,
			}
		}

		#[unsafe(method_id(accessibilityTabs))]
		fn tabs(&self) -> Option<Elements> {
			self.list(List::Tabs)
		}

		#[unsafe(method_id(accessibilityRows))]
		fn rows(&self) -> Option<Elements> {
			self.list(List::Rows)
		}

		#[unsafe(method_id(accessibilitySelectedRows))]
		fn selected_rows(&self) -> Option<Elements> {
			self.list(List::Selected)
		}

		#[unsafe(method_id(accessibilitySelectedChildren))]
		fn selected_children(&self) -> Option<Elements> {
			self.list(List::Selected)
		}

		#[unsafe(method_id(accessibilityLinkedUIElements))]
		fn linked(&self) -> Option<Elements> {
			self.list(List::Linked)
		}

		#[unsafe(method(accessibilityNumberOfCharacters))]
		fn num_chars(&self) -> isize {
			self.text(|s| Some(s.len() as isize)).unwrap_or(0)
		}

		#[unsafe(method_id(accessibilitySelectedText))]
		fn selected_text(&self) -> Option<Retained<NSString>> {
			self.text(|s| s.string(s.selected()?))
		}

		#[unsafe(method(accessibilitySelectedTextRange))]
		fn selected_range(&self) -> NSRange {
			self.text(|s| s.selected()).unwrap_or(MISSING)
		}

		#[unsafe(method(accessibilityInsertionPointLineNumber))]
		fn caret_line(&self) -> isize {
			self
				.text(|s| s.line(s.offset(s.node.text_selection()?.focus)?))
				.map_or(-1, |i| i as isize)
		}

		#[unsafe(method(accessibilityLineForIndex:))]
		fn line_for_index(&self, i: isize) -> isize {
			self
				.text(|s| s.line(i.try_into().ok()?))
				.map_or(-1, |i| i as isize)
		}

		#[unsafe(method(accessibilityRangeForLine:))]
		fn range_for_line(&self, i: isize) -> NSRange {
			self
				.text(|s| s.line_range(i.try_into().ok()?))
				.unwrap_or(MISSING)
		}

		#[unsafe(method(accessibilityRangeForIndex:))]
		fn range_for_index(&self, i: isize) -> NSRange {
			self
				.text(|s| s.character(i.try_into().ok()?))
				.unwrap_or(MISSING)
		}

		#[unsafe(method(accessibilityRangeForPosition:))]
		fn range_for_position(&self, p: NSPoint) -> NSRange {
			self
				.read(|v, tree, _, node| Text { tree, node }.at_point(to_view(v, p)?))
				.flatten()
				.unwrap_or(MISSING)
		}

		#[unsafe(method_id(accessibilityStringForRange:))]
		fn string_for_range(&self, r: NSRange) -> Option<Retained<NSString>> {
			self.text(|s| s.string(r))
		}

		#[unsafe(method_id(accessibilityAttributedStringForRange:))]
		fn attributed_for_range(&self, r: NSRange) -> Option<Retained<NSAttributedString>> {
			self.text(|s| Some(NSAttributedString::from_nsstring(&*s.string(r)?)))
		}

		#[unsafe(method(accessibilityFrameForRange:))]
		fn frame_for_range(&self, r: NSRange) -> NSRect {
			self
				.read(|v, tree, _, node| Text { tree, node }.frame(r).map(|b| to_screen(v, b)))
				.flatten()
				.unwrap_or(NSRect::ZERO)
		}

		#[unsafe(method(setAccessibilitySelectedTextRange:))]
		fn set_selected_range(&self, r: NSRange) {
			if let Some(s) = self.text(|s| s.selection(r)) {
				self.action(Action::SetTextSelection, Some(ActionData::SetTextSelection(s)));
			}
		}

		#[unsafe(method(setAccessibilityValue:))]
		fn set_value(&self, value: Option<&AnyObject>) {
			if let Some(value) = value {
				let data = if let Some(s) = value.downcast_ref::<NSString>() {
					ActionData::Value(s.to_string().into_boxed_str())
				} else if let Some(n) = value.downcast_ref::<NSNumber>() {
					ActionData::NumericValue(n.as_f64())
				} else {
					return;
				};
				self.action(Action::SetValue, Some(data));
			}
		}

		#[unsafe(method(accessibilityPerformPress))]
		fn press(&self) -> bool {
			self.action(Action::Click, None)
		}

		#[unsafe(method(accessibilityPerformPick))]
		fn pick(&self) -> bool {
			self
				.read(|_, _, _, n| n.is_selected().is_some())
				.unwrap_or(false)
				&& self.action(Action::Click, None)
		}

		#[unsafe(method(accessibilityPerformIncrement))]
		fn increment(&self) -> bool {
			self.action(Action::Increment, None)
		}

		#[unsafe(method(accessibilityPerformDecrement))]
		fn decrement(&self) -> bool {
			self.action(Action::Decrement, None)
		}

		#[unsafe(method(accessibilityPerformShowMenu))]
		fn menu(&self) -> bool {
			self.action(Action::ShowContextMenu, None)
		}

		#[unsafe(method(setAccessibilityFocused:))]
		fn set_focused(&self, focused: bool) {
			self.action(if focused { Action::Focus } else { Action::Blur }, None);
		}

		#[unsafe(method(setAccessibilitySelected:))]
		fn set_selected(&self, selected: bool) {
			if self.attr(Node::is_selected) == Some(!selected) {
				self.action(Action::Click, None);
			}
		}

		#[unsafe(method(setAccessibilityExpanded:))]
		fn set_expanded(&self, expanded: bool) {
			self.action(
				if expanded {
					Action::Expand
				} else {
					Action::Collapse
				},
				None,
			);
		}

		#[unsafe(method_id(accessibilityActionNames))]
		fn action_names(&self) -> Retained<NSArray<NSString>> {
			self
				.read(|_, _, _, n| {
					let names: Vec<_> = legacy_actions()
						.into_iter()
						.filter_map(|(a, name)| can(n, a).then_some(name))
						.collect();
					NSArray::from_slice(&names)
				})
				.unwrap_or_else(NSArray::new)
		}

		#[unsafe(method(accessibilityPerformAction:))]
		fn perform_action(&self, name: &NSString) {
			if let Some((a, _)) = legacy_actions().into_iter().find(|(_, s)| *s == name) {
				self.action(a, None);
			}
		}

		#[unsafe(method(isAccessibilitySelectorAllowed:))]
		fn selector_allowed(&self, sel: Sel) -> bool {
			self
				.read(|_, _, _, n| allowed(n, sel.name().to_bytes()))
				.unwrap_or(false)
		}
	}
);

enum List {
	Children,
	Rows,
	Tabs,
	Selected,
	Linked,
}
impl AidenA11yNode {
	pub(super) fn new(view: &AidenView, id: NodeId) -> Retained<Self> {
		let this = Self::alloc(view.mtm()).set_ivars(Ivars {
			view: Weak::new(view),
			id,
			valid: Cell::new(true),
		});
		// SAFETY: the ivars have been initialized. NSAccessibilityElement's
		// designated NSObject initializer takes no arguments.
		unsafe { msg_send![super(this), init] }
	}

	pub(super) fn invalidate(&self) {
		self.ivars().valid.set(false);
	}

	fn read<R>(&self, f: impl FnOnce(&AidenView, &Tree, NodeId, &Node) -> R) -> Option<R> {
		self.read_with(false, f)
	}

	fn read_full<R>(&self, f: impl FnOnce(&AidenView, &Tree, NodeId, &Node) -> R) -> Option<R> {
		self.read_with(true, f)
	}

	fn read_with<R>(
		&self,
		need_full: bool,
		f: impl FnOnce(&AidenView, &Tree, NodeId, &Node) -> R,
	) -> Option<R> {
		let iv = self.ivars();
		if !iv.valid.get() {
			return None;
		}
		let view = iv.view.load()?;
		let ax = view.accessibility();
		ax.touch(&view, need_full);
		if !iv.valid.get() {
			return None;
		}
		let tree = ax.tree.borrow();
		let node = tree.node(iv.id)?;
		let busy = ax.busy.replace(true);
		let result = f(&view, &tree, iv.id, node);
		ax.busy.set(busy);
		Some(result)
	}

	fn attr<R>(&self, f: impl FnOnce(&Node) -> Option<R>) -> Option<R> {
		self.read(|_, _, _, n| f(n)).flatten()
	}

	fn text<R>(&self, f: impl FnOnce(Text<'_>) -> Option<R>) -> Option<R> {
		self
			.read(|_, tree, _, node| f(Text { tree, node }))
			.flatten()
	}

	fn list(&self, list: List) -> Option<Elements> {
		self.read_full(|v, t, id, n| {
			let mut elements = Vec::new();
			let mut add = |id| elements.push(v.accessibility().proxy(v, id));
			match list {
				List::Children => t.children(id, &mut add),
				List::Linked => {
					for &id in n.controls().iter().chain(n.flow_to()).chain(n.details()) {
						if t.node(id).is_some_and(|n| t.exposed(id, n)) {
							add(id);
						}
					}
				},
				_ => t.items(id, &mut |id, n| {
					if match list {
						List::Selected => n.is_selected() == Some(true),
						List::Tabs => n.role() == Role::Tab,
						_ => true,
					} {
						add(id);
					}
				}),
			}
			NSArray::from_retained_slice(&elements)
		})
	}

	fn action(&self, action: Action, data: Option<ActionData>) -> bool {
		self
			.read(|v, _, id, n| {
				if !can(n, action) {
					return false;
				}
				let request =
					ActionRequest { target_tree: TreeId::ROOT, target_node: id, action, data };
				let proxy = MainThreadBound::new(self.retain(), v.mtm());
				DispatchQueue::main().exec_async(move || {
					if let Some(mtm) = MainThreadMarker::new() {
						let iv = proxy.get(mtm).ivars();
						if iv.valid.get()
							&& let Some(view) = iv.view.load()
						{
							view.dispatch(Event::AccessibilityAction(request));
						}
					}
				});
				true
			})
			.unwrap_or(false)
	}
}
fn can(n: &Node, a: Action) -> bool {
	!n.is_disabled() && n.supports_action(a)
}
fn legacy_actions() -> [(Action, &'static NSString); 5] {
	[
		(Action::ScrollIntoView, ns_string!("AXScrollToVisible")),
		(Action::ShowContextMenu, ns_string!("AXShowMenu")),
		(Action::Click, ns_string!("AXPress")),
		(Action::Increment, ns_string!("AXIncrement")),
		(Action::Decrement, ns_string!("AXDecrement")),
	]
}
pub(super) fn allowed(n: &Node, sel: &[u8]) -> bool {
	match sel {
		b"accessibilityPerformPress" => can(n, Action::Click),
		b"accessibilityPerformIncrement" => can(n, Action::Increment),
		b"accessibilityPerformDecrement" => can(n, Action::Decrement),
		b"accessibilityPerformShowMenu" => can(n, Action::ShowContextMenu),
		b"setAccessibilityFocused:" => can(n, Action::Focus) || can(n, Action::Blur),
		b"setAccessibilityValue:" => can(n, Action::SetValue),
		b"setAccessibilitySelectedTextRange:" => can(n, Action::SetTextSelection),
		b"isAccessibilitySelected" => n.is_selected().is_some(),
		b"setAccessibilitySelected:" | b"accessibilityPerformPick" => {
			n.is_selected().is_some() && can(n, Action::Click)
		},
		b"isAccessibilityModal" => {
			matches!(n.role(), Role::Dialog | Role::AlertDialog | Role::Window)
		},
		b"isAccessibilityExpanded" => n.is_expanded().is_some(),
		b"setAccessibilityExpanded:" => can(n, Action::Expand) || can(n, Action::Collapse),
		b"accessibilityRows" | b"accessibilitySelectedRows" | b"accessibilitySelectedChildren" => {
			roles::container(n.role())
		},
		b"accessibilityTabs" => n.role() == Role::TabList,
		b"accessibilityOrientation" => n.orientation().is_some(),
		b"accessibilityDisclosureLevel" => n.level().is_some(),
		b"accessibilityURL" => n.url().is_some(),
		b"accessibilityMinValue" => n.min_numeric_value().is_some(),
		b"accessibilityMaxValue" => n.max_numeric_value().is_some(),
		b"accessibilityPlaceholderValue" => n.placeholder().is_some(),
		b"accessibilityNumberOfCharacters"
		| b"accessibilitySelectedText"
		| b"accessibilitySelectedTextRange"
		| b"accessibilityInsertionPointLineNumber"
		| b"accessibilityRangeForLine:"
		| b"accessibilityRangeForIndex:"
		| b"accessibilityRangeForPosition:"
		| b"accessibilityLineForIndex:"
		| b"accessibilityStringForRange:"
		| b"accessibilityAttributedStringForRange:"
		| b"accessibilityFrameForRange:" => roles::text(n),
		b"accessibilityLinkedUIElements" => {
			!n.controls().is_empty() || !n.flow_to().is_empty() || !n.details().is_empty()
		},
		b"accessibilityIdentifier" => n.author_id().is_some(),
		b"accessibilityValue" => roles::value(n).is_some(),
		b"accessibilityTitle" => roles::title(n).is_some(),
		b"accessibilityHelp" => n.description().is_some(),
		b"accessibilitySubrole" => roles::subrole(n).is_some(),
		b"accessibilityFrame"
		| b"accessibilityRole"
		| b"accessibilityRoleDescription"
		| b"accessibilityParent"
		| b"accessibilityChildren"
		| b"accessibilityChildrenInNavigationOrder"
		| b"accessibilityWindow"
		| b"accessibilityTopLevelUIElement"
		| b"accessibilityHitTest:"
		| b"accessibilityFocusedUIElement"
		| b"isAccessibilityElement"
		| b"accessibilityNotifiesWhenDestroyed"
		| b"isAccessibilityRequired"
		| b"isAccessibilityEnabled"
		| b"isAccessibilityFocused"
		| b"accessibilityActionNames"
		| b"accessibilityPerformAction:" => true,
		_ => false,
	}
}
