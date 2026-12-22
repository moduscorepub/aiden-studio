//! Display discovery and high-level screen sharing.

use mlua::{Table, UserData, UserDataMethods, Value};
use aiden_extensions::api::json;

use super::{Shared, app_id, borrow, lua_id, resolve_spec};
use crate::view::{Aiden, read::Caps, screen};

/// Scoped screen-sharing controls.
pub(super) struct ScreenCx<'a> {
	/// The owning window.
	pub(super) app: Shared<'a>,
}

fn pane(app: &Aiden, spec: Value) -> mlua::Result<u64> {
	let id = match spec {
		Value::Integer(id) => Some(app_id(id)),
		Value::Number(id)
			if id.is_finite() && id.fract() == 0.0 && id >= 0.0 && id <= (1u64 << 53) as f64 =>
		{
			Some(app_id(id as i64))
		},
		Value::String(spec) => resolve_spec(&app.session, &spec.to_str()?),
		_ => None,
	};
	id.filter(|id| app.session.pane(*id).is_some_and(|p| p.screen().is_some()))
		.ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_screen.screen_pane_not_found").into_owned(),
			)
		})
}

fn control(how: Option<&str>) -> mlua::Result<bool> {
	match how.unwrap_or("view") {
		"view" => Ok(false),
		"control" => Ok(true),
		_ => Err(mlua::Error::runtime(
			aiden_i18n::tr!("cli.plugins_cx_screen.how_must_be_view_or_control").into_owned(),
		)),
	}
}

impl UserData for ScreenCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("displays", |lua, cx, (): ()| {
			#[cfg(desktop)]
			{
				let (tx, rx) = flume::unbounded();
				aiden_thread::Builder::new("screen-displays", aiden_thread::Qos::User)
					.spawn(move || {
						let result = aiden_screen::source::displays(None)
							.map(|displays| {
								serde_json::Value::Array(
									displays
										.into_iter()
										.map(|d| {
											serde_json::json!({
												"id": d.id, "name": d.name, "width": d.width, "height": d.height,
												"scale": d.scale, "primary": d.primary,
											})
										})
										.collect(),
								)
							})
							.map_err(|e| e.message);
						let _ = tx.send(result);
					})
					.map_err(mlua::Error::external)?;
				let mut app = borrow(&cx.app)?;
				crate::plugins::pending::hold(
					lua,
					&mut app,
					"screen displays",
					Some(std::time::Instant::now() + std::time::Duration::from_secs(30)),
					move |_, _| match rx.try_recv() {
						Ok(result) => Some(result),
						Err(flume::TryRecvError::Empty) => None,
						Err(error) => Some(Err(error.to_string())),
					},
				)
			}
			#[cfg(not(desktop))]
			{
				let _ = (lua, cx);
				Err::<mlua::AnyUserData, _>(mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_screen.display_discovery_unavailable")
						.into_owned(),
				))
			}
		});
		methods.add_method("share", |_, cx, (display, opts): (Option<String>, Option<Table>)| {
			let how = opts
				.as_ref()
				.map(|o| o.get::<Option<String>>("how"))
				.transpose()?
				.flatten();
			let control = control(how.as_deref())?;
			let mut app = borrow(&cx.app)?;
			let id = app.session.new_screen();
			app.session
				.set_screen_display(id, display.filter(|d| d != "main"));
			app.session.set_screen_control(id, control);
			app.render();
			Ok(lua_id(id))
		});
		methods.add_method("stop", |_, cx, spec: Value| {
			let mut app = borrow(&cx.app)?;
			let id = pane(&app, spec)?;
			app.session.close_pane(id);
			app.render();
			Ok(())
		});
		methods.add_method("status", |lua, cx, spec: Value| {
			let app = borrow(&cx.app)?;
			let id = pane(&app, spec)?;
			json::from_json(lua, &screen::read(&app, id, &Caps::default()))
		});
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn screen_sharing_defaults_to_view_and_rejects_unknown_modes() {
		assert!(!super::control(None).expect("default mode"));
		assert!(!super::control(Some("view")).expect("view"));
		assert!(super::control(Some("control")).expect("control"));
		assert!(super::control(Some("video")).is_err());
	}
}
