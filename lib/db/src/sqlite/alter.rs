//! Rebuilding a table into a new definition (DB4S `alterTable`), what the
//! Edit Table dialog's OK does.
//!
//! The caller passes the edited [`Table`] and how its columns relate to the
//! old ones ([`Track`]). As much as possible goes through SQLite's own
//! `ALTER TABLE` (rename the table, add columns, rename columns); when the
//! result still differs, the table is rebuilt: a new table under a
//! temporary name, the data copied across, the old table dropped with
//! foreign keys deferred, the new one renamed, and its indices (columns
//! renamed or removed along) and triggers created again. Everything runs
//! in a savepoint that is rolled back on any failure, inside the
//! [`RESTOREPOINT`] so Write or Revert decides in the end.

use serde::{Deserialize, Serialize};

#[cfg(native)]
use crate::sqlite::{
	Error, ObjectId, Result,
	conn::{Conn, RESTOREPOINT, Source, generate_savepoint_name},
	ident,
	schema::{Create, Table},
};

/// How one column of the old table relates to the new one (an entry of
/// DB4S's `AlterTableTrackColumns`). Old columns without an entry keep
/// their name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
	/// The column's name in the old table; `None` for a new column.
	pub old: Option<String>,
	/// Its name in the new table; `None` when it is dropped.
	pub new: Option<String>,
}

impl Track {
	/// Old column `old` is now called `new`.
	pub fn rename(old: impl Into<String>, new: impl Into<String>) -> Self {
		Self { old: Some(old.into()), new: Some(new.into()) }
	}

	/// Column `new` is new.
	pub fn added(new: impl Into<String>) -> Self {
		Self { old: None, new: Some(new.into()) }
	}

	/// Old column `old` is dropped.
	pub fn dropped(old: impl Into<String>) -> Self {
		Self { old: Some(old.into()), new: None }
	}
}

/// What a successful rebuild could not restore.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Altered {
	/// Index and trigger statements that failed to run again (most likely
	/// because they name a renamed or dropped column), for the user to fix
	/// and run by hand.
	pub failed: Vec<String>,
}

impl Altered {
	/// DB4S's notice about the objects that could not be restored; `None`
	/// when all were.
	pub fn message(&self) -> Option<String> {
		if self.failed.is_empty() {
			return None;
		}
		let mut text = aiden_i18n::tr!("alter.restore_objects").into_owned();
		for sql in &self.failed {
			text.push_str(sql);
			text.push('\n');
		}
		Some(text)
	}
}

#[cfg(native)]
/// Changes table `table` into `new_table` (DB4S `alterTable`).
///
/// Moves it to `new_schema` when given. `track` says which old column
/// became which new one; untracked old columns keep their names. The
/// schema is reread afterwards.
pub fn alter_table(
	conn: &mut Conn,
	table: &ObjectId,
	new_table: &Table,
	track: &[Track],
	new_schema: Option<&str>,
) -> Result<Altered> {
	let _span = tracing::debug_span!("sqlite_alter_table").entered();
	// Part 1: check the arguments.
	let schema = if table.schema.is_empty() {
		"main"
	} else {
		table.schema.as_str()
	};
	let new_schema = new_schema.unwrap_or(schema);
	let moving = new_schema != schema;
	let renaming = table.name != new_table.name;
	if (moving || renaming)
		&& conn
			.schema()
			.relation(&ObjectId::new(new_schema, new_table.name.as_str()))
			.is_some()
	{
		return Err(Error::Message(aiden_i18n::tr!(
			"alter.table_exists",
			table = &new_table.name,
			schema = new_schema
		)));
	}
	let mut old_table = conn
		.schema()
		.table(&ObjectId::new(schema, table.name.as_str()))
		.cloned()
		.ok_or_else(|| {
			Error::Message(aiden_i18n::tr!(
				"database.missing_table",
				table = &table.name,
				schema = schema
			))
		})?;
	let mut track: Vec<Track> = track.to_vec();
	for entry in &track {
		if let Some(old) = &entry.old
			&& old_table.find_field(old).is_none()
		{
			return Err(Error::Message(aiden_i18n::tr!("alter.missing_column", column = old)));
		}
	}
	for field in &old_table.fields {
		if !track
			.iter()
			.any(|t| t.old.as_deref() == Some(field.name.as_str()))
		{
			track.push(Track::rename(field.name.as_str(), field.name.as_str()));
		}
	}
	for entry in &track {
		if let Some(new) = &entry.new
			&& new_table.find_field(new).is_none()
		{
			return Err(Error::Message(aiden_i18n::tr!("alter.missing_column", column = new)));
		}
	}
	if !moving && old_table == *new_table {
		return Ok(Altered::default());
	}
	conn.set_savepoint(RESTOREPOINT)?;
	let savepoint = generate_savepoint_name("renamecolumn");
	conn.set_savepoint(&savepoint).map_err(|error| {
		Error::Message(aiden_i18n::tr!("alter.create_savepoint", error = error.to_string()))
	})?;
	match rebuild(conn, schema, new_schema, &mut old_table, new_table, track, &savepoint) {
		Ok(altered) => {
			conn.reload_schema()?;
			Ok(altered)
		},
		Err(error) => {
			conn.revert_to_savepoint(&savepoint)?;
			Err(error)
		},
	}
}

#[cfg(native)]
/// Parts 2 and 3 of [`alter_table`], inside its savepoint (rolled back by
/// the caller on error).
fn rebuild(
	conn: &mut Conn,
	schema: &str,
	new_schema: &str,
	old_table: &mut Table,
	new_table: &Table,
	mut track: Vec<Track>,
	savepoint: &str,
) -> Result<Altered> {
	// Part 2: what SQLite's ALTER TABLE can do.
	let moving = new_schema != schema;
	let renamed = ObjectId::new(schema, new_table.name.as_str());
	if !moving && old_table.name != new_table.name {
		conn.rename_table_quiet(schema, &old_table.name, &new_table.name)?;
	}
	let mut columns: Vec<String> = old_table.fields.iter().map(|f| f.name.clone()).collect();
	for field in &new_table.fields {
		if track
			.iter()
			.any(|t| t.old.is_none() && t.new.as_deref() == Some(field.name.as_str()))
		{
			let sql =
				format!("ALTER TABLE {} ADD COLUMN {}", renamed.qualified(), field.sql_with("", " "));
			conn.exec(&sql, Source::App)?;
			columns.push(field.name.clone());
		}
	}
	for entry in &mut track {
		let (Some(old), Some(new)) = (&entry.old, &entry.new) else {
			continue;
		};
		// A name still taken (swapped or chained names) is left to the
		// rebuild, which copies the column under its new name.
		if old == new
			|| columns
				.iter()
				.any(|c| c.eq_ignore_ascii_case(new) && !c.eq_ignore_ascii_case(old))
		{
			continue;
		}
		let sql = format!(
			"ALTER TABLE {} RENAME COLUMN {} TO {}",
			renamed.qualified(),
			ident::quote(old),
			ident::quote(new)
		);
		conn.exec(&sql, Source::App).map_err(|error| {
			Error::Message(aiden_i18n::tr!("alter.rename_column", error = error.to_string()))
		})?;
		if let Some(column) = columns.iter_mut().find(|c| *c == old) {
			column.clone_from(new);
		}
		entry.old = Some(new.clone());
	}
	conn.reload_schema()?;
	*old_table = conn.schema().table(&renamed).cloned().ok_or_else(|| {
		Error::Message(aiden_i18n::tr!(
			"database.missing_table",
			table = &new_table.name,
			schema = schema
		))
	})?;
	if !moving && *old_table == *new_table {
		conn.release_savepoint(savepoint).map_err(|error| {
			Error::Message(aiden_i18n::tr!("alter.release_savepoint", error = error.to_string()))
		})?;
		return Ok(Altered::default());
	}

	// Part 3: rebuild.
	let mut temp = new_table.clone();
	temp.name = conn.temporary_table_name(new_schema);
	conn
		.exec(&temp.sql(new_schema, Create::Plain), Source::App)
		.map_err(|error| {
			Error::Message(aiden_i18n::tr!("alter.create_table", error = error.to_string()))
		})?;
	let mut from = Vec::new();
	let mut to = Vec::new();
	for entry in &track {
		let (Some(old), Some(new)) = (&entry.old, &entry.new) else {
			continue;
		};
		if new_table
			.find_field(new)
			.is_some_and(|f| f.generated.is_some())
		{
			continue;
		}
		from.push(ident::quote(old));
		to.push(ident::quote(new));
	}
	if !from.is_empty() {
		let sql = format!(
			"INSERT INTO {}.{} ({}) SELECT {} FROM {}.{}",
			ident::quote(new_schema),
			ident::quote(&temp.name),
			to.join(","),
			from.join(","),
			ident::quote(schema),
			ident::quote(&old_table.name)
		);
		conn.exec(&sql, Source::App).map_err(|error| {
			Error::Message(aiden_i18n::tr!("alter.copy_table", error = error.to_string()))
		})?;
	}
	let saved = related_objects(conn, schema, new_schema, &old_table.name, &track);
	let deferred = conn
		.pragma("main", "defer_foreign_keys")?
		.text()
		.into_owned();
	conn.set_pragma("main", "defer_foreign_keys", "1")?;
	conn
		.exec(
			&format!("DROP TABLE {}.{}", ident::quote(schema), ident::quote(&old_table.name)),
			Source::App,
		)
		.map_err(|error| {
			Error::Message(aiden_i18n::tr!("alter.delete_table", error = error.to_string()))
		})?;
	// Views and other tables' triggers still name the dropped table, so
	// SQLite's rename check would fail on them; the legacy rename leaves
	// them alone, and they name the rebuilt table once it has the name.
	let legacy = conn
		.pragma("main", "legacy_alter_table")?
		.text()
		.into_owned();
	conn.exec("PRAGMA legacy_alter_table = 1;", Source::App)?;
	let renamed = conn.rename_table_quiet(new_schema, &temp.name, &new_table.name);
	conn.exec(&format!("PRAGMA legacy_alter_table = {};", ident::string(&legacy)), Source::App)?;
	renamed?;
	conn.set_pragma("main", "defer_foreign_keys", &deferred)?;
	let mut altered = Altered::default();
	for sql in saved {
		if conn.exec(&sql, Source::App).is_err() {
			altered.failed.push(sql);
		}
	}
	conn.release_savepoint(savepoint).map_err(|error| {
		Error::Message(aiden_i18n::tr!("alter.release_savepoint", error = error.to_string()))
	})?;
	Ok(altered)
}

#[cfg(native)]
/// The statements that recreate the indices and triggers of table `name`
/// in `schema` after it is dropped (DB4S `saveRelatedObjects`): indices
/// with renamed columns renamed and dropped ones removed (an index left
/// without columns is not recreated), moved to `new_schema`; triggers as
/// written.
fn related_objects(
	conn: &Conn,
	schema: &str,
	new_schema: &str,
	name: &str,
	track: &[Track],
) -> Vec<String> {
	let Some(objects) = conn.schema().objects(schema) else {
		return Vec::new();
	};
	let mut saved = Vec::new();
	for index in objects.indices.values().filter(|i| i.table == name) {
		if !index.fully_parsed {
			saved.push(format!("{};", index.original_sql));
			continue;
		}
		let mut index = index.clone();
		for entry in track {
			let Some(old) = &entry.old else { continue };
			match &entry.new {
				Some(new) => {
					for column in index
						.columns
						.iter_mut()
						.filter(|c| !c.is_expr && c.name_or_expr == *old)
					{
						column.name_or_expr.clone_from(new);
					}
				},
				None => index
					.columns
					.retain(|c| c.is_expr || c.name_or_expr != *old),
			}
		}
		if !index.columns.is_empty() {
			saved.push(index.sql(new_schema, Create::Plain));
		}
	}
	for trigger in objects.triggers.values().filter(|t| t.table == name) {
		saved.push(format!("{};", trigger.original_sql));
	}
	saved
}

#[cfg(test)]
mod tests {
	use super::{Track, alter_table};
	use crate::sqlite::{
		ObjectId, Value,
		conn::{Conn, OpenOptions, Source, Target},
		parse,
	};

	fn memory(sql: &str) -> Conn {
		let mut conn = Conn::new();
		conn.open(Target::Memory, &OpenOptions::default()).unwrap();
		conn.execute_clean(sql, Source::App).unwrap();
		conn
	}

	fn rows(conn: &Conn, sql: &str) -> Vec<Vec<Value>> {
		conn.fetch_all(sql, None).unwrap().rows
	}

	fn sql_of(conn: &Conn, kind: &str, name: &str) -> Option<String> {
		match conn
			.query_value(&format!(
				"SELECT sql FROM sqlite_master WHERE type = '{kind}' AND name = '{name}'"
			))
			.unwrap()
		{
			Value::Text(sql) => Some(sql),
			_ => None,
		}
	}

	#[test]
	fn renaming_a_column_uses_alter_table_rename_column() {
		let mut conn = memory(
			"CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT); INSERT INTO t VALUES (1, 'x'); CREATE \
			 INDEX t_a ON t(a);",
		);
		let new = parse::table("CREATE TABLE t(id INTEGER PRIMARY KEY, b TEXT)");
		let altered =
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[Track::rename("a", "b")], None)
				.unwrap();
		assert!(altered.failed.is_empty());
		assert!(
			conn
				.log()
				.entries(Source::App)
				.iter()
				.any(|e| e.sql.contains("RENAME COLUMN"))
		);
		assert!(
			!conn
				.log()
				.entries(Source::App)
				.iter()
				.any(|e| e.sql.contains("sqlb_temp_table"))
		);
		assert_eq!(rows(&conn, "SELECT b FROM t"), vec![vec![Value::Text(String::from("x"))]]);
		assert!(
			sql_of(&conn, "index", "t_a").unwrap().contains("\"b\"")
				|| sql_of(&conn, "index", "t_a").unwrap().contains("(b)")
		);
		assert!(conn.dirty());
		conn.revert_all().unwrap();
		assert_eq!(
			conn
				.schema()
				.table(&ObjectId::main("t"))
				.unwrap()
				.field_names(),
			vec!["id", "a"]
		);
	}

	#[test]
	fn dropping_a_column_rebuilds_and_restores_what_still_fits() {
		let mut conn = memory(
			"CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT, b INTEGER);
			 INSERT INTO t VALUES (1, 'x', 10), (2, 'y', 20);
			 CREATE INDEX t_ab ON t(a, b);
			 CREATE INDEX t_b ON t(b);
			 CREATE VIEW v AS SELECT id, a FROM t;
			 CREATE TRIGGER tr AFTER INSERT ON t BEGIN SELECT NEW.a; END;",
		);
		let new = parse::table("CREATE TABLE t(id INTEGER PRIMARY KEY, a TEXT)");
		let altered =
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[Track::dropped("b")], None).unwrap();
		assert!(altered.failed.is_empty(), "{altered:?}");
		assert_eq!(
			conn
				.schema()
				.table(&ObjectId::main("t"))
				.unwrap()
				.field_names(),
			vec!["id", "a"]
		);
		assert_eq!(rows(&conn, "SELECT id, a FROM t ORDER BY id").len(), 2);
		let t_ab = sql_of(&conn, "index", "t_ab").unwrap();
		assert!(t_ab.contains("\"a\"") && !t_ab.contains("\"b\""), "{t_ab}");
		assert!(sql_of(&conn, "index", "t_b").is_none());
		assert_eq!(rows(&conn, "SELECT a FROM v ORDER BY id").len(), 2);
		assert!(sql_of(&conn, "trigger", "tr").is_some());
		assert!(
			conn
				.schema()
				.objects("main")
				.unwrap()
				.tables
				.keys()
				.all(|k| !k.starts_with("sqlb_temp"))
		);
	}

	#[test]
	fn changing_a_type_keeps_the_data_and_reports_unrestorable_objects() {
		let mut conn = memory(
			"CREATE TABLE t(id INTEGER PRIMARY KEY, n TEXT, gone TEXT);
			 INSERT INTO t VALUES (1, '5', 'z');
			 CREATE INDEX t_x ON t(gone || 'x');",
		);
		let new = parse::table("CREATE TABLE t(id INTEGER PRIMARY KEY, n INTEGER)");
		let altered =
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[Track::dropped("gone")], None)
				.unwrap();
		assert_eq!(rows(&conn, "SELECT typeof(n), n FROM t"), vec![vec![
			Value::Text(String::from("integer")),
			Value::Integer(5)
		]]);
		assert_eq!(altered.failed.len(), 1);
		assert!(altered.message().unwrap().contains("t_x"));
		assert!(sql_of(&conn, "index", "t_x").is_none());
	}

	#[test]
	fn swapped_column_names_go_through_the_rebuild() {
		let mut conn = memory("CREATE TABLE t(a TEXT, b TEXT); INSERT INTO t VALUES ('1', '2');");
		let new = parse::table("CREATE TABLE t(b TEXT, a TEXT)");
		alter_table(
			&mut conn,
			&ObjectId::main("t"),
			&new,
			&[Track::rename("a", "b"), Track::rename("b", "a")],
			None,
		)
		.unwrap();
		assert_eq!(rows(&conn, "SELECT b, a FROM t"), vec![vec![
			Value::Text(String::from("1")),
			Value::Text(String::from("2"))
		]]);
	}

	#[test]
	fn adding_and_renaming_the_table() {
		let mut conn = memory("CREATE TABLE t(a); INSERT INTO t VALUES (1);");
		let new = parse::table("CREATE TABLE u(a, c TEXT DEFAULT 'd')");
		alter_table(&mut conn, &ObjectId::main("t"), &new, &[Track::added("c")], None).unwrap();
		assert!(conn.schema().table(&ObjectId::main("t")).is_none());
		assert_eq!(rows(&conn, "SELECT a, c FROM u"), vec![vec![
			Value::Integer(1),
			Value::Text(String::from("d"))
		]]);
	}

	#[test]
	fn bad_arguments_change_nothing() {
		let mut conn = memory("CREATE TABLE t(a); CREATE TABLE u(x);");
		let new = parse::table("CREATE TABLE u(a)");
		assert!(
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[], None)
				.unwrap_err()
				.to_string()
				.contains("already exists")
		);
		let new = parse::table("CREATE TABLE t(a)");
		assert!(
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[Track::dropped("nope")], None)
				.is_err()
		);
		assert!(
			alter_table(&mut conn, &ObjectId::main("t"), &new, &[], None)
				.unwrap()
				.failed
				.is_empty()
		);
		assert!(!conn.dirty());
	}

	#[test]
	fn foreign_keys_pointing_at_the_table_survive_the_rebuild() {
		let mut conn = memory(
			"CREATE TABLE p(id INTEGER PRIMARY KEY, x TEXT);
			 CREATE TABLE c(pid INTEGER REFERENCES p(id));
			 INSERT INTO p VALUES (1, 'a'); INSERT INTO c VALUES (1);",
		);
		let new = parse::table("CREATE TABLE p(id INTEGER PRIMARY KEY, x INTEGER)");
		alter_table(&mut conn, &ObjectId::main("p"), &new, &[], None).unwrap();
		conn.release_all().unwrap();
		assert!(rows(&conn, "PRAGMA foreign_key_check").is_empty());
		assert_eq!(rows(&conn, "SELECT count(*) FROM c").len(), 1);
	}
}
