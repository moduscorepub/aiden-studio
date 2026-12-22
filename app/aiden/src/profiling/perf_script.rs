//! Linux `perf script` text output (`.perf`, `.perf.txt`).
//!
//! Reads sample headers (`comm pid [cpu] sec.usec: [period] event:`) followed
//! by indented `<hex-ip> <symbol+0xoff> (<dso>)` stack frames separated by
//! blank lines. Frames are listed leaf-first in `perf script` and reversed to
//! outermost-first for [`Builder`].

use aiden_hash::HashMap;

use super::{Builder, Error, Meta, Profile};

/// Upper bound on total flattened call frames emitted from an untrusted file.
const MAX_CALLS: usize = 16_000_000;
/// Maximum call stack depth per sample.
const MAX_STACK_DEPTH: usize = 4096;

/// Parsed fields of a `perf script` sample header line.
struct Header<'a> {
	comm:   &'a str,
	pid:    u32,
	ts_us:  u64,
	weight: u64,
}

/// Whether `line` looks like a `perf script` sample header
/// (`comm pid [cpu] sec.usec: [period] event:`).
pub(super) fn is_header(line: &str) -> bool {
	parse_header(line).is_some()
}

/// Streaming reader for `perf script` text output.
pub(super) struct Reader {
	builder:        Builder,
	current_thread: Option<u32>,
	current_weight: u64,
	current_frames: Vec<u32>,
	stacks:         Vec<(u32, Vec<u32>, u64)>,
	stack_index:    HashMap<(u32, Vec<u32>), usize>,
	total_calls:    usize,
	min_ts_us:      Option<u64>,
	max_ts_us:      Option<u64>,
	saw_header:     bool,
}

impl Reader {
	/// Starts a new `perf script` reader.
	pub(super) fn new() -> Self {
		Self {
			builder:        Builder::new(Meta { tool: String::from("perf"), ..Meta::default() }),
			current_thread: None,
			current_weight: 1,
			current_frames: Vec::new(),
			stacks:         Vec::new(),
			stack_index:    HashMap::default(),
			total_calls:    0,
			min_ts_us:      None,
			max_ts_us:      None,
			saw_header:     false,
		}
	}

	/// Feeds one line (without trailing `\r`/`\n`).
	pub(super) fn line(&mut self, line: &str) -> Result<(), Error> {
		let trimmed = line.trim();
		if trimmed.is_empty() {
			return self.flush();
		}
		if trimmed.starts_with('#') {
			return Ok(());
		}
		if let Some(frame_text) = line.strip_prefix('\t') {
			if self.current_thread.is_some()
				&& self.current_frames.len() < MAX_STACK_DEPTH
				&& let Some((name, module)) = parse_frame(frame_text)
			{
				let id = self.builder.frame(&name, module);
				self.current_frames.push(id);
			}
			return Ok(());
		}
		if let Some(hdr) = parse_header(line) {
			self.flush()?;
			if !self.saw_header {
				self.saw_header = true;
				let meta = self.builder.meta_mut();
				hdr.comm.clone_into(&mut meta.process);
				meta.pid = hdr.pid;
			}
			self.min_ts_us = Some(self.min_ts_us.map_or(hdr.ts_us, |m| m.min(hdr.ts_us)));
			self.max_ts_us = Some(self.max_ts_us.map_or(hdr.ts_us, |m| m.max(hdr.ts_us)));
			self.current_thread = Some(self.builder.thread(hdr.comm));
			self.current_weight = hdr.weight;
			return Ok(());
		}
		// Space-indented frame line inside an open sample (e.g. tabs converted to
		// spaces).
		if self.current_thread.is_some()
			&& line.starts_with(' ')
			&& self.current_frames.len() < MAX_STACK_DEPTH
			&& let Some((name, module)) = parse_frame(trimmed)
		{
			let id = self.builder.frame(&name, module);
			self.current_frames.push(id);
		}
		Ok(())
	}

	/// Finishes reading and returns the [`Profile`].
	pub(super) fn finish(mut self) -> Result<Profile, Error> {
		self.flush()?;
		if let (Some(min), Some(max)) = (self.min_ts_us, self.max_ts_us)
			&& max > min
		{
			self.builder.meta_mut().duration_ms = (max - min) / 1000;
		}
		for (thread, calls, weight) in self.stacks {
			self.builder.stack(thread, &calls, weight);
		}
		Ok(self.builder.finish())
	}

	/// Flushes the currently open sample (reversing leaf-first frames to
	/// root-first).
	fn flush(&mut self) -> Result<(), Error> {
		let Some(thread) = self.current_thread.take() else {
			self.current_frames.clear();
			return Ok(());
		};
		if self.current_frames.is_empty() || self.current_weight == 0 {
			self.current_frames.clear();
			return Ok(());
		}
		let mut calls = std::mem::take(&mut self.current_frames);
		calls.reverse();
		if let Some(&idx) = self.stack_index.get(&(thread, calls.clone())) {
			self.stacks[idx].2 = self.stacks[idx].2.saturating_add(self.current_weight);
			return Ok(());
		}
		self.total_calls = self
			.total_calls
			.checked_add(calls.len())
			.ok_or_else(|| Error::Unreadable(String::from("perf script profile too large")))?;
		if self.total_calls > MAX_CALLS {
			return Err(Error::Unreadable(String::from("perf script profile too large")));
		}
		let idx = self.stacks.len();
		let key_calls = calls.clone();
		self.stacks.push((thread, calls, self.current_weight));
		self.stack_index.insert((thread, key_calls), idx);
		Ok(())
	}
}

/// Parses a `perf script` header line:
/// `comm pid[/tid] [[cpu]] sec.usec: [period] event:`
fn parse_header(line: &str) -> Option<Header<'_>> {
	if line.starts_with('\t') || line.trim_start().starts_with('#') {
		return None;
	}
	let (ts_start, ts_end, ts_us) = find_timestamp_token(line)?;
	let mut before = line[..ts_start].trim_end();
	let after = line[ts_end..].trim();
	if before.is_empty() || after.is_empty() {
		return None;
	}

	// Optional `[cpu]` before the timestamp.
	if let Some(body) = before.strip_suffix(']')
		&& let Some(open) = body.rfind('[')
	{
		let cpu = &body[open + 1..];
		let prefix = &body[..open];
		if !cpu.is_empty()
			&& cpu.bytes().all(|b| b.is_ascii_digit())
			&& (prefix.is_empty() || prefix.ends_with(char::is_whitespace))
		{
			before = prefix.trim_end();
		}
	}

	// Trailing `pid` or `pid/tid` separated from `comm` by whitespace.
	let (comm_raw, pid_tid) = before.rsplit_once(char::is_whitespace)?;
	let comm = comm_raw.trim();
	if comm.is_empty() {
		return None;
	}
	let (pid_str, tid_str) = match pid_tid.split_once('/') {
		Some((p, t)) => (p, Some(t)),
		None => (pid_tid, None),
	};
	if pid_str.is_empty() || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
		return None;
	}
	if let Some(t) = tid_str
		&& (t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()))
	{
		return None;
	}
	let pid: u32 = pid_str.parse().unwrap_or(0);

	// After timestamp: optional integer period + event name.
	let (first, rest) = match after.split_once(char::is_whitespace) {
		Some((a, b)) => (a, b.trim_start()),
		None => (after, ""),
	};
	let (weight, event) = if !rest.is_empty()
		&& let Ok(period) = first.parse::<u64>()
	{
		let ev = rest.split_whitespace().next()?;
		(period.max(1), ev)
	} else {
		(1, first)
	};
	if event.is_empty()
		|| !event
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'/' | b'.'))
	{
		return None;
	}

	Some(Header { comm, pid, ts_us, weight })
}

/// Finds the first whitespace-delimited `<digits>.<digits>:` timestamp token in
/// `line`, returning `(start, end, timestamp_us)`.
fn find_timestamp_token(line: &str) -> Option<(usize, usize, u64)> {
	let bytes = line.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		while i < bytes.len() && bytes[i].is_ascii_whitespace() {
			i += 1;
		}
		let start = i;
		while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
			i += 1;
		}
		if start < i
			&& let Some(ts_us) = parse_timestamp_us(&line[start..i])
		{
			return Some((start, i, ts_us));
		}
	}
	None
}

/// Parses `<digits>.<digits>:` into microseconds.
fn parse_timestamp_us(token: &str) -> Option<u64> {
	let body = token.strip_suffix(':')?;
	let (sec_str, frac_str) = body.split_once('.')?;
	if sec_str.is_empty()
		|| frac_str.is_empty()
		|| !sec_str.bytes().all(|b| b.is_ascii_digit())
		|| !frac_str.bytes().all(|b| b.is_ascii_digit())
	{
		return None;
	}
	let sec: u64 = sec_str.parse().ok()?;
	let mut frac_us = 0u64;
	let mut digits = 0u32;
	for b in frac_str.bytes().take(6) {
		frac_us = frac_us * 10 + u64::from(b - b'0');
		digits += 1;
	}
	while digits < 6 {
		frac_us *= 10;
		digits += 1;
	}
	Some(sec.saturating_mul(1_000_000).saturating_add(frac_us))
}

/// Parses one `perf script` stack frame line (`<hex-ip> <symbol+0xoff>
/// (<dso>)`).
fn parse_frame(frame: &str) -> Option<(String, Option<&str>)> {
	let (ip_raw, rest) = frame.trim().split_once(char::is_whitespace)?;
	let ip = ip_raw
		.strip_prefix("0x")
		.or_else(|| ip_raw.strip_prefix("0X"))
		.unwrap_or(ip_raw);
	if ip.is_empty() || !ip.bytes().all(|b| b.is_ascii_hexdigit()) {
		return None;
	}
	let rest = rest.trim();
	if rest.is_empty() {
		return None;
	}
	let (symbol, dso) = split_dso(rest).unwrap_or((rest, ""));
	let module = dso_module(dso);
	let symbol = strip_offset(symbol);
	let name = if !symbol.is_empty() && symbol != "[unknown]" {
		symbol.to_owned()
	} else if let Some(module) = module.filter(|_| !dso.starts_with('[')) {
		format!("{module} + 0x{ip}")
	} else if let Some(kind) = dso
		.strip_prefix('[')
		.and_then(|s| s.strip_suffix(']'))
		.filter(|d| *d != "unknown")
	{
		if dso.starts_with("[kernel.") {
			String::from("[kernel]")
		} else {
			kind.to_owned()
		}
	} else {
		String::from("[unknown]")
	};
	Some((name, module))
}

/// Splits `symbol (dso)` at the trailing balanced parenthesized group.
fn split_dso(rest: &str) -> Option<(&str, &str)> {
	let body = rest.strip_suffix(')')?;
	let mut depth = 0_u32;
	for (at, c) in body.char_indices().rev() {
		match c {
			')' => depth += 1,
			'(' if depth == 0 => return Some((body[..at].trim_end(), &body[at + 1..])),
			'(' => depth -= 1,
			_ => {},
		}
	}
	None
}

/// Normalizes a DSO name from `perf script` into a short module label.
fn dso_module(dso: &str) -> Option<&str> {
	let dso = dso.trim();
	let dso = dso.strip_suffix(" (deleted)").unwrap_or(dso);
	if dso.is_empty() || dso == "[unknown]" {
		return None;
	}
	if dso.starts_with("[kernel.") {
		return Some("kernel");
	}
	if let Some(inner) = dso.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
		return Some(inner);
	}
	Some(dso.rsplit('/').next().unwrap_or(dso))
}

/// Strips a trailing `+0x<hex>` instruction offset from `symbol`.
fn strip_offset(symbol: &str) -> &str {
	match symbol.rsplit_once("+0x") {
		Some((name, offset))
			if !name.is_empty()
				&& !offset.is_empty()
				&& offset.bytes().all(|b| b.is_ascii_hexdigit()) =>
		{
			name
		},
		_ => symbol,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::profiling::{Parser, Shape, parse};

	const PERF_OUTPUT: &str = "# ========
# captured on : Thu Oct  3 04:09:11 2026
# ========
aiden 4242 [001] 100.000000:   1000000 cycles:ppp:
	ffffffff9a2b0000 __schedule+0x2f1 ([kernel.kallsyms])
	    55d0c0ffee10 _RNvCsii7vCWDu1Iz_4tern4main+0x1c (/opt/aiden/bin/aiden)
	    7f3a1b200000 __libc_start_main (/usr/lib/x86_64-linux-gnu/libc.so.6)

     Web Content 4242/4250 [002] 100.250000:    500000 cycles:
	    7f3a1c000123 [unknown] (/usr/lib/libfoo.so.1)
	    55d0c0ffee20 std::vector<int>::push_back(int const&)+0x1c (/opt/aiden/bin/aiden)

aiden 4242 [001] 100.500000:   1000000 cycles:ppp:
	ffffffff9a2b0000 __schedule+0x2f1 ([kernel.kallsyms])
	    55d0c0ffee10 _RNvCsii7vCWDu1Iz_4tern4main+0x1c (/opt/aiden/bin/aiden)
	    7f3a1b200000 __libc_start_main (/usr/lib/x86_64-linux-gnu/libc.so.6)
";

	#[test]
	fn parses_perf_script_with_headers_periods_demangling_and_reversing() {
		let p = parse(PERF_OUTPUT).expect("perf script");
		assert_eq!(p.meta.tool, "perf");
		assert_eq!(p.meta.process, "aiden");
		assert_eq!(p.meta.pid, 4242);
		assert_eq!(p.meta.duration_ms, 500);
		assert!(!p.meta.time_weighted);
		assert_eq!(p.threads, ["aiden", "Web Content"]);
		assert_eq!(p.samples(), 2_500_000);

		let names = |s: &crate::profiling::Stack| {
			p.calls(s)
				.iter()
				.map(|&f| p.frames[f as usize].name.as_str())
				.collect::<Vec<_>>()
		};
		assert_eq!(p.stacks.len(), 2);
		assert_eq!(p.stacks[0].weight, 2_000_000);
		assert_eq!(names(&p.stacks[0]), ["__libc_start_main", "aiden::main", "__schedule"]);
		assert_eq!(p.module(p.calls(&p.stacks[0])[0]), Some("libc.so.6"));
		assert_eq!(p.module(p.calls(&p.stacks[0])[1]), Some("aiden"));
		assert_eq!(p.module(p.calls(&p.stacks[0])[2]), Some("kernel"));

		assert_eq!(p.stacks[1].weight, 500_000);
		assert_eq!(names(&p.stacks[1]), [
			"std::vector<int>::push_back(int const&)",
			"libfoo.so.1 + 0x7f3a1c000123",
		]);
		assert_eq!(p.module(p.calls(&p.stacks[1])[1]), Some("libfoo.so.1"));

		let tree = p.tree(Shape::default());
		assert_eq!(tree.nodes[0].total, 2_500_000);
	}

	#[test]
	fn parses_perf_script_without_period_or_cpu_and_streams_chunks() {
		let text = "app 99 12.345678: cpu-clock:\n\t7fff1234 leaf+0x4 (/bin/app)\n\t7fff1000 root \
		            (/bin/app)\n";
		let expected = parse(text).expect("perf script without cpu/period");
		assert_eq!(expected.samples(), 1);
		assert_eq!(expected.threads, ["app"]);
		let calls: Vec<&str> = expected
			.calls(&expected.stacks[0])
			.iter()
			.map(|&f| expected.frames[f as usize].name.as_str())
			.collect();
		assert_eq!(calls, ["root", "leaf"]);

		// Verify streaming across tiny chunk boundaries.
		let mut parser = Parser::new();
		for chunk in PERF_OUTPUT.as_bytes().chunks(5) {
			parser.feed(chunk).expect("chunk");
		}
		let streamed = parser.finish().expect("streamed perf script");
		assert_eq!(streamed.samples(), 2_500_000);
		assert_eq!(streamed.threads, ["aiden", "Web Content"]);
	}

	#[test]
	fn header_detection_rejects_folded_stacks_and_empty_samples() {
		assert!(!is_header("main;work 42"));
		assert!(!is_header("foo.123:bar;baz 5"));
		assert!(is_header("aiden 4242 [001] 123.456789: 1000 cycles:"));
		assert!(is_header("kworker/u16:2 55 [000] 10.000500: 1 cpu-clock:"));
		assert!(is_header("app 99 12.345678: cycles:"));
		// Header with no frames -> Empty
		let empty = "aiden 4242 [001] 100.000000: 1000 cycles:\n\n";
		assert!(matches!(parse(empty), Err(Error::Empty)));
	}
}
