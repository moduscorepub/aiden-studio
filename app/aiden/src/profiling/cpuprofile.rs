//! Chrome/V8 CPU profiles: node ids describe a call tree and each sample's
//! delta is elapsed microseconds. Nodes and samples need not be ordered.

use std::collections::HashMap;

use serde::Deserialize;

use super::{Builder, Error, Meta, Profile};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CpuProfile {
	nodes:       Vec<Node>,
	samples:     Vec<u64>,
	time_deltas: Option<Vec<u64>>,
	start_time:  Option<f64>,
	end_time:    Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
	id:         u64,
	call_frame: CallFrame,
	#[serde(default)]
	children:   Vec<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallFrame {
	function_name: String,
	#[serde(default)]
	url:           String,
	#[serde(default = "unknown_position")]
	line_number:   i64,
	#[serde(default = "unknown_position")]
	column_number: i64,
}

const fn unknown_position() -> i64 {
	-1
}

fn invalid(message: impl std::fmt::Display) -> Error {
	Error::Unreadable(aiden_i18n::tr!(
		"cli.profiling_cpuprofile.invalid_cpu_profile",
		message = aiden_i18n::Arg::display(&message),
	))
}

pub(super) fn parse(bytes: &[u8]) -> Result<Profile, Error> {
	let input: CpuProfile = serde_json::from_slice(bytes).map_err(invalid)?;
	let n = input.nodes.len();
	if n == 0 {
		return Err(invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.no_nodes").into_owned()));
	}
	let mut ids = HashMap::with_capacity(n);
	for (index, node) in input.nodes.iter().enumerate() {
		if ids.insert(node.id, index).is_some() {
			return Err(invalid(
				aiden_i18n::tr!("cli.profiling_cpuprofile.duplicate_node_id").into_owned(),
			));
		}
	}
	let mut parents = vec![None; n];
	for (index, node) in input.nodes.iter().enumerate() {
		for child in &node.children {
			let &child = ids.get(child).ok_or_else(|| {
				invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.unknown_child_node").into_owned())
			})?;
			if parents[child].replace(index).is_some() {
				return Err(invalid(
					aiden_i18n::tr!("cli.profiling_cpuprofile.node_has_multiple_parents").into_owned(),
				));
			}
		}
	}
	let mut roots = parents
		.iter()
		.enumerate()
		.filter(|(_, parent)| parent.is_none());
	let root = roots.next().map(|(index, _)| index).ok_or_else(|| {
		invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.no_root_node").into_owned())
	})?;
	if roots.next().is_some() {
		return Err(invalid(
			aiden_i18n::tr!("cli.profiling_cpuprofile.multiple_root_nodes").into_owned(),
		));
	}
	// Reachability detects disconnected cycles without recursion, even for deep
	// trees.
	let mut depth = vec![0usize; n];
	let mut pending = vec![root];
	let mut visited = 0usize;
	while let Some(index) = pending.pop() {
		visited += 1;
		for child in &input.nodes[index].children {
			let child = ids[child];
			depth[child] = depth[index].checked_add(1).ok_or_else(|| {
				invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.tree_too_deep").into_owned())
			})?;
			pending.push(child);
		}
	}
	if visited != n {
		return Err(invalid(
			aiden_i18n::tr!("cli.profiling_cpuprofile.disconnected_or_cyclic_nodes").into_owned(),
		));
	}
	if input
		.time_deltas
		.as_ref()
		.is_some_and(|d| d.len() != input.samples.len())
	{
		return Err(invalid(
			aiden_i18n::tr!("cli.profiling_cpuprofile.sample_and_time_delta_counts_differ")
				.into_owned(),
		));
	}
	let timed = input
		.time_deltas
		.as_ref()
		.is_some_and(|d| d.iter().any(|&v| v != 0));
	let mut weights = vec![0u64; n];
	let mut total = 0u64;
	for (i, sample) in input.samples.iter().enumerate() {
		let &index = ids.get(sample).ok_or_else(|| {
			invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.unknown_sampled_node").into_owned())
		})?;
		let weight = if timed {
			input.time_deltas.as_ref().unwrap()[i]
		} else {
			1
		};
		weights[index] = weights[index].checked_add(weight).ok_or_else(|| {
			invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.sample_weight_overflow").into_owned())
		})?;
		total = total.checked_add(weight).ok_or_else(|| {
			invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.total_weight_overflow").into_owned())
		})?;
	}
	let duration_ms = match (input.start_time, input.end_time) {
		(Some(start), Some(end))
			if start.is_finite()
				&& end.is_finite()
				&& end >= start
				&& (end - start) / 1000.0 <= u64::MAX as f64 =>
		{
			((end - start) / 1000.0) as u64
		},
		(Some(_), Some(_)) => {
			return Err(invalid(
				aiden_i18n::tr!("cli.profiling_cpuprofile.invalid_recording_times").into_owned(),
			));
		},
		_ => 0,
	};
	// Builder stores flattened stacks; bound their total size before
	// constructing them so an adversarial chain with samples at every depth
	// cannot exhaust memory.
	let mut call_count = 0usize;
	for (index, &weight) in weights.iter().enumerate() {
		if weight > 0 {
			call_count = call_count.checked_add(depth[index] + 1).ok_or_else(|| {
				invalid(aiden_i18n::tr!("cli.profiling_cpuprofile.profile_too_large").into_owned())
			})?;
		}
	}
	if call_count > 16_000_000 || n > u32::MAX as usize {
		return Err(invalid(
			aiden_i18n::tr!("cli.profiling_cpuprofile.profile_too_large").into_owned(),
		));
	}
	let mut builder = Builder::new(Meta {
		tool: String::from("v8"),
		duration_ms,
		time_weighted: timed,
		..Meta::default()
	});
	let thread = builder.thread("Main thread");
	let frames: Vec<u32> = input
		.nodes
		.iter()
		.map(|node| {
			let frame = &node.call_frame;
			let name = if frame.function_name.is_empty() {
				"(anonymous)"
			} else {
				&frame.function_name
			};
			let name = if frame.line_number >= 0 {
				if frame.column_number >= 0 {
					format!("{name}:{}:{}", frame.line_number as u64 + 1, frame.column_number as u64 + 1)
				} else {
					format!("{name}:{}", frame.line_number as u64 + 1)
				}
			} else {
				name.to_owned()
			};
			builder.frame(&name, Some(&frame.url))
		})
		.collect();
	let synthetic_root = input.nodes[root].call_frame.function_name == "(root)";
	let mut calls = Vec::new();
	for (index, &weight) in weights.iter().enumerate() {
		if weight == 0 {
			continue;
		}
		calls.clear();
		let mut current = index;
		loop {
			if current != root || !synthetic_root || index == root {
				calls.push(frames[current]);
			}
			match parents[current] {
				Some(parent) => current = parent,
				None => break,
			}
		}
		calls.reverse();
		builder.stack(thread, &calls, weight);
	}
	Ok(builder.finish())
}
