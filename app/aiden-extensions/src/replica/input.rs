//! The one keyed event shape every replica path carries: a native listener,
//! the pane script's `event(ui, ev)` hook, the service's `event` hook and the
//! daemon wire (postcard). Hosts never see a raw document event.
use serde::{Deserialize, Serialize};
use aiden_ui::{Document, Event, EventKind, Key, Modifiers, NodeId, PointerButton, PointerType};

use super::{MAX_BATCH, MAX_PACKET, UiOp, data};

/// Longest authored key, event or action name.
pub(crate) const NAME_LIMIT: usize = 128;

/// Modifier keys held during the event. `primary` is ⌘ on Apple keyboards and
/// Ctrl elsewhere; `secondary` is ⌃ on Apple keyboards and Super elsewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mods {
	/// Shift.
	pub shift:     bool,
	/// Option / Alt.
	pub alt:       bool,
	/// The platform shortcut key.
	pub primary:   bool,
	/// The other control key.
	pub secondary: bool,
}
impl From<Modifiers> for Mods {
	fn from(m: Modifiers) -> Self {
		Self { shift: m.shift, alt: m.alt, primary: m.primary, secondary: m.secondary }
	}
}

/// The pointer button behind a pointer event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
	/// Main button (a touch tap included).
	Primary,
	/// Secondary button, ⌃-click on a Mac and a touch long press.
	Secondary,
	/// Middle button.
	Middle,
}
#[cfg(native)]
impl Button {
	const fn name(self) -> &'static str {
		match self {
			Self::Primary => "primary",
			Self::Secondary => "secondary",
			Self::Middle => "middle",
		}
	}
}

/// The device behind a pointer event (DOM `pointerType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Device {
	/// A mouse or trackpad.
	#[default]
	Mouse,
	/// A stylus.
	Pen,
	/// A finger on a touch screen.
	Touch,
}
#[cfg(native)]
impl Device {
	const fn name(self) -> &'static str {
		match self {
			Self::Mouse => "mouse",
			Self::Pen => "pen",
			Self::Touch => "touch",
		}
	}
}

/// Which pointer a pointer event is about, so a script tells concurrent
/// contacts apart and orders what it hears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointerInfo {
	/// Stable while the contact lasts (DOM `pointerId`): 1 for the mouse.
	pub id:        u32,
	/// Its device.
	pub device:    Device,
	/// The primary pointer of its kind (DOM `isPrimary`).
	pub primary:   bool,
	/// Pressure in thousandths, `0..=1000`.
	pub pressure:  u16,
	/// Moves folded into this `pointermove` since the last one delivered
	/// (1 when none were), so a scrubber can tell a coalesced jump.
	pub coalesced: u16,
	/// Document time of the event, whole ms.
	pub time:      u64,
}
impl PointerInfo {
	/// The pointer behind a pointer event; `None` for other kinds.
	pub(crate) fn of(ev: &Event) -> Option<Self> {
		matches!(
			ev.kind,
			EventKind::PointerDown
				| EventKind::PointerUp
				| EventKind::PointerMove
				| EventKind::PointerCancel
				| EventKind::PointerEnter
				| EventKind::PointerLeave
				| EventKind::Click
				| EventKind::DblClick
		)
		.then(|| Self {
			id:        ev.pointer.id,
			device:    match ev.pointer.kind {
				PointerType::Mouse => Device::Mouse,
				PointerType::Pen => Device::Pen,
				PointerType::Touch => Device::Touch,
			},
			primary:   ev.pointer.primary,
			pressure:  (ev.pointer.pressure.clamp(0.0, 1.0) * 1000.0).round() as u16,
			coalesced: 1,
			time:      ev.time.max(0.0) as u64,
		})
	}
}

/// A keyed event from one instance's bound node.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiEvent {
	/// Authored key of the node the binding is on.
	pub key:       String,
	/// Bound event name (`click`, `keydown`, `shortcut`, …) or, for a
	/// script's `ui.send`, the name it chose.
	pub name:      String,
	/// Field text, DOM key name, shortcut action, drop text or sent value.
	pub value:     String,
	/// Innermost authored key under the pointer or focus (`key` itself when
	/// nothing keyed lies between).
	pub target:    String,
	/// Held modifiers.
	pub mods:      Mods,
	/// Pointer button of a pointer event.
	pub button:    Option<Button>,
	/// Click count of a click, dblclick or press.
	pub clicks:    u8,
	/// Pointer position in CSS px from the bound node's border box; a
	/// `scroll`'s viewport width (`clientWidth`), which keeps the wire
	/// format older hosts read.
	pub x:         i32,
	/// Pointer position in CSS px from the bound node's border box; a
	/// `scroll`'s viewport height (`clientHeight`).
	pub y:         i32,
	/// Pointer position in viewport CSS px (to place a layer at the
	/// pointer); a `scroll`'s content width (`scrollWidth`).
	pub client_x:  i32,
	/// Pointer position in viewport CSS px; a `scroll`'s content height
	/// (`scrollHeight`).
	pub client_y:  i32,
	/// Wheel delta or scroll offset in CSS px.
	pub dx:        i32,
	/// Wheel delta or scroll offset in CSS px.
	pub dy:        i32,
	/// A text field's `(anchor, caret)` byte offsets.
	pub selection: Option<(u32, u32)>,
	/// The pointer of a pointer event.
	pub pointer:   Option<PointerInfo>,
}
impl UiEvent {
	/// A named event carrying only a value (`ui.send`, primitive events).
	pub fn named(key: &str, name: &str, value: &str) -> Self {
		Self { key: key.into(), name: name.into(), value: value.into(), ..Self::default() }
	}

	/// Describe `ev` as heard by the node bound at `key`. `target` names the
	/// innermost keyed node; pointer coordinates are made local to `node`.
	pub(crate) fn capture(
		doc: &Document,
		node: NodeId,
		key: &str,
		name: &str,
		target: &str,
		ev: &Event,
	) -> Self {
		let rect = doc.rect_now(node).raw();
		let pointer = ev.x != 0.0 || ev.y != 0.0;
		let field = doc.node(node).input();
		let is_field =
			matches!(doc.node(node).tag(), Some(aiden_ui::Tag::Input | aiden_ui::Tag::Textarea));
		Self {
			key:       key.into(),
			name:      name.into(),
			value:     String::new(),
			target:    target.into(),
			mods:      ev.mods.into(),
			button:    matches!(
				ev.kind,
				aiden_ui::EventKind::Click
					| aiden_ui::EventKind::DblClick
					| aiden_ui::EventKind::PointerDown
					| aiden_ui::EventKind::PointerUp
			)
			.then_some(match ev.button {
				PointerButton::Primary => Some(Button::Primary),
				PointerButton::Secondary => Some(Button::Secondary),
				PointerButton::Auxiliary => Some(Button::Middle),
				_ => None,
			})
			.flatten(),
			clicks:    ev.clicks.min(u32::from(u8::MAX)) as u8,
			x:         if pointer {
				(ev.x - rect.x).round() as i32
			} else {
				0
			},
			y:         if pointer {
				(ev.y - rect.y).round() as i32
			} else {
				0
			},
			client_x:  ev.x.round() as i32,
			client_y:  ev.y.round() as i32,
			dx:        ev.delta.x.round() as i32,
			dy:        ev.delta.y.round() as i32,
			selection: is_field.then(|| (field.anchor() as u32, field.caret() as u32)),
			pointer:   PointerInfo::of(ev),
		}
	}

	/// Reject what no binding or `ui.send` can produce.
	pub(crate) fn check(&self) -> Result<(), String> {
		if self.key.is_empty()
			|| self.key.len() > NAME_LIMIT
			|| self.name.is_empty()
			|| self.name.len() > NAME_LIMIT
			|| self.target.len() > NAME_LIMIT
			|| self.value.len() > MAX_PACKET / 2
			|| self
				.pointer
				.is_some_and(|p| p.pressure > 1000 || p.coalesced == 0)
		{
			return Err("invalid UI event".into());
		}
		Ok(())
	}

	/// Encode for the daemon wire.
	pub fn encode(&self) -> Result<Vec<u8>, String> {
		self.check()?;
		postcard::to_allocvec(self).map_err(|e| e.to_string())
	}

	/// Decode and bound a wire event.
	pub fn decode(bytes: &[u8]) -> Result<Self, String> {
		if bytes.len() > MAX_PACKET {
			return Err("UI event exceeds packet limit".into());
		}
		let ev: Self = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
		ev.check()?;
		Ok(ev)
	}

	/// The table a pane script's `event(ui, ev)` hook, a service's `event`
	/// hook and a window half's handler receive.
	#[cfg(native)]
	pub fn table(&self, lua: &mlua::Lua) -> mlua::Result<mlua::Table> {
		let t = lua.create_table_with_capacity(0, 24)?;
		t.raw_set("key", self.key.as_str())?;
		t.raw_set("ev", self.name.as_str())?;
		t.raw_set("value", self.value.as_str())?;
		let target = if self.target.is_empty() {
			&self.key
		} else {
			&self.target
		};
		t.raw_set("target", target.as_str())?;
		t.raw_set("shift", self.mods.shift)?;
		t.raw_set("alt", self.mods.alt)?;
		t.raw_set("primary", self.mods.primary)?;
		t.raw_set("secondary", self.mods.secondary)?;
		if let Some(b) = self.button {
			t.raw_set("button", b.name())?;
		}
		t.raw_set("clicks", self.clicks)?;
		if self.name == "scroll" {
			// A scroll's offset, viewport and content, as the DOM names them.
			t.raw_set("scrollLeft", self.dx)?;
			t.raw_set("scrollTop", self.dy)?;
			t.raw_set("clientWidth", self.x)?;
			t.raw_set("clientHeight", self.y)?;
			t.raw_set("scrollWidth", self.client_x)?;
			t.raw_set("scrollHeight", self.client_y)?;
			t.raw_set("x", 0)?;
			t.raw_set("y", 0)?;
			t.raw_set("clientX", 0)?;
			t.raw_set("clientY", 0)?;
		} else {
			t.raw_set("x", self.x)?;
			t.raw_set("y", self.y)?;
			t.raw_set("clientX", self.client_x)?;
			t.raw_set("clientY", self.client_y)?;
		}
		t.raw_set("dx", self.dx)?;
		t.raw_set("dy", self.dy)?;
		if let Some((anchor, caret)) = self.selection {
			t.raw_set("anchor", anchor)?;
			t.raw_set("caret", caret)?;
		}
		if let Some(p) = self.pointer {
			t.raw_set("pointerId", p.id)?;
			t.raw_set("pointerType", p.device.name())?;
			t.raw_set("isPrimary", p.primary)?;
			t.raw_set("pressure", f64::from(p.pressure) / 1000.0)?;
			t.raw_set("coalesced", p.coalesced)?;
			t.raw_set("time", p.time)?;
		}
		t.set_readonly(true);
		Ok(t)
	}
}

/// The DOM `key` name of a pressed key; `None` for bare modifiers and keys
/// the host cannot name.
pub(crate) fn key_name(key: Key) -> Option<String> {
	Some(
		match key {
			Key::Char(c) => return Some(c.to_string()),
			Key::F(n) => return Some(format!("F{n}")),
			Key::Enter => "Enter",
			Key::Escape => "Escape",
			Key::Tab => "Tab",
			Key::Backspace => "Backspace",
			Key::Delete => "Delete",
			Key::Left => "ArrowLeft",
			Key::Right => "ArrowRight",
			Key::Up => "ArrowUp",
			Key::Down => "ArrowDown",
			Key::Home => "Home",
			Key::End => "End",
			Key::PageUp => "PageUp",
			Key::PageDown => "PageDown",
			Key::Space => " ",
			Key::Other(_) => return None,
		}
		.into(),
	)
}

/// One step of a connection-private view of a built-in bundle, sent by a
/// window without a local Luau VM to the daemon that owns the model's data.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewOp {
	/// Start a private VM for the built-in bundle with this content hash.
	Open {
		/// [`crate::catalog::UiBundle::content_hash`] of a source the daemon
		/// was built with; never source text.
		bundle: String,
		/// The first model.
		data:   serde_json::Value,
	},
	/// A new model for the running VM.
	Model(serde_json::Value),
	/// A bound event from the window's replica tree.
	Input(UiEvent),
	/// Retire the VM, its timers and its replay image.
	Close,
}
#[derive(Serialize)]
enum ViewOpRef<'a> {
	Open(&'a str, data::Ref<'a>),
	Model(data::Ref<'a>),
	Input(&'a UiEvent),
	Close,
}
#[derive(Deserialize)]
enum ViewOpOwned {
	Open(String, data::Owned),
	Model(data::Owned),
	Input(UiEvent),
	Close,
}
impl ViewOp {
	/// Encode for [`MAX_PACKET`]-bounded transport.
	pub fn encode(&self) -> Result<Vec<u8>, String> {
		let packet = postcard::to_allocvec(&match self {
			Self::Open { bundle, data } => ViewOpRef::Open(bundle, data::Ref(data)),
			Self::Model(data) => ViewOpRef::Model(data::Ref(data)),
			Self::Input(ev) => {
				ev.check()?;
				ViewOpRef::Input(ev)
			},
			Self::Close => ViewOpRef::Close,
		})
		.map_err(|e| e.to_string())?;
		if packet.len() > MAX_PACKET {
			return Err("UI view packet exceeds limit".into());
		}
		Ok(packet)
	}

	/// Decode a bounded view step.
	pub fn decode(bytes: &[u8]) -> Result<Self, String> {
		if bytes.len() > MAX_PACKET {
			return Err("UI view packet exceeds limit".into());
		}
		Ok(match postcard::from_bytes(bytes).map_err(|e| e.to_string())? {
			ViewOpOwned::Open(bundle, data) => {
				if bundle.len() != 64 {
					return Err("invalid bundle hash".into());
				}
				Self::Open { bundle, data: data.0 }
			},
			ViewOpOwned::Model(data) => Self::Model(data.0),
			ViewOpOwned::Input(ev) => {
				ev.check()?;
				Self::Input(ev)
			},
			ViewOpOwned::Close => Self::Close,
		})
	}
}

/// The daemon's answer to a [`ViewOp`]: ordered operations for the window's
/// replica tree (a checkpoint when `base == 0`) and the events the script
/// addressed to the window's native provider with `ui.send`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ViewFrame {
	/// Revision the operations start from; zero replaces the whole image.
	pub base:     u64,
	/// Revision after the operations.
	pub revision: u64,
	/// Keyed operations.
	pub ops:      Vec<UiOp>,
	/// Events for the window's sink, in order.
	pub sent:     Vec<UiEvent>,
}
impl ViewFrame {
	/// Encode for transport.
	pub fn encode(&self) -> Result<Vec<u8>, String> {
		let packet = postcard::to_allocvec(&(self.base, self.revision, &self.ops, &self.sent))
			.map_err(|e| e.to_string())?;
		if packet.len() > MAX_PACKET {
			return Err("UI view frame exceeds packet limit".into());
		}
		Ok(packet)
	}

	/// Decode, rejecting oversized batches and invalid revision ranges.
	pub fn decode(bytes: &[u8]) -> Result<Self, String> {
		if bytes.len() > MAX_PACKET {
			return Err("UI view frame exceeds packet limit".into());
		}
		let (base, revision, ops, sent): (u64, u64, Vec<UiOp>, Vec<UiEvent>) =
			postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
		if ops.len() + sent.len() > MAX_BATCH || revision == 0 || base >= revision {
			return Err("invalid UI view frame".into());
		}
		for ev in &sent {
			ev.check()?;
		}
		Ok(Self { base, revision, ops, sent })
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wire_events_keep_modifiers_and_reject_unbounded_names() {
		let ev = UiEvent {
			mods: Mods { shift: true, primary: true, ..Mods::default() },
			button: Some(Button::Secondary),
			client_x: 40,
			selection: Some((1, 3)),
			..UiEvent::named("row:7", "contextmenu", "")
		};
		assert_eq!(UiEvent::decode(&ev.encode().unwrap()).unwrap(), ev);
		let pen = UiEvent {
			pointer: Some(PointerInfo {
				id:        7,
				device:    Device::Pen,
				primary:   true,
				pressure:  420,
				coalesced: 3,
				time:      1_234,
			}),
			..UiEvent::named("scrub", "pointermove", "")
		};
		assert_eq!(UiEvent::decode(&pen.encode().unwrap()).unwrap(), pen);
		let forged = UiEvent {
			pointer: Some(PointerInfo { pressure: 5000, coalesced: 1, ..PointerInfo::default() }),
			..pen.clone()
		};
		assert!(forged.encode().is_err());
		let long = UiEvent::named(&"k".repeat(NAME_LIMIT + 1), "click", "");
		assert!(long.encode().is_err());
		assert!(UiEvent::decode(&postcard::to_allocvec(&long).unwrap()).is_err());
	}

	#[test]
	fn view_ops_carry_models_and_never_source() {
		let open =
			ViewOp::Open { bundle: "a".repeat(64), data: serde_json::json!({"n": u64::MAX}) };
		assert_eq!(ViewOp::decode(&open.encode().unwrap()).unwrap(), open);
		let bad = ViewOp::Open { bundle: "return {}".into(), data: serde_json::Value::Null };
		assert!(ViewOp::decode(&bad.encode().unwrap()).is_err());
		let frame = ViewFrame { base: 0, revision: 0, ..ViewFrame::default() };
		assert!(ViewFrame::decode(&frame.encode().unwrap()).is_err());
	}
}
