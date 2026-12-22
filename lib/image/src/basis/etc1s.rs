//! ETC1S, Basis Universal's supercompressed ETC1 subset (`BasisLZ` in KTX2):
//! canonical Huffman tables sent as code lengths, an endpoint codebook of
//! delta-coded 5-bit colors and intensity tables (optionally grayscale), a
//! selector codebook (raw or XOR-delta coded), and slices whose blocks
//! pick an endpoint by prediction (left, upper, upper-left, runs of the
//! previous predictions, or a delta) and a selector directly, from a
//! move-to-front history, or by repeating the last one in runs. Each
//! block then decodes as an ETC1 block with both halves alike. An alpha
//! slice decodes the same way, its green channel becoming alpha.

use aiden_color::Rgba8;

use crate::{Error, malformed};

/// Bits the fast Huffman lookup resolves at once.
const FAST_BITS: u32 = 10;
/// The longest Huffman code, in bits.
const MAX_CODE: u32 = 16;
/// Code-length codes in the order their lengths are sent.
const CODE_LENGTH_ORDER: [u8; 21] =
	[17, 18, 19, 20, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15, 16];
/// The endpoint-prediction symbol that repeats the previous one.
const REPEAT_PREDICTION: u32 = 256;
/// The selector-history run symbol that sends its length as a VLC.
const LONG_RUN: u32 = 63;
/// The shortest selector-history run.
const MIN_RUN: u32 = 3;
/// ETC1's intensity modifiers, by table, in selector order.
const INTENSITIES: [[i16; 4]; 8] = [
	[-8, -2, 2, 8],
	[-17, -5, 5, 17],
	[-29, -9, 9, 29],
	[-42, -13, 13, 42],
	[-60, -18, 18, 60],
	[-80, -24, 24, 80],
	[-106, -33, 33, 106],
	[-183, -47, 47, 183],
];

/// The bits of a buffer, read low to high; reads past the end see zeros
/// (as the reference decoder's do) and are caught by [`Reader::finish`].
struct Reader<'a> {
	/// The buffer.
	data:  &'a [u8],
	/// The next byte to load.
	next:  usize,
	/// Loaded, unread bits.
	buf:   u64,
	/// How many bits `buf` holds.
	count: u32,
	/// Bits consumed so far.
	used:  u64,
}

impl<'a> Reader<'a> {
	/// A reader at the start of `data`.
	const fn new(data: &'a [u8]) -> Self {
		Self { data, next: 0, buf: 0, count: 0, used: 0 }
	}

	/// Loads bytes until at least 33 bits are buffered.
	fn fill(&mut self) {
		while self.count <= 32 {
			let byte = self.data.get(self.next).copied().unwrap_or(0);
			self.next = self.next.saturating_add(1);
			self.buf |= u64::from(byte) << self.count;
			self.count += 8;
		}
	}

	/// The next `n` (at most 32) bits without consuming them.
	#[expect(clippy::cast_possible_truncation, reason = "masked to at most 32 bits")]
	fn peek(&mut self, n: u32) -> u32 {
		self.fill();
		(self.buf & ((1u64 << n) - 1)) as u32
	}

	/// Consumes `n` peeked bits.
	fn skip(&mut self, n: u32) {
		self.buf >>= n;
		self.count -= n;
		self.used += u64::from(n);
	}

	/// The next `n` (at most 32) bits.
	fn bits(&mut self, n: u32) -> u32 {
		let value = self.peek(n);
		self.skip(n);
		value
	}

	/// A variable-length number: chunks of `chunk` bits, low first, each
	/// followed by a bit saying whether another comes (up to 32 bits).
	fn vlc(&mut self, chunk: u32) -> u32 {
		let mut value = 0u32;
		let mut shift = 0;
		loop {
			let bits = self.bits(chunk + 1);
			value |= (bits & ((1 << chunk) - 1)) << shift;
			shift += chunk;
			if bits >> chunk == 0 || shift >= 32 {
				return value;
			}
		}
	}

	/// Fails when the reads ran past the end of the data.
	fn finish(&self) -> Result<(), Error> {
		if self.used > (self.data.len() as u64) * 8 {
			return Err(malformed(aiden_i18n::tr!("error.etc1s_data_is_truncated")));
		}
		Ok(())
	}
}

/// A canonical Huffman code, read least significant bit first.
struct Huffman {
	/// `len << 16 | symbol` by the next [`FAST_BITS`] bits (0: a longer
	/// code).
	fast:    Vec<u32>,
	/// Codes per length.
	counts:  [u16; MAX_CODE as usize + 1],
	/// Symbols ordered by code length, then value.
	symbols: Vec<u16>,
}

impl Huffman {
	/// The code with `lengths[symbol]` bits per symbol (0: unused). The
	/// code must be complete, or a single symbol.
	fn new(lengths: &[u8]) -> Result<Self, Error> {
		let invalid = || malformed(aiden_i18n::tr!("error.invalid_etc1s_huffman_table"));
		let mut counts = [0u16; MAX_CODE as usize + 1];
		for &len in lengths {
			let count = counts.get_mut(usize::from(len)).ok_or_else(invalid)?;
			*count += 1;
		}
		counts[0] = 0;
		let used: u32 = counts.iter().map(|&n| u32::from(n)).sum();
		let kraft: u64 = (1..=MAX_CODE)
			.map(|len| u64::from(counts[len as usize]) << (MAX_CODE - len))
			.sum();
		if used != 1 && kraft != 1 << MAX_CODE {
			return Err(invalid());
		}
		// The first code of each length, and where its symbols start.
		let mut next = [0u32; MAX_CODE as usize + 1];
		let mut offsets = [0usize; MAX_CODE as usize + 1];
		let (mut code, mut offset) = (0u32, 0usize);
		for len in 1..=MAX_CODE as usize {
			next[len] = code;
			offsets[len] = offset;
			code = (code + u32::from(counts[len])) << 1;
			offset += usize::from(counts[len]);
		}
		let mut symbols = vec![0u16; offset];
		let mut fast = vec![0u32; 1 << FAST_BITS];
		for (symbol, &len) in lengths.iter().enumerate() {
			let (bits, len) = (u32::from(len), usize::from(len));
			if len == 0 {
				continue;
			}
			let symbol = u16::try_from(symbol).map_err(|_| invalid())?;
			symbols[offsets[len]] = symbol;
			offsets[len] += 1;
			let code = next[len];
			next[len] += 1;
			if bits <= FAST_BITS {
				let mut reversed = code.reverse_bits() >> (32 - bits);
				while reversed < 1 << FAST_BITS {
					fast[reversed as usize] = bits << 16 | u32::from(symbol);
					reversed += 1 << bits;
				}
			}
		}
		Ok(Self { fast, counts, symbols })
	}

	/// Decodes the next symbol from `reader`.
	fn decode(&self, reader: &mut Reader<'_>) -> Result<u32, Error> {
		let bits = reader.peek(MAX_CODE);
		let entry = self.fast[(bits & ((1 << FAST_BITS) - 1)) as usize];
		if entry != 0 {
			reader.skip(entry >> 16);
			return Ok(entry & 0xffff);
		}
		// Longer codes, one bit at a time (the first bit read is the code's
		// most significant).
		let (mut code, mut first, mut index) = (0u32, 0u32, 0usize);
		for len in 1..=MAX_CODE {
			code |= (bits >> (len - 1)) & 1;
			let count = u32::from(self.counts[len as usize]);
			if code < first + count {
				reader.skip(len);
				let symbol = self.symbols.get(index + (code - first) as usize);
				return symbol
					.map(|&s| u32::from(s))
					.ok_or_else(|| malformed(aiden_i18n::tr!("error.invalid_etc1s_huffman_code")));
			}
			index += count as usize;
			first = (first + count) << 1;
			code <<= 1;
		}
		Err(malformed(aiden_i18n::tr!("error.invalid_etc1s_huffman_code")))
	}

	/// Reads a table: its symbol count, the code-length code's lengths, then
	/// every symbol's code length with runs of zeros and repeats. `None` for
	/// an empty table.
	fn read(reader: &mut Reader<'_>) -> Result<Option<Self>, Error> {
		let invalid = || malformed(aiden_i18n::tr!("error.invalid_etc1s_huffman_table"));
		let total = reader.bits(14) as usize;
		if total == 0 {
			return Ok(None);
		}
		let sent = reader.bits(5) as usize;
		if !(1..=CODE_LENGTH_ORDER.len()).contains(&sent) {
			return Err(invalid());
		}
		let mut code_lengths = [0u8; 21];
		for &code in &CODE_LENGTH_ORDER[..sent] {
			code_lengths[usize::from(code)] = u8::try_from(reader.bits(3)).map_err(|_| invalid())?;
		}
		let code_lengths = Self::new(&code_lengths)?;
		let mut lengths = vec![0u8; total];
		let mut at = 0;
		while at < total {
			let code = code_lengths.decode(reader)?;
			match code {
				0..=16 => {
					lengths[at] = u8::try_from(code).map_err(|_| invalid())?;
					at += 1;
				},
				17 => at += reader.bits(3) as usize + 3,
				18 => at += reader.bits(7) as usize + 11,
				_ => {
					let run = if code == 19 {
						reader.bits(2) + 3
					} else {
						reader.bits(7) + 7
					};
					let previous = at.checked_sub(1).map_or_default(|i| lengths[i]);
					if previous == 0 {
						return Err(invalid());
					}
					for _ in 0..run {
						*lengths.get_mut(at).ok_or_else(invalid)? = previous;
						at += 1;
					}
				},
			}
		}
		if at != total {
			return Err(invalid());
		}
		Self::new(&lengths).map(Some)
	}

	/// [`Self::read`], failing on an empty table.
	fn read_used(reader: &mut Reader<'_>) -> Result<Self, Error> {
		Self::read(reader)?
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.empty_etc1s_huffman_table")))
	}
}

/// Decoded codebooks and the slice-decoding tables they share.
pub struct Codebooks {
	/// Each endpoint's four colors (one per selector value), opaque.
	endpoints:        Vec<[Rgba8; 4]>,
	/// Each selector's rows, 2 bits per texel from the low bits.
	selectors:        Vec<[u8; 4]>,
	/// Endpoint-prediction symbols.
	endpoint_pred:    Huffman,
	/// Endpoint index deltas.
	delta_endpoint:   Huffman,
	/// Selector indices, history references and the run symbol.
	selector:         Huffman,
	/// Selector-history run lengths.
	selector_run:     Huffman,
	/// Entries in the selector history.
	selector_history: usize,
}

impl Codebooks {
	/// Decodes the endpoint and selector codebooks (`endpoints` and
	/// `selectors` entries) and the Huffman tables slices use.
	pub fn new(
		endpoint_count: usize,
		endpoint_data: &[u8],
		selector_count: usize,
		selector_data: &[u8],
		table_data: &[u8],
	) -> Result<Self, Error> {
		if endpoint_count == 0 || selector_count == 0 {
			return Err(malformed(aiden_i18n::tr!("error.empty_etc1s_codebook")));
		}
		let endpoints = read_endpoints(endpoint_count, endpoint_data)?;
		let selectors = read_selectors(selector_count, selector_data)?;
		let mut reader = Reader::new(table_data);
		let endpoint_pred = Huffman::read_used(&mut reader)?;
		let delta_endpoint = Huffman::read_used(&mut reader)?;
		let selector = Huffman::read_used(&mut reader)?;
		let selector_run = Huffman::read_used(&mut reader)?;
		let selector_history = reader.bits(13) as usize;
		if selector_history == 0 {
			return Err(malformed(aiden_i18n::tr!("error.invalid_etc1s_selector_history_size")));
		}
		reader.finish()?;
		Ok(Self {
			endpoints,
			selectors,
			endpoint_pred,
			delta_endpoint,
			selector,
			selector_run,
			selector_history,
		})
	}

	/// Decodes a slice of `blocks_x × blocks_y` blocks into `out`, a
	/// `width`-wide image (blocks clipped at its right and bottom edges):
	/// its colors (opaque), or with `alpha` its green channel into alpha.
	pub fn slice(
		&self,
		data: &[u8],
		(blocks_x, blocks_y): (usize, usize),
		width: usize,
		alpha: bool,
		out: &mut [Rgba8],
	) -> Result<(), Error> {
		let corrupt = || malformed(aiden_i18n::tr!("error.corrupt_etc1s_slice"));
		let height = out.len() / width.max(1);
		let total_blocks = blocks_x.saturating_mul(blocks_y);
		let selector_count = self.selectors.len();
		let run_symbol = selector_count + self.selector_history;
		let mut reader = Reader::new(data);
		let mut history = History::new(self.selector_history);
		// Endpoint indices of the row above and of this row, and the
		// prediction bits even rows leave for the odd rows below them.
		let mut above = vec![0u16; blocks_x];
		let mut row = vec![0u16; blocks_x];
		let mut below_preds = vec![0u8; blocks_x];
		let (mut preds, mut last_preds, mut pred_repeat) = (0u32, 0u32, 0u32);
		let (mut previous, mut selector_run) = (0usize, 0usize);
		for block_y in 0..blocks_y {
			for block_x in 0..blocks_x {
				if block_x.is_multiple_of(2) {
					if block_y.is_multiple_of(2) {
						if pred_repeat > 0 {
							pred_repeat -= 1;
							preds = last_preds;
						} else {
							preds = self.endpoint_pred.decode(&mut reader)?;
							if preds == REPEAT_PREDICTION {
								// Later 2×2 groups repeat it too.
								pred_repeat = reader.vlc(4).wrapping_add(2);
								preds = last_preds;
							} else {
								last_preds = preds;
							}
						}
						below_preds[block_x] = (preds >> 4).to_le_bytes()[0];
					} else {
						preds = u32::from(below_preds[block_x]);
					}
				}
				let endpoint = match preds & 3 {
					0 if block_x > 0 => previous,
					1 if block_y > 0 => usize::from(above[block_x]),
					2 if block_x > 0 && block_y > 0 => usize::from(above[block_x - 1]),
					3 => {
						let index = self.delta_endpoint.decode(&mut reader)? as usize + previous;
						if index >= self.endpoints.len() {
							index - self.endpoints.len()
						} else {
							index
						}
					},
					_ => return Err(corrupt()),
				};
				preds >>= 2;
				let colors = self.endpoints.get(endpoint).ok_or_else(corrupt)?;
				row[block_x] = u16::try_from(endpoint).map_err(|_| corrupt())?;
				previous = endpoint;

				let symbol = if selector_run > 0 {
					selector_run -= 1;
					selector_count
				} else {
					let symbol = self.selector.decode(&mut reader)? as usize;
					if symbol == run_symbol {
						let mut run = self.selector_run.decode(&mut reader)?;
						if run == LONG_RUN {
							run = reader.vlc(7);
						}
						selector_run = run.wrapping_add(MIN_RUN) as usize;
						if selector_run > total_blocks {
							return Err(corrupt());
						}
						selector_run -= 1;
						selector_count
					} else {
						symbol
					}
				};
				let selector = if let Some(slot) = symbol.checked_sub(selector_count) {
					history.take(slot).ok_or_else(corrupt)?
				} else {
					history.add(symbol);
					symbol
				};
				let rows = self.selectors.get(selector).ok_or_else(corrupt)?;
				paint(out, width, height, (block_x * 4, block_y * 4), colors, *rows, alpha);
			}
			std::mem::swap(&mut above, &mut row);
		}
		reader.finish()
	}
}

/// Writes one block's texels at `(x, y)` of a `width × height` image.
fn paint(
	out: &mut [Rgba8],
	width: usize,
	height: usize,
	(x, y): (usize, usize),
	colors: &[Rgba8; 4],
	rows: [u8; 4],
	alpha: bool,
) {
	let cols = width.saturating_sub(x).min(4);
	for (dy, bits) in rows.into_iter().enumerate().take(height.saturating_sub(y)) {
		let at = (y + dy) * width + x;
		let Some(texels) = out.get_mut(at..at + cols) else {
			return;
		};
		for (dx, px) in texels.iter_mut().enumerate() {
			let color = colors[usize::from(bits >> (2 * dx)) & 3];
			if alpha {
				px.0[3] = color.0[1];
			} else {
				*px = color;
			}
		}
	}
}

/// The approximate move-to-front history of recent selectors.
struct History {
	/// Selector indices, most useful first (zeros to start).
	values: Vec<usize>,
	/// Where the next new selector goes.
	rover:  usize,
}

impl History {
	/// An empty history of `len` (at least 1) entries.
	fn new(len: usize) -> Self {
		Self { values: vec![0; len], rover: len / 2 }
	}

	/// Records a newly sent selector.
	fn add(&mut self, selector: usize) {
		if let Some(slot) = self.values.get_mut(self.rover) {
			*slot = selector;
		}
		self.rover += 1;
		if self.rover >= self.values.len() {
			self.rover = self.values.len() / 2;
		}
	}

	/// The selector at `slot`, moved halfway to the front.
	fn take(&mut self, slot: usize) -> Option<usize> {
		let selector = *self.values.get(slot)?;
		if slot != 0 {
			self.values.swap(slot / 2, slot);
		}
		Some(selector)
	}
}

/// Decodes `count` endpoints: their 3-bit intensity tables and 5-bit
/// colors, each delta-coded from the previous endpoint's, with Huffman
/// tables chosen by the previous color component's value.
fn read_endpoints(count: usize, data: &[u8]) -> Result<Vec<[Rgba8; 4]>, Error> {
	let mut reader = Reader::new(data);
	let color_models = [
		Huffman::read_used(&mut reader)?,
		Huffman::read_used(&mut reader)?,
		Huffman::read_used(&mut reader)?,
	];
	let intensity_model = Huffman::read_used(&mut reader)?;
	let gray = reader.bits(1) == 1;
	let mut endpoints = Vec::with_capacity(count.min(data.len().saturating_mul(8)));
	let mut color = [16u32; 3];
	let mut intensity = 0u32;
	for _ in 0..count {
		intensity = (intensity + intensity_model.decode(&mut reader)?) & 7;
		for c in &mut color[..if gray { 1 } else { 3 }] {
			let model = match *c {
				0..=9 => &color_models[0],
				10..=21 => &color_models[1],
				_ => &color_models[2],
			};
			*c = (*c + model.decode(&mut reader)?) & 31;
		}
		let [r, g, b] = if gray { [color[0]; 3] } else { color };
		endpoints.push(block_colors([r, g, b], intensity));
		reader.finish()?;
	}
	reader.finish()?;
	Ok(endpoints)
}

/// An ETC1S endpoint's four colors: the 5-bit color expanded to 8 bits
/// plus each of its intensity table's modifiers, clamped.
fn block_colors(color: [u32; 3], intensity: u32) -> [Rgba8; 4] {
	let modifiers = INTENSITIES[(intensity & 7) as usize];
	let base = color.map(|c| {
		let c = i16::try_from(c & 31).unwrap_or(0);
		c << 3 | c >> 2
	});
	modifiers.map(|m| {
		let [r, g, b] = base.map(|c| u8::try_from((c + m).clamp(0, 255)).unwrap_or(0));
		Rgba8([r, g, b, 255])
	})
}

/// Decodes `count` selectors: raw, or the first raw and each next one's
/// row bytes XOR-coded against the previous selector's.
fn read_selectors(count: usize, data: &[u8]) -> Result<Vec<[u8; 4]>, Error> {
	let mut reader = Reader::new(data);
	if reader.bits(1) == 1 || reader.bits(1) == 1 {
		return Err(malformed(aiden_i18n::tr!(
			"error.etc1s_global_selector_codebooks_are_not_supported"
		)));
	}
	let raw = reader.bits(1) == 1;
	let delta = if raw {
		None
	} else {
		Huffman::read(&mut reader)?
	};
	if !raw && delta.is_none() && count > 1 {
		return Err(malformed(aiden_i18n::tr!("error.empty_etc1s_huffman_table")));
	}
	let mut selectors = Vec::with_capacity(count.min(data.len().saturating_mul(8)));
	let mut rows = [0u8; 4];
	for index in 0..count {
		for row in &mut rows {
			*row = match (&delta, index) {
				(Some(model), 1..) => (model.decode(&mut reader)? ^ u32::from(*row)).to_le_bytes()[0],
				_ => reader.bits(8).to_le_bytes()[0],
			};
		}
		selectors.push(rows);
		reader.finish()?;
	}
	reader.finish()?;
	Ok(selectors)
}

/// Decodes the first image of KTX2 `BasisLZ` data.
///
/// `global` is the file's supercompression global data (codebooks, tables
/// and per-image slice locations), `level` level 0's bytes. The image is
/// level 0, layer 0, face 0, z 0 of a `width × height` texture (already
/// admitted), with its alpha slice when it has one.
pub fn ktx2_etc1s(
	global: &[u8],
	level: &[u8],
	width: u32,
	height: u32,
) -> Result<Vec<Rgba8>, Error> {
	let short = || malformed(aiden_i18n::tr!("error.truncated_basislz_global_data"));
	let u16_at = |at: usize| -> Result<usize, Error> {
		let bytes = global
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.ok_or_else(short)?;
		Ok(usize::from(u16::from_le_bytes(*bytes)))
	};
	let u32_at = |at: usize| -> Result<usize, Error> {
		let bytes = global
			.get(at..)
			.and_then(<[u8]>::first_chunk)
			.ok_or_else(short)?;
		usize::try_from(u32::from_le_bytes(*bytes)).map_err(|_| short())
	};
	let endpoint_count = u16_at(0)?;
	let selector_count = u16_at(2)?;
	let lengths = [u32_at(4)?, u32_at(8)?, u32_at(12)?, u32_at(16)?];
	// The image descriptors (20 bytes each) fill what the header, the
	// codebooks, the tables and the extended data leave.
	let descs = lengths
		.iter()
		.try_fold(global.len().checked_sub(20).ok_or_else(short)?, |left, &len| left.checked_sub(len))
		.ok_or_else(short)?;
	if descs == 0 || !descs.is_multiple_of(20) {
		return Err(malformed(aiden_i18n::tr!("error.invalid_basislz_image_descriptors")));
	}
	let [endpoint_len, selector_len, table_len, _] = lengths;
	let endpoints_at = 20 + descs;
	let selectors_at = endpoints_at + endpoint_len;
	let tables_at = selectors_at + selector_len;
	let codebooks = Codebooks::new(
		endpoint_count,
		&global[endpoints_at..selectors_at],
		selector_count,
		&global[selectors_at..tables_at],
		&global[tables_at..tables_at + table_len],
	)?;
	let slice = |at: usize| -> Result<Option<&[u8]>, Error> {
		let (offset, len) = (u32_at(at)?, u32_at(at + 4)?);
		if len == 0 {
			return Ok(None);
		}
		let end = offset.checked_add(len).ok_or_else(short)?;
		level
			.get(offset..end)
			.map(Some)
			.ok_or_else(|| malformed(aiden_i18n::tr!("error.basislz_slice_outside_the_level_data")))
	};
	let rgb = slice(24)?
		.ok_or_else(|| malformed(aiden_i18n::tr!("error.basislz_image_without_color_data")))?;
	let alpha = slice(32)?;
	let (w, h) = (width as usize, height as usize);
	let blocks = (w.div_ceil(4), h.div_ceil(4));
	let mut pixels = vec![Rgba8::TRANSPARENT; w.checked_mul(h).ok_or(Error::TooLarge)?];
	codebooks.slice(rgb, blocks, w, false, &mut pixels)?;
	if let Some(alpha) = alpha {
		codebooks.slice(alpha, blocks, w, true, &mut pixels)?;
	}
	Ok(pixels)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn symbols(lengths: &[u8], data: &[u8], n: usize) -> Vec<u32> {
		let code = Huffman::new(lengths).unwrap();
		let mut reader = Reader::new(data);
		(0..n).map(|_| code.decode(&mut reader).unwrap()).collect()
	}

	#[test]
	fn huffman_codes_are_canonical_and_read_low_bit_first() {
		// Codes 0, 10 and 11, sent first bit first: 10, 0, 11.
		assert_eq!(symbols(&[1, 2, 2], &[0b1_1001], 3), [1, 0, 2]);
		// Codes longer than the fast lookup: 1×12 (symbol 12), 1×11 0
		// (symbol 11), then 0 (symbol 0).
		let lengths = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 12];
		assert_eq!(symbols(&lengths, &[0xff, 0xff, 0x7f, 0x00], 3), [12, 11, 0]);
	}

	#[test]
	fn huffman_codes_must_be_complete_or_single() {
		assert!(Huffman::new(&[1, 1]).is_ok());
		assert_eq!(symbols(&[0, 3], &[0], 2), [1, 1]);
		assert!(Huffman::new(&[1, 2]).is_err());
		assert!(Huffman::new(&[1, 1, 1]).is_err());
		assert!(Huffman::new(&[0, 0]).is_err());
		assert!(Huffman::new(&[17, 1]).is_err());
		// A lone symbol's code is all zeros; other bits are no code.
		let code = Huffman::new(&[0, 2]).unwrap();
		assert!(code.decode(&mut Reader::new(&[0b11])).is_err());
	}

	#[test]
	fn reader_reads_vlcs_and_flags_overruns() {
		// 0x35 in 4-bit chunks: 0101 (more), then 0011 (last).
		let mut reader = Reader::new(&[0x75]);
		assert_eq!(reader.vlc(4), 0x35);
		assert!(reader.finish().is_err());
		let mut reader = Reader::new(&[0xa5, 0x01]);
		assert_eq!((reader.bits(4), reader.bits(5)), (0x5, 0x1a));
		assert!(reader.finish().is_ok());
		assert_eq!(reader.bits(8), 0);
		assert!(reader.finish().is_err());
	}

	#[test]
	fn endpoint_colors_add_clamped_modifiers() {
		let colors = block_colors([31, 0, 16], 0);
		assert_eq!(colors, [
			Rgba8([247, 0, 124, 255]),
			Rgba8([253, 0, 130, 255]),
			Rgba8([255, 2, 134, 255]),
			Rgba8([255, 8, 140, 255]),
		]);
		assert_eq!(block_colors([0, 0, 0], 7)[0], Rgba8([0, 0, 0, 255]));
	}

	#[test]
	fn selector_history_moves_used_entries_forward() {
		let mut history = History::new(4);
		history.add(7);
		history.add(9);
		// The rover wraps back to the middle, so 11 replaces 7.
		history.add(11);
		assert_eq!(history.values, [0, 0, 11, 9]);
		assert_eq!(history.take(3), Some(9));
		assert_eq!(history.values, [0, 9, 11, 0]);
		assert_eq!(history.take(0), Some(0));
		assert_eq!(history.take(4), None);
	}
}
