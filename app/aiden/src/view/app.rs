//! Aiden as a [`aiden_window::App`] on every target.
//!
//! The `#[app]` of [`boot`]: natively the window, headless runs and the command
//! line ([`super::world`]), in a browser tab the web client (`crate::web`),
//! with the same identity and extensions (but the web views and devtools, which
//! a page has none of).

use super::Aiden;

/// Device opening races app boot. Register the shader kinds here too, before
/// the device-opening thread compiles them (`Gpu::warm`), including effects
/// normally registered only when first shown.
#[cfg(windows)]
pub(crate) fn register_shaders() {
	aiden_effects::gpu::register();
	super::monochrome::kinds();
	super::retro::kinds();
	super::drain::kind();
	super::power_off::filter();
	super::colors::shader();
	#[cfg(feature = "consumer-media")]
	aiden_model::register_pipelines();
}

/// Aiden's native boot ([`super::world::boot`]); a browser tab boots through
/// `crate::web::boot` instead.
///
/// # Errors
/// As [`super::world::boot`].
#[aiden_window::app(
	name = "aiden",
	id = "ca.rbc.aidenstudio",
	display_name = "Aiden",
	icon = "assets/icon/aiden",
	world = super::world::World,
	window = super::window::options,
	help = super::world::HELP,
	argv = super::world::exec_argv,
	value_flags = ["--dir"],
	default_shots = ["single", "split", "palette", "find", "tabs"],
	appearances = [false, true],
	goldens = "goldens",
	state = Aiden::state,
	gpu_options = crate::gpu::options,
	extensions = [
		aiden_kit::chrome::Chrome,
		#[cfg(native)]
		aiden_webview::WebViews,
		#[cfg(all(feature = "devtools", native))]
		aiden_devtools::Devtools::new().shortcut(false),
		aiden_window::system::Integration,
		aiden_spelling::Spelling,
		aiden_secrets::Accounts,
	],
	plugins = [
		aiden_effects::Effects,
		super::monochrome::Monochrome,
		super::retro::Retro,
		super::drain::Drain,
		aiden_markdown_view::Markdown,
		#[cfg(feature = "consumer-media")]
		aiden_model::Models,
		aiden_ui_loaders::Files,
	],
	trace = crate::trace,
	control_sources = [crate::daemon::ctl::PANE],
	bundle = super::world::BUNDLE,
	web_views = super::world::WEB_VIEWS,
	web_boot = crate::web::boot
)]
pub fn boot(args: &[String], mode: aiden_window::Mode) -> Result<Aiden, String> {
	super::world::boot(args, mode)
}
