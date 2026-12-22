//! File dialogs through the xdg-desktop-portal `FileChooser`
//! (`org.freedesktop.portal.FileChooser`) on the session bus: each call
//! returns a request object whose `org.freedesktop.portal.Request`
//! `Response` signal carries the answer (0 chosen, 1 canceled, 2 failed).
//! The signal is watched before the call, so its answer is never missed.
//! `None` from [`open`] and [`save`] means no portal answered, so the
//! caller falls back to a dialog tool.

use std::{
	collections::HashMap,
	ffi::OsString,
	future::{Future, poll_fn},
	num::NonZeroUsize,
	os::unix::ffi::{OsStrExt as _, OsStringExt as _},
	path::{Path, PathBuf},
	pin::Pin,
	sync::atomic::{AtomicU64, Ordering},
	time::Duration,
};

use futures_core::Stream as _;
use aiden_thread::Qos;
use zbus::{
	Connection, MatchRule, Message, MessageStream, OwnedObjectPath, OwnedVariant, Variant,
	connection::Builder as BusBuilder, message::Type as MessageType,
};

use crate::{FileFilter, OpenDialog, Pick, SaveDialog};

/// The portal's bus name.
const DESTINATION: &str = "org.freedesktop.portal.Desktop";
/// The portal's object.
const PATH: &str = "/org/freedesktop/portal/desktop";
/// The file chooser interface.
const FILE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
/// Request objects (their `Response` signal).
const REQUEST: &str = "org.freedesktop.portal.Request";
/// The longest a portal call may take to return (not the dialog's answer,
/// which comes later as a signal).
const TIMEOUT: Duration = Duration::from_secs(10);

/// The options of a call, by name.
type Options = HashMap<&'static str, Variant<'static>>;

/// The chosen files or folders (empty when canceled); `None` when no
/// portal answered.
pub fn open(parent: &str, dialog: &OpenDialog) -> Option<Vec<PathBuf>> {
	let title = dialog.title.clone().unwrap_or_default();
	request("OpenFile", parent, &title, open_options(dialog))
}

/// The chosen save path (`None` inside when canceled); `None` when no
/// portal answered.
#[expect(
	clippy::option_option,
	reason = "the outer `None` is a missing portal, the inner one a canceled dialog"
)]
pub fn save(parent: &str, dialog: &SaveDialog) -> Option<Option<PathBuf>> {
	let title = dialog.title.clone().unwrap_or_default();
	request("SaveFile", parent, &title, save_options(dialog)).map(|paths| paths.into_iter().next())
}

/// `OpenFile` options for `dialog` ([`Pick::Both`] picks files).
fn open_options(dialog: &OpenDialog) -> Options {
	let mut options =
		common_options(dialog.button.as_deref(), &dialog.filters, dialog.directory.as_deref());
	options.insert("multiple", Variant::from(dialog.multiple));
	options.insert("directory", Variant::from(dialog.pick == Pick::Directories));
	options
}

/// `SaveFile` options for `dialog`.
fn save_options(dialog: &SaveDialog) -> Options {
	let mut options =
		common_options(dialog.button.as_deref(), &dialog.filters, dialog.directory.as_deref());
	if let Some(name) = &dialog.name {
		options.insert("current_name", Variant::from(name.clone()));
	}
	options
}

/// Options both calls take: always modal, the confirm label, the filters
/// (the first selected) and the starting folder.
fn common_options(
	button: Option<&str>,
	filters: &[FileFilter],
	directory: Option<&Path>,
) -> Options {
	let mut options = Options::new();
	options.insert("modal", Variant::from(true));
	if let Some(button) = button {
		options.insert("accept_label", Variant::from(button.replace('&', "")));
	}
	let filters: Vec<_> = filters.iter().map(portal_filter).collect();
	if let Some(first) = filters.first() {
		options.insert("current_filter", Variant::from(first.clone()));
	}
	if !filters.is_empty() {
		options.insert("filters", Variant::from(filters));
	}
	if let Some(directory) = directory {
		let mut bytes = directory.as_os_str().as_bytes().to_vec();
		bytes.push(0);
		options.insert("current_folder", Variant::from(bytes));
	}
	options
}

/// A filter as the portal spells it: its name and glob patterns
/// (`(0, "*.png")`).
fn portal_filter(filter: &FileFilter) -> (String, Vec<(u32, String)>) {
	let globs = filter
		.extensions
		.iter()
		.map(|ext| {
			(
				0,
				if ext == "*" {
					String::from("*")
				} else {
					format!("*.{ext}")
				},
			)
		})
		.collect();
	(filter.name.clone(), globs)
}

/// The paths a `Response` carries: its `uris` when chosen (code 0), none
/// when canceled (1); `None` when the portal failed (2 or other).
fn response_paths(code: u32, results: &HashMap<String, OwnedVariant>) -> Option<Vec<PathBuf>> {
	match code {
		0 => Some(
			results
				.get("uris")
				.and_then(|uris| Variant::try_clone(uris).ok())
				.and_then(|uris| uris.downcast::<Vec<String>>().ok())
				.unwrap_or_default()
				.iter()
				.filter_map(|uri| uri_path(uri))
				.collect(),
		),
		1 => Some(Vec::new()),
		_ => None,
	}
}

/// The local path of a `file://` URI, percent-decoded; `None` for other
/// schemes, remote hosts and malformed escapes.
fn uri_path(uri: &str) -> Option<PathBuf> {
	let rest = uri.strip_prefix("file://")?;
	let path = rest.strip_prefix("localhost").unwrap_or(rest);
	if !path.starts_with('/') {
		return None;
	}
	let bytes = aiden_encoding::percent::decode_strict(path.as_bytes())?;
	Some(PathBuf::from(OsString::from_vec(bytes.into_owned())))
}

/// Calls `method` and waits for its `Response`: the chosen paths, or
/// `None` when no portal answered.
fn request(method: &str, parent: &str, title: &str, mut options: Options) -> Option<Vec<PathBuf>> {
	let _span = tracing::debug_span!("file_chooser", method).entered();
	let conn = connect()?;
	/// Tokens distinguishing this process's requests.
	static NEXT: AtomicU64 = AtomicU64::new(0);
	let token = format!("aiden{}", NEXT.fetch_add(1, Ordering::Relaxed));
	options.insert("handle_token", Variant::from(token));
	let failed = |error: zbus::Error| tracing::debug!(%error, "no file chooser portal");
	// Watched before the call, so the answer is never missed.
	let rule = MatchRule::builder()
		.msg_type(MessageType::Signal)
		.interface(REQUEST)
		.member("Response")
		.build()
		.map_err(failed)
		.ok()?;
	let mut responses = wait(MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(8)))
		.map_err(failed)
		.ok()?;
	let handle: OwnedObjectPath = wait(conn.call_method(
		Some(DESTINATION),
		PATH,
		Some(FILE_CHOOSER),
		method,
		&(parent, title, options),
	))
	.and_then(|reply| reply.body().deserialize())
	.map_err(failed)
	.ok()?;
	while let Some(message) = next(&mut responses) {
		let Ok(message) = message else {
			break;
		};
		if message
			.header()
			.path()
			.is_none_or(|path| path.as_str() != handle.as_str())
		{
			continue;
		}
		let Ok((code, results)) = message
			.body()
			.deserialize::<(u32, HashMap<String, OwnedVariant>)>()
		else {
			tracing::warn!("malformed file chooser response");
			return None;
		};
		tracing::debug!(code, "file chooser answered");
		return response_paths(code, &results);
	}
	tracing::warn!("the connection to the desktop portal closed");
	None
}

/// A session bus connection; `None` (logged) when the bus is unreachable.
fn connect() -> Option<Connection> {
	// The connection's tasks and timers run on the shared I/O runtime.
	let _runtime = aiden_os::io(Qos::User).enter();
	wait(BusBuilder::session().method_timeout(TIMEOUT).build())
		.map_err(|error| tracing::debug!(%error, "cannot reach the session D-Bus"))
		.ok()
}

/// Waits on the calling thread for `future`, a call or a wait on the bus.
fn wait<F: Future>(future: F) -> F::Output {
	pollster::block_on(future)
}

/// The next message of `stream`, waiting for it; `None` once the connection
/// closed.
fn next(stream: &mut MessageStream) -> Option<zbus::Result<Message>> {
	wait(poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn dialog_options_map_to_portal_options() {
		let dialog = OpenDialog {
			title: Some("Open".into()),
			button: Some("&Pick".into()),
			directory: Some(PathBuf::from("/home/me")),
			pick: Pick::Directories,
			multiple: true,
			filters: vec![FileFilter {
				name:       "Images".into(),
				extensions: vec!["png".into(), "*".into()],
			}],
			..OpenDialog::default()
		};
		let options = open_options(&dialog);
		let images =
			(String::from("Images"), vec![(0_u32, String::from("*.png")), (0, String::from("*"))]);
		assert_eq!(options["multiple"], Variant::from(true));
		assert_eq!(options["directory"], Variant::from(true));
		assert_eq!(options["modal"], Variant::from(true));
		assert_eq!(options["accept_label"], Variant::from("Pick"));
		assert_eq!(options["current_filter"], Variant::from(images.clone()));
		assert_eq!(options["filters"], Variant::from(vec![images]));
		assert_eq!(options["current_folder"], Variant::from(b"/home/me\0".to_vec()));

		let save = SaveDialog { name: Some("a.txt".into()), ..SaveDialog::default() };
		let options = save_options(&save);
		assert_eq!(options["current_name"], Variant::from("a.txt"));
		assert!(!options.contains_key("filters"));
		assert!(!options.contains_key("current_folder"));
	}

	#[test]
	fn responses_parse_to_paths() {
		let uris = vec![
			String::from("file:///home/me/My%20File.png"),
			String::from("file://localhost/tmp/x"),
			String::from("https://example.com/y"),
		];
		let results = HashMap::from([(
			String::from("uris"),
			OwnedVariant::try_from(Variant::from(uris)).unwrap(),
		)]);
		assert_eq!(
			response_paths(0, &results),
			Some(vec![PathBuf::from("/home/me/My File.png"), PathBuf::from("/tmp/x")])
		);
		assert_eq!(response_paths(1, &HashMap::new()), Some(Vec::new()));
		assert_eq!(response_paths(2, &HashMap::new()), None);
		assert_eq!(uri_path("file:///bad%2"), None);
		assert_eq!(uri_path("file:///bad%+a"), None);
	}
}
