//! Display formats and conditional formats of browsed columns.
//!
//! A **display format** is an SQL expression a column is selected through
//! (`datetime("t", 'unixepoch')`), set from DB4S's presets ([`PRESETS`]) or
//! typed by the user ([`check_custom`] vets it);
//! [`crate::sqlite::query::Query`] selects and filters through it.
//!
//! A **conditional format** ([`CondFormat`]) colors and styles the cells of
//! a column (or, as a row-id format, of a row) whose value matches a
//! filter in the [`crate::sqlite::filter`] grammar. A column's formats are
//! tried in order and the first match wins ([`add_to`] keeps DB4S's order);
//! [`CondFormat::matches`] answers most conditions in Rust and
//! [`CondFormat::matches_in`] asks SQLite for the rest, as DB4S always did.

use serde::{Deserialize, Serialize};

#[cfg(native)]
use crate::sqlite::{
	conn::{Conn, Source},
	ident::ObjectId,
};
use crate::sqlite::{filter::Condition, ident};

/// One predefined display format: a key (stored nowhere, but stable), the
/// label of DB4S's format menu and the expression it puts around a column.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
	/// Stable key (`epoch`, `hex`…).
	pub key:   &'static str,
	/// The menu label.
	label_key: &'static str,
	/// The menu group; a separator goes between groups.
	pub group: u8,
	/// Builds the expression from the quoted column.
	build:     fn(&str) -> String,
}

impl Preset {
	/// The menu label.
	pub fn label(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.label_key)
	}

	/// The expression for `column` (a column name, quoted here).
	pub fn expr(&self, column: &str) -> String {
		(self.build)(&ident::quote(column))
	}
}

impl PartialEq for Preset {
	fn eq(&self, other: &Self) -> bool {
		self.key == other.key
	}
}

/// The key of the plain column (no display format).
pub const DEFAULT: &str = "default";

/// The key of a user-typed expression.
pub const CUSTOM: &str = "custom";

/// The menu label of [`DEFAULT`].
pub fn default_label() -> std::borrow::Cow<'static, str> {
	aiden_i18n::tr!("display.default")
}

/// The menu label of [`CUSTOM`].
pub fn custom_label() -> std::borrow::Cow<'static, str> {
	aiden_i18n::tr!("display.custom")
}

macro_rules! preset {
	($key:literal, $label:literal, $group:literal, | $c:ident | $body:expr) => {
		Preset { key: $key, label_key: $label, group: $group, build: |$c: &str| $body }
	};
}

/// DB4S's display formats in menu order (`ColumnDisplayFormatDialog`).
///
/// They sit between [`DEFAULT`] (first, group 0) and [`CUSTOM`] (last, with
/// JSON). The expressions are DB4S's, byte for byte, so formats saved by DB4S
/// are recognized ([`recognize`]).
pub const PRESETS: [Preset; 21] = [
	preset!("decimal", "display_preset.decimal_number", 1, |c| format!("printf('%d', {c})")),
	preset!("exponent", "display_preset.exponent_notation", 1, |c| format!("printf('%e', {c})")),
	preset!("hexblob", "display_preset.hex_blob", 1, |c| format!("hex({c})")),
	preset!("hex", "display_preset.hex_number", 1, |c| format!("printf('0x%x', {c})")),
	preset!("octal", "display_preset.octal_number", 1, |c| format!("printf('%o', {c})")),
	preset!("round", "display_preset.round_number", 1, |c| format!("round({c})")),
	preset!("appleDate", "display_preset.apple_nsdate_to_date", 2, |c| format!(
		"datetime('2001-01-01', {c} || ' seconds')"
	)),
	preset!("javaEpoch", "display_preset.java_epoch_milliseconds_to_date", 2, |c| {
		format!("strftime('%Y-%m-%d %H:%M:%S.', {c}/1000, 'unixepoch') || ({c}%1000)")
	}),
	preset!("dotNetTicks", "display_preset.net_datetime_ticks_to_date", 2, |c| {
		format!("datetime({c} / 10000000 - 62135596800, 'unixepoch')")
	}),
	preset!("julian", "display_preset.julian_day_to_date", 2, |c| format!("datetime({c})")),
	preset!("epoch", "display_preset.unix_epoch_to_date", 2, |c| format!(
		"datetime({c}, 'unixepoch')"
	)),
	preset!("epochLocalTime", "display_preset.unix_epoch_to_local_time", 2, |c| format!(
		"datetime({c}, 'unixepoch', 'localtime')"
	)),
	preset!("webkitEpoch", "display_preset.webkit_chromium_epoch_to_date", 2, |c| {
		format!("datetime({c} / 1e6 - 11644473600, 'unixepoch')")
	}),
	preset!("webkitEpochLocalTime", "display_preset.webkit_chromium_epoch_to_local_time", 2, |c| {
		format!("datetime({c} / 1e6 - 11644473600, 'unixepoch', 'localtime')")
	}),
	preset!("winDate", "display_preset.windows_date_to_date", 2, |c| format!(
		"datetime('1899-12-30', {c} || ' days')"
	)),
	preset!("ddmmyyyyDate", "display_preset.date_as_dd_mm_yyyy", 2, |c| format!(
		"strftime('%d/%m/%Y', {c})"
	)),
	preset!("lower", "display_preset.lower_case", 3, |c| format!("lower({c})")),
	preset!("upper", "display_preset.upper_case", 3, |c| format!("upper({c})")),
	preset!("guid", "display_preset.binary_guid_to_text", 4, |c| {
		format!(
			"substr(hex({c}), 7, 2) || substr(hex({c}), 5, 2) || substr(hex({c}), 3, 2) || \
			 substr(hex({c}), 1, 2) || '-' || substr(hex({c}), 11, 2) || substr(hex({c}), 9, 2) || \
			 '-' || substr(hex({c}), 15, 2) || substr(hex({c}), 13, 2) || '-' || substr(hex({c}), \
			 17, 4) || '-' || substr(hex({c}), 21, 12)"
		)
	}),
	preset!("geomToSVG", "display_preset.spatialite_geometry_to_svg", 4, |c| {
		format!(
			"'<svg xmlns=\"http://www.w3.org/2000/svg\">'\n|| '<path d=\"'\n|| AsSVG(\n        \
			 ScaleCoords(\n            ST_Translate({c}, -St_MinX({c}), -St_MaxY({c}), 0)\n        , \
			 639 / (MAX(St_MaxX({c}) - St_MinX({c}), St_MaxY({c}) - St_MinY({c}))))\n   , 1, 5)\n|| \
			 '\" stroke=\"darkblue\" fill=\"#b5cfed\" stroke-width=\"1\"/>'\n|| '</svg>'"
		)
	}),
	preset!("json", "display_preset.json", 5, |c| format!("json({c})")),
];

/// The preset with `key`.
pub fn preset(key: &str) -> Option<&'static Preset> {
	PRESETS.iter().find(|p| p.key == key)
}

/// The expression a format menu entry puts in the editor for `column`
/// (DB4S `updateSqlCode`): [`DEFAULT`] gives the quoted column, a preset
/// its expression; [`CUSTOM`] and unknown keys give `None` (keep what is
/// typed).
pub fn expr_for(key: &str, column: &str) -> Option<String> {
	if key == DEFAULT {
		Some(ident::quote(column))
	} else {
		preset(key).map(|p| p.expr(column))
	}
}

/// A column's display format as the format dialog shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayFormat {
	/// [`DEFAULT`], a preset key or [`CUSTOM`].
	pub key:  &'static str,
	/// The expression (the quoted column for [`DEFAULT`]).
	pub expr: String,
}

impl DisplayFormat {
	/// What is stored for it: empty for [`DEFAULT`] (DB4S
	/// `selectedDisplayFormat`), else the expression.
	pub fn stored(&self) -> &str {
		if self.key == DEFAULT { "" } else { &self.expr }
	}
}

/// Which menu entry a stored format of `column` is: empty is
/// [`DEFAULT`], a preset's exact expression is that preset, anything else
/// [`CUSTOM`].
pub fn recognize(column: &str, stored: &str) -> DisplayFormat {
	if stored.is_empty() {
		return DisplayFormat { key: DEFAULT, expr: ident::quote(column) };
	}
	let key = PRESETS
		.iter()
		.find(|p| p.expr(column) == stored)
		.map_or(CUSTOM, |p| p.key);
	DisplayFormat { key, expr: stored.to_owned() }
}

/// Whether a typed format for `column` is the column itself or applies a
/// function to it (DB4S's shape check before running it).
pub fn custom_shape_ok(column: &str, expr: &str) -> bool {
	let quoted = ident::quote(column);
	if expr == quoted {
		return true;
	}
	let pattern = format!(r"(?is)[a-z]+[a-z_0-9]* *\(.*{}.*\)", regex::escape(&quoted));
	regex::Regex::new(&pattern).is_ok_and(|re| re.is_match(expr))
}

#[cfg(native)]
/// Vets a custom display format of `column` in `table`.
///
/// DB4S `ColumnDisplayFormatDialog::accept`: it must apply a function to the
/// column, and `SELECT expr FROM table LIMIT 1` must run and return one
/// column. The error is the message to show.
pub fn check_custom(
	conn: &Conn,
	table: &ObjectId,
	column: &str,
	expr: &str,
) -> crate::sqlite::Result<()> {
	if !custom_shape_ok(column, expr) {
		return Err(crate::sqlite::Error::Message(aiden_i18n::tr!(
			"display.missing_function",
			column = ident::quote(column)
		)));
	}
	let sql = format!("SELECT {expr} FROM {} LIMIT 1", table.qualified());
	conn.log().push(Source::App, sql.as_str());
	let columns = run_once(conn.raw()?, &sql).map_err(|e| {
		crate::sqlite::Error::Message(aiden_i18n::tr!("display.invalid_sql", error = e.to_string()))
	})?;
	if columns == 1 {
		Ok(())
	} else {
		Err(crate::sqlite::Error::Message(aiden_i18n::tr!(
			"display.column_count",
			columns = columns
		)))
	}
}

#[cfg(native)]
/// Runs `sql` up to its first row and returns its column count.
fn run_once(db: &rusqlite::Connection, sql: &str) -> rusqlite::Result<usize> {
	let mut stmt = db.prepare(sql)?;
	let columns = stmt.column_count();
	stmt.raw_query().next()?;
	Ok(columns)
}

/// How a conditional format aligns text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
	/// Left.
	#[default]
	Left,
	/// Right.
	Right,
	/// Centered.
	Center,
	/// Justified.
	Justify,
}

impl Align {
	/// Every alignment in DB4S's order (its menus and `.sqbpro` numbers).
	pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Center, Self::Justify];

	/// The alignment DB4S stores as `index` (unknown: left).
	pub const fn from_index(index: i32) -> Self {
		match index {
			1 => Self::Right,
			2 => Self::Center,
			3 => Self::Justify,
			_ => Self::Left,
		}
	}

	/// The number DB4S stores for it.
	pub const fn index(self) -> i32 {
		match self {
			Self::Left => 0,
			Self::Right => 1,
			Self::Center => 2,
			Self::Justify => 3,
		}
	}

	/// The menu label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Left => aiden_i18n::tr!("alignment.left"),
			Self::Right => aiden_i18n::tr!("alignment.right"),
			Self::Center => aiden_i18n::tr!("alignment.center"),
			Self::Justify => aiden_i18n::tr!("alignment.justify"),
		}
	}
}

/// One conditional format: cells whose value matches [`Self::filter`]
/// (empty: every cell) take its colors, font and alignment. Persisted in
/// projects; colors are `#rrggbb` strings the UI maps to its own colors.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CondFormat {
	/// The condition in the filter grammar (`>5`, `=NULL`, `foo`).
	pub filter:    String,
	/// Text color.
	pub fg:        String,
	/// Background color.
	pub bg:        String,
	/// Font family (empty: the grid's).
	pub font:      String,
	/// Font size in points (0: the grid's).
	pub size:      f32,
	/// Bold.
	pub bold:      bool,
	/// Italic.
	pub italic:    bool,
	/// Underlined.
	pub underline: bool,
	/// Alignment.
	pub align:     Align,
}

/// What deciding whether a value matches a [`CondFormat`] takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Test {
	/// Every value matches (empty filter).
	All,
	/// No value matches (a filter that filters nothing, like `%`).
	Never,
	/// Matches when this statement returns 1.
	Sql(String),
}

impl CondFormat {
	/// The SQL condition of its filter (DB4S `sqlCondition`), `None` when
	/// it has none.
	pub fn sql_condition(&self, escape: Option<char>) -> Option<String> {
		crate::sqlite::filter::to_sql_condition(&self.filter, escape, None)
	}

	/// How to decide whether a cell showing `value` matches (DB4S
	/// `getMatchingCondFormat`): `SELECT <value> <condition>`, the value
	/// bare when it is a number and the condition has no quotes, else
	/// quoted. NULL and binary cells never take conditional formats; the
	/// grid does not ask for them.
	pub fn test(&self, value: &str, escape: Option<char>) -> Test {
		if self.filter.is_empty() {
			return Test::All;
		}
		let Some(cond) = self.sql_condition(escape) else {
			return Test::Never;
		};
		let left = if value_number(value).is_some() && !cond.contains('\'') {
			value.to_owned()
		} else {
			ident::string(value)
		};
		Test::Sql(format!("SELECT {left} {cond}"))
	}

	/// Whether a cell showing `value` matches, answered without SQLite
	/// when the condition allows (comparisons, ranges, `LIKE`, `NULL`
	/// tests, with SQLite's ordering of numbers before text); `None` when
	/// only SQLite can tell (`REGEXP`, huge integers) — then use
	/// [`Self::matches_in`].
	pub fn matches(&self, value: &str, escape: Option<char>) -> Option<bool> {
		if self.filter.is_empty() {
			return Some(true);
		}
		let Some(cond) = Condition::parse(&self.filter, escape) else {
			return Some(false);
		};
		// DB4S compares the value bare only when the condition has no quote.
		let left = if cond.sql(None).contains('\'') {
			Operand::Text(value)
		} else if let Some(n) = value_number(value) {
			Operand::Number(exact(n)?)
		} else if is_special_number(value) {
			return None;
		} else {
			Operand::Text(value)
		};
		use std::cmp::Ordering::{Equal, Greater, Less};
		Some(match cond.op {
			"IS" => false,
			"IS NOT" => true,
			"LIKE" => {
				let Operand::Text(text) = left else {
					return None;
				};
				like(&cond.val, text, cond.escape)
			},
			"BETWEEN" => {
				let low = right(&cond.val, true)?;
				let high = right(cond.high?, true)?;
				compare(&left, &low) != Less && compare(&left, &high) != Greater
			},
			"REGEXP" => return None,
			op => {
				let ord = compare(&left, &right(&cond.val, cond.bare)?);
				match op {
					"=" => ord == Equal,
					"<>" => ord != Equal,
					"<" => ord == Less,
					">" => ord == Greater,
					"<=" => ord != Greater,
					">=" => ord != Less,
					_ => return None,
				}
			},
		})
	}

	/// Whether a cell showing `value` matches, asking SQLite when Rust
	/// cannot tell ([`Self::matches`]); a failing statement does not
	/// match. Not logged, like DB4S.
	#[cfg(native)]
	pub fn matches_in(&self, conn: &Conn, value: &str, escape: Option<char>) -> bool {
		if let Some(known) = self.matches(value, escape) {
			return known;
		}
		match self.test(value, escape) {
			Test::All => true,
			Test::Never => false,
			Test::Sql(sql) => conn
				.raw()
				.and_then(|db| Ok(db.query_row(&sql, [], |row| row.get::<_, crate::sqlite::Value>(0))?))
				.is_ok_and(|v| v.text() == "1"),
		}
	}

	/// Reads the font of a `.sqbpro` `font` attribute (Qt's
	/// `QFont::toString`, Qt 5 or Qt 6 layout): family, size, bold,
	/// italic, underline.
	pub fn from_qt_font(&mut self, text: &str) {
		let fields: Vec<&str> = text.split(',').collect();
		if let Some(family) = fields.first() {
			(*family).clone_into(&mut self.font);
		}
		if let Some(size) = fields
			.get(1)
			.and_then(|s| s.parse::<f32>().ok())
			.filter(|s| *s > 0.0)
		{
			self.size = size;
		}
		if let Some(weight) = fields.get(4).and_then(|w| w.parse::<i32>().ok()) {
			// Qt 6 writes 16+ fields with weights on the 100–900 scale.
			self.bold = if fields.len() >= 16 {
				weight >= 600
			} else {
				weight >= 63
			};
		}
		if let Some(style) = fields.get(5) {
			self.italic = *style != "0";
		}
		if let Some(underline) = fields.get(6) {
			self.underline = *underline == "1";
		}
	}

	/// The font as `QFont::toString` writes it (Qt 5 layout, which Qt 5
	/// and 6 both read), for the `.sqbpro` `font` attribute.
	pub fn qt_font(&self) -> String {
		format!(
			"{},{},-1,5,{},{},{},0,0,0",
			self.font,
			self.size,
			if self.bold { 75 } else { 50 },
			u8::from(self.italic),
			u8::from(self.underline)
		)
	}
}

#[cfg(native)]
/// The first format of a column (or row) a cell showing `value` matches
/// (DB4S `getMatchingCondFormat`); row-id formats are asked before column
/// formats by the caller.
pub fn matching<'a>(
	formats: &'a [CondFormat],
	conn: &Conn,
	value: &str,
	escape: Option<char>,
) -> Option<&'a CondFormat> {
	formats.iter().find(|f| f.matches_in(conn, value, escape))
}

/// Adds `format` to a column's formats the way DB4S orders them.
///
/// This is `addCondFormatToMap`: one with the same condition is replaced in
/// place; otherwise a conditionless format goes last (it applies to every
/// cell, so it must not eclipse the others) and a conditional one first.
pub fn add_to(formats: &mut Vec<CondFormat>, format: CondFormat, escape: Option<char>) {
	let condition = format.sql_condition(escape);
	if let Some(existing) = formats
		.iter_mut()
		.find(|f| f.sql_condition(escape) == condition)
	{
		*existing = format;
	} else if format.filter.is_empty() {
		formats.push(format);
	} else {
		formats.insert(0, format);
	}
}

/// The data palette's solid colors (theme-rbc's light `--data-0…9`: oklch
/// 55% .12), for plot series and anything drawn as a mark.
pub const DATA: [&str; 10] = [
	"#3d73b6", "#ac5346", "#33854a", "#9a6500", "#825ea9", "#00858d", "#a4517b", "#767700",
	"#6568b6", "#00876d",
];

/// The data palette's tints over the light grid.
///
/// `--data-tint-N`: the hue at 16% over white, the backgrounds new
/// conditional formats get in light. Calm enough that the grid's regular text
/// stays readable on them.
pub const TINT_LIGHT: [&str; 10] = [
	"#e0e9f3", "#f2e3e1", "#deebe2", "#efe6d6", "#ebe5f1", "#d6eced", "#f0e3ea", "#e9e9d6",
	"#e6e7f3", "#d6ece8",
];

/// The data palette's tints over the dark grid (the dark `--data-N`,
/// oklch 68% .10, at 16% over the near-black ground).
pub const TINT_DARK: [&str; 10] = [
	"#1a212b", "#291d1b", "#19241b", "#271f15", "#231e29", "#112425", "#281d22", "#212215",
	"#1f202a", "#142420",
];

/// The `n`th format background (wrapping), for the theme's darkness.
/// Formats keep the hex they were created with, so a `.sqbpro` written
/// from them stays readable by DB4S.
pub const fn serial_color(n: usize, dark: bool) -> &'static str {
	let palette = if dark { &TINT_DARK } else { &TINT_LIGHT };
	palette[n % palette.len()]
}

/// A condition's operand as SQLite reads it: bare text is `''` or a
/// number, anything else a string.
fn right(text: &str, bare: bool) -> Option<Operand<'_>> {
	if !bare {
		return Some(Operand::Text(text));
	}
	if text == "''" {
		return Some(Operand::Text(""));
	}
	Some(Operand::Number(exact(crate::sqlite::filter::number(text)?)?))
}

/// A side of a comparison: SQLite orders numbers before text and compares
/// text bytewise.
#[derive(Debug)]
enum Operand<'a> {
	Number(f64),
	Text(&'a str),
}

fn compare(a: &Operand<'_>, b: &Operand<'_>) -> std::cmp::Ordering {
	use std::cmp::Ordering::{Greater, Less};
	match (a, b) {
		(Operand::Number(x), Operand::Number(y)) => x.total_cmp(y),
		(Operand::Number(_), Operand::Text(_)) => Less,
		(Operand::Text(_), Operand::Number(_)) => Greater,
		(Operand::Text(x), Operand::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
	}
}

/// A cell value read as a number the way Qt's `QString::toDouble` does
/// (surrounding blanks allowed), finite only.
fn value_number(text: &str) -> Option<f64> {
	let t = text.trim();
	let digits = t.trim_start_matches(['+', '-']);
	if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
		return None;
	}
	t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Spellings Qt reads as numbers that SQL cannot take bare (`inf`,
/// `nan`): only SQLite knows what such a condition does.
fn is_special_number(text: &str) -> bool {
	let t = text
		.trim()
		.trim_start_matches(['+', '-'])
		.to_ascii_lowercase();
	matches!(t.as_str(), "inf" | "infinity" | "nan")
}

/// `n` when `f64` holds it exactly enough to compare like SQLite's
/// integers (below 2^53).
fn exact(n: f64) -> Option<f64> {
	(n.abs() < 9_007_199_254_740_992.0).then_some(n)
}

/// SQLite's `LIKE`: `%` any run, `_` one character, ASCII letters
/// case-insensitive, `escape` making the next character literal.
fn like(pattern: &str, text: &str, escape: Option<char>) -> bool {
	let pattern: Vec<char> = pattern.chars().collect();
	let text: Vec<char> = text.chars().collect();
	like_at(&pattern, &text, escape)
}

fn like_at(pattern: &[char], text: &[char], escape: Option<char>) -> bool {
	let (mut p, mut t) = (0, 0);
	// Backtracking point for the last `%`: (pattern after it, text index).
	let mut star: Option<(usize, usize)> = None;
	while t < text.len() {
		let step = match pattern.get(p) {
			Some('%') => {
				star = Some((p + 1, t));
				p += 1;
				continue;
			},
			Some(&c) if Some(c) == escape => pattern
				.get(p + 1)
				.filter(|&&lit| same(lit, text[t]))
				.map(|_| 2),
			Some('_') => Some(1),
			Some(&c) => same(c, text[t]).then_some(1),
			None => None,
		};
		match (step, star) {
			(Some(n), _) => {
				p += n;
				t += 1;
			},
			(None, Some((sp, st))) => {
				p = sp;
				t = st + 1;
				star = Some((sp, st + 1));
			},
			(None, None) => return false,
		}
	}
	pattern[p..].iter().all(|&c| c == '%')
}

const fn same(a: char, b: char) -> bool {
	a == b || (a.is_ascii() && a.eq_ignore_ascii_case(&b))
}

#[cfg(test)]
mod tests {
	use rusqlite::Connection;

	use super::{
		Align, CUSTOM, CondFormat, DEFAULT, PRESETS, Test, add_to, custom_shape_ok, expr_for, like,
		preset, recognize, run_once,
	};

	fn format(filter: &str) -> CondFormat {
		CondFormat { filter: filter.into(), ..CondFormat::default() }
	}

	#[test]
	fn presets_build_db4s_expressions() {
		assert_eq!(PRESETS.len(), 21);
		assert_eq!(expr_for("epoch", "t").as_deref(), Some(r#"datetime("t", 'unixepoch')"#));
		assert_eq!(expr_for(DEFAULT, "a\"b").as_deref(), Some(r#""a""b""#));
		assert_eq!(expr_for(CUSTOM, "t"), None);
		assert_eq!(
			expr_for("javaEpoch", "ms").as_deref(),
			Some(r#"strftime('%Y-%m-%d %H:%M:%S.', "ms"/1000, 'unixepoch') || ("ms"%1000)"#)
		);
		assert_eq!(recognize("t", "").key, DEFAULT);
		assert_eq!(recognize("t", r#"hex("t")"#).key, "hexblob");
		assert_eq!(recognize("t", r#"hex("t") || 'x'"#).key, CUSTOM);
		assert_eq!(recognize("t", "").stored(), "");
	}

	#[test]
	fn presets_run_in_sqlite() {
		let db = Connection::open_in_memory().unwrap();
		db.execute_batch(
			"CREATE TABLE t(n, ms, g, s, j);
			 INSERT INTO t VALUES (255, 1700000000123, X'33221100554477668899AABBCCDDEEFF', 'MiXed', \
			 2460000.5);",
		)
		.unwrap();
		let eval = |key: &str, column: &str| -> String {
			let sql = format!("SELECT {} FROM t", preset(key).unwrap().expr(column));
			db.query_row(&sql, [], |r| r.get::<_, crate::sqlite::Value>(0))
				.unwrap()
				.text()
				.into_owned()
		};
		assert_eq!(eval("hex", "n"), "0xff");
		assert_eq!(eval("octal", "n"), "377");
		assert_eq!(eval("decimal", "n"), "255");
		assert_eq!(eval("epoch", "n"), "1970-01-01 00:04:15");
		assert_eq!(eval("javaEpoch", "ms"), "2023-11-14 22:13:20.123");
		assert_eq!(eval("julian", "j"), "2023-02-25 00:00:00");
		assert_eq!(eval("guid", "g"), "00112233-4455-6677-8899-AABBCCDDEEFF");
		assert_eq!(eval("upper", "s"), "MIXED");
		assert_eq!(eval("winDate", "n"), "1900-09-11 00:00:00");
		for p in &PRESETS {
			if p.key != "geomToSVG" {
				assert_eq!(
					run_once(&db, &format!("SELECT {} FROM t", p.expr("n"))).unwrap(),
					1,
					"{}",
					p.key
				);
			}
		}
	}

	#[test]
	fn custom_formats_must_call_a_function_on_the_column() {
		assert!(custom_shape_ok("t", r#""t""#));
		assert!(custom_shape_ok("t", r#"substr("t", 1, 3)"#));
		assert!(custom_shape_ok("t", "COALESCE(\n\"t\", 0)"));
		assert!(!custom_shape_ok("t", r#""t" + 1"#));
		assert!(!custom_shape_ok("t", "upper(other)"));
		let db = Connection::open_in_memory().unwrap();
		db.execute_batch("CREATE TABLE t(t)").unwrap();
		assert_eq!(run_once(&db, r#"SELECT upper("t"), 1 FROM t LIMIT 1"#).unwrap(), 2);
		assert!(run_once(&db, r#"SELECT nosuch("t") FROM t LIMIT 1"#).is_err());
	}

	#[test]
	fn add_to_orders_like_db4s() {
		let e = Some('\\');
		let mut formats = Vec::new();
		add_to(&mut formats, format(""), e);
		add_to(&mut formats, format(">5"), e);
		add_to(&mut formats, format("foo"), e);
		let filters: Vec<&str> = formats.iter().map(|f| f.filter.as_str()).collect();
		assert_eq!(filters, ["foo", ">5", ""]);
		// Same condition (`%foo%` is what `foo` means): replaced in place.
		add_to(&mut formats, CondFormat { bold: true, ..format("%foo%") }, e);
		assert_eq!(formats.len(), 3);
		assert!(formats[0].bold);
		assert_eq!(formats[0].filter, "%foo%");
	}

	#[test]
	fn match_tests_are_db4s_statements() {
		let e = Some('\\');
		assert_eq!(format("").test("x", e), Test::All);
		assert_eq!(format("%").test("x", e), Test::Never);
		assert_eq!(format(">5").test("7", e), Test::Sql("SELECT 7 > 5".into()));
		assert_eq!(format(">5").test("abc", e), Test::Sql("SELECT 'abc' > 5".into()));
		assert_eq!(format("=x").test("7", e), Test::Sql("SELECT '7' = 'x'".into()));
	}

	#[test]
	fn rust_matching_agrees_with_sqlite() {
		let db = Connection::open_in_memory().unwrap();
		let e = Some('\\');
		let filters = [
			">5", "<5", ">=5", "<=5", "=5", "<>5", "1~10", "=abc", "<>abc", ">abc", "<b", "foo",
			"%oo", "F_o", "=NULL", "<>NULL", "=''", "<>''", r"a\%b", "2.5~3", ">-1e2", "=5.0",
		];
		let values = [
			"5", "7", "4.5", "-200", "abc", "foo", "FOO", "xfoox", "", "b", "a%b", "axb", " 5", "1e1",
			"2.75",
		];
		for filter in filters {
			let f = format(filter);
			for value in values {
				let Some(fast) = f.matches(value, e) else {
					continue;
				};
				let slow = match f.test(value, e) {
					Test::All => true,
					Test::Never => false,
					Test::Sql(sql) => {
						db.query_row(&sql, [], |r| r.get::<_, crate::sqlite::Value>(0))
							.unwrap()
							.text()
							== "1"
					},
				};
				assert_eq!(fast, slow, "filter {filter:?} value {value:?}");
			}
		}
		assert_eq!(format("/^a/").matches("abc", e), None);
	}

	#[test]
	fn like_follows_sqlite() {
		assert!(like("%a%", "BAnana", None));
		assert!(like("a_c", "abc", None));
		assert!(!like("a_c", "ac", None));
		assert!(like("%", "", None));
		assert!(like(r"100\%", "100%", Some('\\')));
		assert!(!like(r"100\%", "1000", Some('\\')));
		assert!(!like("é", "É", None));
	}

	#[test]
	fn qt_fonts_round_trip() {
		let mut f = CondFormat::default();
		f.from_qt_font("Helvetica,12,-1,5,75,1,1,0,0,0");
		assert_eq!(
			(f.font.as_str(), f.size, f.bold, f.italic, f.underline),
			("Helvetica", 12.0, true, true, true)
		);
		assert_eq!(f.qt_font(), "Helvetica,12,-1,5,75,1,1,0,0,0");
		f.from_qt_font("Menlo,10.5,-1,5,400,0,0,0,0,0,0,0,0,0,0,1");
		assert_eq!((f.size, f.bold, f.italic, f.underline), (10.5, false, false, false));
		assert_eq!(Align::from_index(2), Align::Center);
		assert_eq!(Align::Justify.index(), 3);
		assert_eq!(Align::from_index(9), Align::Left);
	}

	#[test]
	fn cond_formats_serialize() {
		let f = CondFormat {
			filter: ">1".into(),
			fg: "#ff0000".into(),
			align: Align::Right,
			..CondFormat::default()
		};
		let json = serde_json::to_string(&f).unwrap();
		assert!(json.contains("\"align\":\"right\""));
		assert_eq!(serde_json::from_str::<CondFormat>(&json).unwrap(), f);
	}
}
