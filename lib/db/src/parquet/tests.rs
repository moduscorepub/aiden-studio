//! Parquet tables against SQLite itself ([`crate::table::testing`]), and
//! the Arrow types a Parquet file holds as SQLite values.

use std::{path::Path, sync::Arc};

use arrow_array::{
	ArrayRef, BinaryArray, BooleanArray, Date32Array, Decimal128Array, DictionaryArray,
	DurationMillisecondArray, FixedSizeBinaryArray, Float32Array, Float64Array, Int8Array,
	Int32Array, Int64Array, RecordBatch, StringArray, StructArray, Time64MicrosecondArray,
	TimestampMicrosecondArray, TimestampMillisecondArray, UInt32Array, UInt64Array,
	builder::{Int32Builder, ListBuilder, MapBuilder, StringBuilder},
	types::Int32Type,
};
use arrow_schema::{DataType, Field, Schema};
use parquet::{
	arrow::ArrowWriter,
	basic::Compression,
	file::properties::{EnabledStatistics, WriterProperties},
};
use rusqlite::{Connection, types::Value};

use super::file::File;
use crate::table::{
	Source, create_sql, prune, register,
	testing::{column, plan, rows, same_filters, same_pages, same_sorts},
};

/// Rows of the large fixture.
const ROWS: i64 = 10_000;

fn write(path: &Path, batch: &RecordBatch, properties: WriterProperties) {
	let file = std::fs::File::create(path).unwrap();
	let mut writer = ArrowWriter::try_new(file, batch.schema(), Some(properties)).unwrap();
	writer.write(batch).unwrap();
	writer.close().unwrap();
}

/// 10 000 rows in row groups of 1 000 and pages of 100, page statistics:
/// sorted (`id`, `day`, `ts`), scattered (`grp`, `name`), nullable and
/// NaN-holding (`val`) columns.
fn fixture(path: &Path) {
	let n = ROWS as usize;
	let id = Int64Array::from_iter_values(0..ROWS);
	let grp = Int32Array::from_iter_values((0..ROWS).map(|i| (i * 7919 % 100) as i32));
	let val = Float64Array::from_iter((0..ROWS).map(|i| match i {
		i if i % 97 == 0 => None,
		i if i % 89 == 0 => Some(f64::NAN),
		i => Some((i as f64).sin() * 100.0),
	}));
	let name = StringArray::from_iter(
		(0..ROWS).map(|i| (i % 50 != 7).then(|| format!("name-{:05}", i * 31 % ROWS))),
	);
	let day = Date32Array::from_iter_values((0..ROWS).map(|i| 19_000 + (i / 10) as i32));
	let ts = TimestampMillisecondArray::from_iter_values(
		(0..ROWS).map(|i| 1_672_531_200_000 + i * 3_600_000),
	)
	.with_timezone("UTC");
	let price = Decimal128Array::from_iter_values((0..ROWS).map(|i| i128::from(i * 3 - 5000)))
		.with_precision_and_scale(10, 2)
		.unwrap();
	let tag: DictionaryArray<Int32Type> = (0..ROWS)
		.map(|i| ["a", "b", "c"].get((i % 4) as usize).copied())
		.collect();
	let big = UInt64Array::from_iter_values((0..ROWS as u64).map(|i| {
		if i % 1000 == 999 {
			u64::MAX - i
		} else {
			i * 1_000_003
		}
	}));
	let flag = BooleanArray::from_iter((0..ROWS).map(|i| Some(i % 3 == 0)));
	let columns: Vec<(&str, ArrayRef)> = vec![
		("id", Arc::new(id)),
		("grp", Arc::new(grp)),
		("val", Arc::new(val)),
		("name", Arc::new(name)),
		("day", Arc::new(day)),
		("ts", Arc::new(ts)),
		("price", Arc::new(price)),
		("tag", Arc::new(tag)),
		("big", Arc::new(big)),
		("flag", Arc::new(flag)),
	];
	let batch = RecordBatch::try_from_iter(columns).unwrap();
	assert_eq!(batch.num_rows(), n);
	let properties = WriterProperties::builder()
		.set_max_row_group_row_count(Some(1000))
		.set_data_page_row_count_limit(100)
		.set_write_batch_size(100)
		.set_statistics_enabled(EnabledStatistics::Page)
		.set_compression(Compression::SNAPPY)
		.build();
	write(path, &batch, properties);
}

/// The fixture as `t`, its rows copied into `copy`
/// ([`crate::table::testing::open`]).
fn open_fixture() -> (tempfile::TempDir, Connection) {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fixture.parquet");
	fixture(&path);
	let db = crate::table::testing::open("parquet", &path);
	(dir, db)
}

#[test]
fn values_map_to_sqlite_types() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("types.parquet");
	let mut list = ListBuilder::new(Int32Builder::new());
	list.append_value([Some(1), Some(2)]);
	list.append_value([]);
	list.append_null();
	let mut map = MapBuilder::new(None, StringBuilder::new(), Int32Builder::new());
	map.keys().append_value("k");
	map.values().append_value(1);
	map.append(true).unwrap();
	map.append(true).unwrap();
	map.append(false).unwrap();
	let point = StructArray::try_new(
		vec![Field::new("a", DataType::Int32, true), Field::new("b", DataType::Utf8, true)].into(),
		vec![
			Arc::new(Int32Array::from(vec![Some(1), None, None])),
			Arc::new(StringArray::from(vec![Some("x\"y"), Some("z"), None])),
		],
		Some(vec![true, true, false].into()),
	)
	.unwrap();
	let uuid = FixedSizeBinaryArray::try_from_sparse_iter_with_size(
		[Some([0x12_u8; 16]), None, None].into_iter(),
		16,
	)
	.unwrap();
	let dict: DictionaryArray<Int32Type> = [Some("a"), Some("b"), None].into_iter().collect();
	let columns: Vec<(&str, ArrayRef)> = vec![
		("b", Arc::new(BooleanArray::from(vec![Some(true), Some(false), None]))),
		("i8", Arc::new(Int8Array::from(vec![Some(-1), Some(2), None]))),
		("u32", Arc::new(UInt32Array::from(vec![Some(4_000_000_000), Some(0), None]))),
		("u64", Arc::new(UInt64Array::from(vec![Some(u64::MAX), Some(7), None]))),
		("f", Arc::new(Float32Array::from(vec![Some(1.5), Some(f32::NAN), None]))),
		(
			"d",
			Arc::new(
				Decimal128Array::from(vec![Some(12_345), Some(-5), None])
					.with_precision_and_scale(10, 2)
					.unwrap(),
			),
		),
		("s", Arc::new(StringArray::from(vec![Some("héllo"), Some(""), None]))),
		("bin", Arc::new(BinaryArray::from(vec![Some(&b"\x00\x01"[..]), Some(&b""[..]), None]))),
		("uuid", Arc::new(uuid)),
		("date", Arc::new(Date32Array::from(vec![Some(0), Some(-1), None]))),
		(
			"ts",
			Arc::new(TimestampMicrosecondArray::from(vec![
				Some(1_700_000_000_000_001),
				Some(-1),
				None,
			])),
		),
		(
			"tz",
			Arc::new(
				TimestampMillisecondArray::from(vec![Some(0), Some(1_500), None])
					.with_timezone("+02:00"),
			),
		),
		("t", Arc::new(Time64MicrosecondArray::from(vec![Some(45_296_789_000), Some(0), None]))),
		("dur", Arc::new(DurationMillisecondArray::from(vec![Some(1_500), Some(-2), None]))),
		("list", Arc::new(list.finish())),
		("point", Arc::new(point)),
		("map", Arc::new(map.finish())),
		("dict", Arc::new(dict)),
	];
	let batch = RecordBatch::try_from_iter(columns).unwrap();
	// Mark the UUIDs as such, as Arrow writers do.
	let fields = batch
		.schema()
		.fields()
		.iter()
		.map(|f| {
			let f = f.as_ref().clone();
			if f.name() == "uuid" {
				let name = ("ARROW:extension:name".to_owned(), "arrow.uuid".to_owned());
				f.with_metadata(std::collections::HashMap::from([name]))
			} else {
				f
			}
		})
		.collect::<Vec<_>>();
	let batch =
		RecordBatch::try_new(Arc::new(Schema::new(fields)), batch.columns().to_vec()).unwrap();
	let properties = WriterProperties::builder()
		.set_compression(Compression::ZSTD(Default::default()))
		.build();
	write(&path, &batch, properties);

	let db = Connection::open_in_memory().unwrap();
	register(&db).unwrap();
	db.execute_batch(&create_sql("parquet", "types", &path))
		.unwrap();
	let declared = column::<String>(&db, "SELECT type FROM pragma_table_info('types')");
	assert_eq!(declared, [
		"BOOLEAN",
		"TINYINT",
		"UINTEGER",
		"UBIGINT",
		"FLOAT",
		"DECIMAL(10,2)",
		"TEXT",
		"BLOB",
		"UUID",
		"DATE",
		"TIMESTAMP",
		"TIMESTAMPTZ",
		"TIME",
		"DURATION_MS",
		"JSON",
		"JSON",
		"JSON",
		"TEXT"
	]);
	let text = |s: &str| Value::Text(s.to_owned());
	let got = rows(&db, "SELECT * FROM types");
	assert_eq!(got[0], [
		Value::Integer(1),
		Value::Integer(-1),
		Value::Integer(4_000_000_000),
		Value::Real(u64::MAX as f64),
		Value::Real(1.5),
		Value::Real(123.45),
		text("héllo"),
		Value::Blob(vec![0, 1]),
		text("12121212-1212-1212-1212-121212121212"),
		text("1970-01-01"),
		text("2023-11-14 22:13:20.000001"),
		text("1970-01-01 00:00:00.000Z"),
		text("12:34:56.789000"),
		Value::Integer(1_500),
		text("[1,2]"),
		text(r#"{"a":1,"b":"x\"y"}"#),
		text(r#"{"k":1}"#),
		text("a"),
	]);
	assert_eq!(got[1], [
		Value::Integer(0),
		Value::Integer(2),
		Value::Integer(0),
		Value::Integer(7),
		// SQLite has no NaN.
		Value::Null,
		Value::Real(-0.05),
		text(""),
		Value::Blob(Vec::new()),
		Value::Null,
		text("1969-12-31"),
		text("1969-12-31 23:59:59.999999"),
		text("1970-01-01 00:00:01.500Z"),
		text("00:00:00.000000"),
		Value::Integer(-2),
		text("[]"),
		text(r#"{"a":null,"b":"z"}"#),
		text("{}"),
		text("b"),
	]);
	assert!(got[2].iter().all(|v| *v == Value::Null), "{:?}", got[2]);
	// What SQLite does with them: date functions read the dates, JSON
	// functions the nested values.
	assert_eq!(column::<String>(&db, "SELECT date(ts, '+1 day') FROM types LIMIT 1"), [
		"2023-11-15"
	]);
	assert_eq!(column::<i64>(&db, "SELECT json_extract(point, '$.a') FROM types LIMIT 1"), [1]);
}

#[test]
fn filters_return_what_sqlite_returns() {
	let (_dir, db) = open_fixture();
	let filters = [
		"id = 1234",
		"id > 9990",
		"id BETWEEN 2500 AND 2600",
		"id IN (5, 5000, 9999, 12345)",
		"id < 0",
		"id >= 9999.5",
		"id = '42'",
		"id = 42.0",
		"id > '9990'",
		"id < 'x'",
		"grp = 13",
		"grp IN (1, 2) AND id < 3000",
		"grp != 0",
		"val > 50",
		"val IS NULL",
		"val IS NOT NULL AND val < -99",
		"name = 'name-00031'",
		"name > 'name-09'",
		"name LIKE 'name-001%'",
		"name IS NULL",
		"name < 5",
		"day = '2022-01-08'",
		"day >= '2022-03-01'",
		"day < '2022'",
		"day > 2022",
		"day = 19000",
		"ts >= '2023-06-01 00:00:00'",
		"ts < '2023-01-02'",
		"price > 0",
		"price = 10.5",
		"price = '-50'",
		"flag = 1",
		"tag = 'b'",
		"tag IS NULL",
		"tag IN ('a', 'c') AND grp > 90",
		"big > 9223372036854775807",
		"big = 5000015",
		"rowid = 77",
		"rowid > 9000 AND rowid < 9010",
		"rowid IN (1, 2, 3, 20000)",
		"rowid >= 9998.5",
		"grp = 5 AND day > '2022-02-01'",
		"name = 'name-00031' OR id = 3",
	];
	same_filters(&db, &filters);
	// The comparisons reached the table; the rest SQLite filtered alone.
	let reached = plan(&db, "SELECT * FROM t WHERE id > 5 AND day = '2022-01-08'");
	assert!(reached.contains("c0>") && reached.contains("c4="), "{reached}");
}

#[test]
fn statistics_skip_row_groups_and_pages() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fixture.parquet");
	fixture(&path);
	let source = Source::new(Arc::new(File::open(&path).unwrap()));
	let db = Connection::open_in_memory().unwrap();
	let term = |sql: &str, column: usize, make: fn(_) -> prune::Test| {
		let rhs: Value = db
			.query_row(&format!("SELECT {sql}"), [], |r| r.get(0))
			.unwrap();
		prune::Term::compare(&source, column, (&rhs).into(), make).unwrap()
	};
	// `id` is sorted: one page of 100 rows.
	let ids = [term("1234", 0, prune::Test::Eq)];
	let one = |range: std::ops::Range<u64>| vec![range];
	assert_eq!(prune::ranges(&source, 0..ROWS as u64, &ids), one(1200..1300));
	// Ten rows a day: the page holding 2022-01-08 (day 19007).
	let days = [term("'2022-01-08'", 4, prune::Test::Eq)];
	assert_eq!(prune::ranges(&source, 0..ROWS as u64, &days), one(0..100));
	// Rowid bounds intersect.
	assert_eq!(prune::ranges(&source, 1250..5000, &ids), one(1250..1300));
	// `grp` is scattered: nothing to skip.
	let grp = [term("13", 1, prune::Test::Eq)];
	assert_eq!(prune::ranges(&source, 0..ROWS as u64, &grp), one(0..ROWS as u64));
}

#[test]
fn pages_and_sorts_return_what_sqlite_returns() {
	let (_dir, db) = open_fixture();
	same_pages(&db, &[(0, 25), (995, 10), (5_000, 1_000), (9_990, 50), (20_000, 5)]);
	let sorts = [
		"name, id",
		"val DESC, id",
		"day DESC, grp, id",
		"price, id DESC",
		"tag, ts DESC",
		"big DESC",
		"flag, name DESC, id",
	];
	same_sorts(&db, &sorts, &[(0, 20), (4_321, 37), (9_990, 30)]);
	// With a filter SQLite sorts what passes.
	let filtered = "WHERE grp < 10 ORDER BY name, id LIMIT 30 OFFSET 40";
	assert_eq!(
		column::<i64>(&db, &format!("SELECT rowid FROM t {filtered}")),
		column::<i64>(&db, &format!("SELECT rowid - 1 FROM copy {filtered}")),
	);
}

#[test]
fn metadata_functions_describe_the_file() {
	let (dir, db) = open_fixture();
	let path = dir.path().join("fixture.parquet");
	let path = path.to_string_lossy().replace('\'', "''");
	let file = rows(
		&db,
		&format!("SELECT num_rows, num_row_groups, num_columns FROM parquet_file_metadata('{path}')"),
	);
	assert_eq!(file, [[Value::Integer(ROWS), Value::Integer(10), Value::Integer(10)]]);
	let chunks = column::<i64>(&db, &format!("SELECT count(*) FROM parquet_metadata('{path}')"));
	assert_eq!(chunks, [100]);
	let bounds = rows(
		&db,
		&format!(
			"SELECT stats_min, stats_max, compression, has_page_index FROM \
			 parquet_metadata('{path}') WHERE path = 'day' AND row_group = 1"
		),
	);
	assert_eq!(bounds, [[
		Value::Text("2022-04-18".into()),
		Value::Text("2022-07-26".into()),
		Value::Text("SNAPPY".into()),
		Value::Integer(1),
	]]);
	let schema =
		column::<String>(&db, &format!("SELECT path FROM parquet_schema('{path}') WHERE depth = 0"));
	assert_eq!(schema, ["id", "grp", "val", "name", "day", "ts", "price", "tag", "big", "flag"]);
	let keys = column::<String>(&db, &format!("SELECT key FROM parquet_kv_metadata('{path}')"));
	assert_eq!(keys, ["ARROW:schema"]);
	let missing = db
		.prepare("SELECT * FROM parquet_schema")
		.and_then(|mut s| s.query([])?.next().map(|_| ()));
	assert!(missing.is_err());
}

#[test]
fn relative_paths_start_at_the_database() {
	let dir = tempfile::tempdir().unwrap();
	fixture(&dir.path().join("fixture.parquet"));
	let file = dir.path().join("main.db");
	{
		let db = Connection::open(&file).unwrap();
		register(&db).unwrap();
		db.execute_batch("CREATE VIRTUAL TABLE t USING parquet('fixture.parquet')")
			.unwrap();
	}
	let db = Connection::open(&file).unwrap();
	register(&db).unwrap();
	assert_eq!(column::<i64>(&db, "SELECT count(*) FROM t"), [ROWS]);
	let file_rows =
		column::<i64>(&db, "SELECT num_rows FROM parquet_file_metadata('fixture.parquet')");
	assert_eq!(file_rows, [ROWS]);
}

#[test]
fn files_that_are_not_parquet_fail_to_open() {
	let dir = tempfile::tempdir().unwrap();
	let path = dir.path().join("fake.parquet");
	std::fs::write(&path, b"not parquet at all").unwrap();
	let db = Connection::open_in_memory().unwrap();
	register(&db).unwrap();
	let error = db
		.execute_batch(&create_sql("parquet", "t", &path))
		.unwrap_err()
		.to_string();
	assert!(error.contains("not a readable Parquet file"), "{error}");
	let missing = db.execute_batch(&create_sql("parquet", "u", &dir.path().join("none.parquet")));
	assert!(missing.unwrap_err().to_string().contains("cannot read"));
}
