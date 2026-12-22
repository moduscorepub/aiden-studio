use serde_json::json;
use aiden_db::sqlite::Value;

use super::{
	Inbox,
	browse::model::{QueryModel, Source},
	read_cell, read_query,
};
use crate::{settings::sqlite::SqliteSettings, view::read::Caps};

#[test]
fn storage_values_keep_types_and_cap_unicode_text() {
	let caps = Caps { chars: 2, ..Caps::default() };
	assert_eq!(read_cell(&Value::Null, &caps), json!(null));
	assert_eq!(read_cell(&Value::Integer(42), &caps), json!(42));
	assert_eq!(read_cell(&Value::Real(2.5), &caps), json!(2.5));
	assert_eq!(read_cell(&Value::Text(String::from("é界tail")), &caps), json!("é界"));
	assert_eq!(read_cell(&Value::Blob(vec![0, 1, 2]), &caps), json!({ "blob": 3 }));
}

#[test]
fn unknown_queries_are_not_reported_as_loaded_empty_results() {
	let value = read_query(&QueryModel::new(), &Caps::default());
	assert_eq!(value["count"], json!({ "state": "unknown" }));
	assert_eq!(value["loaded"], 0);
	assert_eq!(value["rows"], json!([]));
}

#[test]
fn cached_rows_distinguish_sql_null_from_unloaded_and_obey_pagination() {
	let db = super::memory_db("");
	let mut model = QueryModel::new();
	let mut source = Source::new(
		String::from(
			"SELECT NULL AS a UNION ALL SELECT 'é界tail' UNION ALL SELECT 2 UNION ALL SELECT 3 UNION \
			 ALL SELECT 4 UNION ALL SELECT 5",
		),
		&SqliteSettings::default(),
	);
	source.chunk = 2;
	source.thumbs = false;
	model.start(&db, source, false);
	let mut inbox = Inbox::default();
	while model.busy() {
		db.settle();
		inbox.fill(&db);
		model.poll(&mut inbox);
		model.follow_up(&db);
	}
	let caps = Caps { rows: 1, chars: 2, ..Caps::default() };
	let first = read_query(&model, &caps);
	assert_eq!(first["rows"], json!([[null]]));
	assert_eq!(first["unloaded"], 0);
	assert_eq!(first["more"], 5);
	let second = read_query(&model, &Caps { from: Some(2), ..caps });
	assert_eq!(second["rows"], json!([["é界"]]));
	assert_eq!(second["chars_clipped"], 1);
	let missing = read_query(&model, &Caps { from: Some(5), ..caps });
	assert_eq!(missing["rows"], json!([null]));
	assert_eq!(missing["unloaded"], 1);
	let empty = read_query(&model, &Caps { rows: 0, ..caps });
	assert_eq!(empty["rows"], json!([]));
	assert_eq!(empty["more"], 6);
	let past = read_query(&model, &Caps { from: Some(usize::MAX), ..caps });
	assert_eq!(past["rows"], json!([]));
	assert_eq!(past["more"], 0);
}
