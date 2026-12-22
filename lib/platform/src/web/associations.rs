//! URL-scheme registration in the browser: `navigator.registerProtocolHandler`
//! for `web+` schemes, handled by this page with the link in an `open-url`
//! query parameter, which the mounted canvas turns into [`Event::OpenUrl`].
//! Browsers have no file-type registration and don't reveal the default
//! handler.

#[cfg(feature = "associations")]
use js_sys::Reflect;
#[cfg(feature = "associations")]
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;

#[cfg(feature = "associations")]
use super::share::failed;
use super::shared::Shared;
use crate::Event;
#[cfg(feature = "associations")]
use crate::{AppIdentity, Associations, HostError};

/// The query parameter carrying the opened link.
const PARAMETER: &str = "open-url";
/// Prefix browsers require of custom schemes.
#[cfg(feature = "associations")]
const WEB_PREFIX: &str = "web+";

/// Registers this page (its URL without query or fragment) as the handler of
/// each scheme. Schemes must start with `web+` ([`HostError::Failed`]
/// otherwise); file types are [`HostError::Unsupported`]. The browser may ask
/// the user first.
#[cfg(feature = "associations")]
pub fn register(_app: &AppIdentity, associations: &Associations) -> Result<(), HostError> {
	if !associations.file_types.is_empty() {
		return Err(HostError::Unsupported);
	}
	if let Some(scheme) = associations
		.schemes
		.iter()
		.find(|scheme| !scheme.scheme.starts_with(WEB_PREFIX))
	{
		return Err(HostError::Failed(format!(
			"`{}` is not a `web+` scheme browsers let pages handle",
			scheme.scheme
		)));
	}
	let navigator = navigator()?;
	let target = handler_url()?;
	for scheme in &associations.schemes {
		invoke(&navigator, "registerProtocolHandler", &scheme.scheme, &target)?;
	}
	Ok(())
}

/// Removes this page as the handler of each `web+` scheme where the browser
/// can (`navigator.unregisterProtocolHandler`); a no-op elsewhere.
#[cfg(feature = "associations")]
pub fn unregister(_app: &AppIdentity, associations: &Associations) -> Result<(), HostError> {
	let navigator = navigator()?;
	if !has_method(&navigator, "unregisterProtocolHandler") {
		return Ok(());
	}
	let target = handler_url()?;
	for scheme in associations
		.schemes
		.iter()
		.filter(|scheme| scheme.scheme.starts_with(WEB_PREFIX))
	{
		invoke(&navigator, "unregisterProtocolHandler", &scheme.scheme, &target)?;
	}
	Ok(())
}

/// Always `false`: browsers don't tell pages which handler is the default.
#[cfg(feature = "associations")]
#[expect(
	clippy::missing_const_for_fn,
	reason = "same signature as the native hosts, which the front end calls without `const`"
)]
pub fn is_default_for_scheme(_app: &AppIdentity, _scheme: &str) -> bool {
	false
}

/// Delivers an `open-url` query parameter of the page as
/// [`Event::OpenUrl`], then removes it from the address with
/// `history.replaceState` so a reload does not open it again.
pub fn deliver_launch_url(shared: &Shared) {
	let Ok(href) = shared.window.location().href() else {
		return;
	};
	let Ok(url) = web_sys::Url::new(&href) else {
		return;
	};
	let params = url.search_params();
	let Some(opened) = params.get(PARAMETER) else {
		return;
	};
	params.delete(PARAMETER);
	if let Ok(history) = shared.window.history()
		&& let Err(e) = history.replace_state_with_url(
			&history.state().unwrap_or(JsValue::NULL),
			"",
			Some(&url.href()),
		) {
		tracing::debug!(error = ?e, "cannot remove the launch url from the address");
	}
	tracing::debug!("launch url delivered");
	shared.dispatch(Event::OpenUrl(opened));
}

/// The page's navigator.
#[cfg(feature = "associations")]
fn navigator() -> Result<web_sys::Navigator, HostError> {
	web_sys::window()
		.map(|window| window.navigator())
		.ok_or(HostError::Unsupported)
}

/// The page URL without query and fragment, with `?open-url=%s`.
#[cfg(feature = "associations")]
fn handler_url() -> Result<String, HostError> {
	let href = web_sys::window()
		.and_then(|window| window.location().href().ok())
		.ok_or(HostError::Unsupported)?;
	let url = web_sys::Url::new(&href).map_err(failed)?;
	url.set_search("");
	url.set_hash("");
	Ok(format!("{}?{PARAMETER}=%s", url.href()))
}

/// Whether `target` has a callable `name`.
#[cfg(feature = "associations")]
fn has_method(target: &JsValue, name: &str) -> bool {
	Reflect::get(target, &JsValue::from_str(name)).is_ok_and(|method| method.is_function())
}

/// Calls `navigator[name](scheme, url)`; [`HostError::Unsupported`] without
/// the method, [`HostError::Failed`] when it throws.
#[cfg(feature = "associations")]
fn invoke(navigator: &JsValue, name: &str, scheme: &str, url: &str) -> Result<(), HostError> {
	let method = Reflect::get(navigator, &JsValue::from_str(name))
		.ok()
		.and_then(|method| method.dyn_into::<js_sys::Function>().ok())
		.ok_or(HostError::Unsupported)?;
	method
		.call2(navigator, &JsValue::from_str(scheme), &JsValue::from_str(url))
		.map(drop)
		.map_err(failed)
}
