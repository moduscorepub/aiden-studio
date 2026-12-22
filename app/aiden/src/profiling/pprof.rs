//! Google `pprof` profiles (`perftools.profiles.Profile`): raw or
//! gzip-compressed protobuf (`.pb.gz`, `.pprof`, `.pb`).
//!
//! Each sample lists its location ids leaf-first, and each location lists
//! inlined lines innermost-first; both are reversed to produce outermost-first
//! call stacks for [`Builder`].

use prost::Message as _;
use aiden_archive::{Limits, gzip::inflate_with_limits};
use aiden_hash::HashMap;

use super::{Builder, Error, Meta, Profile, demangle};

/// Upper bound on total flattened call frames emitted from an untrusted
/// profile.
const MAX_CALLS: usize = 16_000_000;

/// Wire schema for `perftools.profiles.Profile`.
#[derive(Clone, PartialEq, Eq, prost::Message)]
struct PprofProfile {
	#[prost(message, repeated, tag = "1")]
	sample_type:         Vec<ValueType>,
	#[prost(message, repeated, tag = "2")]
	sample:              Vec<Sample>,
	#[prost(message, repeated, tag = "3")]
	mapping:             Vec<Mapping>,
	#[prost(message, repeated, tag = "4")]
	location:            Vec<Location>,
	#[prost(message, repeated, tag = "5")]
	function:            Vec<Function>,
	#[prost(string, repeated, tag = "6")]
	string_table:        Vec<String>,
	#[prost(int64, tag = "9")]
	time_nanos:          i64,
	#[prost(int64, tag = "10")]
	duration_nanos:      i64,
	#[prost(message, optional, tag = "11")]
	period_type:         Option<ValueType>,
	#[prost(int64, tag = "12")]
	period:              i64,
	#[prost(int64, tag = "14")]
	default_sample_type: i64,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct ValueType {
	#[prost(int64, tag = "1")]
	ty:   i64,
	#[prost(int64, tag = "2")]
	unit: i64,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Sample {
	#[prost(uint64, repeated, tag = "1")]
	location_id: Vec<u64>,
	#[prost(int64, repeated, tag = "2")]
	value:       Vec<i64>,
	#[prost(message, repeated, tag = "3")]
	label:       Vec<SampleLabel>,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct SampleLabel {
	#[prost(int64, tag = "1")]
	key:     i64,
	#[prost(int64, tag = "2")]
	str_val: i64,
	#[prost(int64, tag = "3")]
	num:     i64,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Mapping {
	#[prost(uint64, tag = "1")]
	id:       u64,
	#[prost(int64, tag = "5")]
	filename: i64,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Location {
	#[prost(uint64, tag = "1")]
	id:         u64,
	#[prost(uint64, tag = "2")]
	mapping_id: u64,
	#[prost(uint64, tag = "3")]
	address:    u64,
	#[prost(message, repeated, tag = "4")]
	line:       Vec<Line>,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Line {
	#[prost(uint64, tag = "1")]
	function_id: u64,
	#[prost(int64, tag = "2")]
	number:      i64,
	#[prost(int64, tag = "3")]
	column:      i64,
}

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Function {
	#[prost(uint64, tag = "1")]
	id:          u64,
	#[prost(int64, tag = "2")]
	name:        i64,
	#[prost(int64, tag = "3")]
	system_name: i64,
	#[prost(int64, tag = "4")]
	filename:    i64,
	#[prost(int64, tag = "5")]
	start_line:  i64,
}

/// How raw sample values convert to [`Profile`] stack weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scale {
	/// Raw counts or non-time units (`count`, `bytes`, ...).
	Raw,
	/// Nanoseconds -> microseconds (`time_weighted = true`).
	Nanos,
	/// Microseconds -> microseconds (`time_weighted = true`).
	Micros,
	/// Milliseconds -> microseconds (`time_weighted = true`).
	Millis,
	/// Seconds -> microseconds (`time_weighted = true`).
	Seconds,
}

impl Scale {
	fn from_unit(unit: &str) -> Self {
		match unit.trim().to_ascii_lowercase().as_str() {
			"nanoseconds" | "nanosecond" | "ns" => Self::Nanos,
			"microseconds" | "microsecond" | "us" | "µs" => Self::Micros,
			"milliseconds" | "millisecond" | "ms" => Self::Millis,
			"seconds" | "second" | "s" => Self::Seconds,
			_ => Self::Raw,
		}
	}

	const fn time_weighted(self) -> bool {
		!matches!(self, Self::Raw)
	}

	fn weight(self, value: u64) -> u64 {
		match self {
			Self::Raw | Self::Micros => value,
			Self::Nanos => (value.saturating_add(500) / 1000).max(u64::from(value > 0)),
			Self::Millis => value.saturating_mul(1000),
			Self::Seconds => value.saturating_mul(1_000_000),
		}
	}
}

/// Parses raw or gzip-compressed `pprof` bytes into a [`Profile`].
pub(super) fn parse(bytes: &[u8]) -> Result<Profile, Error> {
	if bytes.is_empty() {
		return Err(Error::Empty);
	}
	let raw = inflate_with_limits(bytes, Limits::DEFAULT)
		.map_err(|err| Error::Unreadable(format!("invalid gzip pprof: {err}")))?;
	if raw.is_empty() {
		return Err(Error::Empty);
	}
	let proto = PprofProfile::decode(raw.as_ref())
		.map_err(|err| Error::Unreadable(format!("invalid pprof protobuf: {err}")))?;

	let strings = &proto.string_table;
	let value_idx = pick_value_index(&proto, strings);
	let scale = proto
		.sample_type
		.get(value_idx)
		.map_or(Scale::Raw, |vt| Scale::from_unit(str_at(strings, vt.unit)));

	let mut mappings: HashMap<u64, &Mapping> = HashMap::default();
	mappings.reserve(proto.mapping.len());
	for mapping in &proto.mapping {
		if mapping.id != 0 {
			mappings.insert(mapping.id, mapping);
		}
	}

	let mut locations: HashMap<u64, &Location> = HashMap::default();
	locations.reserve(proto.location.len());
	for location in &proto.location {
		if location.id != 0 {
			locations.insert(location.id, location);
		}
	}

	let mut functions: HashMap<u64, &Function> = HashMap::default();
	functions.reserve(proto.function.len());
	for function in &proto.function {
		if function.id != 0 {
			functions.insert(function.id, function);
		}
	}

	let main_path = mappings
		.get(&1)
		.copied()
		.or_else(|| proto.mapping.first())
		.map(|m| str_at(strings, m.filename))
		.filter(|s| !s.is_empty());

	let process = main_path.map_or_default(basename).to_owned();
	let path = main_path.map(str::to_owned);
	let duration_ms = u64::try_from(proto.duration_nanos)
		.ok()
		.map_or(0, |ns| ns / 1_000_000);
	let interval_us = period_interval_us(&proto, strings);
	let started = (proto.time_nanos > 0)
		.then(|| {
			jiff::Timestamp::from_nanosecond(i128::from(proto.time_nanos))
				.ok()
				.map(|ts| ts.to_string())
		})
		.flatten();

	let mut builder = Builder::new(Meta {
		process,
		pid: 0,
		path,
		tool: String::from("pprof"),
		interval_us,
		duration_ms,
		time_weighted: scale.time_weighted(),
		started,
	});

	let mut stacks: Vec<(u32, Vec<u32>, u64)> = Vec::new();
	let mut stack_index: HashMap<(u32, Vec<u32>), usize> = HashMap::default();
	let mut calls: Vec<u32> = Vec::new();
	let mut total_calls = 0usize;

	for sample in &proto.sample {
		let raw_value = sample.value.get(value_idx).copied().unwrap_or(0);
		if raw_value <= 0 {
			continue;
		}
		let weight = scale.weight(raw_value as u64);
		if weight == 0 {
			continue;
		}
		calls.clear();
		// pprof lists leaf first, root last; reverse to outermost-first.
		for &loc_id in sample.location_id.iter().rev() {
			let Some(loc) = locations.get(&loc_id) else {
				continue;
			};
			let mapping_lib = mappings
				.get(&loc.mapping_id)
				.map(|m| str_at(strings, m.filename))
				.filter(|s| !s.is_empty())
				.map(basename);
			if loc.line.is_empty() {
				let frame_name = match mapping_lib {
					Some(lib) => format!("{lib} + 0x{:x}", loc.address),
					None if loc.address != 0 => format!("0x{:x}", loc.address),
					None => String::from("[unknown]"),
				};
				calls.push(builder.frame(&frame_name, mapping_lib));
				continue;
			}
			// Inlined frames in a Location are also innermost-first; reverse to
			// caller-first.
			for line in loc.line.iter().rev() {
				let (name, module) = resolve_line(line, &functions, strings, mapping_lib);
				calls.push(builder.frame(&name, module));
			}
		}
		if calls.is_empty() {
			continue;
		}
		let thread_name = sample_thread(&sample.label, strings);
		let thread = builder.thread(&thread_name);
		if let Some(&idx) = stack_index.get(&(thread, calls.clone())) {
			stacks[idx].2 = stacks[idx].2.saturating_add(weight);
		} else {
			total_calls = total_calls
				.checked_add(calls.len())
				.ok_or_else(|| Error::Unreadable(String::from("pprof profile too large")))?;
			if total_calls > MAX_CALLS {
				return Err(Error::Unreadable(String::from("pprof profile too large")));
			}
			let idx = stacks.len();
			let key_calls = calls.clone();
			stacks.push((thread, calls.clone(), weight));
			stack_index.insert((thread, key_calls), idx);
		}
	}

	for (thread, stack_calls, weight) in stacks {
		builder.stack(thread, &stack_calls, weight);
	}
	Ok(builder.finish())
}

/// Resolves one `pprof` [`Line`] into a display frame name and optional module.
fn resolve_line<'a>(
	line: &Line,
	functions: &HashMap<u64, &Function>,
	strings: &'a [String],
	mapping_lib: Option<&'a str>,
) -> (String, Option<&'a str>) {
	let Some(func) = functions.get(&line.function_id) else {
		return (String::from("[unknown]"), mapping_lib);
	};
	let raw_name = {
		let name = str_at(strings, func.name);
		if name.is_empty() {
			let sys = str_at(strings, func.system_name);
			if sys.is_empty() { "[unknown]" } else { sys }
		} else {
			name
		}
	};
	let demangled = demangle(raw_name);
	let file = str_at(strings, func.filename);
	let line_no = if line.number > 0 {
		line.number
	} else if func.start_line > 0 {
		func.start_line
	} else {
		0
	};
	let module = mapping_lib.or_else(|| (!file.is_empty()).then_some(file));
	let name = if !file.is_empty() && mapping_lib.is_some() {
		if line_no > 0 && line.column > 0 {
			format!("{demangled} ({file}:{line_no}:{})", line.column)
		} else if line_no > 0 {
			format!("{demangled} ({file}:{line_no})")
		} else {
			format!("{demangled} ({file})")
		}
	} else if line_no > 0 && line.column > 0 {
		format!("{demangled}:{line_no}:{}", line.column)
	} else if line_no > 0 {
		format!("{demangled}:{line_no}")
	} else {
		demangled.into_owned()
	};
	(name, module)
}

/// Selects the sample value column index: `default_sample_type`, else first
/// CPU/time column, else first samples/count column, else the last column.
fn pick_value_index(proto: &PprofProfile, strings: &[String]) -> usize {
	if proto.sample_type.is_empty() {
		return 0;
	}
	if proto.default_sample_type != 0 {
		let wanted = str_at(strings, proto.default_sample_type);
		if !wanted.is_empty()
			&& let Some(idx) = proto
				.sample_type
				.iter()
				.position(|vt| str_at(strings, vt.ty) == wanted)
		{
			return idx;
		}
	}
	if let Some(idx) = proto.sample_type.iter().position(|vt| {
		let ty = str_at(strings, vt.ty);
		let unit = str_at(strings, vt.unit);
		ty.eq_ignore_ascii_case("cpu") || Scale::from_unit(unit).time_weighted()
	}) {
		return idx;
	}
	if let Some(idx) = proto.sample_type.iter().position(|vt| {
		let ty = str_at(strings, vt.ty);
		let unit = str_at(strings, vt.unit);
		ty.eq_ignore_ascii_case("samples")
			|| ty.eq_ignore_ascii_case("count")
			|| unit.eq_ignore_ascii_case("count")
	}) {
		return idx;
	}
	proto.sample_type.len() - 1
}

/// Converts `period` + `period_type` into microseconds when it measures time.
fn period_interval_us(proto: &PprofProfile, strings: &[String]) -> u64 {
	let Ok(period) = u64::try_from(proto.period) else {
		return 0;
	};
	if period == 0 {
		return 0;
	}
	let Some(pt) = &proto.period_type else {
		return 0;
	};
	match Scale::from_unit(str_at(strings, pt.unit)) {
		Scale::Nanos => period / 1000,
		Scale::Micros => period,
		Scale::Millis => period.saturating_mul(1000),
		Scale::Seconds => period.saturating_mul(1_000_000),
		Scale::Raw => 0,
	}
}

/// Extracts a thread name from a sample's labels, defaulting to `"Main
/// thread"`.
fn sample_thread(labels: &[SampleLabel], strings: &[String]) -> String {
	for wanted in ["thread", "thread_name"] {
		for label in labels {
			if str_at(strings, label.key).eq_ignore_ascii_case(wanted) {
				let val = str_at(strings, label.str_val);
				if !val.is_empty() {
					return val.to_owned();
				}
				if label.num != 0 {
					return format!("Thread {}", label.num);
				}
			}
		}
	}
	for wanted in ["thread_id", "tid", "goroutine"] {
		for label in labels {
			if str_at(strings, label.key).eq_ignore_ascii_case(wanted) {
				let val = str_at(strings, label.str_val);
				if !val.is_empty() {
					return val.to_owned();
				}
				if label.num != 0 {
					return format!("Thread {}", label.num);
				}
			}
		}
	}
	String::from("Main thread")
}

/// Bounds-checked string table lookup.
fn str_at(table: &[String], index: i64) -> &str {
	usize::try_from(index)
		.ok()
		.and_then(|i| table.get(i))
		.map_or("", String::as_str)
}

/// The final path component of `path` (supporting `/` and `\`).
fn basename(path: &str) -> &str {
	path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::profiling::{Parser, Shape, parse_bytes};

	/// Wraps `payload` (< 65535 bytes) in a valid RFC 1952 gzip stream using
	/// a stored DEFLATE block (pure Rust, works on every target including
	/// wasm32).
	fn gzip_stored(payload: &[u8]) -> Vec<u8> {
		let len = u16::try_from(payload.len()).expect("test payload fits in one stored block");
		let nlen = !len;
		let mut out = Vec::with_capacity(payload.len() + 23);
		// Gzip header: ID1, ID2, CM=deflate, FLG=0, MTIME=0, XFL=0, OS=255
		out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0xff]);
		// Final stored DEFLATE block: BFINAL=1, BTYPE=00
		out.push(0x01);
		out.extend_from_slice(&len.to_le_bytes());
		out.extend_from_slice(&nlen.to_le_bytes());
		out.extend_from_slice(payload);
		// IEEE CRC-32 and ISIZE
		let crc = ieee_crc32(payload);
		out.extend_from_slice(&crc.to_le_bytes());
		out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
		out
	}

	fn ieee_crc32(bytes: &[u8]) -> u32 {
		let mut crc = 0xffff_ffff_u32;
		for &b in bytes {
			crc ^= u32::from(b);
			for _ in 0..8 {
				crc = if (crc & 1) != 0 {
					(crc >> 1) ^ 0xedb8_8320
				} else {
					crc >> 1
				};
			}
		}
		!crc
	}

	fn sample_pprof() -> PprofProfile {
		let strings = vec![
			String::new(),                                     // 0
			String::from("samples"),                           // 1
			String::from("count"),                             // 2
			String::from("cpu"),                               // 3
			String::from("nanoseconds"),                       // 4
			String::from("/opt/aiden/bin/aiden"),                // 5
			String::from("_RNvCsii7vCWDu1Iz_4tern4main"),      // 6
			String::from("src/main.rs"),                       // 7
			String::from("_ZN4tern4work17h0123456789abcdefE"), // 8
			String::from("src/work.rs"),                       // 9
			String::from("inlined_helper"),                    // 10
			String::from("thread"),                            // 11
			String::from("worker-1"),                          // 12
			String::from("worker-2"),                          // 13
		];
		PprofProfile {
			sample_type:         vec![
				ValueType { ty: 1, unit: 2 }, // samples / count
				ValueType { ty: 3, unit: 4 }, // cpu / nanoseconds
			],
			sample:              vec![
				// Leaf loc 2 (inlined_helper inside work), root loc 1 (main)
				Sample {
					location_id: vec![2, 1],
					value:       vec![3, 30_000_000], // 30_000 us
					label:       vec![SampleLabel { key: 11, str_val: 12, num: 0 }],
				},
				// Same stack again -> coalesces with first sample
				Sample {
					location_id: vec![2, 1],
					value:       vec![2, 20_000_000], // 20_000 us
					label:       vec![SampleLabel { key: 11, str_val: 12, num: 0 }],
				},
				// Second thread, only main
				Sample {
					location_id: vec![1],
					value:       vec![1, 10_000_000], // 10_000 us
					label:       vec![SampleLabel { key: 11, str_val: 13, num: 0 }],
				},
			],
			mapping:             vec![Mapping { id: 1, filename: 5 }],
			location:            vec![
				Location {
					id:         1,
					mapping_id: 1,
					address:    0x1000,
					line:       vec![Line { function_id: 1, number: 12, column: 0 }],
				},
				Location {
					id:         2,
					mapping_id: 1,
					address:    0x2000,
					// Innermost first: inlined_helper (line 88) inside aiden::work
					// (line 42)
					line:       vec![Line { function_id: 3, number: 88, column: 0 }, Line {
						function_id: 2,
						number:      42,
						column:      0,
					}],
				},
			],
			function:            vec![
				Function {
					id:          1,
					name:        6,
					system_name: 6,
					filename:    7,
					start_line:  10,
				},
				Function {
					id:          2,
					name:        8,
					system_name: 8,
					filename:    9,
					start_line:  40,
				},
				Function {
					id:          3,
					name:        10,
					system_name: 10,
					filename:    9,
					start_line:  85,
				},
			],
			string_table:        strings,
			time_nanos:          1_700_000_000_000_000_000,
			duration_nanos:      2_500_000_000,
			period_type:         Some(ValueType { ty: 3, unit: 4 }),
			period:              10_000_000,
			default_sample_type: 3,
		}
	}

	#[test]
	fn decodes_raw_and_gzipped_pprof_with_inlines_demangling_and_threads() {
		let raw = sample_pprof().encode_to_vec();
		let gz = gzip_stored(&raw);

		for bytes in [&raw, &gz] {
			let p = parse_bytes(bytes).expect("pprof");
			assert_eq!(p.meta.tool, "pprof");
			assert_eq!(p.meta.process, "aiden");
			assert_eq!(p.meta.path.as_deref(), Some("/opt/aiden/bin/aiden"));
			assert_eq!(p.meta.duration_ms, 2500);
			assert_eq!(p.meta.interval_us, 10_000);
			assert!(p.meta.time_weighted);
			assert!(p.meta.started.is_some());
			assert_eq!(p.threads, ["worker-1", "worker-2"]);
			assert_eq!(p.samples(), 60_000);

			let names = |s: &crate::profiling::Stack| {
				p.calls(s)
					.iter()
					.map(|&f| p.frames[f as usize].name.as_str())
					.collect::<Vec<_>>()
			};
			assert_eq!(p.stacks.len(), 2);
			assert_eq!(p.stacks[0].weight, 50_000);
			assert_eq!(names(&p.stacks[0]), [
				"aiden::main (src/main.rs:12)",
				"aiden::work (src/work.rs:42)",
				"inlined_helper (src/work.rs:88)",
			]);
			assert_eq!(p.module(p.calls(&p.stacks[0])[0]), Some("aiden"));
			assert_eq!(p.stacks[1].weight, 10_000);
			assert_eq!(names(&p.stacks[1]), ["aiden::main (src/main.rs:12)"]);

			let tree = p.tree(Shape::default());
			assert_eq!(tree.nodes[0].total, 60_000);
			assert_eq!(tree.depth, 4);
		}
	}

	#[test]
	fn respects_default_sample_type_count_column() {
		let mut proto = sample_pprof();
		proto.default_sample_type = 1; // "samples" / "count"
		let raw = proto.encode_to_vec();
		let p = parse_bytes(&raw).expect("count pprof");
		assert!(!p.meta.time_weighted);
		assert_eq!(p.samples(), 6);
	}

	#[test]
	fn streams_pprof_and_gzip_in_one_byte_chunks() {
		let raw = sample_pprof().encode_to_vec();
		let gz = gzip_stored(&raw);
		for bytes in [&raw, &gz] {
			let mut parser = Parser::new();
			for chunk in bytes.chunks(1) {
				parser.feed(chunk).expect("chunk");
			}
			let p = parser.finish().expect("profile");
			assert_eq!(p.samples(), 60_000);
			assert_eq!(p.threads, ["worker-1", "worker-2"]);
		}
	}

	#[test]
	fn rejects_corrupt_truncated_and_empty_pprof() {
		assert!(matches!(parse(&[]), Err(Error::Empty)));
		assert!(matches!(parse(&[0x1f, 0x8b, 0x08, 0x00]), Err(Error::Unreadable(_))));
		// Truncated varint / length-delimited field
		assert!(matches!(parse(&[0x0a, 0x7f, 0x08, 0x01]), Err(Error::Unreadable(_))));
		// Valid protobuf with no samples -> Empty via parse_bytes
		let empty_proto =
			PprofProfile { string_table: vec![String::new()], ..PprofProfile::default() };
		assert!(matches!(parse_bytes(&empty_proto.encode_to_vec()), Err(Error::Empty)));
	}
}
