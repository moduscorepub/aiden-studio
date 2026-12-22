//! The ACP traffic viewer (`/log`): the JSON-RPC messages recorded both ways
//! with the agent, oldest first, as picker rows (↑ out / ↓ in, the method or
//! the `#id` a reply answers, local time, size) with the selected message's
//! JSON pretty-printed beside them. Typing filters; Enter copies the
//! selected message's JSON; ⌃S exports the log; Esc closes. While open,
//! [`Feed::TrafficAppend`] appends to it, following the newest message when the
//! selection was on the last row.

use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Map, Value, json};
use aiden_acp::traffic::{CAPACITY, Direction, Message};
use aiden_sdk::{Key, Node, ui};

use crate::{
	msg::Msg,
	overlay::{Action, Effect, Feed, Overlay, Step},
	search,
};

/// One message's row.
struct Row {
	/// Its picker item id: a sequence number stable across refreshes.
	id:       String,
	/// `↑ session/prompt`, `↓ #3 reply`.
	label:    String,
	/// The label and the words that find it (direction, `error`).
	haystack: String,
	/// Local wall-clock time, `HH:MM:SS.mmm`.
	time:     String,
	/// The size on the wire.
	size:     String,
	/// The message.
	message:  Message,
}

impl Row {
	/// The row of `message`, numbered `seq`, its time read in `zone`.
	fn new(message: Message, seq: u64, zone: &TimeZone) -> Self {
		let label = label(&message);
		let mut haystack = format!("{label} {}", message.direction.as_str());
		if message.error {
			haystack.push_str(" error");
		}
		Self {
			id: seq.to_string(),
			time: clock(message.at, zone),
			size: size(message.bytes),
			label,
			haystack,
			message,
		}
	}
}

/// The traffic viewer.
pub struct Traffic {
	/// The agent's name, for the subtitle.
	agent:    String,
	/// The rows, oldest first.
	rows:     Vec<Row>,
	/// The next row's sequence number.
	next:     u64,
	/// The filter.
	query:    String,
	/// The highlighted row's id.
	selected: Option<String>,
	/// The highlighted message's preview (markdown), built when the
	/// selection changes.
	preview:  String,
}

impl Traffic {
	/// The viewer's overlay key.
	pub const KEY: &str = "traffic";

	/// The viewer over `agent`'s recorded `messages` (oldest first), the
	/// newest highlighted.
	pub fn new(agent: &str, messages: Vec<Message>) -> Self {
		let mut traffic = Self {
			agent:    agent.to_owned(),
			rows:     Vec::new(),
			next:     0,
			query:    String::new(),
			selected: None,
			preview:  String::new(),
		};
		traffic.append(messages);
		traffic
	}

	/// Appends newly recorded `messages`, dropping the oldest rows past
	/// [`CAPACITY`]; rows keep their ids, and a selection on the last shown
	/// row moves to the new last one.
	fn append(&mut self, messages: Vec<Message>) {
		let shown = self.shown();
		let at_bottom = self.selected.is_none() || shown.last() == self.selected.as_ref();
		let zone = TimeZone::system();
		for message in messages {
			self.rows.push(Row::new(message, self.next, &zone));
			self.next += 1;
		}
		let excess = self.rows.len().saturating_sub(CAPACITY);
		self.rows.drain(..excess);
		let shown = self.shown();
		let selected = if at_bottom {
			shown.last().cloned()
		} else {
			self
				.selected
				.clone()
				.filter(|s| shown.contains(s))
				.or_else(|| shown.first().cloned())
		};
		self.select(selected);
	}

	/// The ids shown, oldest first, and their matched label runs.
	fn shown_with_hits(&self) -> (Vec<String>, Map<String, Value>) {
		let mut ranked = aiden_textbuf::fuzzy::rank(
			self.rows.iter().enumerate(),
			&self.query,
			|(_, r): &(usize, &Row)| r.haystack.as_str(),
		);
		ranked.sort_by_key(|hit| hit.item.0);
		let mut hits = Map::new();
		let ids = ranked
			.into_iter()
			.map(|hit| {
				let row = hit.item.1;
				if !hit.hits.is_empty() {
					hits.insert(row.id.clone(), json!(search::hit_runs(&row.label, &hit.hits)));
				}
				row.id.clone()
			})
			.collect();
		(ids, hits)
	}

	/// The ids shown, oldest first.
	fn shown(&self) -> Vec<String> {
		self.shown_with_hits().0
	}

	/// The row `id`.
	fn row(&self, id: &str) -> Option<&Row> {
		self.rows.iter().find(|r| r.id == id)
	}

	/// Highlights `id` and rebuilds the preview.
	fn select(&mut self, id: Option<String>) {
		if id.is_some() && id == self.selected && !self.preview.is_empty() {
			return;
		}
		self.preview = id
			.as_deref()
			.and_then(|id| self.row(id))
			.map_or_default(preview);
		self.selected = id;
	}

	/// After the filter changed: keeps the highlighted row when still shown,
	/// else the last shown one.
	fn refilter(&mut self) {
		let shown = self.shown();
		let selected = self
			.selected
			.clone()
			.filter(|s| shown.contains(s))
			.or_else(|| shown.last().cloned());
		self.select(selected);
	}

	/// Copies row `id`'s JSON.
	fn copy(&self, id: Option<&str>) -> Step {
		match id.and_then(|id| self.row(id)) {
			Some(row) => Step::Run(Effect::Copy(row.message.json.clone())),
			None => Step::Stay,
		}
	}
}

/// `↑ session/prompt`, `↓ session/update`, `↓ #3 reply`, `↑ #7 error`: the
/// direction and the method, or the id a response answers.
fn label(message: &Message) -> String {
	let arrow = match message.direction {
		Direction::Out => '↑',
		Direction::In => '↓',
	};
	match (&message.method, &message.id) {
		(Some(method), _) => format!("{arrow} {method}"),
		(None, Some(id)) => {
			let id = id.as_str().map_or_else(|| id.to_string(), str::to_owned);
			let kind = if message.error {
				aiden_i18n::tr!("overlays_traffic.error")
			} else {
				aiden_i18n::tr!("overlays_traffic.reply")
			};
			aiden_i18n::tr!(
				"overlays_traffic.response",
				arrow = arrow.to_string(),
				id = id,
				kind = kind,
			)
		},
		(None, None) => aiden_i18n::tr!("overlays_traffic.invalid", arrow = arrow.to_string()),
	}
}

/// `at` in `zone` as `HH:MM:SS.mmm`.
fn clock(at: Timestamp, zone: &TimeZone) -> String {
	let local = at.to_zoned(zone.clone());
	format!("{}.{:03}", local.strftime("%H:%M:%S"), local.subsec_nanosecond() / 1_000_000)
}

/// `512 B`, `1.5 KB`, `2.0 MB`.
fn size(bytes: usize) -> String {
	const KB: usize = 1024;
	const MB: usize = 1024 * KB;
	let fraction = |unit: usize| bytes as f64 / unit as f64;
	match bytes {
		0..KB => format!("{bytes} B"),
		KB..MB => format!("{:.1} KB", fraction(KB)),
		_ => format!("{:.1} MB", fraction(MB)),
	}
}

/// The side preview of `row` as markdown: its label, time and size over its
/// JSON, pretty-printed when it parses (a cut one shows as recorded).
fn preview(row: &Row) -> String {
	let json = serde_json::from_str::<Value>(&row.message.json)
		.ok()
		.and_then(|v| serde_json::to_string_pretty(&v).ok())
		.unwrap_or_else(|| row.message.json.clone());
	let fence = fence(&json);
	format!("**{}** · {} · {}\n\n{fence}json\n{json}\n{fence}", row.label, row.time, row.size)
}

/// A code fence longer than every backtick run in `text`.
fn fence(text: &str) -> String {
	let mut longest = 0;
	let mut run = 0;
	for c in text.chars() {
		run = if c == '`' { run + 1 } else { 0 };
		longest = longest.max(run);
	}
	"`".repeat(longest.max(2) + 1)
}

impl Overlay for Traffic {
	fn key(&self) -> &str {
		Self::KEY
	}

	fn node(&self, _id: &str) -> Node<Msg> {
		let (order, hits) = self.shown_with_hits();
		let items: Vec<Value> = self
			.rows
			.iter()
			.map(|r| {
				let mut item = json!({
					"id": r.id,
					"label": r.label,
					"facts": {"time": r.time, "size": r.size},
				});
				if r.message.error {
					item["badges"] =
						json!([{"text": aiden_i18n::tr!("overlays_traffic.error"), "tone": "error"}]);
				}
				item
			})
			.collect();
		let on = |action: Action| Msg::Overlay(Self::KEY.to_owned(), action);
		let mut picker = ui::picker()
			.key(Self::KEY)
			.prop("title", aiden_i18n::tr!("overlays_traffic.acp_log").into_owned())
			.prop("subtitle", aiden_i18n::tr!("overlays_traffic.subtitle", agent = self.agent.as_str(), count = self.rows.len()))
			.prop("icon", "list")
			.prop("noun", aiden_i18n::tr!("overlays_traffic.noun"))
			.prop("placeholder", aiden_i18n::tr!("overlays_traffic.filter_messages").into_owned())
			.prop("layout", "rows")
			.prop("size", "lg")
			.prop("preview", "side")
			.prop("state", "ready")
			.prop("items", items)
			.prop("order", order)
			.prop("hits", hits)
			// `HH:MM:SS.mmm` is 12 characters, `1023.9 KB` 9: wide enough not to cut.
			.prop(
				"columns",
				json!([
					{"format": "dim", "id": "time", "min": 12},
					{"format": "dim", "id": "size", "min": 9},
				]),
			)
			.prop("query", &self.query)
			.prop("empty", aiden_i18n::tr!("overlays_traffic.no_traffic_yet").into_owned())
			.prop("total", self.rows.len())
			.prop(
				"actions",
				json!([
					{"id": "copy", "keys": ["enter"], "label": aiden_i18n::tr!("overlays_traffic.copy").into_owned(), "primary": true},
					{"id": "export", "keys": ["ctrl+s"], "label": aiden_i18n::tr!("overlays_traffic.export").into_owned()},
					{"end": true, "id": "close", "keys": ["esc"], "label": aiden_i18n::tr!("overlays_traffic.close").into_owned()},
				]),
			)
			.on_select(move |item| on(Action::Select(item.to_owned())))
			.on_activate(move |item| on(Action::Activate(item.to_owned())));
		for act in ["copy", "export", "close", "clear"] {
			picker = picker.on_action_with(act, move |a| on(Action::Act(a.act.clone())));
		}
		if let Some(selected) = &self.selected {
			picker = picker.prop("selected", selected);
		}
		if !self.preview.is_empty() {
			picker = picker.child(ui::md(self.preview.as_str()).key("preview"));
		}
		picker.into()
	}

	fn key_press(&mut self, key: &Key) -> Step {
		if key.is("escape") {
			return Step::Close;
		}
		if key.is("enter") {
			return self.copy(self.selected.as_deref());
		}
		if key.is("ctrl+s") {
			return Step::Run(Effect::ExportLog);
		}
		let shown = self.shown();
		if let Some(to) = search::move_selection(key, &shown, self.selected.as_deref()) {
			self.select(Some(to));
			return Step::Stay;
		}
		if let Some(query) = search::edit_query(key, &self.query) {
			self.query = query;
			self.refilter();
		}
		Step::Stay
	}

	fn action(&mut self, action: Action) -> Step {
		match action {
			Action::Select(item) => {
				self.select(Some(item));
				Step::Stay
			},
			Action::Activate(item) => self.copy(Some(&item)),
			Action::Act(act) => match act.as_str() {
				"copy" => self.copy(self.selected.as_deref()),
				"export" => Step::Run(Effect::ExportLog),
				"close" => Step::Close,
				"clear" => {
					self.query.clear();
					self.refilter();
					Step::Stay
				},
				_ => Step::Stay,
			},
			Action::Level(_) | Action::Edit(_) | Action::Undo | Action::Focus(_) => Step::Stay,
		}
	}

	fn feed(&mut self, feed: Feed) {
		if let Feed::TrafficAppend(messages) = feed {
			self.append(messages);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A message `n` seconds in: a request when `method` is set, else a
	/// response to id `n`.
	fn message(n: i64, direction: Direction, method: Option<&str>) -> Message {
		let json = match method {
			Some(m) => json!({"jsonrpc": "2.0", "id": n, "method": m}),
			None => json!({"jsonrpc": "2.0", "id": n, "result": {}}),
		}
		.to_string();
		Message {
			at: Timestamp::from_second(1_800_000_000 + n).expect("a valid time"),
			direction,
			method: method.map(str::to_owned),
			id: Some(json!(n)),
			error: false,
			bytes: json.len(),
			json,
		}
	}

	/// Messages 0..n, alternating out requests and in replies.
	fn log(n: i64) -> Vec<Message> {
		(0..n)
			.map(|i| {
				if i % 2 == 0 {
					message(i, Direction::Out, Some("session/prompt"))
				} else {
					message(i, Direction::In, None)
				}
			})
			.collect()
	}

	/// A key that types `c`.
	fn typed(c: &str) -> Key {
		Key { name: c.to_owned(), text: Some(c.to_owned()), ..Key::default() }
	}

	#[test]
	fn rows_name_direction_method_or_reply_time_and_size() {
		let mut failed = message(3, Direction::In, None);
		failed.error = true;
		failed.id = Some(json!("abc"));
		assert_eq!(label(&message(1, Direction::Out, Some("initialize"))), "↑ initialize");
		assert_eq!(label(&message(2, Direction::In, None)), "↓ #2 reply");
		assert_eq!(label(&failed), "↓ #abc error");
		let at = Timestamp::from_millisecond(1_800_000_000_042).expect("a valid time");
		assert_eq!(clock(at, &TimeZone::UTC), "08:00:00.042");
		assert_eq!(size(512), "512 B");
		assert_eq!(size(1536), "1.5 KB");
		assert_eq!(size(3 * 1024 * 1024), "3.0 MB");
	}

	#[test]
	fn the_preview_pretty_prints_the_json_in_a_code_block() {
		let traffic = Traffic::new("Claude", log(1));
		assert!(
			traffic
				.preview
				.contains("```json\n{\n  \"jsonrpc\": \"2.0\",\n  \"id\": 0,"),
			"{}",
			traffic.preview
		);
		assert_eq!(fence("a ```` b"), "`````");
	}

	#[test]
	fn typing_filters_and_enter_copies_the_selected_json() {
		let mut traffic = Traffic::new("Claude", log(4));
		assert_eq!(traffic.selected.as_deref(), Some("3"), "the newest is highlighted");
		for c in "reply".chars() {
			traffic.key_press(&typed(&c.to_string()));
		}
		assert_eq!(traffic.shown(), ["1", "3"], "oldest first, replies only");
		traffic.key_press(&Key::named("up"));
		assert_eq!(traffic.selected.as_deref(), Some("1"));
		match traffic.key_press(&Key::named("enter")) {
			Step::Run(Effect::Copy(json)) => assert_eq!(json, log(2)[1].json),
			_ => panic!("Enter copies the message's JSON"),
		}
		let save = Key { ctrl: true, ..Key::named("s") };
		assert!(matches!(traffic.key_press(&save), Step::Run(Effect::ExportLog)));
		assert!(matches!(traffic.action(Action::Act("export".into())), Step::Run(Effect::ExportLog)));
		assert!(matches!(traffic.key_press(&Key::named("escape")), Step::Close));
	}

	#[test]
	fn appends_keep_ids_and_follow_the_bottom_only_from_the_bottom() {
		let mut traffic = Traffic::new("Claude", log(3));
		assert_eq!(traffic.selected.as_deref(), Some("2"));
		// Two arrive: ids stay, the selection follows.
		traffic.feed(Feed::TrafficAppend(log(5)[3..].to_vec()));
		assert_eq!(traffic.shown(), ["0", "1", "2", "3", "4"]);
		assert_eq!(traffic.row("4").map(|r| r.message.clone()), Some(log(5)[4].clone()));
		assert_eq!(traffic.selected.as_deref(), Some("4"));
		// Off the bottom, the selection stays put.
		traffic.action(Action::Select("2".into()));
		traffic.feed(Feed::TrafficAppend(log(6)[5..].to_vec()));
		assert_eq!(traffic.selected.as_deref(), Some("2"));
		assert!(traffic.preview.contains("\"id\": 2"));
	}

	#[test]
	fn appends_keep_at_most_the_recorder_capacity() {
		let many = i64::try_from(CAPACITY).expect("a small capacity") + 3;
		let mut traffic = Traffic::new("Claude", log(2));
		traffic
			.feed(Feed::TrafficAppend((2..many).map(|i| message(i, Direction::In, None)).collect()));
		assert_eq!(traffic.rows.len(), CAPACITY);
		assert_eq!(traffic.rows.first().map(|r| r.id.as_str()), Some("3"), "the oldest are dropped");
		assert_eq!(traffic.selected, Some((many - 1).to_string()));
	}
}
