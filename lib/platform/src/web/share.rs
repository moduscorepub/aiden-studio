//! Sharing through the Web Share API: `navigator.share({title, text, url})`.
//! Browsers only allow it within a user gesture (transient activation), so
//! it is called synchronously while the gesture's event is being handled.

#[cfg(feature = "share")]
use std::rc::Weak;

#[cfg(feature = "share")]
use js_sys::{Object, Reflect};
use wasm_bindgen::{JsCast, JsValue};

#[cfg(feature = "share")]
use super::shared::Shared;
use crate::HostError;
#[cfg(feature = "share")]
use crate::{Event, ShareData};

/// [`ShareFinished`](Event::ShareFinished) payload when the share went
/// through (the page is not told which target was picked).
#[cfg(feature = "share")]
const SHARED: &str = "share";

/// Calls `navigator.share` with `data`: the first URL as `url`, further ones
/// appended to `text` on their own lines. The promise's outcome arrives as
/// [`Event::ShareFinished`]: `Some("share")` when it resolves, `None` when the
/// user cancels (or the browser refuses later). Fails without the API, with
/// files (pages share `File` objects, not paths) and when the call throws.
#[cfg(feature = "share")]
pub fn share(shared: &Shared, data: &ShareData) -> Result<(), HostError> {
	if !data.files.is_empty() {
		return Err(HostError::Unsupported);
	}
	let navigator = shared.window.navigator();
	let method = Reflect::get(&navigator, &JsValue::from_str("share"))
		.ok()
		.and_then(|method| method.dyn_into::<js_sys::Function>().ok())
		.ok_or(HostError::Unsupported)?;
	let promise = method
		.call1(&navigator, &payload(data))
		.map_err(failed)?
		.dyn_into::<js_sys::Promise>()
		.map_err(failed)?;
	let weak = shared.weak();
	wasm_bindgen_futures::spawn_local(async move {
		let outcome = wasm_bindgen_futures::JsFuture::from(promise).await;
		tracing::debug!(completed = outcome.is_ok(), "share finished");
		finish(&weak, outcome.ok().map(|_| SHARED.to_owned()));
	});
	Ok(())
}

/// Shares `data` from a menu row inside its click; a share that cannot start
/// still ends with [`Event::ShareFinished`] carrying `None`.
#[cfg(feature = "share")]
pub fn share_from_menu(shared: &Shared, data: &ShareData) {
	if share(shared, data).is_err() {
		finish(&shared.weak(), None);
	}
}

/// Delivers [`Event::ShareFinished`] if the canvas is still mounted.
#[cfg(feature = "share")]
fn finish(shared: &Weak<Shared>, outcome: Option<String>) {
	if let Some(shared) = shared.upgrade() {
		shared.dispatch(Event::ShareFinished(outcome));
	}
}

/// The `ShareData` dictionary for `data`.
#[cfg(feature = "share")]
fn payload(data: &ShareData) -> Object {
	let object = Object::new();
	let (url, rest) = data
		.urls
		.split_first()
		.map_or_default(|(first, rest)| (Some(first), rest));
	let text = match (&data.text, rest.is_empty()) {
		(text, true) => text.clone(),
		(Some(text), false) => Some(format!("{text}\n{}", rest.join("\n"))),
		(None, false) => Some(rest.join("\n")),
	};
	for (key, value) in [("title", data.title.as_ref()), ("text", text.as_ref()), ("url", url)] {
		if let Some(value) = value {
			let _ = Reflect::set(&object, &JsValue::from_str(key), &JsValue::from_str(value));
		}
	}
	object
}

/// A thrown exception as [`HostError::Failed`].
pub fn failed(error: JsValue) -> HostError {
	let message = error
		.dyn_ref::<js_sys::Error>()
		.map_or_else(|| format!("{error:?}"), |error| String::from(error.message()));
	HostError::Failed(message)
}
