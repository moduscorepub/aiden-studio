//! Screen transitions: the change waits for the frame capture, the effect
//! plays on the document clock and ends by itself, and reduced motion turns
//! it into a fade.

use std::{cell::Cell, rc::Rc};

use smallvec::SmallVec;
use aiden_effects::{
	Effects,
	screen::{self, FilterTransition, ScreenTransition},
};
use aiden_ui::{Document, Plugin, gfx};

fn app(reduced_motion: bool) -> Document {
	Effects::register();
	let mut doc = Document::new();
	doc.set_viewport(120.0, 80.0, 1.0);
	doc.set_reduced_motion(reduced_motion);
	doc
}

/// Plays `effect` from t=0 and returns what played, checking the change ran
/// only after the capture and the effect ended after its duration.
fn play(
	doc: &mut Document,
	effect: ScreenTransition,
	gpu: &gfx::Gpu,
	renderer: &mut gfx::Renderer,
) -> ScreenTransition {
	doc.update(0.0);
	let changed = Rc::new(Cell::new(false));
	let flag = Rc::clone(&changed);
	screen::play_then(doc, effect, move |_| flag.set(true));
	assert!(doc.update(0.0), "a requested effect wants frames");
	doc.run_callbacks();
	assert!(!changed.get(), "the change waits for the capture");
	doc.scene(gpu, renderer);
	assert!(!screen::capture_pending(doc));
	doc.run_callbacks();
	assert!(changed.get(), "the change runs once the frame is captured");
	let (played, start) = screen::playing(doc).expect("playing");
	assert_eq!(start, 0.0);
	let half = played.duration() / 2.0;
	assert!(doc.update(half));
	doc.scene(gpu, renderer);
	let (_, mid) = screen::playing(doc).expect("still playing");
	assert!((mid - 0.5).abs() < 1e-3, "progress follows the document clock: {mid}");
	doc.update(played.duration());
	doc.scene(gpu, renderer);
	assert_eq!(screen::playing(doc), None, "it ends after its duration");
	assert!(!doc.update(played.duration() + 16.0), "and stops asking for frames");
	played
}

#[test]
fn effects_capture_before_the_change_and_fade_under_reduced_motion() {
	let Ok(gpu) = gfx::Gpu::new() else {
		eprintln!("no GPU; skipping");
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let faded = play(&mut app(false), ScreenTransition::FADE, &gpu, &mut renderer);
	assert_eq!(faded, ScreenTransition::FADE);
	// The old frame eases out and is gone by 60% of the run.
	assert_eq!(screen::fade_weight(0.0), 1.0);
	assert!(screen::fade_weight(0.3) < 0.5 && screen::fade_weight(0.3) > 0.0);
	assert_eq!(screen::fade_weight(screen::FADE_GONE), 0.0);
	assert_eq!(screen::fade_weight(0.9), 0.0);
	// A theme retint's cross-fade keeps its own duration; reduced motion
	// shortens it to a short fade, never zero.
	let retint = ScreenTransition::Fade(400.0);
	assert_eq!(play(&mut app(false), retint, &gpu, &mut renderer), retint);
	assert_eq!(
		play(&mut app(true), retint, &gpu, &mut renderer),
		ScreenTransition::Fade(screen::REDUCED_FADE_MS)
	);
	assert_eq!(
		play(&mut app(true), ScreenTransition::Fade(100.0), &gpu, &mut renderer),
		ScreenTransition::Fade(100.0)
	);
	let kind = renderer.register_filter(&gpu, gfx::FilterDesc {
		label:   "effect test copy",
		wgsl:    COPY.into(),
		margin:  |_| 0.0,
		passes:  1,
		spatial: None,
	});
	let wipe = ScreenTransition::Filter(FilterTransition {
		kind,
		duration: 900.0,
		params: |t, seed| SmallVec::from_slice(&[[t, seed as f32, 0.0, 0.0]]),
	});
	assert_eq!(play(&mut app(false), wipe, &gpu, &mut renderer), wipe);
	assert_eq!(
		play(&mut app(true), wipe, &gpu, &mut renderer),
		ScreenTransition::Fade(screen::REDUCED_FADE_MS)
	);
}

/// Out of sight a window paints nothing to capture: a request waiting for
/// its capture as the document hides ends, one made while hidden is no
/// request, and the change each uncovers goes in at the next callbacks.
#[test]
fn an_effect_out_of_sight_waits_for_no_capture() {
	let mut doc = app(false);
	doc.update(0.0);
	let changes = Rc::new(Cell::new(0));
	let count = Rc::clone(&changes);
	screen::play_then(&mut doc, ScreenTransition::FADE, move |_| count.set(count.get() + 1));
	assert!(screen::capture_pending(&doc));
	doc.set_occluded(true);
	assert!(!screen::capture_pending(&doc), "hiding drops the request");
	doc.run_callbacks();
	assert_eq!(changes.get(), 1, "its change goes in without a paint");
	let count = Rc::clone(&changes);
	screen::play_then(&mut doc, ScreenTransition::FADE, move |_| count.set(count.get() + 1));
	assert!(!screen::capture_pending(&doc), "hidden, a request waits for nothing");
	doc.run_callbacks();
	assert_eq!(changes.get(), 2);
	doc.set_occluded(false);
	assert_eq!(screen::playing(&doc), None, "nothing plays once it shows again");
}

/// A filter that leaves its input as it is.
const COPY: &str =
	"fn filter_main(q: vec2i, pos: vec4f) -> vec4f { return textureLoad(src, q, 0); }";
