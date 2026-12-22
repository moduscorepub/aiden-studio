//! Turns the input reaching the inspected document into scenario lines.
//!
//! The lines are the DSL of `aiden_harness::scenario`; as Chrome's Recorder
//! turns input into steps, presses become `click SELECTOR` (`dblclick`,
//! `right`, modifier words), drags `down` / `move` / `up`, committed text one
//! coalesced `type "…"`, other keys `key COMBO`, scrolling one `wheel` per
//! gesture, pinches and rotations one `pinch` / `rotate`, and pauses
//! between them `wait N`.

use aiden_ui::{
	InputEvent, Key, Modifiers, PointerButton, ScrollPhase, SwipeDirection, gfx::Vec2,
};

/// A pause shorter than this (ms) between two steps is no `wait`.
pub const MIN_WAIT: f64 = 300.0;
/// A `wait` never runs longer than this (ms).
pub const MAX_WAIT: f64 = 5000.0;
/// Waits are rounded to this many ms.
const WAIT_STEP: f64 = 100.0;
/// A press that travels this far (px) is a drag, not a click.
const DRAG: f32 = 4.0;
/// Drag moves closer together than this (ms) fold into one `move`.
const MOVE_EVERY: f64 = 100.0;
/// Wheel and gesture events closer together than this (ms) are one gesture.
const GESTURE_GAP: f64 = 400.0;

/// What the recorder learns about a press from the document: the scenario
/// target of the element under it (a selector or `X Y`).
pub type Hit<'a> = &'a mut dyn FnMut(Vec2) -> String;

/// Steps recorded so far, and what the last one may still absorb.
#[derive(Debug, Default)]
pub struct Recording {
	/// The scenario lines.
	pub steps: Vec<String>,
	/// A step was added since the last [`Recording::take_change`].
	pushed:    bool,
	/// The last step was rewritten since then.
	rewritten: bool,
	/// What the last step can still absorb.
	open:      Open,
	/// The button press under way.
	press:     Option<Press>,
	/// A printable key down whose text has not arrived: `(combo, at)`.
	pending:   Option<(String, f64)>,
	/// When the last recorded input arrived (ms).
	last:      Option<f64>,
	/// Where a replay leaves the pointer, when the steps pin it.
	pointer:   Option<Vec2>,
}

/// What the last step can still absorb.
#[derive(Debug, Default, Clone, PartialEq)]
enum Open {
	/// Nothing: the next input starts a step.
	#[default]
	None,
	/// Committed text of a `type` step.
	Type(String),
	/// A `click` a second press turns into a `dblclick`.
	Click,
	/// A drag `move`, last rewritten at `at`.
	Move { at: f64 },
	/// A `wheel` gesture.
	Wheel {
		dx:    f32,
		dy:    f32,
		lines: bool,
		mods:  Modifiers,
		at:    f64,
		x:     f32,
		y:     f32,
	},
	/// A pinch: the product of its steps' factors.
	Pinch { scale: f32, at: f64, x: f32, y: f32 },
	/// A rotation: the sum of its steps.
	Rotate { degrees: f32, at: f64, x: f32, y: f32 },
	/// A `size` step.
	Size,
}

/// A button press under way.
#[derive(Debug, Clone)]
struct Press {
	/// Where it went down.
	at:       Vec2,
	/// Which button.
	button:   PointerButton,
	/// Click count.
	clicks:   u32,
	/// Held modifiers.
	mods:     Modifiers,
	/// The scenario target of the element under it.
	target:   String,
	/// It traveled far enough to be a drag.
	dragging: bool,
}

/// How the steps changed since the last [`Recording::take_change`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
	/// Nothing.
	None,
	/// The last step absorbed more input (a drag, typing, a scroll).
	Rewritten,
	/// Steps were added.
	Pushed,
}

impl Recording {
	/// Starts over with `first` as the only step (the viewport's `size`).
	pub fn start(&mut self, first: String) {
		*self = Self::default();
		self.steps.push(first);
		self.open = Open::Size;
		self.pushed = true;
	}

	/// How the steps changed since the last call.
	pub const fn take_change(&mut self) -> Change {
		let change = if self.pushed {
			Change::Pushed
		} else if self.rewritten {
			Change::Rewritten
		} else {
			Change::None
		};
		self.pushed = false;
		self.rewritten = false;
		change
	}

	/// The steps were edited by hand: nothing absorbs into the last one.
	pub fn close(&mut self) {
		self.flush();
		self.open = Open::None;
		self.press = None;
	}

	/// The viewport became `width` × `height` at `at` (ms).
	pub fn size(&mut self, at: f64, width: f32, height: f32) {
		self.flush();
		let line = format!("size {} {}", num(width), num(height));
		if self.open == Open::Size {
			self.rewrite(line);
		} else {
			self.push(at, line, true);
			self.open = Open::Size;
		}
	}

	/// Input about to reach the document at `at` (ms); `hit` names the
	/// element under a press.
	pub fn feed(&mut self, at: f64, event: &InputEvent, hit: Hit<'_>) {
		match event {
			InputEvent::Text(text) => self.text(at, text),
			InputEvent::Preedit { .. } => {
				// The input method took the key: its commit arrives as text.
				self.pending = None;
			},
			InputEvent::KeyDown { key, mods, .. } => self.key_down(at, *key, *mods),
			InputEvent::KeyUp { .. } => self.flush(),
			InputEvent::PointerDown { x, y, button, clicks, mods, .. } => {
				self.flush();
				let target = hit(Vec2::new(*x, *y));
				self.press = Some(Press {
					at: Vec2::new(*x, *y),
					button: *button,
					clicks: *clicks,
					mods: *mods,
					target,
					dragging: false,
				});
			},
			InputEvent::PointerMove { x, y, .. } => self.pointer_move(at, *x, *y),
			InputEvent::PointerUp { x, y, .. } => self.pointer_up(at, *x, *y),
			InputEvent::PointerCancel { .. } => self.press = None,
			InputEvent::Wheel { x, y, dx, dy, precise, mods, .. } => {
				self.wheel(at, Vec2::new(*x, *y), Vec2::new(*dx, *dy), !*precise, *mods);
			},
			InputEvent::Magnify { x, y, scale, phase } => self.pinch(at, *x, *y, *scale, *phase),
			InputEvent::Rotate { x, y, degrees, phase } => self.rotate(at, *x, *y, *degrees, *phase),
			InputEvent::SmartMagnify { x, y } => {
				self.flush();
				self.push(at, format!("smart-magnify {} {}", num(*x), num(*y)), true);
				self.pointer = Some(Vec2::new(*x, *y));
			},
			InputEvent::Swipe { x, y, direction } => {
				self.flush();
				let way = match direction {
					SwipeDirection::Left => "left",
					SwipeDirection::Right => "right",
					SwipeDirection::Up => "up",
					SwipeDirection::Down => "down",
				};
				self.push(at, format!("swipe {way} {} {} discrete", num(*x), num(*y)), true);
				self.pointer = Some(Vec2::new(*x, *y));
			},
			_ => {},
		}
	}

	/// Committed text: joins the open `type` step or starts one.
	fn text(&mut self, at: f64, text: &str) {
		self.pending = None;
		let text: String = text
			.chars()
			.filter(|c| !c.is_control() || *c == '\n')
			.collect();
		if text.is_empty() {
			return;
		}
		if let Open::Type(typed) = &mut self.open {
			typed.push_str(&text);
			let line = format!("type {}", quoted(typed));
			self.last = Some(at);
			self.rewrite(line);
			return;
		}
		self.push(at, format!("type {}", quoted(&text)), true);
		self.open = Open::Type(text);
	}

	/// A key press: printable keys wait for their text (typing), the rest
	/// are `key` steps.
	fn key_down(&mut self, at: f64, key: Key, mods: Modifiers) {
		self.flush();
		let Some(combo) = combo(&key, mods) else {
			return;
		};
		let printable = matches!(key, Key::Char(_) | Key::Space) && !mods.primary && !mods.secondary;
		if printable {
			self.pending = Some((combo, at));
		} else {
			self.push(at, format!("key {combo}"), true);
		}
	}

	/// A printable key whose text never came (no field took it) is a `key`
	/// step after all.
	fn flush(&mut self) {
		if let Some((combo, at)) = self.pending.take() {
			self.push(at, format!("key {combo}"), true);
		}
	}

	/// A pointer move: drags a press that traveled far enough.
	fn pointer_move(&mut self, at: f64, x: f32, y: f32) {
		let Some(press) = &mut self.press else {
			return;
		};
		if press.button != PointerButton::Primary {
			return;
		}
		if !press.dragging {
			let origin = press.at;
			if Vec2::new(x, y).distance(origin) < DRAG {
				return;
			}
			press.dragging = true;
			self.flush();
			self.push(at, format!("down {} {}", num(origin.x), num(origin.y)), true);
			self.push(at, format!("move {} {}", num(x), num(y)), false);
			self.open = Open::Move { at };
			self.pointer = Some(Vec2::new(x, y));
			return;
		}
		self.drag_to(at, x, y);
	}

	/// Moves the drag to `(x, y)`: rewrites the last `move` while moves come
	/// fast, else adds one.
	fn drag_to(&mut self, at: f64, x: f32, y: f32) {
		let line = format!("move {} {}", num(x), num(y));
		match self.open {
			Open::Move { at: since } if at - since < MOVE_EVERY => {
				self.last = Some(at);
				self.rewrite(line);
			},
			_ => {
				self.push(at, line, true);
				self.open = Open::Move { at };
			},
		}
		self.pointer = Some(Vec2::new(x, y));
	}

	/// A release: ends a drag (`up`) or makes the press a click.
	fn pointer_up(&mut self, at: f64, x: f32, y: f32) {
		let Some(press) = self.press.take() else {
			return;
		};
		if press.dragging {
			let end = format!("move {} {}", num(x), num(y));
			if self.steps.last() != Some(&end) {
				self.drag_to(at, x, y);
			}
			self.push(at, "up".to_owned(), true);
			return;
		}
		let button = match press.button {
			PointerButton::Primary => "",
			PointerButton::Secondary => " right",
			_ => return,
		};
		let line = format!("{}{button}{}", press.target, mod_words(press.mods));
		let click = format!("click {line}");
		if press.clicks >= 2 && self.open == Open::Click {
			let double = format!("dblclick {line}");
			if press.clicks == 2 && self.steps.last() == Some(&click) {
				self.last = Some(at);
				self.rewrite(double);
				return;
			}
			if self.steps.last() == Some(&double) {
				// A third click of the same burst.
				return;
			}
		}
		self.push(at, click, press.clicks < 2);
		self.open = Open::Click;
		// A click at a point leaves the pointer there; one at a selector, at
		// its element's center.
		let (x0, y0) = (press.at.x, press.at.y);
		let point = press.target == format!("{} {}", num(x0), num(y0));
		self.pointer = point.then_some(press.at);
	}

	/// A wheel step: joins the open gesture or starts one, moving the
	/// pointer there first when the steps leave it elsewhere.
	fn wheel(&mut self, at: f64, point: Vec2, delta: Vec2, lines: bool, mods: Modifiers) {
		self.flush();
		if let Open::Wheel { dx: sx, dy: sy, lines: l, mods: m, at: since, x: wx, y: wy } =
			&mut self.open
			&& *l == lines
			&& *m == mods
			&& at - *since < GESTURE_GAP
			&& point.distance(Vec2::new(*wx, *wy)) < DRAG
		{
			*sx += delta.x;
			*sy += delta.y;
			*since = at;
			let line = wheel_line(*sx, *sy, lines, mods);
			self.last = Some(at);
			self.rewrite(line);
			return;
		}
		self.point_at(at, point.x, point.y);
		self.push(at, wheel_line(delta.x, delta.y, lines, mods), false);
		self.open = Open::Wheel { dx: delta.x, dy: delta.y, lines, mods, at, x: point.x, y: point.y };
	}

	/// A pinch step: a phased gesture becomes one `pinch`.
	fn pinch(&mut self, at: f64, x: f32, y: f32, scale: f32, phase: ScrollPhase) {
		self.flush();
		if let Open::Pinch { scale: total, at: since, x: px, y: py } = &mut self.open
			&& phase != ScrollPhase::Began
			&& at - *since < GESTURE_GAP
		{
			*total *= scale;
			*since = at;
			let line = format!("pinch {} {} {}", num(*px), num(*py), factor(*total));
			self.last = Some(at);
			self.rewrite(line);
			return;
		}
		self.push(at, format!("pinch {} {} {}", num(x), num(y), factor(scale)), true);
		self.open = Open::Pinch { scale, at, x, y };
		self.pointer = Some(Vec2::new(x, y));
	}

	/// A rotation step: a phased gesture becomes one `rotate`.
	fn rotate(&mut self, at: f64, x: f32, y: f32, degrees: f32, phase: ScrollPhase) {
		self.flush();
		if let Open::Rotate { degrees: total, at: since, x: rx, y: ry } = &mut self.open
			&& phase != ScrollPhase::Began
			&& at - *since < GESTURE_GAP
		{
			*total += degrees;
			*since = at;
			let line = format!("rotate {} {} {}", num(*rx), num(*ry), factor(*total));
			self.last = Some(at);
			self.rewrite(line);
			return;
		}
		self.push(at, format!("rotate {} {} {}", num(x), num(y), factor(degrees)), true);
		self.open = Open::Rotate { degrees, at, x, y };
		self.pointer = Some(Vec2::new(x, y));
	}

	/// Moves the replayed pointer to `(x, y)` unless the steps already
	/// leave it there.
	fn point_at(&mut self, at: f64, x: f32, y: f32) {
		let there = self
			.pointer
			.is_some_and(|p| p.distance(Vec2::new(x, y)) < DRAG);
		if !there {
			self.push(at, format!("move {} {}", num(x), num(y)), true);
			self.pointer = Some(Vec2::new(x, y));
		}
	}

	/// Adds a step at `at`, after a `wait` for the pause before it when
	/// `pause` (a step that is part of the last one's gesture takes none).
	fn push(&mut self, at: f64, line: String, pause: bool) {
		if pause && let Some(last) = self.last {
			let gap = at - last;
			if gap >= MIN_WAIT {
				let ms = ((gap / WAIT_STEP).round() * WAIT_STEP).min(MAX_WAIT);
				self.steps.push(format!("wait {ms}"));
			}
		}
		self.last = Some(at);
		self.steps.push(line);
		self.open = Open::None;
		self.pushed = true;
	}

	/// Replaces the last step.
	fn rewrite(&mut self, line: String) {
		if let Some(last) = self.steps.last_mut()
			&& *last != line
		{
			*last = line;
			self.rewritten = true;
		}
	}
}

/// `key`'s combo in the DSL's (Playwright's) spelling: `Meta+Shift+z`,
/// `Enter`, `ArrowDown`, `F5`; `None` for modifier keys alone and keys
/// the DSL cannot name.
pub fn combo(key: &Key, mods: Modifiers) -> Option<String> {
	let name = match key {
		Key::Char(c) => c.to_lowercase().to_string(),
		Key::Enter => "Enter".to_owned(),
		Key::Escape => "Escape".to_owned(),
		Key::Tab => "Tab".to_owned(),
		Key::Backspace => "Backspace".to_owned(),
		Key::Delete => "Delete".to_owned(),
		Key::Left => "ArrowLeft".to_owned(),
		Key::Right => "ArrowRight".to_owned(),
		Key::Up => "ArrowUp".to_owned(),
		Key::Down => "ArrowDown".to_owned(),
		Key::Home => "Home".to_owned(),
		Key::End => "End".to_owned(),
		Key::PageUp => "PageUp".to_owned(),
		Key::PageDown => "PageDown".to_owned(),
		Key::Space => "Space".to_owned(),
		Key::F(n @ 1..=12) => format!("F{n}"),
		Key::F(_) | Key::Other(_) => return None,
	};
	let mut out = String::new();
	for (on, word) in [
		(mods.primary, "Meta"),
		(mods.secondary, "Control"),
		(mods.alt, "Alt"),
		(mods.shift, "Shift"),
	] {
		if on {
			out.push_str(word);
			out.push('+');
		}
	}
	out.push_str(&name);
	Some(out)
}

/// `click`'s modifier words (` ctrl meta alt shift`).
fn mod_words(mods: Modifiers) -> String {
	let mut out = String::new();
	for (on, word) in
		[(mods.secondary, "ctrl"), (mods.primary, "meta"), (mods.alt, "alt"), (mods.shift, "shift")]
	{
		if on {
			out.push(' ');
			out.push_str(word);
		}
	}
	out
}

/// A `wheel` line.
fn wheel_line(dx: f32, dy: f32, lines: bool, mods: Modifiers) -> String {
	let mut line = format!("wheel {} {}{}", num(dx), num(dy), mod_words(mods));
	if lines {
		line.push_str(" lines");
	}
	line
}

/// A coordinate or delta in whole px (`-0` written as `0`).
pub fn num(v: f32) -> String {
	let r = v.round();
	if r == 0.0 {
		"0".to_owned()
	} else {
		format!("{r}")
	}
}

/// A factor or angle to two decimals, without trailing zeros.
fn factor(v: f32) -> String {
	let r = (v * 100.0).round() / 100.0;
	if r == 0.0 {
		"0".to_owned()
	} else {
		format!("{r}")
	}
}

/// `s` as a DSL string: double-quoted with `\"`, `\\`, `\n`, `\t`
/// escapes.
pub fn quoted(s: &str) -> String {
	let mut out = String::with_capacity(s.len() + 2);
	out.push('"');
	for ch in s.chars() {
		match ch {
			'"' | '\\' => {
				out.push('\\');
				out.push(ch);
			},
			'\n' => out.push_str("\\n"),
			'\t' => out.push_str("\\t"),
			ch => out.push(ch),
		}
	}
	out.push('"');
	out
}

/// A selector as `click`'s target.
///
/// Attribute values are single-quoted when they hold no quote or escape
/// (`button[data-id='review']`); the selector is then bare when the DSL
/// reads it back verbatim (no `#` starting a word, no double quotes or tabs,
/// no option word or two numbers at the end), quoted otherwise.
pub fn target(selector: &str) -> String {
	let single;
	let selector = if selector.contains('"') && !selector.contains(['\'', '\\']) {
		single = selector.replace('"', "'");
		single.as_str()
	} else {
		selector
	};
	let words: Vec<&str> = selector.split(' ').collect();
	let option = |w: &str| {
		matches!(w, "right" | "ctrl" | "control" | "meta" | "cmd" | "alt" | "option" | "shift")
	};
	let numbers = words.len() == 2 && words.iter().all(|w| w.parse::<f32>().is_ok());
	let bare = !selector.is_empty()
		&& !words.iter().any(|w| w.is_empty() || w.starts_with('#'))
		&& !selector.contains(['"', '\\', '\t', '\n'])
		&& !words.last().is_some_and(|w| option(w))
		&& !numbers;
	if bare {
		selector.to_owned()
	} else {
		quoted(selector)
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{InputEvent, Key, Modifiers, Physical, Pointer, PointerButton, ScrollPhase};

	use super::*;

	/// A recording fed `events` at the given times, every press over `.btn`.
	fn record(events: &[(f64, InputEvent)]) -> Vec<String> {
		let mut rec = Recording::default();
		for (at, event) in events {
			rec.feed(*at, event, &mut |_| ".btn".to_owned());
		}
		rec.close();
		rec.steps
	}

	fn down(x: f32, y: f32, clicks: u32) -> InputEvent {
		InputEvent::PointerDown {
			x,
			y,
			button: PointerButton::Primary,
			clicks,
			pointer: Pointer::MOUSE,
			mods: Modifiers::default(),
		}
	}

	fn up(x: f32, y: f32) -> InputEvent {
		InputEvent::PointerUp {
			x,
			y,
			button: PointerButton::Primary,
			pointer: Pointer::MOUSE,
			mods: Modifiers::default(),
		}
	}

	fn moved(x: f32, y: f32) -> InputEvent {
		InputEvent::PointerMove { x, y, pointer: Pointer::MOUSE, mods: Modifiers::default() }
	}

	fn key(key: Key) -> InputEvent {
		InputEvent::KeyDown {
			key,
			mods: Modifiers::default(),
			repeat: false,
			physical: Physical::default(),
		}
	}

	#[test]
	fn pauses_become_rounded_capped_waits_and_short_ones_vanish() {
		let steps = record(&[
			(0.0, down(5.0, 5.0, 1)),
			(10.0, up(5.0, 5.0)),
			(100.0, key(Key::Escape)),
			(1_340.0, key(Key::Enter)),
			(60_000.0, key(Key::Tab)),
		]);
		assert_eq!(steps, [
			"click .btn",
			"key Escape",
			"wait 1200",
			"key Enter",
			"wait 5000",
			"key Tab"
		]);
	}

	#[test]
	fn a_press_that_travels_is_a_drag_with_sampled_moves() {
		let steps = record(&[
			(0.0, down(10.0, 10.0, 1)),
			(10.0, moved(11.0, 10.0)),
			(20.0, moved(30.0, 10.0)),
			(40.0, moved(50.0, 12.0)),
			(200.0, moved(80.0, 40.0)),
			(210.0, up(90.0, 40.0)),
		]);
		assert_eq!(steps, ["down 10 10", "move 50 12", "move 90 40", "up"]);
	}

	#[test]
	fn a_phased_scroll_is_one_wheel_after_moving_the_pointer_there() {
		let wheel = |dy: f32, phase| InputEvent::Wheel {
			x: 200.0,
			y: 300.0,
			dx: 0.0,
			dy,
			precise: true,
			phase,
			momentum: ScrollPhase::None,
			mods: Modifiers::default(),
		};
		let steps = record(&[
			(0.0, wheel(10.0, ScrollPhase::Began)),
			(16.0, wheel(25.5, ScrollPhase::Changed)),
			(32.0, wheel(30.0, ScrollPhase::Ended)),
		]);
		assert_eq!(steps, ["move 200 300", "wheel 0 66"]);
	}

	#[test]
	fn a_printable_key_without_text_is_a_key_step() {
		let mods = Modifiers { shift: true, ..Modifiers::default() };
		let j = InputEvent::KeyDown {
			key: Key::Char('j'),
			mods,
			repeat: false,
			physical: Physical::default(),
		};
		let release = InputEvent::KeyUp { key: Key::Char('j'), mods, physical: Physical::default() };
		assert_eq!(record(&[(0.0, j), (5.0, release)]), ["key Shift+j"]);
	}

	#[test]
	fn selectors_the_dsl_would_misread_are_quoted() {
		assert_eq!(target(".row > .name"), ".row > .name");
		assert_eq!(target("#save"), "\"#save\"");
		assert_eq!(target("button[aria-label=\"Save\"]"), "button[aria-label='Save']");
		assert_eq!(target("a[title=\"Don't\"]"), "\"a[title=\\\"Don't\\\"]\"");
		assert_eq!(target("li[title=\"a  b\"]"), "\"li[title='a  b']\"");
		assert_eq!(target("div > right"), "\"div > right\"");
	}
}
