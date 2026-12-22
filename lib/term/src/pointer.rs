//! Mouse pointer shapes: OSC 22.
//!
//! The escape code carries a comma separated list of shape names, optionally
//! prefixed with `=` (set), `>` (push), `<` (pop) or `?` (query). The terminal
//! keeps a stack per screen; pushing past the depth limit evicts the oldest
//! entry and an empty stack means the pointer is the embedder's default.

/// A pointer shape from the OSC 22 protocol, named after the CSS `cursor`
/// values. `Default` is the plain arrow, `Text` the I-beam.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointerShape {
	/// `default`: the ordinary arrow.
	Default,
	/// `text`: the I-beam, for selectable text.
	Text,
	/// `pointer`: the pointing hand, for links.
	Pointer,
	/// `help`: the question mark arrow.
	Help,
	/// `wait`: the busy indicator.
	Wait,
	/// `progress`: busy but still interactive.
	Progress,
	/// `crosshair`: a plain cross.
	Crosshair,
	/// `cell`: a thick cross, for selecting a table cell.
	Cell,
	/// `vertical-text`: the sideways I-beam.
	VerticalText,
	/// `move`: the four way move cursor.
	Move,
	/// `e-resize`: the east (right) edge.
	EResize,
	/// `ne-resize`: the north-east corner.
	NEResize,
	/// `nw-resize`: the north-west corner.
	NWResize,
	/// `n-resize`: the north (top) edge.
	NResize,
	/// `se-resize`: the south-east corner.
	SEResize,
	/// `sw-resize`: the south-west corner.
	SWResize,
	/// `s-resize`: the south (bottom) edge.
	SResize,
	/// `w-resize`: the west (left) edge.
	WResize,
	/// `ew-resize`: a horizontal two headed arrow.
	EWResize,
	/// `ns-resize`: a vertical two headed arrow.
	NSResize,
	/// `nesw-resize`: the diagonal two headed arrow from north-east to
	/// south-west.
	NESWResize,
	/// `nwse-resize`: the diagonal two headed arrow from north-west to
	/// south-east.
	NWSEResize,
	/// `zoom-in`: a magnifier with a plus.
	ZoomIn,
	/// `zoom-out`: a magnifier with a minus.
	ZoomOut,
	/// `alias`: a shortcut arrow.
	Alias,
	/// `copy`: the copy cursor.
	Copy,
	/// `not-allowed`: the forbidden sign.
	NotAllowed,
	/// `no-drop`: the forbidden sign with a hand.
	NoDrop,
	/// `grab`: an open hand, for draggable content.
	Grab,
	/// `grabbing`: a closed hand, while dragging.
	Grabbing,
}

impl PointerShape {
	/// Every shape, in the order the protocol documentation lists them.
	pub const ALL: [Self; 30] = [
		Self::Default,
		Self::Text,
		Self::Pointer,
		Self::Help,
		Self::Wait,
		Self::Progress,
		Self::Crosshair,
		Self::Cell,
		Self::VerticalText,
		Self::Move,
		Self::EResize,
		Self::NEResize,
		Self::NWResize,
		Self::NResize,
		Self::SEResize,
		Self::SWResize,
		Self::SResize,
		Self::WResize,
		Self::EWResize,
		Self::NSResize,
		Self::NESWResize,
		Self::NWSEResize,
		Self::ZoomIn,
		Self::ZoomOut,
		Self::Alias,
		Self::Copy,
		Self::NotAllowed,
		Self::NoDrop,
		Self::Grab,
		Self::Grabbing,
	];

	/// The CSS name of this shape, which is what a query replies with.
	pub const fn css_name(self) -> &'static str {
		match self {
			Self::Default => "default",
			Self::Text => "text",
			Self::Pointer => "pointer",
			Self::Help => "help",
			Self::Wait => "wait",
			Self::Progress => "progress",
			Self::Crosshair => "crosshair",
			Self::Cell => "cell",
			Self::VerticalText => "vertical-text",
			Self::Move => "move",
			Self::EResize => "e-resize",
			Self::NEResize => "ne-resize",
			Self::NWResize => "nw-resize",
			Self::NResize => "n-resize",
			Self::SEResize => "se-resize",
			Self::SWResize => "sw-resize",
			Self::SResize => "s-resize",
			Self::WResize => "w-resize",
			Self::EWResize => "ew-resize",
			Self::NSResize => "ns-resize",
			Self::NESWResize => "nesw-resize",
			Self::NWSEResize => "nwse-resize",
			Self::ZoomIn => "zoom-in",
			Self::ZoomOut => "zoom-out",
			Self::Alias => "alias",
			Self::Copy => "copy",
			Self::NotAllowed => "not-allowed",
			Self::NoDrop => "no-drop",
			Self::Grab => "grab",
			Self::Grabbing => "grabbing",
		}
	}

	/// Parses a shape name. Besides the CSS names this accepts the X11
	/// `cursorfont.h` aliases (`left_ptr`, `xterm`, `hand2`, …) and the
	/// toolkit names the `pointer_shape*` options use (`arrow`, `beam`,
	/// `hand`), so that both the xterm compatible and the kitty spellings work.
	/// `None` for anything else.
	pub fn from_name(name: &str) -> Option<Self> {
		match name {
			"default" | "left_ptr" | "arrow" => Some(Self::Default),
			"text" | "xterm" | "ibeam" | "beam" => Some(Self::Text),
			"pointer" | "pointing_hand" | "hand2" | "hand" => Some(Self::Pointer),
			"help" | "question_arrow" | "whats_this" => Some(Self::Help),
			"wait" | "clock" | "watch" => Some(Self::Wait),
			"progress" | "half-busy" | "left_ptr_watch" => Some(Self::Progress),
			"crosshair" | "tcross" => Some(Self::Crosshair),
			"cell" | "plus" | "cross" => Some(Self::Cell),
			"vertical-text" => Some(Self::VerticalText),
			"move" | "fleur" | "pointer-move" => Some(Self::Move),
			"e-resize" | "right_side" => Some(Self::EResize),
			"ne-resize" | "top_right_corner" => Some(Self::NEResize),
			"nw-resize" | "top_left_corner" => Some(Self::NWResize),
			"n-resize" | "top_side" => Some(Self::NResize),
			"se-resize" | "bottom_right_corner" => Some(Self::SEResize),
			"sw-resize" | "bottom_left_corner" => Some(Self::SWResize),
			"s-resize" | "bottom_side" => Some(Self::SResize),
			"w-resize" | "left_side" => Some(Self::WResize),
			"ew-resize" | "sb_h_double_arrow" | "split_h" => Some(Self::EWResize),
			"ns-resize" | "sb_v_double_arrow" | "split_v" => Some(Self::NSResize),
			"nesw-resize" | "size_bdiag" | "size-bdiag" => Some(Self::NESWResize),
			"nwse-resize" | "size_fdiag" | "size-fdiag" => Some(Self::NWSEResize),
			"zoom-in" | "zoom_in" => Some(Self::ZoomIn),
			"zoom-out" | "zoom_out" => Some(Self::ZoomOut),
			"alias" | "dnd-link" => Some(Self::Alias),
			"copy" | "dnd-copy" => Some(Self::Copy),
			"not-allowed" | "forbidden" | "crossed_circle" => Some(Self::NotAllowed),
			"no-drop" | "dnd-no-drop" => Some(Self::NoDrop),
			"grab" | "openhand" | "hand1" => Some(Self::Grab),
			"grabbing" | "closedhand" | "dnd-none" => Some(Self::Grabbing),
			_ => None,
		}
	}

	/// Whether a query reports this name as supported. It lists the names the
	/// toolkit themes use (which is what [`PointerShape::from_name`] accepts
	/// plus `default`), so an xterm alias like `left_ptr` is accepted when
	/// setting a shape but reported as unsupported — exactly as kitty does.
	fn query_supported(name: &str) -> bool {
		matches!(
			name,
			"default"
				| "arrow"
				| "beam"
				| "text"
				| "pointer"
				| "hand"
				| "help"
				| "wait"
				| "progress"
				| "crosshair"
				| "cell"
				| "vertical-text"
				| "move"
				| "e-resize"
				| "ne-resize"
				| "nw-resize"
				| "n-resize"
				| "se-resize"
				| "sw-resize"
				| "s-resize"
				| "w-resize"
				| "ew-resize"
				| "ns-resize"
				| "nesw-resize"
				| "nwse-resize"
				| "zoom-in"
				| "zoom-out"
				| "alias"
				| "copy"
				| "not-allowed"
				| "no-drop"
				| "grab"
				| "grabbing"
		)
	}
}

impl Default for PointerShape {
	/// The shape used when none is set: the plain arrow.
	fn default() -> Self {
		Self::Default
	}
}

/// The shapes a query reports for the `__default__` and `__grabbed__` pseudo
/// names, which come from the embedder's configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PointerDefaults {
	/// The shape used when no shape is set (kitty's default: `beam`).
	pub default: PointerShape,
	/// The shape used while the mouse is grabbed (kitty's default: `arrow`).
	pub grabbed: PointerShape,
}

impl Default for PointerDefaults {
	fn default() -> Self {
		Self { default: PointerShape::Text, grabbed: PointerShape::Default }
	}
}

/// What one OSC 22 escape code did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerUpdate {
	/// The reply for a query: the payload of `ESC ] 22;<list> ST`, or `None`
	/// for a modification.
	pub reply:    Option<Vec<u8>>,
	/// Whether the escape code modified the stack, so the embedder must
	/// re-apply the current shape to the pointer (kitty only does that for the
	/// focused window, but doing it always is harmless).
	pub modified: bool,
}

/// The OSC 22 shape stack of one screen. The main and alternate screens have
/// their own, so a full screen program can switch away and back without losing
/// its shape; a terminal reset empties both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerStack {
	/// The stack, bottom first. `None` is kitty's "invalid" entry, which a
	/// `=` with no shape name sets and which means "no shape set".
	stack: Vec<Option<PointerShape>>,
}

impl PointerStack {
	/// The number of shapes the stack holds: the oldest shape is evicted as
	/// soon as a push would take it to 16 entries, so only 15 are ever held,
	/// odd as it is.
	pub(crate) const MAX_DEPTH: usize = 15;

	/// An empty stack.
	pub(crate) fn new() -> Self {
		Self::default()
	}

	/// The current shape, or `None` when the program has not set one (the
	/// embedder then uses its own default).
	pub(crate) fn current(&self) -> Option<PointerShape> {
		self.stack.last().copied().flatten()
	}

	/// Forgets all shapes (a terminal reset).
	pub(crate) fn reset(&mut self) {
		self.stack.clear();
	}

	/// Handles one OSC 22 payload (the bytes after `22;`).
	pub(crate) fn handle(&mut self, payload: &[u8], defaults: PointerDefaults) -> PointerUpdate {
		let text = String::from_utf8_lossy(payload);
		let (op, rest) = match text.as_bytes().first() {
			Some(&c @ (b'=' | b'>' | b'<' | b'?')) => (c, &text[1..]),
			_ => (b'=', text.as_ref()),
		};
		match op {
			b'=' | b'>' => {
				for name in rest.split(',') {
					if name.is_empty() && op == b'>' {
						continue;
					}
					self.change(op, name);
				}
				PointerUpdate { reply: None, modified: true }
			},
			b'<' => {
				self.stack.pop();
				PointerUpdate { reply: None, modified: true }
			},
			_ => {
				let list = self.query(rest, defaults);
				PointerUpdate { reply: Some(format!("22;{list}").into_bytes()), modified: false }
			},
		}
	}

	/// Sets (`=`) or pushes (`>`) one shape. Unknown names are ignored (kitty
	/// logs them); an empty name is the "no shape set" entry.
	fn change(&mut self, op: u8, name: &str) {
		let shape = PointerShape::from_name(name);
		if shape.is_none() && !name.is_empty() {
			return;
		}
		if op == b'=' {
			if let Some(top) = self.stack.last_mut() {
				*top = shape;
			} else {
				self.stack.push(shape);
			}
			return;
		}
		// kitty evicts the bottom entry when the push would make the stack 16
		// entries deep, so the oldest shape falls out first.
		if self.stack.len() >= Self::MAX_DEPTH {
			self.stack.remove(0);
		}
		self.stack.push(shape);
	}

	/// Answers a `?` query: `1`/`0` for each shape name, plus the three
	/// pseudo names, their answers joined with commas.
	fn query(&self, rest: &str, defaults: PointerDefaults) -> String {
		let mut answers = Vec::new();
		for name in rest.split(',') {
			let answer = if PointerShape::query_supported(name) {
				"1".to_owned()
			} else if name == "__default__" {
				defaults.default.css_name().to_owned()
			} else if name == "__grabbed__" {
				defaults.grabbed.css_name().to_owned()
			} else if name == "__current__" {
				self
					.current()
					.map_or_else(|| "0".to_owned(), |shape| shape.css_name().to_owned())
			} else {
				"0".to_owned()
			};
			answers.push(answer);
		}
		answers.join(",")
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Handles a payload with kitty's default shapes.
	fn handle(stack: &mut PointerStack, payload: &str) -> PointerUpdate {
		stack.handle(payload.as_bytes(), PointerDefaults::default())
	}

	/// The reply payload of a query.
	fn reply(stack: &mut PointerStack, payload: &str) -> String {
		let update = handle(stack, payload);
		assert!(!update.modified);
		String::from_utf8(update.reply.expect("no reply")).unwrap()
	}

	#[test]
	fn setting_a_shape() {
		let mut stack = PointerStack::new();
		assert_eq!(stack.current(), None);
		let update = handle(&mut stack, "pointer");
		assert!(update.modified && update.reply.is_none());
		assert_eq!(stack.current(), Some(PointerShape::Pointer));
		// The `=` prefix is the same as no prefix, and replaces the top.
		handle(&mut stack, "=wait");
		assert_eq!(stack.current(), Some(PointerShape::Wait));
		// X11 aliases and toolkit names are accepted too.
		handle(&mut stack, "left_ptr");
		assert_eq!(stack.current(), Some(PointerShape::Default));
		handle(&mut stack, "beam");
		assert_eq!(stack.current(), Some(PointerShape::Text));
		// An unknown name changes nothing; an empty one clears the shape.
		handle(&mut stack, "no-such-name");
		assert_eq!(stack.current(), Some(PointerShape::Text));
		handle(&mut stack, "");
		assert_eq!(stack.current(), None);
	}

	#[test]
	fn pushing_and_popping() {
		let mut stack = PointerStack::new();
		// Several names in one escape code: the last is the current shape.
		handle(&mut stack, ">wait,crosshair");
		assert_eq!(stack.current(), Some(PointerShape::Crosshair));
		handle(&mut stack, "<");
		assert_eq!(stack.current(), Some(PointerShape::Wait));
		// Popping an empty stack does nothing.
		handle(&mut stack, "<");
		assert_eq!(stack.current(), None);
		assert!(handle(&mut stack, "<").modified);
		handle(&mut stack, "<");
		assert_eq!(stack.current(), None);
		// Empty names are skipped when pushing.
		handle(&mut stack, ">pointer,,wait");
		assert_eq!(stack.current(), Some(PointerShape::Wait));
		handle(&mut stack, "<");
		assert_eq!(stack.current(), Some(PointerShape::Pointer));
		handle(&mut stack, "<");
		assert_eq!(stack.current(), None);
	}

	#[test]
	fn a_set_on_an_empty_stack_pushes() {
		let mut stack = PointerStack::new();
		handle(&mut stack, "=pointer");
		assert_eq!(stack.current(), Some(PointerShape::Pointer));
		handle(&mut stack, "=wait");
		assert_eq!(stack.current(), Some(PointerShape::Wait));
		handle(&mut stack, "<");
		assert_eq!(stack.current(), None, "the set entry was on the stack");
	}

	#[test]
	fn the_stack_depth_is_kittys_fifteen() {
		let mut stack = PointerStack::new();
		// Push 20 distinct shapes: each push past the limit drops the oldest.
		for i in 0..20 {
			let name = PointerShape::ALL[i].css_name();
			handle(&mut stack, &format!(">{name}"));
		}
		assert_eq!(stack.stack.len(), PointerStack::MAX_DEPTH);
		// Popping everything leaves the last pushes, oldest first.
		let mut seen = Vec::new();
		while let Some(shape) = stack.current() {
			seen.push(shape);
			handle(&mut stack, "<");
		}
		seen.reverse();
		let expect: Vec<_> = (5..20).map(|i| PointerShape::ALL[i]).collect();
		assert_eq!(seen, expect);
	}

	#[test]
	fn queries_report_support_and_specials() {
		let mut stack = PointerStack::new();
		assert_eq!(reply(&mut stack, "?pointer,crosshair,no-such-name,wait"), "22;1,1,0,1");
		// The pseudo names answer with a shape name, not 0/1.
		assert_eq!(reply(&mut stack, "?__current__"), "22;0");
		handle(&mut stack, ">grab");
		assert_eq!(reply(&mut stack, "?__current__,__default__,__grabbed__"), "22;grab,text,default");
		// An empty query list is one empty name, which is unsupported.
		assert_eq!(reply(&mut stack, "?"), "22;0");
		assert_eq!(reply(&mut stack, "?"), "22;0");
	}

	#[test]
	fn x11_aliases_are_accepted_but_not_reported() {
		let mut stack = PointerStack::new();
		assert_eq!(reply(&mut stack, "?left_ptr,xterm,hand2,arrow,beam,hand"), "22;0,0,0,1,1,1");
		handle(&mut stack, ">hand2");
		assert_eq!(stack.current(), Some(PointerShape::Pointer));
	}

	#[test]
	fn every_css_name_round_trips() {
		for shape in PointerShape::ALL {
			assert_eq!(PointerShape::from_name(shape.css_name()), Some(shape));
			assert!(PointerShape::query_supported(shape.css_name()), "{}", shape.css_name());
		}
		assert_eq!(PointerShape::from_name(""), None);
		assert_eq!(PointerShape::from_name("Pointer"), None, "names are case sensitive");
	}

	#[test]
	fn reset_empties_the_stack() {
		let mut stack = PointerStack::new();
		handle(&mut stack, ">grab,grabbing");
		stack.reset();
		assert_eq!(stack.current(), None);
		assert_eq!(reply(&mut stack, "?__current__"), "22;0");
	}

	#[test]
	fn invalid_utf8_is_replaced() {
		let mut stack = PointerStack::new();
		let update = stack.handle(b"\xff\xfepointer", PointerDefaults::default());
		assert!(update.modified);
		assert_eq!(stack.current(), None, "the replacement characters are not a shape");
	}
}
