//! Shared Longrun history updates every real host block, including idle
//! instances, and its host widget counts the commands running past the
//! threshold as they cross it.

use std::{
	fs,
	path::Path,
	thread,
	time::{Duration, Instant},
};

use serde_json::json;
use aiden_extensions::{
	clock::Clock,
	host::{BlockLaunch, HostEvent, Out, PaneInfo, Runtime},
	manifest::{Paths, Switches},
	replica::{Scene, UiOp},
};

fn shows(scene: &Scene, text: &str) -> bool {
	scene
		.checkpoint()
		.iter()
		.any(|op| matches!(op, UiOp::Text(_, v) if v.contains(text)))
}

fn receive(rt: &Runtime, screens: &mut [(u64, Scene)], done: impl Fn(&[(u64, Scene)]) -> bool) {
	let deadline = Instant::now() + Duration::from_secs(5);
	loop {
		for output in rt.drain() {
			if let Out::UiReplica { pane, frame, .. } = output
				&& let Some((_, scene)) = screens.iter_mut().find(|(id, _)| *id == pane)
			{
				if frame.base == 0 {
					*scene = Scene::default();
				}
				scene.patch(&frame.ops).unwrap();
			}
		}
		if done(screens) {
			return;
		}
		assert!(Instant::now() < deadline, "block views did not reach the expected state");
		thread::sleep(Duration::from_millis(5));
	}
}

/// The example installed in `temp`, its kv store holding `kv`, loaded.
fn longrun(temp: &Path, kv: &serde_json::Value) -> (Runtime, std::path::PathBuf) {
	let plugins = temp.join("plugins");
	let installed = plugins.join("longrun");
	let data = temp.join("data");
	let store = data.join("longrun/kv.json");
	fs::create_dir_all(&installed).unwrap();
	fs::create_dir_all(store.parent().unwrap()).unwrap();
	let example = Path::new("../../sdk/plugins/examples/longrun");
	for name in ["plugin.toml", "host.luau", "window.luau", "common.luau", "ui.luau", "pane.css"] {
		fs::copy(example.join(name), installed.join(name)).unwrap();
	}
	fs::write(&store, kv.to_string()).unwrap();
	let runtime = Runtime::load(
		Paths { plugins, data },
		Switches::default(),
		aiden_thread::Wake::Noop,
		Clock::default(),
	);
	(runtime, store)
}

#[test]
fn shared_history_and_threshold_refresh_every_idle_block() {
	let temp = tempfile::tempdir().unwrap();
	let history = json!({
		"history": [{"line":"sleep 20", "cwd":"/tmp", "took_ms":20000, "status":0, "at":0}]
	});
	let (runtime, store) = longrun(temp.path(), &history);
	runtime.set_panes(vec![PaneInfo { pane: 1, ..PaneInfo::default() }, PaneInfo {
		pane: 2,
		..PaneInfo::default()
	}]);
	let launch = BlockLaunch { kind: "longrun.slow".into(), ..BlockLaunch::default() };
	let mut first = runtime.start_block(1, &launch, 100, 30).unwrap();
	let _second = runtime.start_block(2, &launch, 100, 30).unwrap();
	for pane in [1, 2] {
		runtime.ui_subscribe(pane, 10);
	}
	let mut screens = [1, 2].map(|pane| (pane, Scene::default()));
	receive(&runtime, &mut screens, |screens| {
		screens.iter().all(|(_, screen)| shows(screen, "sleep 20"))
	});

	first.write(b"c");
	receive(&runtime, &mut screens, |screens| {
		screens.iter().all(|(_, screen)| !shows(screen, "sleep 20"))
	});
	let persisted: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
	assert!(persisted.get("history").is_none());

	first.write(b"+");
	receive(&runtime, &mut screens, |screens| {
		screens.iter().all(|(_, screen)| shows(screen, "20s"))
	});
	let persisted: serde_json::Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
	assert_eq!(persisted["threshold_ms"], 20000);
}

#[test]
fn the_slow_widget_counts_a_command_once_it_runs_past_the_threshold() {
	let temp = tempfile::tempdir().unwrap();
	let (runtime, _) = longrun(temp.path(), &json!({ "threshold_ms": 100 }));
	let shown = |what: &str, want: Option<&str>| {
		let deadline = Instant::now() + Duration::from_secs(5);
		loop {
			runtime.drain();
			let widgets = runtime.widgets();
			let slow = widgets.iter().find(|w| w.id == "slow").expect("the widget");
			if slow.view.as_ref().map(|v| v.text.as_str()) == want {
				return slow.clone();
			}
			assert!(Instant::now() < deadline, "waited for {what}: {widgets:?}");
			thread::sleep(Duration::from_millis(5));
		}
	};
	shown("the idle widget", None);
	let line = String::from("cargo build");
	runtime.hook(HostEvent::CommandStarted { pane: 3, line: line.clone(), cwd: None });
	let slow = shown("the command past its threshold", Some("1 slow"));
	let view = slow.view.expect("a view");
	assert_eq!(view.title.as_deref(), Some("cargo build"));
	assert_eq!(view.command.as_deref(), Some("plugin.longrun.show"));
	runtime.hook(HostEvent::CommandFinished { pane: 3, line, status: 0, took_ms: 150 });
	shown("the finished command gone", None);
}
