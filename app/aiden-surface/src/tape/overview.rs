//! The Work Tape's overview (`div.sf-tape-over`): the whole axis at once
//! above the lanes, and the window the tracks show over it.
//!
//! [`Overview`] paints every lane's work as one density strip per kind of
//! work ([`Cat`]; the more of the fleet at it, the stronger), failures as red
//! marks under them, folds as dashed breaks, the time cursor while it is off
//! the live edge, and the window ([`View`](super::axis::View)) as a framed
//! stretch with the rest dimmed. [`Grab`] says what a press on it moves.

use aiden_ui::{PaintCx, Painted, VarColor, color::Rgba, gfx};

use super::Cat;

/// The tokens it paints with, in [`Overview::colors`]' order: each kind's,
/// then failures, the cursor and frame, the dimmed outside, folds.
const TOKENS: [&str; 9] = [
	"--tc-explore",
	"--tc-edit",
	"--tc-run",
	"--tc-agent",
	"--tc-other",
	"--bad",
	"--accent",
	"--tape-dim",
	"--l3",
];
/// Height (px) of the failure marks under the strips.
const MARK_H: f32 = 3.0;
/// Px between two strips.
const STRIP_GAP: f32 = 1.0;
/// How many strengths a strip's density rounds to, so runs of equal
/// strength paint as one rect.
const LEVELS: f32 = 6.0;
/// How close (px) to the window's edge a press resizes it.
pub const EDGE_PX: f32 = 6.0;

/// One span as the overview paints it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
	/// Its place on the virtual axis (ms from the start).
	pub u0:  f64,
	pub u1:  f64,
	/// Its kind of work.
	pub cat: Cat,
	/// It failed.
	pub err: bool,
}

/// The overview's painter; the Tape updates its fields through
/// `Document::update_painted`.
#[derive(Default)]
pub struct Overview {
	/// Every span of every lane.
	pub marks:  Vec<Mark>,
	/// The folds' places on the virtual axis.
	pub folds:  Vec<(f64, f64)>,
	/// The virtual axis' length.
	pub len:    f64,
	/// The window the tracks show; `None` while they show all of it.
	pub window: Option<(f64, f64)>,
	/// The cursor's place; `None` while it follows the live edge.
	pub cursor: Option<f64>,
	/// [`TOKENS`]' colors.
	colors:     [VarColor; 9],
	/// Density per px of each kind's strip, reused across paints.
	bins:       Vec<f32>,
}

impl Painted for Overview {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		for (c, name) in self.colors.iter_mut().zip(TOKENS) {
			c.sync(cx.style, name);
		}
		let r = cx.content.raw();
		if r.w < 2.0 || r.h < 8.0 || self.len <= 0.0 {
			return;
		}
		let grey = Rgba::new(0.5, 0.5, 0.5, 1.0);
		let [explore, edit, run, agent, other, bad, accent, dim, fold] =
			self.colors.each_ref().map(|c| c.get(grey));
		let kinds = [explore, edit, run, agent, other];
		#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "px")]
		let w = r.w.floor() as usize;
		#[expect(clippy::cast_precision_loss, reason = "px")]
		let wf = w as f64;
		let px = |u: f64| u / self.len * wf;
		// Each span adds the share of every px it covers to its kind's strip.
		self.bins.clear();
		self.bins.resize(w * Cat::ALL.len(), 0.0);
		for m in &self.marks {
			let (x0, x1) = (px(m.u0).max(0.0), px(m.u1).min(wf));
			if x1 <= x0 {
				continue;
			}
			let strip = &mut self.bins[m.cat.index() * w..][..w];
			#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "px")]
			let (first, last) = (x0.floor() as usize, (x1.ceil() as usize).min(w));
			for (i, bin) in strip.iter_mut().enumerate().take(last).skip(first) {
				#[expect(clippy::cast_precision_loss, reason = "px")]
				let x = i as f64;
				#[expect(clippy::cast_possible_truncation, reason = "a share of a px")]
				let cover = (x1.min(x + 1.0) - x0.max(x)) as f32;
				*bin = (*bin + cover).min(1.0);
			}
		}
		let rows = Cat::ALL.len();
		#[expect(clippy::cast_precision_loss, reason = "five strips")]
		let strip_h = (r.h - MARK_H - 1.0 - STRIP_GAP * (rows - 1) as f32) / rows as f32;
		let radii = gfx::Radii::all(0.0);
		for (k, color) in kinds.iter().enumerate() {
			#[expect(clippy::cast_precision_loss, reason = "five strips")]
			let y = (strip_h + STRIP_GAP).mul_add(k as f32, r.y);
			let strip = &self.bins[k * w..][..w];
			let mut x = 0;
			while x < w {
				let level = (strip[x] * LEVELS).ceil();
				let run = strip[x..]
					.iter()
					.take_while(|d| (**d * LEVELS).ceil() == level)
					.count();
				if level > 0.0 {
					let alpha = (level / LEVELS).mul_add(0.78, 0.22);
					#[expect(clippy::cast_precision_loss, reason = "px")]
					let rect = gfx::Rect::new(r.x + x as f32, y, run as f32, strip_h);
					cx.scene
						.fill(rect, radii, &gfx::Paint::Solid(color.fade(alpha)));
				}
				x += run;
			}
		}
		#[expect(clippy::cast_possible_truncation, reason = "px")]
		let at = |u: f64| r.x + px(u) as f32;
		// Failures under the strips.
		let bad_paint = gfx::Paint::Solid(bad);
		for m in self.marks.iter().filter(|m| m.err) {
			let x = at(m.u0);
			let w = (at(m.u1) - x).max(2.0);
			cx.scene.fill(
				gfx::Rect::new(x, r.bottom() - MARK_H, w, MARK_H),
				gfx::Radii::all(1.0),
				&bad_paint,
			);
		}
		// Folds: a dashed break across the strips.
		for &(a, b) in &self.folds {
			let x = at(a.midpoint(b)).round() + 0.5;
			let dash = gfx::Dash { pattern: vec![2.0, 3.0], offset: 0.0 };
			cx.scene.stroke(
				&[gfx::Vec2::new(x, r.y), gfx::Vec2::new(x, r.bottom())],
				1.0,
				&gfx::Paint::Solid(fold),
				Some(dash),
				false,
			);
		}
		if let Some(c) = self.cursor {
			let x = at(c);
			cx.scene
				.fill(gfx::Rect::new(x - 0.75, r.y, 1.5, r.h), radii, &gfx::Paint::Solid(accent));
		}
		// The window: the rest dimmed, a frame with grips at its edges.
		if let Some((a, b)) = self.window {
			let (xa, xb) = (at(a), at(b).max(at(a) + 2.0));
			let shade = gfx::Paint::Solid(dim);
			cx.scene
				.fill(gfx::Rect::new(r.x, r.y, xa - r.x, r.h), radii, &shade);
			cx.scene
				.fill(gfx::Rect::new(xb, r.y, r.right() - xb, r.h), radii, &shade);
			let frame = gfx::Rect::new(xa, r.y, xb - xa, r.h);
			let edge = gfx::Paint::Solid(accent);
			cx.scene.ring(frame, gfx::Radii::all(3.0), 1.0, &edge);
			for x in [xa, xb - 2.0] {
				cx.scene.fill(
					gfx::Rect::new(x, r.y + r.h * 0.3, 2.0, r.h * 0.4),
					gfx::Radii::all(1.0),
					&edge,
				);
			}
		}
	}
}

/// What a press on the overview moves, by where it landed against the
/// window `(xa, xb)` (px), when the tracks show less than everything
/// (`zoomed`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grab {
	/// The whole window, from where the press took it (virtual ms).
	Move { from: f64, a: f64, b: f64 },
	/// Its start edge, its end staying at `b`.
	Start { b: f64 },
	/// Its end edge, its start staying at `a`.
	End { a: f64 },
	/// A new window, from `anchor` to the pointer.
	Make { anchor: f64 },
}

impl Grab {
	/// What a press at `x` (px) at `u` on the virtual axis takes, the window
	/// being `a..b` drawn at `xa..xb`.
	pub fn at(x: f32, u: f64, (a, b): (f64, f64), (xa, xb): (f32, f32), zoomed: bool) -> Self {
		if !zoomed {
			Self::Make { anchor: u }
		} else if (x - xa).abs() <= EDGE_PX {
			Self::Start { b }
		} else if (x - xb).abs() <= EDGE_PX {
			Self::End { a }
		} else if (xa..=xb).contains(&x) {
			Self::Move { from: u, a, b }
		} else {
			Self::Make { anchor: u }
		}
	}

	/// The window it makes with the pointer at `u` (virtual ms), `None`
	/// while a new window has no width yet.
	pub fn window(self, u: f64) -> Option<(f64, f64)> {
		Some(match self {
			Self::Move { from, a, b } => (a + (u - from), b + (u - from)),
			Self::Start { b } => (u.min(b), b),
			Self::End { a } => (a, u.max(a)),
			Self::Make { anchor } if u == anchor => return None,
			Self::Make { anchor } => (anchor.min(u), anchor.max(u)),
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_press_takes_an_edge_the_window_or_makes_a_new_one() {
		let win = (100.0, 200.0);
		let px = (50.0, 100.0);
		assert_eq!(Grab::at(52.0, 104.0, win, px, true), Grab::Start { b: 200.0 });
		assert_eq!(Grab::at(97.0, 194.0, win, px, true), Grab::End { a: 100.0 });
		assert_eq!(Grab::at(75.0, 150.0, win, px, true), Grab::Move {
			from: 150.0,
			a:    100.0,
			b:    200.0,
		});
		assert_eq!(Grab::at(10.0, 20.0, win, px, true), Grab::Make { anchor: 20.0 });
		// Showing everything, the window is the whole strip: a press makes one.
		assert_eq!(Grab::at(75.0, 150.0, win, px, false), Grab::Make { anchor: 150.0 });
		// Dragged, each moves its part; an edge stops at the other one.
		assert_eq!(
			Grab::Move { from: 150.0, a: 100.0, b: 200.0 }.window(170.0),
			Some((120.0, 220.0))
		);
		assert_eq!(Grab::Start { b: 200.0 }.window(260.0), Some((200.0, 200.0)));
		assert_eq!(Grab::Make { anchor: 80.0 }.window(40.0), Some((40.0, 80.0)));
		assert_eq!(Grab::Make { anchor: 80.0 }.window(80.0), None);
	}
}
