//! URI references as JSON Schema resolves them (RFC 3986, section 5) and
//! JSON Pointer fragments.

/// Whether `s` starts with a URI scheme (`https:`, `file:`, `urn:`); a
/// single letter followed by `:` is a Windows drive, not a scheme.
pub(super) fn has_scheme(s: &str) -> bool {
	let Some(colon) = s.find(':') else {
		return false;
	};
	let scheme = &s[..colon];
	scheme.len() > 1
		&& scheme.starts_with(|c: char| c.is_ascii_alphabetic())
		&& scheme
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `uri` without its fragment.
pub(super) fn strip_fragment(uri: &str) -> &str {
	uri.find('#').map_or(uri, |at| &uri[..at])
}

/// `uri` split at `#`: the document and the fragment (empty without one).
pub(super) fn split(uri: &str) -> (&str, &str) {
	uri.find('#')
		.map_or((uri, ""), |at| (&uri[..at], &uri[at + 1..]))
}

/// The parts of an absolute URI: `scheme://authority` (or `scheme:`, or
/// nothing for a plain path), the path, and the query with its `?`.
fn parts(uri: &str) -> (&str, &str, &str) {
	let uri = strip_fragment(uri);
	let (head, query) = uri
		.find('?')
		.map_or((uri, ""), |at| (&uri[..at], &uri[at..]));
	if !has_scheme(head) {
		return ("", head, query);
	}
	let colon = head.find(':').unwrap_or(0) + 1;
	let rest = &head[colon..];
	if let Some(after) = rest.strip_prefix("//") {
		let end = after.find('/').map_or(head.len(), |at| colon + 2 + at);
		(&head[..end], &head[end..], query)
	} else {
		(&head[..colon], rest, query)
	}
}

/// `reference` resolved against the absolute `base`.
pub(super) fn resolve(base: &str, reference: &str) -> String {
	if has_scheme(reference) {
		let (prefix, path, query) = parts(reference);
		let (_, fragment) = split(reference);
		return join(prefix, &remove_dots(path), query, fragment);
	}
	let (prefix, path, query) = parts(base);
	let (reference, fragment) = split(reference);
	if reference.is_empty() {
		return join(prefix, path, query, fragment);
	}
	if let Some(rest) = reference.strip_prefix("//") {
		let scheme = prefix.find(':').map_or("", |at| &prefix[..=at]);
		let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
		return join(&format!("{scheme}//{authority}"), &remove_dots(path), "", fragment);
	}
	let (ref_path, ref_query) = reference
		.find('?')
		.map_or((reference, ""), |at| (&reference[..at], &reference[at..]));
	if ref_path.is_empty() {
		return join(prefix, path, ref_query, fragment);
	}
	let merged = if ref_path.starts_with('/') {
		ref_path.to_owned()
	} else if prefix.contains("//") && path.is_empty() {
		format!("/{ref_path}")
	} else {
		let dir = path.rfind('/').map_or("", |at| &path[..=at]);
		format!("{dir}{ref_path}")
	};
	join(prefix, &remove_dots(&merged), ref_query, fragment)
}

fn join(prefix: &str, path: &str, query: &str, fragment: &str) -> String {
	let mut out =
		String::with_capacity(prefix.len() + path.len() + query.len() + fragment.len() + 1);
	out.push_str(prefix);
	out.push_str(path);
	out.push_str(query);
	if !fragment.is_empty() {
		out.push('#');
		out.push_str(fragment);
	}
	out
}

/// `path` without `.` and `..` segments.
fn remove_dots(path: &str) -> String {
	if !path.split('/').any(|s| s == "." || s == "..") {
		return path.to_owned();
	}
	let absolute = path.starts_with('/');
	let mut out: Vec<&str> = Vec::new();
	let segments: Vec<&str> = path.split('/').collect();
	let last = segments.len() - 1;
	for (i, seg) in segments.iter().enumerate() {
		match *seg {
			"." => {
				if i == last {
					out.push("");
				}
			},
			".." => {
				if out.len() > usize::from(absolute) {
					out.pop();
				}
				if i == last {
					out.push("");
				}
			},
			s => out.push(s),
		}
	}
	let joined = out.join("/");
	if absolute && !joined.starts_with('/') {
		format!("/{joined}")
	} else {
		joined
	}
}

/// `s` with `%XX` escapes decoded (invalid ones kept as written).
pub(super) fn percent_decode(s: &str) -> String {
	if !s.contains('%') {
		return s.to_owned();
	}
	let bytes = s.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%'
			&& let Some(hex) = s.get(i + 1..i + 3)
			&& let Ok(byte) = u8::from_str_radix(hex, 16)
		{
			out.push(byte);
			i += 3;
		} else {
			out.push(bytes[i]);
			i += 1;
		}
	}
	String::from_utf8_lossy(&out).into_owned()
}

/// A JSON Pointer token for `key` (`~` and `/` escaped).
pub(super) fn escape_token(key: &str) -> String {
	if key.contains(['~', '/']) {
		key.replace('~', "~0").replace('/', "~1")
	} else {
		key.to_owned()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn schema_uri_resolution() {
		let base = "https://example.com/schemas/root.json";
		assert_eq!(resolve(base, "item.json"), "https://example.com/schemas/item.json");
		assert_eq!(resolve(base, "../other.json#/a"), "https://example.com/other.json#/a");
		assert_eq!(resolve(base, "/abs.json"), "https://example.com/abs.json");
		assert_eq!(
			resolve(base, "#/definitions/x"),
			"https://example.com/schemas/root.json#/definitions/x"
		);
		assert_eq!(resolve(base, "//cdn.org/s.json"), "https://cdn.org/s.json");
		assert_eq!(resolve(base, "urn:x:y"), "urn:x:y");
		assert_eq!(resolve("/home/u/proj/schema.json", "./defs/a.json"), "/home/u/proj/defs/a.json");
		assert_eq!(resolve("/home/u/proj/schema.json", "../b.json#c"), "/home/u/b.json#c");
		assert_eq!(resolve("https://example.com", "a.json"), "https://example.com/a.json");
		assert!(!has_scheme("C:\\schemas\\a.json"));
		assert_eq!(percent_decode("a%20b%2"), "a b%2");
	}
}
