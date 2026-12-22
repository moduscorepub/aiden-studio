//! `url()` rewriting over stylesheet text, for hosts that resolve a sheet's
//! relative URLs against where it came from before parsing it.

use std::borrow::Cow;

use cssparser::{ParseError as CssError, Parser, Token};

/// Rewrites every `url()` in `src` through `f`.
///
/// `src` is stylesheet or value text; `url()`s at any nesting depth, custom
/// properties and `var()`-holding values included, are visited. `Some(new)`
/// replaces it with `url("<new>")`, `None` keeps it as written. Strings and
/// comments are skipped. Borrows `src` when nothing changed.
pub fn rewrite_urls<'a>(src: &'a str, f: &mut dyn FnMut(&str) -> Option<String>) -> Cow<'a, str> {
	let mut edits = Vec::new();
	walk(&mut Parser::new(src), f, &mut edits);
	if edits.is_empty() {
		return Cow::Borrowed(src);
	}
	let mut out = String::with_capacity(src.len() + edits.len() * 16);
	let mut copied = 0;
	for (start, end, url) in edits {
		out.push_str(&src[copied..start]);
		out.push_str("url(");
		// Writing into a `String` cannot fail.
		let _ = cssparser::serialize_string(&url, &mut out);
		out.push(')');
		copied = end;
	}
	out.push_str(&src[copied..]);
	Cow::Owned(out)
}

/// Collects `(start, end, new url)` byte spans of the `url()`s `f` rewrites.
/// Consumes the whole input so nested blocks parse to exhaustion.
fn walk(
	input: &mut Parser<'_>,
	f: &mut dyn FnMut(&str) -> Option<String>,
	edits: &mut Vec<(usize, usize, String)>,
) {
	loop {
		let start = input.position().byte_index();
		let Ok(token) = input.next_including_whitespace_and_comments() else {
			break;
		};
		match token.clone() {
			Token::UnquotedUrl(url) => {
				if let Some(new) = f(&url) {
					edits.push((start, input.position().byte_index(), new));
				}
			},
			Token::Function(name) if name.eq_ignore_ascii_case("url") => {
				// `url("…")`: exactly one string (modifiers stay as written).
				let url = input
					.parse_nested_block(|i| {
						let url = i.expect_string_cloned()?;
						i.expect_exhausted()?;
						Ok::<_, CssError<()>>(url)
					})
					.ok();
				if let Some(new) = url.and_then(|url| f(&url)) {
					edits.push((start, input.position().byte_index(), new));
				}
			},
			Token::Function(_)
			| Token::ParenthesisBlock
			| Token::SquareBracketBlock
			| Token::CurlyBracketBlock => {
				let _ = input.parse_nested_block(|i| {
					walk(i, f, edits);
					Ok::<(), CssError<()>>(())
				});
			},
			_ => {},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn upper(src: &str) -> String {
		rewrite_urls(src, &mut |url| (!url.starts_with('#')).then(|| url.to_uppercase())).into_owned()
	}

	#[test]
	fn rewrites_quoted_unquoted_and_nested_urls_only() {
		assert_eq!(
			upper(
				".a{background-image:url(icons/a.svg)}\n@media (max-width:9px){.b{--i: url( 'b.png' \
				 )}}.c{filter:url(#f);content:\"url(x)\"}/* url(y) */"
			),
			".a{background-image:url(\"ICONS/A.SVG\")}\n@media (max-width:9px){.b{--i: \
			 url(\"B.PNG\")}}.c{filter:url(#f);content:\"url(x)\"}/* url(y) */"
		);
	}

	#[test]
	fn an_untouched_sheet_stays_borrowed() {
		let src = ".a{color:red;background:url(#x)}";
		assert!(matches!(rewrite_urls(src, &mut |_| None), Cow::Borrowed(_)));
	}

	#[test]
	fn rewritten_paths_are_escaped_as_strings() {
		assert_eq!(
			rewrite_urls(".a{background:url(a.svg)}", &mut |_| Some(String::from(r#"C:\p "q".svg"#))),
			r#".a{background:url("C:\\p \"q\".svg")}"#
		);
	}
}
