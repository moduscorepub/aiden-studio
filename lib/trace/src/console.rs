//! The log in a browser: the console, with `localStorage.AIDEN_LOG` (the
//! [`Config`]'s variable prefix) for directives.

use std::io::{self, Write};

use tracing::{Level, Metadata};
use tracing_subscriber::{
	Layer,
	fmt::{self, MakeWriter},
	layer::SubscriberExt,
};
use wasm_bindgen::JsValue;

use crate::{Config, custom, log_default, ours};

/// Installs the console subscriber.
pub fn install(config: Config<'_>) {
	let var = format!("{}_LOG", config.env);
	let custom = custom(&var, stored(&var).as_deref());
	let bad = custom.as_ref().and_then(|c| c.as_ref().err().cloned());
	let filter = custom
		.and_then(Result::ok)
		.unwrap_or_else(|| log_default(&ours(&config)));
	let layer = fmt::layer()
		.with_writer(Console)
		.with_ansi(false)
		.without_time()
		.with_filter(filter);
	if tracing::subscriber::set_global_default(tracing_subscriber::registry().with(layer)).is_err() {
		return;
	}
	tracing::info!(app = config.app, role = config.role, "started");
	if let Some(why) = bad {
		tracing::warn!("{why}; using the default filter");
	}
}

/// `localStorage[var]` (`AIDEN_LOG`).
fn stored(var: &str) -> Option<String> {
	web_sys::window()?
		.local_storage()
		.ok()??
		.get_item(var)
		.ok()?
}

/// The console as the formatter's writer.
struct Console;

/// One formatted line, logged with its level's console method when
/// dropped.
struct Line {
	/// The event's level.
	level: Level,
	/// The text.
	text:  Vec<u8>,
}

impl Write for Line {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		self.text.extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

impl Drop for Line {
	fn drop(&mut self) {
		let text = String::from_utf8_lossy(&self.text);
		let text = JsValue::from_str(text.trim_end());
		match self.level {
			Level::ERROR => web_sys::console::error_1(&text),
			Level::WARN => web_sys::console::warn_1(&text),
			Level::INFO => web_sys::console::info_1(&text),
			_ => web_sys::console::debug_1(&text),
		}
	}
}

impl<'a> MakeWriter<'a> for Console {
	type Writer = Line;

	fn make_writer(&'a self) -> Self::Writer {
		Line { level: Level::INFO, text: Vec::new() }
	}

	fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Self::Writer {
		Line { level: *meta.level(), text: Vec::new() }
	}
}
