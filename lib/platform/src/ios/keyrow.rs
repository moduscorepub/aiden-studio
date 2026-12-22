//! The row of keys above the software keyboard (`inputAccessoryView`):
//! keys a phone keyboard lacks, set by the app ([`Host::set_key_row`]).
//!
//! [`Host::set_key_row`]: crate::Host::set_key_row

use std::cell::RefCell;

use objc2::{
	ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
	rc::{Retained, Weak},
	runtime::{AnyObject, NSObject, NSObjectProtocol},
	sel,
};
use objc2_core_foundation::CGFloat;

use super::{
	uikit::{self, UIButton, UIInputView, UIResponder, UIView},
	view::AidenView,
};
use crate::Key;

/// Height of the row in points.
const HEIGHT: CGFloat = 44.0;
/// Horizontal inset of the first and last key.
const INSET: CGFloat = 4.0;
/// `UIViewAutoresizingFlexibleWidth`.
const FLEXIBLE_WIDTH: usize = 1 << 1;

/// A key of the row iOS shows above the software keyboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKey {
	/// Presses `key` (down, then up), showing `label`.
	Key {
		/// What the key shows.
		label: String,
		/// The key it presses.
		key:   Key,
	},
	/// Types the text it shows.
	Text(String),
	/// Holds Control for the next key or character typed; tapping it again
	/// lets go.
	Control,
}

impl RowKey {
	/// What the key shows.
	fn label(&self) -> &str {
		match self {
			Self::Key { label, .. } => label,
			Self::Text(text) => text,
			Self::Control => "ctrl",
		}
	}
}

/// Instance variables of [`KeyRowView`].
pub struct RowIvars {
	/// The keys, in order.
	keys:    Vec<RowKey>,
	/// One button per key.
	buttons: RefCell<Vec<Retained<UIButton>>>,
	/// The view the keys type into.
	target:  Weak<AidenView>,
}

define_class!(
	// SAFETY:
	// - UIInputView may be subclassed; it is main-thread-only, declared
	//   below.
	// - `KeyRowView` does not implement `Drop`.
	#[unsafe(super(UIInputView, UIView, UIResponder, NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = RowIvars]
	pub struct KeyRowView;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for KeyRowView {}

	// SAFETY: the signatures match UIView's `layoutSubviews` and the
	// buttons' target-action form (`- (void)action:(id)sender`).
	impl KeyRowView {
		#[unsafe(method(layoutSubviews))]
		fn layout_subviews(&self) {
			// SAFETY: forwarding the same selector to UIInputView.
			let _: () = unsafe { msg_send![super(self), layoutSubviews] };
			self.lay_out();
		}

		#[unsafe(method(stencilRowKey:))]
		fn row_key(&self, sender: &UIButton) {
			// SAFETY: `tag` takes nothing and returns an `NSInteger`.
			let tag: isize = unsafe { msg_send![sender, tag] };
			let Some(key) = usize::try_from(tag).ok().and_then(|i| self.ivars().keys.get(i)) else {
				return;
			};
			if let Some(view) = self.ivars().target.load() {
				view.row_key(key);
			}
		}
	}
);

impl KeyRowView {
	/// A row of `keys` typing into `target`.
	pub fn new(mtm: MainThreadMarker, keys: Vec<RowKey>, target: &AidenView) -> Retained<Self> {
		let this = Self::alloc(mtm).set_ivars(RowIvars {
			keys,
			buttons: RefCell::new(Vec::new()),
			target: Weak::from(target),
		});
		let frame = uikit::rect(0.0, 0.0, 0.0, HEIGHT);
		// SAFETY: `initWithFrame:inputViewStyle:` is UIInputView's designated
		// initializer; the style is a `UIInputViewStyle`.
		let row: Retained<Self> = unsafe {
			msg_send![super(this), initWithFrame: frame, inputViewStyle: uikit::INPUT_VIEW_STYLE_KEYBOARD]
		};
		// SAFETY: `setAutoresizingMask:` takes a `UIViewAutoresizing`.
		let _: () = unsafe { msg_send![&*row, setAutoresizingMask: FLEXIBLE_WIDTH] };
		let target: &AnyObject = &row;
		let buttons: Vec<Retained<UIButton>> = row
			.ivars()
			.keys
			.iter()
			.enumerate()
			.map(|(i, key)| {
				// SAFETY: `buttonWithType:` takes a `UIButtonType`; the title,
				// tag and target-action calls take their documented types, and
				// the target implements `stencilRowKey:` taking the button.
				unsafe {
					let button: Retained<UIButton> =
						msg_send![UIButton::class(), buttonWithType: uikit::BUTTON_TYPE_SYSTEM];
					let title = super::text::ns(key.label());
					let _: () =
						msg_send![&*button, setTitle: &*title, forState: uikit::CONTROL_STATE_NORMAL];
					let _: () = msg_send![&*button, setTag: i as isize];
					let _: () = msg_send![
						&*button,
						addTarget: target,
						action: sel!(stencilRowKey:),
						forControlEvents: uikit::CONTROL_EVENT_TOUCH_UP_INSIDE
					];
					let _: () = msg_send![&*row, addSubview: &*button];
					button
				}
			})
			.collect();
		row.ivars().buttons.replace(buttons);
		row
	}

	/// Shows the Control key held (`true`) or not.
	pub fn set_control(&self, held: bool) {
		let keys = &self.ivars().keys;
		for (key, button) in keys.iter().zip(self.ivars().buttons.borrow().iter()) {
			if *key == RowKey::Control {
				// SAFETY: `setSelected:` takes a `BOOL`.
				let _: () = unsafe { msg_send![&**button, setSelected: held] };
			}
		}
	}

	/// Spreads the buttons evenly across the row.
	fn lay_out(&self) {
		let bounds = uikit::bounds(self);
		let buttons = self.ivars().buttons.borrow();
		if buttons.is_empty() {
			return;
		}
		let width = (bounds.size.width - 2.0 * INSET) / buttons.len() as CGFloat;
		for (i, button) in buttons.iter().enumerate() {
			let x = INSET + width * i as CGFloat;
			uikit::set_frame(button, uikit::rect(x, 0.0, width, bounds.size.height));
		}
	}
}
