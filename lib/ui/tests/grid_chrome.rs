//! Grid layout against Chrome: implicit tracks sized by `grid-auto-rows` /
//! `-columns`, auto-placement under every `grid-auto-flow` and
//! `repeat(auto-fill | auto-fit, …)` templates, from
//! `fixtures/chrome/grid-auto.cases.txt` (`grid-auto-tracks.html`,
//! `grid-auto-flow.html`, `grid-auto-repeat.html`).

use crate::chrome_cases;

#[test]
fn grid_auto_tracks_flow_and_repeat_lay_out_as_in_chrome() {
	chrome_cases::assert_cases(include_str!("fixtures/chrome/grid-auto.cases.txt"), 151);
}
