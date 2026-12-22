//! `.usdc` crate files: the bootstrap header and table of contents, the
//! structural sections (TOKENS, STRINGS, FIELDS, FIELDSETS, PATHS, SPECS)
//! in their LZ4-wrapped, integer-coded form (crate versions 0.4.0 onward),
//! and every value representation into a [`Layer`].
//!
//! Version differences honored: arrays carry a rank before 0.5.0 and 32-bit
//! sizes before 0.7.0; integer arrays compress from 0.5.0, scalar floating
//! arrays from 0.6.0; payloads carry layer offsets from 0.8.0.

use super::layer::{Layer, ListOp, Names, Reference, Value, set_field};
use crate::Error;

/// Arrays shorter than this are never compressed.
const MIN_COMPRESSED: usize = 16;

/// Deepest nesting of dictionaries and values read.
const MAX_DEPTH: usize = 32;

/// A parsed crate layer and how many fields could not be read.
pub struct Parsed {
	/// The layer.
	pub layer:   Layer,
	/// Fields or specs skipped as malformed.
	pub skipped: usize,
}

/// Why a read failed.
fn bad(what: &str) -> Error {
	Error::Malformed(aiden_i18n::tr!("error.usdc", what = what.to_string()))
}

/// Read result.
type R<T> = Result<T, Error>;

/// Parses a crate file.
pub fn parse(src: &[u8], names: &mut Names) -> R<Parsed> {
	if src.len() < 88 || !src.starts_with(b"PXR-USDC") {
		return Err(bad(&aiden_i18n::tr!("error.not_a_crate_file")));
	}
	let version = (src[8], src[9], src[10]);
	if (version.0, version.1) < (0, 4) {
		return Err(Error::Unsupported(aiden_i18n::tr!(
			"error.usd_crate_version",
			detail = version.0.to_string(),
			detail_2 = version.1.to_string(),
			detail_3 = version.2.to_string()
		)));
	}
	let mut file = File { src, version, tokens: Vec::new(), strings: Vec::new(), paths: Vec::new() };
	let toc = Cursor::at(src, read_u64(src, 16)? as usize);
	let sections = file.sections(toc)?;
	let section = |name: &str| {
		sections
			.iter()
			.find(|(n, ..)| n == name)
			.map(|&(_, start, _)| start)
	};
	if let Some(start) = section("TOKENS") {
		file.read_tokens(start)?;
	}
	if let Some(start) = section("STRINGS") {
		let mut c = Cursor::at(src, start);
		let n = c.count(4)?;
		file.strings = (0..n).map(|_| c.u32()).collect::<R<_>>()?;
	}
	let fields = match section("FIELDS") {
		Some(start) => file.read_fields(start)?,
		None => Vec::new(),
	};
	let field_sets = match section("FIELDSETS") {
		Some(start) => {
			let mut c = Cursor::at(src, start);
			let n = c.u64()? as usize;
			c.ints32(n)?
		},
		None => Vec::new(),
	};
	if let Some(start) = section("PATHS") {
		file.read_paths(start)?;
	}
	let Some(start) = section("SPECS") else {
		return Err(bad(&aiden_i18n::tr!("error.no_specs_section")));
	};
	let mut c = Cursor::at(src, start);
	let n = c.u64()? as usize;
	let spec_paths = c.ints32(n)?;
	let spec_sets = c.ints32(n)?;
	let spec_types = c.ints32(n)?;
	let mut build = Build {
		layer:   Layer::default(),
		specs:   vec![None; file.paths.len()],
		skipped: 0,
		order:   Vec::new(),
	};
	for ((&path, &set), &kind) in spec_paths.iter().zip(&spec_sets).zip(&spec_types) {
		let Some(set) = usize::try_from(set as u32)
			.ok()
			.filter(|&s| s <= field_sets.len())
		else {
			build.skipped += 1;
			continue;
		};
		let ids = field_sets[set..].iter().take_while(|&&f| f != -1);
		let mut values = Vec::new();
		for &id in ids {
			let Some(&(token, rep)) = fields.get(id as u32 as usize) else {
				build.skipped += 1;
				continue;
			};
			let name = file.token(token)?;
			match file.value(rep, 0) {
				Ok(Some(value)) => values.push((name, value)),
				Ok(None) => {},
				Err(_) => build.skipped += 1,
			}
		}
		build.spec(&file, names, path as u32 as usize, kind, values);
	}
	build.apply_order(names);
	Ok(Parsed { layer: build.layer, skipped: build.skipped })
}

/// A bounds-checked little-endian reader.
#[derive(Clone, Copy)]
struct Cursor<'a> {
	/// The whole file.
	src: &'a [u8],
	/// Read position.
	pos: usize,
}

/// The `u64` at `at`.
fn read_u64(src: &[u8], at: usize) -> R<u64> {
	src.get(at..)
		.and_then(<[u8]>::first_chunk)
		.map(|&b| u64::from_le_bytes(b))
		.ok_or_else(|| bad(&aiden_i18n::tr!("error.read_past_the_end")))
}

impl<'a> Cursor<'a> {
	/// A reader at `pos`.
	const fn at(src: &'a [u8], pos: usize) -> Self {
		Self { src, pos }
	}

	/// The next `n` bytes.
	fn take(&mut self, n: usize) -> R<&'a [u8]> {
		let end = self
			.pos
			.checked_add(n)
			.ok_or_else(|| bad(&aiden_i18n::tr!("error.size_overflow")))?;
		let bytes = self
			.src
			.get(self.pos..end)
			.ok_or_else(|| bad(&aiden_i18n::tr!("error.read_past_the_end")))?;
		self.pos = end;
		Ok(bytes)
	}

	/// The next `N` bytes as an array.
	fn array<const N: usize>(&mut self) -> R<[u8; N]> {
		let bytes = self.take(N)?;
		Ok(bytes.try_into().unwrap_or([0; N]))
	}

	/// A byte.
	fn u8(&mut self) -> R<u8> {
		Ok(self.array::<1>()?[0])
	}

	/// A `u16`.
	fn u16(&mut self) -> R<u16> {
		Ok(u16::from_le_bytes(self.array()?))
	}

	/// A `u32`.
	fn u32(&mut self) -> R<u32> {
		Ok(u32::from_le_bytes(self.array()?))
	}

	/// A `u64`.
	fn u64(&mut self) -> R<u64> {
		Ok(u64::from_le_bytes(self.array()?))
	}

	/// An `i64`.
	fn i64(&mut self) -> R<i64> {
		Ok(i64::from_le_bytes(self.array()?))
	}

	/// An `f64`.
	fn f64(&mut self) -> R<f64> {
		Ok(f64::from_le_bytes(self.array()?))
	}

	/// A `u64` element count whose elements (`size` bytes each, at least
	/// one) must fit in the rest of the file.
	fn count(&mut self, size: usize) -> R<usize> {
		let n = self.u64()?;
		self.check(n, size)
	}

	/// `n` as a count of `size`-byte elements that fit in the rest of the
	/// file.
	fn check(&self, n: u64, size: usize) -> R<usize> {
		let left = self.src.len().saturating_sub(self.pos) as u64;
		if n.saturating_mul(size.max(1) as u64) > left {
			return Err(bad(&aiden_i18n::tr!("error.a_count_exceeds_the_file")));
		}
		Ok(n as usize)
	}

	/// `n` integers in USD's integer coding wrapped in LZ4: a `u64`
	/// compressed size, then the compressed bytes.
	fn ints32(&mut self, n: usize) -> R<Vec<i32>> {
		let size = self.u64()? as usize;
		let data = self.take(size)?;
		if n > lz4_bound(data.len()).saturating_mul(4) {
			return Err(bad(&aiden_i18n::tr!("error.compressed_integers_exceed_their_data")));
		}
		let max = 4 + n.div_ceil(4) + n * 4;
		let raw = lz4(data, max)?;
		decode_ints(&raw, n)
	}

	/// [`Cursor::ints32`] for 64-bit integers.
	fn ints64(&mut self, n: usize) -> R<Vec<i64>> {
		let size = self.u64()? as usize;
		let data = self.take(size)?;
		if n > lz4_bound(data.len()).saturating_mul(4) {
			return Err(bad(&aiden_i18n::tr!("error.compressed_integers_exceed_their_data")));
		}
		let max = 8 + n.div_ceil(4) + n * 8;
		let raw = lz4(data, max)?;
		decode_ints64(&raw, n)
	}
}

/// The most bytes `len` LZ4 bytes can decompress to.
const fn lz4_bound(len: usize) -> usize {
	len.saturating_mul(255).saturating_add(64)
}

/// Decompresses `TfFastCompression` data (a chunk count byte, then one LZ4
/// block or `i32`-sized chunks) of at most `max` bytes.
fn lz4(src: &[u8], max: usize) -> R<Vec<u8>> {
	let Some((&chunks, rest)) = src.split_first() else {
		return Err(bad(&aiden_i18n::tr!("error.empty_compressed_data")));
	};
	let mut out = vec![0u8; max.min(lz4_bound(src.len()))];
	let written = if chunks == 0 {
		lz4_flex::block::decompress_into(rest, &mut out)
			.map_err(|_| bad(&aiden_i18n::tr!("error.corrupt_lz4_data")))?
	} else {
		let mut c = Cursor::at(rest, 0);
		let mut written = 0;
		for _ in 0..chunks {
			let size = c.u32()? as usize;
			let chunk = c.take(size)?;
			let dst = out
				.get_mut(written..)
				.ok_or_else(|| bad(&aiden_i18n::tr!("error.lz4_overflow")))?;
			written += lz4_flex::block::decompress_into(chunk, dst)
				.map_err(|_| bad(&aiden_i18n::tr!("error.corrupt_lz4_data")))?;
		}
		written
	};
	out.truncate(written);
	Ok(out)
}

/// Decodes `n` 32-bit integers: the common delta, two-bit codes, then the
/// other deltas as `i8`/`i16`/`i32`; each value adds its delta to the last.
fn decode_ints(data: &[u8], n: usize) -> R<Vec<i32>> {
	let mut c = Cursor::at(data, 0);
	let common = c.u32()? as i32;
	let codes = c.take(n.div_ceil(4))?;
	let mut out = Vec::with_capacity(n);
	let mut prev = 0i32;
	for i in 0..n {
		let delta = match (codes[i / 4] >> (2 * (i % 4))) & 3 {
			0 => common,
			1 => i32::from(c.u8()? as i8),
			2 => i32::from(c.u16()? as i16),
			_ => c.u32()? as i32,
		};
		prev = prev.wrapping_add(delta);
		out.push(prev);
	}
	Ok(out)
}

/// [`decode_ints`] for 64-bit integers (`i16`/`i32`/`i64` deltas).
fn decode_ints64(data: &[u8], n: usize) -> R<Vec<i64>> {
	let mut c = Cursor::at(data, 0);
	let common = c.i64()?;
	let codes = c.take(n.div_ceil(4))?;
	let mut out = Vec::with_capacity(n);
	let mut prev = 0i64;
	for i in 0..n {
		let delta = match (codes[i / 4] >> (2 * (i % 4))) & 3 {
			0 => common,
			1 => i64::from(c.u16()? as i16),
			2 => i64::from(c.u32()? as i32),
			_ => c.i64()?,
		};
		prev = prev.wrapping_add(delta);
		out.push(prev);
	}
	Ok(out)
}

/// A half-precision float.
pub fn half(bits: u16) -> f32 {
	let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
	let exp = (bits >> 10) & 0x1f;
	let frac = f32::from(bits & 0x3ff);
	match exp {
		0 => sign * frac * (2.0f32).powi(-24),
		31 if frac == 0.0 => sign * f32::INFINITY,
		31 => f32::NAN,
		_ => sign * (1.0 + frac / 1024.0) * (2.0f32).powi(i32::from(exp) - 15),
	}
}

/// A path table entry; names are token indices.
#[derive(Clone, Copy, Debug)]
enum PathNode {
	/// Not defined by the table.
	Unset,
	/// `/`.
	Root,
	/// A prim child of the entry `parent`.
	Prim(u32, u32),
	/// A variant selection `{set=variant}` on `parent`.
	Variant(u32, u32),
	/// A property `.name` of `parent`.
	Property(u32, u32),
	/// Something the stage does not need (relationship targets).
	Other,
}

/// The file being read.
struct File<'a> {
	/// The whole file.
	src:     &'a [u8],
	/// Major, minor, patch.
	version: (u8, u8, u8),
	/// The token table.
	tokens:  Vec<Box<str>>,
	/// String index → token index.
	strings: Vec<u32>,
	/// The path table.
	paths:   Vec<PathNode>,
}

/// Value type numbers (crateDataTypes.h).
mod ty {
	pub const BOOL: u8 = 1;
	pub const UCHAR: u8 = 2;
	pub const INT: u8 = 3;
	pub const UINT: u8 = 4;
	pub const INT64: u8 = 5;
	pub const UINT64: u8 = 6;
	pub const HALF: u8 = 7;
	pub const FLOAT: u8 = 8;
	pub const DOUBLE: u8 = 9;
	pub const STRING: u8 = 10;
	pub const TOKEN: u8 = 11;
	pub const ASSET: u8 = 12;
	pub const DICTIONARY: u8 = 31;
	pub const TOKEN_LIST_OP: u8 = 32;
	pub const STRING_LIST_OP: u8 = 33;
	pub const PATH_LIST_OP: u8 = 34;
	pub const REFERENCE_LIST_OP: u8 = 35;
	pub const INT_LIST_OP: u8 = 36;
	pub const INT64_LIST_OP: u8 = 37;
	pub const UINT_LIST_OP: u8 = 38;
	pub const UINT64_LIST_OP: u8 = 39;
	pub const PATH_VECTOR: u8 = 40;
	pub const TOKEN_VECTOR: u8 = 41;
	pub const SPECIFIER: u8 = 42;
	pub const PERMISSION: u8 = 43;
	pub const VARIABILITY: u8 = 44;
	pub const VARIANT_SELECTION_MAP: u8 = 45;
	pub const TIME_SAMPLES: u8 = 46;
	pub const PAYLOAD: u8 = 47;
	pub const DOUBLE_VECTOR: u8 = 48;
	pub const LAYER_OFFSET_VECTOR: u8 = 49;
	pub const STRING_VECTOR: u8 = 50;
	pub const VALUE_BLOCK: u8 = 51;
	pub const VALUE: u8 = 52;
	pub const PAYLOAD_LIST_OP: u8 = 55;
	pub const TIME_CODE: u8 = 56;
	pub const ANIMATION_BLOCK: u8 = 60;
}

/// Component layout of a vector, matrix or quaternion type: (count, kind)
/// with kind 0 double, 1 float, 2 half, 3 int.
const fn components(t: u8) -> Option<(usize, u8)> {
	Some(match t {
		13 => (4, 0),
		14 => (9, 0),
		15 => (16, 0),
		16 => (4, 0),
		17 => (4, 1),
		18 => (4, 2),
		19 => (2, 0),
		20 => (2, 1),
		21 => (2, 2),
		22 => (2, 3),
		23 => (3, 0),
		24 => (3, 1),
		25 => (3, 2),
		26 => (3, 3),
		27 => (4, 0),
		28 => (4, 1),
		29 => (4, 2),
		30 => (4, 3),
		_ => return None,
	})
}

/// Bytes per component of a [`components`] kind.
const fn component_size(kind: u8) -> usize {
	match kind {
		0 => 8,
		2 => 2,
		_ => 4,
	}
}

/// Whether type `t` is a matrix (inlined as its int8 diagonal).
const fn is_matrix(t: u8) -> bool {
	matches!(t, 13..=15)
}

impl File<'_> {
	/// The version is at least `0.minor` (or any later major).
	const fn at_least(&self, minor: u8) -> bool {
		self.version.0 > 0 || self.version.1 >= minor
	}

	/// The table of contents: (name, start, size) per section.
	fn sections(&self, mut c: Cursor<'_>) -> R<Vec<(String, usize, usize)>> {
		let n = c.count(32)?;
		let mut out = Vec::with_capacity(n);
		for _ in 0..n {
			let name = c.take(16)?;
			let len = name.iter().position(|&b| b == 0).unwrap_or(16);
			let name = String::from_utf8_lossy(&name[..len]).into_owned();
			let start = c.u64()? as usize;
			let size = c.u64()? as usize;
			if start > self.src.len() {
				return Err(bad(&aiden_i18n::tr!("error.a_section_starts_past_the_end")));
			}
			out.push((name, start, size));
		}
		Ok(out)
	}

	/// The TOKENS section: a count, sizes, then LZ4 null-terminated text.
	fn read_tokens(&mut self, start: usize) -> R<()> {
		let mut c = Cursor::at(self.src, start);
		let n = c.u64()? as usize;
		let raw_size = c.u64()? as usize;
		let size = c.u64()? as usize;
		let data = c.take(size)?;
		let text = lz4(data, raw_size)?;
		if n > text.len() + 1 {
			return Err(bad(&aiden_i18n::tr!("error.more_tokens_than_text")));
		}
		self.tokens = text
			.split(|&b| b == 0)
			.take(n)
			.map(|t| String::from_utf8_lossy(t).into())
			.collect();
		Ok(())
	}

	/// The FIELDS section: token indices, then LZ4 value representations.
	fn read_fields(&self, start: usize) -> R<Vec<(u32, u64)>> {
		let mut c = Cursor::at(self.src, start);
		let n = c.u64()? as usize;
		let tokens = c.ints32(n)?;
		let size = c.u64()? as usize;
		let data = c.take(size)?;
		if n > lz4_bound(data.len()) / 8 {
			return Err(bad(&aiden_i18n::tr!("error.more_fields_than_data")));
		}
		let reps = lz4(data, n * 8)?;
		if reps.len() < n * 8 {
			return Err(bad(&aiden_i18n::tr!("error.field_values_end_early")));
		}
		Ok(tokens
			.iter()
			.zip(reps.as_chunks::<8>().0)
			.map(|(&t, r)| (t as u32, u64::from_le_bytes(*r)))
			.collect())
	}

	/// The PATHS section: path indices, element tokens (negative:
	/// properties) and jumps (child/sibling structure) of a depth-first
	/// walk.
	fn read_paths(&mut self, start: usize) -> R<()> {
		let mut c = Cursor::at(self.src, start);
		let total = c.u64()? as usize;
		let n = c.u64()? as usize;
		let indices = c.ints32(n)?;
		let elements = c.ints32(n)?;
		let jumps = c.ints32(n)?;
		if total > n.saturating_mul(2).saturating_add(16) {
			return Err(bad(&aiden_i18n::tr!("error.more_paths_than_encoded")));
		}
		self.paths = vec![PathNode::Unset; total];
		if n == 0 {
			return Ok(());
		}
		let mut stack: Vec<(usize, Option<u32>)> = vec![(0, None)];
		let mut budget = n.saturating_mul(2).saturating_add(4);
		while let Some((mut at, mut parent)) = stack.pop() {
			loop {
				budget = budget
					.checked_sub(1)
					.ok_or_else(|| bad(&aiden_i18n::tr!("error.path_table_loops")))?;
				let (Some(&index), Some(&element), Some(&jump)) =
					(indices.get(at), elements.get(at), jumps.get(at))
				else {
					return Err(bad(&aiden_i18n::tr!("error.path_table_ends_early")));
				};
				let this = at;
				at += 1;
				let node = match parent {
					None => PathNode::Root,
					Some(parent) => {
						let token = element.unsigned_abs();
						let text = self.tokens.get(token as usize).map_or("", |t| t);
						if element < 0 {
							PathNode::Property(parent, token)
						} else if text.starts_with('{') && text.ends_with('}') {
							PathNode::Variant(parent, token)
						} else if text.starts_with('[') || text.is_empty() {
							PathNode::Other
						} else {
							PathNode::Prim(parent, token)
						}
					},
				};
				let slot = self
					.paths
					.get_mut(index as u32 as usize)
					.ok_or_else(|| bad(&aiden_i18n::tr!("error.path_index_out_of_range")))?;
				*slot = node;
				let child = jump > 0 || jump == -1;
				let sibling = jump >= 0;
				if child {
					if sibling {
						stack.push((this + jump as usize, parent));
					}
					parent = Some(index as u32);
				}
				if !child && !sibling {
					break;
				}
			}
		}
		Ok(())
	}

	/// Token `i`.
	fn token(&self, i: u32) -> R<Box<str>> {
		self
			.tokens
			.get(i as usize)
			.cloned()
			.ok_or_else(|| bad(&aiden_i18n::tr!("error.token_index_out_of_range")))
	}

	/// Text of token `i` (empty when out of range).
	fn token_text(&self, i: u32) -> &str {
		self.tokens.get(i as usize).map_or("", |t| t)
	}

	/// String `i` (a token through the string table).
	fn string(&self, i: u32) -> R<Box<str>> {
		let token = *self
			.strings
			.get(i as usize)
			.ok_or_else(|| bad(&aiden_i18n::tr!("error.string_index_out_of_range")))?;
		self.token(token)
	}

	/// The text of path `i` (`/A/B{v=x}C.prop`).
	fn path(&self, i: u32) -> R<Box<str>> {
		let mut chain = Vec::new();
		let mut at = i;
		loop {
			let node = *self
				.paths
				.get(at as usize)
				.ok_or_else(|| bad(&aiden_i18n::tr!("error.path_index_out_of_range")))?;
			if chain.len() > self.paths.len() {
				return Err(bad(&aiden_i18n::tr!("error.path_table_loops")));
			}
			match node {
				PathNode::Prim(p, _) | PathNode::Variant(p, _) | PathNode::Property(p, _) => {
					chain.push(node);
					at = p;
				},
				PathNode::Root => break,
				PathNode::Unset | PathNode::Other => {
					return Err(bad(&aiden_i18n::tr!("error.unreadable_path")));
				},
			}
		}
		let mut out = String::from("/");
		let mut slash = false;
		for node in chain.iter().rev() {
			match *node {
				PathNode::Prim(_, token) => {
					if slash {
						out.push('/');
					}
					out.push_str(self.token_text(token));
					slash = true;
				},
				PathNode::Variant(_, token) => {
					out.push_str(self.token_text(token));
					slash = false;
				},
				PathNode::Property(_, token) => {
					out.push('.');
					out.push_str(self.token_text(token));
				},
				_ => {},
			}
		}
		Ok(out.into())
	}

	/// The value a representation holds; None for types the stage does not
	/// use.
	fn value(&self, rep: u64, depth: usize) -> R<Option<Value>> {
		if depth > MAX_DEPTH {
			return Err(bad(&aiden_i18n::tr!("error.values_nest_too_deep")));
		}
		let t = (rep >> 48) as u8;
		let array = rep & (1 << 63) != 0;
		let inlined = rep & (1 << 62) != 0;
		let compressed = rep & (1 << 61) != 0;
		let payload = rep & ((1 << 48) - 1);
		if array {
			return self.array(t, payload, compressed);
		}
		if inlined {
			return Ok(self.inlined(t, payload as u32));
		}
		let mut c = Cursor::at(self.src, payload as usize);
		if let Some((n, kind)) = components(t) {
			let mut out = Vec::with_capacity(n);
			for _ in 0..n {
				out.push(read_component(&mut c, kind)?);
			}
			return Ok(Some(Value::Tuple(out)));
		}
		Ok(Some(match t {
			ty::BOOL | ty::UCHAR => Value::Int(i64::from(c.u8()?)),
			ty::INT => Value::Int(i64::from(c.u32()? as i32)),
			ty::UINT => Value::Int(i64::from(c.u32()?)),
			ty::INT64 | ty::UINT64 => Value::Int(c.i64()?),
			ty::HALF => Value::Real(f64::from(half(c.u16()?))),
			ty::FLOAT => Value::Real(f64::from(f32::from_bits(c.u32()?))),
			ty::DOUBLE | ty::TIME_CODE => Value::Real(c.f64()?),
			ty::STRING => Value::Token(self.string(c.u32()?)?),
			ty::TOKEN => Value::Token(self.token(c.u32()?)?),
			ty::ASSET => Value::Asset(self.token(c.u32()?)?),
			ty::DICTIONARY => self.dictionary(&mut c, depth)?,
			ty::TOKEN_LIST_OP => Value::TokenOp(self.list_op(&mut c, |f, c| f.token(c.u32()?))?),
			ty::STRING_LIST_OP => Value::TokenOp(self.list_op(&mut c, |f, c| f.string(c.u32()?))?),
			ty::PATH_LIST_OP => Value::PathOp(self.list_op(&mut c, |f, c| f.path(c.u32()?))?),
			ty::REFERENCE_LIST_OP => {
				Value::RefOp(self.list_op(&mut c, |f, c| f.reference(c, Arc::Reference, depth))?)
			},
			ty::PAYLOAD_LIST_OP => {
				let arc = Arc::Payload(self.at_least(8));
				Value::RefOp(self.list_op(&mut c, |f, c| f.reference(c, arc, depth))?)
			},
			ty::INT_LIST_OP => {
				Value::IntOp(self.list_op(&mut c, |_, c| Ok(i64::from(c.u32()? as i32)))?)
			},
			ty::UINT_LIST_OP => Value::IntOp(self.list_op(&mut c, |_, c| Ok(i64::from(c.u32()?)))?),
			ty::INT64_LIST_OP | ty::UINT64_LIST_OP => {
				Value::IntOp(self.list_op(&mut c, |_, c| c.i64())?)
			},
			ty::PAYLOAD => {
				let reference = self.reference(&mut c, Arc::Payload(self.at_least(8)), depth)?;
				Value::RefOp(ListOp { explicit: Some(vec![reference]), ..ListOp::default() })
			},
			ty::PATH_VECTOR => Value::Paths(self.vector(&mut c, 4, |f, c| f.path(c.u32()?))?),
			ty::TOKEN_VECTOR => Value::Tokens(self.vector(&mut c, 4, |f, c| f.token(c.u32()?))?),
			ty::STRING_VECTOR => Value::Tokens(self.vector(&mut c, 4, |f, c| f.string(c.u32()?))?),
			ty::DOUBLE_VECTOR => Value::Doubles(self.vector(&mut c, 8, |_, c| c.f64())?),
			ty::LAYER_OFFSET_VECTOR => {
				Value::Offsets(self.vector(&mut c, 16, |_, c| Ok((c.f64()?, c.f64()?)))?)
			},
			ty::VARIANT_SELECTION_MAP => {
				let pairs = self.vector(&mut c, 8, |f, c| {
					let set = f.string(c.u32()?)?;
					let variant = f.string(c.u32()?)?;
					Ok((set, Value::Token(variant)))
				})?;
				Value::Dict(pairs)
			},
			ty::TIME_SAMPLES => self.time_samples(&mut c, depth)?,
			ty::VALUE => {
				let rep = recursive_rep(&mut c)?;
				return self.value(rep, depth + 1);
			},
			ty::VALUE_BLOCK | ty::ANIMATION_BLOCK => Value::Blocked,
			_ => return Ok(None),
		}))
	}

	/// A value stored in the representation's low 32 bits.
	fn inlined(&self, t: u8, bits: u32) -> Option<Value> {
		if let Some((n, _)) = components(t) {
			// Vectors inline as int8 components, matrices as their int8
			// diagonal.
			let bytes = bits.to_le_bytes();
			if is_matrix(t) {
				let size = match n {
					4 => 2,
					9 => 3,
					_ => 4,
				};
				let mut out = vec![0.0; n];
				for i in 0..size {
					out[i * size + i] = f64::from(bytes[i] as i8);
				}
				return Some(Value::Tuple(out));
			}
			return Some(Value::Tuple(
				bytes[..n.min(4)]
					.iter()
					.map(|&b| f64::from(b as i8))
					.collect(),
			));
		}
		Some(match t {
			ty::BOOL => Value::Bool(bits != 0),
			ty::UCHAR => Value::Int(i64::from(bits as u8)),
			ty::INT | ty::INT64 => Value::Int(i64::from(bits as i32)),
			ty::UINT | ty::UINT64 => Value::Int(i64::from(bits)),
			ty::HALF => Value::Real(f64::from(half(bits as u16))),
			ty::FLOAT | ty::DOUBLE | ty::TIME_CODE => Value::Real(f64::from(f32::from_bits(bits))),
			ty::STRING => Value::Token(self.string(bits).ok()?),
			ty::TOKEN => Value::Token(self.token(bits).ok()?),
			ty::ASSET => Value::Asset(self.token(bits).ok()?),
			ty::SPECIFIER => Value::Token(
				match bits {
					0 => "def",
					1 => "over",
					_ => "class",
				}
				.into(),
			),
			ty::VARIABILITY => Value::Token(if bits == 0 { "varying" } else { "uniform" }.into()),
			ty::PERMISSION => Value::Token(if bits == 0 { "public" } else { "private" }.into()),
			ty::VALUE_BLOCK | ty::ANIMATION_BLOCK => Value::Blocked,
			_ => return None,
		})
	}

	/// An array value at `payload` (0: empty).
	fn array(&self, t: u8, payload: u64, compressed: bool) -> R<Option<Value>> {
		let mut c = Cursor::at(self.src, payload as usize);
		let n = if payload == 0 {
			0
		} else {
			if !self.at_least(5) {
				c.u32()?;
			}
			if self.at_least(7) {
				c.u64()?
			} else {
				u64::from(c.u32()?)
			}
		};
		// Compressed arrays may be smaller than a raw element each; their
		// readers bound the count by the compressed data.
		let packed = compressed && n as usize >= MIN_COMPRESSED;
		if let Some((width, kind)) = components(t) {
			let count = c
				.check(n, width * component_size(kind))?
				.saturating_mul(width);
			return Ok(Some(match kind {
				0 => Value::Doubles((0..count).map(|_| c.f64()).collect::<R<_>>()?),
				1 => Value::Floats(
					(0..count)
						.map(|_| c.u32().map(f32::from_bits))
						.collect::<R<_>>()?,
				),
				2 => Value::Floats((0..count).map(|_| c.u16().map(half)).collect::<R<_>>()?),
				_ => Value::Ints(
					(0..count)
						.map(|_| c.u32().map(|v| v as i32))
						.collect::<R<_>>()?,
				),
			}));
		}
		Ok(Some(match t {
			ty::BOOL | ty::UCHAR => {
				let n = c.check(n, 1)?;
				Value::Ints(c.take(n)?.iter().map(|&b| i32::from(b)).collect())
			},
			ty::INT | ty::UINT if packed && self.at_least(5) => Value::Ints(c.ints32(n as usize)?),
			ty::INT | ty::UINT => {
				let n = c.check(n, 4)?;
				Value::Ints(
					(0..n)
						.map(|_| c.u32().map(|v| v as i32))
						.collect::<R<_>>()?,
				)
			},
			ty::INT64 | ty::UINT64 if packed && self.at_least(5) => {
				Value::Int64s(c.ints64(n as usize)?)
			},
			ty::INT64 | ty::UINT64 => {
				let n = c.check(n, 8)?;
				Value::Int64s((0..n).map(|_| c.i64()).collect::<R<_>>()?)
			},
			ty::HALF | ty::FLOAT | ty::DOUBLE if packed && self.at_least(6) => {
				let values = packed_reals(&mut c, t, n as usize)?;
				if t == ty::DOUBLE {
					Value::Doubles(values)
				} else {
					Value::Floats(values.iter().map(|&v| v as f32).collect())
				}
			},
			ty::HALF => {
				let n = c.check(n, 2)?;
				Value::Floats((0..n).map(|_| c.u16().map(half)).collect::<R<_>>()?)
			},
			ty::FLOAT => {
				let n = c.check(n, 4)?;
				Value::Floats(
					(0..n)
						.map(|_| c.u32().map(f32::from_bits))
						.collect::<R<_>>()?,
				)
			},
			ty::DOUBLE | ty::TIME_CODE => {
				let n = c.check(n, 8)?;
				Value::Doubles((0..n).map(|_| c.f64()).collect::<R<_>>()?)
			},
			ty::TOKEN | ty::ASSET => {
				let n = c.check(n, 4)?;
				let items = (0..n).map(|_| self.token(c.u32()?)).collect::<R<_>>()?;
				if t == ty::TOKEN {
					Value::Tokens(items)
				} else {
					Value::Assets(items)
				}
			},
			ty::STRING => {
				let n = c.check(n, 4)?;
				Value::Tokens((0..n).map(|_| self.string(c.u32()?)).collect::<R<_>>()?)
			},
			_ => return Ok(None),
		}))
	}

	/// A `u64` count of items, each at least `size` bytes, read by `item`.
	fn vector<T>(
		&self,
		c: &mut Cursor<'_>,
		size: usize,
		mut item: impl FnMut(&Self, &mut Cursor<'_>) -> R<T>,
	) -> R<Vec<T>> {
		let n = c.count(size)?;
		let mut out = Vec::with_capacity(n);
		for _ in 0..n {
			out.push(item(self, c)?);
		}
		Ok(out)
	}

	/// A list op: a header byte of flags, then the item vectors present in
	/// order explicit, added, prepended, appended, deleted, ordered.
	fn list_op<T>(
		&self,
		c: &mut Cursor<'_>,
		mut item: impl FnMut(&Self, &mut Cursor<'_>) -> R<T>,
	) -> R<ListOp<T>> {
		let bits = c.u8()?;
		let mut op = ListOp::default();
		let mut read = |c: &mut Cursor<'_>| self.vector(c, 4, &mut item);
		if bits & 1 != 0 {
			op.explicit = Some(Vec::new());
		}
		if bits & 2 != 0 {
			op.explicit = Some(read(c)?);
		}
		if bits & 4 != 0 {
			op.added = read(c)?;
		}
		if bits & 32 != 0 {
			op.prepended = read(c)?;
		}
		if bits & 64 != 0 {
			op.appended = read(c)?;
		}
		if bits & 8 != 0 {
			op.deleted = read(c)?;
		}
		if bits & 16 != 0 {
			op.ordered = read(c)?;
		}
		Ok(op)
	}

	/// A reference or payload: asset (string), prim path (the empty path
	/// for the default prim), layer offset (references, and payloads from
	/// 0.8.0), custom data (references).
	fn reference(&self, c: &mut Cursor<'_>, arc: Arc, depth: usize) -> R<Reference> {
		let asset = self.string(c.u32()?)?;
		let path = c.u32()?;
		let path = if matches!(self.paths.get(path as usize), Some(PathNode::Root)) {
			"".into()
		} else {
			self.path(path).unwrap_or_default()
		};
		let offsets = match arc {
			Arc::Reference => true,
			Arc::Payload(offsets) => offsets,
		};
		let (offset, scale) = if offsets {
			(c.f64()?, c.f64()?)
		} else {
			(0.0, 1.0)
		};
		if arc == Arc::Reference {
			// Custom data: read past it.
			self.dictionary(c, depth + 1)?;
		}
		Ok(Reference { asset, path, offset, scale })
	}

	/// A dictionary: a count, then string keys and recursive values.
	fn dictionary(&self, c: &mut Cursor<'_>, depth: usize) -> R<Value> {
		let n = c.count(12)?;
		let mut entries = Vec::with_capacity(n);
		for _ in 0..n {
			let key = self.string(c.u32()?)?;
			let rep = recursive_rep(c)?;
			if let Some(value) = self.value(rep, depth + 1)? {
				entries.push((key, value));
			}
		}
		Ok(Value::Dict(entries))
	}

	/// Time samples: a recursive representation of the times, then a
	/// recursive `u64` count of value representations.
	fn time_samples(&self, c: &mut Cursor<'_>, depth: usize) -> R<Value> {
		let times = recursive_rep(c)?;
		let times = match self.value(times, depth + 1)? {
			Some(v) => v.doubles().map_or_default(std::borrow::Cow::into_owned),
			None => Vec::new(),
		};
		let start = c.pos;
		let offset = c.i64()?;
		c.pos = (start as i64)
			.checked_add(offset)
			.filter(|&a| a >= 0)
			.ok_or_else(|| bad(&aiden_i18n::tr!("error.bad_offset")))? as usize;
		let n = c.count(8)?;
		let mut samples = Vec::with_capacity(n.min(times.len()));
		for &time in times.iter().take(n) {
			let rep = c.u64()?;
			if let Some(value) = self.value(rep, depth + 1)? {
				samples.push((time, value));
			}
		}
		samples.sort_by(|a, b| a.0.total_cmp(&b.0));
		Ok(Value::Samples(samples))
	}
}

/// A compressed scalar floating-point array of type `t`: `i` (integers)
/// or `t` (a lookup table and coded indices).
fn packed_reals(c: &mut Cursor<'_>, t: u8, n: usize) -> R<Vec<f64>> {
	match c.u8()? {
		b'i' => Ok(c.ints32(n)?.into_iter().map(f64::from).collect()),
		b't' => {
			let size = c.u32()? as usize;
			let element = match t {
				ty::HALF => 2,
				ty::FLOAT => 4,
				_ => 8,
			};
			let lut_n = c.check(size as u64, element)?;
			let lut = (0..lut_n)
				.map(|_| match t {
					ty::HALF => c.u16().map(|h| f64::from(half(h))),
					ty::FLOAT => c.u32().map(|b| f64::from(f32::from_bits(b))),
					_ => c.f64(),
				})
				.collect::<R<Vec<f64>>>()?;
			let indices = c.ints32(n)?;
			Ok(indices
				.iter()
				.map(|&i| lut.get(i as u32 as usize).copied().unwrap_or(0.0))
				.collect())
		},
		_ => Err(bad(&aiden_i18n::tr!("error.unknown_float_array_coding"))),
	}
}

/// The value representation a recursive value points at: an `i64`
/// offset from its own position; reading continues after the
/// representation.
fn recursive_rep(c: &mut Cursor<'_>) -> R<u64> {
	let start = c.pos;
	let offset = c.i64()?;
	let at = (start as i64)
		.checked_add(offset)
		.filter(|&a| a >= 0)
		.ok_or_else(|| bad(&aiden_i18n::tr!("error.bad_offset")))?;
	c.pos = at as usize;
	c.u64()
}

/// Which arc a [`File::reference`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arc {
	/// A reference: layer offset and custom data.
	Reference,
	/// A payload; with a layer offset (crate 0.8.0 on) or not.
	Payload(bool),
}

/// One component of kind 0 double, 1 float, 2 half, 3 int.
fn read_component(c: &mut Cursor<'_>, kind: u8) -> R<f64> {
	Ok(match kind {
		0 => c.f64()?,
		1 => f64::from(f32::from_bits(c.u32()?)),
		2 => f64::from(half(c.u16()?)),
		_ => f64::from(c.u32()? as i32),
	})
}

/// Specs gathered into a [`Layer`].
struct Build {
	/// The layer.
	layer:   Layer,
	/// Layer spec per path index (prims, variants, the root).
	specs:   Vec<Option<u32>>,
	/// Fields skipped.
	skipped: usize,
	/// Specs with a `primChildren` order to apply.
	order:   Vec<(u32, Vec<Box<str>>)>,
}

impl Build {
	/// The layer spec of path `i` (a prim, variant or the root), created
	/// with its parents.
	fn prim_spec(&mut self, file: &File<'_>, names: &mut Names, i: usize) -> Option<u32> {
		let mut chain = Vec::new();
		let mut at = i;
		let mut base = loop {
			if let Some(id) = self.specs.get(at).copied().flatten() {
				break id;
			}
			match *file.paths.get(at)? {
				PathNode::Root => {
					self.specs[at] = Some(0);
					break 0;
				},
				PathNode::Prim(p, _) | PathNode::Variant(p, _) => {
					if chain.len() > file.paths.len() {
						return None;
					}
					chain.push(at);
					at = p as usize;
				},
				_ => return None,
			}
		};
		for &at in chain.iter().rev() {
			base = match file.paths[at] {
				PathNode::Prim(_, token) => {
					let name = names.intern(file.token_text(token));
					self.layer.child(base, name)
				},
				PathNode::Variant(_, token) => {
					let text = file.token_text(token);
					let inner = text.trim_start_matches('{').trim_end_matches('}');
					let (set, variant) = inner.split_once('=').unwrap_or((inner, ""));
					let (set, variant) = (names.intern(set), names.intern(variant));
					self.layer.variant(base, set, variant)
				},
				_ => return None,
			};
			self.specs[at] = Some(base);
		}
		Some(base)
	}

	/// Files spec `path` of `kind` (`SdfSpecType`) with its fields.
	fn spec(
		&mut self,
		file: &File<'_>,
		names: &mut Names,
		path: usize,
		kind: i32,
		fields: Vec<(Box<str>, Value)>,
	) {
		match kind {
			// Prim, pseudo-root, variant.
			6 | 7 | 10 => {
				let Some(id) = self.prim_spec(file, names, path) else {
					self.skipped += 1;
					return;
				};
				let spec = &mut self.layer.specs[id as usize];
				spec.complete = true;
				for (name, value) in fields {
					if &*name == "primChildren"
						&& let Value::Tokens(order) = value
					{
						self.order.push((id, order));
						continue;
					}
					set_field(&mut spec.fields, &name, value);
				}
			},
			// Attribute, relationship.
			1 | 8 => {
				let Some(&PathNode::Property(parent, token)) = file.paths.get(path) else {
					self.skipped += 1;
					return;
				};
				let Some(id) = self.prim_spec(file, names, parent as usize) else {
					self.skipped += 1;
					return;
				};
				let name = file.token_text(token);
				let prop = self.layer.specs[id as usize].property_mut(name);
				for (key, value) in fields {
					set_field(&mut prop.fields, &key, value);
				}
			},
			_ => {},
		}
	}

	/// Sorts children by their specs' `primChildren`.
	fn apply_order(&mut self, names: &Names) {
		for (id, order) in std::mem::take(&mut self.order) {
			let layer = &mut self.layer;
			let Some(spec) = layer.specs.get(id as usize) else {
				continue;
			};
			let mut children = spec.children.clone();
			let rank = |child: &u32| {
				let name = layer
					.specs
					.get(*child as usize)
					.map_or_default(|s| names.text(s.name));
				order
					.iter()
					.position(|o| &**o == name)
					.unwrap_or(usize::MAX)
			};
			children.sort_by_key(rank);
			layer.specs[id as usize].children = children;
		}
	}
}
