//! What a pane script may reach beyond pure Luau: its own packaged modules,
//! its own `ui.*` messages, instance- and node-owned timers, and the
//! interaction operations (shortcuts, focus, motion). Everything is bounded
//! per instance and dies with its VM; nothing names a path, a clock source,
//! a process or another instance.
use std::{
	cell::{Cell, RefCell},
	collections::{BTreeMap, HashMap},
	rc::Rc,
	time::{Duration, Instant},
};

use mlua::{Function, Lua, RegistryKey, Table, Value};

use super::super::{Claim, Confirm, MAX_NODES, MenuEntry, Popup, SOURCE_LIMIT, UiOp};
use crate::catalog::{UiBundle, UiMessages};

/// Deepest chain of nested `require`s.
const MODULE_DEPTH: usize = 16;
/// Most pending timers per instance.
const TIMER_LIMIT: usize = 64;
/// Shortest repeat interval.
const MIN_EVERY_MS: f64 = 16.0;
/// Longest delay (one day).
const MAX_DELAY_MS: f64 = 86_400_000.0;
/// Most callbacks one turn of the clock runs; the rest wait for the next.
pub(super) const FIRES_PER_TURN: usize = 16;

const LOADED: &str = "aiden.ui.loaded";
const ENV: &str = "aiden.ui.env";

/// A pane UI program: its entry, the modules it may `require` and its
/// messages. Built-in sources have neither.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
	/// Entry chunk returning the program's hooks.
	pub entry:        String,
	/// Modules by name.
	pub modules:      BTreeMap<String, String>,
	/// `ui.*` messages by locale tag.
	pub messages:     UiMessages,
	/// Fixed output ports of a built-in renderer, as (service, operation).
	/// Never populated from a package or from the wire.
	pub publications: &'static [(&'static str, &'static str)],
	/// A renderer compiled into Aiden (never set from a package or from the
	/// wire). Its hooks run over whole tables a native view drew with no
	/// deadline (every process of the machine, a large board), so they run
	/// without a time limit, as that view did, instead of a package's
	/// [`PACKAGE_BUDGET`].
	pub builtin:      bool,
}

/// How long one hook or timer callback of a package's UI may run. Wall time,
/// like the window's 50 ms: enough for a slow or virtualized machine, still
/// short enough to stop a runaway script.
pub const PACKAGE_BUDGET: Duration = Duration::from_millis(50);
impl From<&str> for Source {
	fn from(entry: &str) -> Self {
		Self { entry: entry.into(), ..Self::default() }
	}
}
impl From<&UiBundle> for Source {
	fn from(b: &UiBundle) -> Self {
		Self {
			entry:        b.source.clone(),
			modules:      b.modules.clone(),
			messages:     b.messages.clone(),
			publications: &[],
			builtin:      false,
		}
	}
}
impl From<&Source> for Source {
	fn from(s: &Source) -> Self {
		s.clone()
	}
}
impl Source {
	/// How long one of its hooks or timer callbacks may run; `None`: as long
	/// as it takes (a built-in renderer).
	pub(super) const fn budget(&self) -> Option<Duration> {
		if self.builtin {
			None
		} else {
			Some(PACKAGE_BUDGET)
		}
	}

	/// Bound the whole graph before anything compiles.
	pub(super) fn check(&self) -> mlua::Result<()> {
		if crate::catalog::source_size(&self.entry, &self.modules, &self.messages) > SOURCE_LIMIT {
			return Err(mlua::Error::runtime("UI source budget exceeded"));
		}
		if self.modules.len() > crate::catalog::MODULE_LIMIT
			|| !self
				.modules
				.keys()
				.all(|k| crate::catalog::module_name_ok(k))
		{
			return Err(mlua::Error::runtime("invalid UI module set"));
		}
		Ok(())
	}
}

/// Install `require` and `aiden.i18n` into the restricted environment, before
/// it is frozen. `deadline` is the running hook's: compiling a module moves
/// it on by the time compiling took, so the budget counts Lua time and a
/// large graph (bounded by [`SOURCE_LIMIT`]) is no runaway script.
pub(super) fn install(
	lua: &Lua,
	env: &Table,
	aiden: &Table,
	source: &Source,
	deadline: Rc<Cell<Instant>>,
) -> mlua::Result<()> {
	lua.set_named_registry_value(LOADED, lua.create_table()?)?;
	lua.set_named_registry_value(ENV, env.clone())?;
	let modules = Rc::new(source.modules.clone());
	let stack = Rc::new(RefCell::new(Vec::<String>::new()));
	env.raw_set(
		"require",
		lua.create_function(move |lua, name: String| {
			let loaded: Table = lua.named_registry_value(LOADED)?;
			let done: Value = loaded.raw_get(name.as_str())?;
			if !done.is_nil() {
				return Ok(done);
			}
			let text = modules
				.get(&name)
				.ok_or_else(|| mlua::Error::runtime(format!("unknown UI module: {name}")))?;
			{
				let mut s = stack.borrow_mut();
				if s.contains(&name) {
					return Err(mlua::Error::runtime(format!(
						"UI module cycle: {} -> {name}",
						s.join(" -> ")
					)));
				}
				if s.len() >= MODULE_DEPTH {
					return Err(mlua::Error::runtime("UI module depth exceeded"));
				}
				s.push(name.clone());
			}
			let env: Table = lua.named_registry_value(ENV)?;
			let compiling = Instant::now();
			let compiled = lua
				.load(text.as_str())
				.set_name(format!("plugin-ui/{name}"))
				.set_environment(env)
				.into_function();
			deadline.set(deadline.get() + compiling.elapsed());
			let result = compiled.and_then(|f| f.call::<Value>(()));
			stack.borrow_mut().pop();
			// A failed module is not cached: the fault retires this VM.
			let value = match result? {
				Value::Nil => Value::Boolean(true),
				v => v,
			};
			loaded.raw_set(name, value.clone())?;
			Ok(value)
		})?,
	)?;
	let i18n = lua.create_table()?;
	let messages = Rc::new(source.messages.clone());
	i18n.raw_set(
		"t",
		lua.create_function(move |_, (key, args): (String, Option<Table>)| {
			let locale = aiden_i18n::active_locale();
			let pattern = locale
				.fallback_chain()
				.iter()
				.find_map(|l| messages.get(l.tag()).and_then(|m| m.get(&key)).cloned());
			match pattern {
				Some(p) => crate::api::i18n::with_args(args.as_ref(), |args| {
					aiden_i18n::format_message(&locale, &p, args)
				}),
				None => Ok(match &args {
					Some(t) => t.raw_get::<Option<String>>("default")?.unwrap_or(key),
					None => key,
				}),
			}
		})?,
	)?;
	i18n.raw_set(
		"locale",
		lua.create_function(|_, ()| Ok(aiden_i18n::active_locale().tag().to_owned()))?,
	)?;
	i18n.set_readonly(true);
	aiden.raw_set("i18n", i18n)?;
	Ok(())
}

struct Timer {
	id:    u32,
	due:   f64,
	every: Option<f64>,
	owner: Option<String>,
	func:  RegistryKey,
}

/// Pending callbacks on the driver's clock (document time natively, the
/// worker's monotonic clock in the daemon).
#[derive(Default)]
pub(super) struct Timers {
	now:     Cell<f64>,
	next:    Cell<u32>,
	list:    RefCell<Vec<Timer>>,
	parents: RefCell<HashMap<String, String>>,
}
impl Timers {
	pub(super) fn set_now(&self, now: f64) {
		self.now.set(now);
	}

	pub(super) fn next_due(&self) -> Option<f64> {
		self.list.borrow().iter().map(|t| t.due).reduce(f64::min)
	}

	fn add(
		&self,
		lua: &Lua,
		ms: f64,
		func: Function,
		every: bool,
		owner: Option<String>,
	) -> mlua::Result<u32> {
		if !ms.is_finite() || ms < 0.0 || ms > MAX_DELAY_MS || every && ms < MIN_EVERY_MS {
			return Err(mlua::Error::runtime("invalid UI timer delay"));
		}
		if owner
			.as_ref()
			.is_some_and(|k| k.is_empty() || k.len() > 128)
		{
			return Err(mlua::Error::runtime("invalid UI timer owner"));
		}
		let mut list = self.list.borrow_mut();
		if list.len() >= TIMER_LIMIT {
			return Err(mlua::Error::runtime("UI timer budget exceeded"));
		}
		let id = self.next.get().wrapping_add(1).max(1);
		self.next.set(id);
		list.push(Timer {
			id,
			due: self.now.get() + ms,
			every: every.then_some(ms),
			owner,
			func: lua.create_registry_value(func)?,
		});
		Ok(id)
	}

	/// Follow the instance's structure, cancelling timers owned by removed
	/// keys and their descendants.
	pub(super) fn observe(&self, ops: &[UiOp]) {
		let mut parents = self.parents.borrow_mut();
		for op in ops {
			match op {
				UiOp::El(k, p, _) | UiOp::Insert(k, p, _) => {
					if parents.len() < MAX_NODES || parents.contains_key(k) {
						parents.insert(k.clone(), p.clone());
					}
				},
				UiOp::Remove(gone) => {
					let within = |key: &str| {
						let mut at = key;
						for _ in 0..=128 {
							if at == gone.as_str() {
								return true;
							}
							match parents.get(at) {
								Some(p) if !p.is_empty() => at = p,
								_ => return false,
							}
						}
						false
					};
					self
						.list
						.borrow_mut()
						.retain(|t| !t.owner.as_deref().is_some_and(|o| within(o)));
					parents.remove(gone);
				},
				_ => {},
			}
		}
	}

	/// Take the due callbacks, earliest first, rescheduling repeats from now
	/// so a stalled clock never replays a backlog.
	pub(super) fn take_due(&self, lua: &Lua) -> mlua::Result<Vec<Function>> {
		let now = self.now.get();
		let mut list = self.list.borrow_mut();
		let mut due: Vec<usize> = (0..list.len()).filter(|&i| list[i].due <= now).collect();
		due.sort_by(|&a, &b| {
			list[a]
				.due
				.total_cmp(&list[b].due)
				.then(list[a].id.cmp(&list[b].id))
		});
		due.truncate(FIRES_PER_TURN);
		let mut out = Vec::with_capacity(due.len());
		for &i in &due {
			out.push(lua.registry_value::<Function>(&list[i].func)?);
			if let Some(every) = list[i].every {
				list[i].due = now + every;
			}
		}
		let fired: Vec<u32> = due
			.iter()
			.filter(|&&i| list[i].every.is_none())
			.map(|&i| list[i].id)
			.collect();
		list.retain(|t| !fired.contains(&t.id));
		Ok(out)
	}

	fn cancel(&self, id: u32) {
		self.list.borrow_mut().retain(|t| t.id != id);
	}
}

/// Bind `after`, `every`, `cancel`, `shortcut`, `focus` and `motion` on the
/// script's `ui` table.
pub(super) fn bind(
	lua: &Lua,
	api: &Table,
	timers: &Rc<Timers>,
	push: Rc<dyn Fn(usize, UiOp) -> mlua::Result<()>>,
) -> mlua::Result<()> {
	for every in [false, true] {
		let t = timers.clone();
		api.raw_set(
			if every { "every" } else { "after" },
			lua.create_function(move |lua, (ms, f, owner): (f64, Function, Option<String>)| {
				t.add(lua, ms, f, every, owner)
			})?,
		)?;
	}
	let t = timers.clone();
	api.raw_set(
		"cancel",
		lua.create_function(move |_, id: u32| {
			t.cancel(id);
			Ok(())
		})?,
	)?;
	let p = push.clone();
	api.raw_set(
		"shortcut",
		lua.create_function(
			move |_, (k, chord, action, opts): (String, String, Option<String>, Option<Table>)| {
				let (label, category) = match &opts {
					Some(o) => (
						o.raw_get::<Option<String>>("label")?.unwrap_or_default(),
						o.raw_get::<Option<String>>("category")?.unwrap_or_default(),
					),
					None => Default::default(),
				};
				let claim = Claim { chord, action: action.unwrap_or_default(), label, category };
				let cost = k.len()
					+ claim.chord.len()
					+ claim.action.len()
					+ claim.label.len()
					+ claim.category.len();
				p(cost, UiOp::Shortcut(k, claim))
			},
		)?,
	)?;
	let p = push.clone();
	api.raw_set("focus", lua.create_function(move |_, k: String| p(k.len(), UiOp::Focus(k)))?)?;
	let p = push.clone();
	api.raw_set(
		"menu",
		lua.create_function(move |_, (k, rows, opts): (String, Table, Option<Table>)| {
			let mut items = Vec::new();
			for row in rows.sequence_values::<Value>() {
				let row = row?;
				let separator = matches!(&row, Value::String(s) if *s.as_bytes() == *b"-");
				items.push(match row {
					_ if separator => MenuEntry::default(),
					Value::Table(t) => MenuEntry {
						id:          t.raw_get("id")?,
						label:       t.raw_get("label")?,
						keys:        t.raw_get::<Option<String>>("keys")?.unwrap_or_default(),
						disabled:    t.raw_get::<Option<bool>>("disabled")?.unwrap_or(false),
						destructive: t.raw_get::<Option<bool>>("destructive")?.unwrap_or(false),
					},
					_ => return Err(mlua::Error::runtime("menu rows are {id=, label=} or \"-\"")),
				});
			}
			let (at, select) = match &opts {
				Some(o) => {
					let x: Option<f64> = o.raw_get("x")?;
					let y: Option<f64> = o.raw_get("y")?;
					(x.zip(y).map(|(x, y)| (x as i32, y as i32)), o.raw_get("select")?)
				},
				None => (None, None),
			};
			let popup = Popup::Menu { at, items, select };
			popup.check().map_err(mlua::Error::runtime)?;
			p(k.len() + popup.cost(), UiOp::Popup(k, popup))
		})?,
	)?;
	let p = push.clone();
	api.raw_set(
		"confirm",
		lua.create_function(move |_, (k, o): (String, Table)| {
			let popup = Popup::Confirm(Confirm {
				title:          o.raw_get("title")?,
				message:        o.raw_get::<Option<String>>("message")?.unwrap_or_default(),
				confirm:        o.raw_get("confirm")?,
				cancel:         o
					.raw_get::<Option<String>>("cancel")?
					.unwrap_or_else(|| "Cancel".into()),
				destructive:    o.raw_get::<Option<bool>>("destructive")?.unwrap_or(false),
				default_cancel: o.raw_get::<Option<String>>("default")?.as_deref() == Some("cancel"),
			});
			popup.check().map_err(mlua::Error::runtime)?;
			p(k.len() + popup.cost(), UiOp::Popup(k, popup))
		})?,
	)?;
	api.raw_set(
		"motion",
		lua.create_function(move |_, (k, opts): (String, Option<Table>)| {
			let (flip, bounce, exit) = match &opts {
				Some(o) => (
					o.raw_get::<Option<u16>>("flip")?.unwrap_or(0),
					o.raw_get::<Option<f64>>("bounce")?.unwrap_or(0.0),
					o.raw_get::<Option<u16>>("exit")?.unwrap_or(0),
				),
				None => (0, 0.0, 0),
			};
			if !(-0.99..=0.99).contains(&bounce) {
				return Err(mlua::Error::runtime("motion bounce must be within (-1, 1)"));
			}
			push(k.len(), UiOp::Motion(k, flip, (bounce * 100.0).round() as i8, exit))
		})?,
	)?;
	Ok(())
}
