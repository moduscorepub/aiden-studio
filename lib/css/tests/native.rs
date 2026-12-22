//! Core vendor animation syntax (`-aiden-caret-animation`, `spring()`)
//! and payload regressions.
use aiden_css::{Property as P, Value, interpolate, parse_value};

fn value(property: P, css: &str) -> Value {
	parse_value(property, css)
		.unwrap_or_else(|error| panic!("{}: {css}: {error:?}", property.name()))
}

#[test]
fn caret_and_spring_parse_and_reject_invalid_values() {
	for (property, css) in [
		(P::AidenCaretAnimation, "caret(680ms,320ms,70ms)"),
		(P::TransitionTimingFunction, "spring(400ms, .2)"),
	] {
		value(property, css);
	}
	for (property, css) in [
		(P::AidenCaretAnimation, "caret(0s,1s,0s)"),
		(P::AidenCaretAnimation, "caret(1s,-1s,0s)"),
		(P::TransitionTimingFunction, "spring(0s, .2)"),
		(P::TransitionTimingFunction, "spring(1s, -1)"),
		(P::TransitionTimingFunction, "spring(1s, 1)"),
	] {
		assert!(
			parse_value(property, css).is_err(),
			"unexpectedly accepted {}: {css}",
			property.name()
		);
	}
}

#[test]
fn caret_and_spring_use_existing_animation_values() {
	assert_eq!(
		interpolate(
			&value(P::AidenCaretAnimation, "caret(1s,0s,0s)"),
			&value(P::AidenCaretAnimation, "caret(2s,1s,100ms)"),
			0.5
		),
		Some(Value::CaretAnimation(Some([1.5, 0.5, 0.05])))
	);
	assert!(
		interpolate(
			&value(P::AidenCaretAnimation, "auto"),
			&value(P::AidenCaretAnimation, "blink"),
			0.5
		)
		.is_none()
	);
	let Value::Timings(t) = value(P::TransitionTimingFunction, "spring(400ms,.3)") else {
		panic!()
	};
	assert_eq!(t[0].evaluate(0.0), 0.0);
	assert_eq!(t[0].evaluate(1.0), 1.0);
	let expected = 1.0
		+ aiden_css::physics::SpringParams::from_duration(0.4, 0.3)
			.eval(-1.0, 0.0, 0.2)
			.0;
	assert!((f64::from(t[0].evaluate(0.5)) - expected).abs() < 1e-5);
	let fast = aiden_css::TimingFunction::Spring { duration: 0.1, bounce: 0.0 };
	let slow = aiden_css::TimingFunction::Spring { duration: 0.8, bounce: 0.0 };
	assert!(fast.evaluate_in(0.1, 1.0) > 0.95);
	assert!(slow.evaluate_in(0.1, 1.0) < 0.3);
	assert!((fast.evaluate_in(0.2, 0.5) - fast.evaluate_in(0.1, 1.0)).abs() < 1e-6);
}
