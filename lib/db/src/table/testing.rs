//! The oracle every table format is tested against: SQLite itself, on the
//! same rows copied into an ordinary table.

use std::path::Path;

use rusqlite::{Connection, types::Value};

use super::{create_sql, register};

/// A connection with the file at `path` as table `t` (through `module`)
/// and its rows copied into `copy`, a plain table whose rowids count from 1.
pub fn open(module: &str, path: &Path) -> Connection {
	let db = Connection::open_in_memory().unwrap();
	register(&db).unwrap();
	db.execute_batch(&create_sql(module, "t", path)).unwrap();
	db.execute_batch("CREATE TABLE copy AS SELECT * FROM t")
		.unwrap();
	db
}

/// The first column of what `sql` returns.
pub fn column<T: rusqlite::types::FromSql>(db: &Connection, sql: &str) -> Vec<T> {
	let mut statement = db.prepare(sql).unwrap();
	statement
		.query_map([], |row| row.get(0))
		.unwrap()
		.collect::<Result<_, _>>()
		.unwrap()
}

/// Every row `sql` returns.
pub fn rows(db: &Connection, sql: &str) -> Vec<Vec<Value>> {
	let mut statement = db.prepare(sql).unwrap();
	let width = statement.column_count();
	statement
		.query_map([], |row| (0..width).map(|i| row.get(i)).collect())
		.unwrap()
		.collect::<Result<_, _>>()
		.unwrap()
}

/// SQLite's plan for `sql`, one step a line.
pub fn plan(db: &Connection, sql: &str) -> String {
	rows(db, &format!("EXPLAIN QUERY PLAN {sql}"))
		.into_iter()
		.filter_map(|row| match row.into_iter().last() {
			Some(Value::Text(detail)) => Some(detail),
			_ => None,
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// Each `WHERE` filter selects and counts on `t` the rows it does on `copy`.
pub fn same_filters(db: &Connection, filters: &[&str]) {
	for filter in filters {
		let shifted = filter.replace("rowid", "(rowid - 1)");
		let ours = column::<i64>(db, &format!("SELECT rowid FROM t WHERE {filter} ORDER BY rowid"));
		let theirs =
			column::<i64>(db, &format!("SELECT rowid - 1 FROM copy WHERE {shifted} ORDER BY rowid"));
		assert_eq!(ours, theirs, "WHERE {filter}");
		let ours = column::<i64>(db, &format!("SELECT count(*) FROM t WHERE {filter}"));
		let theirs = column::<i64>(db, &format!("SELECT count(*) FROM copy WHERE {shifted}"));
		assert_eq!(ours, theirs, "count WHERE {filter}");
	}
}

/// Each `LIMIT … OFFSET` page of `t` holds the rows of `copy`'s, which the
/// table seeks to itself.
pub fn same_pages(db: &Connection, pages: &[(u64, u64)]) {
	for (offset, limit) in pages {
		let ours = rows(db, &format!("SELECT rowid, * FROM t LIMIT {limit} OFFSET {offset}"));
		let theirs =
			rows(db, &format!("SELECT rowid - 1, * FROM copy LIMIT {limit} OFFSET {offset}"));
		assert_eq!(ours, theirs, "LIMIT {limit} OFFSET {offset}");
	}
	assert!(plan(db, "SELECT * FROM t LIMIT 5 OFFSET 100").contains("L O"));
}

/// Each `ORDER BY` returns `t`'s rows in `copy`'s order in every window,
/// served by the table rather than sorted by SQLite.
pub fn same_sorts(db: &Connection, sorts: &[&str], windows: &[(u64, u64)]) {
	for sort in sorts {
		for (offset, limit) in windows {
			let sql = format!("ORDER BY {sort} LIMIT {limit} OFFSET {offset}");
			let ours = column::<i64>(db, &format!("SELECT rowid FROM t {sql}"));
			let theirs = column::<i64>(db, &format!("SELECT rowid - 1 FROM copy {sql}"));
			assert_eq!(ours, theirs, "{sql}");
		}
		let served = plan(db, &format!("SELECT * FROM t ORDER BY {sort} LIMIT 5"));
		assert!(!served.contains("TEMP B-TREE"), "ORDER BY {sort} sorted by SQLite:\n{served}");
	}
}
