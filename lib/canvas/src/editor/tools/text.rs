//! Click to start a text box and type; drag across to start a box that
//! wraps at the dragged width.

use aiden_math::DVec2;
use aiden_ui::{Cursor, PointerType};

use super::{Gesture, Input};
use crate::{
	editor::Core,
	model::{Change, Id, Kind, Op, Shape},
};

/// How far (view px) a press drags across before it makes a fixed-width
/// box instead of a click's autosizing one: far enough that an unsteady
/// click never makes a column of single letters (tldraw's six drag
/// distances).
const FIXED_PX: f64 = 24.0;
/// [`FIXED_PX`] for a finger.
const FIXED_TOUCH_PX: f64 = 36.0;

/// Click to start a text box and type; drag across for a fixed width.
#[derive(Debug, Default)]
pub struct TextTool {
	/// The press: page point and whether it is a finger's.
	press:   Option<(DVec2, bool)>,
	/// The fixed-width box being dragged out (committed, selected).
	sizing:  Option<Shape>,
	created: bool,
}

impl TextTool {
	/// `base` stretched across from the press at page `from` to page `to`,
	/// its first line still centered on the press, at least an em wide.
	fn stretched(core: &Core, base: &Shape, from: DVec2, to: DVec2) -> Shape {
		let mut shape = base.clone();
		let Kind::Text(t) = &mut shape.kind else {
			return shape;
		};
		t.w = (to.x - from.x).abs().max(f64::from(t.style.size));
		let left = DVec2::new(if to.x < from.x { from.x - t.w } else { from.x }, from.y - t.h * 0.5);
		let local = core
			.parent_transform(shape.parent)
			.inverse()
			.transform_point2(left);
		shape.x = local.x;
		shape.y = local.y;
		shape
	}

	/// Starts editing `id`, made by this gesture, and hands back to select.
	fn edit_new(&mut self, core: &mut Core, id: Id) {
		core.set_selection(vec![id]);
		core.begin_edit(id, true);
		self.created = true;
	}
}

impl Gesture for TextTool {
	fn down(&mut self, _core: &mut Core, input: Input<'_>) {
		self.press = Some((input.page, input.pointer.device == PointerType::Touch));
		self.sizing = None;
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		let Some((from, touch)) = self.press else {
			return;
		};
		if let Some(base) = &self.sizing {
			let next = Self::stretched(core, base, from, input.page);
			core.commit(Change::from(Op::Put(next)));
			return;
		}
		let reach = if touch { FIXED_TOUCH_PX } else { FIXED_PX };
		if (input.page.x - from.x).abs() * core.camera.zoom < reach {
			return;
		}
		let mut base = core.new_text(from);
		if let Kind::Text(t) = &mut base.kind {
			t.autosize = false;
		}
		let shape = Self::stretched(core, &base, from, input.page);
		core.mark();
		core.commit(Change::from(Op::Put(shape)));
		core.set_selection(vec![base.id]);
		self.sizing = Some(base);
	}

	fn up(&mut self, core: &mut Core, input: Input<'_>) {
		if self.press.take().is_none() {
			return;
		}
		if let Some(base) = self.sizing.take() {
			self.edit_new(core, base.id);
			return;
		}
		core.start_text(input.page);
		self.created = true;
	}

	fn cancel(&mut self, core: &mut Core) {
		self.press = None;
		if self.sizing.take().is_some() {
			core.bail();
			core.mark();
		}
	}

	fn busy(&self) -> bool {
		self.press.is_some()
	}

	fn created(&mut self) -> bool {
		std::mem::take(&mut self.created)
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		Cursor::Text
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{
		editor::tools::geo::tests::{core, drag, feed, mouse, only},
		model::Text,
	};

	#[test]
	fn a_click_creates_an_empty_text_box_and_edits_it() {
		let mut core = core();
		let mut tool = TextTool::default();
		drag(&mut tool, &mut core, &[mouse(200.0, 100.0, 0.0), mouse(200.0, 100.0, 10.0)]);
		let shape = only(&core);
		let Kind::Text(Text { text, autosize, style, h, .. }) = &shape.kind else {
			panic!("a text box");
		};
		assert!(text.is_empty() && *autosize);
		assert_eq!(style.size, core.style.text.size);
		assert_eq!(shape.x, 200.0, "starts at the click");
		assert!((shape.y + h * 0.5 - 100.0).abs() < 1e-9, "its line centered on the click");
		let editing = core.editing.as_ref().expect("editing");
		assert_eq!(editing.id, shape.id);
		assert!(editing.fresh && editing.width.is_none());
		assert_eq!(core.selection, vec![shape.id]);
		assert!(tool.created());
	}

	#[test]
	fn a_small_wobble_still_clicks_an_autosizing_box() {
		let mut core = core();
		let mut tool = TextTool::default();
		let wobble = [mouse(200.0, 100.0, 0.0), mouse(215.0, 104.0, 40.0), mouse(215.0, 104.0, 50.0)];
		drag(&mut tool, &mut core, &wobble);
		let Kind::Text(t) = &only(&core).kind else {
			panic!("a text box");
		};
		assert!(t.autosize, "under the fixed-width reach");
	}

	#[test]
	fn a_drag_across_makes_a_fixed_width_box_either_way() {
		for (to, left) in [(360.0, 200.0), (40.0, 40.0)] {
			let mut core = core();
			let mut tool = TextTool::default();
			let path = [mouse(200.0, 100.0, 0.0), mouse(300.0, 120.0, 30.0), mouse(to, 130.0, 60.0)];
			drag(&mut tool, &mut core, &path);
			let shape = only(&core);
			let Kind::Text(t) = &shape.kind else {
				panic!("a text box");
			};
			assert!(!t.autosize, "it wraps");
			assert!((t.w - 160.0).abs() < 1e-9 && (shape.x - left).abs() < 1e-9, "{shape:?}");
			assert!((shape.y + t.h * 0.5 - 100.0).abs() < 1e-9, "the press keeps its line");
			let editing = core.editing.as_ref().expect("editing");
			assert_eq!((editing.fresh, editing.width), (true, Some(160.0)));
			assert!(tool.created());
			// Left empty, the box and its creation leave nothing to undo.
			assert!(crate::editor::edit::end(&mut core));
			assert!(core.doc.snapshot().shapes.is_empty() && !core.history.can_undo());
		}
	}

	#[test]
	fn escape_mid_drag_takes_the_box_back() {
		let mut core = core();
		let mut tool = TextTool::default();
		feed(&mut tool, &mut core, 'd', &mouse(200.0, 100.0, 0.0));
		feed(&mut tool, &mut core, 'm', &mouse(320.0, 100.0, 30.0));
		assert_eq!(core.doc.snapshot().shapes.len(), 1, "the box shows while dragging");
		tool.cancel(&mut core);
		assert!(core.doc.snapshot().shapes.is_empty() && !core.history.can_undo());
		assert!(core.editing.is_none() && !tool.busy());
	}
}
