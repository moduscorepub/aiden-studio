//! CSS follow and particles through the extension registry: grammar,
//! serialization, and follower physics on real documents.

use aiden_effects::{
	follow::{self, DocumentFollow},
	particles::{self, ParticleKind, Particles},
};
use aiden_math::DVec2;
use aiden_ui::{
	Document, NodeId, Tag,
	css::{
		Value, parse_value,
		physics::{FollowParams, FollowState},
	},
};

fn document() -> (Document, NodeId) {
	<aiden_effects::Effects as aiden_ui::Plugin>::register();
	let mut doc = Document::new();
	doc.set_viewport(400.0, 240.0, 1.0);
	let node = doc.create(Tag::Div);
	let body = doc.body();
	doc.append(body, node);
	doc.add_class(node, "f");
	let errors = doc.add_sheet(
		"follow",
		"
		.f { width:40px; height:20px; transform:scale(2); transform-origin:0 0;
			-aiden-follow:follow(3 .85 -.2); -aiden-follow-target:0px 0px; }
		.f.move { -aiden-follow-target:135px 20px; }
		.f.cancel { -aiden-follow:none; }
		.f.ramp { animation: target 1s ease-in-out both; }
		.f.fast { animation: target 250ms linear both; }
		.f.slide { transition:-aiden-follow-target 250ms linear;
			-aiden-follow-target:135px 20px; }
		@keyframes target { from { -aiden-follow-target:0px 0px; }
			to { -aiden-follow-target:135px 20px; } }
	",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.update(0.0);
	(doc, node)
}

fn value(property: aiden_ui::css::Property, css: &str) -> Value {
	parse_value(property, css)
		.unwrap_or_else(|error| panic!("{}: {css}: {error:?}", property.name()))
}

#[test]
fn grammar_parses_serializes_and_rejects() {
	<aiden_effects::Effects as aiden_ui::Plugin>::register();
	for (property, css) in [
		(particles::property(), "particles(confetti, 4294967295, 128, 1200ms, -20)"),
		(follow::property(), "follow(3 .7 -1)"),
		(follow::target_property(), "10px 20%"),
		(follow::squash_property(), ".12"),
	] {
		value(property, css);
	}
	let parsed = value(particles::property(), "particles(poof, 4294967295, 8)");
	let Some(particles) = parsed.native::<Particles>() else {
		panic!("{parsed:?}")
	};
	assert_eq!(particles.kind, ParticleKind::Poof);
	assert_eq!(particles.seed, u32::MAX);
	assert_eq!(particles.count, 8);
	assert_eq!(particles.lifetime, 1.0);
	assert_eq!(particles.gravity, 120.0);
	for (property, css) in [
		(particles::property(), "particles(poof, -1, 2)"),
		(particles::property(), "particles(poof, 4294967296, 2)"),
		(particles::property(), "particles(poof, 1.5, 2)"),
		(particles::property(), "particles(poof, 1, 2, 0s)"),
		(follow::property(), "follow(0 1 1)"),
		(follow::property(), "follow(1 -1 1)"),
		(follow::squash_property(), ".16"),
	] {
		assert!(parse_value(property, css).is_err(), "{css} parsed");
	}
	for (property, list) in [
		(follow::squash_property(), &["0.1"][..]),
		(follow::target_property(), &["calc(100% - 4px) 0"]),
		(particles::property(), &[
			"none",
			"particles(confetti, 4294967295, 30)",
			"particles(sparks, 1, 2, 0.5s, -10)",
			"particles(poof, 0, 1, 2s, 0)",
		]),
		(follow::property(), &["none", "follow(2 0.5 -1)", "follow(0.1 0 0)"]),
	] {
		for css in list {
			let parsed = value(property, css);
			let text = parsed.css(property).to_string();
			assert_eq!(value(property, &text), parsed, "{css} → {text}");
		}
	}
}

#[test]
fn css_follow_moves_real_geometry_without_overwriting_transform() {
	let (mut doc, node) = document();
	let initial = doc.rect_now(node).raw();
	doc.add_class(node, "move");
	doc.update(doc.now);
	assert!(doc.follow_active(node));
	assert_eq!(doc.follow_sample(node).unwrap().position, DVec2::ZERO);
	doc.update(100.0);
	let state = doc.follow_sample(node).unwrap();
	let moved = doc.rect_now(node).raw();
	assert!(state.position.x > 0.0 && state.position.x < 135.0);
	assert!((f64::from(moved.x - initial.x) - state.position.x).abs() < 0.001);
	assert!((moved.w - initial.w).abs() < 0.0001, "authored scale remains intact");
	doc.add_class(node, "cancel");
	doc.update(doc.now);
	assert!(doc.follow_sample(node).is_none());
	assert_eq!(doc.rect_now(node).raw(), initial);
}

#[test]
fn reduced_motion_and_removal_clear_follow_work() {
	let (mut doc, node) = document();
	doc.add_class(node, "move");
	doc.update(50.0);
	assert!(doc.follow_active(node));
	doc.set_reduced_motion(true);
	doc.update(50.0);
	let state = doc.follow_sample(node).unwrap();
	assert_eq!(state.position, DVec2::new(135.0, 20.0));
	assert_eq!(state.velocity, DVec2::ZERO);
	assert!(!doc.follow_active(node));
	doc.remove(node);
	assert!(doc.follow_sample(node).is_none());
	assert!(!doc.follow_active(node));
}

#[test]
fn repeated_seek_uses_retained_state_not_accumulated_time() {
	let (mut doc, node) = document();
	doc.add_class(node, "move");
	doc.update(doc.now);
	// CSS numbers are f32; compare against those exact authored parameters,
	// not the nearby f64 defaults.
	let tuning = FollowParams::new(f64::from(3.0_f32), f64::from(0.85_f32), f64::from(-0.2_f32));
	for ms in [150.0, 50.0, 150.0] {
		doc.seek_animations(ms);
		let actual = doc.follow_sample(node).unwrap();
		let mut expected = FollowState::new(tuning, DVec2::ZERO);
		expected.advance(DVec2::new(135.0, 20.0), DVec2::ZERO, ms / 1000.0);
		assert!((actual.position - expected.position).abs().max_element() < 1e-9);
		assert!((actual.velocity - expected.velocity).abs().max_element() < 1e-9);
	}
}

#[test]
fn finished_input_hands_off_a_seekable_physical_tail() {
	for class in ["fast", "slide"] {
		let (mut played, node) = document();
		played.add_class(node, class);
		played.update(0.0);
		for i in 1..=30 {
			played.update(f64::from(i) * 1000.0 / 120.0);
		}
		let expected = played.follow_sample(node).unwrap();

		let (mut sought, node) = document();
		sought.add_class(node, class);
		sought.seek_animations(250.0);
		let handoff = sought.follow_sample(node).unwrap();
		assert!(sought.follow_active(node), "{class}: the input finishes before its follower");
		assert!((handoff.position - expected.position).abs().max_element() < 0.001);
		assert!((handoff.velocity - expected.velocity).abs().max_element() < 0.001);

		for ms in [50.0, 0.0, 50.0] {
			sought.seek_animations(ms);
			let mut expected = handoff;
			expected.advance(DVec2::new(135.0, 20.0), DVec2::ZERO, ms / 1000.0);
			let actual = sought.follow_sample(node).unwrap();
			assert!((actual.position - expected.position).abs().max_element() < 1e-9);
			assert!((actual.velocity - expected.velocity).abs().max_element() < 1e-9);
		}

		// Resuming the document clock continues from the sought tail, not
		// from the input's original position or its clamped endpoint.
		sought.update(100.0);
		let mut expected = handoff;
		expected.advance(DVec2::new(135.0, 20.0), DVec2::ZERO, 0.15);
		let actual = sought.follow_sample(node).unwrap();
		assert!((actual.position - expected.position).abs().max_element() < 1e-9);
		assert!((actual.velocity - expected.velocity).abs().max_element() < 1e-9);
	}
}

#[test]
fn seek_replays_the_nonlinear_css_target_curve() {
	let (mut played, node) = document();
	played.add_class(node, "ramp");
	played.update(0.0);
	for i in 1..=30 {
		played.update(f64::from(i) * 1000.0 / 120.0);
	}
	let expected = played.follow_sample(node).unwrap();
	let (mut sought, node) = document();
	sought.add_class(node, "ramp");
	// Seeking must resolve a newly authored animation before retaining its
	// initial state, even without an intervening update.
	sought.seek_animations(250.0);
	let actual = sought.follow_sample(node).unwrap();
	assert!((actual.position - expected.position).abs().max_element() < 0.001);
	assert!((actual.velocity - expected.velocity).abs().max_element() < 0.001);
	sought.seek_animations(50.0);
	sought.seek_animations(250.0);
	let replayed = sought.follow_sample(node).unwrap();
	assert_eq!(actual.position, replayed.position);
	assert_eq!(actual.velocity, replayed.velocity);
	assert_eq!(actual.acceleration, replayed.acceleration);
}
