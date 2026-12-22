//! `aiden.base64.encode(bytes, {url}?)` / `aiden.base64.decode(text)`: binary
//! data as text for HTTP APIs, tokens and files.
//!
//! Encoding uses the standard alphabet with padding, or the URL-safe one
//! without padding. Decoding takes either alphabet (not both in one text),
//! with or without padding, and ignores ASCII whitespace, so wrapped MIME
//! bodies and JWT segments decode as they arrive.

use mlua::{Lua, LuaString, Table};
use aiden_encoding::base64::{
	DecodeError, Engine as _, STANDARD, URL_SAFE_NO_PAD, decode_forgiving,
};

/// Installs `aiden.base64`.
pub(super) fn install(lua: &Lua, aiden: &Table) -> mlua::Result<()> {
	let base64 = lua.create_table()?;
	base64.set(
		"encode",
		lua.create_function(|_, (bytes, opts): (LuaString, Option<Table>)| {
			let url = match &opts {
				Some(opts) => opts.get::<Option<bool>>("url")?.unwrap_or(false),
				None => false,
			};
			let bytes = bytes.as_bytes();
			Ok(if url {
				URL_SAFE_NO_PAD.encode(&*bytes)
			} else {
				STANDARD.encode(&*bytes)
			})
		})?,
	)?;
	base64.set(
		"decode",
		lua.create_function(|lua, text: LuaString| {
			let bytes = decode(&text.as_bytes()).map_err(|reason| {
				mlua::Error::runtime(aiden_i18n::tr!("base64.decode", reason = reason))
			})?;
			lua.create_string(bytes)
		})?,
	)?;
	aiden.set("base64", base64)
}

/// The bytes `text` encodes ([`decode_forgiving`]).
///
/// # Errors
/// Why `text` is not base64.
fn decode(text: &[u8]) -> Result<Vec<u8>, String> {
	decode_forgiving(text).map_err(|error| match error {
		DecodeError::InvalidByte(_, b'=') | DecodeError::InvalidPadding => {
			String::from("misplaced padding")
		},
		DecodeError::InvalidByte(_, b) if b.is_ascii_graphic() => {
			format!("invalid character `{}`", char::from(b))
		},
		DecodeError::InvalidByte(_, b) => format!("invalid byte 0x{b:02x}"),
		DecodeError::InvalidLength(_) => String::from("truncated input"),
		DecodeError::InvalidLastSymbol { .. } => String::from("nonzero trailing bits"),
	})
}

#[cfg(test)]
mod tests {
	use mlua::{Lua, Table};

	/// A bare Lua state with just `aiden.base64`.
	fn lua() -> Lua {
		let lua = Lua::new();
		let aiden = lua.create_table().unwrap();
		super::install(&lua, &aiden).unwrap();
		lua.globals().set("aiden", aiden).unwrap();
		lua
	}

	#[test]
	fn round_trips_bytes_in_both_alphabets() {
		let lua = lua();
		let out: Table = lua
			.load(
				r#"
				local bytes = "\0\255\250hi?>"
				local std = aiden.base64.encode(bytes)
				local url = aiden.base64.encode(bytes, {url = true})
				return {std, url, aiden.base64.decode(std) == bytes, aiden.base64.decode(url) == bytes,
					aiden.base64.encode(""), aiden.base64.decode("")}
			"#,
			)
			.eval()
			.unwrap();
		assert_eq!(out.get::<String>(1).unwrap(), "AP/6aGk/Pg==");
		assert_eq!(out.get::<String>(2).unwrap(), "AP_6aGk_Pg");
		assert!(out.get::<bool>(3).unwrap());
		assert!(out.get::<bool>(4).unwrap());
		assert_eq!(out.get::<String>(5).unwrap(), "");
		assert_eq!(out.get::<String>(6).unwrap(), "");
	}

	#[test]
	fn decoding_takes_optional_padding_and_skips_whitespace() {
		let lua = lua();
		let bytes: &[u8] = b"\0\xff\xfahi?>";
		for (text, expected) in [
			("aGk=", &b"hi"[..]),
			("aGk", b"hi"),
			("aG\r\n k=\t", b"hi"),
			("AP_6aGk_Pg==", bytes),
			(" AP/6\naGk/Pg ", bytes),
		] {
			let decoded: mlua::LuaString = lua
				.load("return aiden.base64.decode(...)")
				.call(text)
				.unwrap();
			assert_eq!(&*decoded.as_bytes(), expected, "{text:?}");
		}
	}

	#[test]
	fn invalid_input_raises_with_the_reason() {
		let lua = lua();
		for (text, reason) in [
			("aGk!", "invalid character `!`"),
			("a", "truncated input"),
			("a=Gk", "misplaced padding"),
			("AP/6aGk_Pg", "invalid character `/`"),
			("aGl=", "nonzero trailing bits"),
		] {
			let error = lua
				.load("return aiden.base64.decode(...)")
				.call::<mlua::LuaString>(text)
				.unwrap_err()
				.to_string();
			assert!(error.contains(&format!("aiden.base64.decode: {reason}")), "{text:?}: {error}");
		}
	}
}
