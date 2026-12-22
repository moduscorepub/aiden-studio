//! [`Chrome`]: the document chrome every Aiden app registers with the
//! runtime (`#[app(extensions = [aiden_kit::chrome::Chrome])]`), a
//! [`aiden_window::Extension`] that draws
//!
//! - the tooltip overlay: after each update of the document it brings a
//!   [`TooltipLayer`] in line with the hovered element's `title`
//!   ([`InputState::tooltip`](aiden_ui::input::InputState::tooltip)): a glass
//!   overlay styled by kit's `tooltip.css`, shortcuts as keycaps;
//! - context menus where the host has no native ones (Linux, Android): the
//!   document's [`Menus::popup`](aiden_window::Menus::popup) request as a kit
//!   popover, kept modal by the window.
//!
//! It also holds the window controls an app draws where the window shows no
//! system ones ([`controls`]: traffic lights, or minimize, maximize and close).

pub mod controls;
mod drawn_menu;

use aiden_platform::{Event, Vec2, menu::Entry};
use aiden_ui::Document;
use aiden_window::{Extension, PopupEnded, Route};

use self::drawn_menu::DrawnMenu;
use crate::TooltipLayer;

/// The runtime's default document chrome (see the module docs): the tooltip
/// overlay and drawn context menus of one document. Registered by every
/// app (desktop apps, the examples, the web builds).
#[derive(Debug, Default)]
pub struct Chrome {
	/// The document's tooltip overlay.
	tooltip: TooltipLayer,
	/// The context menu drawn in the document.
	menu:    DrawnMenu,
}

impl<A: 'static> Extension<A> for Chrome {
	fn updated(&mut self, doc: &mut Document) -> bool {
		self.tooltip.sync(doc)
	}

	fn popup(&mut self, doc: &mut Document, rows: Vec<Entry>, at: Vec2) -> Result<(), Vec<Entry>> {
		self.menu.open(doc, rows, at);
		Ok(())
	}

	fn close_popup(&mut self, doc: &mut Document) -> bool {
		self.menu.close(doc)
	}

	fn popup_ended(&mut self, doc: &mut Document) -> Option<PopupEnded> {
		self.menu.ended(doc)
	}

	fn route(&mut self, doc: &Document, event: &Event) -> Route {
		self.menu.route(doc, event)
	}
}
