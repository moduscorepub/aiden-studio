//! Mouse cursor shapes, and the registry of the custom cursors apps draw
//! themselves ([`register_cursor`]).

use std::fmt;

use parking_lot::RwLock;
use aiden_math::Vec2;

/// Declares [`Cursor`] from its CSS keywords.
macro_rules! cursors {
	($($variant:ident => $name:literal,)*) => {
		/// Mouse cursors a document requests and hosts show: every CSS `cursor`
		/// keyword but `auto` (resolved to `default` or `text`), and the
		/// custom cursors apps register ([`register_cursor`]).
		///
		/// A host without a matching system cursor shows the closest one (the
		/// web passes the keyword through and draws a custom cursor as an SVG
		/// `url()`).
		#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
		pub enum Cursor {
			/// `default`: the arrow.
			#[default]
			Default,
			$(
				#[doc = concat!("`", $name, "`.")]
				$variant,
			)*
			/// A registered custom cursor ([`register_cursor`]) turned `angle`
			/// degrees clockwise (below 360) about its hotspot. Hosts draw it
			/// at the display's scale and cache each (id, angle, scale) they
			/// draw; one that cannot draw it shows its fallback
			/// ([`Cursor::keyword`]). Keep angles to a coarse step so those
			/// caches stay small.
			Custom {
				/// The image [`register_cursor`] returned this id for.
				id:    CursorId,
				/// Clockwise turn in degrees, below 360.
				angle: u16,
			},
		}

		impl Cursor {
			/// Every CSS keyword cursor, `Default` first.
			pub const ALL: &[Self] = &[Self::Default, $(Self::$variant,)*];

			/// The CSS keyword of a keyword cursor (`default` for a custom
			/// one, which [`Cursor::name`] resolves first).
			const fn keyword_name(self) -> &'static str {
				match self {
					Self::Default => "default",
					$(Self::$variant => $name,)*
					Self::Custom { .. } => "default",
				}
			}
		}
	};
}

cursors! {
	None => "none",
	ContextMenu => "context-menu",
	Help => "help",
	Pointer => "pointer",
	Progress => "progress",
	Wait => "wait",
	Cell => "cell",
	Crosshair => "crosshair",
	Text => "text",
	VerticalText => "vertical-text",
	Alias => "alias",
	Copy => "copy",
	Move => "move",
	NoDrop => "no-drop",
	NotAllowed => "not-allowed",
	Grab => "grab",
	Grabbing => "grabbing",
	AllScroll => "all-scroll",
	ColResize => "col-resize",
	RowResize => "row-resize",
	NResize => "n-resize",
	EResize => "e-resize",
	SResize => "s-resize",
	WResize => "w-resize",
	NeResize => "ne-resize",
	NwResize => "nw-resize",
	SeResize => "se-resize",
	SwResize => "sw-resize",
	EwResize => "ew-resize",
	NsResize => "ns-resize",
	NeswResize => "nesw-resize",
	NwseResize => "nwse-resize",
	ZoomIn => "zoom-in",
	ZoomOut => "zoom-out",
}

impl Cursor {
	/// The keyword cursor that stands in for this one: a custom cursor's
	/// registered fallback (`Default` if that is custom too), else itself.
	/// Hosts show it where they cannot draw a custom cursor. A custom cursor
	/// reads the registry (a shared lock), so hosts call it when the cursor
	/// changes, not per frame.
	#[must_use]
	pub fn keyword(self) -> Self {
		match self {
			Self::Custom { id, .. } => match id.image().fallback {
				Self::Custom { .. } => Self::Default,
				fallback => fallback,
			},
			cursor => cursor,
		}
	}

	/// The CSS `cursor` keyword of [`Cursor::keyword`], which the web host
	/// sets as is and Linux cursor themes (Adwaita, Breeze and the like)
	/// name their cursors after.
	pub fn name(self) -> &'static str {
		self.keyword().keyword_name()
	}
}

/// The CSS keyword, or `custom(<id>, <angle>deg)` for [`Cursor::Custom`]
/// (as headless `stats` reports it).
impl fmt::Display for Cursor {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Custom { id, angle } => write!(f, "custom({}, {angle}deg)", id.0),
			cursor => f.write_str(cursor.keyword_name()),
		}
	}
}

/// A custom cursor's handle from [`register_cursor`], which
/// [`Cursor::Custom`] carries so comparing cursors (the runtime does every
/// frame) stays an integer compare.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CursorId(u16);

impl CursorId {
	/// The image registered under this id. Hosts read it when they first
	/// draw the cursor (a shared lock on the registry), not per frame.
	#[must_use]
	pub fn image(self) -> CursorImage {
		CURSORS.read()[usize::from(self.0)]
	}
}

/// A custom cursor's look, registered once at startup ([`register_cursor`])
/// by the app or view that shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CursorImage {
	/// SVG content (elements, without the `<svg>` root) drawn unturned in a
	/// [`size`](Self::size)-unit square. Hosts wrap it in a document turned
	/// about the hotspot; the web carries that in a data URL, so attributes
	/// should use single quotes.
	pub svg:      &'static str,
	/// The hotspot from the square's top-left, points; the cursor turns
	/// about it.
	pub hotspot:  Vec2,
	/// The square's side, points (a unit of [`svg`](Self::svg) per point).
	pub size:     u32,
	/// Whether hosts draw a soft drop shadow one point below and right of
	/// the drawing, which stays there as the cursor turns (as system
	/// cursors have).
	pub shadow:   bool,
	/// The keyword cursor shown where the image cannot be drawn.
	pub fallback: Cursor,
}

/// Every registered custom cursor, indexed by [`CursorId`]; only grows.
static CURSORS: RwLock<Vec<CursorImage>> = RwLock::new(Vec::new());

/// Registers a custom cursor; returns the id [`Cursor::Custom`] shows it
/// by. Views call it once per image (keeping the id in a `LazyLock`): every
/// call adds an entry.
///
/// # Panics
/// More than 65 536 registrations.
pub fn register_cursor(image: CursorImage) -> CursorId {
	let mut cursors = CURSORS.write();
	let id = u16::try_from(cursors.len()).expect("at most 65 536 custom cursors");
	cursors.push(image);
	CursorId(id)
}
