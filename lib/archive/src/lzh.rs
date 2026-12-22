//! LZH / LHA archive reader supporting header levels 0, 1, and 2, extended
//! headers (UTF-16LE paths, 64-bit sizes, Unix/Windows timestamps), and
//! compression methods `-lh0-`, `-lh1-`, `-lh4-`, `-lh5-`, `-lh6-`, `-lh7-`,
//! `-lz4-`, `-lzs-`, and `-lhd-` under resource [`Limits`].

use std::borrow::Cow;

use crate::{
	Entry, EntryKind, Error, Limits, Method, normalize_path,
	util::{
		check_entry_count, check_ratio_and_size, check_total_size, crc16_arc, decode_latin1,
		decode_utf16le, dos_datetime_u32, u16_le, u32_le, u64_le, windows_filetime_to_unix,
	},
};

/// Returns whether `bytes` begins with an LZH/LHA member header.
pub const fn sniff(bytes: &[u8]) -> bool {
	if bytes.len() < 22 || bytes[2] != b'-' || bytes[6] != b'-' || bytes[3] != b'l' {
		return false;
	}
	let valid_method =
		matches!((bytes[4], bytes[5]), (b'h', b'0'..=b'7' | b'd') | (b'z', b'4' | b'5' | b's'));
	valid_method && bytes[20] <= 2
}

/// MSB-first bit reader shared between LZH and ARJ decoders.
pub struct MsbBitReader<'a> {
	bytes: &'a [u8],
	pos:   usize,
	label: &'static str,
}

impl<'a> MsbBitReader<'a> {
	pub(crate) const fn new(bytes: &'a [u8], label: &'static str) -> Self {
		Self { bytes, pos: 0, label }
	}

	pub(crate) fn read(&mut self, count: usize) -> Result<u32, Error> {
		let total_bits = self.bytes.len().saturating_mul(8);
		if count > 24 || self.pos.saturating_add(count) > total_bits {
			return Err(Error::Malformed(format!("{}: truncated bitstream", self.label)));
		}
		let mut value = 0u32;
		for _ in 0..count {
			let p = self.pos;
			self.pos += 1;
			let bit = u32::from((self.bytes[p >> 3] >> (7 - (p & 7))) & 1);
			value = (value << 1) | bit;
		}
		Ok(value)
	}

	pub(crate) fn assert_zero_padding(&mut self) -> Result<(), Error> {
		let total_bits = self.bytes.len().saturating_mul(8);
		while self.pos < total_bits {
			if self.read(1)? != 0 {
				return Err(Error::Malformed(format!("{}: non-zero trailing bits", self.label)));
			}
		}
		Ok(())
	}
}

/// Canonical Huffman tree for LZH (`-lh4-`..`-lh7-`) and ARJ methods 1–3.
struct CanonicalHuffman {
	zero:   Vec<i32>,
	one:    Vec<i32>,
	symbol: Vec<i32>,
	label:  &'static str,
}

impl CanonicalHuffman {
	fn single(symbol: usize, symbol_count: usize, label: &'static str) -> Result<Self, Error> {
		if symbol >= symbol_count {
			return Err(Error::Malformed(format!("{label}: Huffman symbol out of range")));
		}
		Ok(Self { zero: vec![-1], one: vec![-1], symbol: vec![symbol as i32], label })
	}

	fn build(lengths: &[u8], symbol_count: usize, label: &'static str) -> Result<Self, Error> {
		let mut counts = [0u32; 17];
		let mut max_len = 0usize;
		for &len in &lengths[..symbol_count] {
			if len > 16 {
				return Err(Error::Malformed(format!("{label}: Huffman code too long")));
			}
			if len != 0 {
				counts[usize::from(len)] += 1;
				max_len = max_len.max(usize::from(len));
			}
		}
		if max_len == 0 {
			return Err(Error::Malformed(format!("{label}: empty Huffman table")));
		}

		let mut next_codes = [0u32; 17];
		let mut code = 0u32;
		for len in 1..=16 {
			code = (code + counts[len - 1]) << 1;
			if code + counts[len] > (1u32 << len) {
				return Err(Error::Malformed(format!("{label}: oversubscribed Huffman table")));
			}
			next_codes[len] = code;
		}
		if next_codes[max_len] + counts[max_len] != (1u32 << max_len) {
			return Err(Error::Malformed(format!("{label}: incomplete Huffman table")));
		}

		let mut tree = Self { zero: vec![-1], one: vec![-1], symbol: vec![-1], label };
		for (sym, &len_u8) in lengths[..symbol_count].iter().enumerate() {
			let len = usize::from(len_u8);
			if len == 0 {
				continue;
			}
			let sym_code = next_codes[len];
			next_codes[len] += 1;
			let mut node = 0usize;
			for bit_idx in (0..len).rev() {
				if tree.symbol[node] >= 0 {
					return Err(Error::Malformed(format!("{label}: Huffman prefix collision")));
				}
				let bit = (sym_code >> bit_idx) & 1;
				let child = if bit == 0 {
					tree.zero[node]
				} else {
					tree.one[node]
				};
				if child < 0 {
					let next_id = tree.symbol.len() as i32;
					tree.zero.push(-1);
					tree.one.push(-1);
					tree.symbol.push(-1);
					if bit == 0 {
						tree.zero[node] = next_id;
					} else {
						tree.one[node] = next_id;
					}
					node = next_id as usize;
				} else {
					node = child as usize;
				}
			}
			if tree.symbol[node] >= 0 || tree.zero[node] >= 0 || tree.one[node] >= 0 {
				return Err(Error::Malformed(format!("{label}: duplicate Huffman code")));
			}
			tree.symbol[node] = sym as i32;
		}
		Ok(tree)
	}

	fn decode(&self, reader: &mut MsbBitReader<'_>) -> Result<usize, Error> {
		let mut node = 0usize;
		for _ in 0..=16 {
			let sym = self.symbol[node];
			if sym >= 0 {
				return Ok(sym as usize);
			}
			let next = if reader.read(1)? == 0 {
				self.zero[node]
			} else {
				self.one[node]
			};
			if next < 0 {
				return Err(Error::Malformed(format!("{}: invalid Huffman code", self.label)));
			}
			node = next as usize;
		}
		Err(Error::Malformed(format!("{}: Huffman depth exceeded", self.label)))
	}
}

fn read_code_length(reader: &mut MsbBitReader<'_>, label: &'static str) -> Result<u8, Error> {
	let mut len = reader.read(3)? as u8;
	if len == 7 {
		while reader.read(1)? != 0 {
			len += 1;
			if len > 16 {
				return Err(Error::Malformed(format!("{label}: Huffman code too long")));
			}
		}
	}
	Ok(len)
}

fn read_temp_tree(
	reader: &mut MsbBitReader<'_>,
	label: &'static str,
) -> Result<CanonicalHuffman, Error> {
	const SYMBOLS: usize = 19;
	let count = reader.read(5)? as usize;
	if count == 0 {
		return CanonicalHuffman::single(reader.read(5)? as usize, SYMBOLS, label);
	}
	if count > SYMBOLS {
		return Err(Error::Malformed(format!("{label}: invalid temporary Huffman size")));
	}
	let mut lengths = [0u8; SYMBOLS];
	let mut idx = 0usize;
	while idx < count {
		lengths[idx] = read_code_length(reader, label)?;
		idx += 1;
		if idx == 3 {
			let skipped = reader.read(2)? as usize;
			if idx + skipped > count {
				return Err(Error::Malformed(format!("{label}: invalid temporary Huffman skip")));
			}
			idx += skipped;
		}
	}
	CanonicalHuffman::build(&lengths, SYMBOLS, label)
}

fn read_cmd_tree(
	reader: &mut MsbBitReader<'_>,
	temp: &CanonicalHuffman,
	label: &'static str,
) -> Result<CanonicalHuffman, Error> {
	const SYMBOLS: usize = 510;
	let count = reader.read(9)? as usize;
	if count == 0 {
		return CanonicalHuffman::single(reader.read(9)? as usize, SYMBOLS, label);
	}
	if count > SYMBOLS {
		return Err(Error::Malformed(format!("{label}: invalid command Huffman size")));
	}
	let mut lengths = [0u8; SYMBOLS];
	let mut idx = 0usize;
	while idx < count {
		let code = temp.decode(reader)?;
		if code <= 2 {
			let skipped = match code {
				0 => 1,
				1 => reader.read(4)? as usize + 3,
				_ => reader.read(9)? as usize + 20,
			};
			if idx + skipped > count {
				return Err(Error::Malformed(format!("{label}: invalid command Huffman skip")));
			}
			idx += skipped;
		} else {
			lengths[idx] = (code - 2) as u8;
			idx += 1;
		}
	}
	CanonicalHuffman::build(&lengths, SYMBOLS, label)
}

fn read_pos_tree(
	reader: &mut MsbBitReader<'_>,
	pos_bits: usize,
	symbol_count: usize,
	label: &'static str,
) -> Result<CanonicalHuffman, Error> {
	let count = reader.read(pos_bits)? as usize;
	if count == 0 {
		return CanonicalHuffman::single(reader.read(pos_bits)? as usize, symbol_count, label);
	}
	if count > symbol_count {
		return Err(Error::Malformed(format!("{label}: invalid position Huffman size")));
	}
	let mut lengths = vec![0u8; symbol_count];
	for slot in &mut lengths[..count] {
		*slot = read_code_length(reader, label)?;
	}
	CanonicalHuffman::build(&lengths, symbol_count, label)
}

/// Decodes the static-Huffman LZSS stream shared by LZH (`-lh4-`..`-lh7-`) and
/// ARJ methods 1–3.
pub fn decompress_lh_static(
	packed: &[u8],
	out_size: usize,
	dict_size: usize,
	pos_bits: usize,
	pos_symbols: usize,
	label: &'static str,
) -> Result<Vec<u8>, Error> {
	let mut reader = MsbBitReader::new(packed, label);
	let mut out = vec![0u8; out_size];
	let mut out_pos = 0usize;
	let mut block_rem = 0usize;
	let mut commands: Option<CanonicalHuffman> = None;
	let mut positions: Option<CanonicalHuffman> = None;

	while out_pos < out_size {
		if block_rem == 0 {
			block_rem = reader.read(16)? as usize;
			if block_rem == 0 {
				return Err(Error::Malformed(format!("{label}: empty block")));
			}
			let temp = read_temp_tree(&mut reader, label)?;
			commands = Some(read_cmd_tree(&mut reader, &temp, label)?);
			positions = Some(read_pos_tree(&mut reader, pos_bits, pos_symbols, label)?);
		}
		block_rem -= 1;
		let sym = commands.as_ref().expect("set above").decode(&mut reader)?;
		if sym < 256 {
			out[out_pos] = sym as u8;
			out_pos += 1;
			continue;
		}
		let length = sym - 256 + 3;
		if length > out_size - out_pos {
			return Err(Error::Malformed(format!("{label}: match exceeds declared size")));
		}
		let pos_code = positions.as_ref().expect("set above").decode(&mut reader)?;
		let distance = if pos_code > 1 {
			let low_bits = pos_code - 1;
			(1usize << low_bits) + reader.read(low_bits)? as usize
		} else {
			pos_code
		};
		if distance >= dict_size || distance >= out_pos {
			return Err(Error::Malformed(format!("{label}: history distance out of range")));
		}
		for src in (out_pos - distance - 1..).take(length) {
			out[out_pos] = out[src];
			out_pos += 1;
		}
	}
	if block_rem != 0 {
		return Err(Error::Malformed(format!("{label}: block exceeds declared size")));
	}
	reader.assert_zero_padding()?;
	Ok(out)
}

/// Decodes `-lh1-` (dynamic adaptive Huffman + 4 KiB sliding window LZSS).
fn decompress_lh1(packed: &[u8], out_size: usize) -> Result<Vec<u8>, Error> {
	const N_CHAR: usize = 314; // 256 literals + 58 match lengths (3..=60)
	const T_SIZE: usize = N_CHAR * 2 - 1;
	const ROOT: usize = T_SIZE - 1;
	const MAX_FREQ: u16 = 0x8000;
	const RING_SIZE: usize = 4096;

	// Fixed upper-6-bit distance prefix table from LHA `-lh1-` (lzhuf).
	const D_CODE: [u8; 256] = {
		let mut tbl = [0u8; 256];
		let mut i = 0usize;
		while i < 256 {
			tbl[i] = if i < 0x20 {
				0
			} else if i < 0x30 {
				1
			} else if i < 0x40 {
				2
			} else if i < 0x50 {
				3
			} else if i < 0x58 {
				4
			} else if i < 0x60 {
				5
			} else if i < 0x68 {
				6
			} else if i < 0x70 {
				7
			} else if i < 0x78 {
				8
			} else if i < 0x80 {
				9
			} else if i < 0x88 {
				10
			} else if i < 0x90 {
				11
			} else if i < 0xc0 {
				12 + ((i - 0x90) / 4) as u8
			} else if i < 0xf0 {
				24 + ((i - 0xc0) / 2) as u8
			} else {
				48 + (i - 0xf0) as u8
			};
			i += 1;
		}
		tbl
	};
	const D_LEN: [u8; 256] = {
		let mut tbl = [0u8; 256];
		let mut i = 0usize;
		while i < 256 {
			tbl[i] = if i < 0x20 {
				3
			} else if i < 0x50 {
				4
			} else if i < 0x90 {
				5
			} else if i < 0xc0 {
				6
			} else if i < 0xf0 {
				7
			} else {
				8
			};
			i += 1;
		}
		tbl
	};

	let mut freq = [0u16; T_SIZE + 1];
	let mut prnt = [0usize; T_SIZE + N_CHAR];
	let mut son = [0usize; T_SIZE];

	// Initialize adaptive Huffman tree.
	for i in 0..N_CHAR {
		freq[i] = 1;
		son[i] = i + T_SIZE;
		prnt[i + T_SIZE] = i;
	}
	let mut i = 0usize;
	let mut j = N_CHAR;
	while j <= ROOT {
		freq[j] = freq[i] + freq[i + 1];
		son[j] = i;
		prnt[i] = j;
		prnt[i + 1] = j;
		i += 2;
		j += 1;
	}
	freq[T_SIZE] = 0xffff;
	prnt[ROOT] = 0;

	let reconst = |freq: &mut [u16; T_SIZE + 1],
	               prnt: &mut [usize; T_SIZE + N_CHAR],
	               son: &mut [usize; T_SIZE]| {
		let mut j = 0usize;
		for i in 0..T_SIZE {
			if son[i] >= T_SIZE {
				freq[j] = freq[i].div_ceil(2);
				son[j] = son[i];
				j += 1;
			}
		}
		let mut i = 0usize;
		for j in N_CHAR..T_SIZE {
			let k = i + 1;
			let f = freq[i] + freq[k];
			freq[j] = f;
			let mut m = j - 1;
			while f < freq[m] {
				m -= 1;
			}
			m += 1;
			let l = j - m;
			freq.copy_within(m..m + l, m + 1);
			freq[m] = f;
			son.copy_within(m..m + l, m + 1);
			son[m] = i;
			i += 2;
		}
		for (i, &k) in son.iter().enumerate() {
			prnt[k] = i;
			if k < T_SIZE {
				prnt[k + 1] = i;
			}
		}
	};

	let update = |mut c: usize,
	              freq: &mut [u16; T_SIZE + 1],
	              prnt: &mut [usize; T_SIZE + N_CHAR],
	              son: &mut [usize; T_SIZE]| {
		if freq[ROOT] == MAX_FREQ {
			reconst(freq, prnt, son);
		}
		c = prnt[c + T_SIZE];
		loop {
			freq[c] += 1;
			let k = freq[c];
			let mut l = c + 1;
			if k > freq[l] {
				while k > freq[l + 1] {
					l += 1;
				}
				freq[c] = freq[l];
				freq[l] = k;

				let i = son[c];
				prnt[i] = l;
				if i < T_SIZE {
					prnt[i + 1] = l;
				}
				let j = son[l];
				son[l] = i;
				prnt[j] = c;
				if j < T_SIZE {
					prnt[j + 1] = c;
				}
				son[c] = j;
				c = l;
			}
			c = prnt[c];
			if c == 0 {
				break;
			}
		}
	};

	let mut reader = MsbBitReader::new(packed, "LZH -lh1-");
	let mut out = vec![0u8; out_size];
	let mut ring = [0x20u8; RING_SIZE];
	let mut ring_pos = 0usize;
	let mut out_pos = 0usize;

	while out_pos < out_size {
		let mut c = son[ROOT];
		while c < T_SIZE {
			c += reader.read(1)? as usize;
			c = son[c];
		}
		c -= T_SIZE;
		update(c, &mut freq, &mut prnt, &mut son);
		if c < 256 {
			let b = c as u8;
			out[out_pos] = b;
			out_pos += 1;
			ring[ring_pos] = b;
			ring_pos = (ring_pos + 1) & (RING_SIZE - 1);
		} else {
			let length = c - 256 + 3;
			if length > out_size - out_pos {
				return Err(Error::Malformed("LZH -lh1-: match exceeds declared size".into()));
			}
			// Decode 8-bit prefix to find upper 6 bits of 12-bit distance.
			let avail = reader
				.bytes
				.len()
				.saturating_mul(8)
				.saturating_sub(reader.pos);
			let peek_bits = avail.min(8);
			if peek_bits < 3 {
				return Err(Error::Malformed("LZH -lh1-: truncated distance".into()));
			}
			let saved_pos = reader.pos;
			let raw_peek = (reader.read(peek_bits)? << (8 - peek_bits)) as usize;
			let d_len = usize::from(D_LEN[raw_peek]);
			if d_len > peek_bits {
				return Err(Error::Malformed("LZH -lh1-: truncated distance".into()));
			}
			reader.pos = saved_pos + d_len;
			let high = usize::from(D_CODE[raw_peek]) << 6;
			let low = reader.read(6)? as usize;
			let dist = high | low;
			let mut src = ring_pos.wrapping_sub(dist + 1) & (RING_SIZE - 1);
			for _ in 0..length {
				let b = ring[src];
				src = (src + 1) & (RING_SIZE - 1);
				out[out_pos] = b;
				out_pos += 1;
				ring[ring_pos] = b;
				ring_pos = (ring_pos + 1) & (RING_SIZE - 1);
			}
		}
	}
	Ok(out)
}

/// Decodes `-lzs-` (2 KiB ring buffer LZSS).
fn decompress_lzs(packed: &[u8], out_size: usize) -> Result<Vec<u8>, Error> {
	let mut reader = MsbBitReader::new(packed, "LZH -lzs-");
	let mut out = vec![0u8; out_size];
	let mut history = [0x20u8; 2048];
	let mut hist_pos = 2048 - 17;
	let mut out_pos = 0usize;

	while out_pos < out_size {
		if reader.read(1)? != 0 {
			let b = reader.read(8)? as u8;
			out[out_pos] = b;
			out_pos += 1;
			history[hist_pos] = b;
			hist_pos = (hist_pos + 1) & 2047;
		} else {
			let pos = reader.read(11)? as usize;
			let length = reader.read(4)? as usize + 2;
			if length > out_size - out_pos {
				return Err(Error::Malformed("LZH -lzs-: match exceeds declared size".into()));
			}
			for i in 0..length {
				let b = history[(pos + i) & 2047];
				out[out_pos] = b;
				out_pos += 1;
				history[hist_pos] = b;
				hist_pos = (hist_pos + 1) & 2047;
			}
		}
	}
	reader.assert_zero_padding()?;
	Ok(out)
}

#[derive(Clone)]
struct LzhRecord {
	path:        String,
	kind:        EntryKind,
	method:      [u8; 5],
	data_start:  usize,
	packed_size: usize,
	size:        u64,
	crc:         u16,
}

/// Opened LZH / LHA archive.
pub struct LzhArchive<'a> {
	bytes:   &'a [u8],
	records: Vec<LzhRecord>,
}

#[derive(Default)]
struct ExtFields {
	filename:          Option<String>,
	directory:         Option<String>,
	unicode_filename:  Option<String>,
	unicode_directory: Option<String>,
	modified:          Option<i64>,
	mode:              Option<u16>,
	packed_size:       Option<u64>,
	size:              Option<u64>,
	common_crc:        Option<u16>,
	common_crc_offset: Option<usize>,
}

impl<'a> LzhArchive<'a> {
	/// Opens an LZH / LHA archive from `bytes`, enforcing `limits`.
	pub(crate) fn open(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		if !sniff(bytes) {
			return Err(Error::Malformed("invalid LZH archive header".into()));
		}
		let mut records = Vec::new();
		let mut entries = Vec::new();
		let mut offset = 0usize;
		let mut total_size = 0u64;
		let mut parsed_count = 0usize;

		while offset < bytes.len() && bytes[offset] != 0 {
			let header = parse_lzh_header(bytes, offset)?;
			parsed_count += 1;
			check_entry_count(parsed_count, limits)?;
			if header.next_offset <= offset {
				return Err(Error::Malformed("LZH header did not advance".into()));
			}
			offset = header.next_offset;

			let Some(path) = header.path else {
				continue;
			};
			let is_dir = &header.method == b"-lhd-";
			let (kind, entry_path, link_target, entry_size) =
				if is_dir && header.mode.is_some_and(|m| (m & 0xf000) == 0xa000) {
					let Some((left, right)) = path.split_once('|') else {
						return Err(Error::Malformed(format!("invalid LZH symlink '{path}'")));
					};
					let p = normalize_path(left);
					let target = normalize_path(right);
					if p.is_empty() || target.is_empty() {
						continue;
					}
					(EntryKind::Symlink, p, Some(target), 0u64)
				} else if is_dir {
					(EntryKind::Directory, path, None, 0u64)
				} else {
					(EntryKind::File, path, None, header.size)
				};

			total_size = total_size.saturating_add(entry_size);
			check_total_size(total_size, limits)?;

			let method = match &header.method {
				b"-lh0-" | b"-lz4-" | b"-lhd-" => Method::Stored,
				_ => Method::Lzss,
			};
			let index = records.len();
			records.push(LzhRecord {
				path: entry_path.clone(),
				kind,
				method: header.method,
				data_start: header.data_start,
				packed_size: header.packed_size,
				size: entry_size,
				crc: header.crc,
			});
			entries.push(Entry::new(
				entry_path,
				kind,
				entry_size,
				(kind == EntryKind::File).then_some(header.packed_size as u64),
				method,
				false,
				header.modified,
				link_target,
				index,
			));
		}

		if parsed_count == 0 {
			return Err(Error::Malformed("empty LZH archive".into()));
		}
		Ok((Self { bytes, records }, entries))
	}

	/// Extracts the entry at `index` under `limits`.
	pub(crate) fn read_entry(&self, index: usize, limits: Limits) -> Result<Cow<'a, [u8]>, Error> {
		let rec = self
			.records
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid LZH entry index".into()))?;
		if rec.kind == EntryKind::Directory {
			return Ok(Cow::Borrowed(&[]));
		}
		check_ratio_and_size(rec.packed_size as u64, rec.size, limits, &rec.path)?;
		let out_size = usize::try_from(rec.size).map_err(|_| {
			Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_size_limit",
				name = rec.path.as_str()
			))
		})?;
		let packed = self
			.bytes
			.get(rec.data_start..rec.data_start + rec.packed_size)
			.ok_or_else(|| Error::Malformed("truncated LZH member data".into()))?;

		let output = match &rec.method {
			b"-lh0-" | b"-lz4-" => {
				if packed.len() != out_size {
					return Err(Error::Malformed(format!(
						"LZH member '{}' stored size mismatch",
						rec.path
					)));
				}
				if crc16_arc(packed, 0) != rec.crc {
					return Err(Error::Malformed(format!(
						"LZH member '{}' failed CRC-16 check",
						rec.path
					)));
				}
				return Ok(Cow::Borrowed(packed));
			},
			b"-lh1-" => decompress_lh1(packed, out_size)?,
			b"-lh4-" => decompress_lh_static(packed, out_size, 1 << 12, 4, 13, "LZH -lh4-")?,
			b"-lh5-" => decompress_lh_static(packed, out_size, 1 << 13, 4, 14, "LZH -lh5-")?,
			b"-lh6-" => decompress_lh_static(packed, out_size, 1 << 15, 5, 16, "LZH -lh6-")?,
			b"-lh7-" => decompress_lh_static(packed, out_size, 1 << 16, 5, 17, "LZH -lh7-")?,
			b"-lzs-" => decompress_lzs(packed, out_size)?,
			other => {
				return Err(Error::Unsupported(format!(
					"LZH compression method {}",
					String::from_utf8_lossy(other)
				)));
			},
		};
		if crc16_arc(&output, 0) != rec.crc {
			return Err(Error::Malformed(format!("LZH member '{}' failed CRC-16 check", rec.path)));
		}
		Ok(Cow::Owned(output))
	}
}

struct ParsedLzhHeader {
	method:      [u8; 5],
	packed_size: usize,
	size:        u64,
	data_start:  usize,
	next_offset: usize,
	crc:         u16,
	path:        Option<String>,
	modified:    Option<i64>,
	mode:        Option<u16>,
}

fn parse_lzh_header(bytes: &[u8], offset: usize) -> Result<ParsedLzhHeader, Error> {
	if offset + 22 > bytes.len() {
		return Err(Error::Malformed("truncated LZH header".into()));
	}
	let level = bytes[offset + 20];
	if level > 2 {
		return Err(Error::Unsupported(format!("LZH header level {level}")));
	}
	let method: [u8; 5] = bytes[offset + 2..offset + 7].try_into().expect("5 bytes");
	if !sniff(&bytes[offset..]) {
		return Err(Error::Malformed("invalid LZH compression method".into()));
	}
	let mut packed_size = u64::from(u32_le(bytes, offset + 7).unwrap_or(0));
	let mut size = u64::from(u32_le(bytes, offset + 11).unwrap_or(0));
	let crc: u16;
	let mut legacy_filename: Option<String> = None;
	let mut modified: Option<i64>;
	let data_start: usize;
	let mut fields = ExtFields::default();

	if level < 2 {
		let header_len = usize::from(bytes[offset]);
		let minimum = if level == 0 { 22 } else { 25 };
		if header_len < minimum {
			return Err(Error::Malformed(format!("invalid LZH level-{level} header size")));
		}
		let base_end = offset + header_len + 2;
		if base_end > bytes.len() {
			return Err(Error::Malformed("truncated LZH header".into()));
		}
		let sum: u8 = bytes[offset + 2..base_end]
			.iter()
			.fold(0u8, |acc, &b| acc.wrapping_add(b));
		if sum != bytes[offset + 1] {
			return Err(Error::Malformed("invalid LZH header checksum".into()));
		}
		let name_len = usize::from(bytes[offset + 21]);
		if 22 + name_len + 2 > header_len + 2 {
			return Err(Error::Malformed("invalid LZH filename length".into()));
		}
		legacy_filename = Some(decode_legacy_cstr(&bytes[offset + 22..offset + 22 + name_len]));
		crc = u16_le(bytes, offset + 22 + name_len).unwrap_or(0);
		modified = dos_datetime_u32(u32_le(bytes, offset + 15).unwrap_or(0));

		if level == 0 {
			let ext_start = offset + 24 + name_len;
			if base_end >= ext_start + 12 {
				let ext = &bytes[ext_start..base_end];
				if matches!(ext[0], 0x55 | 0x4b) && ext[1] == 0 {
					fields.modified = Some(i64::from(u32_le(ext, 2).unwrap_or(0)));
					fields.mode = u16_le(ext, ext.len() - 6);
				}
			}
			data_start = base_end;
		} else {
			let mut ext_size = usize::from(u16_le(bytes, base_end - 2).unwrap_or(0));
			let mut cursor = base_end;
			let mut total_ext = 0usize;
			let mut ext_count = 0usize;
			while ext_size != 0 {
				if ext_size < 3 || cursor.checked_add(ext_size).is_none_or(|e| e > bytes.len()) {
					return Err(Error::Malformed("invalid LZH level-1 extended header".into()));
				}
				ext_count += 1;
				if ext_count > 65_535 {
					return Err(Error::Malformed("too many LZH extended headers".into()));
				}
				total_ext = total_ext
					.checked_add(ext_size)
					.ok_or_else(|| Error::Malformed("LZH extended header overflow".into()))?;
				let kind = bytes[cursor];
				let data_end = cursor + ext_size - 2;
				process_ext_header(kind, &bytes[cursor + 1..data_end], cursor + 1, &mut fields)?;
				let cur_size = ext_size;
				ext_size = usize::from(u16_le(bytes, data_end).unwrap_or(0));
				cursor += cur_size;
			}
			data_start = base_end + total_ext;
			if let Some(p) = fields.packed_size {
				packed_size = p;
			} else {
				packed_size = packed_size
					.checked_sub(total_ext as u64)
					.ok_or_else(|| Error::Malformed("invalid LZH level-1 packed size".into()))?;
			}
		}
	} else {
		let header_len = usize::from(u16_le(bytes, offset).unwrap_or(0));
		if header_len < 26
			|| offset
				.checked_add(header_len)
				.is_none_or(|e| e > bytes.len())
		{
			return Err(Error::Malformed("invalid LZH level-2 header".into()));
		}
		let header_end = offset + header_len;
		crc = u16_le(bytes, offset + 21).unwrap_or(0);
		modified = Some(i64::from(u32_le(bytes, offset + 15).unwrap_or(0)));
		let mut cursor = offset + 24;
		let mut ext_count = 0usize;
		while cursor + 2 <= header_end {
			let ext_size = usize::from(u16_le(bytes, cursor).unwrap_or(0));
			if ext_size == 0 {
				cursor += 2;
				break;
			}
			if ext_size < 3 || cursor + ext_size > header_end {
				return Err(Error::Malformed("invalid LZH level-2 extended header".into()));
			}
			ext_count += 1;
			if ext_count > 65_535 {
				return Err(Error::Malformed("too many LZH extended headers".into()));
			}
			let kind = bytes[cursor + 2];
			process_ext_header(kind, &bytes[cursor + 3..cursor + ext_size], cursor + 3, &mut fields)?;
			cursor += ext_size;
		}
		if cursor != header_end {
			return Err(Error::Malformed("invalid LZH level-2 extended header chain".into()));
		}
		data_start = header_end;
		if let Some(p) = fields.packed_size {
			packed_size = p;
		}
	}

	if let Some(s) = fields.size {
		size = s;
	}
	if let Some(m) = fields.modified {
		modified = Some(m);
	}
	if let (Some(expected_crc), Some(crc_off)) = (fields.common_crc, fields.common_crc_offset) {
		let rel = crc_off - offset;
		let hdr = &bytes[offset..data_start];
		let c1 = crc16_arc(&hdr[..rel], 0);
		let c2 = crc16_arc(&[0, 0], c1);
		let actual = crc16_arc(&hdr[rel + 2..], c2);
		if actual != expected_crc {
			return Err(Error::Malformed("invalid LZH common header CRC-16".into()));
		}
	}

	let filename = fields
		.unicode_filename
		.or(fields.filename)
		.or(legacy_filename)
		.unwrap_or_default();
	let directory = fields
		.unicode_directory
		.or(fields.directory)
		.unwrap_or_default();
	let raw_path = if directory.is_empty() {
		filename
	} else if directory.ends_with('/') || directory.ends_with('\\') {
		format!("{directory}{filename}")
	} else {
		format!("{directory}/{filename}")
	};
	let packed_usize = usize::try_from(packed_size)
		.map_err(|_| Error::Malformed("LZH packed size overflow".into()))?;
	let next_offset = data_start
		.checked_add(packed_usize)
		.ok_or_else(|| Error::Malformed("LZH member offset overflow".into()))?;
	if next_offset > bytes.len() {
		return Err(Error::Malformed("truncated LZH member data".into()));
	}
	let norm = normalize_path(&raw_path);
	Ok(ParsedLzhHeader {
		method,
		packed_size: packed_usize,
		size,
		data_start,
		next_offset,
		crc,
		path: (!norm.is_empty()).then_some(norm),
		modified,
		mode: fields.mode,
	})
}

fn process_ext_header(
	kind: u8,
	data: &[u8],
	abs_offset: usize,
	fields: &mut ExtFields,
) -> Result<(), Error> {
	match kind {
		0x00 => {
			if data.len() < 2 {
				return Err(Error::Malformed("short LZH common extended header".into()));
			}
			fields.common_crc = u16_le(data, 0);
			fields.common_crc_offset = Some(abs_offset);
		},
		0x01 => fields.filename = Some(decode_legacy_cstr(data)),
		0x02 => fields.directory = Some(decode_legacy_cstr(data).replace('\u{00ff}', "/")),
		0x39 => return Err(Error::Unsupported("multi-volume LZH archive".into())),
		0x41 => {
			if data.len() >= 16
				&& let Some(ft) = u64_le(data, 8)
			{
				fields.modified = windows_filetime_to_unix(ft);
			}
		},
		0x42 => {
			if data.len() < 16 {
				return Err(Error::Malformed("short LZH 64-bit size header".into()));
			}
			fields.packed_size = u64_le(data, 0);
			fields.size = u64_le(data, 8);
		},
		0x44 => fields.unicode_filename = Some(decode_utf16le(data)?),
		0x45 => fields.unicode_directory = Some(decode_utf16le(data)?.replace('\u{00ff}', "/")),
		0x50 => {
			if data.len() < 2 {
				return Err(Error::Malformed("short LZH Unix mode header".into()));
			}
			fields.mode = u16_le(data, 0);
		},
		0x54 => {
			if data.len() < 4 {
				return Err(Error::Malformed("short LZH Unix time header".into()));
			}
			fields.modified = u32_le(data, 0).map(i64::from);
		},
		_ => {},
	}
	Ok(())
}

fn decode_legacy_cstr(bytes: &[u8]) -> String {
	let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
	let slice = &bytes[..end];
	std::str::from_utf8(slice).map_or_else(|_| decode_latin1(slice), str::to_owned)
}
