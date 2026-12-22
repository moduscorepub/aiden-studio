//! GPU accounting from the PDH counters Task Manager reads: `\GPU
//! Engine(*)\Utilization Percentage` per engine instance
//! (`pid_<pid>_luid_…_eng_<n>_engtype_<type>`) and `\GPU Process Memory(*)\
//! Dedicated Usage` per process and adapter (`pid_<pid>_luid_…`).
//!
//! A process's GPU use is its busiest engine type (summed over that type's
//! engines and adapters); the device's is the busiest engine type summed over
//! all processes.

use std::{collections::HashMap, ptr};

use windows_sys::{
	Win32::System::Performance::{
		PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE,
		PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY,
		PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
		PdhGetFormattedCounterArrayW, PdhOpenQueryW,
	},
	core::PCWSTR,
};

use super::{Reading, Usage};

/// Values above 100 stay (several engines of one type).
const PDH_FMT_NOCAP100: PDH_FMT = 0x8000;

/// GPU reader over PDH counters; `None` when the counters are missing (no WDDM
/// 2 GPU).
pub struct Gpu {
	query: Option<Query>,
}

/// An open PDH query with the engine and memory counters.
struct Query {
	handle: PDH_HQUERY,
	engine: PDH_HCOUNTER,
	/// Null when the memory counter is missing.
	memory: PDH_HCOUNTER,
	/// Counter array buffer (`u64` for the items' alignment).
	buf:    Vec<u64>,
}

// SAFETY: PDH query and counter handles are not tied to the thread that opened
// them; the sampler uses them from one thread at a time.
unsafe impl Send for Query {}

impl Drop for Query {
	fn drop(&mut self) {
		// SAFETY: `handle` is a query we opened; closing it frees its counters.
		unsafe { PdhCloseQuery(self.handle) };
	}
}

impl Gpu {
	pub fn new() -> Self {
		let query = Query::open();
		if query.is_none() {
			tracing::debug!("the PDH GPU counters are unavailable; no GPU figures");
		}
		Self { query }
	}

	/// Collects the counters and reads them per process.
	pub fn sample(&mut self, _procs: &[(u32, u64)]) -> Reading {
		let Some(query) = &mut self.query else {
			return Reading::default();
		};
		// SAFETY: `handle` is an open query.
		let status = unsafe { PdhCollectQueryData(query.handle) };
		if status != 0 {
			tracing::debug!(status, "cannot collect the PDH GPU counters");
			return Reading::default();
		}

		// Utilization per (pid, engine type), summed over engines and adapters.
		let mut engines: HashMap<(u32, String), f64> = HashMap::new();
		items(query.engine, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut query.buf, |name, value| {
			let Some(pid) = instance_pid(name) else {
				return;
			};
			let Some((_, kind)) = name.rsplit_once("engtype_") else {
				return;
			};
			// SAFETY: the array was formatted as doubles.
			let percent = unsafe { value.Anonymous.doubleValue };
			*engines.entry((pid, kind.to_owned())).or_default() += percent;
		});
		let mut memory: HashMap<u32, u64> = HashMap::new();
		if !query.memory.is_null() {
			items(query.memory, PDH_FMT_LARGE, &mut query.buf, |name, value| {
				let Some(pid) = instance_pid(name) else {
					return;
				};
				// SAFETY: the array was formatted as 64-bit integers.
				let bytes = unsafe { value.Anonymous.largeValue };
				*memory.entry(pid).or_default() += bytes.max(0) as u64;
			});
		}

		let has_memory = !query.memory.is_null();
		let rest = Usage { busy: Some(0.0), memory: has_memory.then_some(0) };
		let mut procs: HashMap<u32, Usage> = HashMap::new();
		let mut kinds: HashMap<&str, f64> = HashMap::new();
		for ((pid, kind), &percent) in &engines {
			let usage = procs.entry(*pid).or_insert(rest);
			usage.busy = Some(usage.busy.unwrap_or(0.0).max(percent.min(100.0) as f32));
			*kinds.entry(kind.as_str()).or_default() += percent;
		}
		for (pid, bytes) in memory {
			procs.entry(pid).or_insert(rest).memory = Some(bytes);
		}
		let device = kinds
			.into_values()
			.reduce(f64::max)
			.map(|p| p.min(100.0) as f32);
		Reading { device: Some(device.unwrap_or(0.0)), procs, rest, ..Reading::default() }
	}

	/// Reads only device-level GPU utilization.
	pub fn sample_device(&mut self) -> Reading {
		self.sample(&[])
	}
}

impl Query {
	/// Opens the query and takes its first collection (rates need two).
	fn open() -> Option<Self> {
		let mut handle = ptr::null_mut();
		// SAFETY: `handle` receives a query we close on drop.
		if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut handle) } != 0 {
			return None;
		}
		let mut query =
			Self { handle, engine: ptr::null_mut(), memory: ptr::null_mut(), buf: Vec::new() };
		query.engine = query.counter("\\GPU Engine(*)\\Utilization Percentage")?;
		query.memory = query
			.counter("\\GPU Process Memory(*)\\Dedicated Usage")
			.unwrap_or(ptr::null_mut());
		// SAFETY: `handle` is an open query.
		unsafe { PdhCollectQueryData(query.handle) };
		Some(query)
	}

	/// Adds the counter at the English `path`.
	fn counter(&self, path: &str) -> Option<PDH_HCOUNTER> {
		let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
		let mut counter = ptr::null_mut();
		// SAFETY: `path` is NUL-terminated; the counter belongs to the query.
		(unsafe { PdhAddEnglishCounterW(self.handle, path.as_ptr(), 0, &mut counter) } == 0)
			.then_some(counter)
	}
}

/// Calls `f` with every valid instance name and value of the wildcard
/// `counter`.
fn items(
	counter: PDH_HCOUNTER,
	format: PDH_FMT,
	buf: &mut Vec<u64>,
	mut f: impl FnMut(&str, &PDH_FMT_COUNTERVALUE),
) {
	let mut count = 0;
	// Instances may appear between the size query and the read; retry a few
	// times.
	for _ in 0..4 {
		let mut size = (buf.len() * size_of::<u64>()) as u32;
		// SAFETY: `buf` is writable for `size` bytes and aligned for the items.
		let status = unsafe {
			PdhGetFormattedCounterArrayW(
				counter,
				format,
				&mut size,
				&mut count,
				buf.as_mut_ptr().cast(),
			)
		};
		if status == 0 {
			break;
		}
		count = 0;
		if status != PDH_MORE_DATA {
			tracing::debug!(status, "cannot read the PDH GPU counter values");
			return;
		}
		buf.resize((size as usize).div_ceil(size_of::<u64>()), 0);
	}
	// SAFETY: the call succeeded and wrote `count` items at the start of `buf`.
	let items = unsafe {
		std::slice::from_raw_parts(buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), count as usize)
	};
	let mut name = String::new();
	for item in items {
		let status = item.FmtValue.CStatus;
		if status != PDH_CSTATUS_VALID_DATA && status != PDH_CSTATUS_NEW_DATA {
			continue;
		}
		name.clear();
		// SAFETY: instance names are NUL-terminated strings inside `buf`.
		name.extend(
			char::decode_utf16(unsafe { wide(item.szName.cast_const()) }.iter().copied())
				.map(|c| c.unwrap_or('\u{fffd}')),
		);
		f(&name, &item.FmtValue);
	}
}

/// The NUL-terminated wide string at `p`.
///
/// # Safety
///
/// `p` must point to a NUL-terminated UTF-16 string that outlives the result.
const unsafe fn wide<'a>(p: PCWSTR) -> &'a [u16] {
	let mut len = 0;
	// SAFETY: the caller guarantees a terminator.
	while unsafe { *p.add(len) } != 0 {
		len += 1;
	}
	// SAFETY: `len` units before the terminator are readable.
	unsafe { std::slice::from_raw_parts(p, len) }
}

/// The pid of a GPU counter instance (`pid_1234_luid_…`).
fn instance_pid(name: &str) -> Option<u32> {
	let rest = name.strip_prefix("pid_")?;
	rest[..rest.find('_').unwrap_or(rest.len())].parse().ok()
}
