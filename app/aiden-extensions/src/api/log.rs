//! `aiden.log.{debug,info,warn,error}(…)`: arguments joined like `print`,
//! logged through `tracing` (target `aiden::plugin`, field `plugin`).

use std::rc::Rc;

use mlua::{Lua, MultiValue, Table, Value};

use crate::vm::State;

/// Installs `aiden.log`.
pub(super) fn install(lua: &Lua, aiden: &Table, state: &Rc<State>) -> mlua::Result<()> {
	let log = lua.create_table()?;
	for level in ["debug", "info", "warn", "error"] {
		let plugin = state.id.clone();
		log.set(
			level,
			lua.create_function(move |_, args: MultiValue| {
				let text = join(&args);
				match level {
					"debug" => tracing::debug!(target: "aiden::plugin", plugin, "{text}"),
					"info" => tracing::info!(target: "aiden::plugin", plugin, "{text}"),
					"warn" => tracing::warn!(target: "aiden::plugin", plugin, "{text}"),
					_ => tracing::error!(target: "aiden::plugin", plugin, "{text}"),
				}
				Ok(())
			})?,
		)?;
	}
	aiden.set("log", log)
}

/// `args` through `tostring`, tab-separated.
fn join(args: &MultiValue) -> String {
	let mut text = String::new();
	for (i, arg) in args.iter().enumerate() {
		if i > 0 {
			text.push('\t');
		}
		match arg {
			Value::String(s) => text.push_str(&s.to_string_lossy()),
			other => text.push_str(&other.to_string().unwrap_or_else(|_| format!("{other:?}"))),
		}
	}
	text
}
