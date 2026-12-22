//! The rules for which programs' notifications are dropped before the
//! embedder shows them.
//!
//! A rule is `all`, or a search expression over the notification's fields:
//! `field:regex` terms (`title`, `body`, `app`, `type`) combined with `and`,
//! `or`, `not` and parentheses, `and` being implied between adjacent terms. A
//! regex with spaces or parentheses is quoted (`body:"(?i)new mail"`), and
//! `\"`, `\(`, `\)` and `\\` escape those characters anywhere. This is
//! calibre's search query grammar.
//!
//! ```
//! # use aiden_term::NotificationFilter;
//! let vim = NotificationFilter::parse(r#"app:"[ng]?vim" and not body:"(?i)update""#)?;
//! # Ok::<(), aiden_term::FilterError>(())
//! ```

use regex::Regex;

use super::Notification;

/// One parsed `filter_notification` rule.
#[derive(Clone, Debug)]
pub struct NotificationFilter(Expr);

impl NotificationFilter {
	/// Parses `rule`.
	///
	/// # Errors
	///
	/// [`FilterError::Syntax`] for an unterminated quote, unbalanced
	/// parentheses or an operator without its operand,
	/// [`FilterError::NoField`] for a term that names no known field, and
	/// [`FilterError::Regex`] for a pattern that does not compile.
	pub fn parse(rule: &str) -> Result<Self, FilterError> {
		if rule.trim() == "all" {
			return Ok(Self(Expr::All));
		}
		let mut parser = Parser { tokens: lex(rule)?, at: 0 };
		let expr = parser.or()?;
		if parser.at < parser.tokens.len() {
			return Err(FilterError::Syntax(aiden_i18n::tr!(
				"notify_filter.extra_characters_at_the_end_of_the_rule"
			)));
		}
		Ok(Self(expr))
	}

	/// Whether the rule drops `notification`.
	#[must_use]
	pub fn matches(&self, notification: &Notification) -> bool {
		self.0.matches(notification)
	}
}

/// Why a `filter_notification` rule did not parse.
#[derive(Debug, thiserror::Error)]
pub enum FilterError {
	/// The expression is malformed.
	#[error("{0}")]
	Syntax(std::borrow::Cow<'static, str>),
	/// A term does not start with `title:`, `body:`, `app:` or `type:`.
	#[error("{}", aiden_i18n::tr!("notify_filter.no_field_title_body_app_type_before_0", detail = format!("{:?}", .0)))]
	NoField(String),
	/// A term's pattern is not a valid regex.
	#[error(transparent)]
	Regex(#[from] regex::Error),
}

/// A notification field a term searches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
	/// The title.
	Title,
	/// The body.
	Body,
	/// The sending application's name.
	App,
	/// Any of the notification's types.
	Type,
}

impl Field {
	/// The field `name` (any case) names.
	fn named(name: &str) -> Option<Self> {
		Some(match name.to_ascii_lowercase().as_str() {
			"title" => Self::Title,
			"body" => Self::Body,
			"app" => Self::App,
			"type" => Self::Type,
			_ => return None,
		})
	}
}

/// A rule's expression tree.
#[derive(Clone, Debug)]
enum Expr {
	/// `all`: every notification.
	All,
	/// Either side matches.
	Or(Box<Self>, Box<Self>),
	/// Both sides match.
	And(Box<Self>, Box<Self>),
	/// The operand does not match.
	Not(Box<Self>),
	/// The field contains a match of the regex.
	Term(Field, Regex),
}

impl Expr {
	/// Whether `n` satisfies the expression.
	fn matches(&self, n: &Notification) -> bool {
		match self {
			Self::All => true,
			Self::Or(lhs, rhs) => lhs.matches(n) || rhs.matches(n),
			Self::And(lhs, rhs) => lhs.matches(n) && rhs.matches(n),
			Self::Not(rhs) => !rhs.matches(n),
			Self::Term(Field::Title, re) => re.is_match(&n.title),
			Self::Term(Field::Body, re) => re.is_match(&n.body),
			Self::Term(Field::App, re) => re.is_match(&n.app_name),
			Self::Term(Field::Type, re) => n.types.iter().any(|t| re.is_match(t)),
		}
	}
}

/// A lexed token.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
	/// `(`.
	Open,
	/// `)`.
	Close,
	/// A run of characters without whitespace, quotes or parentheses.
	Word(String),
	/// The text between double quotes.
	Quoted(String),
}

impl Token {
	/// The word, when this is the operator `op` (any case).
	fn is(&self, op: &str) -> bool {
		matches!(self, Self::Word(w) if w.eq_ignore_ascii_case(op))
	}
}

/// Splits `rule` into tokens, resolving backslash escapes.
fn lex(rule: &str) -> Result<Vec<Token>, FilterError> {
	let mut tokens = Vec::new();
	let mut chars = rule.chars().peekable();
	while let Some(&ch) = chars.peek() {
		match ch {
			c if c.is_whitespace() => {
				chars.next();
			},
			'(' => {
				chars.next();
				tokens.push(Token::Open);
			},
			')' => {
				chars.next();
				tokens.push(Token::Close);
			},
			'"' => {
				chars.next();
				let mut text = String::new();
				loop {
					match chars.next() {
						None => {
							return Err(FilterError::Syntax(aiden_i18n::tr!(
								"notify_filter.a_quote_is_not_closed"
							)));
						},
						Some('"') => break,
						Some('\\') => text.push(escaped(&mut chars)),
						Some(c) => text.push(c),
					}
				}
				tokens.push(Token::Quoted(text));
			},
			_ => {
				let mut text = String::new();
				while let Some(&c) = chars.peek() {
					if c.is_whitespace() || matches!(c, '(' | ')' | '"') {
						break;
					}
					chars.next();
					if c == '\\' {
						text.push(escaped(&mut chars));
					} else {
						text.push(c);
					}
				}
				tokens.push(Token::Word(text));
			},
		}
	}
	Ok(tokens)
}

/// What a backslash just read from `chars` stands for: the escaped `\`,
/// `"`, `(` or `)` alone (taken from `chars`); any other backslash is
/// kept, so regex escapes (`\d`) survive.
fn escaped(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> char {
	chars
		.next_if(|c| matches!(c, '\\' | '"' | '(' | ')'))
		.unwrap_or('\\')
}

/// A recursive-descent parser over [`Token`]s, kitty's precedence: `or`
/// binds loosest, then `and` (explicit or implied), then `not`.
struct Parser {
	/// The rule's tokens.
	tokens: Vec<Token>,
	/// The next token.
	at:     usize,
}

impl Parser {
	/// The next token, if any.
	fn peek(&self) -> Option<&Token> {
		self.tokens.get(self.at)
	}

	/// `and ('or' or)?`.
	fn or(&mut self) -> Result<Expr, FilterError> {
		let lhs = self.and()?;
		if self.peek().is_some_and(|t| t.is("or")) {
			self.at += 1;
			return Ok(Expr::Or(Box::new(lhs), Box::new(self.or()?)));
		}
		Ok(lhs)
	}

	/// `not ('and'? and)?`: a term or `(` after a term implies `and`.
	fn and(&mut self) -> Result<Expr, FilterError> {
		let lhs = self.not()?;
		match self.peek() {
			Some(t) if t.is("and") => self.at += 1,
			Some(t) if t.is("or") => return Ok(lhs),
			Some(Token::Word(_) | Token::Quoted(_) | Token::Open) => {},
			_ => return Ok(lhs),
		}
		Ok(Expr::And(Box::new(lhs), Box::new(self.and()?)))
	}

	/// `'not' not | term`.
	fn not(&mut self) -> Result<Expr, FilterError> {
		if self.peek().is_some_and(|t| t.is("not")) {
			self.at += 1;
			return Ok(Expr::Not(Box::new(self.not()?)));
		}
		self.term()
	}

	/// `'(' or ')' | field:regex | field: "regex"`.
	fn term(&mut self) -> Result<Expr, FilterError> {
		let token = self.peek().cloned().ok_or_else(|| {
			FilterError::Syntax(aiden_i18n::tr!("notify_filter.a_field_or_is_missing"))
		})?;
		self.at += 1;
		let word = match token {
			Token::Open => {
				let expr = self.or()?;
				if self.peek() != Some(&Token::Close) {
					return Err(FilterError::Syntax(aiden_i18n::tr!("notify_filter.a_is_missing")));
				}
				self.at += 1;
				return Ok(expr);
			},
			Token::Close => {
				return Err(FilterError::Syntax(aiden_i18n::tr!("notify_filter.a_has_no_matching")));
			},
			Token::Quoted(text) => return Err(FilterError::NoField(text)),
			Token::Word(word) => word,
		};
		let Some((field, pattern)) = word
			.split_once(':')
			.and_then(|(name, pattern)| Some((Field::named(name)?, pattern)))
		else {
			return Err(FilterError::NoField(word));
		};
		// `body: "a b"` and `body:"a b"` lex as the field, then the quote.
		let pattern = match self.peek() {
			Some(Token::Quoted(quoted)) if pattern.is_empty() => {
				let quoted = quoted.clone();
				self.at += 1;
				quoted
			},
			_ => pattern.to_owned(),
		};
		Ok(Expr::Term(field, Regex::new(&pattern)?))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::notify::{NotifyActions, Occasion, Urgency};

	fn note(title: &str, body: &str, app: &str, types: &[&str]) -> Notification {
		Notification {
			id:              String::new(),
			title:           title.to_owned(),
			body:            body.to_owned(),
			app_name:        app.to_owned(),
			types:           types.iter().map(|t| (*t).to_owned()).collect(),
			icon_names:      Vec::new(),
			icon_data:       None,
			buttons:         Vec::new(),
			sound:           String::from("system"),
			urgency:         Urgency::Normal,
			occasion:        Occasion::default(),
			timeout_ms:      -1,
			actions:         NotifyActions::default(),
			close_reporting: false,
		}
	}

	fn drops(rule: &str, n: &Notification) -> bool {
		NotificationFilter::parse(rule)
			.unwrap_or_else(|e| panic!("{rule}: {e}"))
			.matches(n)
	}

	#[test]
	fn kitty_examples_filter_what_they_say() {
		let vim = note("Saved", "file written", "nvim", &[]);
		let update = note("Plugins", "Update available", "vim", &[]);
		let rule = r#"app:"[ng]?vim" and not body:"(?i)update""#;
		assert!(drops(rule, &vim));
		assert!(!drops(rule, &update));
		assert!(!drops(rule, &note("Saved", "", "emacs", &[])));

		let rule = r#"title:hello or body:"abc.*def""#;
		assert!(drops(rule, &note("hello there", "", "", &[])));
		assert!(drops(rule, &note("", "abc then def", "", &[])));
		assert!(!drops(rule, &note("", "def then abc", "", &[])));

		assert!(drops("all", &note("anything", "", "", &[])));
	}

	#[test]
	fn and_binds_tighter_than_or_and_is_implied_between_terms() {
		let n = note("a", "b", "c", &[]);
		// (title:x and body:b) or app:c
		assert!(drops("title:x body:b or app:c", &n));
		// title:x and (body:b or app:c)
		assert!(!drops("title:x and (body:b or app:c)", &n));
		assert!(drops("NOT title:x AND (body:zzz OR app:c)", &n));
	}

	#[test]
	fn types_match_when_any_type_does() {
		let n = note("t", "", "", &["im.received", "chat"]);
		assert!(drops("type:^chat$", &n));
		assert!(!drops("type:^email", &n));
		assert!(!drops("type:.", &note("t", "", "", &[])));
	}

	#[test]
	fn quoted_patterns_and_escapes_keep_spaces_and_parentheses() {
		let n = note("build (release) done", "", "", &[]);
		// `\(` is a bare parenthesis (a regex group); `\\\(` a literal one.
		assert!(drops(r"title:\(release\)", &n));
		assert!(drops(r#"title: "\\\(release\\\) done""#, &n));
		// A regex escape that is not one of the rule's own survives.
		assert!(drops(r#"title:"\w+ \\\(""#, &n));
		assert!(!drops(r#"title:"\w+ \\\(debug""#, &n));
	}

	#[test]
	fn malformed_rules_are_errors() {
		for rule in [
			"",
			"title:\"open",
			"(title:a",
			"title:a)",
			"not",
			"title:a or",
			"hello",
			"\"no field\"",
			"sender:x",
			"title:(",
			"title:[",
		] {
			assert!(NotificationFilter::parse(rule).is_err(), "{rule:?} parsed");
		}
	}
}
