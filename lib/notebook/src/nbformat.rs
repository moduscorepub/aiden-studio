//! The nbformat 4 notebook model: cells, their sources and outputs, and the
//! metadata Jupyter keeps, read from and written to `.ipynb` JSON exactly as
//! Jupyter writes it.
//!
//! Text fields are held joined (`source`, stream `text`, text MIME data);
//! the file stores them as lists of lines. Metadata Aiden doesn't model is
//! kept verbatim so a round trip loses nothing.

use std::{
	collections::{BTreeMap, HashSet},
	fmt::Write as _,
	hash::{BuildHasher, Hasher, RandomState},
	sync::atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use aiden_filetype::mime;
use web_time::{SystemTime, UNIX_EPOCH};

use crate::media;

/// A whole notebook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notebook {
	/// Major format version (always 4 once read).
	pub nbformat:       u32,
	/// Minor format version (4.5 adds cell ids).
	pub nbformat_minor: u32,
	/// Notebook metadata (`kernelspec`, `language_info`, anything else).
	pub metadata:       Map<String, Value>,
	/// The cells, in order.
	pub cells:          Vec<Cell>,
}

/// What a cell holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellKind {
	/// Python source run by the kernel.
	Code,
	/// Markdown rendered in place.
	Markdown,
	/// Raw text passed through untouched (nbconvert's `raw_mimetype`).
	Raw,
}

/// One cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
	/// Its nbformat 4.5 id (unique in the notebook).
	pub id:              String,
	/// Code, Markdown or raw.
	pub kind:            CellKind,
	/// The source, joined.
	pub source:          String,
	/// Cell metadata (`tags`, `collapsed`, `scrolled`, `jupyter`,
	/// `execution`, anything else).
	pub metadata:        Map<String, Value>,
	/// Markdown and raw cells' attachments: name → MIME bundle.
	pub attachments:     Option<BTreeMap<String, MimeBundle>>,
	/// A code cell's execution count (`None`: never run, or cleared).
	pub execution_count: Option<u32>,
	/// A code cell's outputs.
	pub outputs:         Vec<Output>,
}

/// One output of a code cell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
	/// Text the cell printed.
	Stream {
		/// Which stream.
		name: Stream,
		/// The text, joined, carriage returns and backspaces already applied.
		text: String,
	},
	/// Rich data the cell displayed (`display()`).
	DisplayData {
		/// The representations, by MIME type.
		data:       MimeBundle,
		/// Output metadata (per-MIME sizes, `needs_background`, …).
		metadata:   Map<String, Value>,
		/// The transient display id later updates address (never saved).
		display_id: Option<String>,
	},
	/// The value of the cell's last expression (`Out[n]`).
	ExecuteResult {
		/// The execution count it belongs to.
		count:    Option<u32>,
		/// The representations, by MIME type.
		data:     MimeBundle,
		/// Output metadata.
		metadata: Map<String, Value>,
	},
	/// An exception the cell raised.
	Error {
		/// The exception's class name.
		ename:     String,
		/// Its message.
		evalue:    String,
		/// The formatted traceback, one entry per frame block (ANSI colored).
		traceback: Vec<String>,
	},
}

/// A stream's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Stream {
	/// `stdout`.
	Stdout,
	/// `stderr`.
	Stderr,
}

/// Representations of one value by MIME type: text types hold JSON
/// strings (joined), JSON types (`application/json`, `application/*+json`)
/// hold their JSON value, binary types hold base64 strings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MimeBundle(pub BTreeMap<String, Value>);

/// The minor version this crate writes (4.5: cell ids).
const MINOR: u32 = 5;

/// Notebook metadata nbformat treats as transient: dropped on read and write.
const NOTEBOOK_TRANSIENT: &[&str] = &["orig_nbformat", "orig_nbformat_minor", "signature"];

/// Cell metadata nbformat treats as transient.
const CELL_TRANSIENT: &[&str] = &["trusted"];

/// Why a notebook could not be read.
#[derive(Debug)]
pub enum Error {
	/// The file is not JSON.
	Json(serde_json::Error),
	/// JSON that is not a notebook.
	Format(String),
	/// A major format version other than 3 or 4.
	Version(u32),
}

impl std::fmt::Display for Error {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::Json(error) => {
				f.write_str(&aiden_i18n::tr!("format.not_json", error = error.to_string()))
			},
			Self::Format(message) => {
				f.write_str(&aiden_i18n::tr!("format.not_notebook", message = message))
			},
			Self::Version(version) => {
				f.write_str(&aiden_i18n::tr!("format.unsupported_version", version = *version))
			},
		}
	}
}

impl std::error::Error for Error {
	fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
		match self {
			Self::Json(error) => Some(error),
			_ => None,
		}
	}
}

impl From<serde_json::Error> for Error {
	fn from(error: serde_json::Error) -> Self {
		Self::Json(error)
	}
}

/// A [`Error::Format`].
fn format(message: impl Into<String>) -> Error {
	Error::Format(message.into())
}

impl Default for Notebook {
	fn default() -> Self {
		Self::new()
	}
}

impl Notebook {
	/// A new nbformat 4.5 notebook for Python 3 holding one empty code cell.
	pub fn new() -> Self {
		let mut kernelspec = Map::new();
		kernelspec.insert("display_name".into(), "Python 3".into());
		kernelspec.insert("language".into(), "python".into());
		kernelspec.insert("name".into(), "python3".into());
		let mut language_info = Map::new();
		language_info.insert("name".into(), "python".into());
		let mut metadata = Map::new();
		metadata.insert("kernelspec".into(), Value::Object(kernelspec));
		metadata.insert("language_info".into(), Value::Object(language_info));
		Self { nbformat: 4, nbformat_minor: MINOR, metadata, cells: vec![Cell::new(CellKind::Code)] }
	}

	/// Reads `.ipynb` JSON: nbformat 4.x as is, 3.x upgraded the way
	/// nbformat's `v4.convert.upgrade` does. Split lines are joined, transient
	/// metadata (`orig_nbformat`, `signature`, cell `trusted`) dropped and
	/// missing optional fields defaulted. Cells get ids where they have none
	/// (every cell when the file predates 4.5, as nbformat's upgrade does), and
	/// the minor version is raised to 5.
	pub fn parse(json: &str) -> Result<Self, Error> {
		let Value::Object(root) = serde_json::from_str::<Value>(json)? else {
			return Err(format(aiden_i18n::tr!("format.invalid_root")));
		};
		let major = root
			.get("nbformat")
			.ok_or_else(|| format(aiden_i18n::tr!("format.missing_version")))?;
		let major = uint(major).ok_or_else(|| format(aiden_i18n::tr!("format.invalid_version")))?;
		match major {
			4 => v4(root),
			3 => v3(root),
			other => Err(Error::Version(other)),
		}
	}

	/// The notebook as Jupyter writes it, byte for byte: `nbformat.writes`
	/// (keys sorted at every level, one-space indent, non-ASCII kept, text
	/// split into lines the way nbformat splits it) plus a final newline.
	/// Cells without an id get a fresh one; the minor version is at least 5.
	pub fn to_json(&self) -> String {
		let mut out = String::with_capacity(4096);
		let mut root = Obj::open(&mut out, 0);
		root.key("cells");
		let mut cells = Arr::open(root.out, 1);
		for cell in &self.cells {
			cells.item();
			write_cell(cells.out, cell, 2);
		}
		cells.close();
		root.key("metadata");
		write_map(root.out, &self.metadata, 1, NOTEBOOK_TRANSIENT);
		root.key("nbformat");
		let _ = write!(root.out, "{}", self.nbformat);
		root.key("nbformat_minor");
		let _ = write!(root.out, "{}", self.nbformat_minor.max(MINOR));
		root.close();
		out.push('\n');
		out
	}
}

impl Cell {
	/// An empty cell of `kind` with a fresh id.
	pub fn new(kind: CellKind) -> Self {
		Self {
			id: new_cell_id(),
			kind,
			source: String::new(),
			metadata: Map::new(),
			attachments: None,
			execution_count: None,
			outputs: Vec::new(),
		}
	}
}

impl CellKind {
	/// The nbformat `cell_type`.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Code => "code",
			Self::Markdown => "markdown",
			Self::Raw => "raw",
		}
	}
}

impl Stream {
	/// The stream's nbformat `name`.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Stdout => "stdout",
			Self::Stderr => "stderr",
		}
	}
}

impl MimeBundle {
	/// The raw value stored for `mime`.
	pub fn get(&self, mime: &str) -> Option<&Value> {
		self
			.0
			.get(mime)
			.or_else(|| self.best(&[mime]).and_then(|key| self.0.get(key)))
	}

	/// The text stored for `mime`: a string, or a list of strings joined.
	/// `None` when absent or not text.
	pub fn text(&self, mime: &str) -> Option<String> {
		match self.get(mime)? {
			Value::String(text) => Some(text.clone()),
			Value::Array(lines) => lines.iter().map(Value::as_str).collect(),
			_ => None,
		}
	}

	/// The first MIME type of `order` this bundle holds.
	pub fn best(&self, order: &[&str]) -> Option<&str> {
		media::preferred_key(self.0.keys().map(String::as_str), order)
	}
}

/// A fresh cell id: eight lowercase hex digits from std's per-process random
/// hasher keys, a counter and the clock.
pub fn new_cell_id() -> String {
	static COUNTER: AtomicU64 = AtomicU64::new(0);
	let mut hasher = RandomState::new().build_hasher();
	hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
	hasher.write_u128(
		SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or_default(|d| d.as_nanos()),
	);
	format!("{:08x}", hasher.finish() >> 32)
}

/// Whether `id` matches nbformat 4.5's cell id pattern
/// (`^[a-zA-Z0-9-_]+$`, at most 64 characters).
fn valid_id(id: &str) -> bool {
	(1..=64).contains(&id.len())
		&& id
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `text` split as Python's `str.splitlines(True)`: each line keeps its
/// terminator, which is `\r\n` or any one of `\n \r \v \f \x1c \x1d \x1e
/// \x85 \u2028 \u2029`.
pub(crate) fn split_lines(text: &str) -> impl Iterator<Item = &str> {
	let mut rest = text;
	std::iter::from_fn(move || {
		if rest.is_empty() {
			return None;
		}
		let mut chars = rest.char_indices();
		let end = loop {
			match chars.next() {
				None => break rest.len(),
				Some((i, '\r')) => {
					break if rest[i + 1..].starts_with('\n') {
						i + 2
					} else {
						i + 1
					};
				},
				Some((_, c)) if is_line_break(c) => break chars.offset(),
				Some(_) => {},
			}
		};
		let (line, tail) = rest.split_at(end);
		rest = tail;
		Some(line)
	})
}

/// Whether `c` ends a line for Python's `str.splitlines` (`\r` aside).
const fn is_line_break(c: char) -> bool {
	matches!(
		c,
		'\n'
			| '\r'
			| '\u{b}'
			| '\u{c}'
			| '\u{1c}'
			| '\u{1d}'
			| '\u{1e}'
			| '\u{85}'
			| '\u{2028}'
			| '\u{2029}'
	)
}

/// A line from [`split_lines`] without its terminator.
pub(crate) fn line_content(line: &str) -> &str {
	if let Some(line) = line.strip_suffix("\r\n") {
		return line;
	}
	match line.chars().next_back() {
		Some(c) if is_line_break(c) => &line[..line.len() - c.len_utf8()],
		_ => line,
	}
}

// ---------------------------------------------------------------------------
// Reading

/// A JSON number as a `u32`.
fn uint(value: &Value) -> Option<u32> {
	value.as_u64().and_then(|v| u32::try_from(v).ok())
}

/// An object field (`what` names it in errors); absent or `null` is empty.
fn object(value: Option<Value>, what: &str) -> Result<Map<String, Value>, Error> {
	match value {
		None | Some(Value::Null) => Ok(Map::new()),
		Some(Value::Object(map)) => Ok(map),
		Some(_) => {
			Err(format(aiden_i18n::tr!("format.expected_object", what = aiden_i18n::tr!(what))))
		},
	}
}

/// A text field stored as a string or a list of strings; absent or `null` is
/// empty.
fn joined(value: Option<Value>, what: &str) -> Result<String, Error> {
	match value {
		None | Some(Value::Null) => Ok(String::new()),
		Some(Value::String(text)) => Ok(text),
		Some(Value::Array(lines)) => lines
			.iter()
			.map(Value::as_str)
			.collect::<Option<String>>()
			.ok_or_else(|| {
				format(aiden_i18n::tr!("format.expected_string_line", what = aiden_i18n::tr!(what)))
			}),
		Some(_) => {
			Err(format(aiden_i18n::tr!("format.expected_text", what = aiden_i18n::tr!(what))))
		},
	}
}

/// A plain string field; absent or not a string is empty.
fn string(value: Option<Value>) -> String {
	match value {
		Some(Value::String(text)) => text,
		_ => String::new(),
	}
}

/// An execution count: absent or `null` is `None`.
fn count(value: Option<&Value>) -> Result<Option<u32>, Error> {
	match value {
		None | Some(Value::Null) => Ok(None),
		Some(value) => uint(value)
			.map(Some)
			.ok_or_else(|| format(aiden_i18n::tr!("format.invalid_count"))),
	}
}

/// A MIME bundle with its split text joined (JSON types left alone).
fn bundle(data: Map<String, Value>) -> MimeBundle {
	MimeBundle(
		data
			.into_iter()
			.map(|(mime, value)| {
				let value = match value {
					Value::Array(lines)
						if !mime::is_json(&mime) && lines.iter().all(Value::is_string) =>
					{
						Value::String(lines.iter().filter_map(Value::as_str).collect())
					},
					value => value,
				};
				(mime, value)
			})
			.collect(),
	)
}

/// A stream name (`stdout` unless `stderr`).
fn stream_name(value: Option<&Value>) -> Stream {
	match value.and_then(Value::as_str) {
		Some("stderr") => Stream::Stderr,
		_ => Stream::Stdout,
	}
}

/// Gives every cell a valid id unique in the notebook; `all` replaces every
/// id (files older than 4.5).
fn assign_ids(cells: &mut [Cell], all: bool) {
	let mut seen = HashSet::with_capacity(cells.len());
	for cell in cells {
		if all {
			cell.id.clear();
		}
		while !valid_id(&cell.id) || seen.contains(&cell.id) {
			cell.id = new_cell_id();
		}
		seen.insert(cell.id.clone());
	}
}

/// An nbformat 4 notebook.
fn v4(mut root: Map<String, Value>) -> Result<Notebook, Error> {
	let minor = match root.get("nbformat_minor") {
		None => 0,
		Some(minor) => uint(minor).ok_or_else(|| format("nbformat_minor is not a version number"))?,
	};
	let mut metadata = object(root.remove("metadata"), "fields.metadata")?;
	for key in NOTEBOOK_TRANSIENT {
		metadata.remove(*key);
	}
	let cells = match root.remove("cells") {
		None | Some(Value::Null) => Vec::new(),
		Some(Value::Array(cells)) => cells,
		Some(_) => return Err(format(aiden_i18n::tr!("format.invalid_cells"))),
	};
	let mut cells = cells
		.into_iter()
		.map(cell_v4)
		.collect::<Result<Vec<_>, _>>()?;
	assign_ids(&mut cells, minor < MINOR);
	Ok(Notebook { nbformat: 4, nbformat_minor: minor.max(MINOR), metadata, cells })
}

/// One nbformat 4 cell.
fn cell_v4(cell: Value) -> Result<Cell, Error> {
	let Value::Object(mut cell) = cell else {
		return Err(format("a cell is not an object"));
	};
	let kind = match cell.get("cell_type").and_then(Value::as_str) {
		Some("code") => CellKind::Code,
		Some("markdown") => CellKind::Markdown,
		Some("raw") => CellKind::Raw,
		Some(other) => {
			return Err(format(aiden_i18n::tr!(
				"format.unknown_cell_type",
				kind = format!("{other:?}")
			)));
		},
		None => return Err(format("a cell has no cell_type")),
	};
	let source = joined(cell.remove("source"), "fields.a_cell_s_source")?;
	let mut metadata = object(cell.remove("metadata"), "fields.a_cell_s_metadata")?;
	for key in CELL_TRANSIENT {
		metadata.remove(*key);
	}
	let id = string(cell.remove("id"));
	let (attachments, execution_count, outputs) = match kind {
		CellKind::Code => {
			let outputs = match cell.remove("outputs") {
				None | Some(Value::Null) => Vec::new(),
				Some(Value::Array(outputs)) => outputs
					.into_iter()
					.map(output_v4)
					.collect::<Result<Vec<_>, _>>()?,
				Some(_) => return Err(format("a cell's outputs are not a list")),
			};
			(None, count(cell.get("execution_count"))?, outputs)
		},
		CellKind::Markdown | CellKind::Raw => {
			(attachments(cell.remove("attachments"))?, None, Vec::new())
		},
	};
	Ok(Cell { id, kind, source, metadata, attachments, execution_count, outputs })
}

/// A cell's `attachments`: name → MIME bundle.
fn attachments(value: Option<Value>) -> Result<Option<BTreeMap<String, MimeBundle>>, Error> {
	match value {
		None | Some(Value::Null) => Ok(None),
		Some(Value::Object(map)) => map
			.into_iter()
			.map(|(name, data)| match data {
				Value::Object(data) => Ok((name, bundle(data))),
				_ => Err(format(aiden_i18n::tr!(
					"format.invalid_attachment",
					name = format!("{name:?}")
				))),
			})
			.collect::<Result<BTreeMap<_, _>, _>>()
			.map(Some),
		Some(_) => Err(format("a cell's attachments are not an object")),
	}
}

/// One nbformat 4 output.
fn output_v4(output: Value) -> Result<Output, Error> {
	let Value::Object(mut output) = output else {
		return Err(format(aiden_i18n::tr!("format.invalid_output")));
	};
	let Some(Value::String(kind)) = output.remove("output_type") else {
		return Err(format(aiden_i18n::tr!("format.missing_output_type")));
	};
	Ok(match kind.as_str() {
		"stream" => Output::Stream {
			name: stream_name(output.get("name")),
			text: joined(output.remove("text"), "fields.a_stream_s_text")?,
		},
		"display_data" => Output::DisplayData {
			data:       bundle(object(output.remove("data"), "fields.output_data")?),
			metadata:   object(output.remove("metadata"), "fields.output_metadata")?,
			display_id: None,
		},
		"execute_result" => Output::ExecuteResult {
			count:    count(output.get("execution_count"))?,
			data:     bundle(object(output.remove("data"), "fields.output_data")?),
			metadata: object(output.remove("metadata"), "fields.output_metadata")?,
		},
		"error" => Output::Error {
			ename:     string(output.remove("ename")),
			evalue:    string(output.remove("evalue")),
			traceback: traceback(output.remove("traceback"))?,
		},
		other => {
			return Err(format(aiden_i18n::tr!(
				"format.unknown_output_type",
				kind = format!("{other:?}")
			)));
		},
	})
}

/// An error's traceback entries.
fn traceback(value: Option<Value>) -> Result<Vec<String>, Error> {
	match value {
		None | Some(Value::Null) => Ok(Vec::new()),
		Some(Value::Array(lines)) => lines
			.into_iter()
			.map(|line| match line {
				Value::String(line) => Ok(line),
				_ => Err(format("a traceback holds a non-string entry")),
			})
			.collect(),
		Some(_) => Err(format("a traceback is not a list")),
	}
}

/// nbformat 3 output fields stored as lists of lines.
const V3_MULTILINE: &[&str] = &["text", "html", "svg", "latex", "javascript", "json"];

/// Renames nbformat 3 short keys to MIME types (`to_mime_key`).
fn v3_mime_keys(map: &mut Map<String, Value>) {
	for (alias, mime) in media::V3_MIMES {
		if let Some(value) = map.remove(*alias) {
			map.insert((*mime).to_owned(), value);
		}
	}
}

/// An nbformat 3 notebook upgraded to 4.5.
fn v3(mut root: Map<String, Value>) -> Result<Notebook, Error> {
	let mut metadata = object(root.remove("metadata"), "fields.metadata")?;
	for key in NOTEBOOK_TRANSIENT.iter().chain(&["name"]) {
		metadata.remove(*key);
	}
	let mut cells = Vec::new();
	match root.remove("worksheets") {
		None | Some(Value::Null) => {},
		Some(Value::Array(worksheets)) => {
			for sheet in worksheets {
				let Value::Object(mut sheet) = sheet else {
					return Err(format("a worksheet is not an object"));
				};
				match sheet.remove("cells") {
					None | Some(Value::Null) => {},
					Some(Value::Array(list)) => {
						for cell in list {
							cells.push(cell_v3(cell)?);
						}
					},
					Some(_) => return Err(format("a worksheet's cells are not a list")),
				}
			}
		},
		Some(_) => return Err(format(aiden_i18n::tr!("format.invalid_worksheets"))),
	}
	assign_ids(&mut cells, true);
	Ok(Notebook { nbformat: 4, nbformat_minor: MINOR, metadata, cells })
}

/// One nbformat 3 cell upgraded (`upgrade_cell`): headings become Markdown
/// `#` lines, code `input`/`prompt_number`/`collapsed` move to v4's fields.
fn cell_v3(cell: Value) -> Result<Cell, Error> {
	let Value::Object(mut cell) = cell else {
		return Err(format("a cell is not an object"));
	};
	let mut metadata = object(cell.remove("metadata"), "fields.a_cell_s_metadata")?;
	for key in CELL_TRANSIENT {
		metadata.remove(*key);
	}
	let kind = string(cell.remove("cell_type"));
	let mut new = Cell {
		id: String::new(),
		kind: CellKind::Markdown,
		source: String::new(),
		metadata,
		attachments: None,
		execution_count: None,
		outputs: Vec::new(),
	};
	match kind.as_str() {
		"code" => {
			new.kind = CellKind::Code;
			if let Some(collapsed) = cell.remove("collapsed") {
				new.metadata.insert("collapsed".into(), collapsed);
			}
			new.source = joined(cell.remove("input"), "fields.a_cell_s_input")?;
			new.execution_count = count(cell.get("prompt_number"))?;
			new.outputs = match cell.remove("outputs") {
				None | Some(Value::Null) => Vec::new(),
				Some(Value::Array(outputs)) => outputs
					.into_iter()
					.map(output_v3)
					.collect::<Result<Vec<_>, _>>()?,
				Some(_) => return Err(format("a cell's outputs are not a list")),
			};
		},
		"heading" => {
			let level = cell.get("level").and_then(Value::as_u64).unwrap_or(1);
			let text = joined(cell.remove("source"), "fields.a_heading_s_source")?;
			let mut source = "#".repeat(usize::try_from(level).unwrap_or(1));
			source.push(' ');
			for (i, line) in split_lines(&text).enumerate() {
				if i > 0 {
					source.push(' ');
				}
				source.push_str(line_content(line));
			}
			new.source = source;
		},
		"markdown" | "html" => new.source = joined(cell.remove("source"), "fields.a_cell_s_source")?,
		"raw" => {
			new.kind = CellKind::Raw;
			new.source = joined(cell.remove("source"), "fields.a_cell_s_source")?;
		},
		other => {
			return Err(format(aiden_i18n::tr!(
				"format.unknown_cell_type",
				kind = format!("{other:?}")
			)));
		},
	}
	Ok(new)
}

/// One nbformat 3 output upgraded (`upgrade_output`).
fn output_v3(output: Value) -> Result<Output, Error> {
	let Value::Object(mut output) = output else {
		return Err(format(aiden_i18n::tr!("format.invalid_output")));
	};
	for key in V3_MULTILINE {
		if let Some(value @ Value::Array(_)) = output.get(*key) {
			let text = joined(Some(value.clone()), "fields.output_text")?;
			output.insert((*key).to_owned(), Value::String(text));
		}
	}
	let kind = string(output.remove("output_type"));
	Ok(match kind.as_str() {
		"pyout" | "display_data" => {
			let mut metadata = object(output.remove("metadata"), "fields.output_metadata")?;
			v3_mime_keys(&mut metadata);
			let count = if kind == "pyout" {
				count(output.remove("prompt_number").as_ref())?
			} else {
				None
			};
			output.remove("execution_count");
			v3_mime_keys(&mut output);
			if let Some(Value::String(json)) = output.get(aiden_filetype::mime::APPLICATION_JSON) {
				let value = serde_json::from_str::<Value>(json)?;
				output.insert(aiden_filetype::mime::APPLICATION_JSON.into(), value);
			}
			let data = bundle(output);
			if kind == "pyout" {
				Output::ExecuteResult { count, data, metadata }
			} else {
				Output::DisplayData { data, metadata, display_id: None }
			}
		},
		"pyerr" => Output::Error {
			ename:     string(output.remove("ename")),
			evalue:    string(output.remove("evalue")),
			traceback: traceback(output.remove("traceback"))?,
		},
		"stream" => Output::Stream {
			name: stream_name(output.get("stream")),
			text: joined(output.remove("text"), "fields.a_stream_s_text")?,
		},
		other => {
			return Err(format(aiden_i18n::tr!(
				"format.unknown_output_type",
				kind = format!("{other:?}")
			)));
		},
	})
}

// ---------------------------------------------------------------------------
// Writing: Python's `json.dumps(nb, sort_keys=True, indent=1,
// separators=(",", ": "), ensure_ascii=False)`.

/// An object being written; keys must arrive sorted.
struct Obj<'a> {
	out:   &'a mut String,
	depth: usize,
	empty: bool,
}

impl<'a> Obj<'a> {
	/// Opens an object whose closing brace sits at `depth`.
	fn open(out: &'a mut String, depth: usize) -> Self {
		out.push('{');
		Self { out, depth, empty: true }
	}

	/// Starts the next member; its value follows at `depth + 1`.
	fn key(&mut self, key: &str) {
		self.out.push_str(if self.empty { "\n" } else { ",\n" });
		self.empty = false;
		indent(self.out, self.depth + 1);
		write_string(self.out, key);
		self.out.push_str(": ");
	}

	fn close(self) {
		if !self.empty {
			self.out.push('\n');
			indent(self.out, self.depth);
		}
		self.out.push('}');
	}
}

/// An array being written.
struct Arr<'a> {
	out:   &'a mut String,
	depth: usize,
	empty: bool,
}

impl<'a> Arr<'a> {
	/// Opens an array whose closing bracket sits at `depth`.
	fn open(out: &'a mut String, depth: usize) -> Self {
		out.push('[');
		Self { out, depth, empty: true }
	}

	/// Starts the next item; it follows at `depth + 1`.
	fn item(&mut self) {
		self.out.push_str(if self.empty { "\n" } else { ",\n" });
		self.empty = false;
		indent(self.out, self.depth + 1);
	}

	fn close(self) {
		if !self.empty {
			self.out.push('\n');
			indent(self.out, self.depth);
		}
		self.out.push(']');
	}
}

/// One space per level.
fn indent(out: &mut String, depth: usize) {
	out.extend(std::iter::repeat_n(' ', depth));
}

/// A JSON string as Python escapes it with `ensure_ascii=False`.
fn write_string(out: &mut String, text: &str) {
	out.push('"');
	let mut start = 0;
	for (i, c) in text.char_indices() {
		let escape = match c {
			'"' => "\\\"",
			'\\' => "\\\\",
			'\n' => "\\n",
			'\r' => "\\r",
			'\t' => "\\t",
			'\u{8}' => "\\b",
			'\u{c}' => "\\f",
			c if c < ' ' => "",
			_ => continue,
		};
		out.push_str(&text[start..i]);
		if escape.is_empty() {
			let _ = write!(out, "\\u{:04x}", u32::from(c));
		} else {
			out.push_str(escape);
		}
		start = i + c.len_utf8();
	}
	out.push_str(&text[start..]);
	out.push('"');
}

/// A JSON number as Python writes it (floats in `repr` form).
fn write_number(out: &mut String, number: &Number) {
	match number.as_f64() {
		Some(float) if number.is_f64() => write_float(out, float),
		_ => {
			let _ = write!(out, "{number}");
		},
	}
}

/// `float.__repr__`: the shortest round-trip digits, fixed notation for
/// decimal exponents in `-4 < e <= 16`, else `1e-05` / `1.5e+16`.
fn write_float(out: &mut String, float: f64) {
	if float.is_nan() {
		out.push_str("NaN");
		return;
	}
	if float.is_infinite() {
		out.push_str(if float < 0.0 { "-Infinity" } else { "Infinity" });
		return;
	}
	let sci = format!("{float:e}");
	let (mantissa, exponent) = sci.split_once('e').unwrap_or((&sci, "0"));
	let exponent: i32 = exponent.parse().unwrap_or(0);
	let mantissa = match mantissa.strip_prefix('-') {
		Some(rest) => {
			out.push('-');
			rest
		},
		None => mantissa,
	};
	let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
	let point = exponent + 1;
	let count = digits.len();
	if point <= -4 || point > 16 {
		out.push_str(&digits[..1]);
		if digits.len() > 1 {
			out.push('.');
			out.push_str(&digits[1..]);
		}
		let _ =
			write!(out, "e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.unsigned_abs());
	} else if point <= 0 {
		out.push_str("0.");
		out.extend(std::iter::repeat_n('0', usize::try_from(-point).unwrap_or(0)));
		out.push_str(&digits);
	} else if let Ok(point) = usize::try_from(point)
		&& point < count
	{
		out.push_str(&digits[..point]);
		out.push('.');
		out.push_str(&digits[point..]);
	} else {
		out.push_str(&digits);
		out.extend(std::iter::repeat_n(
			'0',
			usize::try_from(point).unwrap_or(0).saturating_sub(count),
		));
		out.push_str(".0");
	}
}

/// Any JSON value, object keys sorted.
fn write_value(out: &mut String, value: &Value, depth: usize) {
	match value {
		Value::Null => out.push_str("null"),
		Value::Bool(true) => out.push_str("true"),
		Value::Bool(false) => out.push_str("false"),
		Value::Number(number) => write_number(out, number),
		Value::String(text) => write_string(out, text),
		Value::Array(items) => {
			let mut array = Arr::open(out, depth);
			for item in items {
				array.item();
				write_value(array.out, item, depth + 1);
			}
			array.close();
		},
		Value::Object(map) => write_map(out, map, depth, &[]),
	}
}

/// An object, keys sorted, leaving out `skip`.
fn write_map(out: &mut String, map: &Map<String, Value>, depth: usize, skip: &[&str]) {
	let mut entries: Vec<(&String, &Value)> = map
		.iter()
		.filter(|(key, _)| !skip.contains(&key.as_str()))
		.collect();
	entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
	let mut object = Obj::open(out, depth);
	for (key, value) in entries {
		object.key(key);
		write_value(object.out, value, depth + 1);
	}
	object.close();
}

/// Text as nbformat's list of lines.
fn write_lines(out: &mut String, text: &str, depth: usize) {
	let mut array = Arr::open(out, depth);
	for line in split_lines(text) {
		array.item();
		write_string(array.out, line);
	}
	array.close();
}

/// A MIME bundle, text types split into lines (`_split_mimebundle`).
fn write_bundle(out: &mut String, bundle: &MimeBundle, depth: usize) {
	let mut object = Obj::open(out, depth);
	for (mime, value) in &bundle.0 {
		object.key(mime);
		match value {
			Value::String(text) if media::splits_lines(mime) => {
				write_lines(object.out, text, depth + 1)
			},
			value => write_value(object.out, value, depth + 1),
		}
	}
	object.close();
}

/// An execution count or `null`.
fn write_count(out: &mut String, count: Option<u32>) {
	match count {
		Some(count) => {
			let _ = write!(out, "{count}");
		},
		None => out.push_str("null"),
	}
}

/// One cell.
fn write_cell(out: &mut String, cell: &Cell, depth: usize) {
	let code = cell.kind == CellKind::Code;
	let mut object = Obj::open(out, depth);
	if !code && let Some(attachments) = &cell.attachments {
		object.key("attachments");
		let mut map = Obj::open(object.out, depth + 1);
		for (name, bundle) in attachments {
			map.key(name);
			write_bundle(map.out, bundle, depth + 2);
		}
		map.close();
	}
	object.key("cell_type");
	write_string(object.out, cell.kind.name());
	if code {
		object.key("execution_count");
		write_count(object.out, cell.execution_count);
	}
	object.key("id");
	if valid_id(&cell.id) {
		write_string(object.out, &cell.id);
	} else {
		write_string(object.out, &new_cell_id());
	}
	object.key("metadata");
	write_map(object.out, &cell.metadata, depth + 1, CELL_TRANSIENT);
	if code {
		object.key("outputs");
		let mut outputs = Arr::open(object.out, depth + 1);
		for output in &cell.outputs {
			outputs.item();
			write_output(outputs.out, output, depth + 2);
		}
		outputs.close();
	}
	object.key("source");
	write_lines(object.out, &cell.source, depth + 1);
	object.close();
}

/// One output.
fn write_output(out: &mut String, output: &Output, depth: usize) {
	let mut object = Obj::open(out, depth);
	match output {
		Output::Stream { name, text } => {
			object.key("name");
			write_string(object.out, name.name());
			object.key("output_type");
			write_string(object.out, "stream");
			object.key("text");
			write_lines(object.out, text, depth + 1);
		},
		Output::DisplayData { data, metadata, .. } => {
			object.key("data");
			write_bundle(object.out, data, depth + 1);
			object.key("metadata");
			write_map(object.out, metadata, depth + 1, &[]);
			object.key("output_type");
			write_string(object.out, "display_data");
		},
		Output::ExecuteResult { count, data, metadata } => {
			object.key("data");
			write_bundle(object.out, data, depth + 1);
			object.key("execution_count");
			write_count(object.out, *count);
			object.key("metadata");
			write_map(object.out, metadata, depth + 1, &[]);
			object.key("output_type");
			write_string(object.out, "execute_result");
		},
		Output::Error { ename, evalue, traceback } => {
			object.key("ename");
			write_string(object.out, ename);
			object.key("evalue");
			write_string(object.out, evalue);
			object.key("output_type");
			write_string(object.out, "error");
			object.key("traceback");
			let mut lines = Arr::open(object.out, depth + 1);
			for line in traceback {
				lines.item();
				write_string(lines.out, line);
			}
			lines.close();
		},
	}
	object.close();
}

#[cfg(test)]
mod tests {
	use super::*;

	const VARIED_IN: &str = include_str!("../tests/fixtures/varied.in.ipynb");
	const VARIED: &str = include_str!("../tests/fixtures/varied.ipynb");
	const V3_IN: &str = include_str!("../tests/fixtures/v3.in.ipynb");
	const V3: &str = include_str!("../tests/fixtures/v3.ipynb");

	/// `input` parsed, given `expected`'s cell ids (fresh ids are random), and
	/// written.
	fn written_with_ids_of(input: &str, expected: &str) -> String {
		let mut nb = Notebook::parse(input).unwrap();
		let reference = Notebook::parse(expected).unwrap();
		assert_eq!(nb.cells.len(), reference.cells.len());
		for (cell, reference) in nb.cells.iter_mut().zip(&reference.cells) {
			assert!(valid_id(&cell.id), "{:?}", cell.id);
			cell.id.clone_from(&reference.id);
		}
		nb.to_json()
	}

	#[test]
	fn jupyter_written_notebooks_round_trip_byte_for_byte() {
		assert_eq!(Notebook::parse(VARIED).unwrap().to_json(), VARIED);
		assert_eq!(Notebook::parse(V3).unwrap().to_json(), V3);
	}

	#[test]
	fn other_layouts_are_written_as_jupyter_writes_them() {
		assert_eq!(written_with_ids_of(VARIED_IN, VARIED), VARIED);
	}

	#[test]
	fn nbformat_3_upgrades_like_nbformat() {
		let nb = Notebook::parse(V3_IN).unwrap();
		assert_eq!((nb.nbformat, nb.nbformat_minor), (4, 5));
		assert_eq!(nb.cells[0].source, "## Old heading");
		assert_eq!(written_with_ids_of(V3_IN, V3), V3);
	}

	#[test]
	fn old_minor_versions_get_fresh_unique_ids() {
		let nb = Notebook::parse(VARIED_IN).unwrap();
		assert_eq!(nb.nbformat_minor, 5);
		let ids: HashSet<&str> = nb.cells.iter().map(|c| c.id.as_str()).collect();
		assert_eq!(ids.len(), nb.cells.len());
	}

	#[test]
	fn missing_invalid_and_duplicate_ids_are_replaced_and_others_kept() {
		let json = r#"{"nbformat": 4, "nbformat_minor": 5, "metadata": {}, "cells": [
			{"cell_type": "markdown", "id": "keep-me_1", "metadata": {}, "source": ""},
			{"cell_type": "markdown", "metadata": {}, "source": ""},
			{"cell_type": "markdown", "id": "keep-me_1", "metadata": {}, "source": ""},
			{"cell_type": "markdown", "id": "bad id!", "metadata": {}, "source": ""}
		]}"#;
		let nb = Notebook::parse(json).unwrap();
		assert_eq!(nb.cells[0].id, "keep-me_1");
		let ids: HashSet<&str> = nb.cells.iter().map(|c| c.id.as_str()).collect();
		assert_eq!(ids.len(), 4);
		assert!(nb.cells.iter().all(|c| valid_id(&c.id)));
	}

	#[test]
	fn missing_optional_fields_default() {
		let json = r#"{"nbformat": 4, "nbformat_minor": 2, "cells": [
			{"cell_type": "code", "source": "x"},
			{"cell_type": "code", "source": "y", "outputs": [{"output_type": "stream", "text": ["a\n", "b"]}]}
		]}"#;
		let nb = Notebook::parse(json).unwrap();
		assert!(nb.metadata.is_empty());
		assert_eq!(nb.cells[0].execution_count, None);
		assert_eq!(nb.cells[1].outputs, vec![Output::Stream {
			name: Stream::Stdout,
			text: "a\nb".into(),
		}]);
		assert!(nb.to_json().contains("\"execution_count\": null,\n"));
	}

	#[test]
	fn bad_input_is_an_error() {
		assert!(matches!(Notebook::parse("{"), Err(Error::Json(_))));
		assert!(matches!(Notebook::parse("[]"), Err(Error::Format(_))));
		assert!(matches!(Notebook::parse(r#"{"nbformat": 2}"#), Err(Error::Version(2))));
		assert!(matches!(
			Notebook::parse(r#"{"nbformat": 4, "nbformat_minor": 5, "cells": [{"cell_type": "x"}]}"#),
			Err(Error::Format(_))
		));
	}

	#[test]
	fn lines_split_like_python_splitlines() {
		let text = "a\r\nb\rc\nd\u{b}e\u{c}f\u{1c}g\u{1d}h\u{1e}i\u{85}j\u{2028}k\u{2029}l\n\nend";
		let lines: Vec<&str> = split_lines(text).collect();
		assert_eq!(lines, [
			"a\r\n",
			"b\r",
			"c\n",
			"d\u{b}",
			"e\u{c}",
			"f\u{1c}",
			"g\u{1d}",
			"h\u{1e}",
			"i\u{85}",
			"j\u{2028}",
			"k\u{2029}",
			"l\n",
			"\n",
			"end"
		]);
		assert_eq!(split_lines("").count(), 0);
		assert_eq!(split_lines("\r").collect::<Vec<_>>(), ["\r"]);
		assert_eq!(line_content("x\r\n"), "x");
		assert_eq!(line_content("x\u{2028}"), "x");
	}

	#[test]
	fn floats_are_written_in_python_repr_form() {
		let cases = [
			(0.1, "0.1"),
			(1e-5, "1e-05"),
			(1e-4, "0.0001"),
			(1e16, "1e+16"),
			(1e15, "1000000000000000.0"),
			(1.5e300, "1.5e+300"),
			(-0.0, "-0.0"),
			(0.0, "0.0"),
			(3.0, "3.0"),
			(123.456, "123.456"),
			(-2.5e-7, "-2.5e-07"),
		];
		for (float, repr) in cases {
			let mut out = String::new();
			write_float(&mut out, float);
			assert_eq!(out, repr);
		}
		// Parsing must land on the nearest double for the repr to come back.
		let json = r#"{"nbformat": 4, "nbformat_minor": 5, "metadata": {"d": 3.6040260791778564, "e": 1E5}, "cells": []}"#;
		let written = Notebook::parse(json).unwrap().to_json();
		assert!(written.contains("\"d\": 3.6040260791778564,\n"), "{written}");
		assert!(written.contains("\"e\": 100000.0\n"), "{written}");
	}

	#[test]
	fn bundle_helpers() {
		let mut map = BTreeMap::new();
		map.insert("text/plain".to_owned(), Value::from(vec!["a\n", "b"]));
		map.insert("image/png".to_owned(), Value::from("AAAA"));
		map.insert("application/json".to_owned(), serde_json::json!({"k": 1}));
		let bundle = MimeBundle(map);
		assert_eq!(bundle.text("text/plain").as_deref(), Some("a\nb"));
		assert_eq!(bundle.text("application/json"), None);
		assert_eq!(bundle.best(&["text/html", "image/png", "text/plain"]), Some("image/png"));
		assert_eq!(bundle.best(&["text/html"]), None);
	}

	#[test]
	fn new_notebooks_are_valid_45() {
		let nb = Notebook::new();
		let back = Notebook::parse(&nb.to_json()).unwrap();
		assert_eq!(back, nb);
		assert_eq!(nb.cells.len(), 1);
		assert_ne!(new_cell_id(), new_cell_id());
	}
}
