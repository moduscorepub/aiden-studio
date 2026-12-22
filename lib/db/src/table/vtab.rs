//! The virtual table every table format registers under its own module
//! name (`parquet`, `csv`), its [`Open`] as the module's data.
//!
//! `CREATE VIRTUAL TABLE t USING module('file', name=value, …)` opens the
//! file; a relative path starts at the database's directory.
//!
//! `xBestIndex` turns what SQLite offers into a [`Plan`]: comparisons of
//! columns that have statistics (for pruning, [`crate::table::prune`]), rowid
//! bounds, and, when the statement has no `WHERE` at all, its `LIMIT` and
//! `OFFSET` (the scan starts at the offset instead of stepping SQLite
//! through every row before it) and an `ORDER BY` the file can serve
//! ([`crate::table::sort`]). SQLite still tests every row against the
//! `WHERE`; only the `OFFSET` it leaves to the table.

use std::{
	borrow::Cow,
	cell::RefCell,
	ffi::{CStr, CString, c_int},
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use fallible_iterator::FallibleIterator as _;
use rusqlite::{
	ffi,
	types::{ToSqlOutput, ValueRef},
	vtab::{
		Context, CreateVTab, Filters, IndexConstraintOp as Op, IndexFlags, IndexInfo, VTab,
		VTabConnection, VTabCursor, VTabKind,
	},
};

use crate::table::{
	Error, Open, Table,
	prune::{self, Term, Test},
	scan::{Scan, Walk},
	sort::{self, Key},
	source::Source,
};

thread_local! {
	/// The table the `CREATE VIRTUAL TABLE` running on this thread opens,
	/// already open ([`handing`]).
	static HANDED: RefCell<Option<Arc<dyn Table>>> = const { RefCell::new(None) };
}

/// Runs `f` (a `CREATE VIRTUAL TABLE`) with `table` as what the table it
/// makes opens, in place of its file.
pub fn handing<T>(table: Arc<dyn Table>, f: impl FnOnce() -> T) -> T {
	HANDED.set(Some(table));
	let out = f();
	HANDED.take();
	out
}

/// A table over one file.
#[repr(C)]
pub struct Virtual {
	/// SQLite's part; must come first.
	base:   ffi::sqlite3_vtab,
	source: Arc<Source>,
	/// The connection, asked whether its statement was interrupted.
	db:     *mut ffi::sqlite3,
}

impl Virtual {
	fn interrupted(&self) -> bool {
		// SAFETY: `db` is the connection this table was connected on; it
		// outlives the table (SQLite disconnects tables before closing), and
		// this runs on the thread running its statement.
		unsafe { ffi::sqlite3_is_interrupted(self.db) != 0 }
	}
}

// SAFETY: `base` comes first and `#[repr(C)]` keeps it there, as SQLite's
// casts between `sqlite3_vtab` and `Virtual` need.
unsafe impl<'vtab> VTab<'vtab> for Virtual {
	type Aux = Open;
	type Cursor = Cursor<'vtab>;

	fn connect(
		db: &mut VTabConnection,
		aux: Option<&Open>,
		module: &[u8],
		database: &[u8],
		_table: &[u8],
		args: &[&[u8]],
	) -> rusqlite::Result<(Cow<'static, CStr>, Self)> {
		let module = String::from_utf8_lossy(module);
		let usage = || module_error(&aiden_i18n::tr!("table.usage", module = module));
		let (Some(open), Some((file, options))) = (aux, args.split_first()) else {
			return Err(usage());
		};
		let options = options
			.iter()
			.map(|arg| {
				rusqlite::vtab::parameter(arg)
					.map(|(name, value)| (name.to_owned(), value.into_owned()))
			})
			.collect::<rusqlite::Result<Vec<_>>>()?;
		// SAFETY: SQLite hands `xConnect` its open connection.
		let handle = unsafe { db.handle() };
		let path = resolve(handle, database, &dequote(file));
		let source = match HANDED.take() {
			Some(table) => Source::new(table),
			None => guarded(|| open(&path, &options).map(Source::new))?,
		};
		let declaration =
			CString::new(source.declaration()).map_err(|e| module_error(&e.to_string()))?;
		Ok((Cow::Owned(declaration), Self {
			base:   ffi::sqlite3_vtab::default(),
			source: Arc::new(source),
			db:     handle,
		}))
	}

	fn best_index(&self, info: &mut IndexInfo) -> rusqlite::Result<bool> {
		best_index(&self.source, info);
		Ok(true)
	}

	fn open(&'vtab mut self) -> rusqlite::Result<Cursor<'vtab>> {
		let table: &'vtab Self = self;
		Ok(Cursor {
			base: ffi::sqlite3_vtab_cursor::default(),
			table,
			scan: Scan::empty(table.source.columns.len()),
		})
	}
}

impl CreateVTab<'_> for Virtual {
	const KIND: VTabKind = VTabKind::Default;
}

/// A pass over a table.
#[repr(C)]
pub struct Cursor<'vtab> {
	/// SQLite's part; must come first.
	base:  ffi::sqlite3_vtab_cursor,
	table: &'vtab Virtual,
	scan:  Scan,
}

// SAFETY: `base` comes first and `#[repr(C)]` keeps it there, as SQLite's
// casts between `sqlite3_vtab_cursor` and `Cursor` need.
unsafe impl VTabCursor for Cursor<'_> {
	fn filter(
		&mut self,
		_idx_num: c_int,
		idx_str: Option<&str>,
		args: &Filters<'_>,
	) -> rusqlite::Result<()> {
		let table = self.table;
		let plan = Plan::parse(idx_str.unwrap_or_default());
		let walk = guarded(|| walk(&table.source, &plan, args, &|| table.interrupted()))?;
		self.scan = Scan::new(walk, table.source.columns.len());
		Ok(())
	}

	fn next(&mut self) -> rusqlite::Result<()> {
		self.scan.advance();
		Ok(())
	}

	fn eof(&self) -> bool {
		self.scan.done()
	}

	fn column(&self, ctx: &mut Context, i: c_int) -> rusqlite::Result<()> {
		guarded(|| {
			self
				.scan
				.value(&self.table.source, i as usize, |v| ctx.set_result(ToSqlOutput::Borrowed(v)))
		})?
	}

	fn rowid(&self) -> rusqlite::Result<i64> {
		Ok(self.scan.row() as i64)
	}
}

/// A comparison `xBestIndex` passed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmp {
	Eq,
	Gt,
	Ge,
	Lt,
	Le,
	Ne,
	Is,
}

impl Cmp {
	const fn of(op: &Op) -> Option<Self> {
		Some(match op {
			Op::SQLITE_INDEX_CONSTRAINT_EQ => Self::Eq,
			Op::SQLITE_INDEX_CONSTRAINT_GT => Self::Gt,
			Op::SQLITE_INDEX_CONSTRAINT_GE => Self::Ge,
			Op::SQLITE_INDEX_CONSTRAINT_LT => Self::Lt,
			Op::SQLITE_INDEX_CONSTRAINT_LE => Self::Le,
			Op::SQLITE_INDEX_CONSTRAINT_NE => Self::Ne,
			Op::SQLITE_INDEX_CONSTRAINT_IS => Self::Is,
			_ => return None,
		})
	}

	const fn code(self) -> char {
		match self {
			Self::Eq => '=',
			Self::Gt => '>',
			Self::Ge => ']',
			Self::Lt => '<',
			Self::Le => '[',
			Self::Ne => '!',
			Self::Is => 'i',
		}
	}

	const fn from_code(code: char) -> Option<Self> {
		Some(match code {
			'=' => Self::Eq,
			'>' => Self::Gt,
			']' => Self::Ge,
			'<' => Self::Lt,
			'[' => Self::Le,
			'!' => Self::Ne,
			'i' => Self::Is,
			_ => return None,
		})
	}
}

/// One thing `xFilter` gets from `xBestIndex`, in `idxStr` order; all but
/// [`Step::Null`], [`Step::Sort`] and [`Step::Used`] take the next argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
	/// `rowid <cmp> argument`: `r<code>`.
	Rowid(Cmp),
	/// `column <cmp> argument`: `c<column><code>`.
	Column(usize, Cmp),
	/// `column IN (argument…)`: `c<column>I`.
	In(usize),
	/// `column IS NULL` (`n`) or `IS NOT NULL` (`N`): `c<column>n`.
	Null(usize, bool),
	/// `LIMIT argument`: `L`.
	Limit,
	/// `OFFSET argument`, which SQLite then leaves to the table: `O`.
	Offset,
	/// `ORDER BY column` served from the file: `s<column>a` or `s<column>d`.
	Sort(Key),
	/// The columns the statement reads (SQLite's `colUsed`, bit 63 for all
	/// from 63 on), which a served sort gathers together: `U<hex>`.
	Used(u64),
}

/// The steps of one `xBestIndex` choice.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan(Vec<Step>);

impl Plan {
	fn render(&self) -> String {
		let tokens = self.0.iter().map(|step| match *step {
			Step::Rowid(cmp) => format!("r{}", cmp.code()),
			Step::Column(column, cmp) => format!("c{column}{}", cmp.code()),
			Step::In(column) => format!("c{column}I"),
			Step::Null(column, true) => format!("c{column}n"),
			Step::Null(column, false) => format!("c{column}N"),
			Step::Limit => String::from("L"),
			Step::Offset => String::from("O"),
			Step::Sort(key) => format!("s{}{}", key.column, if key.descending { 'd' } else { 'a' }),
			Step::Used(mask) => format!("U{mask:x}"),
		});
		tokens.collect::<Vec<_>>().join(" ")
	}

	fn parse(text: &str) -> Self {
		let step = |token: &str| -> Option<Step> {
			let (head, rest) = token.split_at_checked(1)?;
			let last = rest.chars().last();
			let number = |s: &str| s.get(..s.len().checked_sub(1)?)?.parse::<usize>().ok();
			Some(match head {
				"r" => Step::Rowid(Cmp::from_code(last?)?),
				"c" => {
					let column = number(rest)?;
					match last? {
						'I' => Step::In(column),
						'n' => Step::Null(column, true),
						'N' => Step::Null(column, false),
						code => Step::Column(column, Cmp::from_code(code)?),
					}
				},
				"L" => Step::Limit,
				"O" => Step::Offset,
				"s" => Step::Sort(Key { column: number(rest)?, descending: last? == 'd' }),
				"U" => Step::Used(u64::from_str_radix(rest, 16).ok()?),
				_ => return None,
			})
		};
		Self(text.split_whitespace().filter_map(step).collect())
	}
}

/// Picks the plan for what SQLite offers and tells SQLite which values to
/// pass and what it costs.
fn best_index(source: &Source, info: &mut IndexInfo) {
	let offered = info
		.constraints()
		.map(|c| (c.column(), c.operator(), c.is_usable()))
		.collect::<Vec<_>>();
	let order_by = info
		.order_bys()
		.map(|o| (o.column(), o.is_order_by_desc()))
		.collect::<Vec<_>>();
	let mut plan = Plan::default();
	let mut argv = 0;
	let mut rows = source.rows().max(1) as f64;
	let mut unique = false;
	let (mut limit, mut offset, mut terms) = (None, None, 0);
	let chunks = source.chunks().len().max(1) as f64;
	let clustered = |column: usize| source.columns[column].clustered;
	for (i, (column, op, usable)) in offered.iter().enumerate() {
		match op {
			Op::SQLITE_INDEX_CONSTRAINT_LIMIT => {
				limit = Some(i);
				continue;
			},
			Op::SQLITE_INDEX_CONSTRAINT_OFFSET => {
				offset = Some(i);
				continue;
			},
			_ => terms += 1,
		}
		if !usable {
			continue;
		}
		let step = match (*column, Cmp::of(op)) {
			(-1, Some(cmp @ (Cmp::Eq | Cmp::Gt | Cmp::Ge | Cmp::Lt | Cmp::Le))) => {
				if cmp == Cmp::Eq {
					unique = true;
					rows = 1.0;
				} else {
					rows /= 4.0;
				}
				Step::Rowid(cmp)
			},
			(column, cmp) if column >= 0 && has_statistics(source, column as usize) => {
				let column = column as usize;
				match (op, cmp) {
					(Op::SQLITE_INDEX_CONSTRAINT_ISNULL, _) => Step::Null(column, true),
					(Op::SQLITE_INDEX_CONSTRAINT_ISNOTNULL, _) => Step::Null(column, false),
					(_, Some(Cmp::Eq)) if info.is_in_constraint(i).unwrap_or(false) => {
						if info.set_in_constraint(i, true).unwrap_or(false) {
							Step::In(column)
						} else {
							Step::Column(column, Cmp::Eq)
						}
					},
					(_, Some(cmp)) => Step::Column(column, cmp),
					(_, None) => continue,
				}
			},
			_ => continue,
		};
		// What a term saves is what it prunes: much on a clustered column,
		// little elsewhere (SQLite still tests every row it gets).
		rows /= match step {
			Step::Column(c, Cmp::Eq | Cmp::Is) | Step::In(c) if clustered(c) => chunks,
			Step::Column(c, Cmp::Gt | Cmp::Ge | Cmp::Lt | Cmp::Le) if clustered(c) => 2.0,
			Step::Column(..) | Step::In(_) | Step::Null(..) => 1.05,
			_ => 1.0,
		};
		if !matches!(step, Step::Null(..)) {
			argv += 1;
			info.constraint_usage(i).set_argv_index(argv);
		}
		plan.0.push(step);
	}

	// With no `WHERE` the table can apply `LIMIT`/`OFFSET` itself (SQLite
	// offers them only for single-table statements without aggregates), and
	// sort the rows when the sort stays within a bounded `LIMIT`.
	let alone = terms == 0;
	let mut ordered = order_by.is_empty();
	if order_by == [(-1, false)] {
		ordered = true;
		info.set_order_by_consumed(true);
	} else if alone
		&& !ordered
		&& let Some(limit) = limit
	{
		let bounded = matches!(info.rhs_value(limit), Ok(Some(ValueRef::Integer(n))) if n >= 0);
		let keys = order_by
			.iter()
			.map(|&(column, descending)| {
				usize::try_from(column)
					.ok()
					.map(|column| Key { column, descending })
			})
			.collect::<Option<Vec<_>>>();
		if bounded && let Some(keys) = keys.filter(|keys| sort::servable(source, keys)) {
			plan.0.extend(keys.into_iter().map(Step::Sort));
			plan.0.push(Step::Used(info.col_used()));
			ordered = true;
			info.set_order_by_consumed(true);
		}
	}
	if alone && ordered {
		if let Some(i) = limit {
			argv += 1;
			info.constraint_usage(i).set_argv_index(argv);
			plan.0.push(Step::Limit);
		}
		if let Some(i) = offset {
			argv += 1;
			let mut usage = info.constraint_usage(i);
			usage.set_argv_index(argv);
			usage.set_omit(true);
			plan.0.push(Step::Offset);
		}
	}
	info.set_idx_str(&plan.render());
	info.set_estimated_rows(rows.max(1.0) as i64);
	info.set_estimated_cost(rows.max(1.0));
	if unique {
		info.set_idx_flags(IndexFlags::SQLITE_INDEX_SCAN_UNIQUE);
	}
}

/// Whether statistics can prune on `column`.
fn has_statistics(source: &Source, column: usize) -> bool {
	source
		.columns
		.get(column)
		.is_some_and(|c| !c.chunks.is_empty())
}

/// The rows `plan` visits, given `xFilter`'s arguments.
fn walk(
	source: &Source,
	plan: &Plan,
	args: &Filters<'_>,
	interrupted: &dyn Fn() -> bool,
) -> Result<Walk, Error> {
	let mut rows = 0..source.rows();
	let mut terms = Vec::new();
	let mut keys = Vec::new();
	let mut used = Vec::new();
	let (mut limit, mut offset) = (None, 0_u64);
	let mut next = 0;
	let mut arg = || {
		next += 1;
		next - 1
	};
	for step in &plan.0 {
		match *step {
			Step::Rowid(cmp) => rows = bound_rowids(rows, cmp, args.iter().nth(arg())),
			Step::Column(column, cmp) => {
				let Some(rhs) = args.iter().nth(arg()) else {
					continue;
				};
				let term = match cmp {
					Cmp::Is if rhs == ValueRef::Null => Some(Term { column, test: Test::IsNull }),
					Cmp::Eq | Cmp::Is => Term::compare(source, column, rhs, Test::Eq),
					Cmp::Gt => Term::compare(source, column, rhs, Test::Gt),
					Cmp::Ge => Term::compare(source, column, rhs, Test::Ge),
					Cmp::Lt => Term::compare(source, column, rhs, Test::Lt),
					Cmp::Le => Term::compare(source, column, rhs, Test::Le),
					Cmp::Ne => Term::compare(source, column, rhs, Test::Ne),
				};
				terms.extend(term);
			},
			Step::In(column) => {
				let values = args
					.in_values(arg())
					.and_then(|values| values.collect::<Vec<_>>())
					.map_err(|e| Error::Sqlite(e.to_string()))?;
				terms.extend(Term::within(source, column, values));
			},
			Step::Null(column, true) => terms.push(Term { column, test: Test::IsNull }),
			Step::Null(column, false) => terms.push(Term { column, test: Test::NotNull }),
			Step::Limit => {
				limit = args
					.get::<i64>(arg())
					.ok()
					.and_then(|n| u64::try_from(n).ok());
			},
			Step::Offset => {
				offset = args
					.get::<i64>(arg())
					.ok()
					.map_or_default(|n| n.max(0) as u64);
			},
			Step::Sort(key) => keys.push(key),
			Step::Used(mask) => {
				used = (0..source.columns.len())
					.filter(|&c| mask & (1 << c.min(63)) != 0)
					.collect();
			},
		}
	}
	if !keys.is_empty() {
		let needed = limit.map_or(u64::MAX, |limit| offset.saturating_add(limit));
		let needed = usize::try_from(needed).unwrap_or(usize::MAX);
		let order = sort::order(source, &keys, needed, interrupted)?;
		let span = (offset as usize).min(order.len())..needed.min(order.len());
		return Ok(Walk::Sorted { order, span, used });
	}
	let mut ranges = prune::ranges(source, rows, &terms);
	prune::window(&mut ranges, offset, limit);
	Ok(Walk::Ranges(ranges))
}

/// `rows` narrowed to rowids that can satisfy `rowid <cmp> value`;
/// unchanged for a value that isn't a number (SQLite decides those).
fn bound_rowids(rows: Range<u64>, cmp: Cmp, value: Option<ValueRef<'_>>) -> Range<u64> {
	// The least rowid above (`after`) or at least (`!after`) the value.
	let least = |after: bool| -> Option<i128> {
		match value? {
			ValueRef::Integer(i) => Some(i128::from(i) + i128::from(after)),
			ValueRef::Real(r) if r.is_finite() => {
				let r = r.clamp(-1e30, 1e30);
				Some(if after {
					r.floor() as i128 + 1
				} else {
					r.ceil() as i128
				})
			},
			_ => None,
		}
	};
	let clamp = |n: i128| n.clamp(0, i128::from(rows.end)) as u64;
	let (start, end) = match cmp {
		Cmp::Eq => match (least(false), least(true)) {
			// A real between two integers equals none.
			(Some(at), Some(above)) if above == at + 1 => (at, at + 1),
			(Some(at), Some(_)) => (at, at),
			_ => return rows,
		},
		Cmp::Gt => match least(true) {
			Some(n) => (n, i128::MAX),
			None => return rows,
		},
		Cmp::Ge => match least(false) {
			Some(n) => (n, i128::MAX),
			None => return rows,
		},
		Cmp::Lt => match least(false) {
			Some(n) => (0, n),
			None => return rows,
		},
		Cmp::Le => match least(true) {
			Some(n) => (0, n),
			None => return rows,
		},
		Cmp::Ne | Cmp::Is => return rows,
	};
	let start = clamp(start).max(rows.start);
	let end = clamp(end).min(rows.end);
	start..end.max(start)
}

/// A module argument without its quotes: `'a''b'` is `a'b`.
fn dequote(arg: &[u8]) -> String {
	let text = String::from_utf8_lossy(arg);
	let text = text.trim();
	for quote in ['\'', '"'] {
		if let Some(inner) = text.strip_circumfix(quote, quote) {
			return inner.replace(&format!("{quote}{quote}"), &quote.to_string());
		}
	}
	text.to_owned()
}

/// `path` as given, or, when relative, from the directory of the database
/// file the table is in (the working directory for in-memory databases).
pub fn resolve(db: *mut ffi::sqlite3, database: &[u8], path: &str) -> PathBuf {
	let path = Path::new(path);
	if path.is_absolute() {
		return path.to_owned();
	}
	let Ok(database) = CString::new(database) else {
		return path.to_owned();
	};
	// SAFETY: `db` is the open connection `xConnect` runs on, `database`
	// a NUL-terminated schema name; SQLite returns NULL or a string valid
	// while the database stays attached, copied out at once.
	let file = unsafe {
		let name = ffi::sqlite3_db_filename(db, database.as_ptr());
		(!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
	};
	match file.filter(|f| !f.is_empty()) {
		Some(file) => Path::new(&file)
			.parent()
			.map_or_else(|| path.to_owned(), |d| d.join(path)),
		None => path.to_owned(),
	}
}

fn module_error(message: &str) -> rusqlite::Error {
	rusqlite::Error::ModuleError(message.to_owned())
}

/// Runs `f` with its panic, should a decoder trip on a corrupt file, as an
/// error: a panic can't unwind through SQLite and would abort the process.
pub fn guarded<T>(f: impl FnOnce() -> Result<T, Error>) -> rusqlite::Result<T> {
	match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
		Ok(result) => result.map_err(|e| module_error(&e.to_string())),
		Err(_) => Err(module_error(&aiden_i18n::tr!("table.decoder_failed"))),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn plans_survive_idx_str() {
		let plan = Plan(vec![
			Step::Rowid(Cmp::Ge),
			Step::Column(12, Cmp::Ne),
			Step::In(3),
			Step::Null(4, true),
			Step::Null(5, false),
			Step::Limit,
			Step::Offset,
			Step::Sort(Key { column: 7, descending: true }),
			Step::Used(u64::MAX),
		]);
		assert_eq!(Plan::parse(&plan.render()), plan);
	}

	#[test]
	fn rowid_bounds_round_toward_the_rows_that_pass() {
		let all = 0..100;
		let b = |cmp, v| bound_rowids(all.clone(), cmp, Some(v));
		assert_eq!(b(Cmp::Eq, ValueRef::Integer(5)), 5..6);
		assert!(b(Cmp::Eq, ValueRef::Real(5.5)).is_empty());
		assert_eq!(b(Cmp::Gt, ValueRef::Real(5.5)), 6..100);
		assert_eq!(b(Cmp::Ge, ValueRef::Real(5.5)), 6..100);
		assert_eq!(b(Cmp::Lt, ValueRef::Real(5.5)), 0..6);
		assert_eq!(b(Cmp::Le, ValueRef::Integer(5)), 0..6);
		assert_eq!(b(Cmp::Gt, ValueRef::Integer(-7)), 0..100);
		assert!(b(Cmp::Lt, ValueRef::Integer(0)).is_empty());
		assert_eq!(b(Cmp::Eq, ValueRef::Text(b"5")), all);
	}

	#[test]
	fn arguments_lose_their_quotes() {
		assert_eq!(dequote(b" 'it''s.parquet' "), "it's.parquet");
		assert_eq!(dequote(b"\"a.parquet\""), "a.parquet");
		assert_eq!(dequote(b"a.parquet"), "a.parquet");
	}
}
