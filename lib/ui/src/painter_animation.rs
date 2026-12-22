//! Connects custom painters to the document's seekable animation timeline.
//!
//! A painter retains its own clock/state; its optional seek callback resets
//! that state when `motion-at` or [`Document::seek_animations`] seeks the UI.

use std::rc::Rc;

use smallvec::SmallVec;

use crate::{Document, NodeId};

/// Resets a custom painter to `(document_now_ms, elapsed_ms)` when the UI is
/// sought.
pub type PainterTimeline = Rc<dyn Fn(f64, f64)>;

impl Document {
	/// Registers a painter's seek hook; `None` removes it and node removal
	/// releases it.
	pub fn set_painter_timeline(&mut self, node: NodeId, timeline: Option<PainterTimeline>) {
		if !self.contains(node) {
			return;
		}
		if let Some(timeline) = timeline {
			self.painter_timelines.insert(node, timeline);
		} else {
			self.painter_timelines.remove(&node);
		}
	}
}

/// Seeks only registered painters, keeping ordinary custom painting free of
/// timeline work.
pub fn seek(doc: &mut Document, elapsed_ms: f64) {
	let mut changed = SmallVec::<[NodeId; 8]>::new();
	for (&node, timeline) in &doc.painter_timelines {
		timeline(doc.now, elapsed_ms.max(0.0));
		changed.push(node);
	}
	for node in changed {
		doc.mark_repaint(node);
	}
}
