//! Touches → pointer events and two-finger gestures, and Apple Pencil's
//! `UIKit` values as the crate's.
//!
//! Apple Pencil is a pen pointer (`PointerDown`, `PointerMove`,
//! `PointerUp`, primary) from contact to lift whatever the fingers do, and
//! the fingers never count it. The first finger is a touch pointer (taps,
//! pans and long presses are the document's, as on the web). A second
//! finger cancels that pointer and the two fingers are watched until they
//! commit, leaning to a swipe: moving them together [`DECIDE`] points is a
//! two-finger swipe ([`Event::FingerSwipe`], the gesture a trackpad makes
//! with three fingers); spreading or pinching them as far, by
//! [`PINCH_SCALE`] and [`PINCH_LEAN`] times their travel, is a pinch
//! ([`Event::Magnify`], phased, about their centroid) that zooms from there
//! on, so the spread that decided it zooms nothing. Lifting either finger
//! ends the gesture; a third finger cancels it; either way the fingers left are
//! ignored until every one lifted. With raw touches on
//! ([`Fingers::set_raw`]) every further finger is a touch pointer of its own
//! instead (not primary) until every finger lifted.

use crate::{
	DVec2, Event, Modifiers, PencilAction, Pointer, PointerButton, PointerType, ScrollPhase, Vec2,
};

/// How far (points) two fingers move before they commit: their centroid
/// this far is a swipe; their distance changed this far a pinch, given
/// [`PINCH_SCALE`] and [`PINCH_LEAN`].
pub const DECIDE: f64 = 24.0;

/// How much the fingers' distance scales (up or down) before they commit to
/// a pinch: below it nothing zooms, as when a swipe's fingers drift apart.
pub const PINCH_SCALE: f64 = 1.15;

/// How many times their centroid's travel the change in the fingers'
/// distance must be for a pinch; less leans to a swipe.
pub const PINCH_LEAN: f64 = 2.0;

/// A touch, or one coalesced sample of it, as `UIKit` reports it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
	/// The `UITouch`'s address: stable while the contact lasts.
	pub key:      usize,
	/// Position in view points.
	pub pos:      DVec2,
	/// Finger or pencil.
	pub kind:     PointerType,
	/// Normalized force (0 when the screen reports none).
	pub pressure: f32,
	/// Pencil tilt from vertical in degrees (see [`tilt`]).
	pub tilt:     Vec2,
	/// `tapCount`: 1 for a single tap, 2 for a double tap, …
	pub clicks:   u32,
	/// `timestamp`: when, in seconds on the `CACurrentMediaTime` clock.
	pub time:     f64,
}

/// A contact on the screen.
#[derive(Clone, Copy, Debug)]
struct Contact {
	/// Its touch's key.
	key: usize,
	/// Its pointer id.
	id:  u32,
	/// Last position.
	pos: DVec2,
}

/// What the finger contacts are doing.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
	/// No finger.
	Idle,
	/// One finger, reported as pointer `id`.
	Pointer(u32),
	/// Raw touches: every finger is a pointer of its own; `primary` is the
	/// first finger's id (lifted or not).
	Raw { primary: u32 },
	/// Two fingers that have not committed yet: their distance and
	/// centroid when the second landed.
	Undecided { span: f64, centroid: DVec2 },
	/// A pinch: the fingers' last distance.
	Pinch { span: f64 },
	/// A two-finger swipe: the fingers' last centroid.
	Swipe { centroid: DVec2 },
	/// A gesture ended or was canceled; waiting for every finger to lift.
	Done,
}

/// The fingers and the pencil on the view and what they are doing.
#[derive(Debug)]
pub struct Fingers {
	/// Finger contacts in landing order.
	contacts: Vec<Contact>,
	/// Their gesture.
	mode:     Mode,
	/// A further finger of the touch sequence in progress is a pointer of
	/// its own ([`Self::set_raw`]).
	raw:      bool,
	/// The Apple Pencil contact, apart from the fingers.
	pen:      Option<Contact>,
	/// The pointer id Apple Pencil hovers as, which its next contact takes
	/// ([`Self::hover_id`]).
	hover:    Option<u32>,
	/// The next pointer id (1 is the mouse's).
	next:     u32,
}

impl Default for Fingers {
	fn default() -> Self {
		Self {
			contacts: Vec::new(),
			mode:     Mode::Idle,
			raw:      false,
			pen:      None,
			hover:    None,
			next:     2,
		}
	}
}

impl Fingers {
	/// Raw touches for the touch sequence in progress: while on, every
	/// further finger is delivered as a touch pointer of its own (not
	/// primary) instead of being recognized as a pinch or a two-finger
	/// swipe; once one was, the sequence stays raw until every finger
	/// lifted. Ignored while no finger is down; off again once every finger
	/// lifted. The pencil is never part of finger gestures either way.
	pub const fn set_raw(&mut self, raw: bool) {
		self.raw = raw && !self.contacts.is_empty();
	}

	/// The Apple Pencil contact's touch key, while it touches.
	pub fn pen(&self) -> Option<usize> {
		self.pen.as_ref().map(|pen| pen.key)
	}

	/// The pointer id of Apple Pencil hovering over the view: the one its
	/// next contact lands as, so hover and stroke are one pen pointer (after
	/// a lift it hovers, and lands, as a new one).
	pub fn hover_id(&mut self) -> u32 {
		if let Some(id) = self.hover {
			return id;
		}
		let id = self.new_id();
		self.hover = Some(id);
		id
	}

	/// A contact landed.
	pub fn down(&mut self, touch: Touch) -> Vec<Event> {
		if touch.kind == PointerType::Pen {
			if self.pen.is_some() {
				return Vec::new();
			}
			let id = self.hover.take().unwrap_or_else(|| self.new_id());
			self.pen = Some(Contact { key: touch.key, id, pos: touch.pos });
			return vec![press(id, &touch, true)];
		}
		let id = self.new_id();
		self
			.contacts
			.push(Contact { key: touch.key, id, pos: touch.pos });
		match (self.mode, self.contacts.len()) {
			(Mode::Idle, 1) => {
				self.mode = Mode::Pointer(id);
				vec![press(id, &touch, true)]
			},
			(Mode::Pointer(first), 2) if self.raw => {
				self.mode = Mode::Raw { primary: first };
				vec![press(id, &touch, false)]
			},
			(Mode::Raw { .. }, _) => vec![press(id, &touch, false)],
			(Mode::Pointer(first), 2) => {
				let [a, b] = [self.contacts[0].pos, self.contacts[1].pos];
				self.mode = Mode::Undecided { span: a.distance(b), centroid: midpoint(a, b) };
				vec![Event::PointerCancel { id: first }]
			},
			(Mode::Pinch { .. }, _) => {
				self.mode = Mode::Done;
				vec![self.magnify(0.0, ScrollPhase::Canceled)]
			},
			(Mode::Swipe { centroid }, _) => {
				self.mode = Mode::Done;
				vec![Event::FingerSwipe {
					pos:   centroid.as_vec2(),
					dx:    0.0,
					dy:    0.0,
					phase: ScrollPhase::Canceled,
				}]
			},
			(Mode::Undecided { .. }, _) => {
				self.mode = Mode::Done;
				Vec::new()
			},
			_ => Vec::new(),
		}
	}

	/// Contacts moved: the samples of one `UIKit` event, each touch's
	/// coalesced samples oldest first (a pinch's two fingers move together).
	/// Returns the events with the time each happened at: a pointer moves
	/// once per sample, a finger gesture steps once, to the latest positions
	/// at the latest sample's time.
	pub fn moved(&mut self, samples: &[Touch]) -> Vec<(Event, f64)> {
		let mut events = Vec::new();
		let mut gesture: Option<f64> = None;
		for sample in samples {
			if let Some(pen) = self.pen.as_mut().filter(|pen| pen.key == sample.key) {
				pen.pos = sample.pos;
				events.push((drag(pen.id, sample, true), sample.time));
				continue;
			}
			let Some(contact) = self.contacts.iter_mut().find(|c| c.key == sample.key) else {
				continue;
			};
			contact.pos = sample.pos;
			match self.mode {
				Mode::Pointer(id) if id == contact.id => {
					events.push((drag(id, sample, true), sample.time));
				},
				Mode::Raw { primary } => {
					events.push((drag(contact.id, sample, contact.id == primary), sample.time));
				},
				_ => gesture = Some(gesture.map_or(sample.time, |time| time.max(sample.time))),
			}
		}
		if let Some(time) = gesture {
			events.extend(self.step().into_iter().map(|event| (event, time)));
		}
		events
	}

	/// A contact lifted.
	pub fn up(&mut self, touch: &Touch) -> Vec<Event> {
		if let Some(pen) = self.pen.take_if(|pen| pen.key == touch.key) {
			return vec![release(pen.id, touch, true)];
		}
		let Some(id) = self.contact(touch.key).map(|c| c.id) else {
			return Vec::new();
		};
		let events = match self.mode {
			Mode::Pointer(pointer) if pointer == id => vec![release(id, touch, true)],
			Mode::Raw { primary } => vec![release(id, touch, id == primary)],
			Mode::Pinch { .. } => vec![self.magnify(0.0, ScrollPhase::Ended)],
			Mode::Swipe { centroid } => {
				vec![Event::FingerSwipe {
					pos:   centroid.as_vec2(),
					dx:    0.0,
					dy:    0.0,
					phase: ScrollPhase::Ended,
				}]
			},
			_ => Vec::new(),
		};
		self.lift(touch.key);
		events
	}

	/// The system took a contact away (an incoming call, a system gesture).
	pub fn cancel(&mut self, key: usize) -> Vec<Event> {
		if let Some(pen) = self.pen.take_if(|pen| pen.key == key) {
			return vec![Event::PointerCancel { id: pen.id }];
		}
		let Some(id) = self.contact(key).map(|c| c.id) else {
			return Vec::new();
		};
		let events = match self.mode {
			Mode::Pointer(_) | Mode::Raw { .. } => vec![Event::PointerCancel { id }],
			Mode::Pinch { .. } => vec![self.magnify(0.0, ScrollPhase::Canceled)],
			Mode::Swipe { centroid } => {
				vec![Event::FingerSwipe {
					pos:   centroid.as_vec2(),
					dx:    0.0,
					dy:    0.0,
					phase: ScrollPhase::Canceled,
				}]
			},
			_ => Vec::new(),
		};
		self.lift(key);
		events
	}

	/// The id of a new pointer.
	fn new_id(&mut self) -> u32 {
		let id = self.next;
		self.next = self.next.wrapping_add(1).max(2);
		id
	}

	/// The finger gesture's step to the contacts' current positions.
	fn step(&mut self) -> Vec<Event> {
		match self.mode {
			Mode::Undecided { span, centroid } => {
				let Some((now_span, now_centroid)) = self.pair() else {
					return Vec::new();
				};
				let spread = (now_span - span).abs();
				let travel = now_centroid.distance(centroid);
				let leans = spread >= PINCH_LEAN * travel;
				let scaled = span > 0.0
					&& now_span > 0.0
					&& (now_span / span).max(span / now_span) >= PINCH_SCALE;
				if leans && scaled && spread >= DECIDE {
					// Zooming starts here, from the distance that decided it.
					self.mode = Mode::Pinch { span: now_span };
					vec![self.magnify(0.0, ScrollPhase::Began)]
				} else if leans || travel < DECIDE {
					Vec::new()
				} else {
					self.mode = Mode::Swipe { centroid: now_centroid };
					vec![
						Event::FingerSwipe {
							pos:   centroid.as_vec2(),
							dx:    0.0,
							dy:    0.0,
							phase: ScrollPhase::Began,
						},
						Event::FingerSwipe {
							pos:   now_centroid.as_vec2(),
							dx:    now_centroid.x - centroid.x,
							dy:    now_centroid.y - centroid.y,
							phase: ScrollPhase::Changed,
						},
					]
				}
			},
			Mode::Pinch { span } => {
				let Some((now_span, _)) = self.pair() else {
					return Vec::new();
				};
				if now_span == span || span <= 0.0 {
					return Vec::new();
				}
				self.mode = Mode::Pinch { span: now_span };
				vec![self.magnify(now_span / span - 1.0, ScrollPhase::Changed)]
			},
			Mode::Swipe { centroid } => {
				let Some((_, now)) = self.pair() else {
					return Vec::new();
				};
				if now == centroid {
					return Vec::new();
				}
				self.mode = Mode::Swipe { centroid: now };
				vec![Event::FingerSwipe {
					pos:   now.as_vec2(),
					dx:    now.x - centroid.x,
					dy:    now.y - centroid.y,
					phase: ScrollPhase::Changed,
				}]
			},
			Mode::Idle | Mode::Pointer(_) | Mode::Raw { .. } | Mode::Done => Vec::new(),
		}
	}

	/// Forgets finger contact `key`; the mode ends with the gesture it was
	/// in (raw pointers stay pointers), and raw touches end with the last
	/// finger.
	fn lift(&mut self, key: usize) {
		self.contacts.retain(|c| c.key != key);
		if self.contacts.is_empty() {
			self.mode = Mode::Idle;
			self.raw = false;
		} else if !matches!(self.mode, Mode::Raw { .. }) {
			self.mode = Mode::Done;
		}
	}

	/// Finger contact `key`.
	fn contact(&self, key: usize) -> Option<&Contact> {
		self.contacts.iter().find(|c| c.key == key)
	}

	/// The first two finger contacts' distance and centroid.
	fn pair(&self) -> Option<(f64, DVec2)> {
		let [a, b] = [self.contacts.first()?.pos, self.contacts.get(1)?.pos];
		Some((a.distance(b), midpoint(a, b)))
	}

	/// A pinch step of `delta` at the first two finger contacts' centroid.
	fn magnify(&self, delta: f64, phase: ScrollPhase) -> Event {
		let pos = match self.pair() {
			Some((_, centroid)) => centroid,
			None => self.contacts.first().map_or_default(|c| c.pos),
		};
		Event::Magnify { pos: pos.as_vec2(), delta, phase }
	}
}

/// The pointer of touch `touch` as pointer `id` (Apple Pencil has no
/// eraser end).
const fn pointer(id: u32, touch: &Touch, primary: bool) -> Pointer {
	Pointer {
		kind: touch.kind,
		id,
		pressure: touch.pressure,
		tilt: touch.tilt,
		primary,
		eraser: false,
		activating: false,
	}
}

/// Touch `touch` landing as pointer `id`.
fn press(id: u32, touch: &Touch, primary: bool) -> Event {
	Event::PointerDown {
		pos:     touch.pos.as_vec2(),
		button:  PointerButton::Primary,
		clicks:  touch.clicks.max(1),
		pointer: pointer(id, touch, primary),
		mods:    Modifiers::default(),
	}
}

/// Touch `touch` moving as pointer `id`.
fn drag(id: u32, touch: &Touch, primary: bool) -> Event {
	Event::PointerMove {
		pos:     touch.pos.as_vec2(),
		pressed: true,
		pointer: pointer(id, touch, primary),
		mods:    Modifiers::default(),
	}
}

/// Touch `touch` lifting as pointer `id`.
fn release(id: u32, touch: &Touch, primary: bool) -> Event {
	Event::PointerUp {
		pos:     touch.pos.as_vec2(),
		button:  PointerButton::Primary,
		pointer: pointer(id, touch, primary),
		mods:    Modifiers::default(),
	}
}

/// The point halfway between `a` and `b`.
const fn midpoint(a: DVec2, b: DVec2) -> DVec2 {
	DVec2 { x: f64::midpoint(a.x, b.x), y: f64::midpoint(a.y, b.y) }
}

/// Apple Pencil's tilt as W3C Pointer Events `[tiltX, tiltY]` in degrees,
/// each in `-90..=90`, from its `altitudeAngle` (radians up from the
/// screen) and `azimuthAngle` (radians clockwise from the view's x axis):
/// `atan(cos(azimuth) / tan(altitude))` and
/// `atan(sin(azimuth) / tan(altitude))`. Upright it is 0; flat on the
/// screen ±90 on the axis the azimuth is closest to.
pub fn tilt(altitude: f64, azimuth: f64) -> Vec2 {
	let (sin, cos) = azimuth.sin_cos();
	if altitude <= 0.0 {
		return if cos.abs() >= sin.abs() {
			Vec2::new(90.0_f64.copysign(cos) as f32, 0.0)
		} else {
			Vec2::new(0.0, 90.0_f64.copysign(sin) as f32)
		};
	}
	let tan = altitude.tan();
	let [x, y] = [cos, sin].map(|along| (along / tan).atan().to_degrees().clamp(-90.0, 90.0) as f32);
	Vec2::new(x, y)
}

/// A `UIPencilPreferredAction` raw value as the action it names
/// ([`PencilAction::Ignore`] for values this host does not know).
pub const fn pencil_action(raw: isize) -> PencilAction {
	match raw {
		1 => PencilAction::SwitchEraser,
		2 => PencilAction::SwitchPrevious,
		3 => PencilAction::ShowColorPalette,
		4 => PencilAction::ShowInkAttributes,
		5 => PencilAction::ShowContextualPalette,
		6 => PencilAction::RunSystemShortcut,
		_ => PencilAction::Ignore,
	}
}

/// A `UIPencilInteractionPhase` raw value as a squeeze's phase; `None` for
/// values this host does not know.
pub const fn squeeze_phase(raw: usize) -> Option<ScrollPhase> {
	match raw {
		0 => Some(ScrollPhase::Began),
		1 => Some(ScrollPhase::Changed),
		2 => Some(ScrollPhase::Ended),
		3 => Some(ScrollPhase::Canceled),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

	use super::*;

	fn touch(key: usize, x: f64, y: f64) -> Touch {
		Touch {
			key,
			pos: DVec2 { x, y },
			kind: PointerType::Touch,
			pressure: 0.0,
			tilt: Vec2::ZERO,
			clicks: 1,
			time: 0.0,
		}
	}

	fn pen(key: usize, x: f64, y: f64) -> Touch {
		Touch { kind: PointerType::Pen, ..touch(key, x, y) }
	}

	fn at(time: f64, touch: Touch) -> Touch {
		Touch { time, ..touch }
	}

	/// A move's events without their times.
	fn moved(f: &mut Fingers, samples: &[Touch]) -> Vec<Event> {
		f.moved(samples)
			.into_iter()
			.map(|(event, _)| event)
			.collect()
	}

	fn phases(events: &[Event]) -> Vec<String> {
		events
			.iter()
			.map(|e| match e {
				Event::PointerDown { .. } => "down".to_owned(),
				Event::PointerMove { .. } => "move".to_owned(),
				Event::PointerUp { .. } => "up".to_owned(),
				Event::PointerCancel { .. } => "cancel".to_owned(),
				Event::Magnify { phase, .. } => format!("magnify {phase:?}"),
				Event::FingerSwipe { phase, .. } => format!("swipe {phase:?}"),
				other => format!("{other:?}"),
			})
			.collect()
	}

	/// The pointers of the pointer events among `events`.
	fn pointers(events: &[Event]) -> Vec<Pointer> {
		events
			.iter()
			.filter_map(|e| match e {
				Event::PointerDown { pointer, .. }
				| Event::PointerMove { pointer, .. }
				| Event::PointerUp { pointer, .. } => Some(*pointer),
				_ => None,
			})
			.collect()
	}

	#[test]
	fn one_finger_is_a_pointer_from_down_to_up() {
		let mut f = Fingers::default();
		let mut events = f.down(touch(7, 10.0, 10.0));
		events.extend(moved(&mut f, &[touch(7, 30.0, 10.0)]));
		events.extend(f.up(&touch(7, 30.0, 10.0)));
		assert_eq!(phases(&events), ["down", "move", "up"]);
		let ids: Vec<u32> = pointers(&events).iter().map(|p| p.id).collect();
		assert!(
			ids.iter()
				.all(|&id| id == ids[0] && id != Pointer::MOUSE.id)
		);
	}

	#[test]
	fn spreading_two_fingers_pinches_by_their_distance() {
		let mut f = Fingers::default();
		f.down(touch(1, 100.0, 100.0));
		assert_eq!(phases(&f.down(touch(2, 200.0, 100.0))), ["cancel"]);
		// Below the decision distance nothing happens yet.
		assert!(moved(&mut f, &[touch(1, 90.0, 100.0), touch(2, 210.0, 100.0)]).is_empty());
		// The pinch begins from the distance that decided it: no zoom yet.
		let began = moved(&mut f, &[touch(1, 85.0, 100.0), touch(2, 215.0, 100.0)]);
		assert_eq!(phases(&began), ["magnify Began"]);
		let Event::Magnify { delta, pos, .. } = began[0] else {
			unreachable!()
		};
		assert!(delta.abs() < 1e-9);
		assert_eq!(pos, crate::Vec2::new(150.0, 100.0));
		let step = moved(&mut f, &[touch(2, 280.0, 100.0)]);
		let Event::Magnify { delta, phase, .. } = step[0] else {
			unreachable!()
		};
		assert_eq!(phase, ScrollPhase::Changed);
		assert!((delta - 0.5).abs() < 1e-9);
		assert_eq!(phases(&f.up(&touch(1, 85.0, 100.0))), ["magnify Ended"]);
		// The finger left is ignored until it lifts.
		assert!(moved(&mut f, &[touch(2, 300.0, 300.0)]).is_empty());
		assert!(f.up(&touch(2, 300.0, 300.0)).is_empty());
		assert_eq!(phases(&f.down(touch(3, 1.0, 1.0))), ["down"]);
	}

	#[test]
	fn two_fingers_moving_together_swipe_with_their_travel() {
		let mut f = Fingers::default();
		f.down(touch(1, 100.0, 100.0));
		f.down(touch(2, 140.0, 100.0));
		let began = moved(&mut f, &[touch(1, 100.0, 130.0), touch(2, 140.0, 130.0)]);
		assert_eq!(phases(&began), ["swipe Began", "swipe Changed"]);
		assert!(matches!(began[1], Event::FingerSwipe { dx, dy, .. } if dx == 0.0 && dy == 30.0));
		let step = moved(&mut f, &[touch(1, 100.0, 140.0), touch(2, 140.0, 140.0)]);
		assert!(matches!(step[0], Event::FingerSwipe { dy, .. } if dy == 10.0));
		assert_eq!(phases(&f.up(&touch(2, 140.0, 140.0))), ["swipe Ended"]);
	}

	#[test]
	fn two_fingers_lean_to_a_swipe_and_zoom_only_past_the_dead_zone() {
		let start = |f: &mut Fingers, a: f64, b: f64| {
			f.down(touch(1, a, 100.0));
			f.down(touch(2, b, 100.0));
		};
		// Fingers drifting apart as they swipe: a swipe, not a zoom.
		let mut f = Fingers::default();
		start(&mut f, 100.0, 140.0);
		let splayed = moved(&mut f, &[touch(1, 95.0, 130.0), touch(2, 150.0, 130.0)]);
		assert_eq!(phases(&splayed), ["swipe Began", "swipe Changed"]);
		// Spreading by less than twice the travel is no pinch (nor a swipe
		// yet).
		let mut f = Fingers::default();
		start(&mut f, 100.0, 200.0);
		assert!(moved(&mut f, &[touch(1, 88.0, 116.0), touch(2, 212.0, 116.0)]).is_empty());
		// Far apart, spreading past the decision distance but within the
		// dead zone zooms nothing.
		let mut f = Fingers::default();
		start(&mut f, 100.0, 400.0);
		assert!(moved(&mut f, &[touch(1, 85.0, 100.0), touch(2, 415.0, 100.0)]).is_empty());
		let began = moved(&mut f, &[touch(1, 70.0, 100.0), touch(2, 430.0, 100.0)]);
		assert_eq!(phases(&began), ["magnify Began"]);
	}

	#[test]
	fn a_third_finger_or_the_system_cancels_the_gesture() {
		let mut f = Fingers::default();
		f.down(touch(1, 0.0, 0.0));
		f.down(touch(2, 50.0, 0.0));
		moved(&mut f, &[touch(2, 100.0, 0.0)]);
		assert_eq!(phases(&f.down(touch(3, 10.0, 10.0))), ["magnify Canceled"]);
		assert!(f.up(&touch(1, 0.0, 0.0)).is_empty());

		let mut f = Fingers::default();
		f.down(touch(1, 0.0, 0.0));
		assert_eq!(phases(&f.cancel(1)), ["cancel"]);
		assert_eq!(phases(&f.down(touch(4, 5.0, 5.0))), ["down"]);
	}

	#[test]
	fn the_pen_is_its_own_pointer_whatever_the_fingers_do() {
		let mut f = Fingers::default();
		let down = f.down(pen(9, 50.0, 50.0));
		assert_eq!(phases(&down), ["down"]);
		let stylus = pointers(&down)[0];
		assert!(stylus.kind == PointerType::Pen && stylus.primary && !stylus.eraser);
		assert_eq!(f.pen(), Some(9));
		// A finger landing is a pointer of its own and leaves the pen be.
		let finger = pointers(&f.down(touch(1, 100.0, 100.0)))[0];
		assert!(finger.primary && finger.kind == PointerType::Touch && finger.id != stylus.id);
		// A second finger cancels the finger's pointer only.
		let second = f.down(touch(2, 200.0, 100.0));
		assert!(matches!(second[..], [Event::PointerCancel { id }] if id == finger.id));
		// The pinch does not count the pen, which keeps moving.
		let both =
			moved(&mut f, &[touch(1, 85.0, 100.0), touch(2, 215.0, 100.0), pen(9, 60.0, 55.0)]);
		assert_eq!(phases(&both), ["move", "magnify Began"]);
		assert_eq!(pointers(&both)[0].id, stylus.id);
		assert_eq!(phases(&f.up(&touch(1, 85.0, 100.0))), ["magnify Ended"]);
		assert_eq!(phases(&moved(&mut f, &[pen(9, 70.0, 60.0)])), ["move"]);
		let up = f.up(&pen(9, 70.0, 60.0));
		assert!(matches!(up[..], [Event::PointerUp { pointer, .. }] if pointer.id == stylus.id));
		assert_eq!(f.pen(), None);
		// The finger left is still ignored; a new pen contact is a new pointer.
		assert!(f.up(&touch(2, 215.0, 100.0)).is_empty());
		let again = pointers(&f.down(pen(10, 0.0, 0.0)))[0];
		assert!(again.primary && again.id != stylus.id);
		assert!(f.down(pen(11, 5.0, 5.0)).is_empty());
		assert!(matches!(f.cancel(10)[..], [Event::PointerCancel { id }] if id == again.id));
	}

	#[test]
	fn the_pencil_hovers_as_the_pointer_its_next_contact_lands_as() {
		let mut f = Fingers::default();
		let hover = f.hover_id();
		assert_eq!(f.hover_id(), hover, "stable while it hovers");
		let finger = pointers(&f.down(touch(1, 0.0, 0.0)))[0];
		assert_ne!(finger.id, hover, "fingers never take it");
		let stylus = pointers(&f.down(pen(9, 5.0, 5.0)))[0];
		assert_eq!(stylus.id, hover);
		f.up(&pen(9, 5.0, 5.0));
		let after = f.hover_id();
		assert!(after != hover && after != finger.id, "a lift hovers as a new pointer");
		assert_eq!(pointers(&f.down(pen(10, 0.0, 0.0)))[0].id, after);
	}

	#[test]
	fn raw_touches_make_every_finger_a_pointer_until_all_lift() {
		let mut f = Fingers::default();
		let first = pointers(&f.down(touch(1, 0.0, 0.0)))[0];
		f.set_raw(true);
		let down = f.down(touch(2, 50.0, 0.0));
		assert_eq!(phases(&down), ["down"]);
		let second = pointers(&down)[0];
		assert!(first.primary && !second.primary && second.id != first.id);
		assert_eq!(second.kind, PointerType::Touch);
		// Spreading them is no pinch: each moves as itself.
		let moves = moved(&mut f, &[touch(1, -20.0, 0.0), touch(2, 80.0, 0.0)]);
		assert_eq!(phases(&moves), ["move", "move"]);
		let ids: Vec<(u32, bool)> = pointers(&moves).iter().map(|p| (p.id, p.primary)).collect();
		assert_eq!(ids, [(first.id, true), (second.id, false)]);
		// The first lifting leaves the second a pointer.
		assert_eq!(phases(&f.up(&touch(1, -20.0, 0.0))), ["up"]);
		let moves = moved(&mut f, &[touch(2, 90.0, 0.0)]);
		assert_eq!(pointers(&moves)[0].id, second.id);
		let up = f.up(&touch(2, 90.0, 0.0));
		assert_eq!(phases(&up), ["up"]);
		assert!(pointers(&up)[0].id == second.id && !pointers(&up)[0].primary);
		// Every finger lifted: raw is off and two fingers pinch again.
		f.down(touch(3, 0.0, 0.0));
		assert_eq!(phases(&f.down(touch(4, 50.0, 0.0))), ["cancel"]);
		// Raw asked for while no finger is down is ignored.
		f.up(&touch(3, 0.0, 0.0));
		f.up(&touch(4, 50.0, 0.0));
		f.set_raw(true);
		f.down(touch(5, 0.0, 0.0));
		assert_eq!(phases(&f.down(touch(6, 50.0, 0.0))), ["cancel"]);
	}

	#[test]
	fn coalesced_samples_move_a_pointer_once_each_at_their_time() {
		let mut f = Fingers::default();
		f.down(touch(1, 0.0, 0.0));
		let events = f.moved(&[
			at(1.0, touch(1, 1.0, 0.0)),
			at(2.0, touch(1, 2.0, 0.0)),
			at(3.0, touch(1, 3.0, 0.0)),
		]);
		let steps: Vec<(f64, f64)> = events
			.iter()
			.map(|(event, time)| match event {
				Event::PointerMove { pos, .. } => (f64::from(pos.x), *time),
				other => panic!("{other:?}"),
			})
			.collect();
		assert_eq!(steps, [(1.0, 1.0), (2.0, 2.0), (3.0, 3.0)]);
		// A pinch steps once, to the latest positions, at the latest time.
		f.down(touch(2, 103.0, 0.0));
		let events = f.moved(&[
			at(4.0, touch(2, 110.0, 0.0)),
			at(6.0, touch(2, 153.0, 0.0)),
			at(5.0, touch(1, 3.0, 0.0)),
		]);
		assert!(matches!(
			events[..],
			[(Event::Magnify { pos, phase: ScrollPhase::Began, .. }, time)]
				if pos == crate::Vec2::new(78.0, 0.0) && time == 6.0
		));
	}

	#[test]
	fn pencil_tilt_follows_the_pointer_events_conversion() {
		let close = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3;
		assert!(close(tilt(FRAC_PI_2, 1.0), Vec2::ZERO));
		assert!(close(tilt(FRAC_PI_4, 0.0), Vec2::new(45.0, 0.0)));
		assert!(close(tilt(FRAC_PI_4, FRAC_PI_2), Vec2::new(0.0, 45.0)));
		assert!(close(tilt(FRAC_PI_4, PI), Vec2::new(-45.0, 0.0)));
		assert!(close(tilt(FRAC_PI_4, FRAC_PI_4), Vec2::new(35.264, 35.264)));
		assert_eq!(tilt(0.0, 0.0), Vec2::new(90.0, 0.0));
		assert_eq!(tilt(0.0, PI), Vec2::new(-90.0, 0.0));
		assert_eq!(tilt(0.0, -FRAC_PI_2), Vec2::new(0.0, -90.0));
		assert!(
			tilt(1e-12, 0.3)
				.to_array()
				.iter()
				.all(|t| (-90.0..=90.0).contains(t))
		);
	}

	#[test]
	fn pencil_values_map_to_their_actions_and_phases() {
		let actions: Vec<PencilAction> = (0..=7).map(pencil_action).collect();
		assert_eq!(actions, [
			PencilAction::Ignore,
			PencilAction::SwitchEraser,
			PencilAction::SwitchPrevious,
			PencilAction::ShowColorPalette,
			PencilAction::ShowInkAttributes,
			PencilAction::ShowContextualPalette,
			PencilAction::RunSystemShortcut,
			PencilAction::Ignore,
		]);
		assert_eq!(pencil_action(-1), PencilAction::Ignore);
		let squeezes: Vec<Option<ScrollPhase>> = (0..=4).map(squeeze_phase).collect();
		assert_eq!(squeezes, [
			Some(ScrollPhase::Began),
			Some(ScrollPhase::Changed),
			Some(ScrollPhase::Ended),
			Some(ScrollPhase::Canceled),
			None,
		]);
	}
}
