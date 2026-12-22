//! Terminal output awaits shared by plugins and Companion.

use mlua::UserDataMethods;

use super::{SessionCx, app_id, borrow};

/// Registers `cx.session:settle` on each scoped context.
pub(super) fn methods<'a, M: UserDataMethods<SessionCx<'a>>>(methods: &mut M) {
	methods.add_method("settle", |lua, cx, (pane, ms): (i64, Option<u64>)| {
		let mut app = borrow(&cx.app)?;
		crate::plugins::pending::settle(lua, &mut app, app_id(pane), ms.unwrap_or(30_000))
	});
}
