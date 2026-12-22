//! A [`Table`] as SQL columns: unique names, declared types, and statistics
//! as the SQLite values the cells become.

use std::{
	collections::HashSet,
	ops::Range,
	path::Path,
	sync::{Arc, OnceLock},
};

use arrow_array::{Array as _, ArrayRef};
use arrow_schema::FieldRef;
use parking_lot::Mutex;

use super::{
	Batches, Error, Statistics, Table,
	cell::{self, Kind, Order},
	compare::{self, Scalar},
	sort::Sorted,
};

/// A table being queried: its format's [`Table`], its SQL columns and the
/// last sort served.
#[derive(Debug)]
pub struct Source {
	pub table:   Arc<dyn Table>,
	/// The columns, in the table's order.
	pub columns: Vec<Column>,
	/// The last sort served ([`super::sort`]).
	pub sorted:  Mutex<Option<Sorted>>,
}

/// A field as an SQL column.
#[derive(Debug)]
pub struct Column {
	/// Its SQL name: the field's, made unique ignoring case.
	pub name:      String,
	/// The field the format decodes.
	pub field:     FieldRef,
	/// How its values map to SQLite.
	pub kind:      Kind,
	/// Per chunk: what its statistics say; empty without statistics.
	pub chunks:    Vec<Bounds>,
	/// Whether the chunks hold disjoint ranges of it, in order (a sorted
	/// or partitioned column): a comparison with it reads few chunks.
	pub clustered: bool,
	/// Per chunk: what each page's statistics say, read on first use;
	/// empty without a page index.
	pages:         OnceLock<Vec<Vec<Page>>>,
}

/// What statistics tell about some rows of a column, in SQLite terms.
#[derive(Clone, Debug, Default)]
pub struct Bounds {
	/// No value is below this; `None` when unknown.
	pub min:   Option<Scalar>,
	/// No value is above this; `None` when unknown.
	pub max:   Option<Scalar>,
	/// How many are `NULL`; `None` when unknown.
	pub nulls: Option<u64>,
	/// How many rows these are.
	pub rows:  u64,
}

/// One page's [`Bounds`] and the rows it holds (absolute).
#[derive(Clone, Debug)]
pub struct Page {
	pub rows:   Range<u64>,
	pub bounds: Bounds,
}

impl Source {
	/// `table` with its columns named and its statistics read.
	pub fn new(table: Arc<dyn Table>) -> Self {
		let mut taken = HashSet::new();
		let chunks = table.chunks();
		let columns = table
			.fields()
			.iter()
			.enumerate()
			.map(|(i, field)| {
				let kind = Kind::of(field);
				let bounds = table.statistics(i).map_or_default(|statistics| {
					bounds(&statistics, chunks.iter().map(|r| r.end - r.start), &kind)
				});
				Column {
					name: unique_name(field.name(), i, &mut taken),
					field: Arc::clone(field),
					clustered: clustered(&bounds),
					chunks: bounds,
					kind,
					pages: OnceLock::new(),
				}
			})
			.collect();
		Self { table, columns, sorted: Mutex::new(None) }
	}

	/// The file.
	pub fn path(&self) -> &Path {
		self.table.path()
	}

	/// How many rows the table holds.
	pub fn rows(&self) -> u64 {
		self.chunks().last().map_or_default(|r| r.end)
	}

	/// The rows of each chunk.
	pub fn chunks(&self) -> &[Range<u64>] {
		self.table.chunks()
	}

	/// The table's `CREATE TABLE` for `sqlite3_declare_vtab`.
	pub fn declaration(&self) -> String {
		let columns = self
			.columns
			.iter()
			.map(|c| format!("{} {}", quote(&c.name), c.kind.decl))
			.collect::<Vec<_>>()
			.join(", ");
		format!("CREATE TABLE x({columns})")
	}

	/// Column `column`'s values over `rows` (sorted, disjoint), about
	/// `batch` at a time.
	pub fn reader(
		&self,
		column: usize,
		rows: &[Range<u64>],
		batch: usize,
	) -> Result<Batches, Error> {
		self.table.read(column, rows, batch.max(1))
	}

	/// Every value of column `column` in `rows`, in one array.
	pub fn read(&self, column: usize, rows: &[Range<u64>]) -> Result<ArrayRef, Error> {
		let count = rows.iter().map(|r| r.end - r.start).sum::<u64>() as usize;
		let arrays = self
			.reader(column, rows, count)?
			.collect::<Result<Vec<_>, Error>>()?;
		super::concat(self.table.as_ref(), column, &arrays)
	}

	/// Column `column`'s page bounds in chunk `chunk`; empty without a page
	/// index.
	pub fn pages(&self, column: usize, chunk: usize) -> &[Page] {
		let col = &self.columns[column];
		let pages = col.pages.get_or_init(|| {
			let mut all = Vec::with_capacity(self.chunks().len());
			for c in 0..self.chunks().len() {
				let Some((rows, statistics)) = self.table.pages(column, c) else {
					all.push(Vec::new());
					continue;
				};
				let bounds = bounds(&statistics, rows.iter().map(|r| r.end - r.start), &col.kind);
				let pages = rows
					.into_iter()
					.zip(bounds)
					.map(|(rows, bounds)| Page { rows, bounds });
				all.push(pages.collect());
			}
			all
		});
		pages.get(chunk).map_or_default(Vec::as_slice)
	}

	/// An Arrow failure on this table's data.
	pub fn arrow(&self, source: arrow_schema::ArrowError) -> Error {
		Error::Arrow { path: self.path().to_owned(), source }
	}
}

/// `statistics` as [`Bounds`], the entries holding `rows` rows each; empty
/// when the arrays don't line up with them.
fn bounds(
	statistics: &Statistics,
	rows: impl ExactSizeIterator<Item = u64>,
	kind: &Kind,
) -> Vec<Bounds> {
	let len = rows.len();
	let Statistics { mins, maxes, nulls } = statistics;
	if mins.len() != len || maxes.len() != len || nulls.as_ref().is_some_and(|n| n.len() != len) {
		return Vec::new();
	}
	let mut scratch = String::new();
	rows
		.enumerate()
		.map(|(i, rows)| Bounds {
			min: bound(mins, i, kind, &mut scratch),
			max: bound(maxes, i, kind, &mut scratch),
			nulls: nulls
				.as_ref()
				.and_then(|n| n.is_valid(i).then(|| n.value(i))),
			rows,
		})
		.collect()
}

/// Statistic `i` of `array` as the SQLite value the column's cells would
/// be; `None` when unknown or where Arrow's order isn't SQLite's.
fn bound(array: &ArrayRef, i: usize, kind: &Kind, scratch: &mut String) -> Option<Scalar> {
	if kind.order == Order::None || array.is_null(i) {
		return None;
	}
	let value = Scalar::of(cell::value(array.as_ref(), i, kind.uuid, scratch));
	match &value {
		Scalar::Null => None,
		Scalar::Real(r) if r.is_nan() => None,
		Scalar::Text(t) if kind.order == Order::Years && matches!(t.first(), Some(b'-' | b'+')) => {
			None
		},
		_ => Some(value),
	}
}

/// Whether `chunks` hold disjoint ranges, ascending or descending.
fn clustered(chunks: &[Bounds]) -> bool {
	let before = |a: &Bounds, b: &Bounds| match (&a.max, &b.min) {
		(Some(max), Some(min)) => {
			compare::compare(max.as_ref(), min.as_ref()).is_some_and(|o| o.is_le())
		},
		_ => false,
	};
	chunks.len() > 1 && (chunks.is_sorted_by(&before) || chunks.is_sorted_by(|a, b| before(b, a)))
}

/// `name` made unique among `taken` ignoring case (SQLite's rule), with
/// `_2`, `_3`, … appended; empty names become `column<n>`.
fn unique_name(name: &str, index: usize, taken: &mut HashSet<String>) -> String {
	let base = if name.is_empty() {
		format!("column{}", index + 1)
	} else {
		name.to_owned()
	};
	let mut candidate = base.clone();
	let mut n = 1;
	while !taken.insert(candidate.to_lowercase()) {
		n += 1;
		candidate = format!("{base}_{n}");
	}
	candidate
}

/// `name` as a double-quoted SQL identifier.
pub fn quote(name: &str) -> String {
	format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_unique_ignoring_case() {
		let mut taken = HashSet::new();
		let names = ["id", "ID", "Id_2", "", "id"]
			.iter()
			.enumerate()
			.map(|(i, n)| unique_name(n, i, &mut taken))
			.collect::<Vec<_>>();
		assert_eq!(names, ["id", "ID_2", "Id_2_2", "column4", "id_3"]);
	}
}
