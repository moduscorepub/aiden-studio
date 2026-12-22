//! Tool gestures and the routing between them.
//!
//! Each tool is a [`Gesture`]: a state machine over [`Core`] fed page-space
//! pointer input. [`Tools`] owns the active one, swaps in transient ones
//! (Space or the middle button pans, a pen's eraser end erases, from any
//! tool) and restores the active tool when they end, and sends creation
//! tools back to select after a shape unless the tool lock is on.
//!
//! Tools that mark the page hand two presses to the select tool, as
//! markup tools (`CleanShot` X, Preview) do: one on an object (a text box,
//! a sticky note, a shape, an arrow; not ink, which they draw over, nor an
//! image, which they draw on) moves it, selects it or, twice, edits its
//! text (a pointer hovering one shows the move cursor), and the press that
//! ends typing only ends it, so a tap away from the text leaves no dot or
//! new box. A shape still selected goes when the tool marks again.
//! Connectors draw from an object: they attach to it.
//!
//! Fingers: one finger works the active tool until a pen is seen (or the
//! user chooses pencil-only drawing); from then on only pens draw and a
//! finger selects, moves and pans as the select tool does on touch, as in
//! Freeform. The select tool on touch pans from empty canvas, draws a
//! marquee after a finger held still there, and opens the object menu for
//! a finger held still on a shape. Two fingers pinch.

mod arrow;
mod curve;
mod draw;
mod eraser;
mod geo;
mod hand;
pub mod laser;
mod note;
mod polygon;
pub(crate) mod route;
pub(super) mod select;
mod text;

use aiden_math::{DSize, DVec2};
use aiden_ui::{Cursor, Key, Modifiers, PointerType};

use self::route::{Route, Router};
use super::{Button, Core, Pencil, Pointer, Request, Tool};
use crate::{
	geom::DRect,
	model::Kind,
	overlay::{self, Instrument, Shadow},
};

/// The hovering pointer's landing dot's radius, view px: ink this close
/// to the landing point lies under the dot.
const LANDING: f64 = 3.0;

/// One pointer event as gestures see it.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
	/// The event (view px).
	pub pointer: &'a Pointer,
	/// Its page point.
	pub page:    DVec2,
}

/// A tool's state machine.
pub trait Gesture {
	/// A press.
	fn down(&mut self, core: &mut Core, input: Input<'_>);
	/// A move while pressed, or a hover move when nothing is pressed.
	fn moved(&mut self, core: &mut Core, input: Input<'_>);
	/// A release.
	fn up(&mut self, core: &mut Core, input: Input<'_>);
	/// Abandon the gesture in progress, undoing what it committed
	/// (Escape, a cancelled pointer, a tool switch mid-drag).
	fn cancel(&mut self, core: &mut Core);
	/// Complete the gesture in progress as if released where it is (before
	/// a command runs mid-gesture: undo, delete, a tool key). Default:
	/// [`Gesture::cancel`].
	fn finish(&mut self, core: &mut Core) {
		self.cancel(core);
	}
	/// Timers (hold-to-snap, edge scroll); whether another tick is wanted.
	fn tick(&mut self, core: &mut Core) -> bool {
		let _ = core;
		false
	}
	/// A key while the tool is active (Enter closes a polygon, Shift
	/// constrains); whether it was used.
	fn key(&mut self, core: &mut Core, key: &Key, mods: Modifiers, down: bool) -> bool {
		let _ = (core, key, mods, down);
		false
	}
	/// The pointer stopped hovering for this gesture (it left the view, or
	/// another gesture takes the input now): drop what it shows only for a
	/// hovering pointer. The pointer's [`Tip`](crate::overlay::Tip) is
	/// cleared by [`Tools`] itself.
	fn leave(&mut self, core: &mut Core) {
		let _ = core;
	}
	/// Whether a gesture is in progress.
	fn busy(&self) -> bool;
	/// Whether the gesture made a shape and the tool would now hand back
	/// to select (cleared by reading).
	fn created(&mut self) -> bool {
		false
	}
	/// The cursor over the view.
	fn cursor(&self, core: &Core) -> Cursor;
}

/// Whether a shape is painted within the landing dot around page point
/// `page` (shapes the overlay hides do not count).
fn inked(core: &Core, page: DVec2) -> bool {
	let reach = LANDING / core.camera.zoom;
	let mut near = Vec::new();
	core
		.doc
		.query(DRect::from_center_size(page, DSize::splat(reach * 2.0)), &mut near);
	near.iter().any(|&id| {
		!core.overlay.hidden.contains(&id)
			&& core.skeleton(id).is_some_and(|skeleton| {
				let local = core.doc.transform(id).inverse().transform_point2(page);
				skeleton.hit(local, reach).is_some()
			})
	})
}

/// How far (view px) past an object's outline a tool that marks still
/// grabs it: little, so marks made beside it stay marks.
const GRAB_PX: f64 = 3.0;

/// Whether the topmost unlocked shape at page point `page` is an object a
/// tool that marks moves instead of marking over: anything but ink (drawn
/// over) and images (drawn on).
fn object_at(core: &Core, page: DVec2) -> bool {
	core
		.leaf_near(page, GRAB_PX / core.camera.zoom)
		.and_then(|id| core.doc.shape(id))
		.is_some_and(|s| !matches!(s.kind, Kind::Ink(_) | Kind::Image(_)))
}

/// The gesture for `tool`.
#[must_use]
pub fn gesture(tool: Tool) -> Box<dyn Gesture> {
	match tool {
		Tool::Select => Box::new(select::Select::default()),
		Tool::Lasso => Box::new(select::Select::lasso()),
		Tool::Hand => Box::new(hand::Hand::default()),
		Tool::Laser => Box::new(laser::Laser::default()),
		Tool::Draw => Box::new(draw::Draw::new(crate::model::Pen::Ink)),
		Tool::Highlight => Box::new(draw::Draw::new(crate::model::Pen::Highlighter)),
		Tool::Eraser => Box::new(eraser::Eraser::default()),
		Tool::Arrow => Box::new(arrow::Connector::new(false)),
		Tool::Line => Box::new(arrow::Connector::new(true)),
		Tool::Geo(crate::model::Form::Note) => Box::new(note::NoteTool::default()),
		Tool::Geo(form) => Box::new(geo::GeoTool::new(form)),
		Tool::Polygon => Box::new(polygon::PolygonTool::default()),
		Tool::Curve => Box::new(curve::CurveTool::default()),
		Tool::Text => Box::new(text::TextTool::default()),
	}
}

/// Why a transient tool stands in for the active one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
	/// Space is held (hand until Space and the pointer are both up).
	Space,
	/// The middle button pans (until it lifts).
	Middle,
	/// A pen's eraser end (until it lifts).
	Eraser,
	/// A finger while only pens draw: it selects and pans (until it lifts).
	Finger,
	/// A press on an object, or a pointer hovering one, with a tool that
	/// would mark it ([`Tools::grabs`]): it moves, selects or edits the
	/// object (until it lifts, or hovers off it).
	Grab,
}

/// A tool standing in for the active one.
struct Transient {
	why:     Why,
	gesture: Box<dyn Gesture>,
}

/// Whether `tool` puts something on the page where it presses: ink, a
/// shape, a text box.
const fn marks(tool: Tool) -> bool {
	!matches!(tool, Tool::Select | Tool::Lasso | Tool::Hand | Tool::Eraser | Tool::Laser)
}

/// Whether a tool hands back to select after making a shape.
const fn one_shot(tool: Tool) -> bool {
	matches!(
		tool,
		Tool::Arrow | Tool::Line | Tool::Geo(_) | Tool::Polygon | Tool::Curve | Tool::Text
	)
}

/// The active tool, transient tools and the tool lock.
pub struct Tools {
	tool:      Tool,
	active:    Box<dyn Gesture>,
	transient: Option<Transient>,
	lock:      bool,
	router:    Router,
	/// Space is held.
	space:     bool,
	/// The contact the gesture in progress belongs to.
	owner:     Option<u32>,
	/// The latest pointer event, replayed when the camera moves under a
	/// gesture.
	last:      Option<Pointer>,
	/// The tool a Pencil double tap left for the eraser.
	before:    Option<Tool>,
	/// The pen's latest view position.
	pen_at:    Option<DVec2>,
	/// The contact whose press ended typing with a tool that marks: it does
	/// nothing more until it lifts.
	ended:     Option<u32>,
}

impl Default for Tools {
	fn default() -> Self {
		Self {
			tool:      Tool::Select,
			active:    gesture(Tool::Select),
			transient: None,
			lock:      false,
			router:    Router::default(),
			space:     false,
			owner:     None,
			last:      None,
			before:    None,
			pen_at:    None,
			ended:     None,
		}
	}
}

impl Tools {
	/// The chosen tool.
	pub const fn tool(&self) -> Tool {
		self.tool
	}

	/// Whether creation tools stay armed.
	pub const fn locked(&self) -> bool {
		self.lock
	}

	/// Flips the tool lock.
	pub const fn toggle_lock(&mut self) {
		self.lock = !self.lock;
	}

	/// The router (pencil-only drawing).
	pub const fn router(&self) -> &Router {
		&self.router
	}

	/// The router, to change.
	pub const fn router_mut(&mut self) -> &mut Router {
		&mut self.router
	}

	/// The gesture input goes to now: a transient tool, else the active one.
	fn current(&mut self) -> &mut dyn Gesture {
		match &mut self.transient {
			Some(t) => t.gesture.as_mut(),
			None => self.active.as_mut(),
		}
	}

	/// Whether a gesture is in progress.
	pub fn busy(&self) -> bool {
		self.transient.as_ref().is_some_and(|t| t.gesture.busy()) || self.active.busy()
	}

	/// Switches the tool, finishing whatever is in progress.
	pub fn set_tool(&mut self, core: &mut Core, tool: Tool) {
		self.finish(core);
		super::crop::end(core);
		self.unhover(core);
		self.transient = None;
		if tool != self.tool {
			self.tool = tool;
			self.active = gesture(tool);
		}
		if tool == Tool::Eraser && !core.selection.is_empty() {
			// The eraser works on everything it passes; a selection box
			// lingering under it would read as a scope it does not have.
			core.set_selection(Vec::new());
		}
		core.overlay.targets.clear();
		core.overlay.hover = None;
	}

	/// Completes the gesture in progress as if released (before a command).
	pub fn finish(&mut self, core: &mut Core) {
		if let Some(t) = &mut self.transient
			&& t.gesture.busy()
		{
			t.gesture.finish(core);
		}
		if self.active.busy() {
			self.active.finish(core);
		}
		self.owner = None;
		core.mark();
		self.settle_transient(core);
		self.hop(core);
	}

	/// The hovering pointer's previews go: the gestures that had the input
	/// drop theirs and the pointer's tip vanishes. Runs whenever the gesture
	/// receiving input changes and when the pointer leaves, so no preview is
	/// ever left behind.
	fn unhover(&mut self, core: &mut Core) {
		if let Some(t) = &mut self.transient {
			t.gesture.leave(core);
		}
		self.active.leave(core);
		core.overlay.tip = None;
		core.overlay.shadow = None;
		core.overlay.inked = false;
	}

	/// Abandons the gesture in progress, undoing what it committed.
	pub fn cancel(&mut self, core: &mut Core) {
		if let Some(t) = &mut self.transient
			&& t.gesture.busy()
		{
			t.gesture.cancel(core);
		}
		if self.active.busy() {
			self.active.cancel(core);
		}
		self.owner = None;
		self.settle_transient(core);
	}

	/// Abandons the gesture without undoing (its shapes went elsewhere):
	/// the open step is sealed first so nothing is bailed.
	pub fn abandon(&mut self, core: &mut Core) {
		core.history.mark();
		self.cancel(core);
	}

	/// Drops a transient tool whose reason is gone and whose gesture ended.
	fn settle_transient(&mut self, core: &mut Core) {
		if let Some(t) = &mut self.transient
			&& !t.gesture.busy()
			&& (t.why != Why::Space || !self.space)
		{
			t.gesture.leave(core);
			core.overlay.tip = None;
			core.overlay.shadow = None;
			core.overlay.inked = false;
			self.transient = None;
		}
	}

	/// After a creation: back to select unless locked.
	fn hop(&mut self, core: &mut Core) {
		if self.active.created() && !self.lock && one_shot(self.tool) && !self.active.busy() {
			self.unhover(core);
			self.tool = Tool::Select;
			self.active = gesture(Tool::Select);
			core.overlay.targets.clear();
		}
	}

	/// A transient tool for this press (or a hovering eraser end), unless
	/// one is already up; what the replaced gesture showed for the hovering
	/// pointer goes.
	fn arm(&mut self, core: &mut Core, why: Why) {
		let tool = match why {
			Why::Space | Why::Middle => Tool::Hand,
			Why::Eraser => Tool::Eraser,
			Why::Finger | Why::Grab => Tool::Select,
		};
		match &self.transient {
			Some(t) if t.why == why => {},
			_ => {
				self.unhover(core);
				self.transient = Some(Transient { why, gesture: gesture(tool) });
			},
		}
	}

	/// Whether a finger pressing now selects and pans instead of working
	/// the active tool: only pens draw, and the tool is neither the select
	/// tool (which does that for fingers itself) nor the hand.
	fn finger_selects(&self, p: &Pointer) -> bool {
		p.device == PointerType::Touch
			&& self.router.pencil_only()
			&& !matches!(self.tool, Tool::Select | Tool::Hand)
	}

	/// Whether a press at page point `page` moves the object there instead
	/// of working the tool: the tool marks, is no connector (those attach to
	/// it) and has no figure under way (a polygon's next vertex).
	fn grabs(&self, core: &Core, page: DVec2) -> bool {
		marks(self.tool)
			&& !matches!(self.tool, Tool::Arrow | Tool::Line)
			&& !self.active.busy()
			&& object_at(core, page)
	}

	/// A hover move: a pen flipped to its eraser end hovers with the eraser
	/// (its circle shows where it would erase), a pointer over an object the
	/// tool would move hovers with the select tool, and either hands the
	/// hover back to the tool when it no longer applies.
	fn hover(&mut self, core: &mut Core, p: &Pointer) {
		let why = self.transient.as_ref().map(|t| t.why);
		if p.button == Button::Eraser {
			if why != Some(Why::Eraser) {
				self.arm(core, Why::Eraser);
			}
			return;
		}
		// No contact is down: a pen still pressing is no hover.
		let over = self.owner.is_none() && self.grabs(core, core.page(p.pos));
		if why == Some(Why::Eraser) || (why == Some(Why::Grab) && !over) {
			self.settle_transient(core);
		}
		if over && self.transient.is_none() {
			self.arm(core, Why::Grab);
		}
	}

	/// Casts the hovering pen's shadow at page point `page` for the tools
	/// that mark where it lands (none for other tools and devices), and
	/// notes whether ink lies under its landing dot.
	fn shade(&self, core: &mut Core, p: &Pointer, page: DVec2) {
		let tool = match &self.transient {
			Some(t) => (t.why == Why::Eraser).then_some(Instrument::Eraser),
			None => match self.tool {
				Tool::Draw => Some(Instrument::Pen),
				Tool::Highlight => Some(Instrument::Marker),
				Tool::Eraser => Some(Instrument::Eraser),
				Tool::Laser | Tool::Lasso => Some(Instrument::Pencil),
				_ => None,
			},
		};
		core.overlay.shadow = tool
			.filter(|_| p.device == PointerType::Pen)
			.map(|tool| Shadow { at: page, lean: overlay::lean(p.tilt), tool });
		core.overlay.inked =
			(core.overlay.tip.is_some() || core.overlay.shadow.is_some()) && inked(core, page);
	}

	/// A press.
	pub fn down(&mut self, core: &mut Core, p: &Pointer) {
		core.now = p.time;
		core.coarse = p.device != PointerType::Mouse;
		// A press ends the in-place edit, keeping what was typed.
		let typed = core.editing.is_some();
		if typed {
			super::edit::end(core);
		}
		if p.device == PointerType::Pen {
			self.pen_at = Some(p.pos);
			// It touches the paper: nothing hovers.
			core.overlay.shadow = None;
		}
		let route = self.router.down(p);
		match route {
			Route::Ignore => {},
			Route::Tap(n) => self.tap(core, n),
			Route::Pinch { center, scale, end } => {
				// A second finger: whatever the first one started stops.
				self.cancel(core);
				core.mark();
				let room = core.room();
				core
					.motion
					.pinch(&mut core.camera, center, scale, end, p.time, &room);
			},
			Route::Tool | Route::Erase => {
				self.yield_contact(core, p.id);
				if p.button == Button::Secondary {
					self.context(core, p);
					return;
				}
				core.mark();
				let page = core.page(p.pos);
				if route == Route::Erase || p.button == Button::Eraser {
					self.arm(core, Why::Eraser);
				} else if p.button == Button::Middle {
					self.arm(core, Why::Middle);
				} else if self.space {
					self.arm(core, Why::Space);
				} else if self.finger_selects(p) {
					self.arm(core, Why::Finger);
				} else if self.grabs(core, page) {
					self.arm(core, Why::Grab);
				} else {
					if self
						.transient
						.as_ref()
						.is_some_and(|t| matches!(t.why, Why::Eraser | Why::Grab))
					{
						// The pen hovered with its eraser end, or over an object,
						// and now presses its tip elsewhere.
						self.settle_transient(core);
					}
					if marks(self.tool) && !self.active.busy() {
						// Marking again lets go of what a press on an object (or
						// typing) left selected: the style in hand is the tool's.
						core.set_selection(Vec::new());
						if typed {
							self.ended = Some(p.id);
							return;
						}
					}
				}
				self.last = Some(p.clone());
				self.owner = Some(p.id);
				self.current().down(core, Input { pointer: p, page });
			},
		}
	}

	/// A new contact took over: a gesture another contact owns stops.
	fn yield_contact(&mut self, core: &mut Core, id: u32) {
		if self.owner.is_some_and(|o| o != id) && self.busy() {
			self.cancel(core);
		}
	}

	/// A secondary press: commits a drag in progress, selects the shape
	/// under it when unselected, and asks for the object menu.
	fn context(&mut self, core: &mut Core, p: &Pointer) {
		if self.busy() {
			self.finish(core);
		}
		let page = core.page(p.pos);
		if let Some(hit) = core.shape_at(page)
			&& !core.selection.contains(&hit)
		{
			core.focus = core.parent(hit);
			core.set_selection(vec![hit]);
		}
		core.request(Request::Menu { at: p.pos });
	}

	/// A finished multi-finger tap.
	fn tap(&mut self, core: &mut Core, n: u8) {
		self.finish(core);
		match n {
			2 => {
				core.undo();
			},
			3 => {
				core.redo();
			},
			_ => {},
		}
	}

	/// A move.
	pub fn moved(&mut self, core: &mut Core, p: &Pointer) {
		core.now = p.time;
		if p.device == PointerType::Pen {
			self.pen_at = Some(p.pos);
		}
		match self.router.moved(p) {
			Route::Pinch { center, scale, end } => {
				let room = core.room();
				core
					.motion
					.pinch(&mut core.camera, center, scale, end, p.time, &room);
			},
			Route::Tap(_) | Route::Ignore => {},
			Route::Tool | Route::Erase => {
				if self.ended == Some(p.id) || (self.busy() && self.owner.is_some_and(|o| o != p.id)) {
					return;
				}
				let hovering = !self.busy();
				if hovering {
					self.hover(core, p);
				}
				self.last = Some(p.clone());
				let page = core.page(p.pos);
				self.current().moved(core, Input { pointer: p, page });
				if hovering {
					self.shade(core, p, page);
				}
			},
		}
	}

	/// A release.
	pub fn up(&mut self, core: &mut Core, p: &Pointer) {
		core.now = p.time;
		match self.router.up(p) {
			Route::Pinch { center, scale, end } => {
				let room = core.room();
				core
					.motion
					.pinch(&mut core.camera, center, scale, end, p.time, &room);
			},
			Route::Tap(n) => self.tap(core, n),
			Route::Ignore => {},
			Route::Tool | Route::Erase => {
				if self.ended.take_if(|&mut e| e == p.id).is_some() {
					return;
				}
				if p.button == Button::Secondary || self.owner.is_some_and(|o| o != p.id) {
					return;
				}
				self.last = Some(p.clone());
				let page = core.page(p.pos);
				self.current().up(core, Input { pointer: p, page });
				if !self.busy() {
					self.owner = None;
					core.mark();
				}
				if p.device == PointerType::Touch {
					// A lifted finger is gone: nothing hovers where it was.
					self.unhover(core);
				}
				self.settle_transient(core);
				self.hop(core);
				if p.device != PointerType::Touch && p.button == Button::Primary && !self.busy() {
					// A mouse or pen left over an object (one it just moved)
					// hovers it again.
					self.hover(core, p);
				}
			},
		}
	}

	/// The host took contact `id` away (or the window lost focus): its
	/// gesture is abandoned and transient tools end.
	pub fn pointer_cancel(&mut self, core: &mut Core, id: u32) {
		self.ended.take_if(|&mut e| e == id);
		if self.router.cancel(id) {
			let room = core.room();
			core.motion.cancel_pinch(&core.camera, core.now, &room);
		}
		if self.owner.is_none_or(|o| o == id) {
			self.cancel(core);
		}
		self.space = false;
		if !self.busy() {
			self.unhover(core);
			self.transient = None;
		}
		core.overlay.hover = None;
	}

	/// The pointer left the view.
	pub fn leave(&mut self, core: &mut Core) {
		if !self.busy() {
			core.overlay.hover = None;
			self.unhover(core);
			if self
				.transient
				.as_ref()
				.is_some_and(|t| matches!(t.why, Why::Eraser | Why::Grab))
			{
				self.settle_transient(core);
			}
		}
	}

	/// The camera moved under a gesture: the pointer now sits over another
	/// page point, so the gesture sees a move there.
	pub fn replay(&mut self, core: &mut Core) {
		if !self.busy() {
			return;
		}
		if let Some(p) = self.last.clone() {
			let page = core.page(p.pos);
			self.current().moved(core, Input { pointer: &p, page });
		}
	}

	/// Space and the tool's own keys; whether the key was used.
	pub fn key(&mut self, core: &mut Core, key: &Key, mods: Modifiers, down: bool) -> bool {
		if *key == Key::Space {
			self.space = down;
			if down {
				if !self.busy() {
					self.arm(core, Why::Space);
				}
			} else {
				self.settle_transient(core);
			}
			return true;
		}
		let used = self.current().key(core, key, mods, down);
		if used && !self.busy() {
			core.mark();
			self.hop(core);
		}
		used
	}

	/// An Apple Pencil gesture.
	pub fn pencil(&mut self, core: &mut Core, gesture: Pencil) {
		match gesture {
			Pencil::DoubleTap => {
				if self.tool == Tool::Eraser {
					let back = self.before.take().unwrap_or(Tool::Draw);
					self.set_tool(core, back);
				} else {
					self.before = Some(self.tool);
					self.set_tool(core, Tool::Eraser);
				}
			},
			Pencil::Squeeze => {
				let at = self.pen_at.unwrap_or(core.view * 0.5);
				core.request(Request::Palette { at });
			},
		}
	}

	/// Timers; whether another tick is wanted.
	pub fn tick(&mut self, core: &mut Core) -> bool {
		self.current().tick(core)
	}

	/// The cursor over the view.
	pub fn cursor(&self, core: &Core) -> Cursor {
		match &self.transient {
			// Over an object the tool would move, the press moves it.
			Some(t) if t.why == Why::Grab => match t.gesture.cursor(core) {
				Cursor::Default => Cursor::Move,
				cursor => cursor,
			},
			Some(t) => t.gesture.cursor(core),
			None => self.active.cursor(core),
		}
	}
}
