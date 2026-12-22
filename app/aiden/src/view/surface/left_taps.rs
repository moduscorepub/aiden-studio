use super::LeftTaps;

/// Whether ← pressed and released at each of `times` (ms) makes ←← on the
/// last press.
fn pair(times: &[f64]) -> bool {
	let mut taps = LeftTaps::default();
	let mut last = false;
	for &t in times {
		last = taps.down(t);
		taps.up();
	}
	last
}

#[test]
fn two_taps_under_half_a_second_apart_make_left_left() {
	assert!(pair(&[0.0, 20.0]), "no floor");
	assert!(pair(&[0.0, 150.0]));
	assert!(pair(&[0.0, 450.0]));
	assert!(!pair(&[0.0, 600.0]));
	// A missed try works again at once: the second ← of the slow pair
	// starts the next.
	assert!(pair(&[0.0, 600.0, 750.0]));
	// The ← after a pair starts a new one.
	assert!(!pair(&[0.0, 100.0, 200.0]));
}

#[test]
fn an_auto_repeat_or_another_key_between_never_makes_left_left() {
	let mut taps = LeftTaps::default();
	assert!(!taps.down(0.0));
	assert!(!taps.down(30.0), "held: an auto-repeat");
	taps.up();
	assert!(!taps.down(100.0), "the repeat started the pair over");
	taps.up();
	taps.other();
	assert!(!taps.down(200.0), "another key between");
}
