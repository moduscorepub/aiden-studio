//! Network packet captures (`.pcap`, `.pcapng`, `.cap`) as read-only SQLite
//! virtual tables ([`crate::format::PCAP`], module `pcap`).
//!
//! `CREATE VIRTUAL TABLE packets USING pcap('trace.pcapng')` reads classic
//! libpcap files (little- and big-endian, microsecond and nanosecond
//! timestamps) and PCAPNG files (Section Header, Interface Description with
//! `if_tsresol`, Enhanced Packet, Simple Packet, and Obsolete Packet blocks),
//! decoding link, network, transport, and common application headers into
//! seven queryable columns (`no`, `time`, `source`, `destination`, `protocol`,
//! `length`, `info`).

use std::{
	fmt::{self, Write as _},
	fs::File,
	io::Read as _,
	net::{Ipv4Addr, Ipv6Addr},
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{Array as _, ArrayRef, Float64Array, Int64Array, StringArray, UInt64Array};
use arrow_schema::{DataType, Field, Fields};

use crate::table::{Batches, Error, Statistics, Table};

/// Maximum capture file size read into memory (256 MiB).
const MAX_FILE_BYTES: u64 = 256 << 20;

/// Maximum upfront buffer capacity allocated from file metadata (64 MiB).
const MAX_PREALLOC_BYTES: usize = 64 << 20;

/// Maximum packets materialized from a single capture file.
const MAX_PACKETS: usize = 5_000_000;

/// Maximum PCAPNG interfaces accepted in one section.
const MAX_INTERFACES: usize = 65_536;

/// Maximum stacked 802.1Q / 802.1ad VLAN tags stripped from an Ethernet frame.
const MAX_VLAN_TAGS: usize = 8;

/// Maximum `IPv6` extension header hops walked before stopping.
const MAX_IPV6_EXT_HOPS: usize = 8;

/// Maximum DNS compression pointer jumps allowed while decoding a QNAME.
const MAX_DNS_POINTER_HOPS: usize = 16;

/// Maximum length of a decoded `info` summary string.
const MAX_INFO_LEN: usize = 256;

/// Rows per chunk for statistics and pruning.
const CHUNK_ROWS: usize = 4096;

// Link-layer header types (`DLT_*` / `LINKTYPE_*`).
const LINKTYPE_NULL: u32 = 0;
const LINKTYPE_ETHERNET: u32 = 1;
const LINKTYPE_RAW: u32 = 101;
const LINKTYPE_LINUX_SLL: u32 = 113;
const LINKTYPE_IPV4: u32 = 228;
const LINKTYPE_IPV6: u32 = 229;
const LINKTYPE_LINUX_SLL2: u32 = 276;

// EtherTypes.
const ETHERTYPE_IPV4: u16 = 0x0800;
const ETHERTYPE_ARP: u16 = 0x0806;
const ETHERTYPE_VLAN: u16 = 0x8100;
const ETHERTYPE_IPV6: u16 = 0x86dd;
const ETHERTYPE_QINQ: u16 = 0x88a8;
const ETHERTYPE_VLAN_ALT: u16 = 0x9100;

// PCAPNG block types.
const BLOCK_SHB: u32 = 0x0a0d_0d0a;
const BLOCK_IDB: u32 = 1;
const BLOCK_OPB: u32 = 2;
const BLOCK_SPB: u32 = 3;
const BLOCK_EPB: u32 = 6;

/// Format-specific error wrapped inside [`Error::Format`].
#[derive(Debug)]
struct PcapError(String);

impl PcapError {
	fn new(msg: impl Into<String>) -> Self {
		Self(msg.into())
	}
}

impl fmt::Display for PcapError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

impl std::error::Error for PcapError {}

fn format_err(path: &Path, err: PcapError) -> Error {
	Error::Format { path: path.to_owned(), format: "PCAP", source: Box::new(err) }
}

/// Opens a `.pcap`, `.pcapng`, or `.cap` capture file as a [`Table`].
///
/// Takes no options.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	if let Some((name, _)) = options.first() {
		return Err(Error::Usage(format!("pcap takes no option '{name}'")));
	}
	let _span = tracing::debug_span!("pcap_open", path = %path.display()).entered();
	let bytes = read_file_bytes(path)?;
	let rows = parse_capture(&bytes).map_err(|e| format_err(path, e))?;
	Ok(Arc::new(PcapTable::from_rows(path, rows)))
}

fn read_file_bytes(path: &Path) -> Result<Vec<u8>, Error> {
	let io = |source| Error::Io { path: path.to_owned(), source };
	let file = File::open(path).map_err(io)?;
	let meta_len = file.metadata().map_err(io)?.len();
	if meta_len > MAX_FILE_BYTES {
		return Err(format_err(
			path,
			PcapError::new(format!("file exceeds maximum supported size ({MAX_FILE_BYTES} bytes)")),
		));
	}
	let cap = usize::try_from(meta_len)
		.unwrap_or(MAX_PREALLOC_BYTES)
		.min(MAX_PREALLOC_BYTES);
	let mut bytes = Vec::with_capacity(cap);
	file
		.take(MAX_FILE_BYTES + 1)
		.read_to_end(&mut bytes)
		.map_err(io)?;
	if bytes.len() as u64 > MAX_FILE_BYTES {
		return Err(format_err(
			path,
			PcapError::new(format!("file exceeds maximum supported size ({MAX_FILE_BYTES} bytes)")),
		));
	}
	Ok(bytes)
}

// ------------------------------------------------------------------ Table impl

struct PacketRow {
	no:          i64,
	time:        Option<f64>,
	source:      String,
	destination: String,
	protocol:    String,
	length:      i64,
	info:        String,
}

#[derive(Debug)]
struct PcapTable {
	path:    PathBuf,
	fields:  Fields,
	columns: Vec<ArrayRef>,
	chunks:  Vec<Range<u64>>,
	stats:   Vec<(ArrayRef, ArrayRef, UInt64Array)>,
	sizes:   Vec<u64>,
}

impl PcapTable {
	fn from_rows(path: &Path, rows: Vec<PacketRow>) -> Self {
		let fields = Fields::from(vec![
			Arc::new(Field::new("no", DataType::Int64, false)),
			Arc::new(Field::new("time", DataType::Float64, true)),
			Arc::new(Field::new("source", DataType::Utf8, false)),
			Arc::new(Field::new("destination", DataType::Utf8, false)),
			Arc::new(Field::new("protocol", DataType::Utf8, false)),
			Arc::new(Field::new("length", DataType::Int64, false)),
			Arc::new(Field::new("info", DataType::Utf8, false)),
		]);

		let num_rows = rows.len();
		let mut chunks = Vec::new();
		let mut start = 0_usize;
		while start < num_rows {
			let end = (start + CHUNK_ROWS).min(num_rows);
			chunks.push(start as u64..end as u64);
			start = end;
		}

		let mut nos = Vec::with_capacity(num_rows);
		let mut times = Vec::with_capacity(num_rows);
		let mut sources = Vec::with_capacity(num_rows);
		let mut destinations = Vec::with_capacity(num_rows);
		let mut protocols = Vec::with_capacity(num_rows);
		let mut lengths = Vec::with_capacity(num_rows);
		let mut infos = Vec::with_capacity(num_rows);

		for row in rows {
			nos.push(row.no);
			times.push(row.time);
			sources.push(row.source);
			destinations.push(row.destination);
			protocols.push(row.protocol);
			lengths.push(row.length);
			infos.push(row.info);
		}

		let no_arr = Int64Array::from(nos);
		let time_arr = Float64Array::from(times);
		let src_arr = StringArray::from(sources);
		let dst_arr = StringArray::from(destinations);
		let proto_arr = StringArray::from(protocols);
		let len_arr = Int64Array::from(lengths);
		let info_arr = StringArray::from(infos);

		let stats = vec![
			int_stats(&no_arr, &chunks),
			float_stats(&time_arr, &chunks),
			string_stats(&src_arr, &chunks),
			string_stats(&dst_arr, &chunks),
			string_stats(&proto_arr, &chunks),
			int_stats(&len_arr, &chunks),
			string_stats(&info_arr, &chunks),
		];

		let columns: Vec<ArrayRef> = vec![
			Arc::new(no_arr),
			Arc::new(time_arr),
			Arc::new(src_arr),
			Arc::new(dst_arr),
			Arc::new(proto_arr),
			Arc::new(len_arr),
			Arc::new(info_arr),
		];
		let sizes = columns
			.iter()
			.map(|c| c.get_array_memory_size() as u64)
			.collect();

		Self { path: path.to_owned(), fields, columns, chunks, stats, sizes }
	}
}

impl Table for PcapTable {
	fn path(&self) -> &Path {
		&self.path
	}

	fn fields(&self) -> &Fields {
		&self.fields
	}

	fn chunks(&self) -> &[Range<u64>] {
		&self.chunks
	}

	fn statistics(&self, column: usize) -> Option<Statistics> {
		if self.chunks.is_empty() {
			return None;
		}
		let (mins, maxes, nulls) = self.stats.get(column)?;
		Some(Statistics {
			mins:  Arc::clone(mins),
			maxes: Arc::clone(maxes),
			nulls: Some(nulls.clone()),
		})
	}

	fn size(&self, column: usize) -> u64 {
		self.sizes.get(column).copied().unwrap_or(0)
	}

	fn read(&self, column: usize, rows: &[Range<u64>], batch: usize) -> Result<Batches, Error> {
		let Some(array) = self.columns.get(column).cloned() else {
			return Err(Error::Changed(self.path.clone()));
		};
		let batch = batch.max(1);
		let mut slices = Vec::new();
		for range in rows {
			let mut start = usize::try_from(range.start).unwrap_or_else(|_| array.len());
			let end = usize::try_from(range.end)
				.unwrap_or_else(|_| array.len())
				.min(array.len());
			while start < end {
				let len = (end - start).min(batch);
				slices.push(Ok(array.slice(start, len)));
				start += len;
			}
		}
		Ok(Box::new(slices.into_iter()))
	}
}

fn int_stats(array: &Int64Array, chunks: &[Range<u64>]) -> (ArrayRef, ArrayRef, UInt64Array) {
	let mut mins = Vec::with_capacity(chunks.len());
	let mut maxes = Vec::with_capacity(chunks.len());
	let mut nulls = Vec::with_capacity(chunks.len());
	for chunk in chunks {
		let mut min: Option<i64> = None;
		let mut max: Option<i64> = None;
		let mut n = 0_u64;
		for row in chunk.start as usize..chunk.end as usize {
			if array.is_null(row) {
				n += 1;
			} else {
				let v = array.value(row);
				min = Some(min.map_or(v, |m| m.min(v)));
				max = Some(max.map_or(v, |m| m.max(v)));
			}
		}
		mins.push(min);
		maxes.push(max);
		nulls.push(n);
	}
	(Arc::new(Int64Array::from(mins)), Arc::new(Int64Array::from(maxes)), UInt64Array::from(nulls))
}

fn float_stats(array: &Float64Array, chunks: &[Range<u64>]) -> (ArrayRef, ArrayRef, UInt64Array) {
	let mut mins = Vec::with_capacity(chunks.len());
	let mut maxes = Vec::with_capacity(chunks.len());
	let mut nulls = Vec::with_capacity(chunks.len());
	for chunk in chunks {
		let mut min: Option<f64> = None;
		let mut max: Option<f64> = None;
		let mut n = 0_u64;
		for row in chunk.start as usize..chunk.end as usize {
			if array.is_null(row) {
				n += 1;
			} else {
				let v = array.value(row);
				if v.is_nan() {
					continue;
				}
				min = Some(min.map_or(v, |m| m.min(v)));
				max = Some(max.map_or(v, |m| m.max(v)));
			}
		}
		mins.push(min);
		maxes.push(max);
		nulls.push(n);
	}
	(
		Arc::new(Float64Array::from(mins)),
		Arc::new(Float64Array::from(maxes)),
		UInt64Array::from(nulls),
	)
}

fn string_stats(array: &StringArray, chunks: &[Range<u64>]) -> (ArrayRef, ArrayRef, UInt64Array) {
	let mut mins: Vec<Option<&str>> = Vec::with_capacity(chunks.len());
	let mut maxes: Vec<Option<&str>> = Vec::with_capacity(chunks.len());
	let mut nulls = Vec::with_capacity(chunks.len());
	for chunk in chunks {
		let mut min: Option<&str> = None;
		let mut max: Option<&str> = None;
		let mut n = 0_u64;
		for row in chunk.start as usize..chunk.end as usize {
			if array.is_null(row) {
				n += 1;
			} else {
				let v = array.value(row);
				min = Some(min.map_or(v, |m| m.min(v)));
				max = Some(max.map_or(v, |m| m.max(v)));
			}
		}
		mins.push(min);
		maxes.push(max);
		nulls.push(n);
	}
	(Arc::new(StringArray::from(mins)), Arc::new(StringArray::from(maxes)), UInt64Array::from(nulls))
}

// ------------------------------------------------------- Capture container

#[derive(Clone, Copy)]
enum Endian {
	Little,
	Big,
}

impl Endian {
	const fn u16(self, bytes: [u8; 2]) -> u16 {
		match self {
			Self::Little => u16::from_le_bytes(bytes),
			Self::Big => u16::from_be_bytes(bytes),
		}
	}

	const fn u32(self, bytes: [u8; 4]) -> u32 {
		match self {
			Self::Little => u32::from_le_bytes(bytes),
			Self::Big => u32::from_be_bytes(bytes),
		}
	}
}

/// Exact split timestamp `(whole_seconds, fractional_seconds)` so subtracting
/// the first packet's epoch timestamp retains sub-microsecond precision.
#[derive(Clone, Copy)]
struct SplitTime {
	secs: i64,
	frac: f64,
}

impl SplitTime {
	const fn delta(self, origin: Self) -> f64 {
		(self.secs - origin.secs) as f64 + (self.frac - origin.frac)
	}
}

#[derive(Clone, Copy)]
enum TsRes {
	Decimal(u32),
	Binary(u32),
}

impl TsRes {
	fn from_if_tsresol(byte: u8) -> Self {
		if (byte & 0x80) == 0 {
			Self::Decimal(u32::from(byte).min(18))
		} else {
			Self::Binary(u32::from(byte & 0x7f).min(62))
		}
	}

	const fn to_split_time(self, raw: u64) -> SplitTime {
		match self {
			Self::Decimal(exp) => {
				let scale = 10_u64.pow(exp);
				let secs = (raw / scale) as i64;
				let rem = raw % scale;
				SplitTime { secs, frac: rem as f64 / scale as f64 }
			},
			Self::Binary(exp) => {
				let secs = (raw >> exp) as i64;
				let mask = (1_u64 << exp) - 1;
				let rem = raw & mask;
				SplitTime { secs, frac: rem as f64 / (1_u64 << exp) as f64 }
			},
		}
	}
}

fn parse_capture(bytes: &[u8]) -> Result<Vec<PacketRow>, PcapError> {
	if bytes.len() < 4 {
		return Err(PcapError::new("file is too short to be a PCAP or PCAPNG capture"));
	}
	match [bytes[0], bytes[1], bytes[2], bytes[3]] {
		[0xd4, 0xc3, 0xb2, 0xa1] => parse_classic_pcap(bytes, Endian::Little, 1_000_000.0),
		[0xa1, 0xb2, 0xc3, 0xd4] => parse_classic_pcap(bytes, Endian::Big, 1_000_000.0),
		[0x4d, 0x3c, 0xb2, 0xa1] => parse_classic_pcap(bytes, Endian::Little, 1_000_000_000.0),
		[0xa1, 0xb2, 0x3c, 0x4d] => parse_classic_pcap(bytes, Endian::Big, 1_000_000_000.0),
		[0x0a, 0x0d, 0x0d, 0x0a] => parse_pcapng(bytes),
		_ => Err(PcapError::new("unrecognized PCAP or PCAPNG magic header")),
	}
}

fn parse_classic_pcap(
	bytes: &[u8],
	endian: Endian,
	subsec_divisor: f64,
) -> Result<Vec<PacketRow>, PcapError> {
	if bytes.len() < 24 {
		return Err(PcapError::new("truncated classic PCAP global header"));
	}
	let linktype = endian.u32([bytes[20], bytes[21], bytes[22], bytes[23]]) & 0x0fff_ffff;

	let mut rows = Vec::new();
	let mut origin: Option<SplitTime> = None;
	let mut pos = 24_usize;

	while pos < bytes.len() {
		if rows.len() >= MAX_PACKETS {
			return Err(PcapError::new("capture exceeds maximum packet count"));
		}
		let hdr = bytes
			.get(pos..pos + 16)
			.ok_or_else(|| PcapError::new("truncated PCAP packet record header"))?;
		let ts_sec = endian.u32([hdr[0], hdr[1], hdr[2], hdr[3]]);
		let ts_subsec = endian.u32([hdr[4], hdr[5], hdr[6], hdr[7]]);
		let incl_len = endian.u32([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
		let orig_len = endian.u32([hdr[12], hdr[13], hdr[14], hdr[15]]);
		pos += 16;

		let pkt_end = pos
			.checked_add(incl_len)
			.ok_or_else(|| PcapError::new("PCAP packet length overflow"))?;
		let payload = bytes
			.get(pos..pkt_end)
			.ok_or_else(|| PcapError::new("truncated PCAP packet payload"))?;
		pos = pkt_end;

		let ts = SplitTime { secs: i64::from(ts_sec), frac: f64::from(ts_subsec) / subsec_divisor };
		let base = *origin.get_or_insert(ts);
		let rel_time = ts.delta(base);

		let no = (rows.len() + 1) as i64;
		rows.push(decode_packet_row(no, Some(rel_time), linktype, orig_len, payload));
	}

	Ok(rows)
}

#[derive(Clone, Copy)]
struct InterfaceInfo {
	link_type: u32,
	snaplen:   usize,
	ts_res:    TsRes,
}

fn parse_pcapng(bytes: &[u8]) -> Result<Vec<PacketRow>, PcapError> {
	let mut rows = Vec::new();
	let mut origin: Option<SplitTime> = None;
	let mut endian = Endian::Little;
	let mut interfaces: Vec<InterfaceInfo> = Vec::new();
	let mut pos = 0_usize;

	while pos < bytes.len() {
		let lead = bytes
			.get(pos..pos + 8)
			.ok_or_else(|| PcapError::new("truncated PCAPNG block header"))?;

		// Section Header Block (0x0A0D0D0A is palindromic across endianness).
		if lead[0..4] == [0x0a, 0x0d, 0x0d, 0x0a] {
			let bom = bytes
				.get(pos + 8..pos + 12)
				.ok_or_else(|| PcapError::new("truncated PCAPNG section header block"))?;
			endian = match [bom[0], bom[1], bom[2], bom[3]] {
				[0x4d, 0x3c, 0x2b, 0x1a] => Endian::Little,
				[0x1a, 0x2b, 0x3c, 0x4d] => Endian::Big,
				_ => return Err(PcapError::new("invalid PCAPNG byte-order magic")),
			};
			interfaces.clear();
		}

		let block_type = endian.u32([lead[0], lead[1], lead[2], lead[3]]);
		let total_len = endian.u32([lead[4], lead[5], lead[6], lead[7]]) as usize;
		if total_len < 12 || !total_len.is_multiple_of(4) {
			return Err(PcapError::new("invalid PCAPNG block total length"));
		}
		let block_end = pos
			.checked_add(total_len)
			.ok_or_else(|| PcapError::new("PCAPNG block length overflow"))?;
		let block = bytes
			.get(pos..block_end)
			.ok_or_else(|| PcapError::new("truncated PCAPNG block"))?;
		let trail_len = endian.u32([
			block[total_len - 4],
			block[total_len - 3],
			block[total_len - 2],
			block[total_len - 1],
		]) as usize;
		if trail_len != total_len {
			return Err(PcapError::new("mismatched PCAPNG trailing block length"));
		}
		let body = &block[8..total_len - 4];

		match block_type {
			BLOCK_SHB => {
				if body.len() < 16 {
					return Err(PcapError::new("truncated PCAPNG section header body"));
				}
			},
			BLOCK_IDB => {
				if body.len() < 8 {
					return Err(PcapError::new("truncated PCAPNG interface description block"));
				}
				if interfaces.len() >= MAX_INTERFACES {
					return Err(PcapError::new("PCAPNG interface count exceeds limit"));
				}
				let link_type = u32::from(endian.u16([body[0], body[1]]));
				let snaplen = endian.u32([body[4], body[5], body[6], body[7]]) as usize;
				let ts_res = parse_idb_tsresol(&body[8..], endian);
				interfaces.push(InterfaceInfo { link_type, snaplen, ts_res });
			},
			BLOCK_EPB => {
				if rows.len() >= MAX_PACKETS {
					return Err(PcapError::new("capture exceeds maximum packet count"));
				}
				if body.len() < 20 {
					return Err(PcapError::new("truncated PCAPNG enhanced packet block"));
				}
				let iface_id = endian.u32([body[0], body[1], body[2], body[3]]) as usize;
				let iface = interfaces
					.get(iface_id)
					.copied()
					.ok_or_else(|| PcapError::new("PCAPNG packet references unknown interface"))?;
				let ts_high = endian.u32([body[4], body[5], body[6], body[7]]);
				let ts_low = endian.u32([body[8], body[9], body[10], body[11]]);
				let cap_len = endian.u32([body[12], body[13], body[14], body[15]]) as usize;
				let orig_len = endian.u32([body[16], body[17], body[18], body[19]]);
				let pkt_end = 20_usize
					.checked_add(cap_len)
					.ok_or_else(|| PcapError::new("PCAPNG packet length overflow"))?;
				let payload = body
					.get(20..pkt_end)
					.ok_or_else(|| PcapError::new("truncated PCAPNG enhanced packet payload"))?;
				let raw_ts = (u64::from(ts_high) << 32) | u64::from(ts_low);
				let ts = iface.ts_res.to_split_time(raw_ts);
				let base = *origin.get_or_insert(ts);
				let no = (rows.len() + 1) as i64;
				rows.push(decode_packet_row(
					no,
					Some(ts.delta(base)),
					iface.link_type,
					orig_len,
					payload,
				));
			},
			BLOCK_SPB => {
				if rows.len() >= MAX_PACKETS {
					return Err(PcapError::new("capture exceeds maximum packet count"));
				}
				if body.len() < 4 {
					return Err(PcapError::new("truncated PCAPNG simple packet block"));
				}
				let iface = interfaces
					.first()
					.copied()
					.ok_or_else(|| PcapError::new("PCAPNG simple packet block has no interface"))?;
				let orig_len = endian.u32([body[0], body[1], body[2], body[3]]);
				let mut cap_len = (orig_len as usize).min(body.len() - 4);
				if iface.snaplen > 0 {
					cap_len = cap_len.min(iface.snaplen);
				}
				let payload = &body[4..4 + cap_len];
				let no = (rows.len() + 1) as i64;
				rows.push(decode_packet_row(no, None, iface.link_type, orig_len, payload));
			},
			BLOCK_OPB => {
				if rows.len() >= MAX_PACKETS {
					return Err(PcapError::new("capture exceeds maximum packet count"));
				}
				if body.len() < 20 {
					return Err(PcapError::new("truncated PCAPNG obsolete packet block"));
				}
				let iface_id = usize::from(endian.u16([body[0], body[1]]));
				let iface = interfaces
					.get(iface_id)
					.copied()
					.ok_or_else(|| PcapError::new("PCAPNG packet references unknown interface"))?;
				let ts_high = endian.u32([body[4], body[5], body[6], body[7]]);
				let ts_low = endian.u32([body[8], body[9], body[10], body[11]]);
				let cap_len = endian.u32([body[12], body[13], body[14], body[15]]) as usize;
				let orig_len = endian.u32([body[16], body[17], body[18], body[19]]);
				let pkt_end = 20_usize
					.checked_add(cap_len)
					.ok_or_else(|| PcapError::new("PCAPNG packet length overflow"))?;
				let payload = body
					.get(20..pkt_end)
					.ok_or_else(|| PcapError::new("truncated PCAPNG obsolete packet payload"))?;
				let raw_ts = (u64::from(ts_high) << 32) | u64::from(ts_low);
				let ts = iface.ts_res.to_split_time(raw_ts);
				let base = *origin.get_or_insert(ts);
				let no = (rows.len() + 1) as i64;
				rows.push(decode_packet_row(
					no,
					Some(ts.delta(base)),
					iface.link_type,
					orig_len,
					payload,
				));
			},
			_ => {},
		}

		pos = block_end;
	}

	Ok(rows)
}

fn parse_idb_tsresol(opts: &[u8], endian: Endian) -> TsRes {
	let mut pos = 0_usize;
	while pos + 4 <= opts.len() {
		let code = endian.u16([opts[pos], opts[pos + 1]]);
		let len = usize::from(endian.u16([opts[pos + 2], opts[pos + 3]]));
		pos += 4;
		if code == 0 {
			break;
		}
		let Some(val) = opts.get(pos..pos + len) else {
			break;
		};
		if code == 9 && !val.is_empty() {
			return TsRes::from_if_tsresol(val[0]);
		}
		let padded = (len + 3) & !3;
		let Some(next) = pos.checked_add(padded) else {
			break;
		};
		pos = next;
	}
	TsRes::Decimal(6)
}

// ------------------------------------------------------ Packet summary decoder

struct DecodedPacket {
	source:      String,
	destination: String,
	protocol:    String,
	info:        String,
}

fn decode_packet_row(
	no: i64,
	time: Option<f64>,
	linktype: u32,
	orig_len: u32,
	payload: &[u8],
) -> PacketRow {
	let mut dec = decode_link_layer(linktype, payload);
	if dec.info.len() > MAX_INFO_LEN {
		let mut cut = MAX_INFO_LEN;
		while cut > 0 && !dec.info.is_char_boundary(cut) {
			cut -= 1;
		}
		dec.info.truncate(cut);
	}
	PacketRow {
		no,
		time,
		source: dec.source,
		destination: dec.destination,
		protocol: dec.protocol,
		length: i64::from(orig_len),
		info: dec.info,
	}
}

fn decode_link_layer(linktype: u32, data: &[u8]) -> DecodedPacket {
	match linktype {
		LINKTYPE_ETHERNET => decode_ethernet(data),
		LINKTYPE_NULL => decode_bsd_null(data),
		LINKTYPE_RAW => decode_raw_ip(data),
		LINKTYPE_IPV4 => decode_ipv4(data),
		LINKTYPE_IPV6 => decode_ipv6(data),
		LINKTYPE_LINUX_SLL => decode_linux_sll(data),
		LINKTYPE_LINUX_SLL2 => decode_linux_sll2(data),
		_ => DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    format!("LINK({linktype})"),
			info:        format!("{} bytes", data.len()),
		},
	}
}

fn decode_ethernet(data: &[u8]) -> DecodedPacket {
	if data.len() < 14 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("Ethernet"),
			info:        format!("Truncated Ethernet frame ({} bytes)", data.len()),
		};
	}
	let dst_mac = format_mac(&data[0..6]);
	let src_mac = format_mac(&data[6..12]);
	let mut ethertype = u16::from_be_bytes([data[12], data[13]]);
	let mut offset = 14_usize;

	let mut tags = 0_usize;
	while matches!(ethertype, ETHERTYPE_VLAN | ETHERTYPE_QINQ | ETHERTYPE_VLAN_ALT)
		&& tags < MAX_VLAN_TAGS
		&& offset + 4 <= data.len()
	{
		ethertype = u16::from_be_bytes([data[offset + 2], data[offset + 3]]);
		offset += 4;
		tags += 1;
	}

	let inner = &data[offset..];
	decode_ethertype(ethertype, inner, src_mac, dst_mac)
}

fn decode_bsd_null(data: &[u8]) -> DecodedPacket {
	if data.len() < 4 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("Loopback"),
			info:        format!("Truncated loopback frame ({} bytes)", data.len()),
		};
	}
	let fam_le = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
	let fam_be = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
	let body = &data[4..];
	if fam_le == 2 || fam_be == 2 {
		decode_ipv4(body)
	} else if matches!(fam_le, 10 | 24 | 28 | 30) || matches!(fam_be, 10 | 24 | 28 | 30) {
		decode_ipv6(body)
	} else {
		DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("Loopback"),
			info:        format!("Family {fam_le} ({} bytes)", body.len()),
		}
	}
}

fn decode_raw_ip(data: &[u8]) -> DecodedPacket {
	match data.first().map(|b| b >> 4) {
		Some(4) => decode_ipv4(data),
		Some(6) => decode_ipv6(data),
		_ => DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("RawIP"),
			info:        format!("{} bytes", data.len()),
		},
	}
}

fn decode_linux_sll(data: &[u8]) -> DecodedPacket {
	if data.len() < 16 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("SLL"),
			info:        format!("Truncated SLL frame ({} bytes)", data.len()),
		};
	}
	let proto = u16::from_be_bytes([data[14], data[15]]);
	decode_ethertype(proto, &data[16..], String::new(), String::new())
}

fn decode_linux_sll2(data: &[u8]) -> DecodedPacket {
	if data.len() < 20 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("SLL2"),
			info:        format!("Truncated SLL2 frame ({} bytes)", data.len()),
		};
	}
	let proto = u16::from_be_bytes([data[0], data[1]]);
	decode_ethertype(proto, &data[20..], String::new(), String::new())
}

fn decode_ethertype(
	ethertype: u16,
	payload: &[u8],
	src_fallback: String,
	dst_fallback: String,
) -> DecodedPacket {
	match ethertype {
		ETHERTYPE_IPV4 => decode_ipv4(payload),
		ETHERTYPE_IPV6 => decode_ipv6(payload),
		ETHERTYPE_ARP => decode_arp(payload, src_fallback, dst_fallback),
		_ => DecodedPacket {
			source:      src_fallback,
			destination: dst_fallback,
			protocol:    if ethertype <= 1500 {
				String::from("LLC")
			} else {
				format!("0x{ethertype:04x}")
			},
			info:        format!("{} bytes", payload.len()),
		},
	}
}

fn decode_arp(data: &[u8], src_fallback: String, dst_fallback: String) -> DecodedPacket {
	if data.len() < 28 {
		return DecodedPacket {
			source:      src_fallback,
			destination: dst_fallback,
			protocol:    String::from("ARP"),
			info:        format!("Truncated ARP ({} bytes)", data.len()),
		};
	}
	let oper = u16::from_be_bytes([data[6], data[7]]);
	let sha = format_mac(&data[8..14]);
	let spa = Ipv4Addr::new(data[14], data[15], data[16], data[17]);
	let tpa = Ipv4Addr::new(data[24], data[25], data[26], data[27]);
	let info = match oper {
		1 => format!("Who has {tpa}? Tell {spa}"),
		2 => format!("{spa} is at {sha}"),
		_ => format!("ARP opcode {oper}"),
	};
	DecodedPacket {
		source: if src_fallback.is_empty() {
			spa.to_string()
		} else {
			src_fallback
		},
		destination: if dst_fallback.is_empty() {
			tpa.to_string()
		} else {
			dst_fallback
		},
		protocol: String::from("ARP"),
		info,
	}
}

fn decode_ipv4(data: &[u8]) -> DecodedPacket {
	if data.len() < 20 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("IPv4"),
			info:        format!("Truncated IPv4 packet ({} bytes)", data.len()),
		};
	}
	let version = data[0] >> 4;
	let ihl = usize::from(data[0] & 0x0f) * 4;
	let src = Ipv4Addr::new(data[12], data[13], data[14], data[15]).to_string();
	let dst = Ipv4Addr::new(data[16], data[17], data[18], data[19]).to_string();
	if version != 4 || ihl < 20 || ihl > data.len() {
		return DecodedPacket {
			source:      src,
			destination: dst,
			protocol:    String::from("IPv4"),
			info:        format!("Malformed IPv4 header (v={version}, ihl={ihl})"),
		};
	}
	let total_len = usize::from(u16::from_be_bytes([data[2], data[3]]));
	let end = if total_len >= ihl {
		total_len.min(data.len())
	} else {
		data.len()
	};
	let proto = data[9];
	let l4 = &data[ihl..end];
	decode_transport(proto, l4, src, dst)
}

fn decode_ipv6(data: &[u8]) -> DecodedPacket {
	if data.len() < 40 {
		return DecodedPacket {
			source:      String::new(),
			destination: String::new(),
			protocol:    String::from("IPv6"),
			info:        format!("Truncated IPv6 packet ({} bytes)", data.len()),
		};
	}
	let src = Ipv6Addr::from(<[u8; 16]>::try_from(&data[8..24]).unwrap_or([0; 16])).to_string();
	let dst = Ipv6Addr::from(<[u8; 16]>::try_from(&data[24..40]).unwrap_or([0; 16])).to_string();
	let payload_len = usize::from(u16::from_be_bytes([data[4], data[5]]));
	let end = 40_usize.saturating_add(payload_len).min(data.len());
	let mut next_hdr = data[6];
	let mut body = &data[40..end];

	let mut hops = 0_usize;
	while hops < MAX_IPV6_EXT_HOPS {
		match next_hdr {
			// Hop-by-Hop (0), Routing (43), Destination Options (60).
			0 | 43 | 60 if body.len() >= 2 => {
				let ext_len = (usize::from(body[1]) + 1) * 8;
				if ext_len > body.len() {
					break;
				}
				next_hdr = body[0];
				body = &body[ext_len..];
			},
			// Fragment (44).
			44 if body.len() >= 8 => {
				next_hdr = body[0];
				body = &body[8..];
			},
			_ => break,
		}
		hops += 1;
	}

	decode_transport(next_hdr, body, src, dst)
}

fn decode_transport(proto: u8, l4: &[u8], source: String, destination: String) -> DecodedPacket {
	match proto {
		6 => decode_tcp(l4, source, destination),
		17 => decode_udp(l4, source, destination),
		1 => decode_icmp(l4, source, destination),
		58 => decode_icmpv6(l4, source, destination),
		_ => DecodedPacket {
			source,
			destination,
			protocol: format!("IP({proto})"),
			info: format!("{} bytes", l4.len()),
		},
	}
}

fn decode_tcp(data: &[u8], source: String, destination: String) -> DecodedPacket {
	if data.len() < 20 {
		return DecodedPacket {
			source,
			destination,
			protocol: String::from("TCP"),
			info: format!("Truncated TCP ({} bytes)", data.len()),
		};
	}
	let src_port = u16::from_be_bytes([data[0], data[1]]);
	let dst_port = u16::from_be_bytes([data[2], data[3]]);
	let data_off = usize::from(data[12] >> 4) * 4;
	let flags = data[13];
	let payload = if data_off >= 20 && data_off <= data.len() {
		&data[data_off..]
	} else {
		&[]
	};

	if !payload.is_empty() {
		if let Some(http_line) = detect_http_line(payload) {
			return DecodedPacket {
				source,
				destination,
				protocol: String::from("HTTP"),
				info: format!("{src_port} → {dst_port} {http_line}"),
			};
		}
		if let Some(tls) = detect_tls_client_hello(payload) {
			let info = match tls {
				TlsHandshake::ClientHello(sni) => {
					format!("{src_port} → {dst_port} Client Hello (SNI={sni})")
				},
				TlsHandshake::Other => format!("{src_port} → {dst_port} TLS Handshake"),
			};
			return DecodedPacket { source, destination, protocol: String::from("TLS"), info };
		}
	}

	let flag_str = format_tcp_flags(flags);
	let info = if flag_str.is_empty() {
		format!("{src_port} → {dst_port} Len={}", payload.len())
	} else {
		format!("{src_port} → {dst_port} {flag_str} Len={}", payload.len())
	};
	DecodedPacket { source, destination, protocol: String::from("TCP"), info }
}

fn format_tcp_flags(flags: u8) -> String {
	let mut names = Vec::with_capacity(6);
	if (flags & 0x02) != 0 {
		names.push("SYN");
	}
	if (flags & 0x10) != 0 {
		names.push("ACK");
	}
	if (flags & 0x01) != 0 {
		names.push("FIN");
	}
	if (flags & 0x04) != 0 {
		names.push("RST");
	}
	if (flags & 0x08) != 0 {
		names.push("PSH");
	}
	if (flags & 0x20) != 0 {
		names.push("URG");
	}
	if names.is_empty() {
		String::new()
	} else {
		format!("[{}]", names.join(", "))
	}
}

fn detect_http_line(payload: &[u8]) -> Option<String> {
	const PREFIXES: &[&[u8]] = &[
		b"GET ",
		b"POST ",
		b"PUT ",
		b"DELETE ",
		b"HEAD ",
		b"OPTIONS ",
		b"PATCH ",
		b"CONNECT ",
		b"TRACE ",
		b"HTTP/1.",
		b"HTTP/2",
	];
	if !PREFIXES.iter().any(|p| payload.starts_with(p)) {
		return None;
	}
	let scan_len = payload.len().min(MAX_INFO_LEN);
	let line_end = payload[..scan_len]
		.iter()
		.position(|&b| b == b'\r' || b == b'\n')
		.unwrap_or(scan_len);
	let raw = &payload[..line_end];
	if raw.is_empty() || !raw.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
		return None;
	}
	std::str::from_utf8(raw).ok().map(str::to_owned)
}

enum TlsHandshake {
	ClientHello(String),
	Other,
}

/// Detects a TLS Handshake record and, for a `ClientHello`, extracts its SNI
/// hostname if present.
fn detect_tls_client_hello(payload: &[u8]) -> Option<TlsHandshake> {
	if payload.len() < 9 || payload[0] != 0x16 || payload[1] != 0x03 || payload[2] > 0x04 {
		return None;
	}
	let rec_len = usize::from(u16::from_be_bytes([payload[3], payload[4]]));
	let hs_end = 5_usize.saturating_add(rec_len).min(payload.len());
	let hs = &payload[5..hs_end];
	if hs.first() != Some(&0x01) || hs.len() < 39 {
		return Some(TlsHandshake::Other);
	}
	// Handshake header (4) + version (2) + random (32) = 38 bytes.
	let mut pos = 38_usize;
	let session_len = usize::from(*hs.get(pos)?);
	pos = pos.checked_add(1)?.checked_add(session_len)?;
	let cs_hdr = hs.get(pos..pos.checked_add(2)?)?;
	let cs_len = usize::from(u16::from_be_bytes([cs_hdr[0], cs_hdr[1]]));
	pos = pos.checked_add(2)?.checked_add(cs_len)?;
	let comp_len = usize::from(*hs.get(pos)?);
	pos = pos.checked_add(1)?.checked_add(comp_len)?;
	let Some(ext_hdr) = hs.get(pos..pos.checked_add(2)?) else {
		return Some(TlsHandshake::Other);
	};
	let ext_total = usize::from(u16::from_be_bytes([ext_hdr[0], ext_hdr[1]]));
	pos += 2;
	let ext_end = pos.saturating_add(ext_total).min(hs.len());

	while pos + 4 <= ext_end {
		let ext_type = u16::from_be_bytes([hs[pos], hs[pos + 1]]);
		let ext_len = usize::from(u16::from_be_bytes([hs[pos + 2], hs[pos + 3]]));
		pos += 4;
		let Some(ext_data) = hs.get(pos..pos.checked_add(ext_len)?) else {
			break;
		};
		pos += ext_len;

		if ext_type == 0x0000 && ext_data.len() >= 5 {
			let list_len = usize::from(u16::from_be_bytes([ext_data[0], ext_data[1]]));
			let list_end = 2_usize.saturating_add(list_len).min(ext_data.len());
			let list = &ext_data[2..list_end];
			if list.len() >= 3 && list[0] == 0x00 {
				let name_len = usize::from(u16::from_be_bytes([list[1], list[2]]));
				if let Some(name_bytes) = list.get(3..3 + name_len)
					&& let Ok(sni) = std::str::from_utf8(name_bytes)
					&& !sni.is_empty()
				{
					return Some(TlsHandshake::ClientHello(sni.to_owned()));
				}
			}
		}
	}

	Some(TlsHandshake::Other)
}

fn decode_udp(data: &[u8], source: String, destination: String) -> DecodedPacket {
	if data.len() < 8 {
		return DecodedPacket {
			source,
			destination,
			protocol: String::from("UDP"),
			info: format!("Truncated UDP ({} bytes)", data.len()),
		};
	}
	let src_port = u16::from_be_bytes([data[0], data[1]]);
	let dst_port = u16::from_be_bytes([data[2], data[3]]);
	let udp_len = usize::from(u16::from_be_bytes([data[4], data[5]]));
	let end = if udp_len >= 8 {
		udp_len.min(data.len())
	} else {
		data.len()
	};
	let payload = &data[8..end];

	if (src_port == 53 || dst_port == 53 || src_port == 5353 || dst_port == 5353)
		&& let Some(dns_info) = decode_dns_summary(payload)
	{
		return DecodedPacket { source, destination, protocol: String::from("DNS"), info: dns_info };
	}

	DecodedPacket {
		source,
		destination,
		protocol: String::from("UDP"),
		info: format!("{src_port} → {dst_port} Len={}", payload.len()),
	}
}

fn decode_dns_summary(msg: &[u8]) -> Option<String> {
	if msg.len() < 12 {
		return None;
	}
	let flags = u16::from_be_bytes([msg[2], msg[3]]);
	let is_response = (flags & 0x8000) != 0;
	let qdcount = u16::from_be_bytes([msg[4], msg[5]]);
	let ancount = u16::from_be_bytes([msg[6], msg[7]]);
	if qdcount == 0 {
		return Some(if is_response {
			format!("Standard query response ({ancount} answers)")
		} else {
			String::from("Standard query")
		});
	}
	let (qname, after_name) = decode_dns_name(msg, 12)?;
	let qtype_str = msg
		.get(after_name..after_name + 2)
		.map_or("", |b| dns_qtype_name(u16::from_be_bytes([b[0], b[1]])));
	if is_response {
		if qtype_str.is_empty() {
			Some(format!("Standard query response {qname} ({ancount} answers)"))
		} else {
			Some(format!("Standard query response {qtype_str} {qname} ({ancount} answers)"))
		}
	} else if qtype_str.is_empty() {
		Some(format!("Standard query {qname}"))
	} else {
		Some(format!("Standard query {qtype_str} {qname}"))
	}
}

fn decode_dns_name(msg: &[u8], start: usize) -> Option<(String, usize)> {
	let mut out = String::new();
	let mut offset = start;
	let mut end_offset = start;
	let mut jumped = false;
	let mut hops = 0_usize;

	loop {
		let len = *msg.get(offset)?;
		if len == 0 {
			if !jumped {
				end_offset = offset + 1;
			}
			break;
		}
		if (len & 0xc0) == 0xc0 {
			let lo = *msg.get(offset + 1)?;
			let ptr = (usize::from(len & 0x3f) << 8) | usize::from(lo);
			if !jumped {
				end_offset = offset + 2;
				jumped = true;
			}
			hops += 1;
			if hops > MAX_DNS_POINTER_HOPS || ptr >= msg.len() {
				return None;
			}
			offset = ptr;
			continue;
		}
		if (len & 0xc0) != 0 {
			return None;
		}
		let label_len = usize::from(len);
		let label_end = offset.checked_add(1)?.checked_add(label_len)?;
		let label = msg.get(offset + 1..label_end)?;
		if !out.is_empty() {
			out.push('.');
		}
		for &b in label {
			if out.len() >= 253 {
				break;
			}
			if (0x20..=0x7e).contains(&b) {
				out.push(char::from(b));
			} else {
				out.push('?');
			}
		}
		offset = label_end;
		if !jumped {
			end_offset = offset;
		}
		if out.len() >= 253 {
			break;
		}
	}
	if out.is_empty() {
		out.push('.');
	}
	Some((out, end_offset))
}

const fn dns_qtype_name(qtype: u16) -> &'static str {
	match qtype {
		1 => "A",
		2 => "NS",
		5 => "CNAME",
		6 => "SOA",
		12 => "PTR",
		15 => "MX",
		16 => "TXT",
		28 => "AAAA",
		33 => "SRV",
		65 => "HTTPS",
		255 => "ANY",
		_ => "",
	}
}

fn decode_icmp(data: &[u8], source: String, destination: String) -> DecodedPacket {
	let info = if data.len() < 4 {
		format!("Truncated ICMP ({} bytes)", data.len())
	} else {
		let icmp_type = data[0];
		let code = data[1];
		match icmp_type {
			0 => String::from("Echo (ping) reply"),
			3 => format!("Destination unreachable (code {code})"),
			8 => String::from("Echo (ping) request"),
			11 => String::from("Time-to-live exceeded"),
			_ => format!("Type {icmp_type} Code {code}"),
		}
	};
	DecodedPacket { source, destination, protocol: String::from("ICMP"), info }
}

fn decode_icmpv6(data: &[u8], source: String, destination: String) -> DecodedPacket {
	let info = if data.len() < 4 {
		format!("Truncated ICMPv6 ({} bytes)", data.len())
	} else {
		let icmp_type = data[0];
		let code = data[1];
		match icmp_type {
			1 => format!("Destination unreachable (code {code})"),
			3 => String::from("Time exceeded"),
			128 => String::from("Echo (ping) request"),
			129 => String::from("Echo (ping) reply"),
			133 => String::from("Router Solicitation"),
			134 => String::from("Router Advertisement"),
			135 => String::from("Neighbor Solicitation"),
			136 => String::from("Neighbor Advertisement"),
			_ => format!("Type {icmp_type} Code {code}"),
		}
	};
	DecodedPacket { source, destination, protocol: String::from("ICMPv6"), info }
}

fn format_mac(bytes: &[u8]) -> String {
	let mut out = String::with_capacity(17);
	for (i, &b) in bytes.iter().take(6).enumerate() {
		if i > 0 {
			out.push(':');
		}
		let _ = write!(out, "{b:02x}");
	}
	out
}

// ---------------------------------------------------------------------- Tests

#[cfg(test)]
mod tests {
	use super::*;
	use crate::table::testing::{column, open as oracle_open, rows, same_filters, same_sorts};

	fn eth_frame(ethertype: u16, payload: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(14 + payload.len());
		out.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]); // dst MAC
		out.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x02]); // src MAC
		out.extend_from_slice(&ethertype.to_be_bytes());
		out.extend_from_slice(payload);
		out
	}

	fn eth_vlan_frame(vlan_id: u16, inner_ethertype: u16, payload: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(18 + payload.len());
		out.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]);
		out.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x02]);
		out.extend_from_slice(&ETHERTYPE_VLAN.to_be_bytes());
		out.extend_from_slice(&vlan_id.to_be_bytes());
		out.extend_from_slice(&inner_ethertype.to_be_bytes());
		out.extend_from_slice(payload);
		out
	}

	fn ipv4_packet(src: [u8; 4], dst: [u8; 4], proto: u8, payload: &[u8]) -> Vec<u8> {
		let total_len = (20 + payload.len()) as u16;
		let mut out = vec![0_u8; 20];
		out[0] = 0x45; // v4, IHL=5 (20 bytes)
		out[2..4].copy_from_slice(&total_len.to_be_bytes());
		out[8] = 64;
		out[9] = proto;
		out[12..16].copy_from_slice(&src);
		out[16..20].copy_from_slice(&dst);
		out.extend_from_slice(payload);
		out
	}

	fn ipv6_packet(src: [u8; 16], dst: [u8; 16], next_hdr: u8, payload: &[u8]) -> Vec<u8> {
		let mut out = vec![0_u8; 40];
		out[0] = 0x60;
		out[4..6].copy_from_slice(&(payload.len() as u16).to_be_bytes());
		out[6] = next_hdr;
		out[7] = 64;
		out[8..24].copy_from_slice(&src);
		out[24..40].copy_from_slice(&dst);
		out.extend_from_slice(payload);
		out
	}

	fn tcp_segment(src_port: u16, dst_port: u16, flags: u8, payload: &[u8]) -> Vec<u8> {
		let mut out = vec![0_u8; 20];
		out[0..2].copy_from_slice(&src_port.to_be_bytes());
		out[2..4].copy_from_slice(&dst_port.to_be_bytes());
		out[12] = 0x50; // data offset = 5 (20 bytes)
		out[13] = flags;
		out.extend_from_slice(payload);
		out
	}

	fn udp_datagram(src_port: u16, dst_port: u16, payload: &[u8]) -> Vec<u8> {
		let len = (8 + payload.len()) as u16;
		let mut out = Vec::with_capacity(len as usize);
		out.extend_from_slice(&src_port.to_be_bytes());
		out.extend_from_slice(&dst_port.to_be_bytes());
		out.extend_from_slice(&len.to_be_bytes());
		out.extend_from_slice(&0_u16.to_be_bytes());
		out.extend_from_slice(payload);
		out
	}

	fn dns_query_a(host: &str) -> Vec<u8> {
		let mut out = vec![0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
		for label in host.split('.') {
			out.push(label.len() as u8);
			out.extend_from_slice(label.as_bytes());
		}
		out.push(0);
		out.extend_from_slice(&1_u16.to_be_bytes()); // A
		out.extend_from_slice(&1_u16.to_be_bytes()); // IN
		out
	}

	fn tls_client_hello_sni(host: &str) -> Vec<u8> {
		let name = host.as_bytes();
		let mut sni_ext = Vec::new();
		sni_ext.extend_from_slice(&((name.len() + 3) as u16).to_be_bytes());
		sni_ext.push(0x00); // host_name
		sni_ext.extend_from_slice(&(name.len() as u16).to_be_bytes());
		sni_ext.extend_from_slice(name);

		let mut exts = Vec::new();
		exts.extend_from_slice(&0x0000_u16.to_be_bytes()); // SNI ext type
		exts.extend_from_slice(&(sni_ext.len() as u16).to_be_bytes());
		exts.extend_from_slice(&sni_ext);

		let mut body = Vec::new();
		body.extend_from_slice(&[0x03, 0x03]); // TLS 1.2
		body.extend_from_slice(&[0_u8; 32]); // random
		body.push(0); // session_id len
		body.extend_from_slice(&2_u16.to_be_bytes()); // cipher suites len
		body.extend_from_slice(&[0x13, 0x01]);
		body.push(1); // compression methods len
		body.push(0);
		body.extend_from_slice(&(exts.len() as u16).to_be_bytes());
		body.extend_from_slice(&exts);

		let mut hs = Vec::new();
		hs.push(0x01); // ClientHello
		let hs_len = body.len() as u32;
		hs.push(((hs_len >> 16) & 0xff) as u8);
		hs.push(((hs_len >> 8) & 0xff) as u8);
		hs.push((hs_len & 0xff) as u8);
		hs.extend_from_slice(&body);

		let mut rec = Vec::new();
		rec.push(0x16); // Handshake
		rec.extend_from_slice(&[0x03, 0x01]); // TLS 1.0 record layer
		rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
		rec.extend_from_slice(&hs);
		rec
	}

	fn build_classic_pcap(linktype: u32, packets: &[(u32, u32, &[u8])]) -> Vec<u8> {
		let mut out = Vec::new();
		out.extend_from_slice(&[0xd4, 0xc3, 0xb2, 0xa1]); // LE us
		out.extend_from_slice(&2_u16.to_le_bytes());
		out.extend_from_slice(&4_u16.to_le_bytes());
		out.extend_from_slice(&0_i32.to_le_bytes());
		out.extend_from_slice(&0_u32.to_le_bytes());
		out.extend_from_slice(&65535_u32.to_le_bytes());
		out.extend_from_slice(&linktype.to_le_bytes());
		for &(sec, usec, data) in packets {
			out.extend_from_slice(&sec.to_le_bytes());
			out.extend_from_slice(&usec.to_le_bytes());
			out.extend_from_slice(&(data.len() as u32).to_le_bytes());
			out.extend_from_slice(&(data.len() as u32).to_le_bytes());
			out.extend_from_slice(data);
		}
		out
	}

	fn push_pcapng_block(out: &mut Vec<u8>, block_type: u32, body: &[u8]) {
		let pad = (4 - (body.len() % 4)) % 4;
		let total = (12 + body.len() + pad) as u32;
		out.extend_from_slice(&block_type.to_le_bytes());
		out.extend_from_slice(&total.to_le_bytes());
		out.extend_from_slice(body);
		out.extend(std::iter::repeat_n(0_u8, pad));
		out.extend_from_slice(&total.to_le_bytes());
	}

	#[test]
	fn classic_pcap_decodes_ethernet_vlan_ipv4_ipv6_tcp_http_tls_dns_and_arp() {
		let p1 = eth_frame(
			ETHERTYPE_IPV4,
			&ipv4_packet([10, 0, 0, 1], [10, 0, 0, 2], 6, &tcp_segment(51234, 80, 0x02, &[])),
		);
		let p2 = eth_vlan_frame(
			100,
			ETHERTYPE_IPV4,
			&ipv4_packet(
				[10, 0, 0, 1],
				[10, 0, 0, 2],
				6,
				&tcp_segment(51234, 80, 0x18, b"GET /health HTTP/1.1\r\nHost: api\r\n\r\n"),
			),
		);
		let p3 = eth_frame(
			ETHERTYPE_IPV4,
			&ipv4_packet(
				[10, 0, 0, 1],
				[93, 184, 216, 34],
				6,
				&tcp_segment(52000, 443, 0x18, &tls_client_hello_sni("example.com")),
			),
		);
		let p4 = eth_frame(
			ETHERTYPE_IPV4,
			&ipv4_packet(
				[10, 0, 0, 1],
				[8, 8, 8, 8],
				17,
				&udp_datagram(53000, 53, &dns_query_a("www.example.com")),
			),
		);
		let mut arp = [0_u8; 28];
		arp[1] = 1;
		arp[2] = 0x08;
		arp[4] = 6;
		arp[5] = 4;
		arp[7] = 1; // request
		arp[14..18].copy_from_slice(&[10, 0, 0, 1]);
		arp[24..28].copy_from_slice(&[10, 0, 0, 254]);
		let p5 = eth_frame(ETHERTYPE_ARP, &arp);
		let p6 = eth_frame(
			ETHERTYPE_IPV6,
			&ipv6_packet(
				[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
				[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2],
				58,
				&[128, 0, 0, 0, 0, 1, 0, 1],
			),
		);

		let pcap = build_classic_pcap(LINKTYPE_ETHERNET, &[
			(1_700_000_000, 0, &p1),
			(1_700_000_000, 250_000, &p2),
			(1_700_000_001, 500_000, &p3),
			(1_700_000_002, 0, &p4),
			(1_700_000_002, 100_000, &p5),
			(1_700_000_003, 0, &p6),
		]);

		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("sample.pcap");
		std::fs::write(&path, pcap).unwrap();

		let db = oracle_open("pcap", &path);
		assert_eq!(column::<i64>(&db, "SELECT no FROM t"), vec![1, 2, 3, 4, 5, 6]);
		assert_eq!(column::<String>(&db, "SELECT protocol FROM t"), vec![
			"TCP", "HTTP", "TLS", "DNS", "ARP", "ICMPv6"
		]);
		let infos = column::<String>(&db, "SELECT info FROM t");
		assert!(infos[0].contains("[SYN]"));
		assert!(infos[1].contains("GET /health HTTP/1.1"));
		assert!(infos[2].contains("SNI=example.com"));
		assert!(infos[3].contains("www.example.com"));
		assert!(infos[4].contains("Who has 10.0.0.254? Tell 10.0.0.1"));
		assert!(infos[5].contains("Echo (ping) request"));
		assert_eq!(column::<String>(&db, "SELECT source FROM t WHERE no = 6"), vec!["2001:db8::1"]);

		same_filters(&db, &["protocol = 'DNS'", "no >= 2 AND no <= 4", "time >= 1.0"]);
		same_sorts(&db, &["length DESC", "protocol ASC, no DESC"], &[(0, 4)]);
	}

	#[test]
	fn pcapng_with_if_tsresol_epb_spb_and_opb_decodes_cleanly() {
		let mut ng = Vec::new();
		// SHB (LE)
		let mut shb = Vec::new();
		shb.extend_from_slice(&0x1a2b_3c4d_u32.to_le_bytes());
		shb.extend_from_slice(&1_u16.to_le_bytes());
		shb.extend_from_slice(&0_u16.to_le_bytes());
		shb.extend_from_slice(&(-1_i64).to_le_bytes());
		push_pcapng_block(&mut ng, BLOCK_SHB, &shb);

		// IDB: Raw IP (101) with if_tsresol = 9 (nanoseconds)
		let mut idb = Vec::new();
		idb.extend_from_slice(&(LINKTYPE_RAW as u16).to_le_bytes());
		idb.extend_from_slice(&0_u16.to_le_bytes());
		idb.extend_from_slice(&65535_u32.to_le_bytes());
		// Option 9 (if_tsresol): 1 byte = 9, padded to 4 bytes
		idb.extend_from_slice(&9_u16.to_le_bytes());
		idb.extend_from_slice(&1_u16.to_le_bytes());
		idb.extend_from_slice(&[9, 0, 0, 0]);
		// End of options
		idb.extend_from_slice(&[0, 0, 0, 0]);
		push_pcapng_block(&mut ng, BLOCK_IDB, &idb);

		// EPB at t = 1_000_000_000 ns (1.0 s)
		let pkt1 = ipv4_packet([192, 0, 2, 1], [192, 0, 2, 2], 1, &[8, 0, 0, 0, 0, 1, 0, 1]);
		let ts1: u64 = 1_700_000_000_000_000_000;
		let mut epb = Vec::new();
		epb.extend_from_slice(&0_u32.to_le_bytes());
		epb.extend_from_slice(&((ts1 >> 32) as u32).to_le_bytes());
		epb.extend_from_slice(&(ts1 as u32).to_le_bytes());
		epb.extend_from_slice(&(pkt1.len() as u32).to_le_bytes());
		epb.extend_from_slice(&(pkt1.len() as u32).to_le_bytes());
		epb.extend_from_slice(&pkt1);
		push_pcapng_block(&mut ng, BLOCK_EPB, &epb);

		// SPB (no timestamp)
		let pkt2 = ipv4_packet([192, 0, 2, 2], [192, 0, 2, 1], 1, &[0, 0, 0, 0, 0, 1, 0, 1]);
		let mut spb = Vec::new();
		spb.extend_from_slice(&(pkt2.len() as u32).to_le_bytes());
		spb.extend_from_slice(&pkt2);
		push_pcapng_block(&mut ng, BLOCK_SPB, &spb);

		// OPB at t = ts1 + 500_000_000 ns (+0.5 s)
		let ts3: u64 = ts1 + 500_000_000;
		let mut opb = Vec::new();
		opb.extend_from_slice(&0_u16.to_le_bytes()); // iface 0
		opb.extend_from_slice(&0_u16.to_le_bytes()); // drops
		opb.extend_from_slice(&((ts3 >> 32) as u32).to_le_bytes());
		opb.extend_from_slice(&(ts3 as u32).to_le_bytes());
		opb.extend_from_slice(&(pkt1.len() as u32).to_le_bytes());
		opb.extend_from_slice(&(pkt1.len() as u32).to_le_bytes());
		opb.extend_from_slice(&pkt1);
		push_pcapng_block(&mut ng, BLOCK_OPB, &opb);

		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("trace.pcapng");
		std::fs::write(&path, ng).unwrap();

		let db = oracle_open("pcap", &path);
		assert_eq!(rows(&db, "SELECT * FROM t").len(), 3);
		assert_eq!(column::<String>(&db, "SELECT protocol FROM t"), vec!["ICMP", "ICMP", "ICMP"]);
		let times = column::<Option<f64>>(&db, "SELECT time FROM t");
		assert_eq!(times[0], Some(0.0));
		assert_eq!(times[1], None);
		assert!((times[2].unwrap() - 0.5).abs() < 1e-6);
	}

	#[test]
	fn big_endian_nanosecond_pcap_and_loopback_sll_linktypes_decode() {
		let ip = ipv4_packet([127, 0, 0, 1], [127, 0, 0, 1], 17, &udp_datagram(4000, 5000, b"hi"));

		// Big-endian nanosecond PCAP with BSD Loopback (LINKTYPE_NULL = 0).
		let mut loopback = Vec::new();
		loopback.extend_from_slice(&2_u32.to_be_bytes()); // AF_INET
		loopback.extend_from_slice(&ip);
		let mut be_pcap = Vec::new();
		be_pcap.extend_from_slice(&[0xa1, 0xb2, 0x3c, 0x4d]); // BE ns
		be_pcap.extend_from_slice(&2_u16.to_be_bytes());
		be_pcap.extend_from_slice(&4_u16.to_be_bytes());
		be_pcap.extend_from_slice(&0_i32.to_be_bytes());
		be_pcap.extend_from_slice(&0_u32.to_be_bytes());
		be_pcap.extend_from_slice(&65535_u32.to_be_bytes());
		be_pcap.extend_from_slice(&LINKTYPE_NULL.to_be_bytes());
		be_pcap.extend_from_slice(&100_u32.to_be_bytes());
		be_pcap.extend_from_slice(&250_000_000_u32.to_be_bytes());
		be_pcap.extend_from_slice(&(loopback.len() as u32).to_be_bytes());
		be_pcap.extend_from_slice(&(loopback.len() as u32).to_be_bytes());
		be_pcap.extend_from_slice(&loopback);

		let parsed = parse_capture(&be_pcap).unwrap();
		assert_eq!(parsed.len(), 1);
		assert_eq!(parsed[0].protocol, "UDP");
		assert_eq!(parsed[0].source, "127.0.0.1");

		// Linux SLL (113) and SLL2 (276).
		let mut sll = vec![0_u8; 16];
		sll[14..16].copy_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
		sll.extend_from_slice(&ip);
		let dec_sll = decode_link_layer(LINKTYPE_LINUX_SLL, &sll);
		assert_eq!(dec_sll.protocol, "UDP");
		assert_eq!(dec_sll.source, "127.0.0.1");

		let mut sll2 = vec![0_u8; 20];
		sll2[0..2].copy_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
		sll2.extend_from_slice(&ip);
		let dec_sll2 = decode_link_layer(LINKTYPE_LINUX_SLL2, &sll2);
		assert_eq!(dec_sll2.protocol, "UDP");
		assert_eq!(dec_sll2.destination, "127.0.0.1");
	}

	#[test]
	fn corrupt_and_truncated_captures_never_panic() {
		let dir = tempfile::tempdir().unwrap();
		let write = |name: &str, bytes: &[u8]| {
			let p = dir.path().join(name);
			std::fs::write(&p, bytes).unwrap();
			p
		};

		assert!(open(&write("empty.pcap", b""), &[]).is_err());
		assert!(open(&write("bad.pcap", b"not a pcap file"), &[]).is_err());
		assert!(open(&write("short_hdr.pcap", &[0xd4, 0xc3, 0xb2, 0xa1, 2, 0]), &[]).is_err());

		// Truncated packet payload inside classic PCAP.
		let pkt = eth_frame(ETHERTYPE_IPV4, &[0x45, 0, 0, 20]);
		let valid = build_classic_pcap(LINKTYPE_ETHERNET, &[(1, 0, &pkt)]);
		assert!(open(&write("trunc.pcap", &valid[..valid.len() - 4]), &[]).is_err());

		// Invalid PCAPNG byte-order magic & truncated block.
		assert!(
			open(&write("bad_bom.pcapng", &[0x0a, 0x0d, 0x0d, 0x0a, 28, 0, 0, 0, 0, 0, 0, 0]), &[])
				.is_err()
		);

		// Cyclic DNS compression pointer inside a valid packet must not hang or
		// panic.
		let cyclic_dns =
			[0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x0c];
		let frame = eth_frame(
			ETHERTYPE_IPV4,
			&ipv4_packet([1, 2, 3, 4], [8, 8, 8, 8], 17, &udp_datagram(1234, 53, &cyclic_dns)),
		);
		let pcap = build_classic_pcap(LINKTYPE_ETHERNET, &[(1, 0, &frame)]);
		let table = open(&write("cyclic_dns.pcap", &pcap), &[]).unwrap();
		assert_eq!(table.chunks().len(), 1);

		// Unknown virtual table option rejected.
		assert!(open(&write("ok.pcap", &pcap), &[(String::from("bad"), String::from("1"))]).is_err());
	}
}
