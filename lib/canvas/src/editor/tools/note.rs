//! Click to place a sticky note and type on it; drag to move the new note
//! before letting go (tldraw's note tool).

use aiden_math::DVec2;
use aiden_ui::{Cursor, PointerType};

use super::{Gesture, Input};
use crate::{
	editor::{Core, note, transform},
	model::{Change, Op, Shape},
};

/// A press moves the new note once it drags this far, view px.
const DRAG_PX: f64 = 4.0;
/// [`DRAG_PX`] for a finger.
const TOUCH_DRAG_PX: f64 = 6.0;

/// The note a press made, as it was made, and where the press began.
#[derive(Debug)]
struct Press {
	note:    Shape,
	/// Page and view points of the press.
	page:    DVec2,
	view:    DVec2,
	touch:   bool,
	dragged: bool,
}

/// Place a sticky note centered on a click and edit its label.
#[derive(Debug, Default)]
pub struct NoteTool {
	press:   Option<Press>,
	created: bool,
}

impl Gesture for NoteTool {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		let shape = note::new_note(core, input.page);
		let id = shape.id;
		core.commit(Change::from(Op::Put(shape.clone())));
		core.set_selection(vec![id]);
		self.press = Some(Press {
			note:    shape,
			page:    input.page,
			view:    input.pointer.pos,
			touch:   input.pointer.device == PointerType::Touch,
			dragged: false,
		});
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		let Some(press) = &mut self.press else {
			return;
		};
		let slop = if press.touch { TOUCH_DRAG_PX } else { DRAG_PX };
		if !press.dragged && press.view.distance(input.pointer.pos) < slop {
			return;
		}
		press.dragged = true;
		let moved = transform::translate(core, &press.note, input.page - press.page);
		core.commit(Change::from(Op::Put(moved)));
	}

	fn up(&mut self, core: &mut Core, _input: Input<'_>) {
		let Some(press) = self.press.take() else {
			return;
		};
		// The edit joins the step that made the note.
		core.begin_edit(press.note.id, true);
		self.created = true;
	}

	fn cancel(&mut self, core: &mut Core) {
		if self.press.take().is_some() {
			core.bail();
			core.mark();
		}
	}

	fn finish(&mut self, _core: &mut Core) {
		if self.press.take().is_some() {
			self.created = true;
		}
	}

	fn busy(&self) -> bool {
		self.press.is_some()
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
			NOTE_SIZE, Pointer,
			tools::geo::tests::{core, feed, mouse},
		},
		geom,
		model::{Color, Form, Kind, Swatch},
	};

	fn at(x: f64, y: f64) -> Pointer {
		mouse(x, y, 0.0)
	}

	#[test]
	fn a_click_places_a_yellow_note_centered_on_it_and_edits_it() {
		let (mut core, mut tool) = (core(), NoteTool::default());
		feed(&mut tool, &mut core, 'd', &at(300.0, 200.0));
		feed(&mut tool, &mut core, 'u', &at(301.0, 200.0));
		let id = core.selection[0];
		let s = core.doc.shape(id).unwrap();
		let f = geom::frame(s).transform(&core.doc.transform(id));
		assert_eq!((f.w, f.h), (NOTE_SIZE, NOTE_SIZE));
		assert!(f.center().distance(core.page(DVec2::new(300.0, 200.0))) < 1e-9, "{f:?}");
		let Kind::Geo(g) = &s.kind else {
			unreachable!()
		};
		assert_eq!((g.form, g.stroke.color), (Form::Note, Color::Swatch(Swatch::YELLOW)));
		assert_eq!(core.editing.as_ref().map(|e| (e.id, e.fresh)), Some((id, true)));
		assert!(tool.created());
	}

	#[test]
	fn a_drag_moves_the_new_note_before_it_lands() {
		let (mut core, mut tool) = (core(), NoteTool::default());
		feed(&mut tool, &mut core, 'd', &at(300.0, 200.0));
		feed(&mut tool, &mut core, 'm', &at(302.0, 200.0));
		let id = core.selection[0];
		let center = |core: &Core| {
			let s = core.doc.shape(id).unwrap();
			geom::frame(s).transform(&core.doc.transform(id)).center()
		};
		let still = center(&core).distance(core.page(DVec2::new(300.0, 200.0)));
		assert!(still < 1e-9, "a wobble stays put");
		feed(&mut tool, &mut core, 'm', &at(380.0, 260.0));
		feed(&mut tool, &mut core, 'u', &at(380.0, 260.0));
		let moved = center(&core) - core.page(DVec2::new(380.0, 260.0));
		assert!(moved.length() < 1e-9, "lands under the pointer: {moved:?}");
		assert_eq!(core.doc.snapshot().shapes.len(), 1);
		tool.cancel(&mut core);
		assert_eq!(core.doc.snapshot().shapes.len(), 1, "nothing left to cancel");
	}
}
