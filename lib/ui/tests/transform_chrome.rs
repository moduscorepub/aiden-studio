//! Rounded boxes against Chromium's render of the same CSS at 1× (Electron
//! offscreen, sRGB), the expectations below. A rotated element with no
//! effect of its own draws through its transform, antialiased along the
//! rotated geometry, not as a raster resampled at an angle (which blurs
//! every edge by up to a pixel): the benchmark spinner, a 20×20 ring with a
//! 2 px border, ink on top and line color elsewhere. And a background under
//! an opaque border stops short of the box's antialiased edge, which the
//! border alone covers. And text moved by a translation keeps its baselines
//! on whole pixels, as Chromium snaps them.

use std::fmt::Write as _;

use aiden_color::Rgba;
use aiden_ui::{Document, Tag, gfx};

/// The ring, placed at whole pixels.
const RING: &str = "position:absolute;top:10px;width:20px;height:20px;box-sizing:border-box;\
                    border:2px solid #eaeaea;border-top-color:#171717;border-radius:50%";

/// Most pixels a ring may differ from Chromium's by more than [`CLOSE`]:
/// where Chromium's per-side clips meet the ring (it quantizes the inner
/// edge there). A resampled raster differs at 21 to 26.
const MOST_APART: usize = 4;
/// A channel difference no one sees at a glance.
const CLOSE: u8 = 24;

/// Chromium's gray, row by row, of the ring upright, turned 72° and 135°.
const UPRIGHT: [&str; 20] = [
	"ffffffffffffa8623117173162a8ffffffffffff",
	"ffffffffb331171717171717171731b3ffffffff",
	"ffffff8617174ba1ddfbfbdda14b171786ffffff",
	"fffff48117a1ffffffffffffffffa11781f4ffff",
	"fff8eaeadcffffffffffffffffffffdceaeaf8ff",
	"ffeceaf6fffffffffffffffffffffffff6eaecff",
	"f7eaefffffffffffffffffffffffffffffefeaf7",
	"f1eaf6fffffffffffffffffffffffffffff6eaf1",
	"eceafcfffffffffffffffffffffffffffffceaec",
	"eaeaffffffffffffffffffffffffffffffffeaea",
	"eaeaffffffffffffffffffffffffffffffffeaea",
	"eceafcfffffffffffffffffffffffffffffceaec",
	"f1eaf6fffffffffffffffffffffffffffff6eaf1",
	"f7eaefffffffffffffffffffffffffffffefeaf7",
	"ffeceaf6fffffffffffffffffffffffff6eaecff",
	"fff8eaeaf9fffffffffffffffffffff9eaeaf8ff",
	"fffff4eaeaf6fffffffffffffffff6eaeaf4ffff",
	"fffffff4eaeaeff6fcfffffcf6efeaeaf4ffffff",
	"fffffffff8eceaeaeaeaeaeaeaeaecf8ffffffff",
	"fffffffffffff7f1eceaeaecf1f7ffffffffffff",
];

/// See [`UPRIGHT`].
const AT_72: [&str; 20] = [
	"fffffffffffffdf5eceaeaecf1f7ffffffffffff",
	"fffffffff9eceaeaeaeaeaeaeaea8fa8ffffffff",
	"fffffff3eaeaeffafafffffaf5ef171779ffffff",
	"fffff3eaeaf5ffffffffffffffff8b171779ffff",
	"fff7eaeafaffffffffffffffffffffc51717beff",
	"ffeceaf5ffffffffffffffffffffffff8b1731ff",
	"f7eaefffffffffffffffffffffffffffff5117e9",
	"f1eaf5ffffffffffffffffffffffffffffc51789",
	"eceafaffffffffffffffffffffffffffffc51731",
	"eaeaffffffffffffffffffffffffffffffff1717",
	"eaeaffffffffffffffffffffffffffffffff1717",
	"eceafaffffffffffffffffffffffffffffc51731",
	"f5eafaffffffffffffffffffffffffffff8b1762",
	"fdeaefffffffffffffffffffffffffffff8617a8",
	"ffeceaf5fffffffffffffffffffffffff5ea8fff",
	"fff9eaeafafffffffffffffffffffffaeaeaf7ff",
	"fffff3eaeaf5fffffffffffffffff5eaeaf3ffff",
	"fffffff3eaeaeff5fafffffafaefeaeaf3ffffff",
	"fffffffff7eceaeaeaeaeaeaeaeaecf9ffffffff",
	"fffffffffffff7f1eceaeaecf5fdffffffffffff",
];

/// See [`UPRIGHT`].
const AT_135: [&str; 20] = [
	"fffffffffffff7f1eceaeaecf1f7ffffffffffff",
	"fffffffffbeceaeaeaeaeaeaeaeaecfbffffffff",
	"fffffff9eaeaeffafafffffaf5eaeaeaf9ffffff",
	"fffff9eaeaf5fffffffffffffffff5eaeaf9ffff",
	"fffbeaeafafffffffffffffffffffffaeaeafbff",
	"ffeceaf5fffffffffffffffffffffffff5eaecff",
	"f7eaeaffffffffffffffffffffffffffffefeaf7",
	"f1eaf5fffffffffffffffffffffffffffffaeaf1",
	"eceafafffffffffffffffffffffffffffffaeaec",
	"eaeaffffffffffffffffffffffffffffffffeaea",
	"eaeaffffffffffffffffffffffffffffffff1717",
	"eceafaffffffffffffffffffffffffffffc51731",
	"f1eafaffffffffffffffffffffffffffff8b1762",
	"f7eaefffffffffffffffffffffffffffff1717a8",
	"ffeceaf5ffffffffffffffffffffffff8b1731ff",
	"fffbeaeafaffffffffffffffffffffc51717d4ff",
	"fffff9eaeaf5ffffffffffffffff8b1717bdffff",
	"fffffff9eaeaeaf5faffffc5c5511717bdffffff",
	"fffffffffbeceaeaeaea1717171731d4ffffffff",
	"fffffffffffff7f1ecea173162a8ffffffffffff",
];

/// Renders `rings` (left px, angle) as static rotations and, at `left`
/// 100, the ring turned by `@keyframes` (one turn per 800 ms) 1100 ms in,
/// 135°, on white.
fn render() -> Option<gfx::Image> {
	let gpu = gfx::Gpu::new().ok()?;
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let mut css = format!(
		"body{{margin:0}}@keyframes \
		 spin{{to{{transform:rotate(360deg)}}}}.spin{{{RING};left:100px;animation:spin 800ms linear \
		 infinite}}"
	);
	let rings = [(10, 0.0), (40, 72.0), (70, 135.0)];
	for (i, (left, angle)) in rings.iter().enumerate() {
		write!(css, ".r{i}{{{RING};left:{left}px;transform:rotate({angle}deg)}}").expect("a String");
	}
	assert!(doc.add_sheet("rings.css", &css).is_empty());
	doc.set_viewport(130.0, 40.0, 1.0);
	let body = doc.body();
	for class in ["r0", "r1", "r2", "spin"] {
		let node = doc.create(Tag::Div);
		doc.add_class(node, class);
		doc.append(body, node);
	}
	for t in (0..=1100).step_by(100) {
		doc.update(f64::from(t));
		doc.scene(&gpu, &mut renderer);
	}
	let scene = doc.scene(&gpu, &mut renderer).clone();
	Some(renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 130, 40, 1.0, Rgba::WHITE))
}

/// The pixels of the ring at `left` farther than [`CLOSE`] from Chromium's
/// gray `expected`, as `(x, y, difference)`.
fn apart(image: &gfx::Image, left: u32, expected: &[&str; 20]) -> Vec<(u32, u32, u8)> {
	let mut apart = Vec::new();
	for (y, row) in (0..).zip(expected) {
		for x in 0..20 {
			let at = x as usize * 2;
			let gray = u8::from_str_radix(&row[at..at + 2], 16).expect("hex");
			let [r, g, b, _] = image.pixel(left + x, 10 + y).0;
			let difference = [r, g, b]
				.into_iter()
				.map(|c| c.abs_diff(gray))
				.max()
				.unwrap_or(0);
			if difference > CLOSE {
				apart.push((x, y, difference));
			}
		}
	}
	apart
}

#[test]
fn a_rotated_ring_draws_as_crisp_as_chromium() {
	let Some(image) = render() else {
		return;
	};
	for (what, left, expected) in [
		("upright", 10, &UPRIGHT),
		("72°", 40, &AT_72),
		("135°", 70, &AT_135),
		("turned by @keyframes", 100, &AT_135),
	] {
		let apart = apart(&image, left, expected);
		assert!(
			apart.len() <= MOST_APART,
			"{what}: {} pixels apart from Chromium: {apart:?}",
			apart.len()
		);
	}
}

/// Red of Chromium's 16×16 `border-radius: 50%` with `border: 2px solid
/// #29a383` over a background of the same green.
const DONE: [&str; 16] = [
	"ffffffffd9804729294780d9ffffffff",
	"ffffff8c29292929292929298cffffff",
	"ffff702929292929292929292970ffff",
	"ff8c2929292929292929292929298cff",
	"d92929292929292929292929292929d9",
	"80292929292929292929292929292980",
	"47292929292929292929292929292947",
	"29292929292929292929292929292929",
	"29292929292929292929292929292929",
	"47292929292929292929292929292947",
	"80292929292929292929292929292980",
	"d92929292929292929292929292929d9",
	"ff8c2929292929292929292929298cff",
	"ffff702929292929292929292970ffff",
	"ffffff8c29292929292929298cffffff",
	"ffffffffd9804729294780d9ffffffff",
];

#[test]
fn a_background_under_an_opaque_rounded_border_leaves_its_edge_to_the_border() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let css = "body{margin:0}.done{position:absolute;left:2px;top:2px;width:16px;height:16px;\
	           box-sizing:border-box;border:2px solid #29a383;background:#29a383;border-radius:50%}";
	assert!(doc.add_sheet("done.css", css).is_empty());
	doc.set_viewport(20.0, 20.0, 1.0);
	let body = doc.body();
	let node = doc.create(Tag::Div);
	doc.add_class(node, "done");
	doc.append(body, node);
	doc.update(0.0);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 20, 20, 1.0, Rgba::WHITE);
	let mut worst = (0, 0, 0);
	for (y, row) in (0..).zip(DONE) {
		for x in 0..16 {
			let at = x as usize * 2;
			let red = u8::from_str_radix(&row[at..at + 2], 16).expect("hex");
			let difference = image.pixel(2 + x, 2 + y).0[0].abs_diff(red);
			if difference > worst.2 {
				worst = (x, y, difference);
			}
		}
	}
	// Covered by the background and the border both, the edge comes out up
	// to 64 darker.
	assert!(worst.2 <= 16, "red {} apart from Chromium at {:?}", worst.2, (worst.0, worst.1));
}

#[test]
fn text_moved_by_a_fractional_translation_keeps_its_baseline_on_whole_pixels() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	// Halfway through `enter`, the row is 4.09 px down; `still` sits 4 px
	// down at the same opacity. The background makes each a raster.
	let css = "body{margin:0}.row{position:absolute;top:4px;width:56px;height:20px;font-size:14px;\
	           line-height:20px;background:#eee;color:#000}.enter{left:0;animation:enter 1000ms \
	           linear}.still{left:60px;opacity:.5;transform:translateY(4px)}@keyframes \
	           enter{from{opacity:.5;transform:translateY(8.18px)}to{opacity:.5;transform:\
	           translateY(0)}}";
	assert!(doc.add_sheet("rows.css", css).is_empty());
	doc.set_viewport(120.0, 40.0, 1.0);
	let body = doc.body();
	for class in ["enter", "still"] {
		let row = doc.create(Tag::Div);
		doc.add_class(row, "row");
		doc.add_class(row, class);
		let text = doc.create_text("Hey");
		doc.append(row, text);
		doc.append(body, row);
	}
	for t in (0..=500).step_by(100) {
		doc.update(f64::from(t));
		doc.scene(&gpu, &mut renderer);
	}
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 120, 40, 1.0, Rgba::WHITE);
	// The rows inside both backgrounds: the text and nothing of an edge.
	for y in 10..26 {
		for x in 0..56 {
			let (moving, still) = (image.pixel(x, y).0, image.pixel(60 + x, y).0);
			let apart = moving
				.iter()
				.zip(still)
				.map(|(a, b)| a.abs_diff(b))
				.max()
				.unwrap_or(0);
			assert!(apart <= 2, "({x}, {y}): {moving:?} moving against {still:?} still");
		}
	}
}
