use std::{error::Error, fs, path::PathBuf};

use mlua::{Function, Table};

use super::{write_atomic, write_atomic_with};
use crate::vm::{Context, Owner, Profile, Setup, Vm};

struct Store {
	_tmp: tempfile::TempDir,
	_vm:  Vm,
	path: PathBuf,
	get:  Function,
	set:  Function,
}

impl Store {
	fn new() -> Self {
		let tmp = tempfile::tempdir().unwrap();
		let data = tmp.path().join("data");
		let vm = Vm::new(Setup {
			context: Context::Host,
			owner:   Owner {
				id: "kv-test".into(),
				name: "KV Test".into(),
				dir: tmp.path().to_owned(),
				..Owner::default()
			},
			profile: Profile::Plugin,
			data:    data.clone(),
			wake:    aiden_thread::Wake::Noop,
			clock:   crate::clock::Clock::default(),
		})
		.unwrap();
		let kv: Table = vm.api().get("kv").unwrap();
		let get = kv.get("get").unwrap();
		let set = kv.get("set").unwrap();
		Self { _tmp: tmp, _vm: vm, path: data.join("kv.json"), get, set }
	}

	fn seed(&self) {
		self.set.call::<()>(("previous", "kept")).unwrap();
		assert_eq!(self.get.call::<String>("previous").unwrap(), "kept");
	}
}

fn external(error: &mlua::Error) -> &(dyn Error + 'static) {
	match error {
		mlua::Error::CallbackError { cause, .. } => external(cause),
		mlua::Error::ExternalError(cause) => cause.as_ref(),
		other => panic!("expected a typed external error, got {other:?}"),
	}
}

#[test]
fn editing_a_returned_table_does_not_change_subsequent_reads_or_writes() {
	let store = Store::new();
	fs::create_dir_all(store.path.parent().unwrap()).unwrap();
	fs::write(&store.path, br#"{"item":{"nested":[1,2]}}"#).unwrap();
	let item = store.get.call::<Table>("item").unwrap();
	item.get::<Table>("nested").unwrap().set(1, 42).unwrap();
	let again = store.get.call::<Table>("item").unwrap();
	assert_eq!(again.get::<Table>("nested").unwrap().get::<i64>(1).unwrap(), 1);
	store.set.call::<()>(("other", true)).unwrap();
	let saved: serde_json::Value = serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
	assert_eq!(saved["item"]["nested"], serde_json::json!([1, 2]));
}

#[test]
fn corrupt_reload_rejects_get_and_set_without_clobbering_keys() {
	let store = Store::new();
	store.seed();
	let corrupt = b"{invalid JSON that differs in length from the cached store";
	fs::write(&store.path, corrupt).unwrap();
	for _ in 0..3 {
		let error = store.get.call::<String>("previous").unwrap_err();
		assert!(external(&error).is::<serde_json::Error>());
		let error = store.set.call::<()>(("new", true)).unwrap_err();
		assert!(external(&error).is::<serde_json::Error>());
		assert_eq!(fs::read(&store.path).unwrap(), corrupt);
	}
	// Recovery must reload the repaired store, not a successful empty cache.
	fs::write(&store.path, br#"{"previous":"kept","other":"recovered"}"#).unwrap();
	store.set.call::<()>(("new", true)).unwrap();
	let saved: serde_json::Value = serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
	assert_eq!(saved, serde_json::json!({"previous": "kept", "other": "recovered", "new": true}));
}

#[test]
fn unreadable_reload_retries_without_clobbering_previous_keys() {
	let store = Store::new();
	store.seed();
	let backup = store.path.with_extension("saved");
	fs::rename(&store.path, &backup).unwrap();
	// A directory cannot be read as a JSON store even when tests run as root.
	// Restoring the original file also restores its original stamp.
	fs::create_dir(&store.path).unwrap();
	for _ in 0..3 {
		let error = store.get.call::<String>("previous").unwrap_err();
		assert!(external(&error).is::<std::io::Error>());
		let error = store.set.call::<()>(("new", true)).unwrap_err();
		assert!(external(&error).is::<std::io::Error>());
		assert!(store.path.is_dir());
	}
	fs::remove_dir(&store.path).unwrap();
	fs::rename(&backup, &store.path).unwrap();
	assert_eq!(store.get.call::<String>("previous").unwrap(), "kept");
	store.set.call::<()>(("new", true)).unwrap();
	let saved: serde_json::Value = serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
	assert_eq!(saved, serde_json::json!({"previous": "kept", "new": true}));
}

#[test]
fn metadata_errors_are_not_treated_as_missing_store() {
	let store = Store::new();
	store.seed();
	let data = store.path.parent().unwrap();
	let backup = data.with_extension("saved");
	fs::rename(data, &backup).unwrap();
	fs::write(data, b"not a directory").unwrap();
	for _ in 0..3 {
		let error = store.get.call::<String>("previous").unwrap_err();
		assert!(external(&error).is::<std::io::Error>());
		let error = store.set.call::<()>(("new", true)).unwrap_err();
		assert!(external(&error).is::<std::io::Error>());
		assert_eq!(fs::read(data).unwrap(), b"not a directory");
	}
	fs::remove_file(data).unwrap();
	fs::rename(&backup, data).unwrap();
	assert_eq!(store.get.call::<String>("previous").unwrap(), "kept");
}

#[test]
fn corrupt_initial_store_is_not_an_empty_store() {
	let store = Store::new();
	fs::write(&store.path, b"[]").unwrap();
	let error = store.get.call::<Option<String>>("missing").unwrap_err();
	assert!(external(&error).is::<serde_json::Error>());
	assert!(store.set.call::<()>(("new", true)).is_err());
	assert_eq!(fs::read(&store.path).unwrap(), b"[]");
}

#[test]
fn absent_or_deleted_store_is_empty() {
	let store = Store::new();
	assert_eq!(store.get.call::<Option<String>>("missing").unwrap(), None);
	store.seed();
	fs::remove_file(&store.path).unwrap();
	assert_eq!(store.get.call::<Option<String>>("previous").unwrap(), None);
	store.set.call::<()>(("new", true)).unwrap();
	let saved: serde_json::Value = serde_json::from_slice(&fs::read(&store.path).unwrap()).unwrap();
	assert_eq!(saved, serde_json::json!({"new": true}));
}

#[test]
fn partial_write_failures_remove_each_temporary_file() {
	let tmp = tempfile::tempdir().unwrap();
	let path = tmp.path().join("kv.json");
	fs::write(&path, b"previous contents").unwrap();
	for _ in 0..5 {
		let error = write_atomic_with(&path, |partial| {
			fs::write(partial, b"partial")?;
			Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "injected after partial write"))
		})
		.unwrap_err();
		assert_eq!(error.kind(), std::io::ErrorKind::WriteZero);
		assert_eq!(fs::read(&path).unwrap(), b"previous contents");
		assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
	}
	write_atomic(&path, b"replacement").unwrap();
	assert_eq!(fs::read(&path).unwrap(), b"replacement");
	assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[test]
fn rename_failures_remove_each_temporary_file() {
	let tmp = tempfile::tempdir().unwrap();
	let path = tmp.path().join("kv.json");
	fs::create_dir(&path).unwrap();
	for _ in 0..5 {
		assert!(write_atomic(&path, b"replacement").is_err());
		assert!(path.is_dir());
		assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
	}
}

#[test]
fn window_vm_writes_are_visible_immediately_and_coalesce_to_disk() {
	let tmp = tempfile::tempdir().unwrap();
	let data = tmp.path().join("data");
	let make_vm = |context| {
		Vm::new(Setup {
			context,
			owner: Owner {
				id: "kv-window-test".into(),
				name: "KV Window Test".into(),
				dir: tmp.path().to_owned(),
				..Owner::default()
			},
			profile: Profile::Plugin,
			data: data.clone(),
			wake: aiden_thread::Wake::Noop,
			clock: crate::clock::Clock::default(),
		})
		.unwrap()
	};
	let window = make_vm(Context::Window);
	let host = make_vm(Context::Host);
	let w_kv: Table = window.api().get("kv").unwrap();
	let w_get: Function = w_kv.get("get").unwrap();
	let w_set: Function = w_kv.get("set").unwrap();
	let h_kv: Table = host.api().get("kv").unwrap();
	let h_get: Function = h_kv.get("get").unwrap();

	for i in 1..=20 {
		w_set.call::<()>(("n", i)).unwrap();
	}
	assert_eq!(w_get.call::<i64>("n").unwrap(), 20);
	assert_eq!(h_get.call::<i64>("n").unwrap(), 20);
	super::flush(&data);
	let saved: serde_json::Value =
		serde_json::from_slice(&fs::read(data.join("kv.json")).unwrap()).unwrap();
	assert_eq!(saved, serde_json::json!({"n": 20}));
}
