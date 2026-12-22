//! An SQL tokenizer following SQLite's tokenizer rules.
//!
//! [`lex`] yields every token of a text with its byte span, whitespace and
//! comments included, so editors can colour and complete from it;
//! [`tokens`] keeps only the significant ones for [`crate::sqlite::parse`].
//! Nothing here fails: unterminated strings, quotes and comments run to the end
//! and say so ([`Token::terminated`]), stray characters become
//! [`Kind::Invalid`].
//!
//! The statement helpers on top ([`first_keyword`], [`statement_kind`],
//! [`is_select_like`], [`has_limit_or_compound`], [`paged`],
//! [`split_statements`]) are the checks the SQLite block makes on raw query
//! text, done on tokens so strings and comments never fool them.

use std::{borrow::Cow, ops::Range};

/// What a token is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
	/// A bare word: an identifier or a keyword (SQLite decides by context).
	Word,
	/// A quoted identifier (`"a"`, `` `a` ``, `[a]`). Double-quoted ones
	/// may also be string literals to SQLite when no column matches.
	Quoted(Quote),
	/// A string literal (`'it''s'`).
	String,
	/// A blob literal (`X'00FF'`).
	Blob,
	/// A numeric literal (`12`, `1.5e3`, `.5`, `0x1F`, `1_000`).
	Number,
	/// A bound parameter (`?`, `?1`, `:name`, `@name`, `$name`).
	Param,
	/// `(`.
	LParen,
	/// `)`.
	RParen,
	/// `,`.
	Comma,
	/// `;`.
	Semi,
	/// `.`.
	Dot,
	/// Any other operator (`=`, `||`, `->>`, `<>`, `*`, …).
	Op,
	/// Whitespace.
	Space,
	/// A `-- line` or `/* block */` comment.
	Comment,
	/// A character SQLite does not accept here.
	Invalid,
}

/// How a quoted identifier is quoted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quote {
	/// `"name"`.
	Double,
	/// `` `name` ``.
	Grave,
	/// `[name]`.
	Bracket,
}

/// One token: its kind and where it sits in the text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Token {
	/// What it is.
	pub kind:       Kind,
	/// Its bytes in the text.
	pub span:       Range<usize>,
	/// False for a string, quoted identifier, blob or block comment that
	/// the text ends inside of (completion must not offer names there).
	pub terminated: bool,
}

impl Token {
	/// The token's text within `sql` (the text it was lexed from).
	pub fn text<'a>(&self, sql: &'a str) -> &'a str {
		&sql[self.span.clone()]
	}

	/// Whether it is the bare word `keyword`, case-insensitively.
	pub fn is_word(&self, sql: &str, keyword: &str) -> bool {
		self.kind == Kind::Word && self.text(sql).eq_ignore_ascii_case(keyword)
	}

	/// Whether it is whitespace or a comment.
	pub const fn is_trivia(&self) -> bool {
		matches!(self.kind, Kind::Space | Kind::Comment)
	}

	/// Whether it names something: a bare word or a quoted identifier.
	pub const fn is_name(&self) -> bool {
		matches!(self.kind, Kind::Word | Kind::Quoted(_))
	}
}

/// The tokens of a text, whitespace and comments included.
pub struct Lexer<'a> {
	bytes: &'a [u8],
	pos:   usize,
}

/// Lexes `sql` into every token it holds (see [`Lexer`]).
pub const fn lex(sql: &str) -> Lexer<'_> {
	Lexer { bytes: sql.as_bytes(), pos: 0 }
}

/// The significant tokens of `sql`: no whitespace, no comments.
pub fn tokens(sql: &str) -> Vec<Token> {
	lex(sql).filter(|t| !t.is_trivia()).collect()
}

/// Whether `b` may continue an identifier (SQLite: letters, digits, `_`,
/// `$` and every non-ASCII byte).
const fn is_ident_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

/// Whether `b` may start an identifier.
const fn is_ident_start(b: u8) -> bool {
	b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

impl Lexer<'_> {
	fn peek(&self, ahead: usize) -> u8 {
		self.bytes.get(self.pos + ahead).copied().unwrap_or(0)
	}

	/// Skips to just past the closing `close` of a quoted run starting
	/// after its opening byte; `doubled` quotes stay inside it. Returns
	/// whether the close was found.
	fn quoted(&mut self, close: u8, doubled: bool) -> bool {
		while self.pos < self.bytes.len() {
			let b = self.bytes[self.pos];
			self.pos += 1;
			if b == close {
				if doubled && self.peek(0) == close {
					self.pos += 1;
					continue;
				}
				return true;
			}
		}
		false
	}

	/// Skips the digits (with `_` separators between them) of `radix`.
	fn digits(&mut self, hex: bool) {
		loop {
			let b = self.peek(0);
			let digit = if hex {
				b.is_ascii_hexdigit()
			} else {
				b.is_ascii_digit()
			};
			let separator = b == b'_' && {
				let next = self.peek(1);
				if hex {
					next.is_ascii_hexdigit()
				} else {
					next.is_ascii_digit()
				}
			};
			if digit || separator {
				self.pos += 1;
			} else {
				break;
			}
		}
	}

	fn number(&mut self) {
		if self.peek(0) == b'0'
			&& matches!(self.peek(1), b'x' | b'X')
			&& self.peek(2).is_ascii_hexdigit()
		{
			self.pos += 2;
			self.digits(true);
			return;
		}
		self.digits(false);
		if self.peek(0) == b'.' {
			self.pos += 1;
			self.digits(false);
		}
		if matches!(self.peek(0), b'e' | b'E') {
			let sign = usize::from(matches!(self.peek(1), b'+' | b'-'));
			if self.peek(1 + sign).is_ascii_digit() {
				self.pos += 1 + sign;
				self.digits(false);
			}
		}
		// SQLite rejects `12abc` as one illegal token; keep it one token so
		// the parser reports it rather than splitting it into two.
		while is_ident_byte(self.peek(0)) {
			self.pos += 1;
		}
	}

	fn word(&mut self) {
		while is_ident_byte(self.peek(0)) {
			self.pos += 1;
		}
	}
}

impl Iterator for Lexer<'_> {
	type Item = Token;

	fn next(&mut self) -> Option<Token> {
		let start = self.pos;
		let b = *self.bytes.get(start)?;
		let mut terminated = true;
		self.pos += 1;
		let kind = match b {
			b' ' | b'\t' | b'\n' | b'\r' | b'\x0c' => {
				while matches!(self.peek(0), b' ' | b'\t' | b'\n' | b'\r' | b'\x0c') {
					self.pos += 1;
				}
				Kind::Space
			},
			b'-' if self.peek(0) == b'-' => {
				while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
					self.pos += 1;
				}
				Kind::Comment
			},
			b'/' if self.peek(0) == b'*' => {
				self.pos += 1;
				terminated = false;
				while self.pos < self.bytes.len() {
					if self.bytes[self.pos] == b'*' && self.peek(1) == b'/' {
						self.pos += 2;
						terminated = true;
						break;
					}
					self.pos += 1;
				}
				Kind::Comment
			},
			b'\'' => {
				terminated = self.quoted(b'\'', true);
				Kind::String
			},
			b'"' => {
				terminated = self.quoted(b'"', true);
				Kind::Quoted(Quote::Double)
			},
			b'`' => {
				terminated = self.quoted(b'`', true);
				Kind::Quoted(Quote::Grave)
			},
			b'[' => {
				terminated = self.quoted(b']', false);
				Kind::Quoted(Quote::Bracket)
			},
			b'x' | b'X' if self.peek(0) == b'\'' => {
				self.pos += 1;
				terminated = self.quoted(b'\'', false);
				Kind::Blob
			},
			b'0'..=b'9' => {
				self.pos = start;
				self.number();
				Kind::Number
			},
			b'.' if self.peek(0).is_ascii_digit() => {
				self.pos = start;
				self.number();
				Kind::Number
			},
			b'?' => {
				while self.peek(0).is_ascii_digit() {
					self.pos += 1;
				}
				Kind::Param
			},
			b':' | b'@' | b'$'
				if is_ident_byte(self.peek(0)) || (b == b'$' && self.peek(0) == b':') =>
			{
				loop {
					if is_ident_byte(self.peek(0)) {
						self.pos += 1;
					} else if b == b'$' && self.peek(0) == b':' && self.peek(1) == b':' {
						self.pos += 2;
					} else {
						break;
					}
				}
				Kind::Param
			},
			b if is_ident_start(b) => {
				self.word();
				Kind::Word
			},
			b'(' => Kind::LParen,
			b')' => Kind::RParen,
			b',' => Kind::Comma,
			b';' => Kind::Semi,
			b'.' => Kind::Dot,
			b'-' => {
				if self.peek(0) == b'>' {
					self.pos += if self.peek(1) == b'>' { 2 } else { 1 };
				}
				Kind::Op
			},
			b'|' | b'<' | b'>' | b'=' => {
				let next = self.peek(0);
				let two = matches!(
					(b, next),
					(b'|', b'|') | (b'<', b'=' | b'>' | b'<') | (b'>', b'=' | b'>') | (b'=', b'=')
				);
				if two {
					self.pos += 1;
				}
				Kind::Op
			},
			b'!' if self.peek(0) == b'=' => {
				self.pos += 1;
				Kind::Op
			},
			b'+' | b'*' | b'/' | b'%' | b'&' | b'~' => Kind::Op,
			_ => {
				// Keep multi-byte characters whole so spans stay on char
				// boundaries (a non-ASCII byte starts an identifier above,
				// so only ASCII reaches here).
				Kind::Invalid
			},
		};
		Some(Token { kind, span: start..self.pos, terminated })
	}
}

/// The value a name or string token stands for: quotes removed and
/// doubled quotes undone (`"a""b"` → `a"b`, `[a]` → `a`, `'it''s'` →
/// `it's`). Bare words come back as they are.
pub fn unquote(text: &str) -> Cow<'_, str> {
	let bytes = text.as_bytes();
	let (open, close) = match bytes.first() {
		Some(b'"') => (b'"', b'"'),
		Some(b'`') => (b'`', b'`'),
		Some(b'\'') => (b'\'', b'\''),
		Some(b'[') => (b'[', b']'),
		_ => return Cow::Borrowed(text),
	};
	let inner = if text.len() >= 2 && bytes[bytes.len() - 1] == close {
		&text[1..text.len() - 1]
	} else {
		&text[1..]
	};
	if open == b'[' {
		return Cow::Borrowed(inner);
	}
	let quote = char::from(close);
	let doubled: [u8; 2] = [close, close];
	if inner.as_bytes().array_windows().any(|&w| w == doubled) {
		let mut out = String::with_capacity(inner.len());
		let mut chars = inner.chars().peekable();
		while let Some(c) = chars.next() {
			out.push(c);
			if c == quote && chars.peek() == Some(&quote) {
				chars.next();
			}
		}
		Cow::Owned(out)
	} else {
		Cow::Borrowed(inner)
	}
}

/// The first word of a statement, uppercased, skipping leading whitespace
/// and comments (`None` when it starts with anything else).
pub fn first_keyword(sql: &str) -> Option<String> {
	let token = lex(sql).find(|t| !t.is_trivia())?;
	(token.kind == Kind::Word).then(|| token.text(sql).to_ascii_uppercase())
}

/// What a statement does, by its first keyword (DB4S `RunSql::getQueryType`,
/// which decides what Execute SQL reports and refreshes after it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum StatementKind {
	/// `SELECT`.
	Select,
	/// `ALTER`.
	Alter,
	/// `DROP`.
	Drop,
	/// `ROLLBACK`.
	Rollback,
	/// `PRAGMA`.
	Pragma,
	/// `VACUUM`.
	Vacuum,
	/// `INSERT`.
	Insert,
	/// `UPDATE`.
	Update,
	/// `DELETE`.
	Delete,
	/// `CREATE`.
	Create,
	/// `ATTACH`.
	Attach,
	/// `DETACH`.
	Detach,
	/// `ANALYZE`.
	Analyze,
	/// Anything else (`WITH`, `VALUES`, `BEGIN`, `EXPLAIN`, …).
	Other,
}

/// The kind of statement `sql` starts with.
pub fn statement_kind(sql: &str) -> StatementKind {
	let Some(word) = first_keyword(sql) else {
		return StatementKind::Other;
	};
	match word.as_str() {
		"SELECT" => StatementKind::Select,
		"ALTER" => StatementKind::Alter,
		"DROP" => StatementKind::Drop,
		"ROLLBACK" => StatementKind::Rollback,
		"PRAGMA" => StatementKind::Pragma,
		"VACUUM" => StatementKind::Vacuum,
		"INSERT" => StatementKind::Insert,
		"UPDATE" => StatementKind::Update,
		"DELETE" => StatementKind::Delete,
		"CREATE" => StatementKind::Create,
		"ATTACH" => StatementKind::Attach,
		"DETACH" => StatementKind::Detach,
		"ANALYZE" => StatementKind::Analyze,
		_ => StatementKind::Other,
	}
}

/// Whether a query may be paged with `LIMIT … OFFSET …` and counted as a
/// subquery.
///
/// False for `PRAGMA` and `EXPLAIN` and for `INSERT`/`UPDATE`/`DELETE`/
/// `REPLACE … RETURNING`, which the row loader runs as they are (DB4S
/// `RowLoader::process`).
pub fn is_select_like(sql: &str) -> bool {
	!matches!(
		first_keyword(sql).as_deref(),
		Some("PRAGMA" | "EXPLAIN" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE")
	)
}

/// Whether a query already limits itself or is a compound.
///
/// The row loader then does not append its own `LIMIT` (DB4S
/// `RowLoader::process`): a `LIMIT`, `UNION`, `INTERSECT` or `EXCEPT`
/// outside parentheses. Words in strings, quotes and comments do not count.
pub fn has_limit_or_compound(sql: &str) -> bool {
	let mut depth = 0usize;
	for token in lex(sql) {
		match token.kind {
			Kind::LParen => depth += 1,
			Kind::RParen => depth = depth.saturating_sub(1),
			Kind::Word if depth == 0 => {
				let word = token.text(sql);
				if ["LIMIT", "UNION", "INTERSECT", "EXCEPT"]
					.iter()
					.any(|k| word.eq_ignore_ascii_case(k))
				{
					return true;
				}
			},
			_ => {},
		}
	}
	false
}

/// `sql` without trailing whitespace and semicolons.
pub fn trim_trailing_semicolons(sql: &str) -> &str {
	sql.trim_end_matches(|c: char| c == ';' || c.is_whitespace())
}

/// The statement the row loader runs for rows `offset..offset + limit`.
///
/// As DB4S `RowLoader::process`: non-select-like statements as they are,
/// self-limiting or compound queries without their trailing `;`, any other
/// query with `LIMIT limit OFFSET offset;` appended.
pub fn paged(sql: &str, limit: u64, offset: u64) -> String {
	if !is_select_like(sql) {
		return sql.to_owned();
	}
	let trimmed = trim_trailing_semicolons(sql);
	// A trailing line comment would swallow the appended clause.
	let ends_in_line_comment = lex(trimmed)
		.last()
		.is_some_and(|t| t.kind == Kind::Comment && t.text(trimmed).starts_with("--"));
	if has_limit_or_compound(trimmed) {
		trimmed.to_owned()
	} else if ends_in_line_comment {
		format!("{trimmed}\n LIMIT {limit} OFFSET {offset};")
	} else {
		format!("{trimmed} LIMIT {limit} OFFSET {offset};")
	}
}

/// The byte ranges of the statements in a script.
///
/// Each includes its terminating `;` (when there is one) and excludes
/// whitespace and comments between statements. A semicolon inside a
/// `CREATE TRIGGER` body (`BEGIN … END`) does not end the statement.
pub fn split_statements(sql: &str) -> Vec<Range<usize>> {
	let mut out = Vec::new();
	let mut start: Option<usize> = None;
	let mut end = 0;
	// Significant words seen in the current statement, up to the first
	// few, to recognise `CREATE [TEMP] TRIGGER`.
	let mut words = 0usize;
	let mut trigger = false;
	let mut in_body = false;
	let mut case_depth = 0usize;
	for token in lex(sql) {
		if token.is_trivia() {
			continue;
		}
		let begin = *start.get_or_insert(token.span.start);
		end = token.span.end;
		if token.kind == Kind::Word {
			let word = token.text(sql);
			if words < 3 {
				if words == 0 && !word.eq_ignore_ascii_case("CREATE") {
					words = 3;
				} else if word.eq_ignore_ascii_case("TRIGGER") {
					trigger = true;
				}
				words += 1;
			}
			if trigger {
				if word.eq_ignore_ascii_case("BEGIN") && !in_body {
					in_body = true;
				} else if in_body && word.eq_ignore_ascii_case("CASE") {
					case_depth += 1;
				} else if in_body && word.eq_ignore_ascii_case("END") {
					if case_depth > 0 {
						case_depth -= 1;
					} else {
						in_body = false;
					}
				}
			}
		} else {
			words = 3;
		}
		if token.kind == Kind::Semi && !in_body {
			out.push(begin..end);
			start = None;
			words = 0;
			trigger = false;
			case_depth = 0;
		}
	}
	if let Some(begin) = start {
		out.push(begin..end);
	}
	out
}

#[cfg(test)]
mod tests {
	use super::{
		Kind, Quote, StatementKind, first_keyword, has_limit_or_compound, is_select_like, lex, paged,
		split_statements, statement_kind, tokens, unquote,
	};

	fn kinds(sql: &str) -> Vec<(Kind, &str)> {
		tokens(sql)
			.into_iter()
			.map(|t| (t.kind, &sql[t.span]))
			.collect()
	}

	#[test]
	fn quotes_strings_blobs_and_numbers() {
		let sql = r#"SELECT "a""b", `c`, [d e], 'it''s', x'0aF', 0x1F, 1.5e-3, .5, 1_000 FROM t"#;
		assert_eq!(kinds(sql), vec![
			(Kind::Word, "SELECT"),
			(Kind::Quoted(Quote::Double), r#""a""b""#),
			(Kind::Comma, ","),
			(Kind::Quoted(Quote::Grave), "`c`"),
			(Kind::Comma, ","),
			(Kind::Quoted(Quote::Bracket), "[d e]"),
			(Kind::Comma, ","),
			(Kind::String, "'it''s'"),
			(Kind::Comma, ","),
			(Kind::Blob, "x'0aF'"),
			(Kind::Comma, ","),
			(Kind::Number, "0x1F"),
			(Kind::Comma, ","),
			(Kind::Number, "1.5e-3"),
			(Kind::Comma, ","),
			(Kind::Number, ".5"),
			(Kind::Comma, ","),
			(Kind::Number, "1_000"),
			(Kind::Word, "FROM"),
			(Kind::Word, "t"),
		]);
	}

	#[test]
	fn operators_params_and_comments() {
		let sql = "a->>'$.x' || b <> ?1 -- tail\n/* c */ :n @m $p::q != c<=d";
		let all: Vec<_> = lex(sql)
			.map(|t| (t.kind, &sql[t.span]))
			.filter(|(k, _)| *k != Kind::Space)
			.collect();
		assert_eq!(all, vec![
			(Kind::Word, "a"),
			(Kind::Op, "->>"),
			(Kind::String, "'$.x'"),
			(Kind::Op, "||"),
			(Kind::Word, "b"),
			(Kind::Op, "<>"),
			(Kind::Param, "?1"),
			(Kind::Comment, "-- tail"),
			(Kind::Comment, "/* c */"),
			(Kind::Param, ":n"),
			(Kind::Param, "@m"),
			(Kind::Param, "$p::q"),
			(Kind::Op, "!="),
			(Kind::Word, "c"),
			(Kind::Op, "<="),
			(Kind::Word, "d"),
		]);
	}

	#[test]
	fn unterminated_runs_to_the_end() {
		let t = tokens("SELECT 'abc");
		assert_eq!(t[1].kind, Kind::String);
		assert!(!t[1].terminated);
		assert_eq!(t[1].span, 7..11);
		assert!(!lex("/* open").next().unwrap().terminated);
		assert!(tokens("\"x\"").into_iter().all(|t| t.terminated));
	}

	#[test]
	fn non_ascii_identifiers_stay_whole() {
		assert_eq!(kinds("SELECT näme, 名前"), vec![
			(Kind::Word, "SELECT"),
			(Kind::Word, "näme"),
			(Kind::Comma, ","),
			(Kind::Word, "名前"),
		]);
	}

	#[test]
	fn unquoting_undoes_doubled_quotes() {
		assert_eq!(unquote(r#""a""b""#), r#"a"b"#);
		assert_eq!(unquote("`a``b`"), "a`b");
		assert_eq!(unquote("[a\"b]"), "a\"b");
		assert_eq!(unquote("'it''s'"), "it's");
		assert_eq!(unquote("plain"), "plain");
	}

	#[test]
	fn statement_kind_skips_comments() {
		assert_eq!(first_keyword("  -- note\n/* x */ select 1"), Some("SELECT".into()));
		assert_eq!(statement_kind("/* x */ pragma foo"), StatementKind::Pragma);
		assert_eq!(statement_kind("WITH x AS (SELECT 1) SELECT * FROM x"), StatementKind::Other);
		assert_eq!(first_keyword("(SELECT 1)"), None);
	}

	#[test]
	fn limit_detection_ignores_strings_comments_and_subqueries() {
		assert!(has_limit_or_compound("SELECT * FROM t LIMIT 5"));
		assert!(has_limit_or_compound("SELECT 1 UNION SELECT 2"));
		assert!(!has_limit_or_compound("SELECT 'LIMIT 5' FROM t -- LIMIT 3"));
		assert!(!has_limit_or_compound("SELECT * FROM (SELECT * FROM t LIMIT 3)"));
		assert!(!has_limit_or_compound(r#"SELECT "union" FROM t"#));
	}

	#[test]
	fn paging_follows_the_row_loader() {
		assert_eq!(paged("SELECT * FROM t;  ", 50, 100), "SELECT * FROM t LIMIT 50 OFFSET 100;");
		assert_eq!(paged("SELECT * FROM t LIMIT 3;", 50, 0), "SELECT * FROM t LIMIT 3");
		assert_eq!(paged("PRAGMA table_info(t);", 50, 0), "PRAGMA table_info(t);");
		assert_eq!(paged("DELETE FROM t RETURNING *", 50, 0), "DELETE FROM t RETURNING *");
		assert_eq!(paged("SELECT 1 -- note", 5, 0), "SELECT 1 -- note\n LIMIT 5 OFFSET 0;");
		assert!(is_select_like("VALUES (1)"));
		assert!(!is_select_like("explain query plan select 1"));
	}

	#[test]
	fn splitting_keeps_trigger_bodies_whole() {
		let sql = "CREATE TABLE t(a); -- c\nCREATE TRIGGER g AFTER INSERT ON t BEGIN UPDATE t SET a \
		           = CASE WHEN 1 THEN 2 END; DELETE FROM t; END; SELECT ';'";
		let parts: Vec<_> = split_statements(sql).into_iter().map(|r| &sql[r]).collect();
		assert_eq!(parts, vec![
			"CREATE TABLE t(a);",
			"CREATE TRIGGER g AFTER INSERT ON t BEGIN UPDATE t SET a = CASE WHEN 1 THEN 2 END; \
			 DELETE FROM t; END;",
			"SELECT ';'",
		]);
		assert!(split_statements("  -- only a comment\n").is_empty());
	}
}
