//! What crosses an `ABHost`'s standard streams (ABKit's
//! `docs/protocol.md`): frames of a 4-byte little-endian payload length and
//! that many bytes of UTF-8 JSON. The app sends its greeting and requests
//! (`{"id":N,"browser":{"op":NAME,…}}`); the host sends its welcome and one
//! answer per request, in any order. A block's own reports come as the
//! answer of its `events` op ([`event`]).

use std::io::{self, Read};

use serde_json::{Value as Json, json};

#[cfg(feature = "webview-drive")]
use crate::{DialogKind, DownloadState, WebPageEvent, WebWorld};
use crate::{WebContextMenu, WebViewEvent};

/// The longest payload either side sends (256 MiB).
pub const MAX_PAYLOAD: usize = 256 << 20;

/// The oldest protocol revision of a host this app works with: an older
/// host ([`Welcome::revision`]) misses fixes it relies on (before 1, a
/// navigation after a process swap waited out the responsiveness timeout,
/// then ended a working web process and reloaded).
pub const REVISION: u64 = 1;

/// Why a frame could not be made or read.
#[derive(Debug, thiserror::Error)]
pub enum WireError {
	/// The stream failed.
	#[error("the stream failed: {0}")]
	Io(#[from] io::Error),
	/// The stream ended inside a frame.
	#[error("the stream ended inside a frame")]
	Truncated,
	/// A payload longer than [`MAX_PAYLOAD`].
	#[error("a frame of {0} bytes (the most is 256 MiB)")]
	TooLong(usize),
	/// A payload that is not JSON.
	#[error("a frame that is not JSON: {0}")]
	Json(#[from] serde_json::Error),
}

/// `message` as a frame.
///
/// # Errors
/// [`WireError::TooLong`] for a message over [`MAX_PAYLOAD`].
pub fn frame(message: &Json) -> Result<Vec<u8>, WireError> {
	let payload = message.to_string();
	let length = u32::try_from(payload.len())
		.ok()
		.filter(|_| payload.len() <= MAX_PAYLOAD)
		.ok_or(WireError::TooLong(payload.len()))?;
	let mut frame = Vec::with_capacity(4 + payload.len());
	frame.extend_from_slice(&length.to_le_bytes());
	frame.extend_from_slice(payload.as_bytes());
	Ok(frame)
}

/// Reads the next frame's payload from `stream`, waiting for it; `None`
/// when the stream ended between frames.
///
/// # Errors
/// The stream failed or ended inside a frame, or the frame is too long.
pub fn read(stream: &mut impl Read) -> Result<Option<Vec<u8>>, WireError> {
	let mut length = [0; 4];
	let mut got = 0;
	while got < length.len() {
		match stream.read(&mut length[got..]) {
			Ok(0) if got == 0 => return Ok(None),
			Ok(0) => return Err(WireError::Truncated),
			Ok(n) => got += n,
			Err(e) if e.kind() == io::ErrorKind::Interrupted => {},
			Err(e) => return Err(e.into()),
		}
	}
	let length = u32::from_le_bytes(length) as usize;
	if length > MAX_PAYLOAD {
		return Err(WireError::TooLong(length));
	}
	let mut payload = vec![0; length];
	stream.read_exact(&mut payload).map_err(|e| {
		if e.kind() == io::ErrorKind::UnexpectedEof {
			WireError::Truncated
		} else {
			e.into()
		}
	})?;
	Ok(Some(payload))
}

/// The greeting, which the host answers with its welcome: the app shows
/// the host's pages to its user, so their clipboard is the system's where
/// the host can make it so (its welcome then lists `systemClipboard`).
pub fn hello() -> Json {
	json!({ "hello": { "clipboard": "system" } })
}

/// Op `name` with `fields` (an object), on `block` when it takes one.
pub fn op(name: &str, block: Option<u64>, mut fields: Json) -> Json {
	if !fields.is_object() {
		fields = json!({});
	}
	fields["op"] = json!(name);
	if let Some(block) = block {
		fields["block"] = json!(block);
	}
	fields
}

/// Request `id`, asking for `op`.
pub fn request(id: u64, op: Json) -> Json {
	json!({ "id": id, "browser": op })
}

/// The kind of a [`Fault`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
	/// A bad or missing field, or an op the host does not know.
	Invalid,
	/// No such block.
	NotFound,
	/// Something this host cannot do.
	Unsupported,
	/// An `eval` threw.
	Js,
	/// Anything else (also: the host is gone).
	Failed,
}

/// Why the host refused a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
	/// Its kind.
	pub kind:    FaultKind,
	/// The host's message, which starts with the op's name where the op
	/// matters.
	pub message: String,
}

impl Fault {
	/// A failure of the app's side (the host is gone, the page closed).
	pub fn failed(message: impl Into<String>) -> Self {
		Self { kind: FaultKind::Failed, message: message.into() }
	}
}

/// What a request answers.
pub type Answer = Result<Json, Fault>;

/// What a host says of itself, answering the greeting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Welcome {
	/// The op families it has.
	pub ops:      Vec<String>,
	/// Its protocol revision; 0 for a host that says none.
	pub revision: u64,
	/// The commit it was built from (`-dirty` when built with changes to
	/// it), when it says.
	pub commit:   Option<String>,
	/// When it was built (UTC, ISO 8601), when it says.
	pub built:    Option<String>,
}

impl Welcome {
	/// Whether it lists op family `name`.
	pub fn has(&self, name: &str) -> bool {
		self.ops.iter().any(|op| op == name)
	}
}

/// What the host sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
	/// Its welcome.
	Welcome(Welcome),
	/// The answer to request `id`.
	Answer {
		/// The request.
		id:     u64,
		/// What it answered.
		answer: Answer,
	},
}

/// The message in a frame's `payload`; `None` for one with no member this
/// client knows (ignored, as the host ignores such).
///
/// # Errors
/// [`WireError::Json`] when the payload is not JSON.
pub fn decode(payload: &[u8]) -> Result<Option<Message>, WireError> {
	let message: Json = serde_json::from_slice(payload)?;
	if let Some(welcome) = message.get("welcome") {
		let ops = welcome
			.get("ops")
			.and_then(Json::as_array)
			.map_or_default(|ops| {
				ops.iter()
					.filter_map(Json::as_str)
					.map(str::to_owned)
					.collect()
			});
		let build = |name: &str| {
			welcome
				.pointer(&format!("/build/{name}"))
				.and_then(Json::as_str)
				.map(str::to_owned)
		};
		return Ok(Some(Message::Welcome(Welcome {
			ops,
			revision: welcome.get("revision").and_then(Json::as_u64).unwrap_or(0),
			commit: build("commit"),
			built: build("date"),
		})));
	}
	let Some(id) = message.get("id").and_then(Json::as_u64) else {
		return Ok(None);
	};
	let Some(body) = message.get("browser").or_else(|| message.get("fork")) else {
		return Ok(None);
	};
	let answer = match body.get("error") {
		Some(error) => Err(Fault {
			kind:    match error.get("kind").and_then(Json::as_str) {
				Some("invalid") => FaultKind::Invalid,
				Some("not_found") => FaultKind::NotFound,
				Some("unsupported") => FaultKind::Unsupported,
				Some("js") => FaultKind::Js,
				_ => FaultKind::Failed,
			},
			message: text(error, "message"),
		}),
		None => Ok(body.get("ok").cloned().unwrap_or(Json::Null)),
	};
	Ok(Some(Message::Answer { id, answer }))
}

/// One of a block's events, as the app hears of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
	/// A report every web view makes.
	View(WebViewEvent),
	/// A navigation of the main frame committed, to this address.
	Committed(String),
	/// The page's cursor is now this CSS `cursor` keyword.
	Cursor(String),
	/// The page asked for a context menu of items of its own (a Web
	/// Inspector's): the app shows it and says the item chosen.
	Menu(Vec<MenuEntry>),
	/// A report of a driven page.
	#[cfg(feature = "webview-drive")]
	Page(WebPageEvent),
	/// A JavaScript dialog: `held` until the `dialog` op answers it, else
	/// already answered by the block's dialog policy.
	#[cfg(feature = "webview-drive")]
	Dialog {
		/// The report.
		event: WebPageEvent,
		/// It waits for an answer.
		held:  bool,
	},
	/// A file chooser that waits for the `files` op (one answered from a
	/// preset is no event here).
	#[cfg(feature = "webview-drive")]
	Chooser(WebPageEvent),
}

/// The event JSON `event` (an entry of an `events` answer) stands for;
/// `None` for the kinds no web view reports (console and network
/// observations, a chooser already answered) and for kinds unknown here.
pub fn event(event: &Json) -> Option<Event> {
	let url = || text(event, "url");
	Some(match event.get("type")?.as_str()? {
		"url" => Event::View(WebViewEvent::Url(url())),
		"title" => Event::View(WebViewEvent::Title(text(event, "title"))),
		"progress" => Event::View(WebViewEvent::Progress(event.get("value")?.as_f64()?)),
		"history" => Event::View(WebViewEvent::History {
			back:    flag(event, "back"),
			forward: flag(event, "forward"),
		}),
		// ABKit 0.2.2 marks the page's web process ending (`gone`).
		"failed" if event.get("gone").and_then(Json::as_bool) == Some(true) => {
			Event::View(WebViewEvent::Gone(text(event, "message")))
		},
		"failed" => Event::View(WebViewEvent::Failed(text(event, "message"))),
		"newWindow" => Event::View(WebViewEvent::NewWindow(url())),
		"contextMenu" if event.get("items").is_some() => Event::Menu(entries(event.get("items")?)?),
		// Placed by the view that shows the page.
		"contextMenu" => Event::View(WebViewEvent::ContextMenu(WebContextMenu {
			at:        crate::Vec2::ZERO,
			link:      address(event, "link"),
			image:     address(event, "image"),
			editable:  flag(event, "editable"),
			selection: flag(event, "selection"),
			back:      flag(event, "back"),
			forward:   flag(event, "forward"),
		})),
		"cursor" => Event::Cursor(text(event, "name")),
		"committed" => Event::Committed(url()),
		#[cfg(feature = "webview-drive")]
		kind => driven(kind, event)?,
		#[cfg(not(feature = "webview-drive"))]
		_ => return None,
	})
}

/// The report of a driven page that event `event` of type `kind` stands
/// for.
#[cfg(feature = "webview-drive")]
fn driven(kind: &str, event: &Json) -> Option<Event> {
	let url = || text(event, "url");
	Some(match kind {
		"loaded" => Event::Page(WebPageEvent::Loaded(url())),
		"blocked" => Event::Page(WebPageEvent::Blocked(url())),
		"message" => Event::Page(WebPageEvent::Message {
			body:  text(event, "body"),
			world: match event.get("world").and_then(Json::as_str) {
				Some("isolated") => WebWorld::Isolated,
				_ => WebWorld::Page,
			},
			main:  flag(event, "main"),
			url:   url(),
		}),
		"frame" => Event::Page(WebPageEvent::Frame {
			name: text(event, "name"),
			main: flag(event, "main"),
			url:  url(),
		}),
		"dialog" => Event::Dialog {
			event: WebPageEvent::Dialog {
				kind:    match event.get("kind").and_then(Json::as_str) {
					Some("confirm") => DialogKind::Confirm,
					Some("prompt") => DialogKind::Prompt,
					Some("beforeunload") => DialogKind::BeforeUnload,
					_ => DialogKind::Alert,
				},
				message: text(event, "message"),
				default: event
					.get("default")
					.and_then(Json::as_str)
					.map(str::to_owned),
				url:     url(),
			},
			held:  event.get("handled").is_none_or(Json::is_null),
		},
		"chooser" if !flag(event, "handled") => Event::Chooser(WebPageEvent::Chooser {
			multiple:    flag(event, "multiple"),
			directories: flag(event, "directories"),
		}),
		"download" => Event::Page(WebPageEvent::Download {
			id:    event.get("id").and_then(Json::as_u64)?,
			url:   url(),
			path:  event
				.get("path")
				.and_then(Json::as_str)
				.map(std::path::PathBuf::from),
			state: match event.get("state").and_then(Json::as_str)? {
				"started" => DownloadState::Started,
				"finished" => DownloadState::Finished,
				_ => DownloadState::Failed(text(event, "error")),
			},
		}),
		// The host reports every resource's response; a page's report is
		// its navigations', and only the main resource is known to be one.
		"response" if flag(event, "main") => Event::Page(WebPageEvent::Response {
			url:     url(),
			status:  event
				.get("status")
				.and_then(Json::as_u64)
				.and_then(|status| u16::try_from(status).ok())
				.unwrap_or(0),
			mime:    text(event, "mime"),
			headers: event
				.get("headers")
				.and_then(Json::as_object)
				.map_or_default(|headers| {
					headers
						.iter()
						.filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
						.collect()
				}),
			main:    true,
		}),
		_ => return None,
	})
}

/// `value`'s string member `key`, empty without one.
fn text(value: &Json, key: &str) -> String {
	value
		.get(key)
		.and_then(Json::as_str)
		.unwrap_or_default()
		.to_owned()
}

/// A row of a menu of a page's own items ([`Event::Menu`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
	/// A line between groups of items.
	Separator,
	/// An item.
	Item {
		/// What the page knows it by: the `menu` op's `item`.
		id:      u32,
		/// Its title.
		label:   String,
		/// It can be chosen.
		enabled: bool,
		/// Its check mark, for an item that has one.
		checked: Option<bool>,
		/// The items it opens, for a submenu.
		submenu: Vec<Self>,
	},
}

/// The rows `items` (a `contextMenu` event's `items`) lists; `None` when it
/// is no list.
fn entries(items: &Json) -> Option<Vec<MenuEntry>> {
	let entry = |item: &Json| {
		if flag(item, "separator") {
			return Some(MenuEntry::Separator);
		}
		Some(MenuEntry::Item {
			id:      u32::try_from(item.get("id")?.as_u64()?).ok()?,
			label:   text(item, "label"),
			enabled: flag(item, "enabled"),
			checked: flag(item, "checkable").then(|| flag(item, "checked")),
			submenu: item.get("submenu").and_then(entries).unwrap_or_default(),
		})
	};
	Some(items.as_array()?.iter().filter_map(entry).collect())
}

/// `value`'s address member `key`, `None` without one (or an empty one).
fn address(value: &Json, key: &str) -> Option<String> {
	value
		.get(key)
		.and_then(Json::as_str)
		.filter(|address| !address.is_empty())
		.map(str::to_owned)
}

/// `value`'s boolean member `key`, `false` without one.
fn flag(value: &Json, key: &str) -> bool {
	value.get(key).and_then(Json::as_bool).unwrap_or(false)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn frames_are_a_little_endian_length_and_json() {
		let hello = frame(&json!({ "hello": {} })).expect("a frame");
		assert_eq!(hello, b"\x0c\0\0\0{\"hello\":{}}");
		let open = request(7, op("goto", Some(3), json!({ "url": "https://example.com/" })));
		let mut stream = frame(&open).expect("a frame");
		stream.extend_from_slice(&hello);
		let mut stream = stream.as_slice();
		let first = read(&mut stream).expect("a frame").expect("the request");
		assert_eq!(
			serde_json::from_slice::<Json>(&first).expect("JSON"),
			json!({ "id": 7, "browser": { "url": "https://example.com/", "op": "goto", "block": 3 } })
		);
		assert_eq!(read(&mut stream).expect("a frame").as_deref(), Some(&b"{\"hello\":{}}"[..]));
		assert!(matches!(read(&mut stream), Ok(None)), "the stream ended between frames");
	}

	#[test]
	fn broken_streams_are_told_apart() {
		assert!(matches!(read(&mut &b"\x05\0"[..]), Err(WireError::Truncated)));
		assert!(matches!(read(&mut &b"\x05\0\0\0{}"[..]), Err(WireError::Truncated)));
		assert!(matches!(read(&mut &b"\x01\0\0\x20"[..]), Err(WireError::TooLong(_))));
		assert!(matches!(decode(b"{\"id\":"), Err(WireError::Json(_))));
	}

	#[test]
	fn the_hosts_messages_decode() {
		let welcome = decode(br#"{"welcome":{"ops":["browser","dom","present"]}}"#).expect("JSON");
		assert_eq!(
			welcome,
			Some(Message::Welcome(Welcome {
				ops: vec!["browser".into(), "dom".into(), "present".into()],
				..Welcome::default()
			}))
		);
		let welcome = decode(
			br#"{"welcome":{"ops":["present"],"revision":1,"build":{"commit":"dfd39ac3e5f","date":"2026-11-20T08:08:59Z"}}}"#,
		);
		assert_eq!(
			welcome.expect("JSON"),
			Some(Message::Welcome(Welcome {
				ops:      vec!["present".into()],
				revision: 1,
				commit:   Some("dfd39ac3e5f".into()),
				built:    Some("2026-11-20T08:08:59Z".into()),
			}))
		);
		let opened = decode(br#"{"id":1,"browser":{"ok":{"block":4,"url":"about:blank"}}}"#);
		assert_eq!(
			opened.expect("JSON"),
			Some(Message::Answer {
				id:     1,
				answer: Ok(json!({ "block": 4, "url": "about:blank" })),
			})
		);
		let refused =
			decode(br#"{"id":2,"browser":{"error":{"kind":"unsupported","message":"pdf: no"}}}"#);
		assert_eq!(
			refused.expect("JSON"),
			Some(Message::Answer {
				id:     2,
				answer: Err(Fault { kind: FaultKind::Unsupported, message: "pdf: no".into() }),
			})
		);
		let gone = decode(br#"{"id":3,"browser":{"error":{"kind":"not_found","message":"x"}}}"#);
		assert!(matches!(
			gone.expect("JSON"),
			Some(Message::Answer { answer: Err(Fault { kind: FaultKind::NotFound, .. }), .. })
		));
		assert_eq!(decode(br#"{"later":true}"#).expect("JSON"), None, "unknown members are ignored");
	}

	#[test]
	fn block_events_become_the_views_reports() {
		let view = |json: Json| match event(&json) {
			Some(Event::View(event)) => event,
			other => panic!("a view report, not {other:?}"),
		};
		assert_eq!(
			view(json!({ "type": "url", "url": "https://a.example/", "seq": 1 })),
			WebViewEvent::Url("https://a.example/".into())
		);
		assert_eq!(view(json!({ "type": "title", "title": "A" })), WebViewEvent::Title("A".into()));
		assert_eq!(view(json!({ "type": "progress", "value": 0.5 })), WebViewEvent::Progress(0.5));
		assert_eq!(
			view(json!({ "type": "history", "back": true, "forward": false })),
			WebViewEvent::History { back: true, forward: false }
		);
		assert_eq!(
			view(json!({ "type": "failed", "message": "The page's web process crashed" })),
			WebViewEvent::Failed("The page's web process crashed".into())
		);
		assert_eq!(
			view(json!({ "type": "newWindow", "url": "https://b.example/" })),
			WebViewEvent::NewWindow("https://b.example/".into())
		);
		assert_eq!(
			view(json!({
				"type": "contextMenu", "x": 10, "y": 20, "link": "https://c.example/",
				"image": "", "editable": true, "back": true,
			})),
			WebViewEvent::ContextMenu(WebContextMenu {
				link: Some("https://c.example/".into()),
				editable: true,
				back: true,
				..WebContextMenu::default()
			})
		);
		assert_eq!(
			event(&json!({ "type": "contextMenu", "x": 4, "y": 5, "items": [
				{ "id": 9001, "label": "Copy", "enabled": true },
				{ "separator": true },
				{ "id": 9002, "label": "Wrap", "enabled": false, "checkable": true, "checked": true },
			] })),
			Some(Event::Menu(vec![
				MenuEntry::Item {
					id:      9001,
					label:   "Copy".into(),
					enabled: true,
					checked: None,
					submenu: Vec::new(),
				},
				MenuEntry::Separator,
				MenuEntry::Item {
					id:      9002,
					label:   "Wrap".into(),
					enabled: false,
					checked: Some(true),
					submenu: Vec::new(),
				},
			]))
		);
		assert_eq!(
			event(&json!({ "type": "cursor", "name": "pointer" })),
			Some(Event::Cursor("pointer".into()))
		);
		assert_eq!(event(&json!({ "type": "console", "text": "hi" })), None);
		assert_eq!(event(&json!({ "type": "requestFinished", "id": 1 })), None);
	}

	#[cfg(feature = "webview-drive")]
	#[test]
	fn block_events_become_a_driven_pages_reports() {
		assert_eq!(
			event(&json!({ "type": "loaded", "url": "https://a.example/" })),
			Some(Event::Page(WebPageEvent::Loaded("https://a.example/".into())))
		);
		let held = event(&json!({
			"type": "dialog", "kind": "prompt", "message": "Name?", "default": "x",
			"url": "https://a.example/", "handled": null,
		}));
		assert_eq!(
			held,
			Some(Event::Dialog {
				event: WebPageEvent::Dialog {
					kind:    DialogKind::Prompt,
					message: "Name?".into(),
					default: Some("x".into()),
					url:     "https://a.example/".into(),
				},
				held:  true,
			})
		);
		let answered = event(&json!({
			"type": "dialog", "kind": "alert", "message": "Hi", "default": null,
			"url": "https://a.example/", "handled": "accepted",
		}));
		assert!(matches!(answered, Some(Event::Dialog { held: false, .. })));
		let chooser = |handled: bool| {
			event(&json!({
				"type": "chooser", "multiple": true, "directories": false, "handled": handled,
			}))
		};
		assert_eq!(
			chooser(false),
			Some(Event::Chooser(WebPageEvent::Chooser { multiple: true, directories: false }))
		);
		assert_eq!(chooser(true), None, "a preset answered it");
		let failed = event(&json!({
			"type": "download", "id": 2, "url": "https://a.example/f", "path": null,
			"state": "failed", "error": "refused",
		}));
		assert_eq!(
			failed,
			Some(Event::Page(WebPageEvent::Download {
				id:    2,
				url:   "https://a.example/f".into(),
				path:  None,
				state: DownloadState::Failed("refused".into()),
			}))
		);
		let response = |main: bool| {
			event(&json!({
				"type": "response", "id": 1, "url": "https://a.example/", "status": 200,
				"mime": "text/html", "headers": { "content-type": "text/html" }, "main": main,
			}))
		};
		assert_eq!(
			response(true),
			Some(Event::Page(WebPageEvent::Response {
				url:     "https://a.example/".into(),
				status:  200,
				mime:    "text/html".into(),
				headers: vec![("content-type".into(), "text/html".into())],
				main:    true,
			}))
		);
		assert_eq!(response(false), None, "a subresource is no navigation");
	}
}
