//! `aiden-tray`: the session daemon's menu bar icon as an app of its own,
//! the executable of a macOS bundle's helper app
//! `Aiden Studio.app/Contents/Helpers/Aiden Studio Tray.app` (`aiden bundle --helper`).
//!
//! It is `aiden tray` ([`aiden::tray`]) and nothing else of Aiden: it
//! talks to the daemon over its socket and starts Aiden Studio.app for windows and
//! daemons. The tray uses `AppKit`, and macOS takes an `AppKit` process for
//! the app whose bundle holds its executable: run from Aiden Studio.app it would
//! check in as Aiden, and opening Aiden would activate it instead of opening
//! a window. Elsewhere (Windows, Linux, a development build) the daemon
//! runs `aiden tray`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn main() -> ExitCode {
	use aiden_window::App as _;
	aiden_platform::set_app_identity(aiden::view::Aiden::identity());
	aiden_trace::init(aiden::trace(aiden_trace::Config::new("Aiden", aiden::tray::LOG)));
	aiden::i18n::init_locale(&aiden::settings::Settings::saved_language());
	let outcome = aiden::tray::main();
	aiden_trace::flush();
	outcome
}

/// Phones show no tray icon.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn main() -> ExitCode {
	ExitCode::FAILURE
}
