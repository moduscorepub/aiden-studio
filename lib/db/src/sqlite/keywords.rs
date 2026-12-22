//! SQL keywords and functions for completion and their documentation.
//!
//! The lists the SQL editor completes and highlights: keywords (with the
//! common type names) and SQLite's built-in functions, each overload with
//! its argument list and the one-line description shown beside the
//! completion. The JSON functions join them here.

/// Keywords the SQL editor completes and highlights, uppercase, including
/// the type names `INT INTEGER REAL TEXT BLOB NUMERIC CHAR`.
pub const KEYWORDS: &[&str] = &[
	"ABORT",
	"ACTION",
	"ADD",
	"AFTER",
	"ALL",
	"ALTER",
	"ALWAYS",
	"ANALYZE",
	"AND",
	"ANY",
	"AS",
	"ASC",
	"ATTACH",
	"AUTOINCREMENT",
	"BEFORE",
	"BEGIN",
	"BETWEEN",
	"BY",
	"CASCADE",
	"CASE",
	"CAST",
	"CHECK",
	"COLLATE",
	"COLUMN",
	"COMMIT",
	"CONFLICT",
	"CONSTRAINT",
	"CREATE",
	"CROSS",
	"CURRENT",
	"CURRENT_DATE",
	"CURRENT_TIME",
	"CURRENT_TIMESTAMP",
	"DATABASE",
	"DEFAULT",
	"DEFERRABLE",
	"DEFERRED",
	"DELETE",
	"DESC",
	"DETACH",
	"DISTINCT",
	"DO",
	"DROP",
	"EACH",
	"ELSE",
	"END",
	"ESCAPE",
	"EXCEPT",
	"EXCLUSIVE",
	"EXISTS",
	"EXPLAIN",
	"FAIL",
	"FILTER",
	"FOLLOWING",
	"FOR",
	"FOREIGN",
	"FROM",
	"FULL",
	"GENERATED",
	"GLOB",
	"GROUP",
	"HAVING",
	"IF",
	"IGNORE",
	"IMMEDIATE",
	"IN",
	"INDEX",
	"INDEXED",
	"INITIALLY",
	"INNER",
	"INSERT",
	"INSTEAD",
	"INTERSECT",
	"INTO",
	"IS",
	"ISNULL",
	"JOIN",
	"KEY",
	"LEFT",
	"LIKE",
	"LIMIT",
	"MATCH",
	"NATURAL",
	"NO",
	"NOT",
	"NOTHING",
	"NOTNULL",
	"NULL",
	"OF",
	"OFFSET",
	"ON",
	"OR",
	"ORDER",
	"OUTER",
	"OVER",
	"PARTITION",
	"PLAN",
	"PRAGMA",
	"PRECEDING",
	"PRIMARY",
	"QUERY",
	"RAISE",
	"RANGE",
	"RECURSIVE",
	"REFERENCES",
	"REGEXP",
	"REINDEX",
	"RELEASE",
	"RENAME",
	"REPLACE",
	"RESTRICT",
	"RETURNING",
	"RIGHT",
	"ROLLBACK",
	"ROWID",
	"ROW",
	"ROWS",
	"SAVEPOINT",
	"SELECT",
	"SET",
	"STORED",
	"STRICT",
	"TABLE",
	"TEMP",
	"TEMPORARY",
	"THEN",
	"TO",
	"TRANSACTION",
	"TRIGGER",
	"UNBOUNDED",
	"UNION",
	"UNIQUE",
	"UPDATE",
	"USING",
	"VACUUM",
	"VALUES",
	"VIEW",
	"VIRTUAL",
	"WHEN",
	"WHERE",
	"WINDOW",
	"WITH",
	"WITHOUT",
	"INT",
	"INTEGER",
	"REAL",
	"TEXT",
	"BLOB",
	"NUMERIC",
	"CHAR",
];

/// Whether `word` is one of [`KEYWORDS`], case-insensitively.
pub fn is_keyword(word: &str) -> bool {
	KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(word))
}

/// Which family a built-in function belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
	/// Core scalar functions.
	Core,
	/// Date and time functions.
	DateTime,
	/// Aggregate functions.
	Aggregate,
	/// Window functions.
	Window,
	/// Math functions (SQLite 3.35+, when compiled in).
	Math,
	/// JSON functions.
	Json,
}

/// One overload of a built-in SQL function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
	/// Its name, lowercase (SQL function names are case-insensitive).
	pub name:  &'static str,
	/// Its argument list as shown in completion: `(X,Y)`.
	pub args:  &'static str,
	/// What it does, in one or two sentences.
	doc_key:   &'static str,
	/// Its family.
	pub group: Group,
}

impl Function {
	/// The one-line description shown in completion.
	pub fn doc(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.doc_key)
	}
}

const fn f(name: &'static str, args: &'static str, doc: &'static str, group: Group) -> Function {
	Function { name, args, doc_key: doc, group }
}

/// Every built-in function overload the editor completes, in DB4S's order
/// (core, date and time, aggregate, window, math) followed by JSON.
pub const FUNCTIONS: &[Function] = &[
	f("abs", "(X)", "sql_function.abs", Group::Core),
	f("changes", "()", "sql_function.changes", Group::Core),
	f("char", "(X1,X2,...)", "sql_function.char", Group::Core),
	f("coalesce", "(X,Y,...)", "sql_function.coalesce", Group::Core),
	f("concat", "(X,...)", "sql_function.concat", Group::Core),
	f("concat_ws", "(SEP,X,...)", "sql_function.concat_ws", Group::Core),
	f("format", "(FORMAT,...)", "sql_function.format", Group::Core),
	f("glob", "(X,Y)", "sql_function.glob", Group::Core),
	f("ifnull", "(X,Y)", "sql_function.ifnull", Group::Core),
	f("instr", "(X,Y)", "sql_function.instr", Group::Core),
	f("hex", "(X)", "sql_function.hex", Group::Core),
	f("iif", "(X,Y,Z)", "sql_function.iif", Group::Core),
	f("last_insert_rowid", "()", "sql_function.last_insert_rowid", Group::Core),
	f("length", "(X)", "sql_function.length", Group::Core),
	f("like", "(X,Y)", "sql_function.like", Group::Core),
	f("like", "(X,Y,Z)", "sql_function.like_2", Group::Core),
	f("likelihood", "(X,Y)", "sql_function.likelihood", Group::Core),
	f("likely", "(X)", "sql_function.likely", Group::Core),
	f("load_extension", "(X)", "sql_function.load_extension", Group::Core),
	f("load_extension", "(X,Y)", "sql_function.load_extension_2", Group::Core),
	f("lower", "(X)", "sql_function.lower", Group::Core),
	f("ltrim", "(X)", "sql_function.ltrim", Group::Core),
	f("ltrim", "(X,Y)", "sql_function.ltrim_2", Group::Core),
	f("max", "(X,Y,...)", "sql_function.max", Group::Core),
	f("min", "(X,Y,...)", "sql_function.min", Group::Core),
	f("nullif", "(X,Y)", "sql_function.nullif", Group::Core),
	f("octet_length", "(X)", "sql_function.octet_length", Group::Core),
	f("printf", "(FORMAT,...)", "sql_function.printf", Group::Core),
	f("quote", "(X)", "sql_function.quote", Group::Core),
	f("random", "()", "sql_function.random", Group::Core),
	f("randomblob", "(N)", "sql_function.randomblob", Group::Core),
	f("replace", "(X,Y,Z)", "sql_function.replace", Group::Core),
	f("round", "(X)", "sql_function.round", Group::Core),
	f("round", "(X,Y)", "sql_function.round_2", Group::Core),
	f("rtrim", "(X)", "sql_function.rtrim", Group::Core),
	f("rtrim", "(X,Y)", "sql_function.rtrim_2", Group::Core),
	f("soundex", "(X)", "sql_function.soundex", Group::Core),
	f("substr", "(X,Y)", "sql_function.substr", Group::Core),
	f("substr", "(X,Y,Z)", "sql_function.substr_2", Group::Core),
	f("total_changes", "()", "sql_function.total_changes", Group::Core),
	f("trim", "(X)", "sql_function.trim", Group::Core),
	f("trim", "(X,Y)", "sql_function.trim_2", Group::Core),
	f("typeof", "(X)", "sql_function.typeof", Group::Core),
	f("unhex", "(X)", "sql_function.unhex", Group::Core),
	f("unhex", "(X,Y)", "sql_function.unhex_2", Group::Core),
	f("unicode", "(X)", "sql_function.unicode", Group::Core),
	f("unlikely", "(X)", "sql_function.unlikely", Group::Core),
	f("upper", "(X)", "sql_function.upper", Group::Core),
	f("zeroblob", "(N)", "sql_function.zeroblob", Group::Core),
	f("date", "(timestring,modifier,modifier,...)", "sql_function.date", Group::DateTime),
	f("time", "(timestring,modifier,modifier,...)", "sql_function.time", Group::DateTime),
	f("datetime", "(timestring,modifier,modifier,...)", "sql_function.datetime", Group::DateTime),
	f("julianday", "(timestring,modifier,modifier,...)", "sql_function.julianday", Group::DateTime),
	f(
		"strftime",
		"(format,timestring,modifier,modifier,...)",
		"sql_function.strftime",
		Group::DateTime,
	),
	f("unixepoch", "(timestring,modifier,modifier,...)", "sql_function.unixepoch", Group::DateTime),
	f("timediff", "(time-value-1,time-value-2)", "sql_function.timediff", Group::DateTime),
	f("avg", "(X)", "sql_function.avg", Group::Aggregate),
	f("count", "(X)", "sql_function.count", Group::Aggregate),
	f("group_concat", "(X)", "sql_function.group_concat", Group::Aggregate),
	f("group_concat", "(X,Y)", "sql_function.group_concat_2", Group::Aggregate),
	f("string_agg", "(X,Y)", "sql_function.string_agg", Group::Aggregate),
	f("max", "(X)", "sql_function.max_2", Group::Aggregate),
	f("min", "(X)", "sql_function.min_2", Group::Aggregate),
	f("sum", "(X)", "sql_function.sum", Group::Aggregate),
	f("total", "(X)", "sql_function.total", Group::Aggregate),
	f("row_number", "()", "sql_function.row_number", Group::Window),
	f("rank", "()", "sql_function.rank", Group::Window),
	f("dense_rank", "()", "sql_function.dense_rank", Group::Window),
	f("percent_rank", "()", "sql_function.percent_rank", Group::Window),
	f("cume_dist", "()", "sql_function.cume_dist", Group::Window),
	f("ntile", "(N)", "sql_function.ntile", Group::Window),
	f("lag", "(expr)", "sql_function.lag", Group::Window),
	f("lag", "(expr,offset)", "sql_function.lag_2", Group::Window),
	f("lag", "(expr,offset,default)", "sql_function.lag_3", Group::Window),
	f("lead", "(expr)", "sql_function.lead", Group::Window),
	f("lead", "(expr,offset)", "sql_function.lead_2", Group::Window),
	f("lead", "(expr,offset,default)", "sql_function.lead_3", Group::Window),
	f("first_value", "(expr)", "sql_function.first_value", Group::Window),
	f("last_value", "(expr)", "sql_function.last_value", Group::Window),
	f("nth_value", "(expr,N)", "sql_function.nth_value", Group::Window),
	f("acos", "(X)", "sql_function.acos", Group::Math),
	f("acosh", "(X)", "sql_function.acosh", Group::Math),
	f("asin", "(X)", "sql_function.asin", Group::Math),
	f("asinh", "(X)", "sql_function.asinh", Group::Math),
	f("atan", "(X)", "sql_function.atan", Group::Math),
	f("atan2", "(X,Y)", "sql_function.atan2", Group::Math),
	f("atanh", "(X)", "sql_function.atanh", Group::Math),
	f("ceil", "(X)", "sql_function.ceil", Group::Math),
	f("ceiling", "(X)", "sql_function.ceiling", Group::Math),
	f("cos", "(X)", "sql_function.cos", Group::Math),
	f("cosh", "(X)", "sql_function.cosh", Group::Math),
	f("degrees", "(X)", "sql_function.degrees", Group::Math),
	f("exp", "(X)", "sql_function.exp", Group::Math),
	f("floor", "(X)", "sql_function.floor", Group::Math),
	f("ln", "(X)", "sql_function.ln", Group::Math),
	f("log", "(B,X)", "sql_function.log", Group::Math),
	f("log", "(X)", "sql_function.log_2", Group::Math),
	f("log10", "(X)", "sql_function.log10", Group::Math),
	f("log2", "(X)", "sql_function.log2", Group::Math),
	f("mod", "(X,Y)", "sql_function.mod", Group::Math),
	f("pi", "()", "sql_function.pi", Group::Math),
	f("pow", "(X,Y)", "sql_function.pow", Group::Math),
	f("power", "(X,Y)", "sql_function.power", Group::Math),
	f("radians", "(X)", "sql_function.radians", Group::Math),
	f("sin", "(X)", "sql_function.sin", Group::Math),
	f("sinh", "(X)", "sql_function.sinh", Group::Math),
	f("sqrt", "(X)", "sql_function.sqrt", Group::Math),
	f("tan", "(X)", "sql_function.tan", Group::Math),
	f("tanh", "(X)", "sql_function.tanh", Group::Math),
	f("trunc", "(X)", "sql_function.trunc", Group::Math),
	f("json", "(X)", "sql_function.json", Group::Json),
	f("jsonb", "(X)", "sql_function.jsonb", Group::Json),
	f("json_array", "(value1,value2,...)", "sql_function.json_array", Group::Json),
	f("json_array_length", "(json)", "sql_function.json_array_length", Group::Json),
	f("json_array_length", "(json,path)", "sql_function.json_array_length_2", Group::Json),
	f("json_error_position", "(json)", "sql_function.json_error_position", Group::Json),
	f("json_extract", "(json,path,...)", "sql_function.json_extract", Group::Json),
	f("jsonb_extract", "(json,path,...)", "sql_function.jsonb_extract", Group::Json),
	f("json_insert", "(json,path,value,...)", "sql_function.json_insert", Group::Json),
	f("json_object", "(label1,value1,...)", "sql_function.json_object", Group::Json),
	f("json_patch", "(T,P)", "sql_function.json_patch", Group::Json),
	f("json_pretty", "(json)", "sql_function.json_pretty", Group::Json),
	f("json_pretty", "(json,indent)", "sql_function.json_pretty_2", Group::Json),
	f("json_remove", "(json,path,...)", "sql_function.json_remove", Group::Json),
	f("json_replace", "(json,path,value,...)", "sql_function.json_replace", Group::Json),
	f("json_set", "(json,path,value,...)", "sql_function.json_set", Group::Json),
	f("json_type", "(json)", "sql_function.json_type", Group::Json),
	f("json_type", "(json,path)", "sql_function.json_type_2", Group::Json),
	f("json_valid", "(json)", "sql_function.json_valid", Group::Json),
	f("json_valid", "(json,flags)", "sql_function.json_valid_2", Group::Json),
	f("json_quote", "(X)", "sql_function.json_quote", Group::Json),
	f("json_group_array", "(X)", "sql_function.json_group_array", Group::Json),
	f("json_group_object", "(NAME,VALUE)", "sql_function.json_group_object", Group::Json),
	f("json_each", "(json)", "sql_function.json_each", Group::Json),
	f("json_each", "(json,path)", "sql_function.json_each_2", Group::Json),
	f("json_tree", "(json)", "sql_function.json_tree", Group::Json),
	f("json_tree", "(json,path)", "sql_function.json_tree_2", Group::Json),
];

/// The overloads of the function `name`, case-insensitively.
pub fn functions(name: &str) -> impl Iterator<Item = &'static Function> + '_ {
	FUNCTIONS
		.iter()
		.filter(move |f| f.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
	use super::{Group, functions, is_keyword};

	#[test]
	fn overloads_are_found_case_insensitively() {
		let substr: Vec<_> = functions("SUBSTR").map(|f| f.args).collect();
		assert_eq!(substr, ["(X,Y)", "(X,Y,Z)"]);
		let max: Vec<_> = functions("max").map(|f| f.group).collect();
		assert_eq!(max, [Group::Core, Group::Aggregate]);
		assert!(is_keyword("autoincrement"));
		assert!(!is_keyword("abs"));
	}
}
