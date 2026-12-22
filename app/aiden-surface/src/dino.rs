//! The crashed pane's local, asset-free pixel T-rex runner.
//!
//! Keys and the mouse play it on the desktop (Space or ↑ jumps, ↓ ducks, a
//! click starts or jumps). A finger plays it too: a tap jumps, a press held
//! [`DUCK_HOLD_MS`] ducks until it lifts. The hints come in both wordings,
//! `.sf-key` and `.sf-touch`; `crash.css` shows the touch ones on the phone
//! shell (`html.tn-phone`).

use std::{cell::RefCell, fmt::NumBuffer, rc::Rc};

use aiden_i18n::tr;
use aiden_ui::{
	Document, EventKind, Key, NodeId, PaintCx, Painted, PointerButton, Tag, css::Property, gfx,
};

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 160.0;
const FLOOR: f32 = 136.0;
const DINO_X: f32 = 54.0;
const GRAVITY: f32 = 1800.0;
const JUMP_SPEED: f32 = 540.0;
const BASE_SPEED: f32 = 260.0;
const MAX_SPEED: f32 = 520.0;
const ACCELERATION: f32 = 6.0;
const STEP: f32 = 1.0 / 120.0;
const MAX_STEPS: usize = 12;
const MAX_OBSTACLES: usize = 4;
/// How long a finger stays down before it ducks rather than jumps (ms).
const DUCK_HOLD_MS: f64 = 180.0;

/// A mounted runner. Its state and high score live until the crashed pane is
/// removed.
pub struct Dino {
	root:  NodeId,
	state: Rc<RefCell<State>>,
}

impl Dino {
	/// Gives the runner the keys without a click ([`crate::View::focus_crash`]).
	pub(crate) fn focus(&self, ui: &mut Document) {
		ui.focus(self.root);
	}

	/// Mounts idle: only a click, Space or `ArrowUp` starts the simulation.
	pub(crate) fn mount(ui: &mut Document, parent: NodeId) -> Self {
		let root = element(ui, parent, "sf-dino");
		ui.set_attr(root, "tabindex", "0");
		ui.set_attr(root, "role", "group");
		ui.set_attr(root, "aria-label", tr!("dino.t_rex_runner"));
		ui.set_attr(root, "aria-keyshortcuts", "Space ArrowUp ArrowDown");
		let hud = element(ui, root, "sf-dino-hud");
		let best = element(ui, hud, "sf-dino-best");
		let score = element(ui, hud, "sf-dino-score");
		let stage = element(ui, root, "sf-dino-stage");
		ui.set_attr(stage, "aria-hidden", "true");
		let status = element(ui, root, "sf-dino-status");
		ui.set_attr(status, "role", "status");
		ui.set_attr(status, "aria-live", "polite");
		let status = [span(ui, status, "sf-key"), span(ui, status, "sf-touch")];
		let legend = element(ui, root, "sf-dino-legend");
		let [keys, touch] = [span(ui, legend, "sf-key"), span(ui, legend, "sf-touch")];
		ui.set_text(keys, &tr!("dino.space_jump_hold_duck_click_to"));
		ui.set_text(touch, &tr!("dino.tap_to_jump_hold_to_duck"));
		let state = Rc::new(RefCell::new(State {
			game: Game::new(),
			stage,
			best,
			score,
			status,
			last_tick: None,
			space_held: false,
			up_held: false,
			finger: None,
			ducked: false,
			shown: None,
		}));
		ui.set_painted(stage, Pixels(Rc::clone(&state)));
		state.borrow_mut().render(ui);

		let shared = Rc::clone(&state);
		ui.on_event(root, EventKind::PointerDown, move |ui, ev| {
			if !ui.direct(ev.pointer) {
				return;
			}
			// The finger plays: no pan, and a hold ducks rather than opening
			// the pane's menu.
			ev.prevent();
			ev.stop();
			let mut state = shared.borrow_mut();
			state.finger = Some(ui.now);
			state.ducked = false;
		});
		for kind in [EventKind::PointerUp, EventKind::PointerCancel] {
			let shared = Rc::clone(&state);
			ui.on_event(root, kind, move |ui, ev| {
				if !ui.direct(ev.pointer) {
					return;
				}
				let mut state = shared.borrow_mut();
				if state.finger.take().is_some() && state.ducked {
					state.game.ducking = false;
					state.render(ui);
				}
			});
		}
		let shared = Rc::clone(&state);
		ui.on_event(root, EventKind::Click, move |ui, ev| {
			if ev.button != PointerButton::Primary || ev.mods.secondary {
				return;
			}
			ev.prevent();
			ev.stop();
			ui.focus(root);
			let mut state = shared.borrow_mut();
			// A finger that held to duck lifts without jumping.
			if std::mem::take(&mut state.ducked) {
				return;
			}
			let now = ui.now;
			state.activate(now);
			state.render(ui);
			ui.wake_at(now);
		});
		let shared = Rc::clone(&state);
		ui.on_event(root, EventKind::KeyDown, move |ui, ev| {
			if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
				return;
			}
			let Some(key @ (Key::Space | Key::Up | Key::Down)) = ev.key else {
				return;
			};
			ev.prevent();
			ev.stop();
			let mut state = shared.borrow_mut();
			match key {
				Key::Space | Key::Up => {
					let held = if key == Key::Space {
						&mut state.space_held
					} else {
						&mut state.up_held
					};
					if !*held {
						*held = true;
						state.activate(ui.now);
					}
				},
				Key::Down => state.game.ducking = true,
				_ => unreachable!(),
			}
			state.render(ui);
			if state.game.phase == Phase::Running {
				let now = ui.now;
				ui.wake_at(now);
			}
		});
		let shared = Rc::clone(&state);
		ui.on_event(root, EventKind::KeyUp, move |ui, ev| {
			let mut state = shared.borrow_mut();
			match ev.key {
				Some(Key::Space) => state.space_held = false,
				Some(Key::Up) => state.up_held = false,
				Some(Key::Down) => state.game.ducking = false,
				_ => return,
			}
			ev.prevent();
			ev.stop();
			state.render(ui);
		});
		let shared = Rc::clone(&state);
		ui.on_event(root, EventKind::Blur, move |ui, _| {
			let mut state = shared.borrow_mut();
			state.space_held = false;
			state.up_held = false;
			state.finger = None;
			state.game.ducking = false;
			state.render(ui);
		});
		Self { root, state }
	}

	/// Advances at most 100 ms in twelve collision-checked steps. Suspended
	/// windows do not fast-forward into an unavoidable death. Returns
	/// whether the game still needs frames.
	pub(crate) fn tick(&self, ui: &mut Document, now: f64) -> bool {
		let mut state = self.state.borrow_mut();
		if state.game.phase != Phase::Running || !ui.contains(state.stage) {
			return false;
		}
		if let Some(down) = state.finger
			&& !state.ducked
			&& now - down >= DUCK_HOLD_MS
		{
			state.ducked = true;
			state.game.ducking = true;
		}
		let previous = state.last_tick.replace(now).unwrap_or(now);
		let elapsed = ((now - previous).max(0.0) / 1000.0) as f32;
		state.game.advance(elapsed);
		state.render(ui);
		state.game.phase == Phase::Running
	}
}

fn element(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let node = ui.create(Tag::Div);
	ui.add_class(node, class);
	ui.append(parent, node);
	node
}

/// A `<span class=class>` at the end of `parent`.
fn span(ui: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let node = ui.create(Tag::Span);
	ui.add_class(node, class);
	ui.append(parent, node);
	node
}

/// Both private prefixes fit with every u32 into this stack buffer.
fn score_label(ui: &mut Document, node: NodeId, prefix: &[u8], value: u32) {
	let mut buffer = [b'0'; 16];
	let mut number = NumBuffer::new();
	let digits = value.format_into(&mut number);
	let start = prefix.len() + 5_usize.saturating_sub(digits.len());
	buffer[..prefix.len()].copy_from_slice(prefix);
	buffer[start..start + digits.len()].copy_from_slice(digits.as_bytes());
	let text = std::str::from_utf8(&buffer[..start + digits.len()])
		.expect("score labels contain only ASCII");
	ui.set_text(node, text);
}

struct State {
	game:       Game,
	stage:      NodeId,
	best:       NodeId,
	score:      NodeId,
	/// The status line's wordings: for keys, for a finger.
	status:     [NodeId; 2],
	last_tick:  Option<f64>,
	space_held: bool,
	up_held:    bool,
	/// When the finger on the runner touched down, while it is down.
	finger:     Option<f64>,
	/// That finger held long enough to duck (its lift jumps nothing).
	ducked:     bool,
	shown:      Option<(Phase, u32, u32)>,
}

impl State {
	fn activate(&mut self, now: f64) {
		if self.game.phase != Phase::Running {
			self.game.start();
			self.last_tick = Some(now);
		}
		self.game.jump();
	}

	fn render(&mut self, ui: &mut Document) {
		let shown = (self.game.phase, self.game.score(), self.game.best);
		if self.shown != Some(shown) {
			if self.shown.is_none_or(|old| old.1 != shown.1) {
				score_label(ui, self.score, b"Score ", shown.1);
			}
			if self.shown.is_none_or(|old| old.2 != shown.2) {
				score_label(ui, self.best, b"Best ", shown.2);
			}
			if self.shown.is_none_or(|old| old.0 != shown.0) {
				let [keys, touch] = self.status;
				ui.set_text(keys, &match shown.0 {
					Phase::Ready => tr!("dino.take_a_breather_press_space_or"),
					Phase::Running => tr!("dino.jump_the_cacti_duck_under_the"),
					Phase::Dead => tr!("dino.game_over_space_or_click_to"),
				});
				ui.set_text(touch, &match shown.0 {
					Phase::Ready => tr!("dino.take_a_breather_tap_the_track"),
					Phase::Running => tr!("dino.jump_the_cacti_duck_under_the"),
					Phase::Dead => tr!("dino.game_over_tap_to_try_again"),
				});
			}
			self.shown = Some(shown);
		}
		ui.mark_repaint(self.stage);
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
	Ready,
	Running,
	Dead,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
	Cactus,
	/// Bottom edge above the ground: low birds need a jump, middle birds a duck.
	Bird {
		height: f32,
	},
}

#[derive(Clone, Copy, Debug)]
struct Obstacle {
	x:    f32,
	kind: Kind,
}

impl Obstacle {
	fn bounds(self) -> gfx::Rect {
		match self.kind {
			Kind::Cactus => gfx::Rect::new(self.x + 4.0, FLOOR - 38.0, 14.0, 38.0),
			Kind::Bird { height } => gfx::Rect::new(self.x + 4.0, FLOOR - height - 22.0, 38.0, 18.0),
		}
	}
}

/// Pure simulation: fixed obstacle storage, no clock, DOM, allocation or
/// external entropy.
struct Game {
	phase:     Phase,
	y:         f32,
	velocity:  f32,
	ducking:   bool,
	speed:     f32,
	distance:  f32,
	elapsed:   f32,
	best:      u32,
	until:     f32,
	random:    u32,
	obstacles: [Option<Obstacle>; MAX_OBSTACLES],
}

impl Game {
	const fn new() -> Self {
		Self {
			phase:     Phase::Ready,
			y:         0.0,
			velocity:  0.0,
			ducking:   false,
			speed:     BASE_SPEED,
			distance:  0.0,
			elapsed:   0.0,
			best:      0,
			until:     WIDTH,
			random:    0x7a31_d4b9,
			obstacles: [None; MAX_OBSTACLES],
		}
	}

	const fn start(&mut self) {
		let (best, random) = (self.best, self.random);
		*self = Self::new();
		self.best = best;
		self.random = random;
		self.phase = Phase::Running;
	}

	fn crouched(&self) -> bool {
		self.ducking && self.y == 0.0
	}

	fn jump(&mut self) {
		if self.phase == Phase::Running && self.y == 0.0 && !self.ducking {
			self.velocity = JUMP_SPEED;
		}
	}

	fn bounds(&self) -> gfx::Rect {
		if self.crouched() {
			gfx::Rect::new(DINO_X + 4.0, FLOOR - 22.0, 46.0, 20.0)
		} else {
			gfx::Rect::new(DINO_X + 8.0, FLOOR - self.y - 42.0, 26.0, 40.0)
		}
	}

	fn score(&self) -> u32 {
		(self.distance * 0.05) as u32
	}

	fn advance(&mut self, dt: f32) {
		if !dt.is_finite() || dt <= 0.0 {
			return;
		}
		let mut remaining = dt.min(STEP * MAX_STEPS as f32);
		for _ in 0..MAX_STEPS {
			if remaining <= 0.0 || self.phase != Phase::Running {
				break;
			}
			let step = remaining.min(STEP);
			self.step(step);
			remaining -= step;
		}
	}

	fn step(&mut self, dt: f32) {
		self.elapsed += dt;
		self.speed = (BASE_SPEED + ACCELERATION * self.elapsed).min(MAX_SPEED);
		let moved = self.speed * dt;
		self.distance += moved;
		self.best = self.best.max(self.score());
		if self.y > 0.0 || self.velocity > 0.0 {
			self.y += self.velocity * dt - 0.5 * GRAVITY * dt * dt;
			self.velocity -= GRAVITY * dt;
			if self.y <= 0.0 {
				self.y = 0.0;
				self.velocity = 0.0;
			}
		}
		for slot in &mut self.obstacles {
			if let Some(obstacle) = slot {
				obstacle.x -= moved;
				if obstacle.x < -50.0 {
					*slot = None;
				}
			}
		}
		self.until -= moved;
		if self.until <= 0.0 {
			self.spawn();
		}
		let player = self.bounds();
		if self
			.obstacles
			.iter()
			.flatten()
			.any(|obstacle| player.intersects(&obstacle.bounds()))
		{
			self.phase = Phase::Dead;
		}
	}

	const fn random(&mut self) -> u32 {
		self.random ^= self.random << 13;
		self.random ^= self.random >> 17;
		self.random ^= self.random << 5;
		self.random
	}

	fn spawn(&mut self) {
		let draw = self.random();
		let kind = if self.elapsed > 8.0 && draw % 3 == 0 {
			Kind::Bird { height: [10.0, 26.0, 64.0][(draw / 3 % 3) as usize] }
		} else {
			Kind::Cactus
		};
		if let Some(slot) = self.obstacles.iter_mut().find(|slot| slot.is_none()) {
			*slot = Some(Obstacle { x: WIDTH + 16.0, kind });
		}
		// At top speed there is still almost a full second to land and react.
		self.until = self.speed * 0.95 + 70.0 + (draw % 130) as f32;
	}
}

struct Pixels(Rc<RefCell<State>>);

impl Painted for Pixels {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let state = self.0.borrow();
		let game = &state.game;
		let scale = (cx.content.raw().w / WIDTH).min(cx.content.raw().h / HEIGHT);
		if scale <= 0.0 {
			return;
		}
		let x = cx.content.raw().x + (cx.content.raw().w - WIDTH * scale) * 0.5;
		let y = cx.content.raw().y + (cx.content.raw().h - HEIGHT * scale) * 0.5;
		let ink: gfx::Paint = cx.style.color(Property::Color).into();
		let mut fill = |left: f32, top: f32, width: f32, height: f32| {
			cx.scene.fill(
				gfx::Rect::new(x + left * scale, y + top * scale, width * scale, height * scale),
				gfx::Radii::ZERO,
				&ink,
			);
		};
		fill(0.0, FLOOR, WIDTH, 1.0);
		let scroll = game.distance.rem_euclid(36.0);
		for n in 0..18 {
			let at = n as f32 * 36.0 - scroll;
			if at >= 0.0 && at + 8.0 <= WIDTH {
				fill(at, FLOOR + 5.0 + (n % 3) as f32 * 2.0, 4.0 + (n % 2) as f32 * 4.0, 1.0);
			}
		}
		// Quiet stationary pixel clouds frame the course without an idle
		// animation.
		for (left, top) in [(174.0, 39.0), (432.0, 24.0)] {
			fill(left, top + 6.0, 30.0, 2.0);
			fill(left + 6.0, top + 2.0, 8.0, 2.0);
			fill(left + 12.0, top, 8.0, 2.0);
			fill(left + 20.0, top + 2.0, 6.0, 2.0);
		}
		let running = game.phase == Phase::Running && game.y == 0.0;
		let alternate = (game.elapsed * 10.0) as u32 % 2 != 0;
		if game.crouched() {
			bitmap(&mut fill, DUCK, DINO_X, FLOOR - 26.0);
			fill(DINO_X + 12.0, FLOOR - 4.0, 4.0, 4.0);
			fill(DINO_X + 34.0, FLOOR - if alternate && running { 6.0 } else { 4.0 }, 4.0, 4.0);
		} else {
			let top = FLOOR - game.y - 44.0;
			bitmap(&mut fill, REX, DINO_X, top);
			fill(DINO_X + 12.0, top + 36.0, 4.0, if alternate && running { 4.0 } else { 8.0 });
			fill(DINO_X + 24.0, top + 36.0, 4.0, if !alternate && running { 4.0 } else { 8.0 });
			if game.phase == Phase::Dead {
				fill(DINO_X + 32.0, top + 4.0, 2.0, 6.0);
				fill(DINO_X + 30.0, top + 6.0, 6.0, 2.0);
			}
		}
		for obstacle in game.obstacles.iter().flatten() {
			match obstacle.kind {
				Kind::Cactus => bitmap(&mut fill, CACTUS, obstacle.x, FLOOR - 40.0),
				Kind::Bird { height } => {
					let top = FLOOR - height - 28.0;
					bitmap(&mut fill, BIRD, obstacle.x, top + 8.0);
					bitmap(
						&mut fill,
						if alternate { WING_UP } else { WING_DOWN },
						obstacle.x + 18.0,
						top,
					);
				},
			}
		}
	}
}

/// Coalesces each bitmap row into rectangles rather than allocating a node per
/// pixel.
fn bitmap(fill: &mut impl FnMut(f32, f32, f32, f32), rows: &[&[u8]], x: f32, y: f32) {
	for (row, pixels) in rows.iter().enumerate() {
		let mut column = 0;
		while column < pixels.len() {
			if pixels[column] != b'#' {
				column += 1;
				continue;
			}
			let start = column;
			while column < pixels.len() && pixels[column] == b'#' {
				column += 1;
			}
			fill(x + start as f32 * 2.0, y + row as f32 * 2.0, (column - start) as f32 * 2.0, 2.0);
		}
	}
}

const REX: &[&[u8]] = &[
	b"            ######### ",
	b"           ###########",
	b"           #### ######",
	b"           ###########",
	b"           ###########",
	b"           #######    ",
	b"           #########  ",
	b"#         ####        ",
	b"##       ######       ",
	b"###     #########     ",
	b"####   ######## #     ",
	b"###############       ",
	b" ##############       ",
	b"  #############       ",
	b"   ############       ",
	b"    ##########        ",
	b"     ########         ",
	b"      ##    ##        ",
];

const DUCK: &[&[u8]] = &[
	b"                    ####### ",
	b"                   #########",
	b"                   ### #####",
	b"#                  #########",
	b"###  #######################",
	b" ########################   ",
	b"  #######################   ",
	b"    #################       ",
	b"      ##############        ",
	b"       ##        ##         ",
	b"       ##        ##         ",
];

const CACTUS: &[&[u8]] = &[
	b"    ###    ",
	b"   #####   ",
	b"   #####   ",
	b"   ##### # ",
	b" # ##### ##",
	b"## ##### ##",
	b"## ##### ##",
	b"## ##### ##",
	b"## ##### ##",
	b"## ########",
	b"########## ",
	b" ########  ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
	b"   #####   ",
];

const BIRD: &[&[u8]] = &[
	b"     ##                 ",
	b"    ####                ",
	b"   ######               ",
	b"###########             ",
	b"  ######################",
	b"    ##################  ",
	b"      ##############    ",
	b"        #########       ",
	b"          #####         ",
	b"           ##           ",
];

const WING_UP: &[&[u8]] =
	&[b"#       ", b"##      ", b"###     ", b"####    ", b"#####   ", b"######  ", b"####### "];

const WING_DOWN: &[&[u8]] = &[
	b"        ",
	b"        ",
	b"        ",
	b"        ",
	b"####### ",
	b"######  ",
	b"#####   ",
	b"####    ",
	b"###     ",
	b"##      ",
	b"#       ",
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn idle_and_dead_do_not_advance() {
		let mut game = Game::new();
		game.advance(1.0);
		assert_eq!(game.distance, 0.0);
		game.start();
		game.phase = Phase::Dead;
		game.advance(1.0);
		assert_eq!(game.distance, 0.0);
	}

	#[test]
	fn jump_has_a_bounded_apex_and_lands_without_a_double_jump() {
		let mut game = Game::new();
		game.start();
		game.until = f32::INFINITY;
		game.jump();
		let mut apex = 0.0_f32;
		for n in 0..100 {
			game.step(STEP);
			apex = apex.max(game.y);
			if n == 10 {
				let velocity = game.velocity;
				game.jump();
				assert_eq!(game.velocity, velocity);
			}
		}
		assert!((apex - JUMP_SPEED * JUMP_SPEED / (2.0 * GRAVITY)).abs() < 0.1);
		assert_eq!(game.y, 0.0);
		assert_eq!(game.velocity, 0.0);
		assert_eq!(game.phase, Phase::Running);
	}

	#[test]
	fn cactus_collides_on_ground_but_not_during_a_clear_jump() {
		let cactus = Obstacle { x: DINO_X + 8.0, kind: Kind::Cactus };
		let mut game = Game::new();
		game.start();
		game.obstacles[0] = Some(cactus);
		game.step(STEP);
		assert_eq!(game.phase, Phase::Dead);
		game.start();
		game.y = 60.0;
		game.obstacles[0] = Some(cactus);
		game.step(STEP);
		assert_eq!(game.phase, Phase::Running);
	}

	#[test]
	fn middle_bird_requires_ducking_and_low_bird_still_hits_a_duck() {
		let bird = Obstacle { x: DINO_X + 8.0, kind: Kind::Bird { height: 26.0 } };
		let mut game = Game::new();
		game.start();
		game.obstacles[0] = Some(bird);
		game.step(STEP);
		assert_eq!(game.phase, Phase::Dead);
		game.start();
		game.ducking = true;
		game.obstacles[0] = Some(bird);
		game.step(STEP);
		assert_eq!(game.phase, Phase::Running);
		game.obstacles[0] = Some(Obstacle { kind: Kind::Bird { height: 10.0 }, ..bird });
		game.step(STEP);
		assert_eq!(game.phase, Phase::Dead);
	}

	#[test]
	fn high_bird_is_safe_on_ground_but_can_hit_a_jump() {
		let bird = Obstacle { x: DINO_X + 8.0, kind: Kind::Bird { height: 64.0 } };
		let mut game = Game::new();
		game.start();
		game.obstacles[0] = Some(bird);
		game.step(STEP);
		assert_eq!(game.phase, Phase::Running);
		game.y = 60.0;
		game.step(STEP);
		assert_eq!(game.phase, Phase::Dead);
	}

	#[test]
	fn held_duck_does_not_shrink_an_airborne_hitbox() {
		let mut game = Game::new();
		game.start();
		game.jump();
		game.step(STEP);
		game.ducking = true;
		assert!(!game.crouched());
		assert_eq!(game.bounds().h, 40.0);
	}

	#[test]
	fn score_and_speed_rise_then_speed_caps_and_best_survives_restart() {
		let mut game = Game::new();
		game.start();
		game.until = f32::INFINITY;
		for _ in 0..1200 {
			game.step(STEP);
		}
		assert!(game.speed > BASE_SPEED);
		assert!(game.score() > 130);
		let earlier = game.score();
		for _ in 0..6000 {
			game.step(STEP);
		}
		assert_eq!(game.speed, MAX_SPEED);
		assert!(game.score() > earlier);
		let best = game.best;
		game.start();
		assert_eq!(game.score(), 0);
		assert_eq!(game.best, best);
		assert_eq!(game.speed, BASE_SPEED);
	}

	#[test]
	fn long_frame_work_and_obstacle_storage_are_bounded() {
		let mut game = Game::new();
		game.start();
		game.until = f32::INFINITY;
		game.advance(3600.0);
		assert!(game.elapsed <= STEP * MAX_STEPS as f32 + 0.0001);
		for _ in 0..100 {
			game.spawn();
		}
		assert_eq!(game.obstacles.iter().flatten().count(), MAX_OBSTACLES);
	}
}
