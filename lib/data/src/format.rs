//! Which syntax a file is written in ([`Format`]), from its name.

use std::path::Path;

use aiden_filetype::{Class, FileType};

/// A structured data syntax.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
	/// JSON (RFC 8259). The parser also reads comments and trailing commas,
	/// but edits never write them.
	Json,
	/// JSON with comments and trailing commas (`tsconfig.json`, `bun.lock`,
	/// VS Code settings).
	Jsonc,
	/// JSON5: comments, trailing commas, unquoted keys, single quotes, hex,
	/// `Infinity` and `NaN`.
	Json5,
	/// JSON Lines / NDJSON: one JSON value per line; the root lists them.
	Jsonl,
	/// TOML 1.0.
	Toml,
	/// YAML 1.2; several documents make the root a list
	/// ([`crate::Tree::stream`]).
	Yaml,
	/// INI and its relatives (`.cfg`, `.editorconfig`, `.gitconfig`,
	/// `.npmrc`, `.desktop`): sections of `key = value` lines.
	Ini,
	/// Java `.properties`: `key = value`, `key: value` or `key value` lines.
	Properties,
	/// dotenv (`.env`): `KEY=value` lines, `export` allowed.
	Env,
	/// BSON (MongoDB's binary JSON).
	Bson,
	/// `MessagePack`.
	MsgPack,
	/// CBOR (RFC 8949).
	Cbor,
}

impl Format {
	/// The structured data syntax of a [`FileType`] (`None` when it is not
	/// structured data this crate reads).
	pub const fn from_file_type(file_type: FileType) -> Option<Self> {
		if !matches!(file_type.class(), Class::Data | Class::Config) {
			return None;
		}
		Some(match file_type.syntax() {
			FileType::Json => Self::Json,
			FileType::Jsonc => Self::Jsonc,
			FileType::Json5 => Self::Json5,
			FileType::Jsonl => Self::Jsonl,
			FileType::Toml => Self::Toml,
			FileType::Yaml => Self::Yaml,
			FileType::Ini => Self::Ini,
			FileType::Properties => Self::Properties,
			FileType::Dotenv => Self::Env,
			FileType::Bson => Self::Bson,
			FileType::MsgPack => Self::MsgPack,
			FileType::Cbor => Self::Cbor,
			_ => return None,
		})
	}

	/// The format a file's name says (`None`: not structured data this crate
	/// reads).
	pub fn from_path(path: &Path) -> Option<Self> {
		FileType::from_path(path).and_then(Self::from_file_type)
	}

	/// Whether files of this format are binary (decoded read-only).
	pub const fn is_binary(self) -> bool {
		matches!(self, Self::Bson | Self::MsgPack | Self::Cbor)
	}

	/// The format's name (the file view's chip, messages).
	pub const fn name(self) -> &'static str {
		match self {
			Self::Json => "JSON",
			Self::Jsonc => "JSONC",
			Self::Json5 => "JSON5",
			Self::Jsonl => "JSON Lines",
			Self::Toml => "TOML",
			Self::Yaml => "YAML",
			Self::Ini => "INI",
			Self::Properties => "Properties",
			Self::Env => ".env",
			Self::Bson => "BSON",
			Self::MsgPack => "MessagePack",
			Self::Cbor => "CBOR",
		}
	}

	/// The marker new comments are written with (`None`: the format has no
	/// comments, so comment edits are unsupported).
	pub const fn comment(self) -> Option<&'static str> {
		match self {
			Self::Jsonc | Self::Json5 => Some("//"),
			Self::Toml | Self::Yaml | Self::Properties | Self::Env => Some("#"),
			Self::Ini => Some(";"),
			Self::Json | Self::Jsonl | Self::Bson | Self::MsgPack | Self::Cbor => None,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_and_extensions() {
		for (name, format) in [
			("a/package.json", Some(Format::Json)),
			("tsconfig.build.json", Some(Format::Jsonc)),
			("bun.lock", Some(Format::Jsonc)),
			("Cargo.lock", Some(Format::Toml)),
			("yarn.lock", None),
			("x.JSONL", Some(Format::Jsonl)),
			(".env.local", Some(Format::Env)),
			(".editorconfig", Some(Format::Ini)),
			("settings.yml", Some(Format::Yaml)),
			("data.msgpack", Some(Format::MsgPack)),
			("notes.txt", None),
		] {
			assert_eq!(Format::from_path(Path::new(name)), format, "{name}");
		}
	}
}
