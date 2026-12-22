//! Core PDF object model (ISO 32000-1 §7.3).

use std::sync::Arc;

use aiden_hash::HashMap;
use aiden_math::{Affine2, Rect};

/// An indirect object reference `num gen R`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjRef {
	/// Positive object number.
	pub num:        u32,
	/// Non-negative generation number.
	pub generation: u16,
}

impl ObjRef {
	/// Creates a new indirect reference.
	pub const fn new(num: u32, generation: u16) -> Self {
		Self { num, generation }
	}
}

/// A PDF dictionary mapping name keys to objects.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict {
	entries: HashMap<Arc<str>, Object>,
}

impl Dict {
	/// Creates an empty dictionary.
	pub fn new() -> Self {
		Self { entries: HashMap::default() }
	}

	/// Creates a dictionary with pre-allocated capacity.
	pub fn with_capacity(cap: usize) -> Self {
		Self { entries: HashMap::with_capacity_and_hasher(cap, Default::default()) }
	}

	/// Inserts or replaces an entry.
	pub fn insert(&mut self, key: impl Into<Arc<str>>, value: Object) {
		self.entries.insert(key.into(), value);
	}

	/// Looks up an entry by name.
	pub fn get(&self, key: &str) -> Option<&Object> {
		self.entries.get(key)
	}

	/// Returns true if the dictionary contains `key`.
	pub fn contains_key(&self, key: &str) -> bool {
		self.entries.contains_key(key)
	}

	/// Number of entries in the dictionary.
	pub fn len(&self) -> usize {
		self.entries.len()
	}

	/// Whether the dictionary has no entries.
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// Iterates over all key-value pairs.
	pub fn iter(&self) -> impl Iterator<Item = (&str, &Object)> {
		self.entries.iter().map(|(k, v)| (k.as_ref(), v))
	}

	/// Returns an entry as a boolean.
	pub fn get_bool(&self, key: &str) -> Option<bool> {
		self.get(key)?.as_bool()
	}

	/// Returns an entry as an integer.
	pub fn get_i64(&self, key: &str) -> Option<i64> {
		self.get(key)?.as_i64()
	}

	/// Returns an entry as an `f64` (coercing integers).
	pub fn get_f64(&self, key: &str) -> Option<f64> {
		self.get(key)?.as_f64()
	}

	/// Returns an entry as an `f32` (coercing integers).
	pub fn get_f32(&self, key: &str) -> Option<f32> {
		self.get(key)?.as_f32()
	}

	/// Returns an entry as a PDF Name string.
	pub fn get_name(&self, key: &str) -> Option<&str> {
		self.get(key)?.as_name()
	}

	/// Returns an entry as raw string bytes.
	pub fn get_bytes(&self, key: &str) -> Option<&[u8]> {
		self.get(key)?.as_bytes()
	}

	/// Returns an entry decoded as a PDF text string (UTF-16BE / UTF-8 /
	/// `PDFDocEncoding`).
	pub fn get_text_string(&self, key: &str) -> Option<String> {
		self.get(key)?.as_bytes().map(decode_pdf_string)
	}

	/// Returns an entry as an object slice.
	pub fn get_array(&self, key: &str) -> Option<&[Object]> {
		self.get(key)?.as_array()
	}

	/// Returns an entry as a dictionary.
	pub fn get_dict(&self, key: &str) -> Option<&Self> {
		self.get(key)?.as_dict()
	}

	/// Returns an entry as an indirect reference.
	pub fn get_ref(&self, key: &str) -> Option<ObjRef> {
		self.get(key)?.as_ref()
	}

	/// Parses a 4-number PDF rectangle `[llx lly urx ury]` into a normalized
	/// `Rect`.
	pub fn get_rect(&self, key: &str) -> Option<Rect> {
		object_to_rect(self.get(key)?)
	}

	/// Parses a 6-number PDF transformation matrix `[a b c d e f]` into an
	/// `Affine2`.
	pub fn get_matrix(&self, key: &str) -> Option<Affine2> {
		object_to_matrix(self.get(key)?)
	}
}

/// A PDF stream object: metadata dictionary plus raw (possibly
/// compressed/encrypted) bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
	/// Stream dictionary (`/Length`, `/Filter`, `/DecodeParms`, etc.).
	pub dict:   Dict,
	/// Backing byte buffer (shared with the document source or owned if
	/// decoded/embedded).
	pub data:   Arc<[u8]>,
	/// Byte start offset within `data`.
	pub offset: usize,
	/// Byte length within `data`.
	pub len:    usize,
}

impl Stream {
	/// Creates a stream over a sub-slice of a shared buffer.
	pub fn slice(dict: Dict, data: Arc<[u8]>, offset: usize, len: usize) -> Self {
		let clamped_offset = offset.min(data.len());
		let clamped_len = len.min(data.len().saturating_sub(clamped_offset));
		Self { dict, data, offset: clamped_offset, len: clamped_len }
	}

	/// Creates a stream from owned bytes.
	pub fn from_bytes(dict: Dict, bytes: Vec<u8>) -> Self {
		let len = bytes.len();
		Self { dict, data: Arc::from(bytes), offset: 0, len }
	}

	/// Returns the raw stream bytes as a slice.
	pub fn raw_bytes(&self) -> &[u8] {
		&self.data[self.offset..self.offset + self.len]
	}
}

/// A PDF primitive or composite object.
#[derive(Clone, Debug, PartialEq)]
pub enum Object {
	/// The `null` object.
	Null,
	/// `true` or `false`.
	Bool(bool),
	/// Signed integer.
	Int(i64),
	/// Real number.
	Real(f64),
	/// Name object (without leading `/`).
	Name(Arc<str>),
	/// Literal or hexadecimal byte string.
	String(Vec<u8>),
	/// Ordered array of objects.
	Array(Vec<Self>),
	/// Key-value dictionary.
	Dict(Dict),
	/// Stream (dictionary + raw bytes).
	Stream(Stream),
	/// Indirect object reference `num gen R`.
	Reference(ObjRef),
}

impl Object {
	/// Returns `true` if the object is `Null`.
	pub const fn is_null(&self) -> bool {
		matches!(self, Self::Null)
	}

	/// Extracts a boolean value.
	pub const fn as_bool(&self) -> Option<bool> {
		match self {
			Self::Bool(b) => Some(*b),
			_ => None,
		}
	}

	/// Extracts an integer value (truncating a real if needed only when exact?
	/// No: exact Int).
	pub const fn as_i64(&self) -> Option<i64> {
		match self {
			Self::Int(i) => Some(*i),
			_ => None,
		}
	}

	/// Extracts a numeric value as `f64`.
	pub const fn as_f64(&self) -> Option<f64> {
		match self {
			Self::Int(i) => Some(*i as f64),
			Self::Real(r) => Some(*r),
			_ => None,
		}
	}

	/// Extracts a numeric value as `f32`.
	pub const fn as_f32(&self) -> Option<f32> {
		match self {
			Self::Int(i) => Some(*i as f32),
			Self::Real(r) => Some(*r as f32),
			_ => None,
		}
	}

	/// Extracts a PDF Name string.
	pub fn as_name(&self) -> Option<&str> {
		match self {
			Self::Name(n) => Some(n.as_ref()),
			_ => None,
		}
	}

	/// Extracts raw string bytes.
	pub const fn as_bytes(&self) -> Option<&[u8]> {
		match self {
			Self::String(s) => Some(s.as_slice()),
			_ => None,
		}
	}

	/// Extracts an array slice.
	pub const fn as_array(&self) -> Option<&[Self]> {
		match self {
			Self::Array(a) => Some(a.as_slice()),
			_ => None,
		}
	}

	/// Extracts a dictionary (either a plain `Dict` or a `Stream`'s dictionary).
	pub const fn as_dict(&self) -> Option<&Dict> {
		match self {
			Self::Dict(d) => Some(d),
			Self::Stream(s) => Some(&s.dict),
			_ => None,
		}
	}

	/// Extracts a stream.
	pub const fn as_stream(&self) -> Option<&Stream> {
		match self {
			Self::Stream(s) => Some(s),
			_ => None,
		}
	}

	/// Extracts an indirect object reference.
	pub const fn as_ref(&self) -> Option<ObjRef> {
		match self {
			Self::Reference(r) => Some(*r),
			_ => None,
		}
	}
}

/// Converts a 4-element PDF numeric array `[x0 y0 x1 y1]` into a normalized
/// `Rect`.
pub fn object_to_rect(obj: &Object) -> Option<Rect> {
	let arr = obj.as_array()?;
	if arr.len() < 4 {
		return None;
	}
	let x0 = arr[0].as_f32()?;
	let y0 = arr[1].as_f32()?;
	let x1 = arr[2].as_f32()?;
	let y1 = arr[3].as_f32()?;
	let min_x = x0.min(x1);
	let min_y = y0.min(y1);
	let max_x = x0.max(x1);
	let max_y = y0.max(y1);
	Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
}

/// Converts a 6-element PDF matrix array `[a b c d e f]` into a
/// `aiden_math::Affine2`.
///
/// PDF row-vector convention `[x y 1] * [[a b 0],[c d 0],[e f 1]]` maps to
/// column-vector `x' = a*x + c*y + e`, `y' = b*x + d*y + f`, which matches
/// `Affine2::from_cols_array(&[a, b, c, d, e, f])`.
pub fn object_to_matrix(obj: &Object) -> Option<Affine2> {
	let arr = obj.as_array()?;
	if arr.len() < 6 {
		return None;
	}
	let a = arr[0].as_f32()?;
	let b = arr[1].as_f32()?;
	let c = arr[2].as_f32()?;
	let d = arr[3].as_f32()?;
	let e = arr[4].as_f32()?;
	let f = arr[5].as_f32()?;
	Some(Affine2::from_cols_array(&[a, b, c, d, e, f]))
}

/// Decodes a PDF text string (ISO 32000-1 §7.9.2.2) into Rust UTF-8.
///
/// Handles UTF-16BE (`FE FF`), UTF-16LE (`FF FE`), UTF-8 (`EF BB BF`), and
/// `PDFDocEncoding`.
pub fn decode_pdf_string(bytes: &[u8]) -> String {
	if bytes.len() >= 2 && bytes[0] == 0xfe && bytes[1] == 0xff {
		let units: Vec<u16> = bytes[2..]
			.as_chunks::<2>()
			.0
			.iter()
			.map(|c| u16::from_be_bytes([c[0], c[1]]))
			.collect();
		return String::from_utf16_lossy(&units);
	}
	if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
		let units: Vec<u16> = bytes[2..]
			.as_chunks::<2>()
			.0
			.iter()
			.map(|c| u16::from_le_bytes([c[0], c[1]]))
			.collect();
		return String::from_utf16_lossy(&units);
	}
	if bytes.len() >= 3 && bytes[0] == 0xef && bytes[1] == 0xbb && bytes[2] == 0xbf {
		return String::from_utf8_lossy(&bytes[3..]).into_owned();
	}
	bytes.iter().map(|&b| pdf_doc_encoding_char(b)).collect()
}

/// Maps a single `PDFDocEncoding` byte (ISO 32000-1 Annex D.2) to Unicode.
pub const fn pdf_doc_encoding_char(b: u8) -> char {
	match b {
		0x18 => '\u{02D8}', // breve
		0x19 => '\u{02C7}', // caron
		0x1a => '\u{02C6}', // circumflex
		0x1b => '\u{02D9}', // dotaccent
		0x1c => '\u{02DD}', // hungarumlaut
		0x1d => '\u{02DB}', // ogonek
		0x1e => '\u{02DA}', // ring
		0x1f => '\u{02DC}', // tilde
		0x80 => '\u{2022}', // bullet
		0x81 => '\u{2020}', // dagger
		0x82 => '\u{2021}', // daggerdbl
		0x83 => '\u{2026}', // ellipsis
		0x84 => '\u{2014}', // emdash
		0x85 => '\u{2013}', // endash
		0x86 => '\u{0192}', // florin
		0x87 => '\u{2044}', // fraction
		0x88 => '\u{2039}', // guilsinglleft
		0x89 => '\u{203A}', // guilsinglright
		0x8a => '\u{2212}', // minus
		0x8b => '\u{2030}', // perthousand
		0x8c => '\u{201E}', // quotedblbase
		0x8d => '\u{201C}', // quotedblleft
		0x8e => '\u{201D}', // quotedblright
		0x8f => '\u{2018}', // quoteleft
		0x90 => '\u{2019}', // quoteright
		0x91 => '\u{201A}', // quotesinglbase
		0x92 => '\u{2122}', // trademark
		0x93 => '\u{FB01}', // fi
		0x94 => '\u{FB02}', // fl
		0x95 => '\u{0141}', // Lslash
		0x96 => '\u{0152}', // OE
		0x97 => '\u{0160}', // Scaron
		0x98 => '\u{0178}', // Ydieresis
		0x99 => '\u{017D}', // Zcaron
		0x9a => '\u{0131}', // dotlessi
		0x9b => '\u{0142}', // lslash
		0x9c => '\u{0153}', // oe
		0x9d => '\u{0161}', // scaron
		0x9e => '\u{017E}', // zcaron
		0xa0 => '\u{20AC}', // Euro
		_ => b as char,
	}
}
