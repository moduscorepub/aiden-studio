//! Windows hosting: DXGI desktop duplication, `SendInput`.
//!
//! Each output shared is duplicated once per process, on a capture thread
//! every session sharing it joins ([`capture`]); input and the clipboard go
//! through the session's own thread ([`input`]). Everything works without a
//! window (the daemon has none).

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod output;
mod pure;

#[cfg(windows)]
use crate::{
	Display, Failure, FailureKind,
	source::{Sink, Source},
};

/// The desktop's outputs, the primary one first.
///
/// # Errors
///
/// [`FailureKind::Unsupported`] when no output is attached to this desktop
/// (a service's session, a disconnected remote session); others when DXGI
/// cannot list them.
#[cfg(windows)]
pub fn displays() -> Result<Vec<Display>, Failure> {
	use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

	let _span = tracing::debug_span!("screen_displays").entered();
	let _dpi = output::DpiAware::enter();
	let failed = |e: windows::core::Error| {
		Failure::new(
			FailureKind::Other,
			aiden_i18n::tr!("windows.list_failed", error = aiden_i18n::Arg::display(&e)),
		)
	};
	// SAFETY: plain factory creation.
	let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.map_err(failed)?;
	let displays = output::displays(&factory).map_err(failed)?;
	if displays.is_empty() {
		return Err(Failure::new(FailureKind::Unsupported, aiden_i18n::tr!("windows.no_display")));
	}
	Ok(displays)
}

/// Starts duplicating `display` into `sink`.
///
/// # Errors
///
/// As [`capture::subscribe`].
#[cfg(windows)]
pub fn open(display: &Display, sink: Sink) -> Result<Box<dyn Source>, Failure> {
	Ok(Box::new(input::Host::new(capture::subscribe(&display.id, sink)?)))
}
