//! `docs`: the host tool that looks Aiden's own documentation up
//! ([`aiden_docs`], the book `aiden docs` prints), so a question about Aiden
//! gets the book's answer rather than a guess or a search of the user's
//! project.

use std::fmt::Write as _;

use serde_json::{Value, json};
use aiden_docs::Page;

/// The tool's name, as omp's frames carry it.
pub const NAME: &str = "docs";

/// The search hits one call returns.
const HITS: usize = 12;

/// The lines of a page one call returns.
const LINES: usize = 120;

/// The tool as `set_host_tools` defines it, always in the model's schema.
#[must_use]
pub fn definition() -> Value {
	json!({
		"name": NAME,
		"label": "Aiden docs",
		"description": "Search or read Aiden's documentation: the terminal the user is in, its \
			settings and keys, tabs, panes and blocks, agents, remote hosts and phones, the \
			`aiden` command line, plugins and themes.\n\
			- `query`: search; each hit is `page:line  heading — excerpt`.\n\
			- `page` (a hit's page, such as `guide/remote`), optionally from `line`: read it, \
			numbered, a part at a time.",
		"parameters": {
			"type": "object",
			"properties": {
				"query": {
					"type": "string",
					"description": "Words to search for."
				},
				"page": {
					"type": "string",
					"description": "A page to read, by path or title."
				},
				"line": {
					"type": "integer",
					"description": "page only: the line to read from (default 1)."
				}
			}
		},
		"loadMode": "essential",
	})
}

/// What a call with `args` answers.
///
/// # Errors
/// What the model got wrong, worded for it (the call's error result):
/// neither `query` nor `page`, or a `page` no page goes by.
pub fn answer(args: &Value) -> Result<String, String> {
	let field = |key: &str| {
		args
			.get(key)
			.and_then(Value::as_str)
			.map_or_default(str::trim)
	};
	let page = field("page");
	if !page.is_empty() {
		let Some(found) = aiden_docs::page(page) else {
			return Err(format!("No page is {page:?}: search with `query` to find one."));
		};
		let from = args
			.get("line")
			.and_then(Value::as_u64)
			.and_then(|line| usize::try_from(line).ok())
			.unwrap_or(1)
			.max(1);
		return Ok(read(found, from));
	}
	let query = field("query");
	if query.is_empty() {
		return Err(String::from("Give `query` to search, or `page` to read."));
	}
	let hits = aiden_docs::search(query, HITS);
	if hits.is_empty() {
		return Ok(format!("Nothing in Aiden's docs matches {query:?}."));
	}
	let mut out = String::new();
	for hit in &hits {
		let _ = writeln!(out, "{hit}");
	}
	Ok(out)
}

/// [`LINES`] lines of `page` from line `from`, numbered, and where it goes
/// on.
fn read(page: &Page, from: usize) -> String {
	let mut out = format!("{} ({})\n", page.title, page.path);
	let mut lines = page.text.lines().enumerate().skip(from - 1);
	for (at, line) in lines.by_ref().take(LINES) {
		let _ = writeln!(out, "{:>5}  {line}", at + 1);
	}
	match lines.next() {
		Some((at, _)) => {
			let _ = writeln!(out, "… more from line {}", at + 1);
		},
		None if out.lines().count() == 1 => {
			let _ = writeln!(out, "(the page ends before line {from})");
		},
		None => {},
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_long_page_reads_on_from_where_the_last_part_stopped() {
		let page = aiden_docs::pages()
			.iter()
			.find(|page| page.text.lines().count() > LINES)
			.expect("a page longer than one part");
		let first = answer(&json!({ "page": page.path })).unwrap();
		let next = first
			.lines()
			.last()
			.and_then(|line| line.strip_prefix("… more from line "))
			.and_then(|line| line.parse::<usize>().ok())
			.unwrap_or_else(|| panic!("no continuation in {first}"));
		assert_eq!(next, LINES + 1);
		let second = answer(&json!({ "page": page.path, "line": next })).unwrap();
		let line = second.lines().nth(1).unwrap();
		assert_eq!(line.split_whitespace().next(), Some(next.to_string().as_str()), "{line}");
		let past = answer(&json!({ "page": page.path, "line": 1_000_000 })).unwrap();
		assert!(past.ends_with("(the page ends before line 1000000)\n"), "{past}");
	}

	#[test]
	fn a_search_names_pages_and_mistakes_are_errors_for_the_model() {
		let hits = answer(&json!({ "query": "remote update" })).unwrap();
		assert!(
			hits
				.lines()
				.any(|hit| hit.starts_with("guide/remote:") || hit.starts_with("reference/cli:")),
			"{hits}"
		);
		assert!(answer(&json!({ "page": "no/such/page" })).is_err());
		assert!(answer(&json!({ "query": "  " })).is_err());
	}
}
