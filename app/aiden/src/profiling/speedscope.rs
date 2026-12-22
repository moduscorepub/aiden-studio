//! Speedscope JSON profiles (`https://www.speedscope.app/file-format-schema.json`,
//! `.speedscope.json`).
//!
//! Supports both `"sampled"` profiles (`samples` + `weights`) and `"evented"`
//! profiles (`O` open / `C` close timestamp events).

use serde::Deserialize;
use aiden_hash::HashMap;

use super::{Builder, Error, Meta, Profile, demangle};

/// Upper bound on total flattened call frames emitted from an untrusted file.
const MAX_CALLS: usize = 16_000_000;
/// Maximum call stack depth tracked when replaying evented profiles.
const MAX_STACK_DEPTH: usize = 4096;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpeedscopeFile {
	#[serde(default)]
	name:                 Option<String>,
	#[serde(default)]
	exporter:             Option<String>,
	#[serde(default)]
	active_profile_index: Option<usize>,
	shared:               Shared,
	profiles:             Vec<SpeedscopeProfile>,
}

#[derive(Deserialize)]
struct Shared {
	frames: Vec<SpeedscopeFrame>,
}

#[derive(Deserialize)]
struct SpeedscopeFrame {
	name: String,
	#[serde(default)]
	file: Option<String>,
	#[serde(default)]
	line: Option<i64>,
	#[serde(default)]
	col:  Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpeedscopeProfile {
	#[serde(rename = "type")]
	kind:        String,
	#[serde(default)]
	name:        String,
	#[serde(default)]
	unit:        String,
	#[serde(default)]
	start_value: Option<f64>,
	#[serde(default)]
	end_value:   Option<f64>,
	#[serde(default)]
	samples:     Vec<Vec<usize>>,
	#[serde(default)]
	weights:     Vec<f64>,
	#[serde(default)]
	events:      Vec<SpeedscopeEvent>,
}

#[derive(Deserialize)]
struct SpeedscopeEvent {
	#[serde(rename = "type")]
	kind:  String,
	frame: usize,
	at:    f64,
}

/// How a speedscope profile's unit converts to [`Profile`] weights.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
	Raw,
	Nanos,
	Micros,
	Millis,
	Seconds,
}

impl Unit {
	fn parse(unit: &str) -> Self {
		match unit.trim().to_ascii_lowercase().as_str() {
			"nanoseconds" => Self::Nanos,
			"microseconds" => Self::Micros,
			"milliseconds" => Self::Millis,
			"seconds" => Self::Seconds,
			_ => Self::Raw,
		}
	}

	const fn time_weighted(self) -> bool {
		!matches!(self, Self::Raw)
	}

	/// Multiplier to convert values in this unit into microseconds (or 1.0 for
	/// raw).
	const fn to_weight_factor(self) -> f64 {
		match self {
			Self::Raw | Self::Micros => 1.0,
			Self::Nanos => 0.001,
			Self::Millis => 1000.0,
			Self::Seconds => 1_000_000.0,
		}
	}

	/// Converts a span `(end - start)` into milliseconds when time-weighted.
	fn span_ms(self, span: f64) -> u64 {
		if !self.time_weighted() || !span.is_finite() || span <= 0.0 {
			return 0;
		}
		let ms = (span * self.to_weight_factor()) / 1000.0;
		if !ms.is_finite() || ms < 0.0 || ms > u64::MAX as f64 {
			0
		} else {
			ms.round() as u64
		}
	}
}

/// Parses speedscope JSON bytes into a [`Profile`].
pub(super) fn parse(bytes: &[u8]) -> Result<Profile, Error> {
	let file: SpeedscopeFile = serde_json::from_slice(bytes)
		.map_err(|err| Error::Unreadable(format!("invalid speedscope JSON: {err}")))?;
	if file.profiles.is_empty() {
		return Err(Error::Empty);
	}

	let active_idx = file
		.active_profile_index
		.filter(|&i| i < file.profiles.len())
		.unwrap_or(0);
	let active_unit = Unit::parse(&file.profiles[active_idx].unit);
	let duration_ms = file
		.profiles
		.iter()
		.filter_map(|prof| {
			let unit = Unit::parse(&prof.unit);
			let (start, end) = (prof.start_value?, prof.end_value?);
			(start.is_finite() && end.is_finite() && end >= start).then(|| unit.span_ms(end - start))
		})
		.max()
		.unwrap_or(0);

	let tool = file
		.exporter
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.unwrap_or("speedscope")
		.to_owned();
	let process = file.name.as_deref().map_or_default(str::trim).to_owned();

	let mut builder = Builder::new(Meta {
		process,
		pid: 0,
		path: None,
		tool,
		interval_us: 0,
		duration_ms,
		time_weighted: active_unit.time_weighted(),
		started: None,
	});

	let frames: Vec<u32> = file
		.shared
		.frames
		.iter()
		.map(|frame| {
			let raw = if frame.name.is_empty() {
				"(anonymous)"
			} else {
				&frame.name
			};
			let demangled = demangle(raw);
			let name = match (frame.line.filter(|&l| l > 0), frame.col.filter(|&c| c > 0)) {
				(Some(line), Some(col)) => format!("{demangled}:{line}:{col}"),
				(Some(line), None) => format!("{demangled}:{line}"),
				(None, _) => demangled.into_owned(),
			};
			let module = frame
				.file
				.as_deref()
				.map(str::trim)
				.filter(|s| !s.is_empty());
			builder.frame(&name, module)
		})
		.collect();

	let mut stacks: Vec<(u32, Vec<u32>, u64)> = Vec::new();
	let mut stack_index: HashMap<(u32, Vec<u32>), usize> = HashMap::default();
	let mut total_calls = 0usize;

	for (prof_idx, prof) in file.profiles.iter().enumerate() {
		let unit = Unit::parse(&prof.unit);
		let factor = unit.to_weight_factor();
		let thread_name = if prof.name.trim().is_empty() {
			if file.profiles.len() == 1 {
				String::from("Main thread")
			} else {
				format!("Thread {}", prof_idx + 1)
			}
		} else {
			prof.name.trim().to_owned()
		};
		let thread = builder.thread(&thread_name);

		match prof.kind.as_str() {
			"sampled" => {
				if prof.samples.len() != prof.weights.len() {
					return Err(Error::Unreadable(String::from(
						"speedscope sampled profile samples and weights length mismatch",
					)));
				}
				let mut acc_order: Vec<Vec<u32>> = Vec::new();
				let mut acc_weight: HashMap<Vec<u32>, f64> = HashMap::default();
				for (sample, &raw_weight) in prof.samples.iter().zip(&prof.weights) {
					if !raw_weight.is_finite() || raw_weight < 0.0 {
						return Err(Error::Unreadable(String::from(
							"speedscope sample has invalid weight",
						)));
					}
					if raw_weight == 0.0 || sample.is_empty() {
						continue;
					}
					let mut calls = Vec::with_capacity(sample.len());
					for &frame_idx in sample {
						let &id = frames.get(frame_idx).ok_or_else(|| {
							Error::Unreadable(String::from("speedscope sample references unknown frame"))
						})?;
						calls.push(id);
					}
					let scaled = raw_weight * factor;
					if !scaled.is_finite() {
						return Err(Error::Unreadable(String::from("speedscope sample weight overflow")));
					}
					if let Some(existing) = acc_weight.get_mut(&calls) {
						*existing += scaled;
					} else {
						acc_order.push(calls.clone());
						acc_weight.insert(calls, scaled);
					}
				}
				flush_accumulated(
					&mut stacks,
					&mut stack_index,
					&mut total_calls,
					thread,
					acc_order,
					acc_weight,
				)?;
			},
			"evented" => {
				let mut open_stack: Vec<usize> = Vec::new();
				let mut last_at: Option<f64> = None;
				let mut acc_order: Vec<Vec<u32>> = Vec::new();
				let mut acc_weight: HashMap<Vec<u32>, f64> = HashMap::default();

				for ev in &prof.events {
					if !ev.at.is_finite() {
						return Err(Error::Unreadable(String::from(
							"speedscope event has non-finite timestamp",
						)));
					}
					if ev.frame >= frames.len() {
						return Err(Error::Unreadable(String::from(
							"speedscope event references unknown frame",
						)));
					}
					if let Some(prev) = last_at
						&& !open_stack.is_empty()
					{
						let dt = ev.at - prev;
						if dt > 0.0 && dt.is_finite() {
							let scaled = dt * factor;
							if scaled.is_finite() && scaled > 0.0 {
								let calls: Vec<u32> = open_stack.iter().map(|&i| frames[i]).collect();
								if let Some(existing) = acc_weight.get_mut(&calls) {
									*existing += scaled;
								} else {
									acc_order.push(calls.clone());
									acc_weight.insert(calls, scaled);
								}
							}
						}
					}
					last_at = Some(ev.at);
					match ev.kind.as_str() {
						"O" => {
							if open_stack.len() < MAX_STACK_DEPTH {
								open_stack.push(ev.frame);
							}
						},
						"C" => {
							if open_stack.last() == Some(&ev.frame) {
								open_stack.pop();
							} else if let Some(pos) = open_stack.iter().rposition(|&f| f == ev.frame) {
								open_stack.remove(pos);
							}
						},
						other => {
							return Err(Error::Unreadable(format!(
								"unknown speedscope event type: {other}"
							)));
						},
					}
				}
				flush_accumulated(
					&mut stacks,
					&mut stack_index,
					&mut total_calls,
					thread,
					acc_order,
					acc_weight,
				)?;
			},
			other => {
				return Err(Error::Unreadable(format!("unknown speedscope profile type: {other}")));
			},
		}
	}

	for (thread, calls, weight) in stacks {
		builder.stack(thread, &calls, weight);
	}
	Ok(builder.finish())
}

fn flush_accumulated(
	stacks: &mut Vec<(u32, Vec<u32>, u64)>,
	stack_index: &mut HashMap<(u32, Vec<u32>), usize>,
	total_calls: &mut usize,
	thread: u32,
	acc_order: Vec<Vec<u32>>,
	mut acc_weight: HashMap<Vec<u32>, f64>,
) -> Result<(), Error> {
	for calls in acc_order {
		let val = acc_weight.remove(&calls).unwrap_or(0.0);
		if !val.is_finite() || val <= 0.0 {
			continue;
		}
		if val > u64::MAX as f64 {
			return Err(Error::Unreadable(String::from("speedscope weight overflow")));
		}
		let weight = (val.round() as u64).max(1);
		if let Some(&idx) = stack_index.get(&(thread, calls.clone())) {
			stacks[idx].2 = stacks[idx].2.saturating_add(weight);
			continue;
		}
		*total_calls = total_calls
			.checked_add(calls.len())
			.ok_or_else(|| Error::Unreadable(String::from("speedscope profile too large")))?;
		if *total_calls > MAX_CALLS {
			return Err(Error::Unreadable(String::from("speedscope profile too large")));
		}
		let idx = stacks.len();
		let key_calls = calls.clone();
		stacks.push((thread, calls, weight));
		stack_index.insert((thread, key_calls), idx);
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::profiling::{Shape, parse};

	#[test]
	fn parses_sampled_speedscope_profile() {
		let json = r#"{
			"$schema": "https://www.speedscope.app/file-format-schema.json",
			"version": "0.0.1",
			"name": "worker-bench",
			"exporter": "py-spy@0.3.14",
			"activeProfileIndex": 0,
			"shared": {
				"frames": [
					{"name": "main", "file": "app.py", "line": 10},
					{"name": "_RNvCsii7vCWDu1Iz_4tern4work", "file": "src/work.rs", "line": 42, "col": 5},
					{"name": "helper", "file": "app.py", "line": 25}
				]
			},
			"profiles": [
				{
					"type": "sampled",
					"name": "Main thread",
					"unit": "milliseconds",
					"startValue": 0,
					"endValue": 15,
					"samples": [[0, 1], [0, 2], [0, 1]],
					"weights": [4, 5, 6]
				}
			]
		}"#;
		let p = parse(json).expect("sampled speedscope");
		assert_eq!(p.meta.tool, "py-spy@0.3.14");
		assert_eq!(p.meta.process, "worker-bench");
		assert!(p.meta.time_weighted);
		assert_eq!(p.meta.duration_ms, 15);
		assert_eq!(p.threads, ["Main thread"]);
		// 4ms + 5ms + 6ms = 15_000 us
		assert_eq!(p.samples(), 15_000);

		let names = |s: &crate::profiling::Stack| {
			p.calls(s)
				.iter()
				.map(|&f| p.frames[f as usize].name.as_str())
				.collect::<Vec<_>>()
		};
		let work = p
			.stacks
			.iter()
			.find(|s| s.weight == 10_000)
			.expect("work stack");
		assert_eq!(names(work), ["main:10", "aiden::work:42:5"]);
		assert_eq!(p.module(p.calls(work)[1]), Some("src/work.rs"));
		let helper = p
			.stacks
			.iter()
			.find(|s| s.weight == 5_000)
			.expect("helper stack");
		assert_eq!(names(helper), ["main:10", "helper:25"]);
	}

	#[test]
	fn parses_evented_speedscope_profile() {
		let json = r#"{
			"$schema": "https://www.speedscope.app/file-format-schema.json",
			"shared": {
				"frames": [
					{"name": "outer", "file": "a.rs", "line": 1},
					{"name": "inner", "file": "a.rs", "line": 12}
				]
			},
			"profiles": [
				{
					"type": "evented",
					"name": "Render",
					"unit": "microseconds",
					"startValue": 0,
					"endValue": 100,
					"events": [
						{"type": "O", "frame": 0, "at": 0},
						{"type": "O", "frame": 1, "at": 15},
						{"type": "C", "frame": 1, "at": 45},
						{"type": "C", "frame": 0, "at": 100}
					]
				}
			]
		}"#;
		let p = parse(json).expect("evented speedscope");
		assert_eq!(p.meta.tool, "speedscope");
		assert!(p.meta.time_weighted);
		assert_eq!(p.threads, ["Render"]);
		assert_eq!(p.samples(), 100);

		let names = |s: &crate::profiling::Stack| {
			p.calls(s)
				.iter()
				.map(|&f| p.frames[f as usize].name.as_str())
				.collect::<Vec<_>>()
		};
		let outer_self = p
			.stacks
			.iter()
			.find(|s| names(s) == ["outer:1"])
			.expect("outer");
		assert_eq!(outer_self.weight, 70);
		let inner_self = p
			.stacks
			.iter()
			.find(|s| names(s) == ["outer:1", "inner:12"])
			.expect("inner");
		assert_eq!(inner_self.weight, 30);

		let tree = p.tree(Shape::default());
		assert_eq!(tree.nodes[0].total, 100);
	}

	#[test]
	fn rejects_malformed_speedscope_profiles() {
		// Mismatched samples and weights
		let mismatch = r#"{
			"$schema": "https://www.speedscope.app/file-format-schema.json",
			"shared": {"frames": [{"name": "a"}]},
			"profiles": [{"type": "sampled", "name": "t", "unit": "none", "samples": [[0]], "weights": [1, 2]}]
		}"#;
		assert!(matches!(parse(mismatch), Err(Error::Unreadable(_))));
		// Out-of-bounds frame index
		let oob = r#"{
			"$schema": "https://www.speedscope.app/file-format-schema.json",
			"shared": {"frames": [{"name": "a"}]},
			"profiles": [{"type": "sampled", "name": "t", "unit": "none", "samples": [[9]], "weights": [1]}]
		}"#;
		assert!(matches!(parse(oob), Err(Error::Unreadable(_))));
		// Empty profiles array
		let empty = r#"{
			"$schema": "https://www.speedscope.app/file-format-schema.json",
			"shared": {"frames": []},
			"profiles": []
		}"#;
		assert!(matches!(parse(empty), Err(Error::Empty)));
	}
}
