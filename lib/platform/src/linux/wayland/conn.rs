//! The process's one connection to the compositor, opened on first use from
//! any thread: picking the display server tries it, the GPU asks for its
//! `wl_display` ([`gpu_display`]) while the host boots, and
//! [`run`](super::run) drives it.

use std::{ffi::c_void, ptr::NonNull, sync::LazyLock};

use wayland_client::Connection;

use crate::{HostError, linux::GpuDisplay};

/// The connection to `$WAYLAND_DISPLAY` (`wayland-0` when unset, or the
/// socket `$WAYLAND_SOCKET` hands over), or why there is none.
static CONNECTION: LazyLock<Result<Connection, String>> = LazyLock::new(|| {
	Connection::connect_to_env()
		.map_err(|err| format!("cannot connect to the Wayland compositor: {err}"))
});

/// The compositor connection, opened once.
pub fn connection() -> Result<Connection, HostError> {
	CONNECTION.clone().map_err(HostError::Failed)
}

/// The compositor connection's `wl_display`, for the GPU instance and
/// window surfaces to present to.
///
/// # Errors
/// No compositor is reachable (`$WAYLAND_DISPLAY` unset or dead,
/// libwayland-client missing).
pub fn gpu_display() -> Result<GpuDisplay, HostError> {
	let conn = connection()?;
	NonNull::new(conn.backend().display_ptr().cast::<c_void>())
		.map(GpuDisplay::Wayland)
		.ok_or_else(|| {
			tracing::error!("the Wayland connection has no display");
			HostError::Failed(aiden_i18n::tr!("desktop_error.no_display").into_owned())
		})
}
