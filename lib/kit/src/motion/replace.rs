//! Symbol replace: a glyph or short label swapping in place (stop ↔ send,
//! Copy → Copied, play ↔ pause) leaves and arrives as one object changing,
//! never two overlapping half-faded ones.
//!
//! The old content goes out (opacity 1 → 0, `scale` 1 → .8 over
//! [`OUT_MS`] on `--out`), then the swap runs and the new content comes in
//! (`scale` .8 → 1 on a brisk snappy spring, opacity 0 → 1 over its first
//! [`IN_FADE_MS`]). The two never overlap. Only the node's `opacity` and
//! `scale` animate, so its own `transform` and layout stay as they are.
//!
//! ```ignore
//! use aiden_kit::motion;
//!
//! // The composer's stop button becomes send once the turn ends.
//! motion::replace(ui, glyph, move |ui| {
//! 	ui.remove_class(glyph, "stop");
//! 	ui.add_class(glyph, "send");
//! });
//! ```

use aiden_ui::{
	Document, NodeId,
	anim::{AnimId, Fill},
	css::{Property, TimingFunction, Transform},
};

use super::{Keyframe, OUT, fling::SpringParams, spring_frames, timing};

/// How long the old content takes to go (ms).
const OUT_MS: f64 = 90.0;
/// How long the new content takes to become opaque (ms); its scale
/// settles on the spring.
const IN_FADE_MS: f64 = 100.0;
/// The scale content leaves to and arrives from.
const FROM_SCALE: f64 = 0.8;

/// The arrival spring: duration .16 s, bounce .15 (brisk, a touch of
/// settle).
fn spring() -> SpringParams {
	SpringParams::from_duration(0.16, 0.15)
}

/// A replace under way on a node.
struct Replacing {
	/// The animation playing.
	anim:  AnimId,
	/// Which half.
	phase: Phase,
}

/// A pending swap of what a replace shows.
type Change = Box<dyn FnOnce(&mut Document)>;

/// A replace's half.
enum Phase {
	/// The old content going; then `change` runs at `timer`.
	Out {
		/// The swap.
		change: Change,
	},
	/// The new content arriving since `start` (document ms).
	In {
		/// When it started.
		start: f64,
	},
}

/// The new content's scale and opacity `ms` into its arrival.
fn arriving(ms: f64) -> (f64, f64) {
	let (x, _) = spring().eval(-1.0, 0.0, (ms / 1000.0).max(0.0));
	let progress = 1.0 + x;
	(FROM_SCALE + (1.0 - FROM_SCALE) * progress, (ms / IN_FADE_MS).clamp(0.0, 1.0))
}

/// Replaces what `node` shows.
///
/// Its old content goes out, then `change`
/// swaps it (sets the new glyph, label or class) and the new content comes
/// in, with no overlap. Called again mid-flight it turns from where it is:
/// while the old content is still going, the earlier swap runs at once
/// (unseen) and `change` waits for the same exit; while new content
/// arrives, that content goes out from its current scale and opacity.
pub fn replace(doc: &mut Document, node: NodeId, change: impl FnOnce(&mut Document) + 'static) {
	if !doc.contains(node) {
		change(doc);
		return;
	}
	let from = match doc.take_state::<Replacing>(node) {
		Some(Replacing { anim, phase: Phase::Out { change: earlier } }) => {
			earlier(doc);
			doc.set_state(node, Replacing { anim, phase: Phase::Out { change: Box::new(change) } });
			return;
		},
		Some(Replacing { anim, phase: Phase::In { start } }) => {
			let at = arriving(doc.now - start);
			doc.anim_cancel(anim);
			at
		},
		None => (1.0, 1.0),
	};
	let keys = vec![
		Keyframe::new()
			.set(Property::Opacity, from.1)
			.set(Property::Scale, Transform::scale(from.0 as f32)),
		Keyframe::new()
			.set(Property::Opacity, 0.0_f32)
			.set(Property::Scale, Transform::scale((FROM_SCALE * from.0) as f32)),
	];
	let ms = OUT_MS * from.1.max(0.3);
	let anim = doc.animate(node, keys, timing(ms, OUT, Fill::Forwards));
	doc.after_for(node, ms, move |doc| arrive(doc, node));
	doc.set_state(node, Replacing { anim, phase: Phase::Out { change: Box::new(change) } });
}

/// The swap, then the new content's arrival.
fn arrive(doc: &mut Document, node: NodeId) {
	let Some(Replacing { anim, phase: Phase::Out { change } }) = doc.take_state::<Replacing>(node)
	else {
		return;
	};
	change(doc);
	doc.anim_cancel(anim);
	if !doc.contains(node) {
		return;
	}
	let p = spring();
	let (keys, ms) = spring_frames(p.k, p.c, |x, _, t| {
		let fade = (t * 1000.0 / IN_FADE_MS).min(1.0);
		let scale = FROM_SCALE + (1.0 - FROM_SCALE) * x;
		Keyframe::new()
			.set(Property::Opacity, fade)
			.set(Property::Scale, Transform::scale(scale as f32))
	});
	let anim = doc.animate(node, keys, timing(ms, TimingFunction::Linear, Fill::None));
	let start = doc.now;
	doc.set_state(node, Replacing { anim, phase: Phase::In { start } });
}

#[cfg(test)]
mod tests {
	use std::{cell::Cell, rc::Rc};

	use aiden_ui::{Document, Tag};

	use super::{OUT_MS, arriving, replace};

	fn at(doc: &mut Document, ms: f64) {
		doc.update(ms);
		doc.run_callbacks();
	}

	/// The swap waits for the old content to go: no frame shows both.
	#[test]
	fn the_swap_runs_once_the_old_content_left() {
		let mut doc = Document::new();
		let body = doc.body();
		let glyph = doc.create(Tag::Span);
		doc.append(body, glyph);
		doc.update(0.0);
		let swapped = Rc::new(Cell::new(0));
		let s = Rc::clone(&swapped);
		replace(&mut doc, glyph, move |_| s.set(s.get() + 1));
		at(&mut doc, OUT_MS / 2.0);
		assert_eq!(swapped.get(), 0, "still leaving");
		// A second swap mid-exit: the first runs unseen, the second at the
		// end of the same exit.
		let s = Rc::clone(&swapped);
		replace(&mut doc, glyph, move |_| s.set(s.get() + 10));
		assert_eq!(swapped.get(), 1);
		at(&mut doc, OUT_MS + 1.0);
		assert_eq!(swapped.get(), 11);
	}

	#[test]
	fn arrival_starts_small_and_clear_and_lands_whole() {
		assert_eq!(arriving(0.0), (0.8, 0.0));
		let (scale, opacity) = arriving(600.0);
		assert!((scale - 1.0).abs() < 0.01 && opacity == 1.0);
	}
}
