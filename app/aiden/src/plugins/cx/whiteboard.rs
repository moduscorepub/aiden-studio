//! Whiteboards (canvas blocks, kind `canvas`) for Companion and window plugins:
//! open one, read its shapes and the page area the user sees, and edit
//! shapes by id. Reads and edits are [`script`]'s, as Companion's canvas tools'.
//! Not `cx.canvas`, which shows UI nodes.

use std::{
	rc::Rc,
	time::{Duration, Instant},
};

use mlua::{Table, UserData, UserDataMethods, Value};
use serde_json::{Map, Value as Json, json};
use aiden_extensions::api::json as luajson;

use super::{Caller, Shared, borrow, layout_ext, lua_id, read::resolve};
use crate::{
	plugins::{how, pending},
	view::{Aiden, canvas::script},
};

/// How long `open` waits for the new block's canvas to show.
const OPENING: Duration = Duration::from_secs(10);

/// The scoped whiteboard namespace.
pub(super) struct WhiteboardCx<'a> {
	/// The window the operation belongs to.
	pub(super) app:    Shared<'a>,
	/// Who opens blocks (Companion's opens of one turn undo together).
	pub(super) caller: Rc<Caller>,
}

impl UserData for WhiteboardCx<'_> {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("open", |lua, cx, opts: Option<Table>| {
			let placement = opts
				.as_ref()
				.map(|t| t.get::<Option<String>>("how"))
				.transpose()?
				.flatten();
			let reveal = layout_ext::reveal(opts.as_ref())?;
			let mut app = borrow(&cx.app)?;
			let place = how(placement.as_deref().unwrap_or("beside"), app.session.focus_id())
				.ok_or_else(|| {
					mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_whiteboard.unknown_whiteboard_placement")
							.into_owned(),
					)
				})?;
			crate::plugins::ops::layout::begin(&mut app, &cx.caller);
			let shown = layout_ext::Shown::capture(&app.session);
			let id = app.session.new_canvas(place).ok_or_else(|| {
				mlua::Error::runtime(
					aiden_i18n::tr!("cli.plugins_cx_whiteboard.this_host_is_not_attached")
						.into_owned(),
				)
			})?;
			if !reveal {
				shown.restore(&mut app.session);
			}
			pending::hold(
				lua,
				&mut app,
				"whiteboard open",
				Some(Instant::now() + OPENING),
				move |app, _| script::opened(app, id).map(|opened| opened.map(|()| json!(lua_id(id)))),
			)
		});
		methods.add_method("read", |lua, cx, (pane, opts): (Value, Option<Table>)| {
			let query = match opts
				.map(|t| luajson::to_json(&Value::Table(t)))
				.transpose()?
			{
				None => Map::new(),
				Some(Json::Object(fields)) => fields,
				Some(Json::Array(list)) if list.is_empty() => Map::new(),
				Some(_) => {
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_whiteboard.read_options_are_a_table_of_fields")
							.into_owned(),
					));
				},
			};
			let mut app = borrow(&cx.app)?;
			let id = target(&app, pane)?;
			let mut value = script::read(&mut app, id, &query).map_err(mlua::Error::runtime)?;
			value["block"] = json!(lua_id(id));
			luajson::from_json(lua, &value)
		});
		methods.add_method("edit", |lua, cx, (pane, edits): (Value, Table)| {
			let edits = match luajson::to_json(&Value::Table(edits))? {
				Json::Array(edits) => edits,
				Json::Object(fields) if fields.is_empty() => Vec::new(),
				_ => {
					return Err(mlua::Error::runtime(
						aiden_i18n::tr!("cli.plugins_cx_whiteboard.edits_are_a_list_of_edit_tables")
							.into_owned(),
					));
				},
			};
			let mut app = borrow(&cx.app)?;
			let id = target(&app, pane)?;
			let value = script::edit(&mut app, id, &edits).map_err(mlua::Error::runtime)?;
			luajson::from_json(lua, &value)
		});
	}
}

/// The whiteboard `pane` names (an id or resolve spec); with nil the
/// focused one, else the only one open.
fn target(app: &Aiden, pane: Value) -> mlua::Result<u64> {
	let pane = match pane {
		Value::Nil => None,
		pane => Some(resolve(app, pane)?.ok_or_else(|| {
			mlua::Error::runtime(
				aiden_i18n::tr!("cli.plugins_cx_whiteboard.pane_not_found").into_owned(),
			)
		})?),
	};
	script::block(app, pane).map_err(mlua::Error::runtime)
}

#[cfg(test)]
mod tests {

	use aiden_companion::{Answer, Call, Origin};

	use super::*;
	use crate::{
		session::Session,
		settings::Settings,
		view::companion::{lua, tools::Outcome},
	};

	/// Runs Companion's `lua` tool with `code` to its answer, the window polling
	/// and rendering meanwhile (a new block's canvas shows on a render).
	fn run(app: &mut Aiden, code: &str) -> Answer {
		let call = Call {
			id:     String::from("whiteboard"),
			name:   String::from("lua"),
			origin: Origin::User,
			args:   json!({ "code": code }),
		};
		let deadline = Instant::now() + Duration::from_secs(10);
		let mut outcome = lua::run(app, &call);
		loop {
			match outcome {
				Outcome::Now(answer) => return answer,
				Outcome::Wait(mut pending) => {
					assert!(Instant::now() < deadline, "the Lua call settles");
					app.poll();
					app.render();
					if let Some(answer) = pending.step(app, Instant::now()) {
						return answer;
					}
					outcome = Outcome::Wait(pending);
					std::thread::sleep(Duration::from_millis(2));
				},
			}
		}
	}

	#[test]
	fn lua_opens_a_whiteboard_lays_it_out_and_reads_the_boxes_back() {
		let settings = Settings { shell: String::from("/bin/sh"), ..Settings::default() };
		let mut app = Aiden::new(Session::new(settings, std::env::temp_dir(), true));
		app.session.set_wake(aiden_thread::Wake::Noop);
		app.canvases.set_wake(aiden_thread::Wake::Noop);
		app.render();
		let answer = run(
			&mut app,
			r"
			local pane = await(cx.whiteboard:open())
			local made = cx.whiteboard:edit(pane, {
				{op = 'add', type = 'rect', x = 300, y = 300, w = 100, h = 40, ref = 'a'},
				{op = 'add', type = 'rect', x = 0, y = 0, w = 60, h = 80, ref = 'b'},
				{op = 'layout', ids = {'a', 'b'}, axis = 'horizontal', gap = 30, x = 0, y = 0},
			})
			local board = cx.whiteboard:read(nil, {ids = {made.refs.a, made.refs.b}})
			assert(board.block == pane and board.view.w > 0, 'reads the open block and its view')
			local a, b = board.shapes[1], board.shapes[2]
			assert(a.x == 0 and a.y == 20 and b.x == 130 and b.y == 0,
				string.format('a %s,%s b %s,%s', a.x, a.y, b.x, b.y))
			local ok, why = pcall(function() cx.whiteboard:edit(pane, {{op = 'move', ids = {made.refs.a}, left = 5}}) end)
			assert(not ok and tostring(why):find('left'), tostring(why))
			",
		);
		assert!(!answer.error, "{}", answer.text);
	}
}
