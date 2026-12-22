//! Window structures for tests that publish and read them, as a daemon
//! keeps them for each window key.
// Their tests (`remote`, `web`) run on Unix alone.
#![cfg(unix)]

use serde_json::{Value, json};

/// A structure of one session, `space`, called `name`: one tab (`space +
/// 10`) of one block (`space + 20`).
pub fn one_session(space: u64, name: &str) -> Value {
	json!({
		"spaces": [{"id": space, "name": name}], "space": space,
		"tabs": [{"id": space + 10, "space": space, "name": null, "root": {"Leaf": space + 20},
			"focus": space + 20, "zoomed": false}],
		"panes": [{"id": space + 20, "cwd": "/", "command": null}],
	})
}

/// The names of the sessions of structure `layout`, in order.
pub fn session_names(layout: Option<&str>) -> Vec<String> {
	let value: Value = serde_json::from_str(layout.expect("a structure")).expect("reads");
	value["spaces"]
		.as_array()
		.expect("sessions")
		.iter()
		.map(|space| space["name"].as_str().expect("a name").to_owned())
		.collect()
}
