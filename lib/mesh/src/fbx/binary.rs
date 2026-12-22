//! Binary FBX: the `Kaydara FBX Binary` header (with its byte order: big
//! endian files exist, from old PowerPC and console exporters), then node
//! records (32-bit offsets before version 7500, 64-bit from it) holding typed
//! properties and nested records closed by a null record. The footer after
//! the top-level null record is ignored.

use super::tree::{Array, Tree, Value};
use crate::Error;

/// The file signature.
pub const MAGIC: &[u8] = b"Kaydara FBX Binary  \0";
/// Signature, `0x1a`, the byte order (0 little, 1 big endian) and the
/// version.
const HEADER: usize = 27;
/// Deepest record nesting read (real files nest a dozen deep).
const MAX_DEPTH: u32 = 64;

/// What [`read`] produced.
pub struct Read<'a> {
	/// The nodes.
	pub tree:      Tree<'a>,
	/// The file ends inside a record.
	pub truncated: bool,
	/// Properties of unknown type skipped.
	pub skipped:   usize,
}

/// Reads the node records of a binary FBX file (starting with [`MAGIC`]).
pub fn read(bytes: &[u8]) -> Result<Read<'_>, Error> {
	let header = bytes.get(..HEADER).ok_or(Error::Truncated)?;
	let big = header[22] != 0;
	let version = word(&header[23..27], big);
	tracing::debug!(version, big, "fbx binary");
	let mut reader = Reader {
		bytes,
		big,
		wide: version >= 7500,
		tree: Tree::default(),
		truncated: false,
		skipped: 0,
	};
	reader.list(HEADER, bytes.len(), 0, 0)?;
	Ok(Read { tree: reader.tree, truncated: reader.truncated, skipped: reader.skipped })
}

/// Reading state.
struct Reader<'a> {
	/// The file.
	bytes:     &'a [u8],
	/// Big endian numbers.
	big:       bool,
	/// 64-bit record headers (version 7500 and later).
	wide:      bool,
	/// The nodes read so far.
	tree:      Tree<'a>,
	/// A record runs past the end of the file.
	truncated: bool,
	/// Unknown properties skipped.
	skipped:   usize,
}

impl<'a> Reader<'a> {
	/// Reads the records in `pos..end` as children of `parent`, up to a null
	/// record.
	fn list(&mut self, mut pos: usize, end: usize, parent: u32, depth: u32) -> Result<(), Error> {
		if depth > MAX_DEPTH {
			return Err(Error::Malformed(
				aiden_i18n::tr!("error.fbx_nodes_nest_too_deeply").into_owned(),
			));
		}
		let bytes: &'a [u8] = self.bytes;
		let (size, head) = if self.wide { (8, 25) } else { (4, 13) };
		while pos < end {
			let Some(h) = bytes.get(pos..pos + head).filter(|_| pos + head <= end) else {
				self.truncated = true;
				return Ok(());
			};
			let field = |i: usize| -> u64 {
				let b = &h[i * size..(i + 1) * size];
				if size == 8 {
					long(b, self.big)
				} else {
					u64::from(word(b, self.big))
				}
			};
			let (end_offset, count, length) = (field(0), field(1), field(2));
			let name_len = usize::from(h[head - 1]);
			if end_offset == 0 {
				// The null record closing the list.
				return Ok(());
			}
			let record_end = usize::try_from(end_offset).unwrap_or(usize::MAX);
			let body = pos + head;
			if record_end < body + name_len {
				return Err(Error::Malformed(aiden_i18n::tr!(
					"error.fbx_record_at_ends_before_its_name",
					pos = pos.to_string()
				)));
			}
			let cut = record_end > end;
			let record_end = record_end.min(end);
			let Some(name) = bytes.get(body..(body + name_len).min(record_end)) else {
				self.truncated = true;
				return Ok(());
			};
			if name.len() < name_len {
				self.truncated = true;
				return Ok(());
			}
			let node = self.tree.open(parent, name);
			let props = body + name_len;
			let props_end = props
				.saturating_add(usize::try_from(length).unwrap_or(usize::MAX))
				.min(record_end);
			self.properties(props, props_end, count);
			if props_end < record_end {
				self.list(props_end, record_end, node, depth + 1)?;
			}
			if cut {
				self.truncated = true;
				return Ok(());
			}
			pos = record_end;
		}
		Ok(())
	}

	/// Reads up to `count` properties in `pos..end` into the node opened
	/// last.
	fn properties(&mut self, mut pos: usize, end: usize, count: u64) {
		let all: &'a [u8] = self.bytes;
		let bytes: &'a [u8] = all.get(..end).unwrap_or(all);
		let big = self.big;
		for _ in 0..count {
			let Some(&code) = bytes.get(pos) else {
				return;
			};
			pos += 1;
			let take = move |pos: &mut usize, n: usize| -> Option<&'a [u8]> {
				let at = *pos;
				let slice = bytes.get(at..at.checked_add(n)?)?;
				*pos = at + n;
				Some(slice)
			};
			let value = match code {
				b'Y' => take(&mut pos, 2).map(|b| {
					let b = [b[0], b[1]];
					Value::Int(
						if big {
							i16::from_be_bytes(b)
						} else {
							i16::from_le_bytes(b)
						}
						.into(),
					)
				}),
				// `Z`: an unsigned byte (Maya's `UByte` properties).
				b'C' | b'B' | b'Z' => take(&mut pos, 1).map(|b| Value::Int(b[0].into())),
				b'I' => take(&mut pos, 4).map(|b| Value::Int((word(b, big) as i32).into())),
				b'F' => take(&mut pos, 4).map(|b| Value::Float(f32::from_bits(word(b, big)).into())),
				b'D' => take(&mut pos, 8).map(|b| Value::Float(f64::from_bits(long(b, big)))),
				b'L' => take(&mut pos, 8).map(|b| Value::Int(long(b, big) as i64)),
				b'S' | b'R' => take(&mut pos, 4).and_then(|b| {
					let n = word(b, big) as usize;
					let data = take(&mut pos, n)?;
					Some(if code == b'S' {
						Value::Str(data)
					} else {
						Value::Raw(data)
					})
				}),
				b'f' | b'd' | b'l' | b'i' | b'b' | b'c' => take(&mut pos, 12).and_then(|b| {
					let count = word(&b[0..4], big) as usize;
					let encoding = word(&b[4..8], big);
					let n = word(&b[8..12], big) as usize;
					let data = take(&mut pos, n)?;
					Some(Value::Array(match encoding {
						0 | 1 => Array::Binary { kind: code, count, zlib: encoding == 1, big, data },
						_ => Array::Unreadable,
					}))
				}),
				_ => {
					// The list length is known: the rest of it is skipped.
					self.skipped += 1;
					return;
				},
			};
			let Some(value) = value else {
				self.truncated = true;
				return;
			};
			self.tree.push(value);
		}
	}
}

/// The `u32` in the first four bytes of `b`.
const fn word(b: &[u8], big: bool) -> u32 {
	let b = [b[0], b[1], b[2], b[3]];
	if big {
		u32::from_be_bytes(b)
	} else {
		u32::from_le_bytes(b)
	}
}

/// The `u64` in the first eight bytes of `b`.
const fn long(b: &[u8], big: bool) -> u64 {
	let b = [b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]];
	if big {
		u64::from_be_bytes(b)
	} else {
		u64::from_le_bytes(b)
	}
}
