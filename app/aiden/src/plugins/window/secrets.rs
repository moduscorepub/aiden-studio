//! `aiden.secrets.get(name)` / `aiden.secrets.set(name, value?)`: a window
//! plugin's credentials in the app's secure storage
//! ([`aiden_secrets::secrets`]: the system keychain in a window, a fresh
//! in-memory store per boot in a headless session), each under the account
//! `plugin.<id>.<name>`, so one plugin never reads another's.
//!
//! The store can block on a keychain prompt, so every call takes the store
//! on the UI thread and runs on a thread of its own; the awaitable settles
//! on the UI thread once the window collects the VM's ready work. A bad name
//! or value fails the awaitable without touching the store.

use mlua::{AnyUserData, Lua, LuaString};
use aiden_extensions::vm::{Awaitable, Vm};

/// Most bytes of one secret.
const MAX_VALUE: usize = 64 * 1024;

/// Most bytes of a name.
const MAX_NAME: usize = 64;

/// The kind of every `aiden.secrets` awaitable.
const KIND: &str = "secrets";

/// The name of a store call's thread.
const THREAD: &str = "aiden-plugin-secrets";

/// Installs `aiden.secrets` in a window plugin's VM.
pub(super) fn install(vm: &Vm) -> mlua::Result<()> {
	let lua = vm.lua();
	let secrets = lua.create_table()?;
	let prefix = format!("plugin.{}.", vm.id());
	secrets.set(
		"get",
		lua.create_function(move |lua, name: LuaString| {
			let account = match account(&prefix, &name.as_bytes()) {
				Ok(account) => account,
				Err(error) => return failed(lua, format!("aiden.secrets.get: {error}")),
			};
			let store = aiden_secrets::secrets();
			Awaitable::off_thread(lua, KIND, THREAD, move || {
				store
					.get(&account)
					.map_err(|error| format!("aiden.secrets.get: {error}"))
			})
		})?,
	)?;
	let prefix = format!("plugin.{}.", vm.id());
	secrets.set(
		"set",
		lua.create_function(move |lua, (name, value): (LuaString, Option<LuaString>)| {
			let account = match account(&prefix, &name.as_bytes()) {
				Ok(account) => account,
				Err(error) => return failed(lua, format!("aiden.secrets.set: {error}")),
			};
			let value = match value.as_ref().map(LuaString::as_bytes) {
				Some(bytes) if bytes.len() > MAX_VALUE => {
					let error = aiden_i18n::tr!(
						"cli.plugins_window_secrets.aiden_secrets_set_the_value_is_bytes",
						value_1 = aiden_i18n::Arg::display(&(bytes.len())),
						MAX_VALUE = aiden_i18n::Arg::display(&MAX_VALUE),
					);
					return failed(lua, error);
				},
				Some(bytes) => Some(bytes.to_vec()),
				None => None,
			};
			let store = aiden_secrets::secrets();
			Awaitable::off_thread(lua, KIND, THREAD, move || {
				let stored = match value {
					Some(value) => store.set(&account, &value),
					None => store.delete(&account).map(drop),
				};
				stored
					.map(|()| None)
					.map_err(|error| format!("aiden.secrets.set: {error}"))
			})
		})?,
	)?;
	vm.api().set("secrets", secrets)
}

/// The store account of secret `name` for the plugin whose accounts start
/// with `prefix`.
///
/// # Errors
/// When `name` doesn't match `^[a-z0-9][a-z0-9._-]{0,63}$`.
fn account(prefix: &str, name: &[u8]) -> Result<String, String> {
	let valid = name.len() <= MAX_NAME
		&& name
			.first()
			.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
		&& name
			.iter()
			.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'));
	if !valid {
		let shown = String::from_utf8_lossy(&name[..name.len().min(MAX_NAME + 16)]);
		return Err(format!("bad name `{shown}` (names match [a-z0-9][a-z0-9._-]{{0,63}})"));
	}
	let mut account = String::with_capacity(prefix.len() + name.len());
	account.push_str(prefix);
	// Checked ASCII above.
	account.extend(name.iter().map(|&b| char::from(b)));
	Ok(account)
}

/// An awaitable that already failed with `error`.
fn failed(lua: &Lua, error: String) -> mlua::Result<AnyUserData> {
	let value = Awaitable::hold(lua, KIND)?;
	let id = value.borrow::<Awaitable>()?.id;
	Awaitable::settle(lua, id, Err(error));
	Ok(value)
}

#[cfg(test)]
mod tests {
	use std::time::{Duration, Instant};

	use mlua::{AnyUserData, Value};
	use aiden_extensions::{
		clock::Clock,
		vm::{Awaitable, Context, Owner, Profile, Setup, Vm},
	};

	/// The budget of the tests' calls into a VM: the window's 50 ms
	/// ([`Context::budget`]) would trip on a loaded run.
	const BUDGET: Duration = Duration::from_secs(10);

	/// A window VM of plugin `id` with `aiden.secrets`.
	fn plugin(dir: &tempfile::TempDir, id: &str) -> Vm {
		let vm = Vm::new(Setup {
			context: Context::Window,
			owner:   Owner {
				id: id.to_owned(),
				name: id.to_owned(),
				dir: dir.path().to_owned(),
				..Owner::default()
			},
			profile: Profile::Plugin,
			data:    dir.path().join(id),
			wake:    aiden_thread::Wake::Noop,
			clock:   Clock::default(),
		})
		.unwrap();
		super::install(&vm).unwrap();
		vm
	}

	/// Runs `code`, which returns an awaitable, and waits for its result: the
	/// bytes of a string, `None` for nil.
	fn run(vm: &Vm, code: &str) -> Result<Option<Vec<u8>>, String> {
		let data: AnyUserData = vm
			.call("test", BUDGET, |lua| lua.load(code).eval())
			.unwrap();
		let id = data.borrow::<Awaitable>().unwrap().id;
		let deadline = Instant::now() + Duration::from_secs(10);
		loop {
			drop(vm.ready());
			if let Some(result) = vm.outcome(id) {
				return result.map(|value| match value {
					Value::String(s) => Some(s.as_bytes().to_vec()),
					Value::Nil => None,
					other => panic!("unexpected {other:?}"),
				});
			}
			assert!(Instant::now() < deadline, "{code} never settled");
			std::thread::sleep(Duration::from_millis(1));
		}
	}

	#[test]
	fn set_get_and_delete_round_trip_any_bytes() {
		let dir = tempfile::tempdir().unwrap();
		let vm = plugin(&dir, "roundtrip");
		assert_eq!(run(&vm, r#"return aiden.secrets.get("api.key")"#), Ok(None));
		assert_eq!(run(&vm, r#"return aiden.secrets.set("api.key", "s3\0\255")"#), Ok(None));
		assert_eq!(run(&vm, r#"return aiden.secrets.get("api.key")"#), Ok(Some(b"s3\0\xff".to_vec())));
		assert_eq!(
			aiden_secrets::secrets().get("plugin.roundtrip.api.key"),
			Ok(Some(b"s3\0\xff".to_vec())),
			"stored under the plugin's account"
		);
		assert_eq!(run(&vm, r#"return aiden.secrets.set("api.key", nil)"#), Ok(None));
		assert_eq!(run(&vm, r#"return aiden.secrets.get("api.key")"#), Ok(None));
		assert_eq!(run(&vm, r#"return aiden.secrets.set("api.key")"#), Ok(None), "deleting nothing");
	}

	#[test]
	fn plugins_with_the_same_secret_name_do_not_collide() {
		let dir = tempfile::tempdir().unwrap();
		let (a, b) = (plugin(&dir, "collide-a"), plugin(&dir, "collide-b"));
		run(&a, r#"return aiden.secrets.set("token", "a")"#).unwrap();
		assert_eq!(run(&b, r#"return aiden.secrets.get("token")"#), Ok(None));
		run(&b, r#"return aiden.secrets.set("token", "b")"#).unwrap();
		assert_eq!(run(&a, r#"return aiden.secrets.get("token")"#), Ok(Some(b"a".to_vec())));
		assert_eq!(run(&b, r#"return aiden.secrets.get("token")"#), Ok(Some(b"b".to_vec())));
	}

	#[test]
	fn invalid_names_and_values_fail_the_awaitable_without_touching_the_store() {
		let dir = tempfile::tempdir().unwrap();
		let vm = plugin(&dir, "invalid");
		for name in ["", "Token", ".hidden", "a/b", "a b", &"x".repeat(65)] {
			let error = run(&vm, &format!("return aiden.secrets.set({name:?}, 'v')")).unwrap_err();
			assert!(error.starts_with("aiden.secrets.set: bad name"), "{name:?}: {error}");
			let error = run(&vm, &format!("return aiden.secrets.get({name:?})")).unwrap_err();
			assert!(error.starts_with("aiden.secrets.get: bad name"), "{name:?}: {error}");
		}
		assert_eq!(
			run(&vm, &format!("return aiden.secrets.set({:?}, 'v')", "x".repeat(64))),
			Ok(None)
		);
		let error =
			run(&vm, "return aiden.secrets.set('big', string.rep('x', 64 * 1024 + 1))").unwrap_err();
		assert!(error.contains("more than 65536"), "{error}");
		assert_eq!(run(&vm, "return aiden.secrets.set('big', string.rep('x', 64 * 1024))"), Ok(None));
		let accounts: Vec<String> = aiden_secrets::secrets()
			.accounts()
			.unwrap()
			.into_iter()
			.filter(|account| account.starts_with("plugin.invalid."))
			.collect();
		assert_eq!(accounts, [
			String::from("plugin.invalid.big"),
			format!("plugin.invalid.{}", "x".repeat(64))
		]);
	}
}
