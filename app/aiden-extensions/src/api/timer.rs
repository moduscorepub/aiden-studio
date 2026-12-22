//! `aiden.timer(ms, fn) -> handle` and `handle:cancel()`. Timers come due on
//! the VM's clock ([`crate::vm::Vm::clock`]) and fire through
//! [`crate::vm::Vm::ready`]; the owner schedules its wake-up from
//! [`crate::vm::Vm::next_deadline`].

use std::{
	rc::{Rc, Weak},
	time::{Duration, Instant},
};

use mlua::{Function, Lua, Table, UserData, UserDataMethods};

use crate::vm::{Ready, State};

/// A pending timer.
pub struct Timer {
	/// Its id (the handle's).
	id:      u64,
	/// When it fires, on the VM's clock.
	pub due: Instant,
	/// The callback.
	func:    Function,
	/// The owner's policy scope when registered.
	scope:   u64,
}

/// What `aiden.timer` returns.
struct Handle {
	/// The timer's id.
	id:    u64,
	/// The VM's state (gone once the VM is).
	state: Weak<State>,
}

impl UserData for Handle {
	fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
		methods.add_method("cancel", |_, handle, ()| {
			if let Some(state) = handle.state.upgrade() {
				state.timers.borrow_mut().retain(|t| t.id != handle.id);
			}
			Ok(())
		});
	}
}

/// Installs `aiden.timer`.
pub(super) fn install(lua: &Lua, aiden: &Table, state: &Rc<State>) -> mlua::Result<()> {
	let weak = Rc::downgrade(state);
	aiden.set(
		"timer",
		lua.create_function(move |_, (ms, func): (f64, Function)| {
			if !ms.is_finite() {
				return Err(mlua::Error::runtime(aiden_i18n::tr!("timer.invalid_time")));
			}
			let state = weak
				.upgrade()
				.ok_or_else(|| mlua::Error::runtime(aiden_i18n::tr!("timer.plugin_gone")))?;
			// A negative delay is due at once.
			let due = Duration::try_from_secs_f64(ms.max(0.0) / 1000.0)
				.ok()
				.and_then(|delay| state.clock.now().checked_add(delay))
				.ok_or_else(|| mlua::Error::runtime(aiden_i18n::tr!("timer.too_large")))?;
			let id = state.id();
			let scope = state.callback_scope.get();
			state
				.timers
				.borrow_mut()
				.push(Timer { id, due, func, scope });
			Ok(Handle { id, state: Rc::downgrade(&state) })
		})?,
	)
}

/// Removes and returns the timers due at `now` (on the VM's clock).
pub fn due(state: &State, now: Instant) -> Vec<(Instant, Ready)> {
	state
		.timers
		.borrow_mut()
		.extract_if(.., |t| t.due <= now)
		.map(|t| (t.due, Ready { hook: "timer", scope: t.scope, func: t.func, args: Vec::new() }))
		.collect()
}
