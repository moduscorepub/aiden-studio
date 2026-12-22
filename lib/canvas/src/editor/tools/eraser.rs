//! The eraser. In [`EraseMode::Object`] it erases whole shapes it passes
//! over (faded until release); in [`EraseMode::Partial`] only the ink under
//! it: every stroke it crosses splits into the runs outside its swept path,
//! previewed live and committed on release. Either way one undo step, and
//! Escape puts everything back.

use aiden_math::{DAffine2, DVec2};
use aiden_ui::{Cursor, Key, Modifiers};

use super::{Gesture, Input};
use crate::{
	editor::{Core, EraseMode},
	geom::DRect,
	ink,
	model::{Change, Id, InkPoint, Kind, Op, Shape, ZIndex},
	overlay::{InPlace, Tip, TipKind},
};

/// A long move is checked in pieces this many eraser radii long (so each
/// spatial query stays small).
const SAMPLE_RADII: f64 = 0.5;
/// At most this many pieces per move.
const MAX_PIECES: usize = 64;

/// The eraser.
#[derive(Debug, Default)]
pub struct Eraser {
	/// The eraser's last page point while pressed.
	last:    Option<DVec2>,
	/// What this press erases (the style's mode when it went down).
	mode:    EraseMode,
	/// Whole shapes it passed over, in order.
	victims: Vec<Id>,
	/// Strokes it cut, in order.
	cuts:    Vec<Cut>,
	/// Scratch for spatial queries.
	near:    Vec<Id>,
}

/// A stroke the partial eraser cut, and what is left of it.
#[derive(Debug)]
struct Cut {
	/// The stroke as the document has it.
	shape:    Shape,
	/// Page → its local space.
	to_local: DAffine2,
	/// Its typical radius, local: the eraser's edge is this far beyond the
	/// points it removes, so the cut follows the eraser's edge.
	radius:   f64,
	/// The runs of points left, local.
	runs:     Vec<Vec<InkPoint>>,
	/// Ids of the runs after the first (the first keeps the stroke's).
	ids:      Vec<Id>,
	/// The stroke is a loop not cut yet: the first cut opens it there,
	/// joining the runs either side of where it began.
	looped:   bool,
}

impl Cut {
	/// The stroke with the points of run `i`, as run `i`'s shape.
	fn piece(&self, i: usize) -> Shape {
		let mut shape = self.shape.clone();
		if i > 0 {
			shape.id = self.ids[i - 1];
		}
		if let Kind::Ink(ink) = &mut shape.kind {
			ink.points = self.runs[i].iter().copied().collect();
			// What a cut leaves of a loop is open: nothing to fill.
			if ink.closed && !self.looped {
				ink.closed = false;
				ink.fill = None;
			}
		}
		shape
	}
}

impl Eraser {
	/// The eraser's page radius: half its view-px diameter.
	fn radius(core: &Core) -> f64 {
		f64::from(core.style.eraser) * 0.5 / core.camera.zoom
	}

	/// Shows the eraser's circle at page point `at`.
	fn show(core: &mut Core, at: DVec2) {
		core.overlay.tip = Some(Tip { at, radius: Self::radius(core), kind: TipKind::Eraser });
	}

	/// Erases along the segment `a`–`b`, in pieces.
	fn sweep(&mut self, core: &mut Core, a: DVec2, b: DVec2) {
		let radius = Self::radius(core);
		let pieces = ((a.distance(b) / (radius * SAMPLE_RADII)).ceil() as usize).clamp(1, MAX_PIECES);
		let mut changed = false;
		let mut near = std::mem::take(&mut self.near);
		for i in 0..pieces {
			let p = a.lerp(b, i as f64 / pieces as f64);
			let q = a.lerp(b, (i + 1) as f64 / pieces as f64);
			let area = DRect::from_points([p, q])
				.unwrap_or_default()
				.outset(radius);
			near.clear();
			core.doc.query(area, &mut near);
			for &id in &near {
				if core.locked(id) {
					continue;
				}
				changed |= match self.mode {
					EraseMode::Object => self.mark(core, id, p, q, radius),
					EraseMode::Partial => self.cut(core, id, p, q, radius),
				};
			}
		}
		self.near = near;
		if changed {
			match self.mode {
				EraseMode::Object => core.overlay.faded.clone_from(&self.victims),
				EraseMode::Partial => self.preview(core),
			}
		}
	}

	/// Marks shape `id` when the segment `p`–`q` passes over it; whether it
	/// was marked.
	fn mark(&mut self, core: &Core, id: Id, p: DVec2, q: DVec2, radius: f64) -> bool {
		if self.victims.contains(&id) {
			return false;
		}
		// A group's skeleton is empty: only its children are erased.
		let Some(skeleton) = core.skeleton(id) else {
			return false;
		};
		let to_local = core.doc.transform(id).inverse();
		let (lp, lq) = (to_local.transform_point2(p), to_local.transform_point2(q));
		let hit = skeleton.crossed(lp, lq, radius);
		if hit {
			self.victims.push(id);
		}
		hit
	}

	/// Cuts stroke `id` with the eraser's capsule along `p`–`q`; whether
	/// any of it went.
	fn cut(&mut self, core: &mut Core, id: Id, p: DVec2, q: DVec2, radius: f64) -> bool {
		let at = if let Some(at) = self.cuts.iter().position(|c| c.shape.id == id) {
			at
		} else {
			let Some(shape) = core.doc.shape(id) else {
				return false;
			};
			let Kind::Ink(stroke) = &shape.kind else {
				return false;
			};
			let to_local = core.doc.transform(id).inverse();
			let (lp, lq) = (to_local.transform_point2(p), to_local.transform_point2(q));
			if !core.skeleton(id).is_some_and(|s| s.crossed(lp, lq, radius)) {
				return false;
			}
			self.cuts.push(Cut {
				radius: ink::radius(stroke),
				runs: vec![stroke.points.to_vec()],
				shape: shape.clone(),
				to_local,
				ids: Vec::new(),
				looped: stroke.closed,
			});
			self.cuts.len() - 1
		};
		let cut = &mut self.cuts[at];
		let (lp, lq) = (cut.to_local.transform_point2(p), cut.to_local.transform_point2(q));
		let reach = radius * cut.to_local.matrix2.x_axis.length() + cut.radius;
		let mut changed = false;
		let mut runs = Vec::with_capacity(cut.runs.len());
		for run in cut.runs.drain(..) {
			match ink::cut(&run, lp, lq, reach, cut.radius) {
				Some(left) => {
					changed = true;
					runs.extend(left);
				},
				None => runs.push(run),
			}
		}
		cut.runs = runs;
		if changed
			&& std::mem::take(&mut cut.looped)
			&& let Kind::Ink(stroke) = &cut.shape.kind
		{
			// Both ends left: the run that ended the loop carries on into
			// the one that began it.
			let n = cut.runs.len();
			if n >= 2
				&& cut.runs[0].first() == stroke.points.first()
				&& cut.runs[n - 1].last() == stroke.points.last()
			{
				let head = cut.runs.remove(0);
				cut.runs[n - 2].extend(head);
			}
		}
		while cut.ids.len() + 1 < cut.runs.len() {
			cut.ids.push(core.ids.mint());
		}
		changed
	}

	/// Shows what the partial eraser leaves: the cut strokes hidden, their
	/// runs drawn in their place (at their paint depth).
	fn preview(&self, core: &mut Core) {
		let overlay = &mut core.overlay;
		overlay
			.inplace
			.retain(|p| !self.cuts.iter().any(|c| c.shape.id == p.of));
		for cut in &self.cuts {
			let of = cut.shape.id;
			if !overlay.hidden.contains(&of) {
				overlay.hidden.push(of);
			}
			overlay
				.inplace
				.extend((0..cut.runs.len()).map(|i| InPlace { of, shape: cut.piece(i) }));
		}
	}

	/// Commits what the partial eraser left as one change: each cut stroke
	/// keeps its first run, the other runs become strokes right above it, and
	/// strokes with nothing left go. A stroke changed or removed elsewhere
	/// while it was being erased is left as it now is.
	fn commit_cuts(core: &mut Core, cuts: Vec<Cut>) {
		let mut ops = Vec::new();
		let mut gone = Vec::new();
		for cut in &cuts {
			if core.doc.shape(cut.shape.id) != Some(&cut.shape) {
				continue;
			}
			if cut.runs.is_empty() {
				gone.push(cut.shape.id);
				continue;
			}
			if let Kind::Ink(stroke) = &cut.shape.kind
				&& cut.runs.len() == 1
				&& cut.runs[0][..] == stroke.points[..]
			{
				continue;
			}
			let siblings = core.doc.children(cut.shape.parent);
			let next = siblings
				.iter()
				.skip_while(|&&id| id != cut.shape.id)
				.nth(1)
				.and_then(|&id| core.doc.shape(id))
				.map(|s| s.index.clone());
			let extra = cut.runs.len() - 1;
			let indexes = ZIndex::n_between(Some(&cut.shape.index), next.as_ref(), extra);
			ops.push(Op::Put(cut.piece(0)));
			for (i, index) in indexes.into_iter().enumerate() {
				let mut piece = cut.piece(i + 1);
				piece.index = index;
				ops.push(Op::Put(piece));
			}
		}
		core.mark();
		core.commit(Change { ops });
		core.delete(&gone);
		core.mark();
	}

	/// Takes back what the press showed over the document.
	fn unshow(&self, core: &mut Core) {
		core.overlay.faded.clear();
		let cuts = &self.cuts;
		core
			.overlay
			.hidden
			.retain(|id| !cuts.iter().any(|c| c.shape.id == *id));
		core
			.overlay
			.inplace
			.retain(|p| !cuts.iter().any(|c| c.shape.id == p.of));
	}
}

impl Gesture for Eraser {
	fn down(&mut self, core: &mut Core, input: Input<'_>) {
		self.cancel(core);
		self.mode = core.style.erase;
		self.last = Some(input.page);
		Self::show(core, input.page);
		self.sweep(core, input.page, input.page);
	}

	fn moved(&mut self, core: &mut Core, input: Input<'_>) {
		Self::show(core, input.page);
		if let Some(last) = self.last {
			self.last = Some(input.page);
			self.sweep(core, last, input.page);
		}
	}

	fn up(&mut self, core: &mut Core, input: Input<'_>) {
		let Some(last) = self.last else {
			return;
		};
		self.sweep(core, last, input.page);
		self.finish(core);
	}

	fn finish(&mut self, core: &mut Core) {
		self.unshow(core);
		self.last = None;
		let victims = std::mem::take(&mut self.victims);
		let cuts = std::mem::take(&mut self.cuts);
		if !victims.is_empty() {
			core.mark();
			core.delete(&victims);
			core.mark();
		}
		if !cuts.is_empty() {
			Self::commit_cuts(core, cuts);
		}
	}

	fn cancel(&mut self, core: &mut Core) {
		self.unshow(core);
		self.last = None;
		self.victims.clear();
		self.cuts.clear();
	}

	fn key(&mut self, core: &mut Core, key: &Key, _mods: Modifiers, down: bool) -> bool {
		if down && *key == Key::Escape && self.busy() {
			self.cancel(core);
			return true;
		}
		false
	}

	fn busy(&self) -> bool {
		self.last.is_some()
	}

	fn cursor(&self, _core: &Core) -> Cursor {
		Cursor::Crosshair
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::*;
	use crate::{
		editor::tools::geo::tests::{core, feed, mouse},
		model::{Color, Easing, Form, Geo, Ink, Label, Pen, Pressure, Stroke, Swatch},
	};

	fn rect(core: &mut Core, x: f64, y: f64, locked: bool) -> Id {
		let geo = Geo {
			form:       Form::Rect,
			w:          40.0,
			h:          40.0,
			stroke:     Stroke::default(),
			fill:       None,
			label:      Label::default(),
			fill_style: Default::default(),
			grown:      DVec2::ZERO,
		};
		let mut shape = core.new_shape(Kind::Geo(geo), DVec2::new(x, y));
		shape.locked = locked;
		let id = shape.id;
		core.commit(Change::from(Op::Put(shape)));
		core.mark();
		core.outbox.clear();
		id
	}

	/// A level pen stroke from (`x0`, `y`) to (`x1`, `y`), a point every 4
	/// units, size 4.
	fn line(core: &mut Core, x0: f64, x1: f64, y: f64) -> Id {
		let n = ((x1 - x0) / 4.0) as usize;
		let points: Arc<[InkPoint]> = (0..=n)
			.map(|i| InkPoint { x: i as f32 * 4.0, y: 0.0, pressure: 0.5 })
			.collect();
		let ink = Ink {
			pen: Pen::Ink,
			color: Color::Swatch(Swatch::INK),
			size: 4.0,
			points,
			pressure: Pressure::Real,
			thinning: 1.0,
			smoothing: 0.62,
			streamline: 0.28,
			easing: Easing::Pen,
			nib: None,
			closed: false,
			fill: None,
			fill_style: Default::default(),
		};
		let shape = core.new_shape(Kind::Ink(ink), DVec2::new(x0, y));
		let id = shape.id;
		core.commit(Change::from(Op::Put(shape)));
		core.mark();
		core.outbox.clear();
		id
	}

	fn ids(core: &Core) -> Vec<Id> {
		core.doc.snapshot().shapes.iter().map(|s| s.id).collect()
	}

	/// The page x extents of every ink stroke, left to right.
	fn ink_spans(core: &Core) -> Vec<(f64, f64)> {
		let mut spans: Vec<(f64, f64)> = core
			.doc
			.snapshot()
			.shapes
			.iter()
			.filter_map(|s| match &s.kind {
				Kind::Ink(ink) => {
					let xs = ink.points.iter().map(|p| s.x + f64::from(p.x));
					Some((xs.clone().fold(f64::MAX, f64::min), xs.fold(f64::MIN, f64::max)))
				},
				_ => None,
			})
			.collect();
		spans.sort_by(|a, b| a.0.total_cmp(&b.0));
		spans
	}

	fn partial(core: &mut Core) {
		core.style.erase = EraseMode::Partial;
	}

	#[test]
	fn a_swipe_fades_what_it_crosses_and_deletes_it_on_release_as_one_step() {
		let mut core = core();
		let a = rect(&mut core, 100.0, 100.0, false);
		let b = rect(&mut core, 300.0, 100.0, false);
		let spared = rect(&mut core, 100.0, 400.0, false);
		let mut eraser = Eraser::default();
		feed(&mut eraser, &mut core, 'd', &mouse(50.0, 100.0, 0.0));
		// One fast move straight through both boxes' top edges.
		feed(&mut eraser, &mut core, 'm', &mouse(400.0, 100.0, 10.0));
		assert_eq!(core.overlay.faded, vec![a, b]);
		assert_eq!(ids(&core).len(), 3, "nothing deleted mid-swipe");
		assert_eq!(core.overlay.tip.map(|t| t.at), Some(DVec2::new(400.0, 100.0)));
		feed(&mut eraser, &mut core, 'u', &mouse(400.0, 100.0, 20.0));
		assert_eq!(ids(&core), vec![spared]);
		assert!(core.overlay.faded.is_empty());
		assert_eq!(core.outbox.len(), 1, "one change");
	}

	#[test]
	fn hollow_insides_and_locked_shapes_survive() {
		let mut core = core();
		let locked = rect(&mut core, 0.0, 0.0, true);
		let hollow = rect(&mut core, 200.0, 0.0, false);
		let mut eraser = Eraser::default();
		// Across the locked box's corner.
		feed(&mut eraser, &mut core, 'd', &mouse(-10.0, -10.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(20.0, 20.0, 5.0));
		feed(&mut eraser, &mut core, 'u', &mouse(20.0, 20.0, 10.0));
		// Inside the hollow box, clear of its edges (radius 12).
		feed(&mut eraser, &mut core, 'd', &mouse(215.0, 20.0, 20.0));
		feed(&mut eraser, &mut core, 'm', &mouse(225.0, 20.0, 25.0));
		feed(&mut eraser, &mut core, 'u', &mouse(225.0, 20.0, 30.0));
		let mut left = ids(&core);
		left.sort_unstable();
		let mut both = vec![locked, hollow];
		both.sort_unstable();
		assert_eq!(left, both);
		assert!(core.outbox.is_empty(), "nothing erased, nothing committed");
	}

	#[test]
	fn escape_and_cancel_restore_everything() {
		// D4: Escape mid-erase cancels instead of committing.
		let mut core = core();
		let a = rect(&mut core, 100.0, 100.0, false);
		let mut eraser = Eraser::default();
		feed(&mut eraser, &mut core, 'd', &mouse(90.0, 100.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(110.0, 100.0, 5.0));
		assert_eq!(core.overlay.faded, vec![a]);
		assert!(eraser.key(&mut core, &Key::Escape, Modifiers::default(), true));
		assert!(!eraser.busy());
		assert!(core.overlay.faded.is_empty());
		feed(&mut eraser, &mut core, 'u', &mouse(110.0, 100.0, 10.0));
		assert_eq!(ids(&core), vec![a]);
		assert!(core.outbox.is_empty());
	}

	#[test]
	fn the_ring_is_screen_sized() {
		let mut core = core();
		core.camera.zoom = 4.0;
		let mut eraser = Eraser::default();
		feed(&mut eraser, &mut core, 'm', &mouse(40.0, 40.0, 0.0));
		let tip = Tip { at: DVec2::new(10.0, 10.0), radius: 3.0, kind: TipKind::Eraser };
		assert_eq!(core.overlay.tip, Some(tip));
		assert!(!eraser.busy(), "hovering does not erase");
	}

	#[test]
	fn the_partial_eraser_splits_a_line_where_it_passes() {
		let mut core = core();
		partial(&mut core);
		let stroke = line(&mut core, 100.0, 300.0, 100.0);
		let mut eraser = Eraser::default();
		// Straight down across the middle (eraser radius 12).
		feed(&mut eraser, &mut core, 'd', &mouse(200.0, 60.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(200.0, 140.0, 10.0));
		assert_eq!(core.overlay.hidden, vec![stroke], "the original hides mid-erase");
		assert_eq!(core.overlay.inplace.len(), 2, "both halves preview");
		assert_eq!(ids(&core), vec![stroke], "nothing committed mid-erase");
		feed(&mut eraser, &mut core, 'u', &mouse(200.0, 140.0, 20.0));
		assert!(core.overlay.hidden.is_empty() && core.overlay.inplace.is_empty());
		let spans = ink_spans(&core);
		assert_eq!(spans.len(), 2, "two strokes: {spans:?}");
		// The cut follows the eraser's edge: 12 out, less the ink's radius
		// that the remaining ends' caps add back.
		let ((l0, l1), (r0, r1)) = (spans[0], spans[1]);
		assert!((l0 - 100.0).abs() < 1e-3 && (r1 - 300.0).abs() < 1e-3, "{spans:?}");
		assert!(l1 > 180.0 && l1 < 190.0 && r0 > 210.0 && r0 < 220.0, "{spans:?}");
		assert!(ids(&core).contains(&stroke), "the first run keeps the stroke's id");
		assert!(core.undo());
		assert_eq!(ids(&core), vec![stroke], "one undo step brings the line back whole");
		assert_eq!(ink_spans(&core), vec![(100.0, 300.0)]);
	}

	#[test]
	fn escape_restores_a_partial_erase() {
		let mut core = core();
		partial(&mut core);
		let stroke = line(&mut core, 100.0, 300.0, 100.0);
		let mut eraser = Eraser::default();
		feed(&mut eraser, &mut core, 'd', &mouse(150.0, 60.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(150.0, 140.0, 10.0));
		assert!(!core.overlay.inplace.is_empty());
		assert!(eraser.key(&mut core, &Key::Escape, Modifiers::default(), true));
		assert!(core.overlay.hidden.is_empty() && core.overlay.inplace.is_empty());
		feed(&mut eraser, &mut core, 'u', &mouse(150.0, 140.0, 20.0));
		assert_eq!(ids(&core), vec![stroke]);
		assert!(core.outbox.is_empty(), "nothing committed");
	}

	#[test]
	fn a_stroke_changed_or_removed_mid_erase_is_left_as_it_now_is() {
		let mut core = core();
		partial(&mut core);
		let moved = line(&mut core, 100.0, 300.0, 100.0);
		let removed = line(&mut core, 100.0, 300.0, 200.0);
		let mut eraser = Eraser::default();
		feed(&mut eraser, &mut core, 'd', &mouse(200.0, 60.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(200.0, 240.0, 10.0));
		assert_eq!(core.overlay.hidden.len(), 2, "both strokes are being cut");
		// Elsewhere, meanwhile: one stroke moves, the other goes.
		let mut shape = core.doc.shape(moved).expect("stroke").clone();
		shape.y += 50.0;
		core.commit(Change::from(Op::Put(shape.clone())));
		core.delete(&[removed]);
		feed(&mut eraser, &mut core, 'u', &mouse(200.0, 240.0, 20.0));
		assert_eq!(ids(&core), vec![moved], "nothing comes back, nothing splits");
		assert_eq!(core.doc.shape(moved), Some(&shape), "the moved stroke stays whole");
	}

	#[test]
	fn the_partial_eraser_leaves_other_shapes_and_removes_ink_wholly_covered() {
		let mut core = core();
		partial(&mut core);
		let boxed = rect(&mut core, 100.0, 80.0, false);
		let short = line(&mut core, 300.0, 308.0, 100.0);
		let mut eraser = Eraser::default();
		// Along the box's top edge, then over the whole short stroke.
		feed(&mut eraser, &mut core, 'd', &mouse(90.0, 80.0, 0.0));
		feed(&mut eraser, &mut core, 'm', &mouse(150.0, 80.0, 10.0));
		feed(&mut eraser, &mut core, 'm', &mouse(304.0, 100.0, 20.0));
		feed(&mut eraser, &mut core, 'u', &mouse(304.0, 100.0, 30.0));
		assert_eq!(ids(&core), vec![boxed], "the box survives, the covered stroke is gone");
		assert!(!ids(&core).contains(&short));
		assert!(core.undo());
		assert_eq!(ids(&core).len(), 2, "one step");
	}
}
