//! What the hosts driving pages share ([`WebCall`](crate::WebCall)): macOS
//! (`WKWebView`) and Linux (WPE WebKit, WebKitGTK) run the same engine, so
//! the scripts they inject and the policies they apply are written once;
//! Windows (`WebView2`) shares the eval wrapper, the allowed-host matching,
//! download names and the page's measure (content rule lists are
//! `WebKit`'s alone).
//!
//! [`WebCall::Eval`](crate::WebCall::Eval) runs [`eval_body`], an async
//! function body (`callAsyncJavaScript`,
//! `webkit_web_view_call_async_javascript_function`) taking the call's
//! arguments as the JSON text [`ARGS`]; it comes back as text tagged by its
//! first letter, which [`tagged`] reads.
#![cfg_attr(
	not(feature = "webview-drive"),
	allow(dead_code, reason = "only the page drivers use most of it")
)]

use std::path::{Path, PathBuf};

#[cfg(feature = "webview-drive")]
use crate::WebAnswer;

/// The handler scripts post messages to.
pub const MESSAGE: &str = "aiden";
/// The handler scripts name their frame with.
pub const FRAME: &str = "stencilFrame";
/// [`eval_body`]'s argument holding the call's arguments (JSON).
pub const ARGS: &str = "__stencilArgs";

/// The most pixels a [`WebCall::Capture`](crate::WebCall::Capture) image
/// may have (a 16384 px square).
pub const MAX_PIXELS: f64 = 16384.0 * 16384.0;

/// The page's document size (CSS px), as `width,height`.
pub const EXTENT: &str = "(() => { const d = document.documentElement, b = document.body; return \
                          [Math.max(d.scrollWidth, b ? b.scrollWidth : 0, innerWidth), \
                          Math.max(d.scrollHeight, b ? b.scrollHeight : 0, innerHeight)].join(); \
                          })()";

/// The async function body calling `function` (a function expression's
/// source) with the arguments [`ARGS`] holds, awaiting a returned promise.
/// It returns text tagged by its first letter: `u` undefined, `v` JSON, `n`
/// not JSON (why), `e` thrown (what, with the stack).
pub fn eval_body(function: &str) -> String {
	format!(
		"const f = (\n{function}\n);\nlet value;\ntry {{ value = await f.apply(undefined, \
		 JSON.parse({ARGS})); }}\ncatch (e) {{\n\tif (e !== null && typeof e === 'object' && \
		 'message' in e)\n\t\treturn 'e' + (e.name || 'Error') + ': ' + e.message + '\\n' + \
		 (e.stack || '');\n\treturn 'eUncaught ' + String(e);\n}}\nif (value === undefined) return \
		 'u';\nlet text;\ntry {{ text = JSON.stringify(value); }} catch (e) {{ return 'n' + \
		 String(e && e.message || e); }}\nreturn text === undefined ? 'na ' + typeof value + ' is \
		 not JSON' : 'v' + text;"
	)
}

/// The answer an [`eval_body`]'s tagged text stands for.
#[cfg(feature = "webview-drive")]
pub fn tagged(text: &str) -> Result<WebAnswer, String> {
	let (tag, rest) = text.split_at(text.chars().next().map_or_default(char::len_utf8));
	match tag {
		"u" => Ok(WebAnswer::Value(None)),
		"v" => Ok(WebAnswer::Value(Some(rest.to_owned()))),
		"n" => {
			tracing::debug!("an eval result is not JSON");
			Err(format!("eval: the result is not JSON: {rest}"))
		},
		"e" => {
			tracing::debug!("an eval threw");
			Err(rest.to_owned())
		},
		_ => {
			tracing::warn!(len = text.len(), "an eval returned an unexpected tagged result");
			Err(format!("eval: unexpected result {text:?}"))
		},
	}
}

/// A path in `dir` for a file suggested as `name` that no file has yet:
/// `name`, then `name (1)`, `name (2)`, … before its extension.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
	let name = Path::new(name)
		.file_name()
		.map_or_else(|| String::from("download"), |n| n.to_string_lossy().into_owned());
	let path = dir.join(&name);
	if !path.exists() {
		return path;
	}
	let (stem, extension) = match name.rsplit_once('.') {
		Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
		_ => (name.as_str(), String::new()),
	};
	(1..u32::MAX)
		.map(|n| dir.join(format!("{stem} ({n}){extension}")))
		.find(|p| !p.exists())
		.unwrap_or(path)
}

/// The host of address `uri` (lowercase, without user info, port or IPv6
/// brackets), if it has one.
#[cfg_attr(target_os = "macos", allow(dead_code, reason = "`NSURL` gives macOS its hosts"))]
pub fn host_of(uri: &str) -> Option<String> {
	let rest = uri.split_once("://")?.1;
	let authority = rest.split(['/', '?', '#']).next()?;
	let authority = authority
		.rsplit_once('@')
		.map_or(authority, |(_, host)| host);
	let host = if let Some(v6) = authority.strip_prefix('[') {
		v6.split(']').next()?
	} else {
		authority.split(':').next()?
	};
	(!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Whether navigations may go to `host` under the allowed `hosts`: exact
/// names, and `*.name` for a name and its subdomains (case-insensitive).
pub fn host_allowed(host: &str, hosts: &[String]) -> bool {
	let host = host.trim_end_matches('.').to_ascii_lowercase();
	hosts.iter().any(|allowed| {
		let allowed = allowed.to_ascii_lowercase();
		match allowed.strip_prefix("*.") {
			Some(domain) => {
				host == domain
					|| host
						.strip_suffix(domain)
						.is_some_and(|sub| sub.ends_with('.'))
			},
			None => host == allowed,
		}
	})
}

/// The content rule list (`WebKit` content blocker JSON) blocking loads
/// from hosts other than `hosts`: every load with a host is blocked, then
/// allowed hosts' loads are exempted.
#[cfg_attr(windows, allow(dead_code, reason = "WebView2 has no content rule lists"))]
pub fn allow_rules(hosts: &[String]) -> String {
	let mut rules =
		vec![String::from(r#"{"trigger":{"url-filter":"^[^:]+://[^/]"},"action":{"type":"block"}}"#)];
	for host in hosts {
		let host = host.to_ascii_lowercase();
		let (sub, name) = host
			.strip_prefix("*.")
			.map_or((false, host.as_str()), |name| (true, name));
		let escaped: String = name
			.chars()
			.flat_map(|c| {
				let special = ".*+?^$()[]{}|\\/".contains(c);
				[special.then_some('\\'), Some(c)].into_iter().flatten()
			})
			.collect();
		let filter = if sub {
			format!("^[^:]+://([^/:]+\\.)?{escaped}[:/]")
		} else {
			format!("^[^:]+://{escaped}[:/]")
		};
		let filter = filter.replace('\\', "\\\\").replace('"', "\\\"");
		rules.push(format!(
			r#"{{"trigger":{{"url-filter":"{filter}"}},"action":{{"type":"ignore-previous-rules"}}}}"#
		));
	}
	format!("[{}]", rules.join(","))
}

/// FNV-1a of `text`: a short stable name for a rule list.
#[cfg_attr(windows, allow(dead_code, reason = "WebView2 has no content rule lists"))]
pub fn fnv(text: &str) -> u64 {
	aiden_hash::fnv1a_64(text.as_bytes())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn allowed_hosts_match_exactly_or_by_domain() {
		let hosts = [String::from("example.com"), String::from("*.test.dev")];
		assert!(host_allowed("example.com", &hosts));
		assert!(host_allowed("EXAMPLE.com.", &hosts));
		assert!(!host_allowed("www.example.com", &hosts), "exact names allow no subdomains");
		assert!(host_allowed("test.dev", &hosts));
		assert!(host_allowed("a.b.test.dev", &hosts));
		assert!(!host_allowed("attest.dev", &hosts), "a domain is matched at a dot");
	}

	#[test]
	fn hosts_come_without_user_port_or_brackets() {
		assert_eq!(host_of("https://user:pw@Example.COM:8443/a?b#c").as_deref(), Some("example.com"));
		assert_eq!(host_of("http://[::1]:80/").as_deref(), Some("::1"));
		assert_eq!(host_of("about:blank"), None, "no authority");
		assert_eq!(host_of("file:///C:/a.pdf"), None, "an empty host");
	}

	#[cfg(feature = "webview-drive")]
	#[test]
	fn eval_results_decode_by_tag() {
		assert_eq!(tagged("u"), Ok(WebAnswer::Value(None)));
		assert_eq!(tagged("v[1,2]"), Ok(WebAnswer::Value(Some(String::from("[1,2]")))));
		assert_eq!(tagged("eTypeError: x\nf@"), Err(String::from("TypeError: x\nf@")));
		assert!(tagged("nBigInt").is_err_and(|e| e.contains("not JSON")));
	}

	#[test]
	fn downloads_never_replace_files() {
		let dir = std::env::temp_dir().join(format!("aiden-unique-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("temp dir");
		assert_eq!(unique_path(&dir, "../a.txt"), dir.join("a.txt"), "only the file name counts");
		std::fs::write(dir.join("a.txt"), "").expect("write");
		assert_eq!(unique_path(&dir, "a.txt"), dir.join("a (1).txt"));
		std::fs::write(dir.join("a (1).txt"), "").expect("write");
		assert_eq!(unique_path(&dir, "a.txt"), dir.join("a (2).txt"));
		std::fs::remove_dir_all(&dir).expect("clean up");
	}
}
