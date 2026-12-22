//! The slice of UIKit the host uses: class and protocol declarations for
//! `msg_send!`, the framework's C functions and constants, and the
//! geometry structs its selectors take.

use std::ffi::{c_char, c_int};

use objc2::{
	ClassType, Encode, Encoding, RefEncode, extern_class, extern_protocol,
	rc::Retained,
	runtime::{Bool, NSObject, NSObjectProtocol},
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_foundation::NSString;

/// `UIEdgeInsets`: insets from each edge, in points.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIEdgeInsets {
	/// From the top edge.
	pub top:    CGFloat,
	/// From the left edge.
	pub left:   CGFloat,
	/// From the bottom edge.
	pub bottom: CGFloat,
	/// From the right edge.
	pub right:  CGFloat,
}

// SAFETY: the layout matches UIKit's `UIEdgeInsets` (four `CGFloat`s).
unsafe impl Encode for UIEdgeInsets {
	const ENCODING: Encoding = Encoding::Struct("UIEdgeInsets", &[
		CGFloat::ENCODING,
		CGFloat::ENCODING,
		CGFloat::ENCODING,
		CGFloat::ENCODING,
	]);
}

// SAFETY: a pointer to the struct encodes as a pointer to its encoding.
unsafe impl RefEncode for UIEdgeInsets {
	const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

/// `UITouchType`.
pub mod touch_type {
	/// `UITouchTypePencil`: Apple Pencil.
	pub const PENCIL: isize = 2;
}

/// `UIScrollTypeMaskAll`: a pan recognizer takes a trackpad's continuous
/// scrolls and a mouse wheel's discrete ones.
pub const SCROLL_TYPE_MASK_ALL: isize = 3;

/// `UIGestureRecognizerState`.
pub mod gesture_state {
	/// `UIGestureRecognizerStateBegan`.
	pub const BEGAN: isize = 1;
	/// `UIGestureRecognizerStateChanged`.
	pub const CHANGED: isize = 2;
	/// `UIGestureRecognizerStateEnded`.
	pub const ENDED: isize = 3;
	/// `UIGestureRecognizerStateCancelled`.
	pub const CANCELLED: isize = 4;
}

/// `UIUserInterfaceStyleDark`.
pub const INTERFACE_STYLE_DARK: isize = 2;
/// `UIControlEventTouchUpInside`.
pub const CONTROL_EVENT_TOUCH_UP_INSIDE: usize = 1 << 6;
/// `UIControlStateNormal`.
pub const CONTROL_STATE_NORMAL: usize = 0;
/// `UIButtonTypeSystem`.
pub const BUTTON_TYPE_SYSTEM: isize = 1;
/// `UIInputViewStyleKeyboard`.
pub const INPUT_VIEW_STYLE_KEYBOARD: isize = 1;
/// `UIAlertControllerStyleActionSheet`.
pub const ALERT_STYLE_ACTION_SHEET: isize = 0;
/// `UIAlertControllerStyleAlert`.
pub const ALERT_STYLE_ALERT: isize = 1;
/// `UIAlertActionStyleDefault`.
pub const ACTION_STYLE_DEFAULT: isize = 0;
/// `UIAlertActionStyleCancel`.
pub const ACTION_STYLE_CANCEL: isize = 1;
/// `UITextAutocorrectionTypeNo` (also `UITextSpellCheckingTypeNo`,
/// `UITextSmartQuotesTypeNo`, `UITextSmartDashesTypeNo`,
/// `UITextSmartInsertDeleteTypeNo` and `UITextInlinePredictionTypeNo`: 1 in
/// every one of those enums).
pub const TRAIT_NO: isize = 1;
/// `UITextAutocorrectionTypeYes` (also `UITextSpellCheckingTypeYes`: 2 in
/// both).
pub const TRAIT_YES: isize = 2;
/// `UITextAutocapitalizationTypeNone`.
pub const AUTOCAPITALIZATION_NONE: isize = 0;
/// `UIKeyboardTypeDefault`.
pub const KEYBOARD_TYPE_DEFAULT: isize = 0;
/// `UIKeyboardTypeASCIICapable`: only keyboards that type ASCII.
pub const KEYBOARD_TYPE_ASCII: isize = 1;
/// `UIKeyboardAppearanceDark`.
pub const KEYBOARD_APPEARANCE_DARK: isize = 1;
/// `UIKeyboardAppearanceLight`.
pub const KEYBOARD_APPEARANCE_LIGHT: isize = 2;
/// `UITextLayoutDirectionRight`.
pub const LAYOUT_DIRECTION_RIGHT: isize = 2;
/// `UITextLayoutDirectionLeft`.
pub const LAYOUT_DIRECTION_LEFT: isize = 3;
/// `UITextLayoutDirectionUp`.
pub const LAYOUT_DIRECTION_UP: isize = 4;
/// `NSWritingDirectionLeftToRight`.
pub const WRITING_DIRECTION_LTR: isize = 0;
/// `UITextInteractionModeEditable`: the caret, selection, handles, loupe
/// and edit menu of editable text.
pub const TEXT_INTERACTION_EDITABLE: isize = 0;
/// `UITextGranularityWord`.
pub const TEXT_GRANULARITY_WORD: isize = 1;
/// `UITextStorageDirectionForward` (a `UITextDirection`).
pub const STORAGE_DIRECTION_FORWARD: isize = 0;
/// `UITextStorageDirectionBackward` (a `UITextDirection`).
pub const STORAGE_DIRECTION_BACKWARD: isize = 1;
/// `UIStatusBarStyleDefault`: dark or light glyphs, by the system appearance.
pub const STATUS_BAR_DEFAULT: isize = 0;
/// `UIStatusBarStyleDarkContent`: dark glyphs on a light page.
pub const STATUS_BAR_DARK_CONTENT: isize = 3;
/// `UIStatusBarStyleLightContent`: light glyphs on a dark page.
pub const STATUS_BAR_LIGHT_CONTENT: isize = 1;
/// `UIViewContentModeTop`.
pub const CONTENT_MODE_TOP: isize = 5;
/// `UIImpactFeedbackStyleLight`.
pub const IMPACT_LIGHT: isize = 0;
/// `UIImpactFeedbackStyleMedium`.
pub const IMPACT_MEDIUM: isize = 1;
/// `UIImpactFeedbackStyleHeavy`.
pub const IMPACT_HEAVY: isize = 2;
/// `UIImpactFeedbackStyleSoft`.
pub const IMPACT_SOFT: isize = 3;
/// `UIImpactFeedbackStyleRigid`.
pub const IMPACT_RIGID: isize = 4;
/// `UINotificationFeedbackTypeSuccess`.
pub const NOTIFICATION_SUCCESS: isize = 0;
/// `UINotificationFeedbackTypeWarning`.
pub const NOTIFICATION_WARNING: isize = 1;
/// `UINotificationFeedbackTypeError`.
pub const NOTIFICATION_ERROR: isize = 2;
/// `UIApplicationStateBackground`: the app runs off screen, where the system
/// also launches it for work that shows nothing.
pub const APPLICATION_STATE_BACKGROUND: isize = 2;

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
	/// Creates the application object and runs its event loop; never
	/// returns.
	pub fn UIApplicationMain(
		argc: c_int,
		argv: *mut *mut c_char,
		principal: Option<&NSString>,
		delegate: Option<&NSString>,
	) -> c_int;

	/// Whether Settings → Accessibility → Motion → Reduce Motion is on.
	pub safe fn UIAccessibilityIsReduceMotionEnabled() -> Bool;
	/// Whether translucent materials should be opaque.
	#[cfg(feature = "reduce-transparency")]
	pub safe fn UIAccessibilityIsReduceTransparencyEnabled() -> Bool;
	/// Whether higher contrast colors are preferred.
	pub safe fn UIAccessibilityDarkerSystemColorsEnabled() -> Bool;
	/// Whether information should be differentiated by more than color.
	pub safe fn UIAccessibilityShouldDifferentiateWithoutColor() -> Bool;

	/// Posted when Reduce Motion changes.
	pub static UIAccessibilityReduceMotionStatusDidChangeNotification: &'static NSString;
	/// Posted when Reduce Transparency changes.
	#[cfg(feature = "reduce-transparency")]
	pub static UIAccessibilityReduceTransparencyStatusDidChangeNotification: &'static NSString;
	/// Posted when Increase Contrast changes.
	pub static UIAccessibilityDarkerSystemColorsStatusDidChangeNotification: &'static NSString;
	/// Posted when Differentiate Without Color changes.
	pub static UIAccessibilityShouldDifferentiateWithoutColorDidChangeNotification:
		&'static NSString;
	/// Posted before the software keyboard (or its accessory bar) moves.
	pub static UIKeyboardWillChangeFrameNotification: &'static NSString;
	/// The keyboard's end frame (an `NSValue` of a `CGRect` in screen
	/// coordinates) in that notification.
	pub static UIKeyboardFrameEndUserInfoKey: &'static NSString;
	/// The picture taken (a `UIImage`) in what a `UIImagePickerController`
	/// tells its delegate.
	pub static UIImagePickerControllerOriginalImage: &'static NSString;
	/// The `UIBackgroundTaskIdentifier` of no task: what
	/// `beginBackgroundTaskWithName:expirationHandler:` returns when the app
	/// may not run in the background.
	pub static UIBackgroundTaskInvalid: usize;
}

// `UTType`, looked up by name for the document pickers.
#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

extern_class!(
	/// `UIResponder`.
	#[unsafe(super(NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIResponder;
);

extern_class!(
	/// `UIView`.
	#[unsafe(super(UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIView;
);

extern_class!(
	/// `UIInputView`: a view styled like the keyboard behind it.
	#[unsafe(super(UIView, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIInputView;
);

extern_class!(
	/// `UIControl`.
	#[unsafe(super(UIView, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIControl;
);

extern_class!(
	/// `UIButton`.
	#[unsafe(super(UIControl, UIView, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIButton;
);

extern_class!(
	/// `UIWindow`.
	#[unsafe(super(UIView, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIWindow;
);

extern_class!(
	/// `UIViewController`.
	#[unsafe(super(UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIViewController;
);

extern_class!(
	/// `UIApplication`.
	#[unsafe(super(UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIApplication;
);

extern_class!(
	/// `UIScene`.
	#[unsafe(super(UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIScene;
);

extern_class!(
	/// `UIWindowScene`.
	#[unsafe(super(UIScene, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIWindowScene;
);

extern_class!(
	/// `UIScreen`.
	#[unsafe(super(NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIScreen;
);

extern_class!(
	/// `UITouch`.
	#[unsafe(super(NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UITouch;
);

extern_class!(
	/// `UIPress`: a hardware key going down or up.
	#[unsafe(super(NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIPress;
);

extern_class!(
	/// `UIKey`: the key of a [`UIPress`].
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIKey;
);

extern_class!(
	/// `UIColor`.
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIColor;
);

extern_class!(
	/// `UITextPosition`.
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UITextPosition;
);

extern_class!(
	/// `UITextRange`.
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UITextRange;
);

extern_class!(
	/// `UITextSelectionRect`: one rect of a range's highlight.
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UITextSelectionRect;
);

extern_class!(
	/// `UIPasteboard`.
	#[unsafe(super(NSObject))]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIPasteboard;
);

extern_class!(
	/// `UIAlertController`.
	#[unsafe(super(UIViewController, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIAlertController;
);

extern_class!(
	/// `UIDocumentPickerViewController`.
	#[unsafe(super(UIViewController, UIResponder, NSObject))]
	#[thread_kind = objc2::MainThreadOnly]
	#[derive(Debug, PartialEq, Eq, Hash)]
	pub struct UIDocumentPickerViewController;
);

extern_protocol!(
	/// `UITextInputTraits`: keyboard behavior of a text-input responder.
	pub unsafe trait UITextInputTraits: NSObjectProtocol {}
);

extern_protocol!(
	/// `UIKeyInput`: a responder the software keyboard types into.
	pub unsafe trait UIKeyInput: UITextInputTraits {}
);

extern_protocol!(
	/// `UITextInput`: a responder with marked text (IME composition).
	pub unsafe trait UITextInput: UIKeyInput {}
);

extern_protocol!(
	/// `UIApplicationDelegate`.
	pub unsafe trait UIApplicationDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UISceneDelegate`.
	pub unsafe trait UISceneDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UIWindowSceneDelegate`.
	pub unsafe trait UIWindowSceneDelegate: UISceneDelegate {}
);

extern_protocol!(
	/// `UIDocumentPickerDelegate`.
	pub unsafe trait UIDocumentPickerDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UIPencilInteractionDelegate`: Apple Pencil double taps and squeezes
	/// (every method optional; iOS 12.1+).
	pub unsafe trait UIPencilInteractionDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UIScribbleInteractionDelegate`: where Apple Pencil may write into a
	/// text-input view (every method optional; iOS 14+).
	pub unsafe trait UIScribbleInteractionDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UIIndirectScribbleInteractionDelegate`: the text fields drawn inside
	/// a view that Apple Pencil may write into (iOS 14+).
	pub unsafe trait UIIndirectScribbleInteractionDelegate: NSObjectProtocol {}
);

extern_protocol!(
	/// `UITextInteractionDelegate`: where `UITextInteraction`'s gestures may
	/// begin (every method optional; iOS 13+).
	pub unsafe trait UITextInteractionDelegate: NSObjectProtocol {}
);

/// `[UIApplication sharedApplication]`.
pub fn application() -> Retained<UIApplication> {
	// SAFETY: a class method without arguments returning the singleton.
	unsafe { objc2::msg_send![UIApplication::class(), sharedApplication] }
}

/// `[UIScreen mainScreen]`.
pub fn main_screen() -> Retained<UIScreen> {
	// SAFETY: a class method without arguments returning the main screen.
	unsafe { objc2::msg_send![UIScreen::class(), mainScreen] }
}

/// The screen `view`'s window is on, the main screen while it is in none. A
/// window need not be on the main screen: an unfolded iPhone Duo shows it on
/// its inner display, which is another `UIScreen`.
pub fn screen(view: &UIView) -> Retained<UIScreen> {
	// SAFETY: `window`, `windowScene` and `screen` take nothing and return
	// UIKit objects on the main thread; the first two are nil for a view
	// outside a window.
	let screen: Option<Retained<UIScreen>> = unsafe {
		let window: Option<Retained<UIWindow>> = objc2::msg_send![view, window];
		let scene: Option<Retained<UIWindowScene>> =
			window.and_then(|window| objc2::msg_send![&*window, windowScene]);
		scene.map(|scene| objc2::msg_send![&*scene, screen])
	};
	screen.unwrap_or_else(main_screen)
}

/// `view.bounds`.
pub fn bounds(view: &UIView) -> CGRect {
	// SAFETY: `bounds` takes nothing and returns a `CGRect`.
	unsafe { objc2::msg_send![view, bounds] }
}

/// `view.frame = frame`.
pub fn set_frame(view: &UIView, frame: CGRect) {
	// SAFETY: `setFrame:` takes a `CGRect`.
	unsafe { objc2::msg_send![view, setFrame: frame] }
}

/// A `UIColor` from straight-alpha sRGB.
pub fn color(rgba: aiden_color::Rgba) -> Retained<UIColor> {
	let [r, g, b, a] = rgba.0.map(CGFloat::from);
	// SAFETY: `colorWithRed:green:blue:alpha:` takes four `CGFloat`s in 0–1.
	unsafe { objc2::msg_send![UIColor::class(), colorWithRed: r, green: g, blue: b, alpha: a] }
}

/// `CGRect` from origin and size components.
pub const fn rect(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> CGRect {
	CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } }
}
