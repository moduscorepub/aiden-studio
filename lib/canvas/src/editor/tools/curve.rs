//! Click anchors of a smooth curve; close on the first, double click or Enter.

use aiden_math::DVec2;
use aiden_ui::{Cursor, Key, Modifiers};

use super::{Gesture, Input, geo::stroke, polygon::Clicks};
use crate::{
	editor::Core,
	model::{Curve, Kind},
};

/// Click anchors of a smooth curve; close on the first, double click or Enter.
#[derive(Debug, Default)]
pub struct CurveTool {
	clicks:  Clicks,
	created: bool,
}

impl CurveTool {
	fn kind(core: &Core, points: Vec<DVec2>, closed: bool) -> Kind {
		Kind::Curve(Curve {
			points,
			closed,
			stroke: stroke(core),
			fill: core.style.fill.filter(|_| closed),
			fill_style: core.style.fill_style,
		})
	}

	/// Shows the draft, closed while the pointer rests on the first anchor.
	fn show(&mut self, core: &mut Core) {
		let closing =
			self.clicks.cursor.is_some() && self.clicks.cursor == self.clicks.points.first().copied();
		self.clicks.show(core, |core, mut points| {
			if closing {
				points.pop();
			}
			Self::kind(core, points, closing)
		});
	}

	/// Ends the curve (`closed` when it ended on its first anchor): two or
	/// more distinct anchors make a curve; a closed one needs three.
	fn close(&mut self, core: &mut Core, closed: bool) {
		let points = self.clicks.distinct();
		if points.len() >= 2 {
			let closed = closed && points.len() >= 3;
			self
				.clicks
				.create(core, &points, |core, points| Self::kind(core, points, closed));
			self.created = true;
		}
		self.clicks.clear(core);
	}
}

impl Gesture for CurveTool {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		if self.clicks.points.len() >= 2 && self.clicks.on_first(core, input.pointer.pos) {
			self.close(core, true);
			return;
		}
		if input.pointer.clicks >= 2 && self.busy() {
			self.close(core, false);
			return;
		}
		let at = self.clicks.aim(core, input, usize::MAX);
		self.clicks.points.push(at);
		self.clicks.cursor = None;
		self.show(core);
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		if self.busy() {
			self.clicks.cursor = Some(self.clicks.aim(core, input, 3));
			self.show(core);
		}
	}

	fn up(&mut self, _core: &mut Core, _input: Input<'_>) {}

	fn cancel(&mut self, core: &mut Core) {
		self.clicks.clear(core);
	}

	fn finish(&mut self, core: &mut Core) {
		if self.busy() {
			self.close(core, false);
		}
	}

	fn key(&mut self, core: &mut Core, key: &Key, _mods: Modifiers, down: bool) -> bool {
		if !down || !self.busy() {
			return false;
		}
		match key {
			Key::Enter => self.close(core, false),
			Key::Escape => self.clicks.clear(core),
			Key::Backspace => {
				self.clicks.points.pop();
				if self.clicks.points.is_empty() {
					self.clicks.clear(core);
				} else {
					self.show(core);
				}
			},
			_ => return false,
		}
		true
	}

	fn busy(&self) -> bool {
		!self.clicks.points.is_empty()
	}

	fn created(&mut self) -> bool {
		std::mem::take(&mut self.created)
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		Cursor::Crosshair
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		editor::{
			Pointer,
			tools::geo::tests::{core, feed, mouse, only},
		},
		model::Shape,
	};

	fn click(tool: &mut CurveTool, core: &mut Core, x: f64, y: f64, clicks: u32) {
		let p = Pointer { clicks, ..mouse(x, y, 0.0) };
		feed(tool, core, 'd', &p);
		feed(tool, core, 'u', &p);
	}

	fn curve(shape: &Shape) -> (Vec<DVec2>, bool) {
		let Kind::Curve(c) = &shape.kind else {
			panic!("a curve")
		};
		(
			c.points
				.iter()
				.map(|&q| q + DVec2::new(shape.x, shape.y))
				.collect(),
			c.closed,
		)
	}

	fn press(tool: &mut CurveTool, core: &mut Core, key: Key) -> bool {
		tool.key(core, &key, Modifiers::default(), true)
	}

	#[test]
	fn ending_on_the_first_anchor_closes_the_curve() {
		let mut core = core();
		core.style.fill = Some(core.style.color);
		let mut tool = CurveTool::default();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 100.0, 0.0, 1);
		feed(&mut tool, &mut core, 'm', &mouse(50.0, 90.0, 0.0));
		assert_eq!(core.overlay.previews.len(), 1, "a live draft");
		click(&mut tool, &mut core, 50.0, 90.0, 1);
		click(&mut tool, &mut core, 5.0, -5.0, 1);
		let shape = only(&core);
		let (points, closed) = curve(&shape);
		assert!(closed);
		assert_eq!(points.len(), 3, "the closing click adds no anchor");
		let Kind::Curve(c) = &shape.kind else {
			unreachable!()
		};
		assert!(c.fill.is_some(), "a closed curve takes the fill");
		assert_eq!(core.selection, vec![shape.id]);
		assert!(tool.created());
		assert!(core.overlay.previews.is_empty());
	}

	#[test]
	fn the_draft_shows_closed_while_the_pointer_rests_on_the_first_anchor() {
		let closed = |core: &Core| match &core.overlay.previews[0].shape.kind {
			Kind::Curve(c) => (c.closed, c.points.len()),
			other => panic!("a curve draft, got {other:?}"),
		};
		let mut core = core();
		let mut tool = CurveTool::default();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 100.0, 0.0, 1);
		feed(&mut tool, &mut core, 'm', &mouse(4.0, 3.0, 0.0));
		assert_eq!(closed(&core), (false, 3), "two anchors cannot close");
		click(&mut tool, &mut core, 50.0, 90.0, 1);
		feed(&mut tool, &mut core, 'm', &mouse(4.0, 3.0, 0.0));
		assert_eq!(closed(&core), (true, 3));
		feed(&mut tool, &mut core, 'm', &mouse(40.0, 40.0, 0.0));
		assert_eq!(closed(&core), (false, 4));
	}

	#[test]
	fn two_anchors_make_an_open_curve_by_double_click_or_enter() {
		let mut core = core();
		let mut tool = CurveTool::default();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 100.0, 50.0, 1);
		click(&mut tool, &mut core, 100.0, 50.0, 2);
		let (points, closed) = curve(&only(&core));
		assert_eq!(points, vec![DVec2::ZERO, DVec2::new(100.0, 50.0)]);
		assert!(!closed);

		let mut core = super::super::geo::tests::core();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 0.5, 0.5, 1);
		assert!(press(&mut tool, &mut core, Key::Enter));
		assert!(core.doc.snapshot().shapes.is_empty(), "one distinct anchor makes nothing");
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 60.0, 0.0, 1);
		assert!(press(&mut tool, &mut core, Key::Enter));
		assert!(!curve(&only(&core)).1);
	}

	#[test]
	fn backspace_and_escape_edit_the_draft() {
		let mut core = core();
		let mut tool = CurveTool::default();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 80.0, 0.0, 1);
		click(&mut tool, &mut core, 80.0, 80.0, 1);
		assert!(press(&mut tool, &mut core, Key::Backspace));
		assert!(press(&mut tool, &mut core, Key::Enter));
		assert_eq!(curve(&only(&core)).0.len(), 2);

		let mut core = super::super::geo::tests::core();
		click(&mut tool, &mut core, 0.0, 0.0, 1);
		click(&mut tool, &mut core, 80.0, 0.0, 1);
		assert!(press(&mut tool, &mut core, Key::Escape));
		assert!(!tool.busy() && core.overlay.previews.is_empty());
		assert!(core.doc.snapshot().shapes.is_empty() && core.outbox.is_empty());
	}
}
