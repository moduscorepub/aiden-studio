//! Drag to pan, with release inertia, stretching past the camera's room.
//! A double click zooms in a step about the pointer (⇧ zooms out), as in
//! tldraw's hand tool.

use aiden_ui::Cursor;

use super::{Gesture, Input};
use crate::editor::Core;

/// Drag to pan, with release inertia.
#[derive(Debug, Default)]
pub struct Hand {
	panning: bool,
}

impl Gesture for Hand {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		let p = input.pointer;
		if p.clicks == 2 {
			let zoom = crate::camera::step(core.camera.zoom, !p.mods.shift);
			let target = core.camera.zoomed_about(p.pos, zoom);
			let room = core.room();
			core.motion.fly(&core.camera, target, false, p.time, &room);
			return;
		}
		self.panning = true;
		let room = core.room();
		core
			.motion
			.grab(&core.camera, input.pointer.pos, input.pointer.time, &room);
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		if self.panning {
			let room = core.room();
			core
				.motion
				.drag(&mut core.camera, input.pointer.pos, input.pointer.time, &room);
		}
	}

	fn up(&mut self, core: &mut Core, input: Input<'_>) {
		if std::mem::take(&mut self.panning) {
			let room = core.room();
			core
				.motion
				.release(&mut core.camera, input.pointer.pos, input.pointer.time, &room);
		}
	}

	fn cancel(&mut self, core: &mut Core) {
		// The camera stays where the drag took it, without inertia.
		if std::mem::take(&mut self.panning) {
			let room = core.room();
			core.motion.drop_drag(&core.camera, core.now, &room);
		}
	}

	fn busy(&self) -> bool {
		self.panning
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		if self.panning {
			Cursor::Grabbing
		} else {
			Cursor::Grab
		}
	}
}

#[cfg(test)]
mod tests {
	use aiden_math::DVec2;

	use super::*;
	use crate::editor::tools::geo::tests::{core, feed, mouse};

	#[test]
	fn a_drag_pans_the_page_with_the_pointer_and_flings_on_release() {
		let mut core = core();
		let mut hand = Hand::default();
		assert_eq!(hand.cursor(&core), Cursor::Grab);
		feed(&mut hand, &mut core, 'd', &mouse(100.0, 100.0, 0.0));
		assert_eq!(hand.cursor(&core), Cursor::Grabbing);
		let page = core.page(DVec2::new(100.0, 100.0));
		for i in 1..=5 {
			let x = 100.0 + 10.0 * f64::from(i);
			feed(&mut hand, &mut core, 'm', &mouse(x, 100.0, 8.0 * f64::from(i)));
		}
		assert!((core.page(DVec2::new(150.0, 100.0)) - page).length() < 1e-9, "page under pointer");
		feed(&mut hand, &mut core, 'u', &mouse(150.0, 100.0, 40.0));
		assert!(!hand.busy());
		assert!(core.motion.moving(), "a quick release glides");
		let before = core.camera.origin;
		let room = core.room();
		core.motion.tick(&mut core.camera, 56.0, &room);
		assert!(core.camera.origin.x < before.x, "the glide continues the drag");
	}

	#[test]
	fn a_release_after_a_rest_stays_put() {
		let mut core = core();
		let mut hand = Hand::default();
		feed(&mut hand, &mut core, 'd', &mouse(0.0, 0.0, 0.0));
		feed(&mut hand, &mut core, 'm', &mouse(200.0, 0.0, 16.0));
		feed(&mut hand, &mut core, 'u', &mouse(200.0, 0.0, 500.0));
		assert!(!core.motion.moving());
	}

	#[test]
	fn a_double_click_zooms_in_about_the_pointer_and_shift_zooms_out() {
		let mut core = core();
		let mut hand = Hand::default();
		let at = DVec2::new(120.0, 80.0);
		let page = core.page(at);
		let zoom = core.camera.zoom;
		feed(&mut hand, &mut core, 'd', &mouse(at.x, at.y, 0.0));
		feed(&mut hand, &mut core, 'u', &mouse(at.x, at.y, 10.0));
		let double = crate::editor::Pointer { clicks: 2, ..mouse(at.x, at.y, 100.0) };
		feed(&mut hand, &mut core, 'd', &double);
		assert!(!hand.busy(), "no pan");
		feed(&mut hand, &mut core, 'u', &mouse(at.x, at.y, 110.0));
		let room = core.room();
		core.motion.tick(&mut core.camera, 2000.0, &room);
		assert!(core.camera.zoom > zoom, "zoomed in");
		assert!((core.page(at) - page).length() < 1e-6, "page under pointer stays");
		let zoomed = core.camera.zoom;
		let shift = crate::editor::Modifiers { shift: true, ..Default::default() };
		let out = crate::editor::Pointer { clicks: 2, mods: shift, ..mouse(at.x, at.y, 3000.0) };
		feed(&mut hand, &mut core, 'd', &out);
		core.motion.tick(&mut core.camera, 5000.0, &room);
		assert!(core.camera.zoom < zoomed, "⇧ zooms out");
	}
}
