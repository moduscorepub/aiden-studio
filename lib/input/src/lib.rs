//! The input vocabulary Aiden's hosts deliver and its documents consume,
//! defined once: logical keys ([`Key`]) and physical ones by their W3C
//! `KeyboardEvent.code` ([`Code`]), held modifiers and the keyboard
//! conventions they follow ([`Held`], [`Keymap`]), text-editing commands,
//! pointer buttons, devices and gesture phases, drag and drop payloads and
//! operations, the cursor shapes a document asks for, the clipboard a
//! paste reads ([`Clipboard`], [`ClipboardData`], with its bitmap
//! [`Image`]), and the event kinds a document's handlers subscribe to by DOM
//! name ([`EventKind`]). Plain data: each host maps its native codes to these
//! once per event.

mod clipboard;
mod conventions;
mod cursor;
mod drag;
mod edit;
mod event;
mod image;
mod key;
mod pointer;

pub use clipboard::{Clipboard, ClipboardData, MARKDOWN_FLAVOR, SVG_FLAVOR, SvgImage};
pub use conventions::{Held, Keymap};
pub use cursor::{Cursor, CursorId, CursorImage, register_cursor};
pub use drag::{Blob, DragData, DragKinds, DragOps, DropOp};
pub use edit::EditCommand;
pub use event::EventKind;
pub use image::Image;
pub use key::{Code, Key, Modifiers};
pub use pointer::{
	PencilAction, PencilGesture, Pointer, PointerButton, PointerType, ScrollPhase, SwipeDirection,
};
