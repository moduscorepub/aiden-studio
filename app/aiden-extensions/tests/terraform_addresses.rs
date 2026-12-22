//! Terraform resource actions preserve complete addresses through the host
//! runtime.

use std::{
	fs,
	path::Path,
	thread,
	time::{Duration, Instant},
};

use serde_json::{Value, json};
use aiden_term::SurfaceId;
use aiden_lens::{Invocation, OutputLine, Registry};
use aiden_extensions::{
	clock::Clock,
	effect::Effect,
	host::{Out, Runtime, Target},
	manifest::{Paths, Switches},
};

fn collect(rt: &Runtime, done: impl Fn(&[Out]) -> bool) -> Vec<Out> {
	let until = Instant::now() + Duration::from_secs(5);
	let mut outs = Vec::new();
	loop {
		outs.extend(rt.drain());
		if done(&outs) {
			return outs;
		}
		assert!(Instant::now() < until, "timed out waiting for plugin output: {outs:?}");
		thread::sleep(Duration::from_millis(5));
	}
}

fn click_actions(node: &Value, actions: &mut Vec<String>) {
	if let Some(action) = node["p"]["actions"]["click"].as_str() {
		actions.push(action.to_owned());
	}
	for child in node["c"].as_array().into_iter().flatten() {
		click_actions(child, actions);
	}
}

#[test]
fn terraform_resource_click_copies_complete_special_character_addresses() {
	let tmp = tempfile::tempdir().unwrap();
	let plugins = tmp.path().join("plugins");
	let installed = plugins.join("terraform");
	fs::create_dir_all(&installed).unwrap();
	let example = Path::new("../../sdk/plugins/examples/terraform");
	for name in ["plugin.toml", "host.luau", "terraform.css"] {
		fs::copy(example.join(name), installed.join(name)).unwrap();
	}
	let rt = Runtime::load(
		Paths { plugins, data: tmp.path().join("data") },
		Switches::default(),
		aiden_thread::Wake::Noop,
		Clock::default(),
	);
	let addresses = [
		r#"terraform_data.item["a=b"]"#,
		r#"terraform_data.item["a==b:雪"]"#,
		r#"module.example.terraform_data.item["quoted\"=key\\tail"]"#,
	];
	let line = "terraform plan";
	let lenses = rt.lenses_for(7, Registry::default());
	let mut lens = lenses
		.open(&Invocation { line, typed: line, cwd: None })
		.expect("Terraform lens claimed");
	lens.opened(SurfaceId::new(3).unwrap());
	for address in addresses {
		lens.line(&OutputLine {
			text: format!("  # {address} will be created"),
			..OutputLine::default()
		});
	}
	lens.line(&OutputLine {
		text: "Plan: 3 to add, 0 to change, 0 to destroy.".into(),
		..OutputLine::default()
	});
	lens.finish(0);
	let outs = collect(&rt, |outs| {
		outs.iter().any(|out| {
			let Out::LensView { view: Some(view), .. } = out else {
				return false;
			};
			let mut actions = Vec::new();
			click_actions(view, &mut actions);
			actions.len() == addresses.len()
		})
	});
	let mut actions = Vec::new();
	let view = outs
		.iter()
		.rev()
		.find_map(|out| match out {
			Out::LensView { view: Some(view), .. } => Some(view),
			_ => None,
		})
		.unwrap();
	click_actions(view, &mut actions);
	assert_eq!(actions.len(), addresses.len());
	for (action, address) in actions.iter().zip(addresses) {
		// Surface custom actions separate act/value at the first '=' only.
		let (act, value) = action.split_once('=').expect("action carries a value");
		let event = json!({ "ev": "action", "act": act, "value": value }).to_string();
		rt.lens_event(7, 3, event, None, None);
		let outs = collect(&rt, |outs| outs.iter().any(|out| matches!(out, Out::Effects { .. })));
		let copied: Vec<&str> = outs
			.iter()
			.flat_map(|out| match out {
				Out::Effects { to: Target::Pane(7), effects } => effects.as_slice(),
				_ => &[],
			})
			.filter_map(|effect| match effect {
				Effect::Copy(text) => Some(text.as_str()),
				_ => None,
			})
			.collect();
		assert_eq!(copied, vec![address]);
	}
}
