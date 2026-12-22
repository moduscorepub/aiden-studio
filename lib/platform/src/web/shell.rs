//! Electron's `shell` in the browser: URLs open in a new tab; the page has
//! no file system to open, reveal or trash paths in.

use std::path::Path;

use wasm_bindgen::JsValue;

use super::host::Host;
use crate::HostError;

impl Host {
	/// Opens `url` (resolved against the page's base URL) in a new browser
	/// tab or window, from a blank tab whose `opener` is cut before it
	/// navigates (the effect of `noopener`, which would also hide whether
	/// the popup blocker refused). Browsers allow this only while handling a
	/// user gesture (a press or key-down).
	///
	/// # Errors
	///
	/// [`HostError::Failed`] when the URL does not parse, is a `javascript:`
	/// URL, or the browser blocked the new window.
	pub fn open_url(&mut self, url: &str) -> Result<(), HostError> {
		let shared = &self.shared;
		let base = shared.document.base_uri().ok().flatten();
		let parsed = match &base {
			Some(base) => web_sys::Url::new_with_base(url, base),
			None => web_sys::Url::new(url),
		}
		.map_err(|_| HostError::Failed(aiden_i18n::tr!("shell.invalid_url", url = url)))?;
		if parsed.protocol().eq_ignore_ascii_case("javascript:") {
			return Err(HostError::Failed(aiden_i18n::tr!("shell.script_url_blocked").into_owned()));
		}
		let opened = shared
			.window
			.open_with_url_and_target("", "_blank")
			.ok()
			.flatten()
			.ok_or_else(|| {
				tracing::debug!("the browser blocked the new window");
				HostError::Failed(aiden_i18n::tr!("shell.popup_blocked").into_owned())
			})?;
		let _ = opened.set_opener(&JsValue::NULL);
		opened
			.location()
			.set_href(&parsed.href())
			.map_err(|_| HostError::Failed(aiden_i18n::tr!("shell.cannot_open_url", url = url)))
	}

	/// Always [`HostError::Unsupported`]: pages cannot open local files.
	///
	/// # Errors
	///
	/// Always.
	pub const fn open_path(&mut self, _path: &Path) -> Result<(), HostError> {
		Err(HostError::Unsupported)
	}

	/// Always [`HostError::Unsupported`]: pages cannot show local files.
	///
	/// # Errors
	///
	/// Always.
	pub const fn reveal_path(&mut self, _path: &Path) -> Result<(), HostError> {
		Err(HostError::Unsupported)
	}

	/// Always [`HostError::Unsupported`]: pages cannot delete local files.
	///
	/// # Errors
	///
	/// Always.
	pub const fn trash_path(&mut self, _path: &Path) -> Result<(), HostError> {
		Err(HostError::Unsupported)
	}

	/// No-op: pages have no system alert sound.
	pub const fn beep(&mut self) {}
}
