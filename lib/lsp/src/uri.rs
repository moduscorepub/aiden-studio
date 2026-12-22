//! `file://` URI ↔ filesystem path conversions compliant with RFC 8089 and LSP.

use std::path::{Path, PathBuf};

use crate::LspError;

/// Converts an absolute filesystem path into a `file://` URI string.
#[must_use]
pub fn path_to_uri(path: &Path) -> String {
	let raw = path.to_string_lossy();
	let normalized = raw.replace('\\', "/");
	let mut out = String::with_capacity(normalized.len() + 16);
	out.push_str("file://");
	if !normalized.starts_with('/') {
		// Windows drive letter path like `C:/foo` → `file:///C:/foo`.
		out.push('/');
	}
	for byte in normalized.bytes() {
		let keep = matches!(
			byte,
			b'A'..=b'Z'
				| b'a'..=b'z'
				| b'0'..=b'9'
				| b'-'
				| b'.'
				| b'_'
				| b'~'
				| b'/'
				| b':'
		);
		if keep {
			out.push(byte as char);
		} else {
			use std::fmt::Write as _;
			let _ = write!(out, "%{byte:02X}");
		}
	}
	out
}

/// Converts a `file://` URI back into a filesystem [`PathBuf`].
pub fn uri_to_path(uri: &str) -> Result<PathBuf, LspError> {
	let rest = uri
		.strip_prefix("file://")
		.ok_or_else(|| LspError::InvalidUri(uri.to_owned()))?;
	// Strip optional `localhost` authority.
	let path_part = if let Some(after) = rest.strip_prefix("localhost/") {
		format!("/{after}")
	} else {
		rest.to_owned()
	};
	let decoded = percent_decode(&path_part)?;
	// On Windows, `file:///C:/foo` decodes to `/C:/foo`; strip leading slash
	// before a drive letter.
	let bytes = decoded.as_bytes();
	if cfg!(windows)
		&& bytes.len() >= 3
		&& bytes[0] == b'/'
		&& bytes[1].is_ascii_alphabetic()
		&& bytes[2] == b':'
	{
		Ok(PathBuf::from(&decoded[1..]))
	} else {
		Ok(PathBuf::from(decoded))
	}
}

/// Percent-decodes a UTF-8 URI path component.
fn percent_decode(input: &str) -> Result<String, LspError> {
	let bytes = input.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'%' && i + 2 < bytes.len() {
			let hi = hex_val(bytes[i + 1]);
			let lo = hex_val(bytes[i + 2]);
			if let (Some(h), Some(l)) = (hi, lo) {
				out.push((h << 4) | l);
				i += 3;
				continue;
			}
		}
		out.push(bytes[i]);
		i += 1;
	}
	String::from_utf8(out).map_err(|_| LspError::InvalidUri(input.to_owned()))
}

const fn hex_val(b: u8) -> Option<u8> {
	match b {
		b'0'..=b'9' => Some(b - b'0'),
		b'a'..=b'f' => Some(b - b'a' + 10),
		b'A'..=b'F' => Some(b - b'A' + 10),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn unix_path_roundtrip_with_spaces_and_unicode() {
		let path = Path::new("/tmp/my project/café/main.rs");
		let uri = path_to_uri(path);
		assert!(uri.starts_with("file:///tmp/my%20project/"));
		assert_eq!(uri_to_path(&uri).unwrap(), path);
	}

	#[test]
	fn localhost_authority_is_accepted() {
		let p = uri_to_path("file://localhost/usr/local/src/lib.rs").unwrap();
		assert_eq!(p, Path::new("/usr/local/src/lib.rs"));
	}

	#[test]
	fn non_file_uri_errors() {
		assert!(uri_to_path("https://example.com/a.rs").is_err());
	}
}
