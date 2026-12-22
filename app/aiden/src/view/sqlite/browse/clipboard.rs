//! Copy and paste over a data grid's selection (DB4S
//! `ExtendedTableWidget::copyMimeData`, `parseClipboard`, `paste`), as
//! pure functions both grids share.
//!
//! A copy takes the selected cells of the shown columns (hidden ones, the
//! rowid among them, are left out), row by row over the rectangle of the
//! rows and columns touched, so a ragged selection leaves empty cells. It
//! writes tab-separated text and an HTML table (both on the clipboard,
//! the HTML stamped so a paste knows the copy was ours), or, as SQL, one
//! `INSERT INTO t (cols) VALUES (…);` per row: numbers bare, text quoted,
//! blobs as `X'…'`, `NULL`. A single image cell copies as an image. A
//! paste parses tab-separated text (quoted fields with `""` escapes,
//! `LibreOffice`'s SOH for tabs, one trailing line break dropped); an empty
//! field is `NULL`.

use std::{borrow::Cow, fmt::Write as _, ops::Range, sync::LazyLock};

use regex::Regex;
use aiden_db::sqlite::{ObjectId, Value, ident};
use aiden_encoding::base64::{Engine as _, STANDARD};
use aiden_i18n::tr;
use aiden_kit::grid::{Align, CellStyle, GridSelection};

/// What a copy writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copy {
	/// The values (⌘C).
	Plain,
	/// The values under a row of column names (⌘⇧C).
	Headers,
	/// `INSERT` statements (⌥⌘C).
	Sql,
}

/// The stamp in our HTML: a paste that finds it uses the internal buffer
/// (exact values, blobs and `NULL`s) rather than parsing the text.
pub const STAMP: &str = r#"<meta name="generator" content="Aiden">"#;

/// The selected cells as a copy sees them: the rows and shown columns
/// touched, and which (row, column) pairs are really selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
	/// Model rows, ascending.
	pub rows: Vec<usize>,
	/// Model (grid) columns, ascending, hidden ones left out.
	pub cols: Vec<usize>,
	/// The selection, to tell the cells of a ragged one.
	sel:      GridSelection,
}

impl Picked {
	/// Whether cell (`row`, `col`) is selected.
	pub fn contains(&self, row: usize, col: usize) -> bool {
		self.sel.contains(row, col)
	}

	/// How many cells are selected.
	pub fn cells(&self) -> usize {
		self
			.rows
			.iter()
			.map(|&r| self.cols.iter().filter(|&&c| self.contains(r, c)).count())
			.sum()
	}
}

/// The cells of `sel` in shown columns (`hidden` says which are not);
/// `None` when nothing shown is selected.
pub fn pick(sel: &GridSelection, hidden: impl Fn(usize) -> bool) -> Option<Picked> {
	let rows: Vec<usize> = sel.touched_rows().into_iter().flatten().collect();
	let cols: Vec<usize> = sel
		.touched_columns()
		.into_iter()
		.flatten()
		.filter(|&c| !hidden(c))
		.filter(|&c| {
			sel.ranges()
				.iter()
				.any(|r| r.cols.contains(&c) && !r.rows.is_empty())
		})
		.collect();
	(!rows.is_empty() && !cols.is_empty()).then(|| Picked { rows, cols, sel: sel.clone() })
}

/// What a copy reads from the grid: column names and cells.
pub trait Source {
	/// Model column `col`'s name.
	fn name(&self, col: usize) -> Cow<'_, str>;
	/// Cell (`row`, `col`)'s value, when loaded.
	fn value(&self, row: usize, col: usize) -> Option<&Value>;
	/// Whether a value shows as binary.
	fn is_binary(&self, value: &Value) -> bool;
	/// Cell (`row`, `col`)'s look as the grid paints it (font, colors,
	/// emphasis, alignment), copied into its HTML cell as DB4S does;
	/// `None`: a source without per-cell looks.
	fn style(&self, _row: usize, _col: usize) -> Option<CellStyle> {
		None
	}
}

/// `style` as the declarations of an HTML cell's `style` attribute
/// (DB4S `copyMimeData`: font, size, emphasis, colors, alignment).
fn css(style: &CellStyle) -> String {
	let mut out = String::new();
	if let Some(family) = &style.family {
		let _ = write!(out, "font-family:'{}';", family.replace(['\'', '"', ';', '\\'], ""));
	}
	if let Some(size) = style.size {
		let _ = write!(out, "font-size:{size}px;");
	}
	out.push_str(if style.italic {
		"font-style:italic;"
	} else {
		"font-style:normal;"
	});
	out.push_str(if style.bold {
		"font-weight:bold;"
	} else {
		"font-weight:normal;"
	});
	if style.underline {
		out.push_str("text-decoration:underline;");
	}
	let hex = |c: aiden_color::Rgba| {
		let [r, g, b, _] = c.to_rgba8().0;
		format!("#{r:02x}{g:02x}{b:02x}")
	};
	if let Some(bg) = style.bg {
		let _ = write!(out, "background-color:{};", hex(bg));
	}
	if let Some(fg) = style.fg {
		let _ = write!(out, "color:{};", hex(fg));
	}
	if let Some(align) = style.align {
		out.push_str(match align {
			Align::Left => "text-align:left;",
			Align::Center => "text-align:center;",
			Align::Right => "text-align:right;",
		});
	}
	out
}

/// What lands on the clipboard (besides an image, see [`single_image`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
	/// Tab-separated values, or SQL.
	pub text:   String,
	/// The HTML table (not for SQL).
	pub html:   Option<String>,
	/// The values as copied, for a paste back into Aiden (rows of cells;
	/// `None` is `NULL`).
	pub buffer: Vec<Vec<Option<Value>>>,
}

/// The row separator DB4S writes on this platform.
const ROW_SEP: &str = if cfg!(windows) { "\r\n" } else { "\n" };

/// The bytes of the one image cell `picked` holds, if that is what it is
/// (a plain copy of it puts the picture on the clipboard).
pub fn single_image<'a>(picked: &Picked, source: &'a dyn Source) -> Option<&'a [u8]> {
	if picked.cells() != 1 {
		return None;
	}
	let (&row, &col) = (picked.rows.first()?, picked.cols.first()?);
	match source.value(row, col)? {
		Value::Blob(bytes) if aiden_image::Format::sniff(bytes).is_some() => Some(bytes),
		_ => None,
	}
}

/// Copies `picked` (see the module docs); `table` names the `INSERT`'s
/// target.
pub fn copy(picked: &Picked, source: &dyn Source, mode: Copy, table: Option<&ObjectId>) -> Clip {
	let sql = mode == Copy::Sql;
	let mut text = String::new();
	let mut html = format!(
		"<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\"><html><head><meta \
		 http-equiv=\"content-type\" content=\"text/html; \
		 charset=utf-8\"><title></title>{STAMP}<style \
		 type=\"text/css\">br{{mso-data-placement:same-cell;}}</style></head><body><table border=1 \
		 cellspacing=0 cellpadding=2>"
	);
	let mut insert = String::new();
	if sql {
		let target = table.map_or_default(ObjectId::sql);
		let names: Vec<String> = picked
			.cols
			.iter()
			.map(|&c| ident::quote(&source.name(c)))
			.collect();
		insert = format!("INSERT INTO {target} ({}) VALUES (", names.join(", "));
	} else if mode == Copy::Headers {
		let names: Vec<Cow<'_, str>> = picked.cols.iter().map(|&c| source.name(c)).collect();
		text.push_str(&names.join("\t"));
		text.push_str(ROW_SEP);
		html.push_str("<tr><th>");
		let escaped: Vec<Cow<'_, str>> = names.iter().map(|n| escape_html(n)).collect();
		html.push_str(&escaped.join("</th><th>"));
		html.push_str("</th></tr>");
	}
	let mut buffer = Vec::with_capacity(picked.rows.len());
	for &row in &picked.rows {
		let mut line = Vec::with_capacity(picked.cols.len());
		if sql {
			text.push_str(&insert);
		} else {
			html.push_str("<tr>");
		}
		for (i, &col) in picked.cols.iter().enumerate() {
			if i > 0 {
				text.push_str(if sql { ", " } else { "\t" });
			}
			let value = picked
				.contains(row, col)
				.then(|| source.value(row, col))
				.flatten();
			match picked
				.contains(row, col)
				.then(|| source.style(row, col))
				.flatten()
			{
				Some(style) => {
					let _ = write!(html, "<td style=\"{}\">", escape_html(&css(&style)));
				},
				None => html.push_str("<td>"),
			}
			match value {
				None | Some(Value::Null) => {
					if sql {
						text.push_str("NULL");
					}
				},
				Some(v) if !source.is_binary(v) => {
					let shown = v.text();
					if sql {
						text.push_str(&match v {
							Value::Integer(_) | Value::Real(_) => shown.into_owned(),
							_ => ident::string(&shown),
						});
					} else {
						text.push_str(&shown);
						if shown.contains('\n') || shown.contains('\t') {
							let _ = write!(html, "<pre>{}</pre>", escape_html(&shown));
						} else {
							html.push_str(&escape_html(&shown));
						}
					}
				},
				Some(v) if sql => text.push_str(&ident::blob(&v.bytes())),
				Some(v) => {
					// Images embed in the HTML; other binary data copies as
					// nothing (DB4S).
					let bytes = v.bytes();
					if let Some(format) = aiden_image::Format::sniff(&bytes) {
						let mime = format.file_type().mime();
						let _ = write!(
							html,
							"<img src=\"data:{mime};base64,{}\" alt=\"{}\">",
							STANDARD.encode(&bytes),
							escape_html(&tr!("sqlite.browse_clipboard.image")),
						);
					}
				},
			}
			html.push_str("</td>");
			line.push(value.filter(|v| !v.is_null()).cloned());
		}
		if sql {
			text.push_str(");");
		} else {
			html.push_str("</tr>");
		}
		text.push_str(ROW_SEP);
		buffer.push(line);
	}
	html.push_str("</table></body></html>");
	// A single cell is its value alone, without a row separator.
	if picked.cells() == 1 && mode != Copy::Headers {
		text.truncate(text.len() - ROW_SEP.len());
	}
	Clip { text, html: (!sql).then_some(html), buffer }
}

/// `text` with HTML's special characters escaped.
fn escape_html(text: &str) -> Cow<'_, str> {
	if !text.contains(['<', '>', '&', '"', '\'']) {
		return Cow::Borrowed(text);
	}
	let mut out = String::with_capacity(text.len() + 8);
	for c in text.chars() {
		match c {
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'&' => out.push_str("&amp;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&#39;"),
			c => out.push(c),
		}
	}
	Cow::Owned(out)
}

/// Clipboard text as rows of fields (DB4S `parseClipboard`).
///
/// Tabs split fields, line breaks rows; a field in double quotes may hold line
/// breaks, `""` is a quote; SOH is a tab (`LibreOffice`); one trailing line
/// break is dropped. Empty fields are `None` (pasted as `NULL`).
pub fn parse(text: &str) -> Vec<Vec<Option<String>>> {
	static SPLIT: LazyLock<Regex> = LazyLock::new(|| {
		Regex::new("(\"(?:[^\t\"]+|\"\"[^\"]*\"\")*)\"|(\t|\r?\n)").expect("the split pattern parses")
	});
	static QUOTED: LazyLock<Regex> =
		LazyLock::new(|| Regex::new("(?s)\\A\".*\"\\z").expect("the quote pattern parses"));
	let (split, quoted) = (&*SPLIT, &*QUOTED);
	let text = text.strip_suffix('\n').unwrap_or(text);
	let text = text.strip_suffix('\r').unwrap_or(text);
	if text.is_empty() {
		return Vec::new();
	}
	let normalize = |field: &str| -> String {
		let field = if quoted.is_match(field) {
			&field[1..field.len() - 1]
		} else {
			field
		};
		field.replace("\"\"", "\"").replace('\u{1}', "\t")
	};
	let mut rows = vec![Vec::new()];
	let mut offset = 0;
	let mut start = 0;
	while let Some(m) = split.captures_at(text, offset) {
		let whole = m.get(0).expect("a match has its whole");
		let Some(ws) = m.get(2) else {
			// A quoted run: separators inside it don't count.
			offset = whole.end();
			continue;
		};
		let field = &text[start..ws.start()];
		let row = rows.last_mut().expect("there is a row");
		row.push((!field.is_empty()).then(|| normalize(field)));
		if ws.as_str().ends_with('\n') {
			rows.push(Vec::new());
		}
		start = ws.end();
		offset = ws.end();
	}
	let rest = &text[start..];
	rows
		.last_mut()
		.expect("there is a row")
		.push((!rest.is_empty()).then(|| normalize(rest)));
	rows
}

/// Where a paste lands (DB4S `paste`): the cells to write, from the
/// selection's first cell, clamped to the grid; `None` cells write
/// `NULL`. A single value fills every selected cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
	/// (row, column, value) writes, in order.
	pub writes:   Vec<(usize, usize, Option<Value>)>,
	/// The clipboard's shape differs from the selection's (more than one
	/// cell selected): ask first.
	pub mismatch: bool,
}

/// Plans pasting `data` into `bounds` (the selection's bounding rows and
/// shown columns `cols`, in order) of a grid with `rows` rows; `cols`
/// lists the columns a paste walks through (shown ones, in order).
pub fn plan(
	data: &[Vec<Option<Value>>],
	bounds: (Range<usize>, Range<usize>),
	rows: usize,
	cols: &[usize],
) -> Option<Plan> {
	let (sel_rows, sel_cols) = bounds;
	let first = data.first()?;
	let width = first.len();
	if width == 0 {
		return None;
	}
	let start = cols.iter().position(|&c| c >= sel_cols.start)?;
	let walk: Vec<usize> = cols[start..].to_vec();
	let selected: Vec<usize> = walk
		.iter()
		.copied()
		.filter(|c| sel_cols.contains(c))
		.collect();
	if data.len() == 1 && width == 1 {
		let value = first[0].clone();
		let writes = sel_rows
			.flat_map(|r| selected.iter().map(move |&c| (r, c)))
			.map(|(r, c)| (r, c, value.clone()))
			.collect();
		return Some(Plan { writes, mismatch: false });
	}
	let single = sel_rows.len() == 1 && selected.len() == 1;
	let mismatch = !single && (sel_rows.len() != data.len() || selected.len() != width);
	let mut writes = Vec::new();
	for (i, line) in data.iter().enumerate() {
		let row = sel_rows.start + i;
		if row >= rows {
			break;
		}
		for (j, value) in line.iter().enumerate() {
			let Some(&col) = walk.get(j) else {
				break;
			};
			writes.push((row, col, value.clone()));
		}
	}
	Some(Plan { writes, mismatch })
}

/// Selection statistics (DB4S's status line): cells counted, and over
/// their values read as numbers (text that isn't one, `NULL` and blobs
/// count as 0), the sum, average, minimum and maximum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
	/// Cells.
	pub count: usize,
	/// Sum.
	pub sum:   f64,
	/// Minimum.
	pub min:   f64,
	/// Maximum.
	pub max:   f64,
}

impl Stats {
	/// The average.
	pub fn average(&self) -> f64 {
		if self.count == 0 {
			return 0.0;
		}
		#[expect(clippy::cast_precision_loss, reason = "a cell count as a divisor")]
		let n = self.count as f64;
		self.sum / n
	}
}

/// The statistics of `values` (`None` for an empty selection).
pub fn stats<'a>(values: impl IntoIterator<Item = Option<&'a Value>>) -> Option<Stats> {
	let mut out: Option<Stats> = None;
	for value in values {
		let x = value.map_or_default(number);
		out = Some(match out {
			None => Stats { count: 1, sum: x, min: x, max: x },
			Some(s) => {
				Stats { count: s.count + 1, sum: s.sum + x, min: s.min.min(x), max: s.max.max(x) }
			},
		});
	}
	out
}

/// A value as a number the way Qt's `toDouble` reads it (0 when it isn't).
fn number(value: &Value) -> f64 {
	match value {
		Value::Integer(i) => {
			#[expect(clippy::cast_precision_loss, reason = "statistics are doubles, as in DB4S")]
			let f = *i as f64;
			f
		},
		Value::Real(f) => *f,
		Value::Text(t) => t.trim().parse().unwrap_or(0.0),
		Value::Null | Value::Blob(_) => 0.0,
	}
}

/// A statistic as the status line prints it: up to six significant
/// digits, like Qt's default number format.
pub fn number_text(f: f64) -> String {
	if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
		return format!("{f:.0}");
	}
	let s = format!("{f:.6}");
	let s = s.trim_end_matches('0').trim_end_matches('.');
	s.to_owned()
}

#[cfg(test)]
mod tests {
	use std::borrow::Cow;

	use aiden_db::sqlite::{ObjectId, Value};
	use aiden_kit::{
		SelectMode,
		grid::{GridSelection, Pos},
	};

	use super::{Copy, Source, copy, number_text, parse, pick, plan, stats};

	/// A 3 × 3 grid: column 0 is a hidden rowid; row 1 has a NULL and a
	/// blob.
	struct Grid(Vec<Vec<Value>>);

	impl Source for Grid {
		fn name(&self, col: usize) -> Cow<'_, str> {
			Cow::Borrowed(["rowid", "name", "n"][col])
		}

		fn value(&self, row: usize, col: usize) -> Option<&Value> {
			self.0.get(row)?.get(col)
		}

		fn is_binary(&self, value: &Value) -> bool {
			matches!(value, Value::Blob(_))
		}
	}

	fn grid() -> Grid {
		Grid(vec![
			vec![Value::Integer(1), Value::Text("it's".into()), Value::Integer(7)],
			vec![Value::Integer(2), Value::Null, Value::Blob(vec![0, 255])],
			vec![Value::Integer(3), Value::Text("a\tb".into()), Value::Real(1.5)],
		])
	}

	fn select(a: Pos, b: Pos) -> GridSelection {
		let mut sel = GridSelection::new();
		sel.click(a, SelectMode::Replace);
		sel.click(b, SelectMode::Extend);
		sel
	}

	/// [`grid`] whose `n` column paints bold, right-aligned, red on white.
	struct Styled(Grid);

	impl Source for Styled {
		fn name(&self, col: usize) -> Cow<'_, str> {
			self.0.name(col)
		}

		fn value(&self, row: usize, col: usize) -> Option<&Value> {
			self.0.value(row, col)
		}

		fn is_binary(&self, value: &Value) -> bool {
			self.0.is_binary(value)
		}

		fn style(&self, _row: usize, col: usize) -> Option<aiden_kit::grid::CellStyle> {
			let rgb = |r, g, b| aiden_color::Rgba::from(aiden_color::Rgba8([r, g, b, 255]));
			(col == 2).then(|| aiden_kit::grid::CellStyle {
				family: Some("Menlo".into()),
				size: Some(13.0),
				bold: true,
				fg: Some(rgb(255, 0, 0)),
				bg: Some(rgb(255, 255, 255)),
				align: Some(aiden_kit::grid::Align::Right),
				..Default::default()
			})
		}
	}

	#[test]
	fn html_cells_carry_the_look_the_grid_paints() {
		let sel = select(Pos::new(0, 1), Pos::new(0, 2));
		let picked = pick(&sel, |c| c == 0).unwrap();
		let html = copy(&picked, &Styled(grid()), Copy::Plain, None)
			.html
			.unwrap();
		assert!(
			html.contains(
				"<td>it&#39;s</td><td \
				 style=\"font-family:&#39;Menlo&#39;;font-size:13px;font-style:normal;font-weight:\
				 bold;background-color:#ffffff;color:#ff0000;text-align:right;\">7</td>"
			),
			"{html}"
		);
	}

	#[test]
	fn copies_skip_hidden_columns_and_write_tsv_html_and_sql() {
		let sel = select(Pos::new(0, 0), Pos::new(2, 2));
		let picked = pick(&sel, |c| c == 0).unwrap();
		assert_eq!(picked.cols, [1, 2]);
		let clip = copy(&picked, &grid(), Copy::Plain, None);
		assert_eq!(clip.text, "it's\t7\n\t\na\tb\t1.5\n");
		let html = clip.html.unwrap();
		assert!(html.contains(super::STAMP));
		assert!(html.contains("<td>it&#39;s</td><td>7</td>"));
		assert!(html.contains("<td><pre>a\tb</pre></td>"));
		assert_eq!(clip.buffer[1], [None, Some(Value::Blob(vec![0, 255]))]);
		let headers = copy(&picked, &grid(), Copy::Headers, None);
		assert!(headers.text.starts_with("name\tn\n"));
		assert!(
			headers
				.html
				.unwrap()
				.contains("<tr><th>name</th><th>n</th></tr>")
		);
		let sql = copy(&picked, &grid(), Copy::Sql, Some(&ObjectId::main("t")));
		assert_eq!(
			sql.text,
			"INSERT INTO \"t\" (\"name\", \"n\") VALUES ('it''s', 7);\nINSERT INTO \"t\" (\"name\", \
			 \"n\") VALUES (NULL, X'00FF');\nINSERT INTO \"t\" (\"name\", \"n\") VALUES ('a\tb', \
			 1.5);\n"
		);
		assert_eq!(sql.html, None);
	}

	#[test]
	fn a_single_cell_copies_without_a_row_separator_and_ragged_selections_leave_gaps() {
		let mut sel = GridSelection::new();
		sel.click(Pos::new(0, 2), SelectMode::Replace);
		let one = copy(&pick(&sel, |c| c == 0).unwrap(), &grid(), Copy::Plain, None);
		assert_eq!(one.text, "7");
		sel.click(Pos::new(2, 1), SelectMode::Toggle);
		let ragged = copy(&pick(&sel, |c| c == 0).unwrap(), &grid(), Copy::Plain, None);
		assert_eq!(ragged.text, "\t7\na\tb\t\n");
	}

	#[test]
	fn parsing_handles_quotes_soh_empty_fields_and_one_trailing_break() {
		let v = |s: &str| Some(s.to_owned());
		assert_eq!(parse("a\tb\n1\t2\n"), [vec![v("a"), v("b")], vec![v("1"), v("2")]]);
		assert_eq!(parse("a\t\tc"), [vec![v("a"), None, v("c")]]);
		assert_eq!(parse("\"two\nlines\"\tx"), [vec![v("two\nlines"), v("x")]]);
		assert_eq!(parse("\"say \"\"hi\"\"\""), [vec![v("say \"hi\"")]]);
		assert_eq!(parse("a\u{1}b\r\n"), [vec![v("a\tb")]]);
		assert_eq!(parse("a\n\n"), [vec![v("a")], vec![None]]);
		assert!(parse("\n").is_empty());
	}

	#[test]
	fn a_paste_fills_the_selection_with_one_value_else_walks_shown_columns() {
		let t = |s: &str| Some(Value::Text(s.into()));
		let one = plan(&[vec![t("x")]], (0..2, 1..3), 10, &[1, 2]).unwrap();
		assert_eq!(one.writes, [(0, 1, t("x")), (0, 2, t("x")), (1, 1, t("x")), (1, 2, t("x"))]);
		assert!(!one.mismatch);
		let block =
			plan(&[vec![t("a"), t("b"), t("c")], vec![t("d"), None, t("f")]], (9..10, 1..2), 10, &[
				1, 3,
			])
			.unwrap();
		// Clamped to the last row and the shown columns; one cell selected
		// doesn't ask.
		assert_eq!(block.writes, [(9, 1, t("a")), (9, 3, t("b"))]);
		assert!(!block.mismatch);
		let asked = plan(&[vec![t("a"), t("b")]], (0..2, 1..3), 10, &[1, 2]).unwrap();
		assert!(asked.mismatch);
	}

	#[test]
	fn stats_read_values_as_numbers() {
		let values = [Value::Integer(4), Value::Text("x".into()), Value::Real(-1.5), Value::Null];
		let s = stats(values.iter().map(Some)).unwrap();
		assert_eq!((s.count, s.sum, s.min, s.max), (4, 2.5, -1.5, 4.0));
		assert_eq!(number_text(s.average()), "0.625");
		assert_eq!(number_text(3.0), "3");
		assert!(stats(std::iter::empty()).is_none());
	}
}
