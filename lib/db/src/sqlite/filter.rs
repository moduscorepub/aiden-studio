//! The filter grammar of the Browse Data column filters, as SQL.
//!
//! One grammar serves the per-column filters, the global filter's terms and
//! conditional formats (DB4S's `CondFormat::filterToSqlCondition`): a
//! filter text becomes the right-hand side of a condition on a column
//! (`LIKE '%foo%'`, `> 5`, `BETWEEN 1 AND 9`, `IS NULL`, `REGEXP '^a'`),
//! which [`crate::sqlite::query::Query`] joins to the column expression.
//!
//! The filter field's context menu ([`PRESETS`], [`HELPERS`]) and the grid's
//! "Use as filter" menu ([`CellFilter`]) are data here so every UI lists the
//! same entries and writes the same text.
//! [`help`] describes the filter syntax shown beside those menus.

use std::ops::Range;

use crate::sqlite::ident;

/// The grammar as DB4S's filter fields explain it (their "What's This?").
pub fn help() -> std::borrow::Cow<'static, str> {
	aiden_i18n::tr!("filter.help")
}

/// The escape character LIKE filters use unless the user chose another
/// (DB4S's `databrowser/filter_escape` default).
pub const DEFAULT_ESCAPE: char = '\\';

/// The SQL condition (without the column) a filter text stands for.
///
/// `None` when it filters nothing (empty, `%`, `%%`). `escape` is the LIKE
/// escape character from the settings (`None`: no `ESCAPE` clause). Rules, in
/// DB4S's order:
///
/// - `x~y` where both are numbers and `x < y`: `BETWEEN x AND y`;
/// - `>=x`, `<=x`, `<>x` (`<>NULL`: `IS NOT NULL`, `<>''`: `<> ''`), `>x`,
///   `<x`: numbers bare, anything else quoted;
/// - `=x` (`=NULL`: `IS NULL`);
/// - `/re/`: `REGEXP 're'`;
/// - anything else: `LIKE '%x%'`, or `LIKE 'x'` as typed when it has a `%`.
///
/// The browse model calls it for every filter and global term with the
/// table's text `encoding` (DB4S's `filterToSqlCondition(value, encoding)`):
/// quoted operands carry the bytes the table stores ([`ident::string_in`]),
/// so they compare equal to the text the grid decodes. Conditional formats
/// compare decoded text and pass `None`.
pub fn to_sql_condition(
	value: &str,
	escape: Option<char>,
	encoding: Option<&'static encoding_rs::Encoding>,
) -> Option<String> {
	Condition::parse(value, escape).map(|c| c.sql(encoding))
}

/// A filter text read by the grammar: the pieces of its SQL condition,
/// which conditional formats also evaluate without SQLite.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Condition<'a> {
	/// The operator: `LIKE`, `=`, `<>`, `<`, `>`, `<=`, `>=`, `IS`,
	/// `IS NOT`, `REGEXP` or `BETWEEN`.
	pub op:     &'static str,
	/// The operand: written bare when [`Self::bare`], else quoted.
	pub val:    std::borrow::Cow<'a, str>,
	/// A range's upper end (bare).
	pub high:   Option<&'a str>,
	/// Whether [`Self::val`] goes into SQL as is (a number, `NULL`, `''`).
	pub bare:   bool,
	/// The LIKE escape character.
	pub escape: Option<char>,
}

impl<'a> Condition<'a> {
	/// Reads `value` by DB4S's rules ([`to_sql_condition`]).
	pub(crate) fn parse(value: &'a str, escape: Option<char>) -> Option<Self> {
		use std::borrow::Cow;
		if value.is_empty() {
			return None;
		}
		if let Some((low, high)) = range(value) {
			return Some(Self {
				op:     "BETWEEN",
				val:    Cow::Borrowed(low),
				high:   Some(high),
				bare:   true,
				escape: None,
			});
		}
		let mut op = "LIKE";
		let mut val = Cow::Borrowed("");
		let mut numeric = false;
		let mut like_escape = None;
		if let Some(rest) = ["<>", ">=", "<="]
			.iter()
			.find_map(|op| value.strip_prefix(op))
		{
			let two = match &value[..2] {
				"<>" => "<>",
				">=" => ">=",
				_ => "<=",
			};
			if two == "<>" && rest == "NULL" {
				(op, val, numeric) = ("IS NOT", Cow::Borrowed("NULL"), true);
			} else if two == "<>" && rest == "''" {
				(op, val, numeric) = ("<>", Cow::Borrowed("''"), true);
			} else {
				(op, val, numeric) = (two, Cow::Borrowed(rest), is_number(rest));
			}
		} else if let Some(rest) = value.strip_prefix('>') {
			(op, val, numeric) = (">", Cow::Borrowed(rest), is_number(rest));
		} else if let Some(rest) = value.strip_prefix('<') {
			(op, val, numeric) = ("<", Cow::Borrowed(rest), is_number(rest));
		} else if let Some(rest) = value.strip_prefix('=') {
			val = Cow::Borrowed(rest);
			if rest == "NULL" {
				(op, numeric) = ("IS", true);
			} else {
				op = "=";
			}
		} else if let Some(re) = value.strip_circumfix('/', '/').filter(|re| !re.is_empty()) {
			(op, val) = ("REGEXP", Cow::Borrowed(re));
		} else {
			like_escape = escape;
			// Wildcards around what was typed, unless the user placed their own.
			if !value.contains('%') {
				val = Cow::Owned(format!("%{value}%"));
			}
		}
		if val.is_empty() {
			val = Cow::Borrowed(value);
		}
		if val == "%" || val == "%%" {
			return None;
		}
		let bare = numeric || val == "''";
		Some(Self { op, val, high: None, bare, escape: like_escape })
	}

	/// The SQL condition: `op operand [AND high] [ESCAPE 'c']`, a quoted
	/// operand in the table's text `encoding`.
	pub(crate) fn sql(&self, encoding: Option<&'static encoding_rs::Encoding>) -> String {
		let mut sql = String::with_capacity(self.op.len() + self.val.len() + 16);
		sql.push_str(self.op);
		sql.push(' ');
		if self.bare {
			sql.push_str(&self.val);
		} else {
			sql.push_str(&ident::string_in(&self.val, encoding));
		}
		if let Some(high) = self.high {
			sql.push_str(" AND ");
			sql.push_str(high);
		}
		if let Some(c) = self.escape {
			sql.push_str(" ESCAPE ");
			sql.push_str(&ident::string(c.encode_utf8(&mut [0; char::MAX_LEN_UTF8])));
		}
		sql
	}
}

/// The global filter field's text split into terms at spaces (DB4S
/// `TableBrowser`: trimmed, empty parts skipped); each term is a filter of
/// its own that some column must match.
pub fn global_terms(text: &str) -> Vec<String> {
	text
		.split(' ')
		.filter(|t| !t.is_empty())
		.map(str::to_owned)
		.collect()
}

/// `x~y`'s ends (as typed) when both are numbers and `x < y`.
fn range(value: &str) -> Option<(&str, &str)> {
	let (low, high) = value.split_once('~')?;
	let (Some(l), Some(h)) = (number(low), number(high)) else {
		return None;
	};
	(l < h).then_some((low, high))
}

/// Whether filter text is a number SQL can take bare, as Qt's
/// `QString::toFloat` decides (surrounding blanks allowed, within `f32`).
fn is_number(text: &str) -> bool {
	number(text).is_some()
}

/// The number filter text spells, as Qt's `QString::toFloat` reads it;
/// infinities and NaN are refused since SQL cannot take them bare.
pub(crate) fn number(text: &str) -> Option<f64> {
	let text = text.trim();
	let digits = text.trim_start_matches(['+', '-']);
	if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
		return None;
	}
	let n: f64 = text.parse().ok()?;
	(n.is_finite() && n.abs() <= f64::from(f32::MAX)).then_some(n)
}

/// One entry of a filter field's "Set Filter Expression" menu: the text it
/// writes, with an optional `?` placeholder the field selects for typing
/// (DB4S's `setFilterHelper`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Template {
	/// The catalog key for the menu label.
	label_key:       &'static str,
	/// Text before the placeholder (or the whole text without one).
	pub prefix:      &'static str,
	/// Text after the placeholder.
	pub suffix:      &'static str,
	/// Whether a `?` placeholder sits between prefix and suffix.
	pub placeholder: bool,
}

impl Template {
	/// The menu label.
	pub fn label(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.label_key)
	}

	/// The text it writes into the filter field.
	pub fn text(&self) -> String {
		if self.placeholder {
			format!("{}?{}", self.prefix, self.suffix)
		} else {
			self.prefix.to_owned()
		}
	}

	/// The byte range of the placeholder in [`Self::text`], which the field
	/// selects so typing replaces it.
	pub const fn selection(&self) -> Option<Range<usize>> {
		if self.placeholder {
			Some(self.prefix.len()..self.prefix.len() + 1)
		} else {
			None
		}
	}
}

const fn complete(label: &'static str, text: &'static str) -> Template {
	Template { label_key: label, prefix: text, suffix: "", placeholder: false }
}

const fn helper(label: &'static str, prefix: &'static str, suffix: &'static str) -> Template {
	Template { label_key: label, prefix, suffix, placeholder: true }
}

/// The complete filters of the filter field's menu (first group).
pub const PRESETS: [Template; 4] = [
	complete("filter_template.is_null", "=NULL"),
	complete("filter_template.is_not_null", "<>NULL"),
	complete("filter_template.is_empty", "=''"),
	complete("filter_template.is_not_empty", "<>''"),
];

/// The filter field's operator helpers (second group), each leaving a `?`
/// to replace.
pub const HELPERS: [Template; 9] = [
	helper("filter_template.not_containing", "/^((?!", ").)*$/"),
	helper("filter_template.equal_to", "=", ""),
	helper("filter_template.not_equal_to", "<>", ""),
	helper("filter_template.greater_than", ">", ""),
	helper("filter_template.less_than", "<", ""),
	helper("filter_template.greater_or_equal", ">=", ""),
	helper("filter_template.less_or_equal", "<=", ""),
	helper("filter_template.in_range", "?~", ""),
	helper("filter_template.regular_expression", "/", "/"),
];

/// The grid's "Use as filter" actions on a cell (DB4S
/// `ExtendedTableWidget::useAsFilter`), in menu order: Exact first (the
/// top-level "Use as Exact Filter"), the rest in its submenu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CellFilter {
	/// `=value`.
	Exact,
	/// `value` (LIKE), a leading operator character escaped.
	Containing,
	/// `/^((?!value).)*$/`.
	NotContaining,
	/// `<>value`.
	NotEqual,
	/// `>value`.
	Greater,
	/// `<value`.
	Less,
	/// `>=value`.
	GreaterEqual,
	/// `<=value`.
	LessEqual,
	/// `value~`, the upper end left for the user.
	Range,
	/// `/value/`.
	Regexp,
}

impl CellFilter {
	/// Every action in menu order.
	pub const ALL: [Self; 10] = [
		Self::Exact,
		Self::Containing,
		Self::NotContaining,
		Self::NotEqual,
		Self::Greater,
		Self::Less,
		Self::GreaterEqual,
		Self::LessEqual,
		Self::Range,
		Self::Regexp,
	];

	/// The menu label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Exact => aiden_i18n::tr!("filter_cell.use_as_exact_filter"),
			Self::Containing => aiden_i18n::tr!("filter_cell.containing"),
			Self::NotContaining => aiden_i18n::tr!("filter_cell.not_containing"),
			Self::NotEqual => aiden_i18n::tr!("filter_cell.not_equal_to"),
			Self::Greater => aiden_i18n::tr!("filter_cell.greater_than"),
			Self::Less => aiden_i18n::tr!("filter_cell.less_than"),
			Self::GreaterEqual => aiden_i18n::tr!("filter_cell.greater_or_equal"),
			Self::LessEqual => aiden_i18n::tr!("filter_cell.less_or_equal"),
			Self::Range => aiden_i18n::tr!("filter_cell.between_this_and"),
			Self::Regexp => aiden_i18n::tr!("filter_cell.regular_expression"),
		}
	}

	/// The filter text for a cell holding `value` (`None`: NULL, written
	/// `NULL`; empty text is written `''`). `escape` is the LIKE escape
	/// setting, put before a leading `<`, `>`, `=` or `/` for
	/// [`Self::Containing`] so it is not read as an operator. The grid
	/// offers none of these on binary cells.
	pub fn text(self, value: Option<&str>, escape: Option<char>) -> String {
		let mut value = match value {
			None => String::from("NULL"),
			Some("") => String::from("''"),
			Some(text) => text.to_owned(),
		};
		let (prefix, suffix) = match self {
			Self::Exact => ("=", ""),
			Self::Containing => {
				if let Some(e) = escape
					&& value.starts_with(['<', '>', '=', '/'])
				{
					value.insert(0, e);
				}
				("", "")
			},
			Self::NotContaining => ("/^((?!", ").)*$/"),
			Self::NotEqual => ("<>", ""),
			Self::Greater => (">", ""),
			Self::Less => ("<", ""),
			Self::GreaterEqual => (">=", ""),
			Self::LessEqual => ("<=", ""),
			Self::Range => ("", "~"),
			Self::Regexp => ("/", "/"),
		};
		format!("{prefix}{value}{suffix}")
	}
}

#[cfg(test)]
mod tests {
	use super::{CellFilter, DEFAULT_ESCAPE, HELPERS, PRESETS, to_sql_condition};

	fn sql(value: &str) -> Option<String> {
		to_sql_condition(value, Some(DEFAULT_ESCAPE), None)
	}

	#[test]
	fn grammar_examples_translate_as_db4s() {
		assert_eq!(sql("=foo").as_deref(), Some("= 'foo'"));
		assert_eq!(sql(">5").as_deref(), Some("> 5"));
		assert_eq!(sql("<2.5").as_deref(), Some("< 2.5"));
		assert_eq!(sql(">=1e3").as_deref(), Some(">= 1e3"));
		assert_eq!(sql("<=x").as_deref(), Some("<= 'x'"));
		assert_eq!(sql("<>abc").as_deref(), Some("<> 'abc'"));
		assert_eq!(sql("1~9").as_deref(), Some("BETWEEN 1 AND 9"));
		assert_eq!(sql("=NULL").as_deref(), Some("IS NULL"));
		assert_eq!(sql("<>NULL").as_deref(), Some("IS NOT NULL"));
		assert_eq!(sql("=''").as_deref(), Some("= ''"));
		assert_eq!(sql("<>''").as_deref(), Some("<> ''"));
		assert_eq!(sql("/^a/").as_deref(), Some("REGEXP '^a'"));
		assert_eq!(sql("foo").as_deref(), Some(r"LIKE '%foo%' ESCAPE '\'"));
		assert_eq!(sql("%foo").as_deref(), Some(r"LIKE '%foo' ESCAPE '\'"));
	}

	#[test]
	fn empty_and_bare_wildcards_filter_nothing() {
		assert_eq!(sql(""), None);
		assert_eq!(sql("%"), None);
		assert_eq!(sql("%%"), None);
	}

	#[test]
	fn ranges_need_two_increasing_numbers() {
		assert_eq!(sql("9~1").as_deref(), Some(r"LIKE '%9~1%' ESCAPE '\'"));
		assert_eq!(sql("a~b").as_deref(), Some(r"LIKE '%a~b%' ESCAPE '\'"));
		assert_eq!(sql("1~2~3").as_deref(), Some(r"LIKE '%1~2~3%' ESCAPE '\'"));
		assert_eq!(sql("-5~0.5").as_deref(), Some("BETWEEN -5 AND 0.5"));
	}

	#[test]
	fn operators_without_operands_compare_with_themselves() {
		// DB4S falls back to the raw text when nothing follows the operator.
		assert_eq!(sql("=").as_deref(), Some("= '='"));
		assert_eq!(sql(">").as_deref(), Some("> '>'"));
		assert_eq!(sql("//").as_deref(), Some(r"LIKE '%//%' ESCAPE '\'"));
	}

	#[test]
	fn quotes_are_doubled_and_escape_is_optional() {
		assert_eq!(sql("=it's").as_deref(), Some("= 'it''s'"));
		assert_eq!(to_sql_condition("a", None, None).as_deref(), Some("LIKE '%a%'"));
		assert_eq!(
			to_sql_condition("a", Some('\''), None).as_deref(),
			Some("LIKE '%a%' ESCAPE ''''")
		);
		let latin = Some(encoding_rs::WINDOWS_1252);
		assert_eq!(to_sql_condition("=é", None, latin).as_deref(), Some("= CAST(X'E9' AS TEXT)"));
		assert_eq!(to_sql_condition("=e", None, latin).as_deref(), Some("= 'e'"));
		assert_eq!(to_sql_condition(">5", None, latin).as_deref(), Some("> 5"));
		assert_eq!(sql(">inf").as_deref(), Some("> 'inf'"));
		assert_eq!(sql(">1e40").as_deref(), Some("> '1e40'"));
	}

	#[test]
	fn conditions_run_in_sqlite() {
		let db = rusqlite::Connection::open_in_memory().unwrap();
		db.execute_batch(
			"CREATE TABLE t(v); INSERT INTO t VALUES (1),(5),(10),('foo'),('a_b'),(NULL),('');",
		)
		.unwrap();
		let count = |filter: &str| -> i64 {
			let cond = sql(filter).unwrap();
			db.query_row(&format!("SELECT COUNT(*) FROM t WHERE v {cond}"), [], |r| r.get(0))
				.unwrap()
		};
		// SQLite orders text after every number.
		assert_eq!(count(">4"), 5);
		assert_eq!(count("2~10"), 2);
		assert_eq!(count("=NULL"), 1);
		assert_eq!(count("<>NULL"), 6);
		assert_eq!(count("=''"), 1);
		assert_eq!(count("fo"), 1);
		assert_eq!(count(r"a\_b"), 1);
	}

	#[test]
	fn templates_place_and_select_the_placeholder() {
		assert_eq!(PRESETS[0].text(), "=NULL");
		assert_eq!(PRESETS[0].selection(), None);
		let not_containing = HELPERS[0];
		assert_eq!(not_containing.text(), "/^((?!?).)*$/");
		assert_eq!(not_containing.selection(), Some(6..7));
		let range = HELPERS.iter().find(|t| t.label() == "In range…").unwrap();
		assert_eq!(range.text(), "?~?");
		assert_eq!(range.selection(), Some(2..3));
		assert_eq!(&range.text()[range.selection().unwrap()], "?");
	}

	#[test]
	fn cell_values_become_filters() {
		let e = Some('\\');
		assert_eq!(CellFilter::Exact.text(Some("x"), e), "=x");
		assert_eq!(CellFilter::Exact.text(None, e), "=NULL");
		assert_eq!(CellFilter::NotEqual.text(Some(""), e), "<>''");
		assert_eq!(CellFilter::Containing.text(Some(">5"), e), r"\>5");
		assert_eq!(CellFilter::Containing.text(Some("/x"), None), "/x");
		assert_eq!(CellFilter::Containing.text(Some("a=b"), e), "a=b");
		assert_eq!(CellFilter::NotContaining.text(Some("ab"), e), "/^((?!ab).)*$/");
		assert_eq!(CellFilter::Range.text(Some("3"), e), "3~");
		assert_eq!(CellFilter::Regexp.text(Some("x+"), e), "/x+/");
	}
}
