//! Firefox Profiler (Gecko processed profile) JSON format.
//!
//! Reads column-oriented `samples`, `stackTable`, `frameTable`, `funcTable`,
//! `resourceTable`, and `stringArray`/`stringTable` (per-thread or shared)
//! into [`Profile`] call stacks.

use serde::Deserialize;
use aiden_hash::HashMap;

use super::{Builder, Error, Meta, Profile, demangle};

/// Upper bound on total flattened call frames emitted from an untrusted file.
const MAX_CALLS: usize = 16_000_000;
/// Maximum call stack depth walked in `stackTable`.
const MAX_STACK_DEPTH: usize = 4096;

#[derive(Deserialize)]
struct FirefoxProfile {
	meta:    FirefoxMeta,
	#[serde(default)]
	libs:    Vec<Lib>,
	#[serde(default)]
	shared:  Option<SharedStrings>,
	threads: Vec<Thread>,
}

#[derive(Deserialize)]
struct FirefoxMeta {
	#[serde(default)]
	interval: Option<f64>,
	#[serde(default)]
	product:  Option<String>,
}

#[derive(Deserialize)]
struct SharedStrings {
	#[serde(default, rename = "stringArray")]
	string_array: Vec<String>,
}

#[derive(Deserialize)]
struct Lib {
	#[serde(default)]
	name: String,
	#[serde(default)]
	path: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(untagged)]
enum IdVal {
	Int(i64),
	Uint(u64),
	Str(String),
	#[default]
	None,
}

impl IdVal {
	fn as_u32(&self) -> Option<u32> {
		match self {
			Self::Int(v) => u32::try_from(*v).ok(),
			Self::Uint(v) => u32::try_from(*v).ok(),
			Self::Str(s) => s.parse().ok(),
			Self::None => None,
		}
	}
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StrRef {
	Index(i64),
	Text(String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
	#[serde(default)]
	name:           String,
	#[serde(default)]
	process_name:   String,
	#[serde(default)]
	pid:            IdVal,
	#[serde(default)]
	libs:           Vec<Lib>,
	#[serde(default)]
	string_array:   Vec<String>,
	#[serde(default)]
	string_table:   Vec<String>,
	samples:        SamplesTable,
	stack_table:    StackTable,
	frame_table:    FrameTable,
	func_table:     FuncTable,
	#[serde(default)]
	resource_table: Option<ResourceTable>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SamplesTable {
	#[serde(default)]
	stack:       Vec<Option<i64>>,
	#[serde(default)]
	weight:      Option<Vec<Option<f64>>>,
	#[serde(default)]
	weight_type: Option<String>,
	#[serde(default)]
	time:        Option<Vec<Option<f64>>>,
	#[serde(default)]
	time_deltas: Option<Vec<Option<f64>>>,
	#[serde(default)]
	length:      Option<usize>,
}

#[derive(Deserialize)]
struct StackTable {
	#[serde(default)]
	frame:  Vec<Option<i64>>,
	#[serde(default)]
	prefix: Vec<Option<i64>>,
}

#[derive(Deserialize)]
struct FrameTable {
	#[serde(default)]
	func:   Vec<Option<i64>>,
	#[serde(default)]
	line:   Option<Vec<Option<i64>>>,
	#[serde(default)]
	column: Option<Vec<Option<i64>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FuncTable {
	#[serde(default)]
	name:          Vec<Option<i64>>,
	#[serde(default)]
	file_name:     Option<Vec<Option<StrRef>>>,
	#[serde(default)]
	line_number:   Option<Vec<Option<i64>>>,
	#[serde(default)]
	column_number: Option<Vec<Option<i64>>>,
	#[serde(default)]
	resource:      Option<Vec<Option<i64>>>,
}

#[derive(Deserialize)]
struct ResourceTable {
	#[serde(default)]
	lib:  Option<Vec<Option<i64>>>,
	#[serde(default)]
	name: Option<Vec<Option<i64>>>,
}

/// Parses Firefox Profiler JSON bytes into a [`Profile`].
pub(super) fn parse(bytes: &[u8]) -> Result<Profile, Error> {
	let input: FirefoxProfile = serde_json::from_slice(bytes)
		.map_err(|err| Error::Unreadable(format!("invalid Firefox profiler JSON: {err}")))?;
	if input.threads.is_empty() {
		return Err(Error::Empty);
	}

	let interval_us = input
		.meta
		.interval
		.filter(|v| v.is_finite() && *v > 0.0 && (*v * 1000.0) <= u64::MAX as f64)
		.map_or(0, |ms| (ms * 1000.0).round() as u64);

	let process = input
		.meta
		.product
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.or_else(|| {
			input
				.threads
				.iter()
				.map(|t| t.process_name.trim())
				.find(|s| !s.is_empty())
		})
		.unwrap_or_default()
		.to_owned();
	let pid = input
		.threads
		.iter()
		.find_map(|t| t.pid.as_u32())
		.unwrap_or(0);

	let mut builder = Builder::new(Meta {
		process,
		pid,
		path: None,
		tool: String::from("firefox"),
		interval_us,
		duration_ms: 0,
		time_weighted: false,
		started: None,
	});

	let shared_strings: &[String] = input
		.shared
		.as_ref()
		.map_or(&[], |s| s.string_array.as_slice());

	let mut stacks: Vec<(u32, Vec<u32>, u64)> = Vec::new();
	let mut stack_index: HashMap<(u32, Vec<u32>), usize> = HashMap::default();
	let mut total_calls = 0usize;
	let mut min_time_ms = f64::INFINITY;
	let mut max_time_ms = f64::NEG_INFINITY;
	let mut max_delta_span_ms = 0.0f64;
	let mut any_time_weighted = false;

	for (thread_idx, thread) in input.threads.iter().enumerate() {
		let strings: &[String] = if !thread.string_array.is_empty() {
			&thread.string_array
		} else if !thread.string_table.is_empty() {
			&thread.string_table
		} else {
			shared_strings
		};
		let libs: &[Lib] = if thread.libs.is_empty() {
			&input.libs
		} else {
			&thread.libs
		};

		// Track time span for duration_ms.
		if let Some(times) = &thread.samples.time {
			for t in times.iter().flatten().copied() {
				if t.is_finite() {
					if t < min_time_ms {
						min_time_ms = t;
					}
					if t > max_time_ms {
						max_time_ms = t;
					}
				}
			}
		} else if let Some(deltas) = &thread.samples.time_deltas {
			let sum: f64 = deltas
				.iter()
				.flatten()
				.copied()
				.filter(|v| v.is_finite() && *v > 0.0)
				.sum();
			if sum.is_finite() && sum > max_delta_span_ms {
				max_delta_span_ms = sum;
			}
		}

		let sample_count = thread
			.samples
			.length
			.map_or(thread.samples.stack.len(), |len| len.min(thread.samples.stack.len()));
		if sample_count == 0 {
			continue;
		}
		let stack_len = thread
			.stack_table
			.frame
			.len()
			.min(thread.stack_table.prefix.len());
		if stack_len == 0 {
			continue;
		}

		let thread_name = if !thread.name.trim().is_empty() {
			thread.name.trim().to_owned()
		} else if !thread.process_name.trim().is_empty() {
			thread.process_name.trim().to_owned()
		} else {
			format!("Thread {}", thread_idx + 1)
		};
		let thread_id = builder.thread(&thread_name);

		let has_weights = thread
			.samples
			.weight
			.as_ref()
			.is_some_and(|w| !w.is_empty());
		let tracing_ms = thread
			.samples
			.weight_type
			.as_deref()
			.is_some_and(|wt| wt.eq_ignore_ascii_case("tracing-ms"));
		if (has_weights && tracing_ms) || (!has_weights && interval_us > 0) {
			any_time_weighted = true;
		}

		let mut frame_cache: Vec<Option<u32>> = vec![None; thread.frame_table.func.len()];
		let mut calls: Vec<u32> = Vec::new();

		for i in 0..sample_count {
			let Some(raw_stack) = thread.samples.stack[i] else {
				continue;
			};
			let Ok(start_stack) = usize::try_from(raw_stack) else {
				continue;
			};
			if start_stack >= stack_len {
				return Err(Error::Unreadable(String::from(
					"Firefox profiler sample references out-of-bounds stack",
				)));
			}

			let weight =
				if let Some(weights) = thread.samples.weight.as_ref().filter(|w| !w.is_empty()) {
					match weights.get(i).copied().flatten() {
						Some(w) if w.is_finite() && w > 0.0 => {
							let scaled = if tracing_ms { w * 1000.0 } else { w };
							if !scaled.is_finite() || scaled > u64::MAX as f64 {
								return Err(Error::Unreadable(String::from(
									"Firefox profiler sample weight overflow",
								)));
							}
							(scaled.round() as u64).max(1)
						},
						Some(_) => continue,
						None => {
							if tracing_ms && interval_us > 0 {
								interval_us
							} else {
								1
							}
						},
					}
				} else if interval_us > 0 {
					interval_us
				} else {
					1
				};

			calls.clear();
			let mut cur = start_stack;
			let mut steps = 0usize;
			let max_steps = stack_len.min(MAX_STACK_DEPTH);
			loop {
				if steps >= max_steps {
					return Err(Error::Unreadable(String::from(
						"cycle or excessive depth in Firefox profiler stackTable",
					)));
				}
				steps += 1;
				if let Some(frame_idx) =
					thread.stack_table.frame[cur].and_then(|v| usize::try_from(v).ok())
					&& frame_idx < thread.frame_table.func.len()
				{
					let id = if let Some(cached) = frame_cache[frame_idx] {
						cached
					} else {
						let resolved = resolve_frame(
							frame_idx,
							&thread.frame_table,
							&thread.func_table,
							thread.resource_table.as_ref(),
							libs,
							strings,
							&mut builder,
						);
						frame_cache[frame_idx] = Some(resolved);
						resolved
					};
					calls.push(id);
				}
				match thread.stack_table.prefix[cur] {
					Some(prefix) if prefix >= 0 => {
						let next = prefix as usize;
						if next >= stack_len {
							return Err(Error::Unreadable(String::from(
								"out-of-bounds prefix in Firefox profiler stackTable",
							)));
						}
						cur = next;
					},
					_ => break,
				}
			}
			if calls.is_empty() {
				continue;
			}
			calls.reverse();

			if let Some(&idx) = stack_index.get(&(thread_id, calls.clone())) {
				stacks[idx].2 = stacks[idx].2.saturating_add(weight);
			} else {
				total_calls = total_calls
					.checked_add(calls.len())
					.ok_or_else(|| Error::Unreadable(String::from("Firefox profile too large")))?;
				if total_calls > MAX_CALLS {
					return Err(Error::Unreadable(String::from("Firefox profile too large")));
				}
				let idx = stacks.len();
				let key_calls = calls.clone();
				stacks.push((thread_id, calls.clone(), weight));
				stack_index.insert((thread_id, key_calls), idx);
			}
		}
	}

	let meta = builder.meta_mut();
	meta.time_weighted = any_time_weighted;
	if min_time_ms.is_finite() && max_time_ms.is_finite() && max_time_ms > min_time_ms {
		let span = max_time_ms - min_time_ms;
		if span.is_finite() && span <= u64::MAX as f64 {
			meta.duration_ms = span.round() as u64;
		}
	} else if max_delta_span_ms > 0.0 && max_delta_span_ms <= u64::MAX as f64 {
		meta.duration_ms = max_delta_span_ms.round() as u64;
	}

	for (thread, stack_calls, weight) in stacks {
		builder.stack(thread, &stack_calls, weight);
	}
	Ok(builder.finish())
}

/// Resolves one `frameTable` row through `funcTable`, `resourceTable`, and
/// `stringArray`/`stringTable` into an interned [`Builder`] frame id.
fn resolve_frame(
	frame_idx: usize,
	frame_table: &FrameTable,
	func_table: &FuncTable,
	resource_table: Option<&ResourceTable>,
	libs: &[Lib],
	strings: &[String],
	builder: &mut Builder,
) -> u32 {
	let Some(func_idx) = frame_table
		.func
		.get(frame_idx)
		.copied()
		.flatten()
		.and_then(|v| usize::try_from(v).ok())
	else {
		return builder.frame("[unknown]", None);
	};

	let raw_name = func_table
		.name
		.get(func_idx)
		.copied()
		.flatten()
		.map_or("", |i| str_at(strings, i));
	let raw_name = if raw_name.is_empty() {
		"[unknown]"
	} else {
		raw_name
	};
	let demangled = demangle(raw_name);

	let frame_line = frame_table
		.line
		.as_ref()
		.and_then(|col| col.get(frame_idx).copied().flatten())
		.filter(|&l| l > 0);
	let func_line = func_table
		.line_number
		.as_ref()
		.and_then(|col| col.get(func_idx).copied().flatten())
		.filter(|&l| l > 0);
	let line = frame_line.or(func_line);

	let frame_col = frame_table
		.column
		.as_ref()
		.and_then(|col| col.get(frame_idx).copied().flatten())
		.filter(|&c| c > 0);
	let func_col = func_table
		.column_number
		.as_ref()
		.and_then(|col| col.get(func_idx).copied().flatten())
		.filter(|&c| c > 0);
	let col = frame_col.or(func_col);

	let file = func_table
		.file_name
		.as_ref()
		.and_then(|col| col.get(func_idx).and_then(Option::as_ref))
		.map(|r| match r {
			StrRef::Index(i) => str_at(strings, *i),
			StrRef::Text(s) => s.as_str(),
		})
		.filter(|s| !s.is_empty());

	let lib_name = func_table
		.resource
		.as_ref()
		.and_then(|col| col.get(func_idx).copied().flatten())
		.and_then(|r| usize::try_from(r).ok())
		.and_then(|res_idx| {
			let rt = resource_table?;
			let from_lib = rt
				.lib
				.as_ref()
				.and_then(|col| col.get(res_idx).copied().flatten())
				.and_then(|l| usize::try_from(l).ok())
				.and_then(|l| libs.get(l))
				.map(|lib| {
					if lib.name.is_empty() {
						basename(&lib.path)
					} else {
						lib.name.as_str()
					}
				})
				.filter(|s| !s.is_empty());
			from_lib.or_else(|| {
				rt.name
					.as_ref()
					.and_then(|col| col.get(res_idx).copied().flatten())
					.map(|i| str_at(strings, i))
					.filter(|s| !s.is_empty())
			})
		});

	let module = lib_name.or(file);
	let name = if let Some(file) = file
		&& lib_name.is_some()
	{
		match (line, col) {
			(Some(l), Some(c)) => format!("{demangled} ({file}:{l}:{c})"),
			(Some(l), None) => format!("{demangled} ({file}:{l})"),
			(None, _) => format!("{demangled} ({file})"),
		}
	} else {
		match (line, col) {
			(Some(l), Some(c)) => format!("{demangled}:{l}:{c}"),
			(Some(l), None) => format!("{demangled}:{l}"),
			(None, _) => demangled.into_owned(),
		}
	};

	builder.frame(&name, module)
}

fn str_at(table: &[String], idx: i64) -> &str {
	usize::try_from(idx)
		.ok()
		.and_then(|i| table.get(i))
		.map_or("", String::as_str)
}

fn basename(path: &str) -> &str {
	path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::profiling::{Shape, parse};

	#[test]
	fn parses_firefox_profiler_column_tables_with_weights_and_resources() {
		let json = r#"{
			"meta": {
				"interval": 1,
				"product": "Firefox",
				"preprocessedProfileVersion": 48
			},
			"libs": [
				{"name": "libxul.so", "path": "/usr/lib/firefox/libxul.so"}
			],
			"threads": [
				{
					"name": "GeckoMain",
					"processName": "Parent Process",
					"pid": 2024,
					"stringArray": [
						"main",
						"_RNvCsii7vCWDu1Iz_4tern6render",
						"src/render.rs",
						"libxul.so"
					],
					"samples": {
						"stack": [1, 1, 0, null],
						"time": [0, 10, 20, 30],
						"weight": [2, 3, 5, 1],
						"weightType": "samples",
						"length": 4
					},
					"stackTable": {
						"frame": [0, 1],
						"prefix": [null, 0]
					},
					"frameTable": {
						"func": [0, 1],
						"line": [null, 77],
						"column": [null, 3]
					},
					"funcTable": {
						"name": [0, 1],
						"fileName": [null, 2],
						"lineNumber": [null, 70],
						"resource": [-1, 0]
					},
					"resourceTable": {
						"lib": [0],
						"name": [3]
					}
				}
			]
		}"#;
		let p = parse(json).expect("firefox profile");
		assert_eq!(p.meta.tool, "firefox");
		assert_eq!(p.meta.process, "Firefox");
		assert_eq!(p.meta.pid, 2024);
		assert_eq!(p.meta.interval_us, 1000);
		assert_eq!(p.meta.duration_ms, 30);
		assert!(!p.meta.time_weighted);
		assert_eq!(p.threads, ["GeckoMain"]);
		assert_eq!(p.samples(), 10);

		let names = |s: &crate::profiling::Stack| {
			p.calls(s)
				.iter()
				.map(|&f| p.frames[f as usize].name.as_str())
				.collect::<Vec<_>>()
		};
		let render = p
			.stacks
			.iter()
			.find(|s| names(s) == ["main", "aiden::render (src/render.rs:77:3)"])
			.expect("render stack");
		assert_eq!(render.weight, 5);
		assert_eq!(p.module(p.calls(render)[1]), Some("libxul.so"));

		let main_only = p
			.stacks
			.iter()
			.find(|s| names(s) == ["main"])
			.expect("main stack");
		assert_eq!(main_only.weight, 5);

		let tree = p.tree(Shape::default());
		assert_eq!(tree.nodes[0].total, 10);
	}

	#[test]
	fn weights_by_meta_interval_when_weight_column_absent_and_supports_string_table() {
		let json = r#"{
			"meta": {"interval": 0.5, "product": "Samply"},
			"threads": [
				{
					"name": "Worker",
					"stringTable": ["start", "compute", "calc.rs"],
					"samples": {"stack": [1, 1, 0], "length": 3},
					"stackTable": {"frame": [0, 1], "prefix": [-1, 0]},
					"frameTable": {"func": [0, 1], "line": [null, 15]},
					"funcTable": {"name": [0, 1], "fileName": [null, 2]}
				}
			]
		}"#;
		let p = parse(json).expect("interval-weighted firefox");
		assert!(p.meta.time_weighted);
		assert_eq!(p.meta.interval_us, 500);
		assert_eq!(p.threads, ["Worker"]);
		// 3 samples * 500 us = 1500 us
		assert_eq!(p.samples(), 1500);
		let names = |s: &crate::profiling::Stack| {
			p.calls(s)
				.iter()
				.map(|&f| p.frames[f as usize].name.as_str())
				.collect::<Vec<_>>()
		};
		let compute = p
			.stacks
			.iter()
			.find(|s| names(s) == ["start", "compute:15"])
			.expect("compute stack");
		assert_eq!(compute.weight, 1000);
		assert_eq!(p.module(p.calls(compute)[1]), Some("calc.rs"));
	}

	#[test]
	fn rejects_cyclic_and_out_of_bounds_firefox_tables() {
		let cyclic = r#"{
			"meta": {"interval": 1},
			"threads": [{
				"name": "Main",
				"stringArray": ["a", "b"],
				"samples": {"stack": [0]},
				"stackTable": {"frame": [0, 1], "prefix": [1, 0]},
				"frameTable": {"func": [0, 1]},
				"funcTable": {"name": [0, 1]}
			}]
		}"#;
		assert!(matches!(parse(cyclic), Err(Error::Unreadable(_))));

		let oob = r#"{
			"meta": {"interval": 1},
			"threads": [{
				"name": "Main",
				"stringArray": ["a"],
				"samples": {"stack": [99]},
				"stackTable": {"frame": [0], "prefix": [null]},
				"frameTable": {"func": [0]},
				"funcTable": {"name": [0]}
			}]
		}"#;
		assert!(matches!(parse(oob), Err(Error::Unreadable(_))));

		let empty = r#"{"meta": {"interval": 1}, "threads": []}"#;
		assert!(matches!(parse(empty), Err(Error::Empty)));
	}
}
