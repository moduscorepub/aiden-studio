//! Drag and drop with the page and the system through HTML5 drag events.
//!
//! **Onto the canvas.** `dragenter`/`dragover`/`dragleave`/`drop` on the
//! canvas (the text-input element and the accessibility mirror are inert to
//! the pointer, so drags hit the canvas only) become [`Event::DragEnter`],
//! [`Event::DragOver`] (only when position, modifiers or the allowed
//! operations changed: browsers repeat `dragover` every few dozen ms while
//! the pointer rests), [`Event::DragLeave`] and [`Event::Drop`]. What the drag
//! carries comes from `DataTransfer.items`/`types` (browsers reveal the data
//! only on drop), the allowed operations from `effectAllowed`. Every
//! `dragenter`/`dragover` over the canvas is canceled and its `dropEffect`
//! set to the app's answer (`none` rejects), so the browser's own handling
//! (opening a dropped file in place of the page) never applies over the
//! canvas; the rest of the page keeps its behavior. On `drop` the text and
//! URLs are read synchronously, every file's contents through `arrayBuffer()`,
//! and [`Event::Drop`] follows once all are read (a later task; nothing when
//! the canvas was unmounted meanwhile).
//!
//! **Out of the canvas.** Browsers start drags only on their own, from a
//! press on a `draggable` element that moves past their threshold, so
//! [`Host::start_drag`](crate::Host::start_drag) arms the press being
//! delivered: the canvas becomes `draggable` and the press keeps its default
//! action, the browser's `dragstart` receives the data, image and allowed
//! operations, and `dragend` reports the outcome as [`Event::DragEnded`].
//! The data travels as `text/plain` and `text/uri-list` plus a marker type;
//! a drop back onto a canvas of this page (while the drag is in flight)
//! delivers the original [`DragData`], file paths included.

use std::{
	cell::{Cell, RefCell},
	sync::Arc,
};

use js_sys::{Promise, Uint8Array};
use aiden_color::Rgba8;
use aiden_filetype::{clipboard::preferred, mime};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
	CanvasRenderingContext2d, DataTransfer, DragEvent, File, HtmlCanvasElement, ImageData,
};

use super::{input, shared::Shared};
use crate::{Blob, DVec2, DragData, DragKinds, DragOps, DropOp, Event, Image, Modifiers};

/// `DataTransfer` type marking this page's own drags; its value is the
/// drag's token.
const MARKER: &str = "application/x-aiden-drag";
/// Side of the drag image used when the app gives none, in CSS px.
const DEFAULT_IMAGE: f64 = 24.0;
/// Fill of the default drag image (gray at 35%).
const DEFAULT_FILL: Rgba8 = Rgba8::from_u32(0x8080_8059);
/// Outline of the default drag image (gray at 80%).
const DEFAULT_STROKE: Rgba8 = Rgba8::from_u32(0x8080_80cc);

thread_local! {
	/// The drag started by a canvas of this page, from `dragstart` to
	/// `dragend`: its token and data.
	static IN_FLIGHT: RefCell<Option<(String, DragData)>> = const { RefCell::new(None) };
}

/// What [`Host::start_drag`](crate::Host::start_drag) asked for, waiting for
/// the browser's `dragstart`.
struct Outgoing {
	/// What the drag carries.
	data:    DragData,
	/// Drag image and the point of it held under the pointer (image points).
	image:   Option<(Image, DVec2)>,
	/// What targets may do.
	allowed: DragOps,
}

/// Drag-and-drop state of one mounted canvas.
#[derive(Default)]
pub struct Drag {
	/// A drag is over the canvas: [`Event::DragEnter`] was delivered,
	/// [`Event::DragLeave`] or [`Event::Drop`] not yet.
	inside:    Cell<bool>,
	/// Position, modifiers and allowed operations last delivered for the drag
	/// over the canvas.
	last:      Cell<Option<(DVec2, Modifiers, DragOps)>>,
	/// The app's answer for the drag over the canvas (`None` rejects).
	answer:    Cell<Option<DropOp>>,
	/// Allowed operations of the [`Event::DragEnter`]/[`Event::DragOver`]
	/// the app is handling, while it may answer.
	answering: Cell<Option<DragOps>>,
	/// Pointer of the primary-button press being delivered, which
	/// [`Host::start_drag`](crate::Host::start_drag) can turn into a drag.
	pressing:  Cell<Option<i32>>,
	/// A drag armed on the current press, waiting for `dragstart`.
	armed:     RefCell<Option<Outgoing>>,
	/// This canvas's drag in flight (`dragstart` to `dragend`).
	source:    RefCell<Option<Flight>>,
}

/// A drag of the canvas the browser runs.
struct Flight {
	/// The drag image element placed in the page.
	image: Option<HtmlCanvasElement>,
}

impl Drag {
	/// Before `event` reaches the app: a [`Event::DragEnter`] or
	/// [`Event::DragOver`] opens its answer, reset to a rejection.
	pub fn delivering(&self, event: &Event) {
		if let Event::DragEnter { allowed, .. } | Event::DragOver { allowed, .. } = event {
			self.answer.set(None);
			self.answering.set(Some(*allowed));
		}
	}

	/// After an event reached the app: no answer is open any more.
	pub fn delivered(&self) {
		self.answering.set(None);
	}

	/// [`Host::set_drop_operation`](crate::Host::set_drop_operation): answers
	/// the drag event being handled; an operation it doesn't allow rejects.
	pub fn set_answer(&self, op: Option<DropOp>) {
		if let Some(allowed) = self.answering.get() {
			self.answer.set(op.filter(|&op| allowed.contains(op)));
		}
	}

	/// Runs `deliver` (the delivery of a press of `pointer`) with
	/// [`Host::start_drag`](crate::Host::start_drag) able to arm a drag
	/// (primary button only: browsers drag with no other).
	pub fn pressing(&self, pointer: Option<i32>, deliver: impl FnOnce()) {
		self.pressing.set(pointer);
		deliver();
		self.pressing.set(None);
	}

	/// A drag is armed on the current press: its default action must run for
	/// the browser to start it.
	pub fn armed(&self) -> bool {
		self.armed.borrow().is_some()
	}

	/// A primary-button press (mouse or pen) is being delivered: the one
	/// moment [`start`] can arm a browser drag.
	pub const fn delivering_press(&self) -> bool {
		self.pressing.get().is_some()
	}
}

/// [`Host::start_drag`](crate::Host::start_drag): arms a drag on the press
/// being delivered (the canvas becomes `draggable` and gives up the pointer
/// capture), or, anywhere else, delivers [`Event::DragEnded`] with `None`
/// once the callback returns. A second call on the same press replaces the
/// first, which ends with `DragEnded(None)`.
pub fn start(shared: &Shared, data: &DragData, image: Option<(&Image, DVec2)>, allowed: DragOps) {
	let Some(pointer) = shared.drag.pressing.get().filter(|_| !allowed.is_empty()) else {
		// Queued: the app is in a callback.
		shared.dispatch(Event::DragEnded(None));
		return;
	};
	let outgoing =
		Outgoing { data: data.clone(), image: image.map(|(image, at)| (image.clone(), at)), allowed };
	if shared.drag.armed.replace(Some(outgoing)).is_some() {
		shared.dispatch(Event::DragEnded(None));
	}
	shared.canvas.set_draggable(true);
	// A captured pointer keeps Firefox from starting the drag.
	let _ = shared.canvas.release_pointer_capture(pointer);
}

/// The press armed for a drag ended without one (released, canceled, or a
/// new press came first): [`Event::DragEnded`] with `None`, and keyboard focus
/// back where the press's default action took it from. No-op when nothing
/// is armed.
pub fn abandon(shared: &Shared) {
	if shared.drag.armed.take().is_none() {
		return;
	}
	let _ = shared.canvas.remove_attribute("draggable");
	if shared.has_focus() {
		shared.focus_input();
	}
	shared.dispatch(Event::DragEnded(None));
}

/// `pointercancel` while a drag is armed: browsers cancel the pointer when
/// their drag begins, before or after `dragstart`; the press is abandoned
/// only if no `dragstart` followed within the task.
pub fn pointer_cancel(shared: &Shared, _event: &web_sys::Event) {
	if !shared.drag.armed() {
		return;
	}
	let weak = shared.weak();
	let check = Closure::once_into_js(move || {
		if let Some(shared) = weak.upgrade() {
			abandon(&shared);
		}
	});
	let _ = shared
		.window
		.set_timeout_with_callback_and_timeout_and_arguments_0(check.unchecked_ref(), 0);
}

/// The browser starts the armed drag: fills its `DataTransfer` (text, URLs,
/// the marker, allowed operations, drag image) and records it as in flight.
/// A `dragstart` the host did not arm is left to the page.
pub fn drag_start(shared: &Shared, event: &web_sys::Event) {
	let Some(Outgoing { data, image, allowed }) = shared.drag.armed.take() else {
		return;
	};
	// The press's default action focused the canvas.
	if shared.has_focus() {
		shared.focus_input();
	}
	let event: &DragEvent = event.unchecked_ref();
	let Some(transfer) = event.data_transfer() else {
		event.prevent_default();
		let _ = shared.canvas.remove_attribute("draggable");
		shared.dispatch(Event::DragEnded(None));
		return;
	};
	if let Some(text) = &data.text {
		let _ = transfer.set_data(aiden_filetype::mime::TEXT_PLAIN, text);
	}
	if !data.urls.is_empty() {
		let _ = transfer.set_data(aiden_filetype::mime::TEXT_URI_LIST, &data.urls.join("\r\n"));
	}
	// Also keeps Firefox, which drags nothing without data, dragging.
	let token = js_sys::Math::random().to_string();
	let _ = transfer.set_data(MARKER, &token);
	transfer.set_effect_allowed(effect_allowed(allowed));
	let element = drag_image(shared, image);
	if let Some((element, at)) = &element {
		transfer.set_drag_image(element, at.x.round() as i32, at.y.round() as i32);
	}
	IN_FLIGHT.with(|flight| flight.replace(Some((token, data))));
	let image = element.map(|(element, _)| element);
	shared.drag.source.replace(Some(Flight { image }));
}

/// The canvas's drag ended: [`Event::DragEnded`] with the operation the
/// target reported through `dropEffect`.
pub fn drag_end(shared: &Shared, event: &web_sys::Event) {
	if !finish(shared) {
		return;
	}
	let event: &DragEvent = event.unchecked_ref();
	let op = event
		.data_transfer()
		.and_then(|transfer| drop_op(&transfer.drop_effect()));
	shared.dispatch(Event::DragEnded(op));
}

/// Clears this canvas's drag in flight (drag image, `draggable`, the page's
/// record of it); returns whether there was one.
fn finish(shared: &Shared) -> bool {
	let Some(Flight { image }) = shared.drag.source.take() else {
		return false;
	};
	if let Some(image) = image {
		image.remove();
	}
	let _ = shared.canvas.remove_attribute("draggable");
	IN_FLIGHT.with(|flight| flight.take());
	true
}

/// Unmount: drops the armed or in-flight drag and the drag over the canvas
/// without events.
pub fn unmount(shared: &Shared) {
	let armed = shared.drag.armed.take().is_some();
	if !finish(shared) && armed {
		let _ = shared.canvas.remove_attribute("draggable");
	}
	shared.drag.inside.set(false);
	shared.drag.last.set(None);
	shared.drag.answer.set(None);
}

/// A drag enters the canvas: [`Event::DragEnter`] (a repeated `dragenter`
/// counts as movement), then its answer.
pub fn drag_enter(shared: &Shared, event: &web_sys::Event) {
	let event: &DragEvent = event.unchecked_ref();
	let Some(transfer) = event.data_transfer() else {
		return;
	};
	if shared.drag.inside.replace(true) {
		over(shared, event, &transfer);
		return;
	}
	let sample @ (pos, mods, allowed) = sample(shared, event, &transfer);
	shared.drag.last.set(Some(sample));
	// A queued enter leaves the drag rejected until the app answers.
	shared.drag.answer.set(None);
	shared.dispatch(Event::DragEnter { pos: pos.as_vec2(), kinds: kinds(&transfer), allowed, mods });
	answer(shared, event, &transfer);
}

/// The drag moves over the canvas (or rests there): [`Event::DragOver`]
/// when something changed, then the answer. A `dragover` without a
/// `dragenter` first (the canvas was mounted under the drag) enters.
pub fn drag_over(shared: &Shared, event: &web_sys::Event) {
	if !shared.drag.inside.get() {
		drag_enter(shared, event);
		return;
	}
	let event: &DragEvent = event.unchecked_ref();
	if let Some(transfer) = event.data_transfer() {
		over(shared, event, &transfer);
	}
}

/// [`Event::DragOver`] if position, modifiers or allowed operations
/// changed, then the answer.
fn over(shared: &Shared, event: &DragEvent, transfer: &DataTransfer) {
	let sample @ (pos, mods, allowed) = sample(shared, event, transfer);
	if shared.drag.last.replace(Some(sample)) != Some(sample) {
		shared.dispatch(Event::DragOver { pos: pos.as_vec2(), allowed, mods });
	}
	answer(shared, event, transfer);
}

/// Position, modifiers and allowed operations of a drag event.
fn sample(
	shared: &Shared,
	event: &DragEvent,
	transfer: &DataTransfer,
) -> (DVec2, Modifiers, DragOps) {
	(
		input::position(event),
		input::held_of_mouse(event).modifiers(shared.keymap),
		allowed_ops(&transfer.effect_allowed()),
	)
}

/// Replies to the browser with the app's answer: the event is always
/// canceled over the canvas (so the browser never handles the drop itself)
/// and `dropEffect` says what a drop would do, `none` rejecting it.
fn answer(shared: &Shared, event: &DragEvent, transfer: &DataTransfer) {
	event.prevent_default();
	transfer.set_drop_effect(shared.drag.answer.get().map_or("none", effect));
}

/// The drag leaves the canvas (or is canceled over it, or dropped while
/// rejected): [`Event::DragLeave`], once per drag, ignoring moves between
/// the canvas and anything inside it.
pub fn drag_leave(shared: &Shared, event: &web_sys::Event) {
	let event: &DragEvent = event.unchecked_ref();
	let within = event
		.related_target()
		.and_then(|target| target.dyn_into::<web_sys::Node>().ok())
		.is_some_and(|node| shared.canvas.contains(Some(&node)));
	if !within {
		leave(shared);
	}
}

/// Ends the drag over the canvas; returns whether one was over it.
fn end_over(shared: &Shared) -> bool {
	shared.drag.last.set(None);
	shared.drag.answer.set(None);
	shared.drag.inside.replace(false)
}

/// [`Event::DragLeave`] if a drag was over the canvas.
fn leave(shared: &Shared) {
	if end_over(shared) {
		shared.dispatch(Event::DragLeave);
	}
}

/// A drop on the canvas (only fired while the last answer accepted): the
/// page's own drag delivers its original data at once; otherwise text and
/// URLs are read now, file contents asynchronously, and [`Event::Drop`]
/// follows once every file is read (unreadable ones, such as directories,
/// are skipped).
pub fn drop(shared: &Shared, event: &web_sys::Event) {
	let event: &DragEvent = event.unchecked_ref();
	event.prevent_default();
	let answer = shared.drag.answer.get();
	if !end_over(shared) {
		return;
	}
	let (Some(op), Some(transfer)) = (answer, event.data_transfer()) else {
		shared.dispatch(Event::DragLeave);
		return;
	};
	let pos = input::position(event).as_vec2();
	if let Some(data) = own_data(&transfer) {
		shared.dispatch(Event::Drop { pos, data, op });
		return;
	}
	let keys: Vec<_> = transfer
		.types()
		.iter()
		.filter_map(|k| k.as_string())
		.collect();
	let data = |kind| {
		let key = preferred(keys.iter().map(String::as_str), &[kind]).unwrap_or(kind);
		transfer.get_data(key)
	};
	let text = data(mime::TEXT_PLAIN).ok().filter(|text| !text.is_empty());
	let urls = data(mime::TEXT_URI_LIST).map_or_default(|list| uri_list(&list));
	let mut data = DragData { text, urls, ..DragData::default() };
	// Reads start now, while the files are the event's.
	let reads: Vec<(File, Promise)> = transfer.files().map_or_default(|files| {
		(0..files.length())
			.filter_map(|index| files.get(index))
			.map(|file| {
				let read = file.array_buffer();
				(file, read)
			})
			.collect()
	});
	if reads.is_empty() {
		shared.dispatch(Event::Drop { pos, data, op });
		return;
	}
	let weak = shared.weak();
	wasm_bindgen_futures::spawn_local(async move {
		for (file, read) in reads {
			if let Ok(buffer) = JsFuture::from(read).await {
				data.blobs.push(blob(&file, &buffer));
			} else {
				tracing::debug!("cannot read a dropped file");
			}
		}
		// Dispatching to an unmounted canvas does nothing.
		if let Some(shared) = weak.upgrade() {
			shared.dispatch(Event::Drop { pos, data, op });
		}
	});
}

/// `file` with its contents, `buffer` (the `ArrayBuffer` it read).
pub fn blob(file: &File, buffer: &JsValue) -> Blob {
	let array = Uint8Array::new(buffer);
	let mut bytes = Arc::<[u8]>::new_uninit_slice(array.length() as usize);
	let slice = Arc::get_mut(&mut bytes).expect("a new Arc is unique");
	array.copy_to_uninit(slice);
	// SAFETY: `copy_to_uninit` wrote every byte of the slice (it panics
	// when the lengths differ, and they are equal by construction).
	let bytes = unsafe { bytes.assume_init() };
	Blob { name: file.name(), mime: file.type_(), bytes }
}

/// The page's own drag in flight, when `transfer` carries it.
fn own_data(transfer: &DataTransfer) -> Option<DragData> {
	let token = transfer.get_data(MARKER).ok()?;
	IN_FLIGHT.with(|flight| {
		flight
			.borrow()
			.as_ref()
			.filter(|(own, _)| *own == token)
			.map(|(_, data)| data.clone())
	})
}

/// What `transfer` carries, as far as a drag in progress reveals: file
/// items, text and URL types (the page's own drag: its data).
fn kinds(transfer: &DataTransfer) -> DragKinds {
	let types = transfer.types();
	let has = |kind: &str| types.includes(&JsValue::from_str(kind), 0);
	if has(MARKER)
		&& let Some(kinds) = IN_FLIGHT.with(|flight| {
			flight.borrow().as_ref().map(|(_, data)| DragKinds {
				files: data.files.len() + data.blobs.len(),
				text:  data.text.is_some(),
				urls:  !data.urls.is_empty(),
			})
		}) {
		return kinds;
	}
	let items = transfer.items();
	let files = (0..items.length())
		.filter(|&index| items.get(index).is_some_and(|item| item.kind() == "file"))
		.count();
	let mut text = has(mime::TEXT_PLAIN);
	let mut urls = has(mime::TEXT_URI_LIST);
	if !text || !urls {
		for key in types.iter().filter_map(|k| k.as_string()) {
			text |= mime::is(&key, mime::TEXT_PLAIN);
			urls |= mime::is(&key, mime::TEXT_URI_LIST);
			if text && urls {
				break;
			}
		}
	}
	DragKinds {
		// Browsers that list no items still type the drag as `Files`.
		files: if files == 0 && has("Files") { 1 } else { files },
		text,
		urls,
	}
}

/// URLs of a `text/uri-list`: one per line, `#` lines are comments.
fn uri_list(list: &str) -> Vec<String> {
	list
		.lines()
		.map(str::trim)
		.filter(|line| !line.is_empty() && !line.starts_with('#'))
		.map(str::to_owned)
		.collect()
}

/// The operations an `effectAllowed` value allows (`uninitialized`, which
/// most drags from other apps report, allows all).
fn allowed_ops(effect_allowed: &str) -> DragOps {
	match effect_allowed {
		"none" => DragOps::NONE,
		"copy" => DragOps::COPY,
		"move" => DragOps::MOVE,
		"link" => DragOps::LINK,
		"copyMove" => DragOps::COPY.with(DropOp::Move),
		"copyLink" => DragOps::COPY.with(DropOp::Link),
		"linkMove" => DragOps::LINK.with(DropOp::Move),
		_ => DragOps::ALL,
	}
}

/// The `effectAllowed` value for `allowed`.
fn effect_allowed(allowed: DragOps) -> &'static str {
	let has = |op| allowed.contains(op);
	match (has(DropOp::Copy), has(DropOp::Move), has(DropOp::Link)) {
		(true, true, true) => "all",
		(true, true, false) => "copyMove",
		(true, false, true) => "copyLink",
		(false, true, true) => "linkMove",
		(true, false, false) => "copy",
		(false, true, false) => "move",
		(false, false, true) => "link",
		(false, false, false) => "none",
	}
}

/// The `dropEffect` value of `op`.
const fn effect(op: DropOp) -> &'static str {
	match op {
		DropOp::Copy => "copy",
		DropOp::Move => "move",
		DropOp::Link => "link",
	}
}

/// The operation a `dropEffect` value reports (`none`: canceled or
/// rejected).
fn drop_op(drop_effect: &str) -> Option<DropOp> {
	match drop_effect {
		"copy" => Some(DropOp::Copy),
		"move" => Some(DropOp::Move),
		"link" => Some(DropOp::Link),
		_ => None,
	}
}

/// The drag image as a `<canvas>` placed out of view in the page (browsers
/// render drag images from elements in the document) and the point of it
/// held under the pointer, in CSS px: `image` at its point size, or a small
/// translucent square held at its center.
fn drag_image(
	shared: &Shared,
	image: Option<(Image, DVec2)>,
) -> Option<(HtmlCanvasElement, DVec2)> {
	let body = shared.document.body()?;
	let canvas = shared
		.document
		.create_element("canvas")
		.ok()?
		.dyn_into::<HtmlCanvasElement>()
		.ok()?;
	let context = canvas
		.get_context("2d")
		.ok()??
		.dyn_into::<CanvasRenderingContext2d>()
		.ok()?;
	let valid = |image: &Image| {
		let len = u64::from(image.width) * u64::from(image.height);
		image.width > 0 && image.height > 0 && image.pixels.len() as u64 == len
	};
	let (size, at) = match image {
		Some((image, at)) if valid(&image) => {
			canvas.set_width(image.width);
			canvas.set_height(image.height);
			let data = ImageData::new_with_u8_clamped_array_and_sh(
				wasm_bindgen::Clamped(bytemuck::cast_slice(&image.pixels)),
				image.width,
				image.height,
			)
			.ok()?;
			context.put_image_data(&data, 0.0, 0.0).ok()?;
			let scale = if image.scale > 0.0 { image.scale } else { 1.0 };
			let size = (f64::from(image.width) / scale, f64::from(image.height) / scale);
			(size, at)
		},
		_ => {
			let scale = shared.window.device_pixel_ratio();
			let pixels = (DEFAULT_IMAGE * scale).ceil() as u32;
			canvas.set_width(pixels);
			canvas.set_height(pixels);
			let side = f64::from(pixels);
			context.set_fill_style_str(&DEFAULT_FILL.to_string());
			context.fill_rect(0.0, 0.0, side, side);
			context.set_stroke_style_str(&DEFAULT_STROKE.to_string());
			context.set_line_width(scale);
			context.stroke_rect(scale / 2.0, scale / 2.0, side - scale, side - scale);
			let half = DEFAULT_IMAGE / 2.0;
			((DEFAULT_IMAGE, DEFAULT_IMAGE), DVec2 { x: half, y: half })
		},
	};
	let (width, height) = (format!("{}px", size.0), format!("{}px", size.1));
	let style = canvas.style();
	for (property, value) in [
		("position", "fixed"),
		("left", "-100000px"),
		("top", "0"),
		("width", width.as_str()),
		("height", height.as_str()),
		("pointer-events", "none"),
	] {
		let _ = style.set_property(property, value);
	}
	let _ = canvas.set_attribute("aria-hidden", "true");
	body.append_child(&canvas).ok()?;
	Some((canvas, at))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn effect_allowed_round_trips_every_op_set() {
		for value in ["none", "copy", "move", "link", "copyMove", "copyLink", "linkMove", "all"] {
			assert_eq!(effect_allowed(allowed_ops(value)), value);
		}
		assert_eq!(allowed_ops("uninitialized"), DragOps::ALL);
	}

	#[test]
	fn uri_lists_skip_comments_and_blank_lines() {
		let list = "# dragged\r\nhttps://a.example/\r\n\r\nhttps://b.example/x\n";
		assert_eq!(uri_list(list), ["https://a.example/", "https://b.example/x"]);
	}
}
