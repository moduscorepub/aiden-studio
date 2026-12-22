//! YAML scalars: the core schema's typing of plain text and the ways a string
//! can be written (plain, quoted, block).

use std::fmt::Write as _;

use crate::Value;

/// Whether `b` separates tokens on a line.
pub(super) const fn ws(b: u8) -> bool {
	b == b' ' || b == b'\t'
}

/// Whether `b` opens, closes or separates flow collection entries.
pub(super) const fn flow_ind(b: u8) -> bool {
	matches!(b, b',' | b'[' | b']' | b'{' | b'}')
}

/// A plain scalar's value under the YAML 1.2 core schema.
pub(super) fn resolve(s: &str) -> Value {
	match s {
		"" | "~" | "null" | "Null" | "NULL" => Value::Null,
		"true" | "True" | "TRUE" => Value::Bool(true),
		"false" | "False" | "FALSE" => Value::Bool(false),
		".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" => Value::Float(f64::INFINITY),
		"-.inf" | "-.Inf" | "-.INF" => Value::Float(f64::NEG_INFINITY),
		".nan" | ".NaN" | ".NAN" => Value::Float(f64::NAN),
		_ => number(s).unwrap_or_else(|| Value::Str(s.to_owned())),
	}
}

/// `s` as a core-schema integer or float.
fn number(s: &str) -> Option<Value> {
	let radix = |digits: &str, radix: u32| {
		(!digits.is_empty() && digits.chars().all(|c| c.is_digit(radix))).then(|| {
			i64::from_str_radix(digits, radix).map_or_else(|_| Value::Number(s.to_owned()), Value::Int)
		})
	};
	if let Some(hex) = s.strip_prefix("0x") {
		return radix(hex, 16);
	}
	if let Some(oct) = s.strip_prefix("0o") {
		return radix(oct, 8);
	}
	let body = s.strip_prefix(['-', '+']).unwrap_or(s);
	if !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit()) {
		return Some(
			s.parse()
				.map_or_else(|_| Value::Number(s.to_owned()), Value::Int),
		);
	}
	float(body)
		.then(|| s.parse().ok().map(Value::Float))
		.flatten()
}

/// Whether `s` (sign removed) is
/// `(\.[0-9]+|[0-9]+(\.[0-9]*)?)([eE][-+]?[0-9]+)?`.
fn float(s: &str) -> bool {
	let b = s.as_bytes();
	let digits = |mut i: usize| {
		while b.get(i).is_some_and(u8::is_ascii_digit) {
			i += 1;
		}
		i
	};
	let int = digits(0);
	let mut i = int;
	if b.get(i) == Some(&b'.') {
		let frac = digits(i + 1);
		if int == 0 && frac == i + 1 {
			return false;
		}
		i = frac;
	} else if int == 0 {
		return false;
	}
	if matches!(b.get(i), Some(b'e' | b'E')) {
		i += 1;
		if matches!(b.get(i), Some(b'-' | b'+')) {
			i += 1;
		}
		let exp = digits(i);
		if exp == i {
			return false;
		}
		i = exp;
	}
	i == b.len()
}

/// Whether `s` can be written as a plain scalar that reads back as itself: a
/// string (`key` drops that need, keys keep their text whatever its type)
/// with no indicator, comment or separator in the way.
pub(super) fn plain_ok(s: &str, flow: bool, key: bool) -> bool {
	let b = s.as_bytes();
	let (Some(&first), Some(&last)) = (b.first(), b.last()) else {
		return false;
	};
	if ws(first) || ws(last) || s.chars().any(|c| c.is_control() || c == '\u{feff}') {
		return false;
	}
	if matches!(
		first,
		b'#'
			| b','
			| b'['
			| b']'
			| b'{'
			| b'}'
			| b'&'
			| b'*'
			| b'!'
			| b'|'
			| b'>'
			| b'\''
			| b'"'
			| b'%'
			| b'@'
			| b'`'
	) {
		return false;
	}
	if matches!(first, b'-' | b'?' | b':')
		&& b.get(1).is_none_or(|&c| ws(c) || (flow && flow_ind(c)))
	{
		return false;
	}
	if s.starts_with("---") || s.starts_with("...") {
		return false;
	}
	if s.contains(": ")
		|| s.ends_with(':')
		|| s.contains(" #")
		|| (flow && b.iter().any(|&c| flow_ind(c)))
	{
		return false;
	}
	key || matches!(resolve(s), Value::Str(_))
}

/// `s` double-quoted, escaped.
pub(super) fn double(s: &str) -> String {
	let mut out = String::with_capacity(s.len() + 2);
	out.push('"');
	for c in s.chars() {
		match c {
			'"' => out.push_str("\\\""),
			'\\' => out.push_str("\\\\"),
			'\n' => out.push_str("\\n"),
			'\t' => out.push_str("\\t"),
			'\r' => out.push_str("\\r"),
			'\0' => out.push_str("\\0"),
			c if c.is_control() || c == '\u{feff}' => {
				let n = c as u32;
				let _ = if n < 0x100 {
					write!(out, "\\x{n:02x}")
				} else {
					write!(out, "\\u{n:04x}")
				};
			},
			c => out.push(c),
		}
	}
	out.push('"');
	out
}

/// `s` single-quoted, when it has no line break or control character.
pub(super) fn single(s: &str) -> Option<String> {
	(!s.chars().any(char::is_control)).then(|| format!("'{}'", s.replace('\'', "''")))
}

/// A float as YAML writes it (`.inf`, `.nan`, always with a dot or
/// exponent).
pub(super) fn float_text(f: f64) -> String {
	if f.is_nan() {
		".nan".into()
	} else if f.is_infinite() {
		if f > 0.0 {
			".inf".into()
		} else {
			"-.inf".into()
		}
	} else {
		format!("{f:?}")
	}
}

/// `s` as a block scalar (`|` or, for one line, `>` when `folded`): the
/// header, then each line after `nl` and `indent`. `None` when a block cannot
/// hold it exactly (a carriage return, a control character, a first line
/// starting with a space).
pub(super) fn block(s: &str, indent: &str, nl: &str, folded: bool) -> Option<String> {
	let body = s.trim_end_matches('\n');
	let trailing = s.len() - body.len();
	if body.is_empty() || s.chars().any(|c| c != '\n' && c != '\t' && c.is_control()) {
		return None;
	}
	if body
		.split('\n')
		.find(|l| !l.is_empty())
		.is_some_and(|l| l.starts_with(' ') || l.starts_with('\t'))
	{
		return None;
	}
	let folded = folded && !body.contains('\n');
	let chomp = match trailing {
		0 => "-",
		1 => "",
		_ => "+",
	};
	let mut out = format!("{}{chomp}", if folded { '>' } else { '|' });
	for line in body.split('\n') {
		out.push_str(nl);
		if !line.is_empty() {
			out.push_str(indent);
			out.push_str(line);
		}
	}
	for _ in 1..trailing {
		out.push_str(nl);
	}
	Some(out)
}

/// The value of a scalar read as `text` in `style`, under `tag`: plain text
/// typed by the core schema, quoted and block text a string, core tags
/// (`!!str`, `!!int`, …) forcing a type, other tags kept as
/// [`Value::Other`].
pub(super) fn tagged(tag: Option<&str>, text: String, plain: bool) -> Value {
	let core = tag.map(|t| {
		t.strip_prefix("!<tag:yaml.org,2002:")
			.map_or(t, |r| r.trim_end_matches('>'))
	});
	let core = core.map(|t| t.strip_prefix("!!").unwrap_or(t));
	match (tag, core) {
		(None, _) => {
			if plain {
				resolve(&text)
			} else {
				Value::Str(text)
			}
		},
		(_, Some("!" | "str")) => Value::Str(text),
		(_, Some("null")) => Value::Null,
		(_, Some("bool")) => match resolve(&text) {
			v @ Value::Bool(_) => v,
			_ => Value::Str(text),
		},
		(_, Some("int")) => match number(&text) {
			Some(v @ (Value::Int(_) | Value::Number(_))) => v,
			_ => Value::Str(text),
		},
		(_, Some("float")) => match resolve(&text) {
			Value::Int(i) => Value::Float(i as f64),
			v @ Value::Float(_) => v,
			_ => Value::Str(text),
		},
		(_, Some("timestamp")) => Value::Date(text),
		(Some(t), _) => Value::Other { tag: t.to_owned(), text },
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn core_schema() {
		assert_eq!(resolve("~"), Value::Null);
		assert_eq!(resolve("True"), Value::Bool(true));
		assert_eq!(resolve("yes"), Value::Str("yes".into()));
		assert_eq!(resolve("0x1F"), Value::Int(31));
		assert_eq!(resolve("0o17"), Value::Int(15));
		assert_eq!(resolve("-12"), Value::Int(-12));
		assert_eq!(resolve("99999999999999999999"), Value::Number("99999999999999999999".into()));
		assert_eq!(resolve("1.5e3"), Value::Float(1500.0));
		assert_eq!(resolve(".5"), Value::Float(0.5));
		assert_eq!(resolve("-.inf"), Value::Float(f64::NEG_INFINITY));
		assert!(matches!(resolve(".NaN"), Value::Float(f) if f.is_nan()));
		assert_eq!(resolve("1.2.3"), Value::Str("1.2.3".into()));
		assert_eq!(resolve("1_000"), Value::Str("1_000".into()));
		assert_eq!(resolve("."), Value::Str(".".into()));
	}

	#[test]
	fn plain_safety() {
		assert!(plain_ok("hello world", false, false));
		assert!(plain_ok("http://x:80/a", false, false));
		assert!(!plain_ok("true", false, false));
		assert!(plain_ok("true", false, true));
		assert!(!plain_ok("a: b", false, false));
		assert!(!plain_ok("- a", false, false));
		assert!(plain_ok("-a", false, false));
		assert!(!plain_ok("a,b", true, false));
		assert!(!plain_ok("", false, false));
		assert!(!plain_ok(" a", false, false));
		assert!(!plain_ok("a #b", false, false));
	}

	#[test]
	fn quoting() {
		assert_eq!(double("a\"b\\\n\u{7}"), r#""a\"b\\\n\x07""#);
		assert_eq!(single("it's").as_deref(), Some("'it''s'"));
		assert_eq!(single("a\nb"), None);
		assert_eq!(float_text(1.0), "1.0");
		assert_eq!(float_text(f64::NEG_INFINITY), "-.inf");
		assert_eq!(block("a\nb\n", "  ", "\n", false).as_deref(), Some("|\n  a\n  b"));
		assert_eq!(block("a", "  ", "\n", true).as_deref(), Some(">-\n  a"));
		assert_eq!(block("a\n\n", "  ", "\n", false).as_deref(), Some("|+\n  a\n"));
		assert_eq!(block(" a\n", "  ", "\n", false), None);
	}
}
