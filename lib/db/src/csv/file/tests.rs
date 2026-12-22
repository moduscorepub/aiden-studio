//! CSV tables against SQLite itself ([`crate::table::testing`]), and how
//! opening reads a file's dialect, header and types.

use std::{fmt::Write as _, path::Path, sync::Arc};

use rusqlite::{Connection, types::Value};

use super::{File, head};
use crate::table::{
	Error, Source, Table, create_sql,
	load::Reading,
	prune, register,
	testing::{column, rows, same_filters, same_pages, same_sorts},
};

/// `text` written to `name` in a new directory, opened as table `t`.
fn table(name: &str, text: &[u8], options: &str) -> (tempfile::TempDir, Connection) {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join(name);
	std::fs::write(&path, text).unwrap();
	let db = Connection::open_in_memory().unwrap();
	register(&db).unwrap();
	let sql = create_sql("csv", "t", &path);
	let sql = if options.is_empty() {
		sql
	} else {
		sql.replace("')", &format!("', {options})"))
	};
	db.execute_batch(&sql).unwrap();
	(dir, db)
}

/// The table's columns as (name, declared type).
fn columns(db: &Connection) -> Vec<(String, String)> {
	let mut statement = db
		.prepare("SELECT name, type FROM pragma_table_info('t')")
		.unwrap();
	statement
		.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
		.unwrap()
		.collect::<Result<_, _>>()
		.unwrap()
}

fn text(s: &str) -> Value {
	Value::Text(s.to_owned())
}

fn named(names: &[(&str, &str)]) -> Vec<(String, String)> {
	names
		.iter()
		.map(|(n, t)| ((*n).to_owned(), (*t).to_owned()))
		.collect()
}

#[test]
fn types_follow_every_value_and_codes_stay_text() {
	let (_dir, db) =
		table("people.csv", b"id,name,score,zip,mixed\n1,ann,9.5,02134,3\n2,bob,7,90210,x\n", "");
	assert_eq!(
		columns(&db),
		named(&[
			("id", "BIGINT"),
			("name", "TEXT"),
			("score", "DOUBLE"),
			("zip", "TEXT"),
			("mixed", "TEXT")
		])
	);
	assert_eq!(rows(&db, "SELECT * FROM t"), [
		vec![Value::Integer(1), text("ann"), Value::Real(9.5), text("02134"), text("3")],
		vec![Value::Integer(2), text("bob"), Value::Real(7.0), text("90210"), text("x")],
	]);
}

#[test]
fn separators_are_sniffed_or_follow_the_extension() {
	let (_dir, db) = table("semi.csv", b"a;b\n1;2\n3;4\n", "");
	assert_eq!(rows(&db, "SELECT a, b FROM t"), [[Value::Integer(1), Value::Integer(2)], [
		Value::Integer(3),
		Value::Integer(4)
	]]);
	let (_dir, db) = table("pipes.csv", b"a|b|c\n1|x,y|3\n", "");
	assert_eq!(rows(&db, "SELECT * FROM t"), [[Value::Integer(1), text("x,y"), Value::Integer(3)]]);
	// No trailing line break; commas in a tab file stay data.
	let (_dir, db) = table("tabs.tsv", b"x\ty\n1,5\t2", "");
	assert_eq!(rows(&db, "SELECT x, y FROM t"), [[text("1,5"), Value::Integer(2)]]);
	let (_dir, db) = table("one.csv", b"v\n1\n2\n", "");
	assert_eq!(column::<i64>(&db, "SELECT v FROM t"), [1, 2]);
}

#[test]
fn first_rows_name_columns_only_when_they_look_like_names() {
	let (_dir, db) = table("numbers.csv", b"1,2\n3,4\n", "");
	assert_eq!(columns(&db), named(&[("column1", "BIGINT"), ("column2", "BIGINT")]));
	assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), [2]);
	let (_dir, db) = table("repeated.csv", b"a,a\nb,c\n", "");
	assert_eq!(columns(&db), named(&[("column1", "TEXT"), ("column2", "TEXT")]));
	let (_dir, db) = table("words.csv", b"city,country\nOslo,Norway\n", "");
	assert_eq!(columns(&db), named(&[("city", "TEXT"), ("country", "TEXT")]));
	let (_dir, db) = table("forced.csv", b"city,country\nOslo,Norway\n", "header=no");
	assert_eq!(column::<String>(&db, "SELECT column1 FROM t"), ["city", "Oslo"]);
	let (_dir, db) = table("forced.csv", b"a;b\n1;2\n", "separator=';', header=yes");
	assert_eq!(column::<i64>(&db, "SELECT b FROM t"), [2]);
}

#[test]
fn quotes_line_breaks_and_ragged_rows_read_as_import_reads_them() {
	let csv = "\u{feff}name,note\r\n\"Smith, J\",\"line1\nline2\"\r\n\r\n\"say \
	           \"\"hi\"\"\",\r\nshort\r\nx,y,extra\r\n";
	let (_dir, db) = table("quoted.csv", csv.as_bytes(), "");
	assert_eq!(columns(&db), named(&[("name", "TEXT"), ("note", "TEXT")]));
	assert_eq!(rows(&db, "SELECT * FROM t"), [
		vec![text("Smith, J"), text("line1\nline2")],
		vec![text("say \"hi\""), Value::Null],
		vec![text("short"), Value::Null],
		vec![text("x"), text("y")],
	]);
	// A lone carriage return ends a row; a quoted empty field is a row.
	let (_dir, db) = table("mac.csv", b"v\r1\r\"\"\r\r2", "");
	assert_eq!(rows(&db, "SELECT v FROM t"), [[Value::Integer(1)], [Value::Null], [
		Value::Integer(2)
	]]);
}

#[test]
fn unreadable_files_and_options_fail_to_open() {
	let dir = tempfile::tempdir().unwrap();
	let db = Connection::open_in_memory().unwrap();
	register(&db).unwrap();
	let open = |name: &str, bytes: &[u8], options: &str| {
		let path = dir.path().join(name);
		std::fs::write(&path, bytes).unwrap();
		let sql = create_sql("csv", "t", &path).replace("')", &format!("'{options})"));
		db.execute_batch(&sql).unwrap_err().to_string()
	};
	assert!(open("wide.csv", b"\xff\xfea\x00", "").contains("UTF-16"));
	assert!(open("empty.csv", b"\n\n", "").contains("holds no rows"));
	assert!(open("ok.csv", b"a\n1\n", ", delimiter=';'").contains("not `delimiter`"));
	assert!(open("ok.csv", b"a\n1\n", ", separator='ab'").contains("one ASCII character"));
}

/// A CSV of several chunks: `id` ascending, `grp` scattered, `val` reals
/// with gaps, `name` text with gaps, `day` ISO dates, `code` zero-padded,
/// `note` quoted with commas and line breaks every so often.
fn fixture(path: &Path) -> i64 {
	const ROWS: i64 = 120_000;
	let mut csv = String::from("id,grp,val,name,day,code,note\n");
	for i in 0..ROWS {
		let val = if i % 97 == 0 {
			String::new()
		} else {
			format!("{:.3}", (i as f64).sin() * 100.0)
		};
		let name = if i % 50 == 7 {
			String::new()
		} else {
			format!("name-{:06}", i * 31 % ROWS)
		};
		let note = if i % 1000 == 3 {
			"\"a, b\nc \"\"d\"\"\""
		} else {
			"plain"
		};
		let day = 1 + i / 4000;
		writeln!(csv, "{i},{},{val},{name},2024-01-{day:02},{:05},{note}", i * 7919 % 100, i % 777)
			.unwrap();
	}
	std::fs::write(path, csv).unwrap();
	ROWS
}

#[test]
fn filters_pages_and_sorts_return_what_sqlite_returns() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fixture.csv");
	let rows_written = fixture(&path);
	let db = crate::table::testing::open("csv", &path);
	assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), [rows_written]);
	assert_eq!(column::<String>(&db, "SELECT note FROM t WHERE id = 3"), ["a, b\nc \"d\""]);
	same_filters(&db, &[
		"id = 1234",
		"id BETWEEN 50000 AND 50100",
		"id IN (5, 77777, 119999, 200000)",
		"id > '119990'",
		"id = 42.0",
		"grp = 13 AND id < 30000",
		"val > 99.9",
		"val IS NULL",
		"name = 'name-000031'",
		"name > 'name-11'",
		"name IS NULL",
		"day = '2024-01-07'",
		"day >= '2024-01-29'",
		"code = '00042'",
		"code = 42",
		"note <> 'plain'",
		"rowid BETWEEN 70000 AND 70010",
	]);
	same_pages(&db, &[(0, 25), (49_990, 30), (119_990, 50), (130_000, 5)]);
	same_sorts(&db, &["name, id", "val DESC, id", "day DESC, grp, id", "code, id DESC"], &[
		(0, 20),
		(60_000, 37),
		(119_980, 30),
	]);
}

#[test]
fn a_head_holds_the_leading_rows_and_its_rest_the_whole_file() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fixture.csv");
	let total = fixture(&path) as u64;
	let rows = |t: &dyn Table| t.chunks().last().map_or(0, |c| c.end);
	let opened = head(&path, 100_000).unwrap();
	let leading = rows(opened.table.as_ref());
	assert!(leading > 0 && leading < total / 4, "{leading} leading rows");
	let reading = Reading::default();
	let whole = opened.rest.expect("more to read")(&reading).unwrap();
	let (read, size) = reading.progress();
	assert!(size > 0 && read == size, "{read} of {size} bytes read");
	assert_eq!(rows(whole.as_ref()), total);
	assert_eq!(opened.table.fields(), whole.fields());
	let columns: Vec<usize> = (0..whole.fields().len()).collect();
	let leading_rows = 0..leading;
	let first = std::slice::from_ref(&leading_rows);
	assert_eq!(
		opened.table.read_columns(&columns, first).unwrap(),
		whole.read_columns(&columns, first).unwrap(),
		"the leading rows are the file's first, quoted line breaks and all"
	);
	let stopping = Reading::default();
	stopping.stop();
	let stopped = head(&path, 100_000).unwrap().rest.unwrap()(&stopping);
	assert!(matches!(stopped, Err(Error::Interrupted)));
	let small = head(&path, u64::MAX).unwrap();
	assert!(small.rest.is_none(), "a file within the budget opens whole");
	assert_eq!(rows(small.table.as_ref()), total);
}

#[test]
fn statistics_skip_chunks() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fixture.csv");
	let total = fixture(&path) as u64;
	let file = File::open(&path, None, None, u64::MAX, &Reading::default()).unwrap();
	assert!(file.chunks().len() > 4, "{} chunks", file.chunks().len());
	let source = Source::new(Arc::new(file));
	let term = |rhs: Value, column: usize| {
		prune::Term::compare(&source, column, (&rhs).into(), prune::Test::Eq).unwrap()
	};
	// `id` is sorted: the one chunk holding 77 777.
	let kept = prune::ranges(&source, 0..total, &[term(Value::Integer(77_777), 0)]);
	assert_eq!(kept.len(), 1);
	assert!(kept[0].contains(&77_777) && kept[0].end - kept[0].start < total / 4, "{kept:?}");
	// So is `day`, as text.
	let kept = prune::ranges(&source, 0..total, &[term(text("2024-01-30"), 4)]);
	assert!(kept.iter().map(|r| r.end - r.start).sum::<u64>() < total / 4, "{kept:?}");
	// `grp` is scattered: every chunk may hold 13.
	let everything = prune::ranges(&source, 0..total, &[term(Value::Integer(13), 1)]);
	assert_eq!(everything, vec![0..total]);
}
