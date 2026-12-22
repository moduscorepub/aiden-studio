//! Time-dependent nodes (§4.6.9): `TimeSensor` (§6.50), and `AudioClip`
//! (§6.4) and `MovieTexture` (§6.28) as clips that never load (their
//! duration is −1, so a cycle lasts no time: they are active only while
//! looping between `startTime` and `stopTime`).
//!
//! Each node becomes active at the first step at or after `startTime`
//! unless it would already have finished by then (no events for what
//! happened before), and inactive at `stopTime` (when after `startTime`)
//! or at the end of a cycle with `loop` FALSE. A `TimeSensor` sends
//! `cycleTime` at the start of each cycle and `time` and
//! `fraction_changed` at every step, with final events at the time it
//! stops.

use super::{
	syntax::Fields,
	world::{NodeId, Value, World},
};

/// Most `cycleTime` events a `TimeSensor` sends for the cycles begun since
/// its last step. §6.50 asks for one at the beginning of every cycle while
/// promising time events only at simulation ticks; a `cycleInterval` far
/// shorter than a tick would otherwise make one tick's work unbounded, so
/// past this many only the latest cycles send (the clock still advances
/// over all of them).
const MAX_CYCLES: f64 = 64.0;

/// What kind of time-dependent node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Timed {
	/// `TimeSensor`.
	Sensor,
	/// `AudioClip`.
	Audio,
	/// `MovieTexture`.
	Movie,
}

impl Timed {
	/// The time-dependent node type `kind` names.
	pub(super) const fn of(kind: &[u8]) -> Option<Self> {
		Some(match kind {
			b"TimeSensor" => Self::Sensor,
			b"AudioClip" => Self::Audio,
			b"MovieTexture" => Self::Movie,
			_ => return None,
		})
	}

	/// Whether a set of exposedField `field` is ignored while the node is
	/// active (§4.6.9, §6.50 `cycleInterval`, §6.4 `pitch`, §6.28 `speed`).
	pub(super) const fn frozen(self, field: &[u8]) -> bool {
		match self {
			Self::Sensor => matches!(field, b"startTime" | b"cycleInterval"),
			Self::Audio => matches!(field, b"startTime" | b"pitch"),
			Self::Movie => matches!(field, b"startTime" | b"speed"),
		}
	}
}

/// What ends an active node at a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
	/// Only what its fields say (`stopTime`, the end of a cycle).
	Due,
	/// A `set_stopTime` already passed: final events now (§4.6.9).
	Now,
	/// `set_enabled` FALSE: final events now (§6.50).
	Disabled,
}

/// A time-dependent node's fields now.
struct Times {
	/// `enabled` (a `TimeSensor`'s; always for clips).
	enabled:  bool,
	/// `loop`.
	looping:  bool,
	/// `startTime`.
	start:    f64,
	/// `stopTime`.
	stop:     f64,
	/// The cycle's length: `cycleInterval`, or 0 for a clip never loaded.
	interval: f64,
}

impl Times {
	/// Whether the node would be active at `now` (§4.6.9): enabled, at or
	/// after `startTime`, before a `stopTime` that follows it, and in a
	/// cycle (looping, or within the first).
	fn runs_at(&self, now: f64) -> bool {
		let stopped = self.stop > self.start && now >= self.stop;
		let in_cycle = if self.interval > 0.0 {
			self.looping || now < self.start + self.interval
		} else {
			self.looping
		};
		self.enabled && now >= self.start && !stopped && in_cycle && self.interval >= 0.0
	}

	/// `fraction_changed` at `now` (§6.50): the fraction of the cycle, 1 at
	/// each cycle's end.
	fn fraction(&self, now: f64) -> f64 {
		let f = ((now - self.start) / self.interval).fract();
		if f == 0.0 && now > self.start { 1.0 } else { f }
	}
}

impl World {
	/// Node `id`'s time-dependent fields (`timed` its kind).
	fn times(&self, id: NodeId, timed: Timed) -> Times {
		let node = self.node(id);
		let time = |name: &[u8], default: f64| self.number(id, name).unwrap_or(default);
		Times {
			enabled:  timed != Timed::Sensor || node.flag(b"enabled", true),
			looping:  node.flag(b"loop", false),
			start:    time(b"startTime", 0.0),
			stop:     time(b"stopTime", 0.0),
			interval: match timed {
				Timed::Sensor => {
					let interval = time(b"cycleInterval", 1.0);
					// §6.50: the interval shall be positive; others never run.
					if interval > 0.0 { interval } else { -1.0 }
				},
				Timed::Audio | Timed::Movie => 0.0,
			},
		}
	}

	/// Steps time-dependent node `id` (`timed` its kind) to `now` (the
	/// timestamp of the events it sends): starts it, ends it as `stop`
	/// says, or sends a running `TimeSensor`'s outputs.
	pub(super) fn step_clock(&mut self, id: NodeId, timed: Timed, now: f64, stop: Stop) {
		let times = self.times(id, timed);
		let mut clock = self.events.clocks.get(&id).copied().unwrap_or_default();
		clock.at = Some(now);
		if !clock.active {
			if stop == Stop::Due && clock.ended != Some(now) && times.runs_at(now) {
				clock.active = true;
				clock.cycle = if times.interval > 0.0 {
					times.start + ((now - times.start) / times.interval).floor() * times.interval
				} else {
					times.start
				};
				self.events.clocks.insert(id, clock);
				self.out(id, b"isActive", Value::Bool(true));
				if timed == Timed::Sensor {
					self.out(id, b"cycleTime", time(clock.cycle));
					self.tick_outputs(id, &times, now);
				}
			} else {
				self.events.clocks.insert(id, clock);
			}
			return;
		}
		let mut end = match stop {
			Stop::Due => None,
			Stop::Now | Stop::Disabled => Some(now),
		};
		let mut began = None;
		if stop == Stop::Due {
			if times.stop > times.start && now >= times.stop {
				end = Some(times.stop);
			}
			if times.interval > 0.0 {
				let passed = ((now - clock.cycle) / times.interval).floor();
				if times.looping && passed >= 1.0 {
					// Every cycle begun since the last step sends its
					// `cycleTime` (§6.50), up to a stop at `stopTime` (no
					// cycle begins there), each one before now at its own
					// timestamp.
					let mut cycles = passed;
					if let Some(stop) = end {
						cycles = cycles.min(((stop - clock.cycle) / times.interval).ceil() - 1.0);
					}
					let first = (cycles - MAX_CYCLES).max(0.0);
					for k in first as u64 + 1..=cycles.max(0.0) as u64 {
						let at = clock.cycle + k as f64 * times.interval;
						if at < now {
							self.out_at(at, id, b"cycleTime", time(at));
						} else {
							began = Some(at);
						}
					}
					clock.cycle += passed * times.interval;
				} else if !times.looping && passed >= 1.0 {
					let finished = clock.cycle + times.interval;
					end = Some(end.map_or(finished, |e: f64| e.min(finished)));
				}
			} else if !times.looping {
				// A cycle of no length ends as soon as loop is off.
				end = Some(end.map_or(now, |e: f64| e.min(now)));
			}
		}
		if let Some(at) = end {
			clock.active = false;
			clock.ended = Some(now);
			self.events.clocks.insert(id, clock);
			if timed == Timed::Sensor {
				self.tick_outputs(id, &times, at);
			}
			self.out(id, b"isActive", Value::Bool(false));
			return;
		}
		self.events.clocks.insert(id, clock);
		if timed == Timed::Sensor {
			if let Some(cycle) = began {
				self.out(id, b"cycleTime", time(cycle));
			}
			self.tick_outputs(id, &times, now);
		}
	}

	/// A `TimeSensor`'s continuous outputs at `at`: `fraction_changed` and
	/// `time`.
	fn tick_outputs(&mut self, id: NodeId, times: &Times, at: f64) {
		self.out(id, b"fraction_changed", Value::Nums(vec![times.fraction(at)], true));
		self.out(id, b"time", time(at));
	}

	/// Steps every time-dependent node not yet stepped at `now`.
	pub(super) fn step_clocks(&mut self, now: f64) {
		for k in 0..self.events.timers.len() {
			let (id, timed) = self.events.timers[k];
			let done = self
				.events
				.clocks
				.get(&id)
				.is_some_and(|c| c.at == Some(now));
			if !done {
				self.step_clock(id, timed, now, Stop::Due);
			}
		}
	}

	/// Whether a time-dependent node is active or will start later (a
	/// `startTime` ahead, or a restart deferred to the next timestamp).
	pub(super) fn clocks_pending(&self) -> bool {
		self.events.timers.iter().any(|&(id, timed)| {
			let clock = self.events.clocks.get(&id).copied().unwrap_or_default();
			let times = self.times(id, timed);
			let startable =
				times.enabled && (times.looping || times.interval > 0.0) && times.interval >= 0.0;
			clock.active
				|| (startable
					&& (times.start > self.now
						|| (clock.ended == Some(self.now) && times.runs_at(self.now))))
		})
	}

	/// Whether time-dependent node `id` is active.
	pub(super) fn clock_active(&self, id: NodeId) -> bool {
		self.events.clocks.get(&id).is_some_and(|c| c.active)
	}
}

/// An `SFTime` value.
pub(super) fn time(t: f64) -> Value {
	Value::Nums(vec![t], true)
}
