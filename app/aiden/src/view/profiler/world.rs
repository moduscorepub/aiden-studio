//! `profile …` world commands: open a recorded profile (or a committed
//! fixture), record the focused task-manager block's selected process, and
//! drive the focused profile block's graph for goldens and tests.

#[cfg(native)]
use aiden_harness::{CommandError, Settle};
#[cfg(native)]
use aiden_i18n::tr;
#[cfg(native)]
use aiden_math::Rect;
use aiden_window::grammar::{Grammar, OnOff};

use super::Sort;
#[cfg(native)]
use super::{Show, Aiden, input};
#[cfg(native)]
use crate::session::file::FileRef;
use crate::view::fixture::Fixture;

/// Where the committed profile fixtures live, under the crate.
#[cfg(native)]
const FIXTURES: &str = "goldens/fixtures/profile";
/// How long `profile record` lets the recording run before it settles (ms).
#[cfg(native)]
const RECORDED_MS: f64 = 1500.0;

/// A `profile` world command: drives profile blocks.
///
/// A function's name is its whole name, else its short name, else the
/// busiest function whose name holds it; its box is the heaviest one.
#[derive(Clone, Debug, PartialEq, Eq, Grammar)]
pub enum Script {
	/// Opens a profile block showing a committed profile fixture.
	///
	/// `name` is `goldens/fixtures/profile/<name>.sample.txt` (or
	/// `.folded`); settles once it is read.
	#[op("profile fixture {name}")]
	Fixture(String),
	/// Opens a profile block showing the profile file at a path on the
	/// current host.
	#[op("profile open {path}")]
	Open(Fixture),
	/// Records the focused task-manager block's selected process into a new
	/// profile block.
	///
	/// Settles 1.5 s into the recording by the scenario's clock, which its
	/// dial counts (headless runs record the synthetic profile, sampling
	/// until stopped).
	#[op("profile record")]
	Record,
	/// Ends the focused profile block's recording.
	///
	/// Settles once its graph (or its error) shows.
	#[op("profile stop")]
	Stop,
	/// Zooms the focused profile block out to the whole profile.
	#[op("profile zoom root")]
	ZoomRoot,
	/// Zooms the focused profile block into a function's heaviest box.
	#[op("profile zoom {function}")]
	Zoom(String),
	/// Selects a function's heaviest box in the focused profile block.
	#[op("profile select {function}")]
	Select(String),
	/// Puts the pointer over a function's heaviest box in the focused
	/// profile block, so its hover card shows.
	#[op("profile hover {function}")]
	Hover(String),
	/// Unpicks the focused profile block's picked function.
	#[op("profile pick none")]
	Unpick,
	/// Picks a function in the focused profile block, lighting its every
	/// call.
	#[op("profile pick {function}")]
	Pick(String),
	/// Searches the focused profile block's functions for text.
	///
	/// No text clears the search.
	#[op("profile find {text...}")]
	Find(String),
	/// Shows the focused profile block's graph bottom up (on) or top down.
	#[op("profile invert {on}")]
	Invert(OnOff),
	/// Shows or hides the focused profile block's idle samples.
	#[op("profile idle {on}")]
	Idle(OnOff),
	/// Shows every thread in the focused profile block.
	#[op("profile thread all")]
	AllThreads,
	/// Shows one thread alone in the focused profile block.
	#[op("profile thread {name}")]
	Thread(String),
	/// Sorts the focused profile block's functions sheet.
	#[op("profile sort {by}")]
	Sort(Sort),
}

impl Script {
	/// Runs it on the focused profile block (`fixture`, `open`, `record`:
	/// a new one).
	#[cfg(native)]
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		const SETTLED_MS: f64 = 400.0;
		match self {
			Self::Fixture(name) => {
				let dir = aiden_harness::fixture_root!()
					.map_err(|e| CommandError::Failed(e.to_string()))?
					.join(FIXTURES);
				let path = ["sample.txt", "folded"]
					.iter()
					.map(|ext| dir.join(format!("{name}.{ext}")))
					.find(|p| p.exists())
					.ok_or_else(|| {
						CommandError::Failed(tr!(
							"widgets.profiler_world.unknown_fixture",
							name = format!("{name:?}"),
						))
					})?;
				super::open_path(app, FileRef::local(path));
				return Ok(Settle::Until { done: settled, then: SETTLED_MS });
			},
			Self::Open(path) => {
				let file =
					FileRef { host: app.session.current_host(), path: path.path().to_path_buf() };
				super::open_path(app, file);
				return Ok(Settle::Until { done: settled, then: SETTLED_MS });
			},
			Self::Record => {
				let (host, pid, name) = crate::view::procs::profile_target(app).ok_or_else(|| {
					CommandError::Failed(tr!("widgets.profiler_world.no_selected_process").into_owned())
				})?;
				super::record(app, host, pid, &name);
				return Ok(Settle::After(RECORDED_MS));
			},
			_ => {},
		}
		let id = app
			.session
			.focus_id()
			.filter(|_| super::focused(app))
			.ok_or_else(|| {
				CommandError::Failed(
					tr!("widgets.profiler_world.no_profile_block_has_focus").into_owned(),
				)
			})?;
		match self {
			Self::Fixture(_) | Self::Open(_) | Self::Record => {},
			Self::Stop => {
				super::stop(app, id);
				return Ok(Settle::Until { done: settled, then: SETTLED_MS });
			},
			Self::ZoomRoot => input::zoom(app, id, 0),
			Self::Zoom(name) => input::zoom(app, id, node(app, id, name)?),
			Self::Select(name) => {
				let node = node(app, id, name)?;
				if let Some(view) = app
					.stage
					.registered_mut::<crate::view::profiler::ProfilerView>(id)
				{
					view.flame.borrow_mut().reveal(node);
				}
				input::select(app, id, Some(node));
			},
			Self::Hover(name) => {
				let node = node(app, id, name)?;
				hover(app, id, node);
			},
			Self::Unpick => input::pick(app, id, None),
			Self::Pick(name) => {
				let frame = frame(app, id, name)?;
				input::pick(app, id, Some(frame));
			},
			Self::Find(text) => {
				if let Some(view) = app.stage.registered::<super::ProfilerView>(id) {
					view.bindings(&app.ui).field.set_value(&mut app.ui, text);
				}
				input::set_query(app, id, text.trim().to_lowercase());
			},
			Self::Invert(on) => app.session.set_profile_inverted(id, on.on()),
			Self::Idle(on) => app.session.set_profile_show_idle(id, on.on()),
			Self::AllThreads => input::set_thread(app, id, None),
			Self::Thread(name) => {
				let thread = app
					.stage
					.registered::<crate::view::profiler::ProfilerView>(id)
					.and_then(|v| v.profile.as_ref())
					.and_then(|p| p.threads.iter().position(|t| t == name))
					.and_then(|t| u32::try_from(t).ok())
					.ok_or_else(|| {
						CommandError::Failed(tr!(
							"widgets.profiler_world.unknown_thread",
							name = format!("{name:?}"),
						))
					})?;
				input::set_thread(app, id, Some(thread));
			},
			Self::Sort(by) => input::sort(app, id, *by),
		}
		app.render();
		Ok(Settle::After(SETTLED_MS))
	}
}

/// Whether the focused profile block shows its graph or why it can't.
#[cfg(native)]
fn settled(app: &Aiden) -> bool {
	app.session
		.focus_id()
		.and_then(|id| {
			app.stage
				.registered::<crate::view::profiler::ProfilerView>(id)
		})
		.is_some_and(|v| matches!(v.show, Show::Ready | Show::Failed(..)))
}

/// The frame of block `id`'s profile named `name`: its whole name, else
/// its short name, else the busiest whose name holds it.
#[cfg(native)]
fn frame(app: &Aiden, id: u64, name: &str) -> Result<u32, CommandError> {
	let view = app
		.stage
		.registered::<crate::view::profiler::ProfilerView>(id)
		.filter(|v| v.show == Show::Ready)
		.ok_or_else(|| {
			CommandError::Failed(
				tr!("widgets.profiler_world.the_profile_isn_t_shown_yet").into_owned(),
			)
		})?;
	let profile = view
		.profile
		.as_ref()
		.ok_or_else(|| CommandError::Failed(tr!("widgets.profiler_world.no_profile").into_owned()))?;
	let named = |test: &dyn Fn(&str) -> bool| {
		view
			.functions
			.iter()
			.max_by_key(|f| (test(&profile.frames[f.frame as usize].name), f.total))
			.filter(|f| test(&profile.frames[f.frame as usize].name))
			.map(|f| f.frame)
	};
	named(&|n| n == name)
		.or_else(|| named(&|n| crate::profiling::short(n) == name))
		.or_else(|| named(&|n| n.contains(name)))
		.ok_or_else(|| {
			CommandError::Failed(tr!(
				"widgets.profiler_world.unknown_function",
				name = format!("{name:?}"),
			))
		})
}

/// The heaviest box of the function [`frame`] names in block `id`.
#[cfg(native)]
fn node(app: &Aiden, id: u64, name: &str) -> Result<u32, CommandError> {
	let frame = frame(app, id, name)?;
	app.stage
		.registered::<crate::view::profiler::ProfilerView>(id)
		.and_then(|v| v.heaviest(frame))
		.ok_or_else(|| {
			CommandError::Failed(tr!(
				"widgets.profiler_world.no_function_box",
				name = format!("{name:?}"),
			))
		})
}

/// Puts block `id`'s pointer over `node`: it lights and its hover card
/// shows, as a real pointer would.
#[cfg(native)]
fn hover(app: &mut Aiden, id: u64, node: u32) {
	let Some(view) = app
		.stage
		.registered_mut::<crate::view::profiler::ProfilerView>(id)
	else {
		return;
	};
	let canvas = view.canvas(&app.ui);
	let rect = {
		let mut flame = view.flame.borrow_mut();
		flame.advance(app.ui.now);
		flame.reveal(node);
		flame.rect(node)
	};
	let Some(Rect { x: left, y: top, w: width, h: height }) = rect else {
		return;
	};
	let r = app.ui.rect(canvas).raw();
	let x = left.max(0.0);
	let x = r.x + x + (width.min(r.w - x) * 0.5).min(60.0);
	input::hover_at(app, id, x, r.y + top + height * 0.5);
}

#[cfg(test)]
mod tests {
	use super::Script;

	#[test]
	fn world_commands_print_back_as_they_parse() {
		for line in [
			"profile fixture aiden",
			"profile record",
			"profile stop",
			"profile zoom root",
			"profile zoom \"<aiden_ui::tree::Document>::flush\"",
			"profile select aiden::main",
			"profile hover \"aiden_ui::style::visit_children\"",
			"profile pick none",
			"profile pick \"aiden_ui::style::visit\"",
			"profile find \"paint all\"",
			"profile find",
			"profile invert on",
			"profile idle off",
			"profile thread all",
			"profile thread \"Main thread\"",
			"profile sort total",
			"profile sort self",
		] {
			let script: Script = line.parse().unwrap_or_else(|e| panic!("{line}: {e}"));
			assert_eq!(script.to_string().parse::<Script>(), Ok(script), "{line}");
		}
		assert_eq!("profile pick \"none\"".parse::<Script>(), Ok(Script::Unpick));
		assert_eq!("profile zoom root".parse::<Script>(), Ok(Script::ZoomRoot));
	}
}
