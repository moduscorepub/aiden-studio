//! The clipboard in the browser: pages read the system clipboard only
//! inside a paste event, so the host keeps what the last paste carried (text,
//! HTML, a decoded image and the other string flavors by media type) and
//! writes through the copy or cut event being handled, else through the
//! asynchronous Clipboard API.

use std::{
	cell::{Cell, RefCell},
	sync::Arc,
};

use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array, Uint8ClampedArray};
use aiden_color::Rgba8;
use aiden_filetype::{clipboard::preferred, mime};
use aiden_image::PixelRect;
use aiden_input::{SVG_FLAVOR, SvgImage};
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
	Blob, BlobPropertyBag, CanvasRenderingContext2d, ClipboardItem, DataTransfer, Document, File,
	HtmlCanvasElement, ImageBitmap,
};

use super::{
	host::Host,
	picture::{CANVAS_PIXELS, draw, load, tiles},
	shared::Shared,
};
use crate::{ClipboardData, EditCommand, Event, Image};

/// The clipboard as the page last saw it.
#[derive(Default)]
pub struct Clipboard {
	/// What the last paste carried, or what the page last wrote.
	data:    RefCell<ClipboardData>,
	/// Counts pastes and writes, so an image decoded late never replaces
	/// newer contents.
	changes: Cell<u64>,
}

impl Clipboard {
	/// Replaces the remembered contents, answering their change count.
	fn set(&self, data: ClipboardData) -> u64 {
		self.data.replace(data);
		let change = self.changes.get().wrapping_add(1);
		self.changes.set(change);
		change
	}

	/// Remembers `image` as the decoded image of the contents of change
	/// `change`, unless newer contents replaced them.
	fn decoded(&self, change: u64, image: Option<Image>) -> bool {
		if self.changes.get() != change {
			return false;
		}
		self.data.borrow_mut().image = image;
		true
	}

	/// The remembered flavors' media types, distinct: `text/plain` and
	/// `text/html` when present, then the custom ones.
	fn types(&self) -> Vec<String> {
		let data = self.data.borrow();
		let mut types: Vec<String> = [
			(aiden_filetype::mime::TEXT_PLAIN, &data.text),
			(aiden_filetype::mime::TEXT_HTML, &data.html),
		]
		.into_iter()
		.filter(|(_, text)| text.is_some())
		.map(|(kind, _)| kind.to_owned())
		.collect();
		for kind in data.custom_types() {
			if !types.contains(&kind) {
				types.push(kind);
			}
		}
		types
	}

	/// The bytes of each of `types` among the remembered flavors, in
	/// [`Self::types`] order (the first of each).
	fn flavors(&self, types: &[&str]) -> Vec<(String, Vec<u8>)> {
		let data = self.data.borrow();
		let mut found: Vec<(String, Vec<u8>)> = [
			(aiden_filetype::mime::TEXT_PLAIN, &data.text),
			(aiden_filetype::mime::TEXT_HTML, &data.html),
		]
		.into_iter()
		.filter(|(kind, _)| types.contains(kind))
		.filter_map(|(kind, text)| Some((kind.to_owned(), text.as_deref()?.as_bytes().to_vec())))
		.collect();
		for (kind, bytes) in data.flavors(types) {
			if !found.iter().any(|(k, _)| *k == kind) {
				found.push((kind, bytes));
			}
		}
		found
	}
}

impl Host {
	/// Plain text from the last paste into the canvas (or the last
	/// [`Self::set_clipboard_text`] / [`Self::set_clipboard`]). The browser
	/// only exposes the system clipboard synchronously inside a paste event,
	/// so this is current while handling [`EditCommand::Paste`] and stale (or
	/// `None`) otherwise.
	pub fn clipboard_text(&self) -> Option<String> {
		self.shared.clipboard.data.borrow().text.clone()
	}

	/// Replaces the clipboard's contents with plain text, like
	/// [`Self::set_clipboard`] with only `text`.
	pub fn set_clipboard_text(&mut self, text: &str) {
		write(&self.shared, &ClipboardData {
			text: Some(text.to_owned()),
			..ClipboardData::default()
		});
	}

	/// Every flavor of the last paste into the canvas (or of the last
	/// [`Self::set_clipboard`] / [`Self::set_clipboard_text`]): its plain
	/// text, HTML and first image file, decoded to RGBA (1 pixel per point).
	/// Like [`Self::clipboard_text`] it is current while handling
	/// [`EditCommand::Paste`] and stale otherwise: a paste carrying an image
	/// delivers its `Paste` only once the image is decoded (an undecodable
	/// one leaves `image` `None`). Pages see no file paths: `files` is always
	/// empty. Custom flavors are read with [`Self::clipboard_flavors`].
	pub fn clipboard(&self) -> ClipboardData {
		let data = self.shared.clipboard.data.borrow();
		ClipboardData {
			text:      data.text.clone(),
			html:      data.html.clone(),
			image:     data.image.clone(),
			svg_image: None,
			files:     data.files.clone(),
			custom:    Vec::new(),
		}
	}

	/// Every flavor on the clipboard but the image, left `None`: what a
	/// paste that hands the picture on as it was copied reads
	/// ([`Clipboard::data_undecoded`](crate::Clipboard::data_undecoded)),
	/// without copying the decoded image out of the last paste.
	///
	/// Web: [`Self::clipboard`] with `image` dropped.
	pub fn clipboard_undecoded(&self) -> ClipboardData {
		let data = self.shared.clipboard.data.borrow();
		ClipboardData {
			text:      data.text.clone(),
			html:      data.html.clone(),
			image:     None,
			svg_image: None,
			files:     data.files.clone(),
			custom:    Vec::new(),
		}
	}

	/// The type names present on the clipboard, distinct, in pasteboard
	/// order: what to look up prefixed types in before
	/// [`Self::clipboard_flavors`].
	///
	/// Web: the media types of the last paste into the canvas (or of the
	/// last [`Self::set_clipboard`]): `text/plain` and `text/html` when
	/// present, then the custom flavors' types. Current while handling
	/// [`EditCommand::Paste`] and stale otherwise, like [`Self::clipboard`].
	pub fn clipboard_types(&self) -> Vec<String> {
		self.shared.clipboard.types()
	}

	/// The raw bytes of each of `types` present on the clipboard, in
	/// pasteboard order (the first occurrence of each type wins; absent types
	/// are skipped).
	///
	/// Web: served from the last paste into the canvas (or the last
	/// [`Self::set_clipboard`]), in [`Self::clipboard_types`] order: plain
	/// text and HTML as UTF-8, a paste's other flavors as the strings the
	/// browser exposed (UTF-8), written custom flavors as written.
	pub fn clipboard_flavors(&self, types: &[&str]) -> Vec<(String, Vec<u8>)> {
		self.shared.clipboard.flavors(types)
	}

	/// Replaces the clipboard's contents with `data`'s flavors (all of them
	/// empty clears it). Inside the copy or cut event being handled, text
	/// and HTML are written through the event; otherwise (or with an image)
	/// through `navigator.clipboard.write` with a `ClipboardItem` holding
	/// `text/plain`, `text/html` and `image/png`,
	/// which browsers may refuse outside a user gesture or insecure context
	/// (silently: the write is asynchronous). Browsers without
	/// `ClipboardItem` get the text only. Files are not written: pages cannot
	/// name them. Custom flavors are remembered (for
	/// [`Self::clipboard_flavors`] until the next paste) and, inside a copy
	/// or cut event, written through it when they are UTF-8 (a
	/// `DataTransfer` carries strings); the Clipboard API cannot carry
	/// arbitrary types. An `image/svg+xml` flavor is also written alongside
	/// the PNG when the browser reports support for it.
	pub fn set_clipboard(&mut self, data: &ClipboardData) {
		write(&self.shared, data);
	}
}

/// A paste into the canvas carrying `transfer`: remembers its flavors and
/// delivers [`EditCommand::Paste`], after decoding its first image file when
/// it has one.
pub fn paste(shared: &Shared, transfer: Option<DataTransfer>) {
	let flavor = |kind: &str| {
		transfer
			.as_ref()
			.and_then(|data| data.get_data(kind).ok())
			.filter(|text| !text.is_empty())
	};
	let keys: Vec<_> = transfer.as_ref().map_or_default(|data| {
		data
			.types()
			.iter()
			.filter_map(|kind| kind.as_string())
			.collect()
	});
	let standard =
		|kind| flavor(preferred(keys.iter().map(String::as_str), &[kind]).unwrap_or(kind));
	let text = standard(mime::TEXT_PLAIN);
	let html = standard(mime::TEXT_HTML);
	let custom = keys
		.into_iter()
		// The standard fields re-offer canonical keys. Keep other exact
		// spellings, including parameterized text, available as raw flavors.
		.filter(|key| !matches!(key.as_str(), "Files" | mime::TEXT_PLAIN | mime::TEXT_HTML))
		.filter_map(|key| {
			let bytes = flavor(&key)?.into_bytes();
			Some((key, bytes))
		})
		.collect();
	let data = ClipboardData { text, html, custom, ..ClipboardData::default() };
	let image = transfer
		.as_ref()
		.and_then(DataTransfer::files)
		.and_then(|files| {
			(0..files.length())
				.filter_map(|index| files.get(index))
				.find(|file| mime::is_family(&file.type_(), "image"))
		});
	let paste = shared.clipboard.set(data);
	let Some(file) = image else {
		shared.dispatch(Event::Command(EditCommand::Paste));
		return;
	};
	let weak = shared.weak();
	let (window, document) = (shared.window.clone(), shared.document.clone());
	wasm_bindgen_futures::spawn_local(async move {
		let image = decode(&window, &document, &file).await;
		if image.is_none() {
			tracing::debug!("cannot decode the pasted image");
		}
		let Some(shared) = weak.upgrade() else {
			return;
		};
		// Newer contents own the clipboard (and a newer paste its own
		// `Paste`).
		if shared.clipboard.decoded(paste, image) {
			shared.dispatch(Event::Command(EditCommand::Paste));
		}
	});
}

/// `file` decoded by the browser (`createImageBitmap`) and read back through
/// a canvas as straight-alpha RGBA; `None` when the browser cannot decode it.
#[expect(clippy::future_not_send, reason = "DOM objects belong to the page's thread")]
async fn decode(window: &web_sys::Window, document: &Document, file: &File) -> Option<Image> {
	let promise = window.create_image_bitmap_with_blob(file).ok()?;
	let bitmap: ImageBitmap = wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.ok()?
		.dyn_into()
		.ok()?;
	let (width, height) = (bitmap.width(), bitmap.height());
	let image = context(document, width, height).and_then(|context| {
		context
			.draw_image_with_image_bitmap(&bitmap, 0.0, 0.0)
			.ok()?;
		read(&context, width, height, 1.0)
	});
	bitmap.close();
	image
}

/// The straight-alpha pixels of `context`'s `width` × `height` canvas, at
/// `scale` pixels per point.
fn read(context: &CanvasRenderingContext2d, width: u32, height: u32, scale: f64) -> Option<Image> {
	let pixels = image_data(context, width, height)?;
	let len = pixels.length() as usize;
	if !len.is_multiple_of(4) {
		return None;
	}
	let mut rgba = Arc::<[Rgba8]>::new_uninit_slice(len / 4);
	let slice = Arc::get_mut(&mut rgba).expect("a new Arc is unique");
	// SAFETY: an `Rgba8` is 4 bytes with alignment 1, so the `len / 4`
	// uninitialized pixels are exactly `len` uninitialized bytes.
	let bytes = unsafe { std::slice::from_raw_parts_mut(slice.as_mut_ptr().cast(), len) };
	pixels.copy_to_uninit(bytes);
	// SAFETY: `copy_to_uninit` wrote every byte of the slice (it panics when
	// the lengths differ, and they are equal by construction).
	let pixels = unsafe { rgba.assume_init() };
	Some(Image { width, height, scale, pixels, template: false })
}

/// The straight-alpha RGBA bytes of `context`'s top-left `width` ×
/// `height` pixels (`getImageData`).
pub(super) fn image_data(
	context: &CanvasRenderingContext2d,
	width: u32,
	height: u32,
) -> Option<Uint8ClampedArray> {
	let data = context
		.get_image_data(0.0, 0.0, f64::from(width), f64::from(height))
		.ok()?;
	Reflect::get(data.as_ref(), &JsValue::from_str("data"))
		.ok()?
		.dyn_into()
		.ok()
}

/// A 2D context of a new `width` × `height` canvas (`None` when empty).
pub(super) fn context(
	document: &Document,
	width: u32,
	height: u32,
) -> Option<CanvasRenderingContext2d> {
	if width == 0 || height == 0 {
		return None;
	}
	let canvas = document
		.create_element("canvas")
		.ok()?
		.dyn_into::<HtmlCanvasElement>()
		.ok()?;
	canvas.set_width(width);
	canvas.set_height(height);
	canvas.get_context("2d").ok()??.dyn_into().ok()
}

/// [`Host::set_clipboard`]: remembers `data` (without files; an SVG image
/// as its pixels once the browser has drawn them) and writes it through the
/// copy or cut event being handled when it has no image (with its UTF-8
/// custom flavors), else through the Clipboard API (with SVG beside PNG
/// when supported).
pub fn write(shared: &Shared, data: &ClipboardData) {
	let change =
		shared
			.clipboard
			.set(ClipboardData { files: Vec::new(), svg_image: None, ..data.clone() });
	let svg_png = data
		.svg_image
		.clone()
		.map(|svg| svg_png(shared, change, svg));
	if data.image.is_none() && data.svg_image.is_none() {
		let transfer = shared
			.clipboard_event
			.borrow()
			.as_ref()
			.and_then(web_sys::ClipboardEvent::clipboard_data);
		if let Some(transfer) = transfer {
			let _ = transfer.clear_data();
			let flavors = [
				(aiden_filetype::mime::TEXT_PLAIN, &data.text),
				(aiden_filetype::mime::TEXT_HTML, &data.html),
			];
			let written = flavors.into_iter().all(|(kind, text)| {
				text
					.as_deref()
					.is_none_or(|text| transfer.set_data(kind, text).is_ok())
			});
			if written {
				let custom = data
					.custom
					.iter()
					.enumerate()
					.filter(|&(index, (kind, _))| !data.custom[..index].iter().any(|(k, _)| k == kind))
					.filter_map(|(_, (kind, bytes))| Some((kind, std::str::from_utf8(bytes).ok()?)));
				for (kind, text) in custom {
					let _ = transfer.set_data(kind, text);
				}
				shared.clipboard_wrote.set(true);
				return;
			}
		}
	}
	// `navigator.clipboard` is undefined outside secure contexts.
	let Some(clipboard) = Reflect::get(&shared.window.navigator(), &JsValue::from_str("clipboard"))
		.ok()
		.filter(|clipboard| !clipboard.is_undefined())
		.map(JsCast::unchecked_into::<web_sys::Clipboard>)
	else {
		tracing::debug!("the clipboard API is unavailable");
		return;
	};
	let text = data.text.as_deref().unwrap_or_default();
	let rich = data.html.is_some() || data.image.is_some() || data.svg_image.is_some();
	let item = if rich { item(data, svg_png) } else { None };
	let written = match item {
		Some(item) => clipboard.write(&Array::of1(&item)),
		None => clipboard.write_text(text),
	};
	// Awaiting settles the promise quietly when the browser refuses.
	wasm_bindgen_futures::spawn_local(async move {
		if wasm_bindgen_futures::JsFuture::from(written).await.is_err() {
			tracing::debug!("the browser refused the clipboard write");
		}
	});
}

/// A `ClipboardItem` holding `data`'s text, HTML and image (as a promised
/// PNG: `svg_png` for its SVG image, plus any supported SVG flavor);
/// `None` when the browser has no `ClipboardItem`.
fn item(data: &ClipboardData, svg_png: Option<Promise>) -> Option<ClipboardItem> {
	let window = web_sys::window()?;
	let constructor = Reflect::get(&window, &JsValue::from_str("ClipboardItem")).ok()?;
	if !constructor.is_function() {
		return None;
	}
	let record = Object::new();
	for (kind, text) in [
		(aiden_filetype::mime::TEXT_PLAIN, &data.text),
		(aiden_filetype::mime::TEXT_HTML, &data.html),
	] {
		let Some(text) = text else {
			continue;
		};
		let options = BlobPropertyBag::new();
		options.set_type(kind);
		if let Ok(blob) =
			Blob::new_with_str_sequence_and_options(&Array::of1(&JsValue::from_str(text)), &options)
		{
			let _ = Reflect::set(&record, &JsValue::from_str(kind), &blob);
		}
	}
	let png = svg_png.or_else(|| data.image.as_ref().map(png));
	if let Some(png) = png {
		let _ = Reflect::set(&record, &JsValue::from_str(aiden_filetype::mime::IMAGE_PNG), &png);
		if let Some((kind, bytes)) = data.custom.iter().find(|(kind, _)| kind == SVG_FLAVOR) {
			let key = JsValue::from_str(kind);
			if let Some(blob) = svg_blob(&constructor, &key, bytes) {
				let _ = Reflect::set(&record, &key, &blob);
			}
		}
	}
	ClipboardItem::new_with_record_from_str_to_blob_promise(&record).ok()
}

/// Older browsers lack `ClipboardItem.supports`: omit SVG there so the
/// unsupported type cannot cause rejection of the whole item, PNG included.
fn svg_blob(constructor: &JsValue, key: &JsValue, bytes: &[u8]) -> Option<Blob> {
	let supports = Reflect::get(constructor, &JsValue::from_str("supports"))
		.ok()?
		.dyn_into::<Function>()
		.ok()?;
	if !supports.call1(constructor, key).ok()?.is_truthy() {
		return None;
	}
	blob(SVG_FLAVOR, bytes)
}

/// A typed blob copied directly from the wasm bytes.
fn blob(kind: &str, bytes: &[u8]) -> Option<Blob> {
	let options = BlobPropertyBag::new();
	options.set_type(kind);
	// SAFETY: the Blob constructor copies the view synchronously; nothing
	// allocates in wasm memory while the view is in use.
	let view = unsafe { Uint8Array::view(bytes) };
	Blob::new_with_u8_array_sequence_and_options(&Array::of1(&view), &options).ok()
}

/// Promise the PNG so `clipboard.write` still runs inside the gesture. A
/// canvas would premultiply the pixels and write its own fixed resolution.
fn png(image: &Image) -> Promise {
	let image = image.clone();
	wasm_bindgen_futures::future_to_promise(async move {
		crate::clipboard_png::encode(&image)
			.and_then(|bytes| blob(aiden_filetype::mime::IMAGE_PNG, &bytes))
			.map(JsValue::from)
			.ok_or_else(|| JsValue::from_str("PNG encoding failed"))
	})
}

/// The copied `svg` drawn once, stretched over its size: remembered as the
/// pixels of clipboard change `change` (unless newer contents replaced it)
/// and encoded as PNG. Answers the promise of the PNG `Blob`, rejected when
/// the browser cannot draw or encode it, or when it exceeds what one canvas
/// may hold ([`CANVAS_PIXELS`]; the remembered pixels are drawn in tiles
/// then).
fn svg_png(shared: &Shared, change: u64, svg: SvgImage) -> Promise {
	let weak = shared.weak();
	let document = shared.document.clone();
	wasm_bindgen_futures::future_to_promise(async move {
		let remember = |image: Option<Image>| {
			if image.is_none() {
				tracing::debug!("cannot draw the copied SVG image");
			}
			if let Some(shared) = weak.upgrade() {
				shared.clipboard.decoded(change, image);
			}
		};
		let (width, height) = (svg.width, svg.height);
		let size = [width, height];
		let region = PixelRect::new(0, 0, width, height);
		let Some(image) = load(&svg.svg).await else {
			remember(None);
			return Err(JsValue::from_str("SVG loading failed"));
		};
		if u64::from(width) * u64::from(height) > CANVAS_PIXELS {
			remember(tiles(&document, &image, size, region).map(|bitmap| {
				let bitmap = bitmap.unpremultiply();
				Image { width, height, scale: svg.scale, pixels: bitmap.pixels.into(), template: false }
			}));
			return Err(JsValue::from_str("the image is too large for one canvas"));
		}
		let context = draw(&document, &image, size, region);
		remember(
			context
				.as_ref()
				.and_then(|context| read(context, width, height, svg.scale)),
		);
		let canvas = context
			.and_then(|context| context.canvas())
			.ok_or_else(|| JsValue::from_str("SVG drawing failed"))?;
		wasm_bindgen_futures::JsFuture::from(encode(&canvas)).await
	})
}

/// `canvas` encoded as PNG (`toBlob`): a promise of the `Blob`.
fn encode(canvas: &HtmlCanvasElement) -> Promise {
	Promise::new(&mut |resolve: Function, reject: Function| {
		let failed = reject.clone();
		let done = Closure::once_into_js(move |blob: JsValue| {
			let _ = if blob.is_null() {
				reject.call1(&JsValue::UNDEFINED, &JsValue::from_str("PNG encoding failed"))
			} else {
				resolve.call1(&JsValue::UNDEFINED, &blob)
			};
		});
		if let Err(error) = canvas.to_blob(done.unchecked_ref()) {
			let _ = failed.call1(&JsValue::UNDEFINED, &error);
		}
	})
}
