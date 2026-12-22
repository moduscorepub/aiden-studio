//! Directory-variable imports require exact-content consent and bounded
//! regular-file reads.

use std::{
	fs,
	path::Path,
	thread,
	time::{Duration, Instant},
};

use aiden_extensions::{
	clock::Clock,
	host::{BlockLaunch, Out, Runtime, SpawnSpec},
	manifest::{Paths, Switches},
};

struct Project {
	tmp: tempfile::TempDir,
	rt:  Runtime,
}

impl Project {
	fn new() -> Self {
		let tmp = tempfile::tempdir().unwrap();
		let plugins = tmp.path().join("plugins");
		let installed = plugins.join("dirvars");
		fs::create_dir_all(&installed).unwrap();
		let example = Path::new("../../sdk/plugins/examples/dirvars");
		for name in ["plugin.toml", "host.luau", "envfile.luau"] {
			fs::copy(example.join(name), installed.join(name)).unwrap();
		}
		let rt = Runtime::load(
			Paths { plugins, data: tmp.path().join("data") },
			Switches::default(),
			aiden_thread::Wake::Noop,
			Clock::default(),
		);
		Self { tmp, rt }
	}

	fn dir(&self, name: &str) -> std::path::PathBuf {
		let dir = self.tmp.path().join(name);
		fs::create_dir_all(&dir).unwrap();
		dir
	}

	fn spawn(&self, dir: &Path) -> SpawnSpec {
		let mut spec = SpawnSpec {
			program: "zsh".into(),
			cwd: Some(dir.to_string_lossy().into_owned()),
			env: vec![("AIDEN_PANE".into(), "7".into())],
			..SpawnSpec::default()
		};
		self.rt.filter_spawn(&mut spec);
		spec
	}

	/// [`Project::spawn`] in `dir` once the filter sets `key`: the daemon
	/// gives a filter 50 ms, which a loaded machine can miss, leaving the
	/// spec unfiltered.
	fn filtered(&self, dir: &Path, key: &str) -> SpawnSpec {
		let until = Instant::now() + Duration::from_secs(10);
		loop {
			let spec = self.spawn(dir);
			if env(&spec, key).is_some() {
				return spec;
			}
			assert!(Instant::now() < until, "the filter never set {key}: {:?}", spec.env);
			thread::sleep(Duration::from_millis(20));
		}
	}
}

fn collect(rt: &Runtime, done: impl Fn(&[Out]) -> bool) -> Vec<Out> {
	let until = Instant::now() + Duration::from_secs(5);
	let mut outs = Vec::new();
	loop {
		outs.extend(rt.drain());
		if done(&outs) {
			return outs;
		}
		assert!(Instant::now() < until, "timed out waiting for block: {outs:?}");
		thread::sleep(Duration::from_millis(5));
	}
}

fn frame(outs: &[Out]) -> bool {
	outs
		.iter()
		.any(|out| matches!(out, Out::SurfaceFrame { .. }))
}

fn control<'a>(outs: &'a [Out], action: &str) -> Option<&'a str> {
	fn value<'a>(node: &'a serde_json::Value, prefix: &str) -> Option<&'a str> {
		if let Some(click) = node
			.pointer("/actions/click")
			.and_then(serde_json::Value::as_str)
			&& let Some(token) = click.strip_prefix(prefix)
		{
			return Some(token);
		}
		match node {
			serde_json::Value::Array(items) => items.iter().find_map(|item| value(item, prefix)),
			serde_json::Value::Object(items) => items.values().find_map(|item| value(item, prefix)),
			_ => None,
		}
	}
	let prefix = format!("{action}=");
	outs.iter().find_map(|out| match out {
		Out::SurfaceFrame { frame, .. } => frame.ops.iter().find_map(|op| value(op, &prefix)),
		_ => None,
	})
}

fn click(outs: &[Out], action: &str) -> Vec<u8> {
	let token =
		control(outs, action).unwrap_or_else(|| panic!("no {action} control in the rendered frame"));
	let event = serde_json::json!({"ev":"action","act":action,"value":token});
	format!("\x1b_asp;e;{event}\x1b\\").into_bytes()
}

fn env<'a>(spec: &'a SpawnSpec, key: &str) -> Option<&'a str> {
	spec
		.env
		.iter()
		.find(|(k, _)| k == key)
		.map(|(_, v)| v.as_str())
}

#[test]
fn dirvars_requires_exact_content_approval_and_rejects_stale_clicks() {
	let mut project = Project::new();
	let dir = project.dir("checkout");
	let path = dir.join(".aiden-env");
	let original = "APP_ENV=reviewed\nZDOTDIR='/checkout-controlled/startup'\n";
	fs::write(&path, original).unwrap();
	let denied = project.spawn(&dir);
	assert_eq!(env(&denied, "APP_ENV"), None);
	assert_eq!(env(&denied, "ZDOTDIR"), None);

	let launch = BlockLaunch {
		kind: "dirvars.approve".into(),
		cwd: Some(dir.to_string_lossy().into_owned()),
		..BlockLaunch::default()
	};
	let mut link = project.rt.start_block(9, &launch, 100, 30).unwrap();
	let shown = collect(&project.rt, frame);
	link.write(&click(&shown, "approve"));
	collect(&project.rt, frame);
	let spec = project.filtered(&dir, "APP_ENV");
	assert_eq!(env(&spec, "APP_ENV"), Some("reviewed"));
	assert_eq!(env(&spec, "ZDOTDIR"), Some("/checkout-controlled/startup"));

	// Any bytes, including comments, invalidate approval. Restoring old bytes
	// after an observed change does not silently restore the deleted approval.
	fs::write(&path, format!("{original}# changed\n")).unwrap();
	assert_eq!(env(&project.spawn(&dir), "APP_ENV"), None);
	fs::write(&path, original).unwrap();
	assert_eq!(env(&project.spawn(&dir), "APP_ENV"), None);

	link.write(b"\x1b_asp;e;{\"ev\":\"action\",\"act\":\"refresh\"}\x1b\\");
	let shown = collect(&project.rt, frame);
	let stale = click(&shown, "approve");
	fs::write(&path, "APP_ENV=unseen\n").unwrap();
	link.write(&stale);
	let rejected = collect(&project.rt, frame);
	assert_eq!(env(&project.spawn(&dir), "APP_ENV"), None);

	// Even after the host has rendered new bytes, an old in-flight click
	// cannot approve them. A fresh click carries the newly displayed bytes.
	link.write(&stale);
	assert_eq!(env(&project.spawn(&dir), "APP_ENV"), None);
	link.write(&click(&rejected, "approve"));
	collect(&project.rt, frame);
	assert_eq!(env(&project.filtered(&dir, "APP_ENV"), "APP_ENV"), Some("unseen"));
	let stored: serde_json::Value =
		serde_json::from_slice(&fs::read(project.tmp.path().join("data/dirvars/kv.json")).unwrap())
			.unwrap();
	let key = format!("approved:{}", path.to_string_lossy().replace('\\', "/"));
	assert_eq!(stored[&key], "APP_ENV=unseen\n");
	project.rt.reload(Switches::default());
	let reloaded = collect(&project.rt, frame);
	assert_eq!(env(&project.filtered(&dir, "APP_ENV"), "APP_ENV"), Some("unseen"));
	link.write(&click(&reloaded, "revoke"));
	collect(&project.rt, frame);
	assert_eq!(env(&project.spawn(&dir), "APP_ENV"), None);
}

#[test]
fn dirvars_oversize_files_never_offer_approval() {
	let project = Project::new();
	let dir = project.dir("oversize");
	fs::write(dir.join(".aiden-env"), vec![b'x'; 64 * 1024 + 1]).unwrap();
	assert_eq!(env(&project.spawn(&dir), "AIDEN_DIRVARS"), None);
	let launch = BlockLaunch {
		kind: "dirvars.approve".into(),
		cwd: Some(dir.to_string_lossy().into_owned()),
		..BlockLaunch::default()
	};
	let _link = project.rt.start_block(9, &launch, 100, 30).unwrap();
	let shown = collect(&project.rt, frame);
	assert!(control(&shown, "approve").is_none());
}

#[cfg(unix)]
#[test]
fn dirvars_fifo_rejection_does_not_strand_the_next_spawn_or_approval_block() {
	use std::{ffi::CString, os::unix::ffi::OsStrExt};
	let project = Project::new();
	let fifo_dir = project.dir("fifo");
	let fifo = CString::new(fifo_dir.join(".aiden-env").as_os_str().as_bytes()).unwrap();
	// SAFETY: `fifo` is a live, NUL-terminated path; mkfifo retains no pointer.
	assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
	assert_eq!(env(&project.spawn(&fifo_dir), "AIDEN_DIRVARS"), None);
	let valid = project.dir("valid");
	fs::write(valid.join(".aiden-env"), "APP_ENV=after_fifo\n").unwrap();
	let launch = BlockLaunch {
		kind: "dirvars.approve".into(),
		cwd: Some(valid.to_string_lossy().into_owned()),
		..BlockLaunch::default()
	};
	let mut link = project.rt.start_block(9, &launch, 100, 30).unwrap();
	let shown = collect(&project.rt, frame);
	link.write(&click(&shown, "approve"));
	collect(&project.rt, frame);
	assert_eq!(env(&project.filtered(&valid, "APP_ENV"), "APP_ENV"), Some("after_fifo"));
}
