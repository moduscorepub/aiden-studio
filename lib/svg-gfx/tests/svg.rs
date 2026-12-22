//! Native SVG compositing, and filter graphs and turbulence compared against
//! Chrome captures at different device scales.
use std::{io::Cursor, sync::Arc};

use aiden_color::{PremulRgba8, Rgba, Rgba8};
use aiden_gfx as gfx;
use aiden_gfx::{
	GlyphImage, GlyphKey, GlyphSource, Gpu, Image, Paint, Radii, Rect, Renderer, Scene,
};
use aiden_svg::{ImageKind, Options, Pixels, RasterImage, Tree};
use aiden_svg_gfx::{Look, Svg, SvgReveal, Tint, TintPaints};

#[path = "../../../tools/oracle/native/svg-bench.rs"]
mod oracle_bench;

const PARITY_SVG: &str = include_str!("../../../tools/oracle/native/fixtures/parity.svg");

struct NoText;
impl GlyphSource for NoText {
	fn rasterize(&mut self, _: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

const CASES: &[(&str, &str)] = &[
	(
		"paths",
		r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="96">
<defs><linearGradient id="g" x2="1" y2="1" gradientTransform="skewX(18)"><stop stop-color="#e24b64"/><stop offset="1" stop-color="#305cf0"/></linearGradient></defs>
<path fill="url(#g)" fill-rule="evenodd" d="M6 12 C24 -8 64 4 70 34 L62 82 Q28 98 8 72 Z M22 26 L50 26 L50 58 L22 58 Z"/>
<path fill="none" stroke="#16336b" stroke-width="4" stroke-linejoin="miter" stroke-linecap="square" stroke-dasharray="9 4" d="M83 83 L89 14 L116 54 Q137 -12 153 26 C120 38 158 79 129 86"/>
</svg>"##,
	),
	(
		"masks",
		r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="96">
<defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="160" height="96"><circle cx="48" cy="45" r="35" fill="white"/><rect x="70" y="12" width="76" height="66" fill="red" opacity=".5"/></mask><clipPath id="c"><rect x="2" y="2" width="108" height="78"/><circle cx="125" cy="43" r="25"/></clipPath><radialGradient id="r" fx=".25" fy=".3" gradientTransform="skewX(12)" spreadMethod="reflect"><stop stop-color="#fff"/><stop offset="1" stop-color="#2877cf"/></radialGradient></defs>
<g opacity=".75" mask="url(#m)" clip-path="url(#c)"><rect x="-20" width="190" height="96" fill="url(#r)"/><circle cx="95" cy="50" r="25" fill="#df7733" opacity=".65"/></g>
</svg>"##,
	),
	(
		"patterns",
		r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="96"><defs><pattern id="p" width="16" height="12" patternUnits="userSpaceOnUse" patternTransform="rotate(12)"><rect width="16" height="12" fill="#f5ead8"/><circle cx="5" cy="5" r="3" fill="#267c89"/></pattern></defs><path d="M7 13 Q80 -9 151 21 L139 86 Q65 72 11 87Z" fill="url(#p)" stroke="#774132" stroke-width="3"/></svg>"##,
	),
	(
		"effects",
		r##"<svg xmlns="http://www.w3.org/2000/svg" width="160" height="96"><defs><filter id="b" x="-.4" y="-.4" width="1.8" height="1.8"><feGaussianBlur stdDeviation="3"/></filter></defs><path fill="#275d81" d="M4 10 H46 V87 H4 Z"/><g transform="translate(69 13) rotate(8)" opacity=".7"><circle cx="28" cy="28" r="23" fill="#d85947" filter="url(#b)"/><path d="M1 58 L55 58 L30 2Z" fill="none" stroke="#275d81" stroke-width="2"/></g></svg>"##,
	),
];

/// The noise idiom (`feTurbulence`, then optionally `feColorMatrix`) on a
/// 48×48 canvas: each case's source and the device scales of its Chrome
/// capture (`fixtures/turbulence/NAME@Sx.png`). Captured with `Google Chrome
/// --headless --disable-gpu --force-device-scale-factor=S
/// --default-background-color=00000000 --window-size=48,48 --screenshot`
/// (Chrome 155): its software raster, as Chrome's GPU raster runs the same
/// Skia shader at half precision on some GPUs.
const NOISE: &[(&str, &str, &[Capture])] = &[
	(
		"fractal noise, stitched over the default region",
		"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><filter \
		 id='n'><feTurbulence type='fractalNoise' baseFrequency='.85' numOctaves='2' \
		 stitchTiles='stitch'/><feColorMatrix values='1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 0 \
		 1'/></filter><rect width='100%' height='100%' filter='url(#n)'/></svg>",
		&[
			(1, include_bytes!("fixtures/turbulence/fractal@1x.png")),
			(2, include_bytes!("fixtures/turbulence/fractal@2x.png")),
		],
	),
	(
		"the canvas grain",
		"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><filter \
		 id='n'><feTurbulence type='fractalNoise' baseFrequency='.85' numOctaves='2' \
		 stitchTiles='stitch'/><feColorMatrix values='0 0 0 0 .1  0 0 0 0 .1  0 0 0 0 .14  .16 0 0 \
		 0 0'/></filter><rect width='100%' height='100%' filter='url(#n)'/></svg>",
		&[(2, include_bytes!("fixtures/turbulence/grain@2x.png"))],
	),
	(
		"turbulence stitched and cropped to an inner region",
		"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><filter id='n' \
		 filterUnits='userSpaceOnUse' x='8' y='8' width='32' height='32'><feTurbulence \
		 baseFrequency='.07' numOctaves='3' seed='3' stitchTiles='stitch'/></filter><rect \
		 width='48' height='48' filter='url(#n)'/></svg>",
		&[(1, include_bytes!("fixtures/turbulence/stitched@1x.png"))],
	),
	(
		"sRGB noise into a linearRGB matrix",
		"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><filter \
		 id='n'><feTurbulence type='fractalNoise' baseFrequency='.3 .15' numOctaves='3' seed='11' \
		 color-interpolation-filters='sRGB'/><feColorMatrix values='1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  \
		 0 0 0 .5 .5'/></filter><rect width='100%' height='100%' filter='url(#n)'/></svg>",
		&[(1, include_bytes!("fixtures/turbulence/srgb-noise@1x.png"))],
	),
	(
		"linearRGB noise into an sRGB saturate",
		"<svg xmlns='http://www.w3.org/2000/svg' width='48' height='48'><filter \
		 id='n'><feTurbulence type='fractalNoise' baseFrequency='.12' numOctaves='4' \
		 seed='5'/><feColorMatrix type='saturate' values='.3' \
		 color-interpolation-filters='sRGB'/></filter><rect width='100%' height='100%' \
		 filter='url(#n)'/></svg>",
		&[(1, include_bytes!("fixtures/turbulence/srgb-matrix@1x.png"))],
	),
];

/// A Chrome capture of a [`NOISE`] case: its device scale and PNG.
type Capture = (u32, &'static [u8]);

#[path = "../../gfx/tests/support/device.rs"]
mod test_gpu;

fn render_svg(source: &str) -> Image {
	render_with_look(source, &Look::default())
}

fn render_with_look(source: &str, look: &Look<'_>) -> Image {
	let tree = Arc::new(Tree::from_str(source, &Options::default()).unwrap());
	let svg = Svg::new(tree);
	let gpu = test_gpu::device().unwrap();
	render_look(&gpu, &mut Renderer::new(&gpu), &svg, look)
}

fn render_look(gpu: &Gpu, renderer: &mut Renderer, svg: &Svg, look: &Look<'_>) -> Image {
	let size = svg.size();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	svg.draw(&mut scene, Rect::new(0.0, 0.0, size.w, size.h), look);
	renderer.render_to_image(
		gpu,
		&scene,
		&mut NoText,
		size.w as u32,
		size.h as u32,
		1.0,
		Rgba::TRANSPARENT,
	)
}

#[cfg_attr(not(target_os = "macos"), test)]
fn transparent_mask_erases_fractional_source_edges() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><defs><mask id="m"><rect width="50" height="50" fill="black"/></mask></defs><rect x="10.5" y="10.5" width="20" height="20" fill="red" mask="url(#m)"/></svg>"#,
	);
	assert!(
		image.pixels.iter().all(|pixel| pixel.a() == 0),
		"transparent masks must erase antialiased source fringes"
	);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn radial_gradient_degeneracy_is_scale_invariant() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="0" cy="0" r=".0001" gradientTransform="translate(50 50) scale(500000)"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient></defs><rect width="100" height="100" fill="url(#g)"/></svg>"#,
	);
	assert_eq!(image.pixel(50, 50).a(), 255);
	assert!(
		image.pixel(50, 50).0[0] > 240,
		"small user units still produce a visible 50px gradient"
	);
	assert!(image.pixel(97, 50).0[2] > 230);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn equal_radial_circles_keep_padded_endpoint_colors() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs><radialGradient id="g" cx=".5" cy=".5" r=".25" fr=".25"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient></defs><rect width="100" height="100" fill="url(#g)"/></svg>"#,
	);
	assert_eq!(image.pixel(50, 50), Rgba8::new(255, 0, 0, 255));
	assert_eq!(image.pixel(95, 50), Rgba8::new(0, 0, 255, 255));
}

#[cfg_attr(not(target_os = "macos"), test)]
fn noise_matches_chrome() {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	for &(name, source, captures) in NOISE {
		let svg = Svg::new(Arc::new(Tree::from_str(source, &Options::default()).unwrap()));
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		svg.draw(&mut scene, Rect::new(0.0, 0.0, 48.0, 48.0), &Look::default());
		for &(scale, png) in captures {
			let px = 48 * scale;
			let ours = renderer.render_to_image(
				&gpu,
				&scene,
				&mut NoText,
				px,
				px,
				scale as f32,
				Rgba::TRANSPARENT,
			);
			let (mean, max) = chrome_delta(&ours, png);
			// No channel is more than rounding off; how many round the other
			// way than Chrome depends on the GPU (NVIDIA: a mean of 0.14).
			assert!(max <= 2 && mean < 0.2, "{name} at {scale}x: mean |Δ| {mean}, max {max}");
		}
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn svg_noise_in_patterns_restarts_at_each_tile() {
	let image = render_svg(
		r#"<svg width="24" height="8">
			<filter id="grain"><feTurbulence type="fractalNoise" baseFrequency=".22 .36"/></filter>
			<pattern id="tile" patternUnits="userSpaceOnUse" width="8" height="8">
				<rect width="8" height="8" filter="url(#grain)"/>
			</pattern>
			<rect width="24" height="8" fill="url(#tile)"/>
		</svg>"#,
	);
	assert!(image.pixels.iter().any(|pixel| pixel.a() > 0));
	assert!(image.pixels.windows(2).any(|pair| pair[0] != pair[1]));
	for y in 0..8 {
		for x in 0..8 {
			assert_eq!(image.pixel(x, y), image.pixel(x + 8, y));
			assert_eq!(image.pixel(x, y), image.pixel(x + 16, y));
		}
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn luminance_to_alpha_uses_straight_rgb_but_masks_keep_opacity() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="16">
			<filter id="luma" color-interpolation-filters="sRGB">
				<feColorMatrix type="luminanceToAlpha"/>
			</filter>
			<mask id="mask">
				<rect x="16" width="16" height="16" fill="red" fill-opacity=".5"/>
			</mask>
			<rect width="16" height="16" fill="red" fill-opacity=".5" filter="url(#luma)"/>
			<rect x="16" width="16" height="16" fill="white" mask="url(#mask)"/>
		</svg>"#,
	);
	assert!(image.pixel(8, 8).a().abs_diff(54) <= 1);
	assert!(image.pixel(24, 8).a().abs_diff(27) <= 1);
}

/// A filter fixture (`fixtures/filters/NAME.svg`) with its Chrome captures
/// at 1× and 2× (`NAME@1x.png`, `NAME@2x.png`; refresh with
/// `bun tools/ref/capture.ts --svg-filters`) and the largest premultiplied
/// channel difference and mean |Δ| allowed at either scale.
struct FilterCase {
	name:     &'static str,
	svg:      &'static str,
	captures: [&'static [u8]; 2],
	max:      u8,
	mean:     f64,
}

macro_rules! filter_case {
	($name:literal, $max:literal, $mean:literal) => {
		FilterCase {
			name:     $name,
			svg:      include_str!(concat!("fixtures/filters/", $name, ".svg")),
			captures: [
				include_bytes!(concat!("fixtures/filters/", $name, "@1x.png")),
				include_bytes!(concat!("fixtures/filters/", $name, "@2x.png")),
			],
			max:      $max,
			mean:     $mean,
		}
	};
}

/// `(mean, max)` |Δ| of premultiplied channels between `ours` and a Chrome
/// PNG capture of the same size.
fn chrome_delta(ours: &Image, png: &[u8]) -> (f64, u8) {
	let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
	let mut chrome = vec![0; reader.output_buffer_size().unwrap()];
	let capture = reader.next_frame(&mut chrome).unwrap();
	let channels = capture.color_type.samples();
	assert!(matches!(capture.color_type, png::ColorType::Rgb | png::ColorType::Rgba));
	assert_eq!((capture.width, capture.height), (ours.width, ours.height));
	let (mut sum, mut max) = (0u64, 0u8);
	for (ours, chrome) in ours
		.pixels
		.iter()
		.zip(chrome[..capture.buffer_size()].chunks_exact(channels))
	{
		let chrome =
			Rgba8::new(chrome[0], chrome[1], chrome[2], chrome.get(3).copied().unwrap_or(255))
				.premultiply()
				.0;
		for (a, b) in ours.premultiply().0.iter().zip(chrome) {
			let d = a.abs_diff(b);
			sum += u64::from(d);
			max = max.max(d);
		}
	}
	(sum as f64 / f64::from(ours.width * ours.height * 4), max)
}

/// Draws each case once and renders the retained scene at 1× and 2× against
/// its Chrome captures.
fn check_filters(cases: &[FilterCase], options: &Options) {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	for case in cases {
		let svg = Svg::new(Arc::new(Tree::from_str(case.svg, options).unwrap()));
		let size = svg.size();
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		svg.draw(&mut scene, Rect::new(0.0, 0.0, size.w, size.h), &Look::default());
		for (scale, png) in (1..).zip(case.captures) {
			let ours = renderer.render_to_image(
				&gpu,
				&scene,
				&mut NoText,
				size.w as u32 * scale,
				size.h as u32 * scale,
				scale as f32,
				Rgba::TRANSPARENT,
			);
			let (mean, max) = chrome_delta(&ours, png);
			assert!(
				max <= case.max && mean <= case.mean,
				"{} at {scale}x: mean |Δ| {mean}, max {max}",
				case.name
			);
		}
	}
}

/// Primitive graphs over a 28×22 canvas. Integral paint and crop edges
/// isolate per-primitive math from path AA; different source channels and
/// fractional alpha also catch straight/premultiplied and source/backdrop
/// mistakes. Budgets are the worst measured over both scales (Apple M-series,
/// Chrome 156 headless shell) plus a small margin for other GPUs' rounding.
/// `fractional-offset`: Chrome snaps `feOffset` to device pixels where we
/// resample, so its 1× edges differ. `embedded-svg-…` at 2×: Chrome draws the
/// nested document at 1× and scales it up.
const FILTER_GRAPHS: &[FilterCase] = &[
	// Measured max/mean: 1× 0/0.00, 2× 0/0.00.
	filter_case!("graph-flood", 2, 0.05),
	// Measured max/mean: 1× 1/0.04, 2× 1/0.04.
	filter_case!("graph-linear-matrix", 3, 0.11),
	// Measured max/mean: 1× 2/0.39, 2× 2/0.39.
	filter_case!("graph-transfer-functions", 4, 0.5),
	// Measured max/mean: 1× 125/3.03, 2× 102/1.29.
	filter_case!("graph-fractional-offset", 138, 3.54),
	// Measured max/mean: 1× 6/0.84, 2× 6/0.79.
	filter_case!("graph-anisotropic-blur", 8, 1.02),
	// Measured max/mean: 1× 4/0.51, 2× 5/0.52.
	filter_case!("graph-anisotropic-shadow", 7, 0.65),
	// Measured max/mean: 1× 1/0.08, 2× 1/0.08.
	filter_case!("graph-linear-blend", 3, 0.15),
	// Measured max/mean: 1× 1/0.07, 2× 1/0.07.
	filter_case!("graph-arithmetic-composite", 3, 0.14),
	// Measured max/mean: 1× 1/0.09, 2× 1/0.09.
	filter_case!("graph-named-merge-and-alpha", 3, 0.15),
	// Measured max/mean: 1× 1/0.07, 2× 1/0.07.
	filter_case!("graph-tile", 3, 0.14),
	// Measured max/mean: 1× 0/0.00, 2× 64/0.83.
	filter_case!("graph-embedded-svg-fitted-before-clipping", 71, 1.01),
	// Measured max/mean: 1× 8/0.37, 2× 8/0.38.
	filter_case!("graph-raster-image", 10, 0.49),
	// Measured max/mean: 1× 2/0.02, 2× 2/0.02.
	filter_case!("graph-retained-nested-filtered-content", 4, 0.08),
];

#[cfg_attr(not(target_os = "macos"), test)]
fn svg_filter_graphs_match_chrome() {
	let mut options = Options::default();
	options.image_href_resolver.resolve_string = Box::new(|href, _| {
		// `fixtures/filters/texture.png`, which Chrome loads beside the document.
		(href == "texture.png").then(|| {
			ImageKind::Raster(Arc::new(RasterImage::from_pixels(Pixels {
				width:  2,
				height: 1,
				data:   vec![PremulRgba8([230, 120, 10, 255]), PremulRgba8([16, 40, 120, 128])],
			})))
		})
	});
	check_filters(FILTER_GRAPHS, &options);
}
#[cfg_attr(not(target_os = "macos"), test)]
fn invalid_filter_reference_disables_the_whole_list() {
	let image = render_svg(
		r##"<svg width="20" height="12">
			<defs>
				<rect id="not-a-filter" width="1" height="1"/>
				<filter id="cycle" href="#cycle"/>
			</defs>
			<rect x="0" width="5" height="12" fill="red" filter="opacity(.1) url(#missing)"/>
			<rect x="5" width="5" height="12" fill="red" filter="url(#not-a-filter) opacity(.1)"/>
			<rect x="10" width="5" height="12" fill="red" filter="opacity(.1) url(#cycle)"/>
			<rect x="15" width="5" height="12" fill="red" filter="opacity(.5) opacity(.5)"/>
		</svg>"##,
	);
	for x in [2, 7] {
		assert_eq!(image.pixel(x, 6), Rgba8::new(255, 0, 0, 255));
	}
	// An `href` cycle ends the template chain; the filter stays valid, and
	// one without primitives draws nothing.
	assert_eq!(image.pixel(12, 6).a(), 0, "an empty filter behind a cycle");
	assert!(image.pixel(17, 6).a().abs_diff(64) <= 1, "a valid list still runs in order");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn parent_filter_reads_retained_child_input_outside_the_viewport() {
	let image = render_svg(
		r#"<svg width="40" height="40">
			<filter id="child" filterUnits="userSpaceOnUse" x="-8" y="8" width="8" height="16">
				<feFlood flood-color="red" x="-7" y="10" width="6" height="12"/>
			</filter>
			<filter id="parent" filterUnits="userSpaceOnUse" x="-20" y="0" width="40" height="32">
				<feOffset dx="12"/>
			</filter>
			<g filter="url(#parent)"><rect x="-7" y="10" width="6" height="12" filter="url(#child)"/></g>
		</svg>"#,
	);
	assert_eq!(image.pixel(6, 16), Rgba8::new(255, 0, 0, 255));
	assert_eq!(image.pixel(4, 16).a(), 0);
	assert_eq!(image.pixel(11, 16).a(), 0);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn a_large_filter_region_keeps_a_small_visible_output_at_device_scale() {
	let image = render_svg(
		r#"<svg width="28" height="22">
			<filter id="huge" filterUnits="userSpaceOnUse" x="-10000" y="-10000" width="100000" height="100000">
				<feFlood x="4" y="5" width="8" height="9" flood-color="red"/>
			</filter>
			<rect width="28" height="22" filter="url(#huge)"/>
		</svg>"#,
	);
	assert_eq!(image.pixel(4, 5), Rgba8::new(255, 0, 0, 255));
	assert_eq!(image.pixel(3, 5).a(), 0);
	assert_eq!(image.pixel(12, 12).a(), 0);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn retained_graph_bindings_resolve_each_recordings_current_color() {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let source = r#"<svg width="24" height="18">
		<filter id="f"><feFlood flood-color="currentColor"/><feComposite in2="SourceAlpha" operator="in"/></filter>
		<rect x="2" y="2" width="20" height="14" filter="url(#f)"/>
	</svg>"#;
	let tree = Arc::new(Tree::from_str(source, &Options::default()).unwrap());
	let svg = Svg::new(tree);
	let draw = |current| {
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		svg.draw(&mut scene, Rect::new(0.0, 0.0, 24.0, 18.0), &Look { current, ..Look::default() });
		scene
	};
	let red = draw(Rgba::new(1.0, 0.0, 0.0, 1.0));
	let blue = draw(Rgba::new(0.0, 0.0, 1.0, 1.0));
	for (scene, expected) in [(blue, Rgba8::new(0, 0, 255, 255)), (red, Rgba8::new(255, 0, 0, 255))]
	{
		let image =
			renderer.render_to_image(&gpu, &scene, &mut NoText, 24, 18, 1.0, Rgba::TRANSPARENT);
		assert_eq!(image.pixel(10, 9), expected);
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn svg_filters_crop_the_output_and_blends_use_sibling_pixels() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50">
		<defs>
			<filter id="blur" filterUnits="userSpaceOnUse" x="30" y="12" width="12" height="12"
			    color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="3"/></filter>
			<filter id="saturate" color-interpolation-filters="sRGB">
				<feColorMatrix type="saturate" values="0"/>
			</filter>
		</defs>
		<g style="isolation:isolate">
			<rect width="24" height="13" fill="yellow"/>
			<rect x="2" y="2" width="10" height="10" fill="cyan" style="mix-blend-mode: multiply"/>
		</g>
		<rect y="13" width="24" height="31" fill="yellow"/>
		<rect x="2" y="14" width="10" height="10" fill="blue" style="mix-blend-mode: screen"/>
		<rect x="2" y="26" width="10" height="10" fill="red" filter="url(#saturate)"/>
		<rect x="32" y="14" width="8" height="8" fill="red" filter="url(#blur)"/>
		</svg>"#,
	);
	assert_eq!(image.pixel(7, 7).0, [0, 255, 0, 255]);
	assert_eq!(image.pixel(7, 19).0, [255, 255, 255, 255]);
	let [r, g, b, a] = image.pixel(7, 31).0;
	assert_eq!([g, b, a], [r, r, 255]);
	assert!(r.abs_diff(54) <= 1);
	assert_eq!(image.pixel(29, 18).a(), 0, "blur cannot bleed past the filter region");
	assert!(image.pixel(30, 18).a() > 0, "blur reaches the crop from the source");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn svg_blends_do_not_read_the_scene_backdrop() {
	let gpu = test_gpu::device().unwrap();
	let mut renderer = Renderer::new(&gpu);
	let rect = Rect::new(0.0, 0.0, 24.0, 24.0);
	let background = Paint::Solid(Rgba::new(1.0, 0.0, 1.0, 1.0));
	let tints =
		[Paint::Solid(Rgba::new(1.0, 1.0, 0.0, 1.0)), Paint::Solid(Rgba::new(0.0, 1.0, 1.0, 1.0))];
	let cases = [
		(
			"screen",
			"blue",
			[255, 255, 128, 255],
			&[(false, [128, 0, 255, 255]), (true, [128, 128, 255, 255])][..],
		),
		("multiply", "cyan", [128, 255, 0, 255], &[(false, [128, 128, 255, 255])][..]),
	];
	for (mode, fill, overlap, passes) in cases {
		let source = format!(
			r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
				<rect width="10" height="24" fill="yellow"/>
				<g transform="translate(5 2)">
					<rect width="12" height="7" fill="{fill}" fill-opacity=".5" style="mix-blend-mode:{mode}"/>
				</g>
				<rect x="20" y="2" width="3" height="4" fill="white"/>
			</svg>"#,
		);
		let svg = Svg::new(Arc::new(Tree::from_str(&source, &Options::default()).unwrap()));
		for &(revealed, uncovered) in passes {
			let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
			scene.fill(rect, Radii::ZERO, &background);
			if revealed {
				let tint = Tint { paints: TintPaints::PerShape(&tints), strokes_only: false };
				let look = Look { tint: Some(tint), ..Look::default() };
				svg.draw_revealed(&mut scene, rect, &look, SvgReveal { drawn: 2, progress: 0.0 });
			} else {
				svg.draw(&mut scene, rect, &Look::default());
			}
			let image =
				renderer.render_to_image(&gpu, &scene, &mut NoText, 24, 24, 1.0, Rgba::TRANSPARENT);
			let pixel = |x, y, expected: [u8; 4]| {
				let actual = image.pixel(x, y).0;
				assert!(
					actual
						.into_iter()
						.zip(expected)
						.all(|(a, b)| a.abs_diff(b) <= 1),
					"{mode} ({x}, {y}), revealed {revealed}: {actual:?} != {expected:?}",
				);
			};
			// Yellow is the backdrop in the overlap; magenta shows only through
			// the source's remaining transparency where the SVG backdrop is empty.
			pixel(7, 5, overlap);
			pixel(13, 5, uncovered);
			pixel(19, 10, [255, 0, 255, 255]);
			pixel(
				21,
				4,
				if revealed {
					[255, 0, 255, 255]
				} else {
					[255, 255, 255, 255]
				},
			);
		}
	}
}

#[cfg_attr(not(target_os = "macos"), test)]
fn retained_svg_replays_at_new_resolution_without_rebuilding() {
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let bounds = Rect::new(0.0, 0.0, 160.0, 96.0);
	for &(name, source) in CASES {
		let tree = Arc::new(Tree::from_str(source, &Options::default()).unwrap());
		let svg = Svg::new(Arc::clone(&tree));
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		svg.draw(&mut scene, bounds, &Look::default());
		// Keep the higher zoom for the tight comparison of resampled tiles.
		let enlarged = if name == "patterns" { 16 } else { 4 };
		for zoom in [1u32, enlarged] {
			let (w, h) = (160 * zoom, 96 * zoom);
			let actual =
				renderer.render_to_image(&gpu, &scene, &mut NoText, w, h, zoom as f32, Rgba::WHITE);
			// The same tree drawn for the first time at this zoom.
			let mut fresh = Scene::new(aiden_color::Rgba8::TRANSPARENT);
			Svg::new(Arc::clone(&tree)).draw(&mut fresh, bounds, &Look::default());
			let expected =
				renderer.render_to_image(&gpu, &fresh, &mut NoText, w, h, zoom as f32, Rgba::WHITE);
			assert!(actual == expected, "{name} {zoom}x replay differs from a fresh build");
			let replay =
				renderer.render_to_image(&gpu, &scene, &mut NoText, w, h, zoom as f32, Rgba::WHITE);
			assert_eq!(actual, replay, "cached scene changed on replay");
		}
	}
}

/// Neighborhood filters (morphology, convolution, lighting) over a 22×18
/// canvas whose region edges are sampled by the kernels. Budgets as for
/// [`FILTER_GRAPHS`]; lighting differs most at 2×, where Chrome evaluates the
/// surface normals per device pixel. No case sets `kernelUnitLength`, which
/// Chrome ignores.
const SPATIAL_FILTERS: &[FilterCase] = &[
	// Measured max/mean: 1× 1/0.05, 2× 1/0.05; lavapipe 1× 1/0.14, 2× 1/0.14,
	// from blends landing exactly between two 8-bit values.
	filter_case!("spatial-dilate", 3, 0.17),
	// Measured max/mean: 1× 1/0.03, 2× 1/0.03.
	filter_case!("spatial-erode", 3, 0.08),
	// Measured max/mean: 1× 10/1.75, 2× 10/1.70.
	filter_case!("spatial-convolve-none", 12, 2.07),
	// Measured max/mean: 1× 2/0.69, 2× 2/0.71.
	filter_case!("spatial-convolve-duplicate", 4, 0.87),
	// Measured max/mean: 1× 1/0.05, 2× 1/0.05; lavapipe 1× 1/0.12, 2× 1/0.12.
	filter_case!("spatial-convolve-wrap", 3, 0.16),
	// Measured max/mean: 1× 1/0.09, 2× 1/0.07.
	filter_case!("spatial-convolve-mirror", 3, 0.16),
	// Measured max/mean: 1× 1/0.04, 2× 55/0.87.
	filter_case!("spatial-distant-diffuse", 61, 1.06),
	// Measured max/mean: 1× 8/1.11, 2× 53/3.16.
	filter_case!("spatial-point-diffuse", 59, 3.69),
	// Measured max/mean: 1× 87/2.57, 2× 67/4.99.
	filter_case!("spatial-spot-diffuse", 96, 5.79),
	// Measured max/mean: 1× 1/0.25, 2× 80/2.35.
	filter_case!("spatial-distant-specular", 88, 2.76),
	// Measured max/mean: 1× 4/0.83, 2× 53/2.13.
	filter_case!("spatial-point-specular", 59, 2.51),
	// Measured max/mean: 1× 79/2.35, 2× 76/4.53.
	filter_case!("spatial-spot-specular", 87, 5.26),
];

#[cfg_attr(not(target_os = "macos"), test)]
fn spatial_filters_match_chrome_at_their_edges_and_interior() {
	check_filters(SPATIAL_FILTERS, &Options::default());
}
#[cfg_attr(not(target_os = "macos"), test)]
fn current_color_uses_the_host_color_and_preserves_fill_opacity() {
	let image = render_with_look(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="12"><rect width="20" height="12" fill="currentColor" fill-opacity="0.5"/></svg>"#,
		&Look { current: Rgba::new(0.0, 1.0, 0.0, 1.0), ..Look::default() },
	);
	let [r, g, b, a] = image.pixel(10, 6).0;
	assert_eq!([r, g, b], [0, 255, 0]);
	assert!(a.abs_diff(128) <= 1);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn stroke_width_override_expands_coverage_in_an_isolated_group() {
	let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="16"><g opacity=".8"><rect x="5" y="7" width="10" height="2" fill="red" stroke="black" stroke-width="1"/></g></svg>"#;
	let svg = Svg::new(Arc::new(Tree::from_str(source, &Options::default()).unwrap()));
	let gpu = test_gpu::device().unwrap();
	let mut renderer = Renderer::new(&gpu);
	let authored = render_look(&gpu, &mut renderer, &svg, &Look::default());
	let look = Look { stroke_width: Some(8.0), ..Look::default() };
	let overridden = render_look(&gpu, &mut renderer, &svg, &look);
	assert_eq!(authored.pixel(10, 4).a(), 0);
	assert_eq!(overridden.pixel(10, 4), Rgba8::new(0, 0, 0, 204));
	assert_eq!(overridden.pixel(10, 2).a(), 0);
	assert_eq!(render_look(&gpu, &mut renderer, &svg, &Look::default()), authored);
}

#[cfg_attr(not(target_os = "macos"), test)]
fn static_svg_oracle_matches_chrome() {
	// `tools/oracle/native/references/chrome/parity.png` is the 96×48 fixture
	// at 2× (compare.py's ORACLE_DPR). The budget is compare.py's `parity`
	// one: flat, pixel-aligned art, so every channel within 1 of Chrome.
	let tree = Tree::from_str(PARITY_SVG, &Options::default()).unwrap();
	let svg = Svg::new(Arc::new(tree));
	let size = svg.size();
	let gpu = test_gpu::device().expect("GPU");
	let mut renderer = Renderer::new(&gpu);
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	svg.draw(&mut scene, Rect::new(0.0, 0.0, size.w, size.h), &Look::default());
	let ours = renderer.render_to_image(
		&gpu,
		&scene,
		&mut NoText,
		size.w as u32 * 2,
		size.h as u32 * 2,
		2.0,
		Rgba::WHITE,
	);
	let (mean, max) = chrome_delta(
		&ours,
		include_bytes!("../../../tools/oracle/native/references/chrome/parity.png"),
	);
	assert!(max <= 1, "parity: mean |Δ| {mean}, max {max}");
}

#[cfg_attr(not(target_os = "macos"), test)]
fn default_look_matches_untinted_svg_pixels() {
	let image = render_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="12"><path fill="red" d="M0 0H10V12H0Z"/><path fill="blue" d="M10 0H20V12H10Z"/></svg>"#,
	);
	let (red, blue) = (Rgba8::new(255, 0, 0, 255), Rgba8::new(0, 0, 255, 255));
	for (i, pixel) in image.pixels.iter().enumerate() {
		assert_eq!(*pixel, if i % 20 < 10 { red } else { blue }, "pixel {i}");
	}
}

test_gpu::batch!(shared_device_regressions:
	transparent_mask_erases_fractional_source_edges,
	radial_gradient_degeneracy_is_scale_invariant,
	equal_radial_circles_keep_padded_endpoint_colors,
	noise_matches_chrome,
	svg_noise_in_patterns_restarts_at_each_tile,
	luminance_to_alpha_uses_straight_rgb_but_masks_keep_opacity,
	svg_filter_graphs_match_chrome,
	invalid_filter_reference_disables_the_whole_list,
	parent_filter_reads_retained_child_input_outside_the_viewport,
	a_large_filter_region_keeps_a_small_visible_output_at_device_scale,
	retained_graph_bindings_resolve_each_recordings_current_color,
	svg_filters_crop_the_output_and_blends_use_sibling_pixels,
	svg_blends_do_not_read_the_scene_backdrop,
	retained_svg_replays_at_new_resolution_without_rebuilding,
	spatial_filters_match_chrome_at_their_edges_and_interior,
	current_color_uses_the_host_color_and_preserves_fill_opacity,
	stroke_width_override_expands_coverage_in_an_isolated_group,
	static_svg_oracle_matches_chrome,
	default_look_matches_untinted_svg_pixels
);
