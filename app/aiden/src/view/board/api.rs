//! Model-level board operations shared by Companion, window plugins, and the
//! unified `board` capability provider on native, iOS, and daemon hosts.

#[cfg(desktop)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};
use aiden_board::{Board, Card, CardId, Date, Meta, Span};
use aiden_i18n::tr;

#[cfg(desktop)]
use super::io;
use super::model::Phase;
use crate::view::Aiden;
#[cfg(desktop)]
use crate::{
	session::{Pane, hosts},
	view::read::Caps,
};

/// One closed file's model, retained while its disk text is unchanged.
#[cfg(desktop)]
pub struct Closed {
	board: Board,
	disk:  Option<String>,
	epoch: u64,
}

/// A fresh model generation, so stale references never select another card.
pub(crate) fn epoch() -> u64 {
	static NEXT: AtomicU64 = AtomicU64::new(1);
	NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Today in the host's time zone (due chips and presets read against it).
pub(crate) fn today() -> Date {
	let d = jiff::Zoned::now().date();
	Date {
		year:  i32::from(d.year()),
		month: d.month().unsigned_abs(),
		day:   d.day().unsigned_abs(),
	}
}

/// Full raw board snapshot for `board.luau` and `ui.cap.request("board",
/// "snapshot")`.
///
/// Absent optional fields are omitted rather than written as `null`, because a
/// JSON null reads as truthy in Luau.
pub(crate) fn snapshot_json(
	board: &Board,
	epoch: u64,
	missing: bool,
	can_undo: bool,
	can_redo: bool,
) -> Value {
	let d = today();
	let lanes: Vec<Value> = board
		.lanes
		.iter()
		.map(|lane| {
			let cards: Vec<Value> = lane
				.cards
				.iter()
				.map(|card| {
					let meta = card.meta();
					let spans: Vec<Value> = meta
						.spans
						.iter()
						.map(|span| match span {
							Span::Text(s) => json!({ "t": "x", "s": s }),
							Span::Code(s) => json!({ "t": "c", "s": s }),
							Span::Link { text, url } => json!({ "t": "l", "s": text, "u": url }),
						})
						.collect();
					let subs: Vec<Value> = card
						.subtask_list()
						.into_iter()
						.map(|(done, text)| json!({ "done": done, "text": text }))
						.collect();
					let notes = board.notes(card.id);
					let mut map = Map::new();
					map.insert("id".into(), json!(card.id.0));
					map.insert("text".into(), json!(card.text));
					map.insert("done".into(), json!(card.done()));
					map.insert("spans".into(), Value::Array(spans));
					map.insert("tags".into(), json!(meta.tags));
					if let Some(due) = meta.due {
						map.insert("due".into(), json!(due.to_string()));
					}
					map.insert("subs".into(), Value::Array(subs));
					map.insert("hasNotes".into(), json!(card.has_notes()));
					if !notes.is_empty() {
						map.insert("notes".into(), json!(notes));
					}
					Value::Object(map)
				})
				.collect();
			let mut map = Map::new();
			map.insert("id".into(), json!(lane.id.0));
			if let Some(title) = &lane.title {
				map.insert("title".into(), json!(title));
			}
			map.insert("complete".into(), json!(lane.complete));
			map.insert("cards".into(), Value::Array(cards));
			Value::Object(map)
		})
		.collect();
	let mut root = Map::new();
	root.insert("generation".into(), json!(epoch));
	root.insert("missing".into(), json!(missing));
	if let Some(done_lane) = board.done_lane() {
		root.insert("doneLane".into(), json!(done_lane));
	}
	root.insert("today".into(), json!({ "year": d.year, "month": d.month, "day": d.day }));
	root.insert("canUndo".into(), json!(can_undo));
	root.insert("canRedo".into(), json!(can_redo));
	root.insert("lanes".into(), Value::Array(lanes));
	Value::Object(root)
}

/// One row of the `board` capability's bounded `read` response.
pub(crate) struct ReadRow {
	pub id:       u64,
	pub lane:     u64,
	pub title:    Option<String>,
	pub text:     String,
	pub done:     bool,
	pub selected: bool,
}

/// Formats the `board` capability's bounded `read` response identically on
/// native, iOS, and daemon hosts.
pub(crate) fn read_rows_json(
	rows: &[ReadRow],
	revision: u64,
	epoch: u64,
	caps: &crate::view::read::Caps,
) -> Value {
	let total = rows.len();
	let start = caps.from.unwrap_or(1).saturating_sub(1).min(total);
	let page: Vec<Value> = rows[start..]
		.iter()
		.take(caps.rows)
		.map(|r| {
			json!({
				"id": r.id,
				"lane": r.lane,
				"title": r.title.as_deref().map(|s| crate::view::read::prefix(s, caps.chars)),
				"text": crate::view::read::prefix(&r.text, caps.chars),
				"done": r.done,
				"selected": r.selected,
			})
		})
		.collect();
	let more = total - start - page.len();
	json!({
		"revision": revision,
		"generation": epoch,
		"first": start + 1,
		"total": total,
		"more": more,
		"rows": page,
	})
}

/// A board card or lane reference includes its file and model generation.
#[cfg(desktop)]
pub fn reference(path: &Path, epoch: u64, id: u64) -> Value {
	json!(serde_json::to_string(&(path, epoch, id)).expect("board reference"))
}

/// Decodes a card or lane reference returned by this API.
#[cfg(desktop)]
pub fn decode(value: &Value) -> Result<(PathBuf, u64, u64), String> {
	let text = value
		.as_str()
		.ok_or_else(|| tr!("blocks.board.expected_a_card_or_lane_id_from_board_read"))?;
	serde_json::from_str(text)
		.map_err(|_| tr!("blocks.board.expected_a_card_or_lane_id_from_board_read").into())
}

/// Executes a typed capability operation against open block `id` using the
/// plain numeric `card`/`lane` ids and `generation` that `read`/`snapshot`
/// returned; runs on desktop and iOS through the normal file-hub transaction.
pub(super) fn live_by_ids(
	app: &mut Aiden,
	id: u64,
	op: &str,
	args: &Value,
) -> Result<Value, String> {
	let m = app
		.boards
		.models
		.get(id)
		.ok_or_else(|| tr!("blocks.board.board_has_not_loaded"))?;
	if m.phase != Phase::Ready {
		return Err(match &m.phase {
			Phase::Failed(e) => e.clone(),
			_ => tr!("blocks.board.board_has_not_loaded").into_owned(),
		});
	}
	let generation = m.epoch;
	if let Some(why) = super::io::read_only(app, id) {
		return Err(tr!(
			"blocks.board.board_file_takes_no_changes_why",
			why = aiden_i18n::Arg::display(&why)
		));
	}
	let (result, saving) =
		super::model::change_result(app, id, |board| apply_ids(board, generation, op, args))
			.ok_or_else(|| tr!("blocks.board.board_has_not_loaded"))?;
	app.render();
	let _ = saving.map_err(|e| {
		tr!(
			"blocks.board.board_changed_in_memory_but_autosave_failed_e",
			e = aiden_i18n::Arg::display(&e)
		)
	})?;
	result
}

/// The mounted block showing this path on this machine (where string paths
/// point), including an unfocused board.
#[cfg(desktop)]
pub fn pane(app: &Aiden, path: &Path) -> Option<u64> {
	app.session
		.panes
		.iter()
		.filter(|p| hosts::on_this_machine(hosts::host_of(p.id)))
		.find(|p| p.board().is_some_and(|b| b.path == path))
		.map(|p| p.id)
}

/// The open block whose model generation is `epoch` (generations are
/// unique in the process), on any host: what a card or lane reference
/// names first.
#[cfg(desktop)]
pub fn by_epoch(app: &Aiden, epoch: u64) -> Option<u64> {
	app.boards
		.models
		.iter()
		.find(|m| m.epoch == epoch)
		.map(|m| m.id)
}

/// Uses the open block's model and its normal history, autosave and
/// rendering path, mounted or not: the result, and whether it waits for the
/// save it asked to settle ([`saved`]).
#[cfg(desktop)]
pub fn live(app: &mut Aiden, id: u64, op: &str, args: &Value) -> Result<(Value, bool), String> {
	let path = app
		.session
		.pane(id)
		.and_then(Pane::board)
		.ok_or_else(|| tr!("blocks.board.no_such_board_pane"))?
		.path
		.clone();
	let m = app
		.boards
		.models
		.get(id)
		.ok_or_else(|| tr!("blocks.board.board_has_not_loaded"))?;
	if m.phase != Phase::Ready {
		return Err(match &m.phase {
			Phase::Failed(e) => e.clone(),
			_ => tr!("blocks.board.board_has_not_loaded").into_owned(),
		});
	}
	let generation = m.epoch;
	if op == "read" {
		let value = super::read(app, id, &Caps::clamp(args));
		return Ok((references(value, &path, generation), false));
	}
	if let Some(why) = io::read_only(app, id) {
		return Err(tr!(
			"blocks.board.board_file_takes_no_changes_why",
			why = aiden_i18n::Arg::display(&why)
		));
	}
	let (result, saving) =
		super::model::change_result(app, id, |board| apply(board, &path, generation, op, args))
			.ok_or_else(|| tr!("blocks.board.board_has_not_loaded"))?;
	app.render();
	let saving = saving.map_err(|e| {
		tr!(
			"blocks.board.board_changed_in_memory_but_autosave_failed_e",
			e = aiden_i18n::Arg::display(&e)
		)
	})?;
	Ok((result?, saving))
}

/// Whether the save open board block `id`'s last change asked settled:
/// `None` while it runs, else written or why not.
#[cfg(desktop)]
pub fn saved(app: &Aiden, id: u64) -> Option<Result<(), String>> {
	io::saved(app, id).map(|saved| {
		saved.map_err(|e| {
			tr!(
				"blocks.board.board_changed_in_memory_but_autosave_failed_e",
				e = aiden_i18n::Arg::display(&e)
			)
		})
	})
}

/// Writes `bytes` to `path` as the file hub saves (symlinks followed, the
/// file replaced atomically).
#[cfg(desktop)]
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
	crate::files::disk::save(path, [std::borrow::Cow::Borrowed(bytes)]).map(drop)
}

/// Reads or edits a closed board through the engine and the atomic file writer.
#[cfg(desktop)]
pub fn closed(
	files: &mut std::collections::HashMap<PathBuf, Closed>,
	path: &Path,
	op: &str,
	args: &Value,
) -> Result<Value, String> {
	let disk = match std::fs::read_to_string(path) {
		Ok(text) => Some(text),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
		Err(e) => return Err(format!("{}: {e}", path.display())),
	};
	let file = files.entry(path.to_path_buf()).or_insert_with(|| Closed {
		board: disk
			.as_deref()
			.map_or_else(Board::template, |s| Board::parse(s.trim_start_matches('\u{feff}'))),
		disk:  disk.clone(),
		epoch: epoch(),
	});
	if file.disk != disk {
		file.board = disk
			.as_deref()
			.map_or_else(Board::template, |s| Board::parse(s.trim_start_matches('\u{feff}')));
		file.disk = disk;
		file.epoch = epoch();
	}
	if op == "read" {
		let mut value =
			references(super::read_model(&file.board, &Caps::clamp(args)), path, file.epoch);
		value["path"] = json!(path);
		value["phase"] = json!("ready");
		return Ok(value);
	}
	let before = file.board.clone();
	let value = match apply(&mut file.board, path, file.epoch, op, args) {
		Ok(value) => value,
		Err(e) => {
			file.board = before;
			return Err(e);
		},
	};
	if file.board != before {
		let text = file.board.to_markdown();
		let text = if file
			.disk
			.as_deref()
			.is_some_and(|s| s.starts_with('\u{feff}'))
		{
			format!("\u{feff}{text}")
		} else {
			text
		};
		if let Err(e) = write(path, text.as_bytes()) {
			file.board = before;
			return Err(format!("{}: {e}", path.display()));
		}
		file.disk = Some(text);
	}
	Ok(value)
}

/// Adds addressable references to the common board reader's result.
#[cfg(desktop)]
fn references(mut value: Value, path: &Path, epoch: u64) -> Value {
	if let Some(lanes) = value["lanes"].as_array_mut() {
		for lane in lanes {
			lane["id"] = reference(path, epoch, lane["id"].as_u64().unwrap_or_default());
			if let Some(cards) = lane["cards"].as_array_mut() {
				for card in cards {
					card["id"] = reference(path, epoch, card["id"].as_u64().unwrap_or_default());
				}
			}
		}
	}
	value
}

/// Operations accepted by the unified `board` capability (`BoardCap` and
/// `caps::daemon::Board`).
pub(crate) const EDITS: &[&str] = &[
	"add",
	"move",
	"check",
	"edit",
	"notes",
	"subtask",
	"remove",
	"add_lane",
	"rename_lane",
	"move_lane",
	"remove_lane",
	"complete_lane",
	"template",
	"undo",
	"redo",
];

/// Resolves a lane by numeric id (within `epoch`) or exact title, rejecting
/// ambiguous titles.
fn lane_by_id(board: &Board, epoch: u64, generation: u64, spec: &Value) -> Result<usize, String> {
	if let Some(id) = spec.as_u64() {
		if generation != epoch {
			return Err(tr!("blocks.board.stale_or_foreign_lane_id_read_the_board_again").into());
		}
		return board
			.lanes
			.iter()
			.position(|l| l.id.0 == id)
			.ok_or_else(|| tr!("blocks.board.no_such_lane").into());
	}
	lane_by_title(board, spec)
}

/// Resolves a lane by exact title, rejecting ambiguous titles.
fn lane_by_title(board: &Board, spec: &Value) -> Result<usize, String> {
	let title = spec
		.as_str()
		.ok_or_else(|| tr!("blocks.board.lane_must_be_its_exact_title_or_id"))?;
	let mut found = board
		.lanes
		.iter()
		.enumerate()
		.filter(|(_, l)| l.title.as_deref().unwrap_or("") == title);
	let (i, _) = found
		.next()
		.ok_or_else(|| tr!("blocks.board.no_lane_named_title", title = format!("{title:?}")))?;
	if found.next().is_some() {
		return Err(tr!("blocks.board.ambiguous_lane_title_use_its_id_from_read").into());
	}
	Ok(i)
}

/// Resolves a lane by exact title or an opaque id, rejecting ambiguous titles.
#[cfg(desktop)]
fn lane(board: &Board, path: &Path, epoch: u64, spec: &Value) -> Result<usize, String> {
	if let Ok((owner, generation, id)) = decode(spec) {
		if owner != path || generation != epoch {
			return Err(tr!("blocks.board.stale_or_foreign_lane_id_read_the_board_again").into());
		}
		return board
			.lanes
			.iter()
			.position(|l| l.id.0 == id)
			.ok_or_else(|| tr!("blocks.board.no_such_lane").into());
	}
	lane_by_title(board, spec)
}

/// Card `card`'s text with its title made `typed` (preserving existing tags
/// and due date unless `typed` adds/overrides them); `None` when unchanged.
fn retitle_text(card: &Card, typed: &str) -> Option<String> {
	let typed = typed.replace(['\n', '\r'], " ");
	let bare = Meta::replace(&card.text, Some(&[]), Some(None));
	let prev = bare.split_whitespace().collect::<Vec<_>>().join(" ");
	if typed.trim() == prev {
		return None;
	}
	let had = card.meta();
	let mut probe = card.clone();
	probe.text.clone_from(&typed);
	let added = probe.meta();
	let mut tags = added.tags;
	for tag in had.tags {
		if !tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
			tags.push(tag);
		}
	}
	Some(Meta::replace(typed.trim(), Some(&tags), Some(added.due.or(had.due))))
}

/// Applies one validated capability operation using plain numeric ids within
/// `args["generation"] == epoch`.
pub(crate) fn apply_ids(
	board: &mut Board,
	epoch: u64,
	op: &str,
	args: &Value,
) -> Result<Value, String> {
	let generation = args
		.get("generation")
		.and_then(Value::as_u64)
		.ok_or("name the generation read gave")?;
	if generation != epoch {
		return Err(tr!("blocks.board.stale_card_id_read_the_board_again").into());
	}
	let resolve_card = |board: &Board, v: &Value| -> Result<CardId, String> {
		let id = v
			.as_u64()
			.map(CardId)
			.ok_or_else(|| tr!("blocks.board.no_such_card"))?;
		board
			.card(id)
			.ok_or_else(|| tr!("blocks.board.no_such_card"))?;
		Ok(id)
	};
	apply_core(
		board,
		op,
		args,
		resolve_card,
		|board, spec| lane_by_id(board, epoch, generation, spec),
		|id| json!(id),
	)
}

/// Applies one validated operation without UI mechanics or partial edits.
#[cfg(desktop)]
fn apply(
	board: &mut Board,
	path: &Path,
	epoch: u64,
	op: &str,
	args: &Value,
) -> Result<Value, String> {
	let resolve_card = |board: &Board, v: &Value| -> Result<CardId, String> {
		let (owner, generation, id) = decode(v)?;
		if owner != path || generation != epoch {
			return Err(tr!("blocks.board.stale_card_id_read_the_board_again").into());
		}
		let id = CardId(id);
		board
			.card(id)
			.ok_or_else(|| tr!("blocks.board.no_such_card"))?;
		Ok(id)
	};
	apply_core(
		board,
		op,
		args,
		resolve_card,
		|board, spec| lane(board, path, epoch, spec),
		|id| reference(path, epoch, id),
	)
}

fn apply_core(
	board: &mut Board,
	op: &str,
	args: &Value,
	resolve_card: impl Fn(&Board, &Value) -> Result<CardId, String>,
	resolve_lane: impl Fn(&Board, &Value) -> Result<usize, String>,
	format_id: impl Fn(u64) -> Value,
) -> Result<Value, String> {
	match op {
		"add" => {
			let at = resolve_lane(board, &args["lane"])?;
			let text = title(args, "text")?;
			let text = metadata(text, args)?;
			let subtasks = subtasks(args)?;
			let pos = position(args)?.unwrap_or(board.lanes[at].cards.len());
			let id = board.insert_card(at, pos, &text);
			if let Some(notes) = subtasks {
				board.set_notes(id, &notes);
			}
			Ok(format_id(id.0))
		},
		"move" => {
			let id = resolve_card(board, &args["card"])?;
			let at = resolve_lane(board, &args["lane"])?;
			let position = position(args)?.unwrap_or(board.lanes[at].cards.len());
			board.move_card(id, at, position);
			Ok(json!(true))
		},
		"check" => {
			let id = resolve_card(board, &args["card"])?;
			let done = args["done"]
				.as_bool()
				.ok_or_else(|| tr!("blocks.board.done_must_be_boolean"))?;
			board.set_done(id, done);
			Ok(json!(true))
		},
		"edit" => {
			let id = resolve_card(board, &args["card"])?;
			if args.get("retitle").and_then(Value::as_bool) == Some(true) {
				let typed = title(args, "text")?;
				let card = board.card(id).expect("card");
				if let Some(next) = retitle_text(card, typed) {
					board.set_text(id, &next);
				}
				return Ok(json!(true));
			}
			let text = if args.get("text").is_some() {
				title(args, "text")?
			} else {
				&board.card(id).expect("card").text
			};
			let text = metadata(text, args)?;
			board.set_text(id, &text);
			Ok(json!(true))
		},
		"notes" => {
			let id = resolve_card(board, &args["card"])?;
			let notes = args
				.get("notes")
				.and_then(Value::as_str)
				.ok_or("notes must be text")?;
			board.set_notes(id, notes);
			Ok(json!(true))
		},
		"subtask" => {
			let id = resolve_card(board, &args["card"])?;
			let index = args
				.get("index")
				.and_then(Value::as_u64)
				.and_then(|n| usize::try_from(n).ok())
				.ok_or("subtask index must be a non-negative integer")?;
			if !board.toggle_subtask(id, index) {
				return Err("no such subtask".to_owned());
			}
			Ok(json!(true))
		},
		"remove" => {
			let id = resolve_card(board, &args["card"])?;
			board.remove_card(id);
			Ok(json!(true))
		},
		"add_lane" => {
			let text = title(args, "title")?;
			let at = position(args)?.unwrap_or(board.lanes.len());
			let id = board.insert_lane(at, text);
			Ok(format_id(id.0))
		},
		"rename_lane" => {
			let at = resolve_lane(board, &args["lane"])?;
			let text = title(args, "title")?;
			board.rename_lane(at, text);
			Ok(json!(true))
		},
		"move_lane" => {
			let from = resolve_lane(board, &args["lane"])?;
			let to = position(args)?
				.ok_or_else(|| tr!("blocks.board.position_must_be_a_positive_integer"))?;
			if !board.move_lane(from, to) {
				return Err("cannot move lane there".to_owned());
			}
			Ok(json!(true))
		},
		"remove_lane" => {
			let at = resolve_lane(board, &args["lane"])?;
			board.remove_lane(at);
			Ok(json!(true))
		},
		"complete_lane" => {
			let at = resolve_lane(board, &args["lane"])?;
			let complete = args
				.get("complete")
				.and_then(Value::as_bool)
				.ok_or("complete must be boolean")?;
			board.set_complete(at, complete);
			Ok(json!(true))
		},
		"template" => {
			if board.lanes.is_empty() {
				for (at, lane) in Board::template().lanes.into_iter().enumerate() {
					let id = board.insert_lane(at, lane.title.as_deref().unwrap_or(""));
					if lane.complete {
						board.set_complete(at, true);
					}
					let _ = id;
				}
			}
			Ok(json!(true))
		},
		_ => {
			Err(tr!("blocks.board.unknown_board_operation_op", op = aiden_i18n::Arg::display(&op)))
		},
	}
}

/// A nonempty single-line title.
fn title<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
	args[key]
		.as_str()
		.filter(|s| !s.trim().is_empty() && !s.contains(['\n', '\r']))
		.ok_or_else(|| {
			tr!(
				"blocks.board.key_must_be_nonempty_single_line_text",
				key = aiden_i18n::Arg::display(&key)
			)
		})
}

/// Optional insertion position, one-based and counted without the moved card.
fn position(args: &Value) -> Result<Option<usize>, String> {
	args
		.get("position")
		.map(|v| {
			v.as_u64()
				.filter(|n| *n > 0)
				.and_then(|n| usize::try_from(n - 1).ok())
				.ok_or_else(|| tr!("blocks.board.position_must_be_a_positive_integer").into())
		})
		.transpose()
}

/// Replaces only supplied metadata; false clears the due date.
fn metadata(text: &str, args: &Value) -> Result<String, String> {
	let tags = args
		.get("tags")
		.map(|v| {
			let values = v
				.as_array()
				.ok_or_else(|| tr!("blocks.board.tags_must_be_an_array"))?;
			values
				.iter()
				.map(|v| {
					let tag = v
						.as_str()
						.ok_or_else(|| tr!("blocks.board.each_tag_must_be_text"))?
						.trim_start_matches('#');
					if tag.is_empty()
						|| !tag
							.chars()
							.all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
						|| tag.chars().all(|c| c.is_ascii_digit())
					{
						return Err(tr!("blocks.board.invalid_tag").into_owned());
					}
					Ok(tag.to_string())
				})
				.collect::<Result<Vec<_>, String>>()
		})
		.transpose()?;
	let due = args
		.get("due")
		.map(|v| {
			if v == &json!(false) || v.is_null() {
				return Ok(None);
			}
			v.as_str()
				.and_then(Date::parse)
				.map(Some)
				.ok_or_else(|| tr!("blocks.board.due_must_be_yyyy_mm_dd_or_false").into_owned())
		})
		.transpose()?;
	Ok(Meta::replace(text, tags.as_deref(), due))
}

/// New-card subtasks as text strings or {text, done} records.
fn subtasks(args: &Value) -> Result<Option<String>, String> {
	args
		.get("subtasks")
		.map(|v| {
			v.as_array()
				.ok_or_else(|| tr!("blocks.board.subtasks_must_be_an_array"))?
				.iter()
				.map(|v| {
					let text = if let Some(s) = v.as_str() {
						s
					} else {
						title(v, "text")?
					};
					if text.trim().is_empty() || text.contains(['\n', '\r']) {
						return Err(tr!("blocks.board.subtask_must_be_single_line_text").into());
					}
					let done = match v.get("done") {
						Some(v) => v
							.as_bool()
							.ok_or_else(|| tr!("blocks.board.subtask_done_must_be_boolean"))?,
						None => false,
					};
					Ok(format!("- [{}] {text}", if done { 'x' } else { ' ' }))
				})
				.collect::<Result<Vec<_>, String>>()
				.map(|s| s.join("\n"))
		})
		.transpose()
}

#[cfg(all(test, desktop))]
mod tests {
	use super::*;

	#[test]
	fn board_api_stable_cards_and_done_lane() {
		let path = Path::new("/board.md");
		let mut board = Board::template();
		let id = apply(&mut board, path, 1, "add", &json!({"lane":"Todo", "text":"Task", "tags":["docs"], "due":"2026-10-03", "subtasks":["Read", {"text":"Write", "done":true}]})).unwrap();
		apply(&mut board, path, 1, "move", &json!({"card":id, "lane":"Doing", "position":1}))
			.unwrap();
		apply(&mut board, path, 1, "check", &json!({"card":id, "done":true})).unwrap();
		let (_, _, raw) = decode(&id).unwrap();
		assert_eq!(board.find(CardId(raw)), Some((2, 0)));
		assert!(board.card(CardId(raw)).unwrap().done());
		assert_eq!(board.card(CardId(raw)).unwrap().subtasks(), Some((1, 2)));
		assert!(apply(&mut board, path, 2, "remove", &json!({"card":id})).is_err());
	}

	#[test]
	fn board_api_errors_do_not_change_model() {
		let path = Path::new("/board.md");
		let mut board = Board::template();
		let before = board.clone();
		assert!(
			apply(
				&mut board,
				path,
				1,
				"add",
				&json!({"lane":"Todo", "text":"bad", "due":"2026-02-30"})
			)
			.is_err()
		);
		assert_eq!(board, before);
		assert!(apply(&mut board, path, 1, "add", &json!({"lane":"Missing", "text":"bad"})).is_err());
		assert_eq!(board, before);
	}

	#[test]
	fn board_api_lane_ids_and_ambiguous_titles() {
		let path = Path::new("/board.md");
		let mut board = Board::template();
		let lane_id =
			apply(&mut board, path, 1, "add_lane", &json!({"title":"Todo", "position":2})).unwrap();
		assert!(
			apply(&mut board, path, 1, "add", &json!({"lane":"Todo", "text":"ambiguous"})).is_err()
		);
		apply(&mut board, path, 1, "rename_lane", &json!({"lane":lane_id, "title":"Review"}))
			.unwrap();
		let card =
			apply(&mut board, path, 1, "add", &json!({"lane":lane_id, "text":"Review task"})).unwrap();
		apply(&mut board, path, 1, "remove_lane", &json!({"lane":lane_id})).unwrap();
		assert!(apply(&mut board, path, 1, "remove", &json!({"card":card})).is_err());
		assert_eq!(board.lanes.len(), 3);
	}

	#[test]
	fn board_api_closed_identity_atomic_write_and_reload() {
		let path = std::env::temp_dir().join(format!(
			"aiden-board-api-{}-{}.md",
			std::process::id(),
			epoch(),
		));
		let original = "\u{feff}# Keep\r\n\r\n## Todo\r\n- [ ] A\r\n\r\n## Done\r\n";
		std::fs::write(&path, original).unwrap();
		let mut files = std::collections::HashMap::new();
		let first = closed(&mut files, &path, "read", &json!({})).unwrap();
		let id = first["lanes"][0]["cards"][0]["id"].clone();
		closed(&mut files, &path, "check", &json!({"card":id,"done":true})).unwrap();
		let after = closed(&mut files, &path, "read", &json!({})).unwrap();
		assert_eq!(after["lanes"][1]["cards"][0]["id"], id);
		let disk = std::fs::read_to_string(&path).unwrap();
		assert!(disk.starts_with("\u{feff}# Keep\r\n"));
		assert!(disk.contains("- [x] A\r\n"));
		assert!(!disk.replace("\r\n", "").contains('\n'));
		std::fs::write(&path, "## Todo\n- [ ] Different\n").unwrap();
		assert!(closed(&mut files, &path, "remove", &json!({"card":id})).is_err());
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "## Todo\n- [ ] Different\n");
		std::fs::remove_file(&path).unwrap();

		let card =
			closed(&mut files, &path, "add", &json!({"lane":"Doing","text":"New file"})).unwrap();
		assert!(std::fs::read_to_string(&path).unwrap().contains("New file"));
		closed(&mut files, &path, "remove", &json!({"card":card})).unwrap();
		std::fs::remove_file(&path).unwrap();
	}
}
