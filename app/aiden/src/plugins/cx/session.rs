//! Session inspection method registration.

use mlua::{UserDataMethods, Value};

use super::{SessionCx, borrow, lua_id, read::resolve, resolve_spec};

/// Registers session inspection on each scoped context.
pub(super) fn methods<'a, M: UserDataMethods<SessionCx<'a>>>(methods: &mut M) {
	methods.add_method("panes", |lua, cx, ()| {
		let app = borrow(&cx.app)?;
		let list = lua.create_table()?;
		for input in super::super::PaneInput::all(&app.session) {
			list.push(super::super::window::pane_table(lua, &input)?)?;
		}
		Ok(list)
	});
	methods.add_method("tabs", |lua, cx, ()| {
		let app = borrow(&cx.app)?;
		let list = lua.create_table()?;
		for input in super::super::TabInput::all(&app.session) {
			list.push(super::super::window::tab_table(lua, &input)?)?;
		}
		Ok(list)
	});
	methods.add_method("focused", |_, cx, ()| Ok(borrow(&cx.app)?.session.focus_id().map(lua_id)));
	methods.add_method("resolve", |_, cx, spec: String| {
		Ok(resolve_spec(&borrow(&cx.app)?.session, &spec).map(lua_id))
	});
	methods.add_method("clear_alert", |_, cx, spec: Value| {
		let mut app = borrow(&cx.app)?;
		let Some(pane) = resolve(&app, spec)? else {
			return Ok(false);
		};
		Ok(app.session.clear_alert(pane))
	});
}
