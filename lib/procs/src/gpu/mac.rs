//! GPU accounting from the `IORegistry`: every `IOAccelerator` service's user
//! clients (one per Metal device a process opened) carry their creator
//! (`IOUserClientCreator`: "pid 123, name") and GPU time per command queue
//! (`AppUsage`: dictionaries with `accumulatedGPUTime` in nanoseconds); the
//! service's `PerformanceStatistics` carry `Device Utilization %` and the
//! memory the GPU has in use (`In use system memory`), the service itself its
//! cores (`gpu-core-count`).
//!
//! The registry has no per-process GPU memory, so `memory` is always `None`.

use std::{collections::HashMap, ffi::c_char, time::Instant};

use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_io_kit::{
	IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty,
	IORegistryEntryGetChildIterator, IOServiceGetMatchingServices, IOServiceMatching, io_object_t,
	kIOMainPortDefault,
};

use super::{Reading, Usage};

#[derive(Clone, Copy, Default)]
enum Cores {
	#[default]
	Unknown,
	Known(Option<u32>),
}

/// GPU reader over the `IORegistry`.
pub struct Gpu {
	/// GPU nanoseconds per pid at the previous reading.
	prev:  HashMap<u32, u64>,
	/// When the previous reading was taken.
	at:    Option<Instant>,
	/// Cached `gpu-core-count` summed over the accelerators.
	cores: Cores,
}

impl Gpu {
	pub fn new() -> Self {
		Self { prev: HashMap::new(), at: None, cores: Cores::Unknown }
	}

	/// Reads GPU time per process and the device utilization.
	pub fn sample(&mut self, _procs: &[(u32, u64)]) -> Reading {
		let Some(registry) = read(&mut self.cores, true) else {
			tracing::debug!("the IOKit registry has no IOAccelerator services; no GPU figures");
			self.prev.clear();
			self.at = None;
			return Reading::default();
		};
		let now = Instant::now();
		let wall = self
			.at
			.map(|at| now.duration_since(at).as_nanos() as f64)
			.filter(|&ns| ns > 0.0);
		self.at = Some(now);
		let procs = registry
			.times
			.iter()
			.map(|(&pid, &ns)| {
				let busy = match (self.prev.get(&pid), wall) {
					(Some(&before), Some(wall)) => {
						(ns.saturating_sub(before) as f64 / wall * 100.0).min(100.0) as f32
					},
					_ => 0.0,
				};
				(pid, Usage { busy: Some(busy), memory: None })
			})
			.collect();
		self.prev = registry.times;
		Reading {
			device: registry.device,
			procs,
			rest: Usage { busy: Some(0.0), memory: None },
			memory: registry.memory,
			cores: registry.cores,
		}
	}

	/// Reads only the device utilization, memory and cores, without the
	/// per-process GPU time.
	pub fn sample_device(&mut self) -> Reading {
		let Some(registry) = read(&mut self.cores, false) else {
			tracing::debug!("the IOKit registry has no IOAccelerator services; no GPU figures");
			return Reading::default();
		};
		Reading {
			device: registry.device,
			memory: registry.memory,
			cores: registry.cores,
			..Reading::default()
		}
	}
}

/// What one pass over the registry found.
struct Registry {
	/// Highest `Device Utilization %` over the accelerators.
	device: Option<f32>,
	/// Accumulated GPU nanoseconds per pid, summed over its clients and queues.
	times:  HashMap<u32, u64>,
	/// `In use system memory` summed over the accelerators.
	memory: Option<u64>,
	/// `gpu-core-count` summed over the accelerators.
	cores:  Option<u32>,
}

/// An `IOKit` object handle released on drop.
struct Object(io_object_t);

impl Drop for Object {
	fn drop(&mut self) {
		IOObjectRelease(self.0);
	}
}

impl Object {
	/// The next object of the iterator `self`.
	fn next(&self) -> Option<Self> {
		let next = IOIteratorNext(self.0);
		(next != 0).then_some(Self(next))
	}

	/// Property `key` of the registry entry `self`.
	fn property(&self, key: &CFString) -> Option<CFRetained<CFType>> {
		// SAFETY: `self` is a registry entry; `key` and the default allocator are
		// valid.
		unsafe { IORegistryEntryCreateCFProperty(self.0, Some(key), None, 0) }
	}
}

/// Walks the accelerators and their user clients; `None` when `IOKit` has none.
fn read(cores_cache: &mut Cores, include_procs: bool) -> Option<Registry> {
	// SAFETY: the class name is NUL-terminated.
	let matching = unsafe { IOServiceMatching(c"IOAccelerator".as_ptr()) }?;
	// SAFETY: a mutable dictionary is a dictionary.
	let matching: CFRetained<CFDictionary> = unsafe { CFRetained::cast_unchecked(matching) };
	let mut iter = 0;
	// SAFETY: `iter` receives an iterator we release; the call consumes
	// `matching`.
	if unsafe { IOServiceGetMatchingServices(kIOMainPortDefault, Some(matching), &mut iter) } != 0
		|| iter == 0
	{
		return None;
	}
	let services = Object(iter);

	let stats_key = CFString::from_static_str("PerformanceStatistics");
	let device_key = CFString::from_static_str("Device Utilization %");
	let memory_key = CFString::from_static_str("In use system memory");
	let mut registry = Registry {
		device: None,
		times:  HashMap::new(),
		memory: None,
		cores:  match *cores_cache {
			Cores::Known(c) => c,
			Cores::Unknown => None,
		},
	};
	let mut found = false;
	while let Some(service) = services.next() {
		let stats = service.property(&stats_key).and_then(dictionary);
		let number = |key: &CFString| stats.as_ref()?.get(key)?.downcast::<CFNumber>().ok();
		if let Some(device) = number(&device_key).and_then(|v| v.as_f64()) {
			registry.device = Some(registry.device.unwrap_or(0.0).max(device as f32));
		}
		if let Some(bytes) = number(&memory_key).and_then(|v| v.as_i64()) {
			registry.memory = Some(registry.memory.unwrap_or(0) + bytes.max(0) as u64);
		}
		found = true;
		if matches!(*cores_cache, Cores::Unknown) {
			let cores_key = CFString::from_static_str("gpu-core-count");
			if let Some(cores) = service
				.property(&cores_key)
				.and_then(|value| value.downcast::<CFNumber>().ok()?.as_i64())
				.and_then(|n| u32::try_from(n).ok())
			{
				registry.cores = Some(registry.cores.unwrap_or(0) + cores);
			}
		}

		if !include_procs {
			continue;
		}

		let mut per_proc = {
			let creator_key = CFString::from_static_str("IOUserClientCreator");
			let usage_key = CFString::from_static_str("AppUsage");
			let time_key = CFString::from_static_str("accumulatedGPUTime");
			let mut plane = [0 as c_char; 128];
			for (to, from) in plane.iter_mut().zip(c"IOService".to_bytes()) {
				*to = *from as c_char;
			}
			(creator_key, usage_key, time_key, plane)
		};

		let mut children = 0;
		// SAFETY: `service` is a registry entry, `plane` a NUL-terminated
		// io_name_t and `children` receives an iterator we release.
		if unsafe { IORegistryEntryGetChildIterator(service.0, &mut per_proc.3, &mut children) } != 0
			|| children == 0
		{
			continue;
		}
		let children = Object(children);
		while let Some(client) = children.next() {
			let Some(pid) = client
				.property(&per_proc.0)
				.and_then(|v| v.downcast::<CFString>().ok())
				.and_then(|creator| creator_pid(&creator.to_string()))
			else {
				continue;
			};
			let Some(usage) = client
				.property(&per_proc.1)
				.and_then(|v| v.downcast::<CFArray>().ok())
			else {
				continue;
			};
			// SAFETY: registry arrays hold CF objects.
			let usage: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(usage) };
			let ns: u64 = usage
				.iter()
				.filter_map(|queue| {
					dictionary(queue)?
						.get(&per_proc.2)?
						.downcast::<CFNumber>()
						.ok()?
						.as_i64()
				})
				.map(|ns| ns.max(0) as u64)
				.sum();
			*registry.times.entry(pid).or_default() += ns;
		}
	}
	if found && matches!(*cores_cache, Cores::Unknown) {
		*cores_cache = Cores::Known(registry.cores);
	}
	found.then_some(registry)
}

/// `value` as a dictionary of string keys.
fn dictionary(value: CFRetained<CFType>) -> Option<CFRetained<CFDictionary<CFString, CFType>>> {
	let dict = value.downcast::<CFDictionary>().ok()?;
	// SAFETY: registry dictionaries have string keys and CF object values.
	Some(unsafe { CFRetained::cast_unchecked(dict) })
}

/// The pid of an `IOUserClientCreator` value ("pid 123, name").
fn creator_pid(creator: &str) -> Option<u32> {
	creator
		.strip_prefix("pid ")?
		.split(',')
		.next()?
		.trim()
		.parse()
		.ok()
}
