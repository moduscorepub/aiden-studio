//! Parsing `CREATE` statements into the [`crate::sqlite::schema`] model.
//!
//! A hand-written recursive-descent parser over [`crate::sqlite::lexer`] tokens
//! for the statements SQLite keeps in `sqlite_master`, following SQLite's
//! grammar. Expressions (`CHECK`, `DEFAULT (…)`, generated columns,
//! indexed expressions, partial index `WHERE`) are not parsed into trees:
//! they are kept as the text written, found by balancing parentheses.
//!
//! The entry points never fail ([`table`], [`index`], [`view`],
//! [`trigger`]): what cannot be parsed comes back with `fully_parsed`
//! false and its statement kept, as DB4S does, so the connection falls
//! back to `PRAGMA table_info` for its columns. [`create`] reports why.

use std::borrow::Cow;

use crate::sqlite::{
	Error, Result,
	lexer::{self, Kind, Token},
	schema::{
		Check, Collate, Conflict, Constraint, DefaultValue, Field, ForeignKey, Generated, Index,
		IndexedColumn, Module, NotNull, Order, PrimaryKey, Storage, Table, Trigger, Unique,
		UniqueKey, View,
	},
};

/// One parsed `CREATE` statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Object {
	/// `CREATE [TEMP] TABLE …` or `CREATE VIRTUAL TABLE …`.
	Table(Table),
	/// `CREATE [UNIQUE] INDEX …`.
	Index(Index),
	/// `CREATE [TEMP] VIEW …`.
	View(View),
	/// `CREATE [TEMP] TRIGGER …`.
	Trigger(Trigger),
}

/// Parses one `CREATE` statement (a trailing `;` allowed).
///
/// The object keeps `sql` as its original statement. Fails with
/// SQLite-style wording (`near "x": syntax error`) on anything it does
/// not understand; a `CREATE TABLE … AS SELECT` or a virtual table parses
/// with `fully_parsed` false (their columns are not in the statement).
pub fn create(sql: &str) -> Result<Object> {
	Parser::new(sql).create()
}

/// The table a `CREATE TABLE` statement defines (DB4S `Table::parseSQL`);
/// on failure a table with `fully_parsed` false, named if the name could
/// be read, keeping `sql`.
pub fn table(sql: &str) -> Table {
	let mut parser = Parser::new(sql);
	match parser.create() {
		Ok(Object::Table(table)) => table,
		_ => Table {
			name: parser.name.unwrap_or_default(),
			original_sql: sql.to_owned(),
			..Table::default()
		},
	}
}

/// The index a `CREATE INDEX` statement defines (DB4S `Index::parseSQL`);
/// on failure an index with `fully_parsed` false keeping `sql`.
pub fn index(sql: &str) -> Index {
	let mut parser = Parser::new(sql);
	match parser.create() {
		Ok(Object::Index(index)) => index,
		_ => Index {
			name: parser.name.unwrap_or_default(),
			table: parser.table.unwrap_or_default(),
			original_sql: sql.to_owned(),
			..Index::default()
		},
	}
}

/// The view a `CREATE VIEW` statement defines: its name and statement
/// (its columns come from `PRAGMA table_info`).
pub fn view(sql: &str) -> View {
	let mut parser = Parser::new(sql);
	match parser.create() {
		Ok(Object::View(view)) => view,
		_ => View {
			name: parser.name.unwrap_or_default(),
			original_sql: sql.to_owned(),
			..View::default()
		},
	}
}

/// The trigger a `CREATE TRIGGER` statement defines: its name, its table
/// and its statement.
pub fn trigger(sql: &str) -> Trigger {
	let mut parser = Parser::new(sql);
	match parser.create() {
		Ok(Object::Trigger(trigger)) => trigger,
		_ => Trigger {
			name:         parser.name.unwrap_or_default(),
			table:        parser.table.unwrap_or_default(),
			original_sql: sql.to_owned(),
		},
	}
}

/// Words that end a column's type and start a column constraint.
const COLUMN_CONSTRAINT_STARTS: [&str; 11] = [
	"CONSTRAINT",
	"PRIMARY",
	"NOT",
	"NULL",
	"UNIQUE",
	"CHECK",
	"DEFAULT",
	"COLLATE",
	"REFERENCES",
	"AS",
	"GENERATED",
];

/// Words that start a table constraint where a column definition could be.
const TABLE_CONSTRAINT_STARTS: [&str; 5] = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"];

struct Parser<'a> {
	sql:   &'a str,
	toks:  Vec<Token>,
	pos:   usize,
	/// The object's name, once read (kept for the fallbacks on failure).
	name:  Option<String>,
	/// An index's or trigger's table, once read.
	table: Option<String>,
}

impl<'a> Parser<'a> {
	fn new(sql: &'a str) -> Self {
		Self { sql, toks: lexer::tokens(sql), pos: 0, name: None, table: None }
	}

	fn peek_at(&self, ahead: usize) -> Option<&Token> {
		self.toks.get(self.pos + ahead)
	}

	fn peek(&self) -> Option<&Token> {
		self.peek_at(0)
	}

	fn text(&self, token: &Token) -> &'a str {
		&self.sql[token.span.clone()]
	}

	fn at_word_ahead(&self, ahead: usize, word: &str) -> bool {
		self
			.peek_at(ahead)
			.is_some_and(|t| t.is_word(self.sql, word))
	}

	fn at_word(&self, word: &str) -> bool {
		self.at_word_ahead(0, word)
	}

	fn at_any_word(&self, words: &[&str]) -> bool {
		words.iter().any(|w| self.at_word(w))
	}

	fn at(&self, kind: Kind) -> bool {
		self.peek().is_some_and(|t| t.kind == kind)
	}

	fn eat_word(&mut self, word: &str) -> bool {
		let found = self.at_word(word);
		if found {
			self.pos += 1;
		}
		found
	}

	fn eat(&mut self, kind: Kind) -> bool {
		let found = self.at(kind);
		if found {
			self.pos += 1;
		}
		found
	}

	/// An error at the current token, worded like SQLite's.
	fn error(&self, expected: &str) -> Error {
		match self.peek() {
			Some(token) => Error::Parse(aiden_i18n::tr!(
				"sql_expected.near",
				token = self.text(token),
				expected = expected
			)),
			None => Error::Parse(aiden_i18n::tr!("sql_expected.incomplete", expected = expected)),
		}
	}

	fn expect_word(&mut self, word: &str) -> Result<()> {
		self.eat_word(word).ok_or_else(|| self.error(word))
	}

	fn expect(&mut self, kind: Kind, what: &str) -> Result<()> {
		self.eat(kind).ok_or_else(|| self.error(what))
	}

	/// A name: a bare word, a quoted identifier or a string literal, its
	/// value unquoted.
	fn name(&mut self) -> Result<String> {
		match self.peek() {
			Some(token) if token.is_name() || token.kind == Kind::String => {
				let name = lexer::unquote(self.text(token)).into_owned();
				self.pos += 1;
				Ok(name)
			},
			_ => Err(self.error(&aiden_i18n::tr!("sql_expected.a_name"))),
		}
	}

	/// `[schema .] name`, keeping only the name (the schema is the one the
	/// object was read from).
	fn qualified_name(&mut self) -> Result<String> {
		let name = self.name()?;
		if self.eat(Kind::Dot) {
			self.name()
		} else {
			Ok(name)
		}
	}

	/// `IF NOT EXISTS`, if there.
	fn if_not_exists(&mut self) -> Result<()> {
		if self.at_word("IF") && self.at_word_ahead(1, "NOT") {
			self.pos += 2;
			self.expect_word("EXISTS")?;
		}
		Ok(())
	}

	/// The end of the statement: an optional `;`, then nothing.
	fn end(&mut self) -> Result<()> {
		self.eat(Kind::Semi);
		if self.pos < self.toks.len() {
			Err(self.error(&aiden_i18n::tr!("sql_expected.the_end_of_the_statement")))
		} else {
			Ok(())
		}
	}

	/// The text from token `from` through token `to` (inclusive).
	fn slice(&self, from: usize, to: usize) -> &'a str {
		&self.sql[self.toks[from].span.start..self.toks[to].span.end]
	}

	/// Skips tokens up to the first `,` or `)` outside parentheses (or the
	/// end); returns the index just past the skipped run.
	fn skip_item(&mut self) -> usize {
		let mut depth = 0usize;
		while let Some(token) = self.peek() {
			match token.kind {
				Kind::LParen => depth += 1,
				Kind::RParen if depth == 0 => break,
				Kind::RParen => depth -= 1,
				Kind::Comma if depth == 0 => break,
				_ => {},
			}
			self.pos += 1;
		}
		self.pos
	}

	/// `( … )`: the text between the parentheses as written (trimmed),
	/// parentheses balanced.
	fn parenthesized(&mut self) -> Result<&'a str> {
		let open = self
			.peek()
			.filter(|t| t.kind == Kind::LParen)
			.ok_or_else(|| self.error("\"(\""))?
			.span
			.end;
		self.pos += 1;
		let mut depth = 0usize;
		while let Some(token) = self.peek() {
			match token.kind {
				Kind::LParen => depth += 1,
				Kind::RParen if depth == 0 => {
					let close = token.span.start;
					self.pos += 1;
					return Ok(self.sql[open..close].trim());
				},
				Kind::RParen => depth -= 1,
				_ => {},
			}
			self.pos += 1;
		}
		Err(self.error("\")\""))
	}

	fn create(&mut self) -> Result<Object> {
		self.expect_word("CREATE")?;
		let temp = self.eat_word("TEMP") || self.eat_word("TEMPORARY");
		if !temp && self.eat_word("UNIQUE") {
			self.expect_word("INDEX")?;
			return self.index(true).map(Object::Index);
		}
		if !temp && self.eat_word("VIRTUAL") {
			self.expect_word("TABLE")?;
			return self.virtual_table().map(Object::Table);
		}
		if self.eat_word("TABLE") {
			self.table().map(Object::Table)
		} else if !temp && self.eat_word("INDEX") {
			self.index(false).map(Object::Index)
		} else if self.eat_word("VIEW") {
			self.view().map(Object::View)
		} else if self.eat_word("TRIGGER") {
			self.trigger().map(Object::Trigger)
		} else {
			Err(self.error(&aiden_i18n::tr!("sql_expected.table_index_view_or_trigger")))
		}
	}

	fn virtual_table(&mut self) -> Result<Table> {
		self.if_not_exists()?;
		let name = self.qualified_name()?;
		self.name = Some(name.clone());
		self.expect_word("USING")?;
		let module = self.name()?;
		let args = if self.at(Kind::LParen) {
			Some(self.parenthesized()?.to_owned())
		} else {
			None
		};
		self.end()?;
		Ok(Table {
			name,
			module: Some(Module { name: module, args }),
			original_sql: self.sql.to_owned(),
			// DB4S does not edit virtual tables: their columns come from the
			// module, through PRAGMA table_info.
			fully_parsed: false,
			..Table::default()
		})
	}

	fn table(&mut self) -> Result<Table> {
		self.if_not_exists()?;
		let name = self.qualified_name()?;
		self.name = Some(name.clone());
		let mut table = Table { name, original_sql: self.sql.to_owned(), ..Table::default() };
		if self.eat_word("AS") {
			// CREATE TABLE … AS SELECT: the columns are the query's.
			return Ok(table);
		}
		self.expect(Kind::LParen, "\"(\"")?;
		loop {
			if self.at_any_word(&TABLE_CONSTRAINT_STARTS) {
				break;
			}
			self.column(&mut table)?;
			if !self.eat(Kind::Comma) {
				break;
			}
		}
		if !self.at(Kind::RParen) {
			loop {
				self.table_constraint(&mut table)?;
				self.eat(Kind::Comma);
				if self.at(Kind::RParen) || self.peek().is_none() {
					break;
				}
			}
		}
		self.expect(Kind::RParen, "\")\"")?;
		loop {
			if self.eat_word("WITHOUT") {
				self.expect_word("ROWID")?;
				table.without_rowid = true;
			} else if self.eat_word("STRICT") {
				table.strict = true;
			} else {
				break;
			}
			self.eat(Kind::Comma);
		}
		self.end()?;
		table.fully_parsed = true;
		Ok(table)
	}

	/// The declared type: words up to the first constraint, with up to two
	/// signed-number arguments, written as DB4S writes them (`VARCHAR(10)`,
	/// `DECIMAL(10, 2)`).
	fn column_type(&mut self) -> Result<String> {
		let mut words: Vec<Cow<'a, str>> = Vec::new();
		while let Some(token) = self.peek() {
			let is_word = token.is_name() || token.kind == Kind::String;
			// `GENERATED` is a type word unless `ALWAYS` follows.
			let generated_type = self.at_word("GENERATED") && !self.at_word_ahead(1, "ALWAYS");
			let constraint = self.at_any_word(&COLUMN_CONSTRAINT_STARTS) && !generated_type;
			if !is_word || constraint {
				break;
			}
			words.push(lexer::unquote(self.text(token)));
			self.pos += 1;
		}
		let mut ty = words.join(" ");
		if !ty.is_empty() && self.eat(Kind::LParen) {
			let first = self.signed_number()?;
			if self.eat(Kind::Comma) {
				let second = self.signed_number()?;
				ty = format!("{ty}({first}, {second})");
			} else {
				ty = format!("{ty}({first})");
			}
			self.expect(Kind::RParen, "\")\"")?;
		}
		Ok(ty)
	}

	/// `[+|-] number`.
	fn signed_number(&mut self) -> Result<String> {
		let sign = match self.peek() {
			Some(t) if t.kind == Kind::Op && matches!(self.text(t), "+" | "-") => {
				let sign = self.text(t);
				self.pos += 1;
				sign
			},
			_ => "",
		};
		match self.peek() {
			Some(t) if t.kind == Kind::Number => {
				let number = self.text(t);
				self.pos += 1;
				Ok(format!("{sign}{number}"))
			},
			_ => Err(self.error(&aiden_i18n::tr!("sql_expected.a_number"))),
		}
	}

	/// `ON CONFLICT action`, if there.
	fn conflict(&mut self) -> Result<Option<Conflict>> {
		if !(self.at_word("ON") && self.at_word_ahead(1, "CONFLICT")) {
			return Ok(None);
		}
		self.pos += 2;
		let token = self
			.peek()
			.ok_or_else(|| self.error(&aiden_i18n::tr!("sql_expected.a_conflict_action")))?;
		let conflict = Conflict::parse(self.text(token))
			.filter(|_| token.kind == Kind::Word)
			.ok_or_else(|| {
				self.error(&aiden_i18n::tr!("sql_expected.rollback_abort_fail_ignore_or_replace"))
			})?;
		self.pos += 1;
		Ok(Some(conflict))
	}

	fn order(&mut self) -> Option<Order> {
		if self.eat_word("ASC") {
			Some(Order::Asc)
		} else if self.eat_word("DESC") {
			Some(Order::Desc)
		} else {
			None
		}
	}

	/// One column definition with its constraints; `PRIMARY KEY` and
	/// `REFERENCES` become table constraints.
	fn column(&mut self, table: &mut Table) -> Result<()> {
		let mut field = Field::new(self.name()?, String::new());
		field.ty = self.column_type()?;
		while !self.at(Kind::Comma) && !self.at(Kind::RParen) && self.peek().is_some() {
			let name = if self.eat_word("CONSTRAINT") {
				self.name()?
			} else {
				String::new()
			};
			if self.eat_word("PRIMARY") {
				self.expect_word("KEY")?;
				let order = self.order();
				let conflict = self.conflict()?;
				let autoincrement = self.eat_word("AUTOINCREMENT");
				let column = IndexedColumn { order, ..IndexedColumn::column(field.name.clone()) };
				table.constraints.push(Constraint::PrimaryKey(PrimaryKey {
					name,
					columns: vec![column],
					conflict,
					autoincrement,
				}));
			} else if self.eat_word("NOT") {
				self.expect_word("NULL")?;
				field.not_null = Some(NotNull { name, conflict: self.conflict()? });
			} else if self.eat_word("NULL") {
				// `NULL` is the default; nothing to keep.
				self.conflict()?;
			} else if self.eat_word("UNIQUE") {
				field.unique = Some(Unique { name, conflict: self.conflict()? });
			} else if self.eat_word("CHECK") {
				field.check = Some(Check { name, expr: self.parenthesized()?.to_owned() });
			} else if self.eat_word("DEFAULT") {
				field.default = Some(DefaultValue { name, value: self.default_value()? });
			} else if self.eat_word("COLLATE") {
				field.collate = Some(Collate { name, collation: self.name()? });
			} else if self.eat_word("REFERENCES") {
				let mut fk = self.references()?;
				fk.name = name;
				fk.columns = vec![field.name.clone()];
				table.constraints.push(Constraint::ForeignKey(fk));
			} else if self.at_word("GENERATED") || self.at_word("AS") {
				if self.eat_word("GENERATED") {
					self.expect_word("ALWAYS")?;
				}
				self.expect_word("AS")?;
				let expr = self.parenthesized()?.to_owned();
				let storage = if self.eat_word("STORED") {
					Storage::Stored
				} else {
					self.eat_word("VIRTUAL");
					Storage::Virtual
				};
				field.generated = Some(Generated { name, expr, storage });
			} else {
				return Err(self.error(&aiden_i18n::tr!("sql_expected.a_column_constraint")));
			}
		}
		table.fields.push(field);
		Ok(())
	}

	/// The value after `DEFAULT`: `(expr)`, a signed number, a literal or
	/// an identifier, as SQL text.
	fn default_value(&mut self) -> Result<String> {
		if self.at(Kind::LParen) {
			return Ok(format!("({})", self.parenthesized()?));
		}
		let token = self
			.peek()
			.ok_or_else(|| self.error(&aiden_i18n::tr!("sql_expected.a_default_value")))?
			.clone();
		match token.kind {
			Kind::Op if matches!(self.text(&token), "+" | "-") => self.signed_number(),
			Kind::Number | Kind::String | Kind::Blob | Kind::Word | Kind::Quoted(_) => {
				self.pos += 1;
				Ok(self.text(&token).to_owned())
			},
			_ => Err(self.error(&aiden_i18n::tr!("sql_expected.a_default_value"))),
		}
	}

	/// `table [(columns)] [clauses]` after `REFERENCES`.
	fn references(&mut self) -> Result<ForeignKey> {
		let table = self.name()?;
		let target_columns = if self.at(Kind::LParen) {
			self.name_list()?
		} else {
			Vec::new()
		};
		let mut clauses: Vec<&'a str> = Vec::new();
		loop {
			let start = self.pos;
			if self.at_word("ON") && !self.at_word_ahead(1, "CONFLICT") {
				self.pos += 1;
				if !(self.eat_word("DELETE") || self.eat_word("UPDATE") || self.eat_word("INSERT")) {
					return Err(self.error(&aiden_i18n::tr!("sql_expected.delete_or_update")));
				}
				if self.eat_word("SET") {
					if !(self.eat_word("NULL") || self.eat_word("DEFAULT")) {
						return Err(self.error(&aiden_i18n::tr!("sql_expected.null_or_default")));
					}
				} else if self.eat_word("NO") {
					self.expect_word("ACTION")?;
				} else if !(self.eat_word("CASCADE") || self.eat_word("RESTRICT")) {
					return Err(self.error(&aiden_i18n::tr!("sql_expected.a_foreign_key_action")));
				}
			} else if self.eat_word("MATCH") {
				self.name()?;
			} else if self.at_word("DEFERRABLE")
				|| (self.at_word("NOT") && self.at_word_ahead(1, "DEFERRABLE"))
			{
				self.eat_word("NOT");
				self.pos += 1;
				if self.eat_word("INITIALLY")
					&& !(self.eat_word("DEFERRED") || self.eat_word("IMMEDIATE"))
				{
					return Err(self.error(&aiden_i18n::tr!("sql_expected.deferred_or_immediate")));
				}
			} else {
				break;
			}
			clauses.extend(
				self.toks[start..self.pos]
					.iter()
					.map(|t| &self.sql[t.span.clone()]),
			);
		}
		Ok(ForeignKey { table, target_columns, clauses: clauses.join(" "), ..ForeignKey::default() })
	}

	/// `(name, name, …)`.
	fn name_list(&mut self) -> Result<Vec<String>> {
		self.expect(Kind::LParen, "\"(\"")?;
		let mut names = vec![self.name()?];
		while self.eat(Kind::Comma) {
			names.push(self.name()?);
		}
		self.expect(Kind::RParen, "\")\"")?;
		Ok(names)
	}

	/// `(indexed column, …)`; with `autoincrement`, a trailing
	/// `AUTOINCREMENT` inside the parentheses is accepted and reported.
	fn indexed_columns(&mut self, autoincrement: Option<&mut bool>) -> Result<Vec<IndexedColumn>> {
		self.expect(Kind::LParen, "\"(\"")?;
		let mut columns = Vec::new();
		let mut auto = false;
		loop {
			let start = self.pos;
			let mut end = self.skip_item();
			if end == start {
				return Err(self.error(&aiden_i18n::tr!("sql_expected.a_column")));
			}
			if autoincrement.is_some()
				&& self.toks[end - 1].is_word(self.sql, "AUTOINCREMENT")
				&& self.at(Kind::RParen)
			{
				auto = true;
				end -= 1;
			}
			columns.push(self.indexed_column(start, end)?);
			if !self.eat(Kind::Comma) {
				break;
			}
		}
		self.expect(Kind::RParen, "\")\"")?;
		if let Some(flag) = autoincrement {
			*flag = auto;
		}
		Ok(columns)
	}

	/// The indexed column in tokens `start..end`: `expr [COLLATE name]
	/// [ASC|DESC]`, a lone name (or string) being a column.
	fn indexed_column(&self, start: usize, mut end: usize) -> Result<IndexedColumn> {
		let sql = self.sql;
		let mut column = IndexedColumn::default();
		if end > start
			&& (self.toks[end - 1].is_word(sql, "ASC") || self.toks[end - 1].is_word(sql, "DESC"))
		{
			column.order = Some(if self.toks[end - 1].is_word(sql, "ASC") {
				Order::Asc
			} else {
				Order::Desc
			});
			end -= 1;
		}
		if end >= start + 3 && self.toks[end - 2].is_word(sql, "COLLATE") {
			column.collate = Some(lexer::unquote(self.text(&self.toks[end - 1])).into_owned());
			end -= 2;
		}
		if end == start {
			return Err(Error::Parse(format!(
				"near \"{}\": syntax error (expected a column)",
				self.slice(start, start)
			)));
		}
		let first = &self.toks[start];
		if end == start + 1 && (first.is_name() || first.kind == Kind::String) {
			column.name_or_expr = lexer::unquote(self.text(first)).into_owned();
		} else {
			self
				.slice(start, end - 1)
				.clone_into(&mut column.name_or_expr);
			column.is_expr = true;
		}
		Ok(column)
	}

	fn table_constraint(&mut self, table: &mut Table) -> Result<()> {
		let name = if self.eat_word("CONSTRAINT") {
			self.name()?
		} else {
			String::new()
		};
		let constraint = if self.eat_word("PRIMARY") {
			self.expect_word("KEY")?;
			let mut autoincrement = false;
			let columns = self.indexed_columns(Some(&mut autoincrement))?;
			Constraint::PrimaryKey(PrimaryKey {
				name,
				columns,
				conflict: self.conflict()?,
				autoincrement,
			})
		} else if self.eat_word("UNIQUE") {
			let columns = self.indexed_columns(None)?;
			Constraint::Unique(UniqueKey { name, columns, conflict: self.conflict()? })
		} else if self.eat_word("CHECK") {
			let expr = self.parenthesized()?.to_owned();
			// SQLite accepts and ignores ON CONFLICT after a table CHECK.
			self.conflict()?;
			Constraint::Check(Check { name, expr })
		} else if self.eat_word("FOREIGN") {
			self.expect_word("KEY")?;
			let columns = self.name_list()?;
			self.expect_word("REFERENCES")?;
			let fk = self.references()?;
			Constraint::ForeignKey(ForeignKey { name, columns, ..fk })
		} else {
			return Err(self.error(&aiden_i18n::tr!("sql_expected.a_table_constraint")));
		};
		table.constraints.push(constraint);
		Ok(())
	}

	fn index(&mut self, unique: bool) -> Result<Index> {
		self.if_not_exists()?;
		let name = self.qualified_name()?;
		self.name = Some(name.clone());
		self.expect_word("ON")?;
		let table = self.name()?;
		self.table = Some(table.clone());
		let columns = self.indexed_columns(None)?;
		let where_expr = if self.eat_word("WHERE") {
			let start = self.pos;
			let mut last = self.toks.len();
			while last > start && self.toks[last - 1].kind == Kind::Semi {
				last -= 1;
			}
			if last == start {
				return Err(self.error(&aiden_i18n::tr!("sql_expected.an_expression")));
			}
			self.pos = last;
			Some(self.slice(start, last - 1).to_owned())
		} else {
			None
		};
		self.end()?;
		Ok(Index {
			name,
			table,
			unique,
			columns,
			where_expr,
			original_sql: self.sql.to_owned(),
			fully_parsed: true,
		})
	}

	fn view(&mut self) -> Result<View> {
		self.if_not_exists()?;
		let name = self.qualified_name()?;
		self.name = Some(name.clone());
		if self.at(Kind::LParen) {
			self.name_list()?;
		}
		self.expect_word("AS")?;
		if self.peek().is_none() {
			return Err(self.error(&aiden_i18n::tr!("sql_expected.a_select")));
		}
		Ok(View { name, original_sql: self.sql.to_owned(), ..View::default() })
	}

	fn trigger(&mut self) -> Result<Trigger> {
		self.if_not_exists()?;
		let name = self.qualified_name()?;
		self.name = Some(name.clone());
		if !(self.eat_word("BEFORE") || self.eat_word("AFTER")) && self.eat_word("INSTEAD") {
			self.expect_word("OF")?;
		}
		if self.eat_word("UPDATE") {
			if self.eat_word("OF") {
				self.name()?;
				while self.eat(Kind::Comma) {
					self.name()?;
				}
			}
		} else if !(self.eat_word("DELETE") || self.eat_word("INSERT")) {
			return Err(self.error(&aiden_i18n::tr!("sql_expected.delete_insert_or_update")));
		}
		self.expect_word("ON")?;
		let table = self.qualified_name()?;
		self.table = Some(table.clone());
		Ok(Trigger { name, table, original_sql: self.sql.to_owned() })
	}
}

#[cfg(test)]
mod tests {
	use super::{Object, create, index, table, trigger, view};
	use crate::sqlite::schema::{Conflict, Constraint, Create, Order, Storage};

	/// Parses `sql` as a table and generates it back in `main`.
	fn round_trip(sql: &str) -> String {
		let t = table(sql);
		assert!(t.fully_parsed, "not parsed: {sql}");
		t.sql("main", Create::Plain)
	}

	#[test]
	fn column_constraints_are_kept_and_pk_fk_lifted() {
		let sql = "CREATE TABLE IF NOT EXISTS main.\"my \"\"t\"\" \" (\n  id INTEGER PRIMARY KEY \
		           DESC ON CONFLICT REPLACE AUTOINCREMENT,\n  `na``me` VARCHAR ( 10 ) CONSTRAINT nn \
		           NOT NULL ON CONFLICT FAIL DEFAULT -1.5 COLLATE nocase,\n  [p] REFERENCES \
		           parent(id) ON DELETE CASCADE ON UPDATE SET NULL DEFERRABLE INITIALLY DEFERRED,\n  \
		           amount DECIMAL(10,2) CHECK (amount >= 0 AND amount < (1e6)) DEFAULT (abs(-3)),\n  \
		           'quoted' UNIQUE ON CONFLICT IGNORE DEFAULT 'it''s'\n);";
		let t = table(sql);
		assert!(t.fully_parsed);
		assert_eq!(t.name, "my \"t\" ");
		assert_eq!(t.field_names(), ["id", "na`me", "p", "amount", "quoted"]);
		assert_eq!(t.fields[1].ty, "VARCHAR(10)");
		assert_eq!(t.fields[1].not_null.as_ref().unwrap().conflict, Some(Conflict::Fail));
		assert_eq!(t.fields[1].default_value(), Some("-1.5"));
		assert_eq!(t.fields[1].collation(), Some("nocase"));
		assert_eq!(t.fields[3].ty, "DECIMAL(10, 2)");
		assert_eq!(t.fields[3].check_expr(), Some("amount >= 0 AND amount < (1e6)"));
		assert_eq!(t.fields[3].default_value(), Some("(abs(-3))"));
		assert_eq!(t.fields[4].default_value(), Some("'it''s'"));
		let pk = t.primary_key().unwrap();
		assert!(pk.autoincrement);
		assert_eq!(pk.conflict, Some(Conflict::Replace));
		assert_eq!(pk.columns[0].order, Some(Order::Desc));
		let fk = t.foreign_key_for("P").unwrap();
		assert_eq!(
			(fk.table.as_str(), fk.target_columns.as_slice()),
			("parent", &["id".to_owned()][..])
		);
		assert_eq!(fk.clauses, "ON DELETE CASCADE ON UPDATE SET NULL DEFERRABLE INITIALLY DEFERRED");
		assert!(t.is_autoincrement("id"));

		assert_eq!(
			t.sql("main", Create::Plain),
			"CREATE TABLE \"my \"\"t\"\" \" (\n\t\"id\"\tINTEGER,\n\t\"na`me\"\tVARCHAR(10) \
			 CONSTRAINT \"nn\" NOT NULL ON CONFLICT FAIL DEFAULT -1.5 COLLATE \
			 nocase,\n\t\"p\"\t,\n\t\"amount\"\tDECIMAL(10, 2) DEFAULT (abs(-3)) CHECK(amount >= 0 \
			 AND amount < (1e6)),\n\t\"quoted\"\t DEFAULT 'it''s' UNIQUE ON CONFLICT \
			 IGNORE,\n\tPRIMARY KEY(\"id\" DESC AUTOINCREMENT) ON CONFLICT REPLACE,\n\tFOREIGN \
			 KEY(\"p\") REFERENCES \"parent\"(\"id\") ON DELETE CASCADE ON UPDATE SET NULL \
			 DEFERRABLE INITIALLY DEFERRED\n);"
		);
		// The generated statement parses back to the same definition.
		let again = table(&t.sql("main", Create::Plain));
		assert_eq!(again, t);
	}

	#[test]
	fn generated_columns_and_table_options() {
		let sql = "CREATE TABLE t(a INT, b INT GENERATED ALWAYS AS (a * 2) STORED, c AS (a || 'x'), \
		           d TEXT NOT NULL, PRIMARY KEY(a, d)) WITHOUT ROWID, STRICT";
		let t = table(sql);
		assert!(t.without_rowid && t.strict);
		let b = t.fields[1].generated.as_ref().unwrap();
		assert_eq!(
			(b.expr.as_str(), b.storage, t.fields[1].ty.as_str()),
			("a * 2", Storage::Stored, "INT")
		);
		let c = t.fields[2].generated.as_ref().unwrap();
		assert_eq!(
			(c.expr.as_str(), c.storage, t.fields[2].ty.as_str()),
			("a || 'x'", Storage::Virtual, "")
		);
		assert_eq!(t.rowid_columns(), ["a", "d"]);
		assert_eq!(
			t.sql("aux", Create::IfNotExists),
			"CREATE TABLE IF NOT EXISTS \"aux\".\"t\" (\n\t\"a\"\tINT,\n\t\"b\"\tINT GENERATED \
			 ALWAYS AS (a * 2) STORED,\n\t\"c\"\t GENERATED ALWAYS AS (a || 'x') \
			 VIRTUAL,\n\t\"d\"\tTEXT NOT NULL,\n\tPRIMARY KEY(\"a\",\"d\")\n) WITHOUT ROWID,STRICT;"
		);
		assert_eq!(table(&t.sql("main", Create::Plain)), t);
	}

	#[test]
	fn composite_foreign_keys_and_named_table_constraints() {
		let sql = "CREATE TEMP TABLE c (x, y, z, CONSTRAINT fk_xy FOREIGN KEY (x, y) REFERENCES p \
		           (a, b) ON DELETE NO ACTION MATCH FULL NOT DEFERRABLE, CHECK (x <> y) UNIQUE (y \
		           COLLATE NOCASE DESC, z) ON CONFLICT ABORT, CONSTRAINT 'c2' CHECK(z IN ('a', \
		           'b')))";
		let t = table(sql);
		assert!(t.fully_parsed);
		let fk = t.foreign_keys().next().unwrap();
		assert_eq!((fk.name.as_str(), fk.columns.len()), ("fk_xy", 2));
		assert_eq!(fk.clauses, "ON DELETE NO ACTION MATCH FULL NOT DEFERRABLE");
		assert!(t.foreign_key_for("x").is_none());
		let checks: Vec<_> = t
			.checks()
			.map(|c| (c.name.as_str(), c.expr.as_str()))
			.collect();
		assert_eq!(checks, [("", "x <> y"), ("c2", "z IN ('a', 'b')")]);
		assert_eq!(
			round_trip(sql),
			"CREATE TABLE \"c\" (\n\t\"x\"\t,\n\t\"y\"\t,\n\t\"z\"\t,\n\tUNIQUE(\"y\" COLLATE NOCASE \
			 DESC,\"z\") ON CONFLICT ABORT,\n\tCONSTRAINT \"fk_xy\" FOREIGN KEY(\"x\",\"y\") \
			 REFERENCES \"p\"(\"a\",\"b\") ON DELETE NO ACTION MATCH FULL NOT DEFERRABLE,\n\tCHECK(x \
			 <> y),\n\tCONSTRAINT \"c2\" CHECK(z IN ('a', 'b'))\n);"
		);
	}

	#[test]
	fn keywords_as_names_and_odd_types() {
		let t = table(
			"CREATE TABLE \"order\" (key TEXT, \"desc\" UNSIGNED BIG INT, replace [DOUBLE \
			 PRECISION], generated INT, x NUMERIC(+5, -2) NULL)",
		);
		assert!(t.fully_parsed);
		assert_eq!(t.field_names(), ["key", "desc", "replace", "generated", "x"]);
		let types: Vec<_> = t.fields.iter().map(|f| f.ty.as_str()).collect();
		assert_eq!(types, ["TEXT", "UNSIGNED BIG INT", "DOUBLE PRECISION", "INT", "NUMERIC(+5, -2)"]);
	}

	#[test]
	fn defaults_of_every_shape() {
		let t = table(
			"CREATE TABLE d(a DEFAULT +7, b DEFAULT CURRENT_TIMESTAMP, c DEFAULT x'00', d DEFAULT \
			 NULL, e DEFAULT \"str\", f DEFAULT TRUE, g DEFAULT ((1 + 2) * 3))",
		);
		let defaults: Vec<_> = t
			.fields
			.iter()
			.map(|f| f.default_value().unwrap())
			.collect();
		assert_eq!(defaults, [
			"+7",
			"CURRENT_TIMESTAMP",
			"x'00'",
			"NULL",
			"\"str\"",
			"TRUE",
			"((1 + 2) * 3)"
		]);
	}

	#[test]
	fn create_as_select_and_virtual_tables_are_not_fully_parsed() {
		let t = table("CREATE TABLE copy AS SELECT * FROM t");
		assert_eq!((t.name.as_str(), t.fully_parsed, t.needs_columns()), ("copy", false, true));
		let v = table(
			"CREATE VIRTUAL TABLE IF NOT EXISTS docs USING fts5(title, body, tokenize = 'porter')",
		);
		assert!(v.is_virtual() && !v.fully_parsed && v.needs_columns());
		let module = v.module.as_ref().unwrap();
		assert_eq!(
			(module.name.as_str(), module.args.as_deref()),
			("fts5", Some("title, body, tokenize = 'porter'"))
		);
		assert_eq!(
			v.sql("main", Create::Plain),
			"CREATE VIRTUAL TABLE \"docs\" USING fts5(title, body, tokenize = 'porter');"
		);
	}

	#[test]
	fn unparsable_statements_keep_name_and_sql() {
		for sql in [
			"CREATE TABLE broken (a INTEGER PRIMARY, b)",
			"CREATE TABLE broken (a TEXT CHECK (a > 0)",
			"CREATE TABLE broken (a) extra",
			"CREATE TABLE broken (a TEXT UNIQUE FOO)",
			"CREATE TABLE broken (a DEFAULT)",
		] {
			let t = table(sql);
			assert!(!t.fully_parsed, "{sql}");
			assert_eq!((t.name.as_str(), t.original_sql.as_str()), ("broken", sql));
			assert!(t.fields.is_empty() && t.needs_columns());
			assert!(create(sql).is_err());
		}
		// Several words make one type, as in SQLite.
		assert_eq!(table("CREATE TABLE t (a TEXT FOO)").fields[0].ty, "TEXT FOO");
		let err = create("CREATE TABLE t (a TEXT UNIQUE FOO)")
			.unwrap_err()
			.to_string();
		assert_eq!(err, "near \"FOO\": syntax error (expected a column constraint)");
		assert!(!table("SELECT 1").fully_parsed);
	}

	#[test]
	fn indices_with_expressions_collations_and_where() {
		let sql = "CREATE UNIQUE INDEX IF NOT EXISTS main.ix ON \"T\" (a, \"b\" COLLATE NOCASE \
		           DESC, lower(c) ASC, d + 1) WHERE a IS NOT NULL AND (d > 0);";
		let i = index(sql);
		assert!(i.fully_parsed && i.unique);
		assert_eq!((i.name.as_str(), i.table.as_str()), ("ix", "T"));
		let cols: Vec<_> = i
			.columns
			.iter()
			.map(|c| (c.name_or_expr.as_str(), c.is_expr, c.collate.as_deref(), c.order))
			.collect();
		assert_eq!(cols, [
			("a", false, None, None),
			("b", false, Some("NOCASE"), Some(Order::Desc)),
			("lower(c)", true, None, Some(Order::Asc)),
			("d + 1", true, None, None),
		]);
		assert_eq!(i.where_expr.as_deref(), Some("a IS NOT NULL AND (d > 0)"));
		assert_eq!(
			i.sql("main", Create::Plain),
			"CREATE UNIQUE INDEX \"ix\" ON \"T\" (\n\t\"a\",\n\t\"b\" COLLATE NOCASE \
			 DESC,\n\tlower(c) ASC,\n\td + 1\n) WHERE a IS NOT NULL AND (d > 0);"
		);
		assert_eq!(index(&i.sql("main", Create::Plain)), i);
		assert!(!index("CREATE INDEX ix ON t ()").fully_parsed);
	}

	#[test]
	fn views_and_triggers_keep_their_statements() {
		let v = view("CREATE TEMP VIEW IF NOT EXISTS temp.v (a, b) AS SELECT 1, 2");
		assert_eq!(v.name, "v");
		let t = trigger(
			"CREATE TRIGGER IF NOT EXISTS tr INSTEAD OF UPDATE OF a, b ON main.v BEGIN SELECT 1; END",
		);
		assert_eq!((t.name.as_str(), t.table.as_str()), ("tr", "v"));
		let t = trigger(
			"CREATE TRIGGER \"g\" AFTER DELETE ON [items] FOR EACH ROW BEGIN DELETE FROM x; END;",
		);
		assert_eq!(
			(t.name.as_str(), t.table.as_str(), t.sql()),
			("g", "items", t.original_sql.as_str())
		);
		assert!(matches!(create("CREATE VIEW v AS SELECT 1"), Ok(Object::View(_))));
	}

	#[test]
	fn sqlite_accepts_what_we_generate() {
		let conn = rusqlite::Connection::open_in_memory().unwrap();
		let statements = [
			"CREATE TABLE p (a INTEGER, b TEXT, PRIMARY KEY (a, b))",
			"CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, x TEXT NOT NULL DEFAULT '' \
			 COLLATE NOCASE CHECK (length(x) < 10), y REAL GENERATED ALWAYS AS (id * 1.5) STORED, a, \
			 b, FOREIGN KEY (a, b) REFERENCES p (a, b) ON DELETE CASCADE, UNIQUE (x, y DESC))",
			"CREATE TABLE w (k TEXT PRIMARY KEY, v ANY) WITHOUT ROWID, STRICT",
		];
		for sql in statements {
			let generated = table(sql).sql("main", Create::Plain);
			let renamed = generated.replacen("CREATE TABLE \"", "CREATE TABLE \"copy_", 1);
			conn.execute_batch(sql).unwrap();
			conn
				.execute_batch(&renamed)
				.unwrap_or_else(|e| panic!("{renamed}: {e}"));
		}
		let i = index("CREATE INDEX ix ON t (x COLLATE RTRIM, lower(x) DESC) WHERE y > 0");
		conn.execute_batch(&i.sql("main", Create::Plain)).unwrap();
		let t = table(statements[1]);
		assert_eq!(t.constraints.len(), 3);
		assert!(matches!(t.constraints[0], Constraint::PrimaryKey(_)));
	}
}
