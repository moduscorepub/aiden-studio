//! Shared browser automation as VM-owned awaitables.

use mlua::{Table, UserData, UserDataMethods};
use aiden_extensions::{api::json, vm::Awaitable};

use super::{Shared, app_id, borrow};
use crate::view::automation;

/// The scoped browser executor exposed as `cx.browser`.
pub(super) struct BrowserCx<'a> {
	/// The window the call belongs to.
	pub(super) app: Shared<'a>,
}

impl UserData for BrowserCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("call", |lua, cx, op: Table| {
			let mut op = json::to_json(&mlua::Value::Table(op))?;
			op.get("op")
				.and_then(serde_json::Value::as_str)
				.ok_or_else(|| {
					mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_browser.browser_op_names_the_operation")
							.into_owned(),
					)
				})?;
			for field in ["block", "owner"] {
				if let Some(id) = op.get(field).and_then(serde_json::Value::as_i64) {
					op[field] = serde_json::json!(app_id(id));
				}
			}
			let value = Awaitable::hold(lua, "browser")?;
			let id = value.borrow::<Awaitable>()?.id;
			let mut app = borrow(&cx.app)?;
			automation::call(&mut app, lua, id, &op);
			Ok(value)
		});
	}
}
