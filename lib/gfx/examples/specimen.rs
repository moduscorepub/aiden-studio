//! Headless specimen of every primitive and effect the page's CSS needs,
//! written to `target/gfx-specimen.png` (1200x800 logical px at scale 2).

use aiden_color::{Rgb8, Rgba};
use aiden_gfx::{
	Dash, Filter, GlyphImage, GlyphKey, GlyphSource, Gpu, Gradient, GradientGeometry, ImageData,
	ImageFormat, Layer, LineStyle, Mask, Paint, Radii, Rect, Renderer, Scene, Shadow, Spread, Stop,
	Tile,
};
use aiden_math::{Insets, Mat4, Size, Vec2, Vec4};

/// The specimen draws no text.
struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> Rgba {
	Rgba::from(Rgb8::new(r, g, b)).with_alpha(a)
}

const fn stop(offset: f32, color: Rgba) -> Stop {
	Stop { offset, color }
}

fn linear(start: Vec2, end: Vec2, stops: Vec<Stop>) -> Paint {
	Paint::Gradient(Gradient::new(GradientGeometry::Linear { start, end }, stops))
}

const fn shadow(x: f32, y: f32, blur: f32, spread: f32, color: Rgba, inset: bool) -> Shadow {
	Shadow { offset: Vec2::new(x, y), blur, spread, color, inset }
}

/// A white card with the page's `.sheet` shadow stack.
fn card(scene: &mut Scene, rect: Rect) {
	let radii = Radii::all(12.0);
	// Outer shadows paint bottom-up (CSS lists the topmost first).
	scene.shadow(rect, radii, &shadow(0.0, 40.0, 70.0, -40.0, rgba(30, 42, 90, 0.25), false));
	scene.shadow(rect, radii, &shadow(0.0, 14.0, 34.0, -16.0, rgba(30, 42, 90, 0.32), false));
	scene.shadow(rect, radii, &shadow(0.0, 0.0, 0.0, 1.0, rgba(24, 26, 44, 0.09), false));
	scene.fill(rect, radii, &Paint::Solid(Rgba::WHITE));
	scene.shadow(rect, radii, &shadow(0.0, 1.0, 0.0, 0.0, Rgba::WHITE, true));
	// Title and body bars stand in for text.
	let bar = |scene: &mut Scene, x: f32, y: f32, w: f32, c: Rgba| {
		scene.fill(
			Rect::from_origin_size(rect.origin() + Vec2::new(x, y), Size::new(w, 8.0)),
			Radii::all(4.0),
			&Paint::Solid(c),
		);
	};
	bar(scene, 16.0, 18.0, 110.0, rgba(24, 26, 44, 0.8));
	for i in 0..4 {
		bar(scene, 16.0, 44.0 + i as f32 * 18.0, 168.0 - i as f32 * 22.0, rgba(24, 26, 44, 0.18));
	}
}

fn blob(scene: &mut Scene, cx: f32, cy: f32, r: f32, c: Rgba) {
	scene.fill(Rect::new(cx - r, cy - r, 2.0 * r, 2.0 * r), Radii::all(r), &Paint::Solid(c));
}

/// A soft A8 disc used as an icon mask.
fn disc_mask(size: u32) -> ImageData {
	let mut bytes = Vec::with_capacity((size * size) as usize);
	let c = size as f32 * 0.5;
	for y in 0..size {
		for x in 0..size {
			let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)).sqrt();
			let ring = (1.0 - ((d - c * 0.62).abs() - c * 0.18).clamp(0.0, 1.0)) * 255.0;
			bytes.push(ring as u8);
		}
	}
	ImageData { width: size, height: size, format: ImageFormat::A8, bytes }
}

/// `perspective(d) rotateX(deg)` about `origin`, CSS style.
fn tilt(origin: Vec2, d: f32, deg: f32) -> Mat4 {
	let perspective = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::new(0.0, 0.0, 1.0, -1.0 / d), Vec4::W);
	Mat4::from_translation(origin.extend(0.0))
		* perspective
		* Mat4::from_rotation_x(deg.to_radians())
		* Mat4::from_translation((-origin).extend(0.0))
}

fn build(scene: &mut Scene, icon: aiden_gfx::ImageId) {
	let (w, h) = (1200.0, 800.0);
	// Page background: radial wash plus the 16 px dot grid.
	scene.fill(
		Rect::new(0.0, 0.0, w, h),
		Radii::ZERO,
		&Paint::Gradient(Gradient::new(
			GradientGeometry::Elliptical {
				center: Vec2::new(600.0, 0.0),
				radius: Vec2::new(1000.0, 800.0),
			},
			[stop(0.0, Rgba::from_u32(0xf3f5fc)), stop(1.0, Rgba::from_u32(0xe4e8f4))],
		)),
	);
	let far = 8.0 * std::f32::consts::SQRT_2;
	scene.fill(
		Rect::new(0.0, 0.0, w, h),
		Radii::ZERO,
		&Paint::Gradient(
			Gradient::new(
				GradientGeometry::Elliptical { center: Vec2::splat(8.0), radius: Vec2::splat(far) },
				[
					stop(0.0, rgba(24, 26, 44, 0.16)),
					stop(1.0 / far, rgba(24, 26, 44, 0.16)),
					stop(1.4 / far, Rgba::TRANSPARENT),
				],
			)
			.with_tile(Tile {
				origin:  Vec2::ZERO,
				size:    Size::new(16.0, 16.0),
				repeat:  [true; 2],
				spacing: Vec2::ZERO,
			}),
		),
	);

	// Cards with the sheet shadow stack.
	card(scene, Rect::new(60.0, 60.0, 200.0, 168.0));
	card(scene, Rect::new(300.0, 60.0, 200.0, 168.0));

	// Gradient rim ring around the second card, plus a status spinner.
	scene.ring(
		Rect::new(300.0, 60.0, 200.0, 168.0),
		Radii::all(12.0),
		1.5,
		&linear(Vec2::new(0.0, 0.0), Vec2::new(200.0, 168.0), vec![
			stop(0.0, Rgba::from_u32(0x44cfff)),
			stop(1.0, Rgba::from_u32(0x3b6cff)),
		]),
	);
	scene.border(
		Rect::new(470.0, 76.0, 9.0, 9.0),
		Radii::all(4.5),
		Insets::splat(2.0),
		[
			Rgba::from_u32(0x3b6cff),
			rgba(24, 26, 44, 0.12),
			rgba(24, 26, 44, 0.12),
			rgba(24, 26, 44, 0.12),
		],
		[LineStyle::Solid; 4],
	);
	// Icon: A8 mask painted with a gradient.
	scene.mask(
		Rect::new(316.0, 180.0, 32.0, 32.0),
		icon,
		&linear(Vec2::new(0.0, 0.0), Vec2::new(32.0, 32.0), vec![
			stop(0.0, Rgba::from_u32(0x44cfff)),
			stop(1.0, Rgba::from_u32(0x3b6cff)),
		]),
	);

	// Layer with Blur(4) and a bottom fade mask.
	let mut blurred = Layer::new(Rect::new(560.0, 60.0, 240.0, 168.0));
	blurred.filters = vec![Filter::Blur(4.0)];
	blurred.mask = Some(Mask::Linear {
		start:     Vec2::new(0.0, 0.0),
		end:       Vec2::new(0.0, 168.0),
		stops:     vec![(0.6, 1.0), (1.0, 0.0)],
		repeating: false,
	});
	scene.push_layer(blurred);
	blob(scene, 620.0, 120.0, 40.0, Rgba::from_u32(0xff7a59));
	blob(scene, 690.0, 150.0, 46.0, Rgba::from_u32(0x3b6cff));
	blob(scene, 750.0, 110.0, 32.0, Rgba::from_u32(0x22c55e));
	scene.pop_layer();

	// Colorful content under a frosted glass sheet.
	blob(scene, 900.0, 140.0, 70.0, Rgba::from_u32(0xff5f8a));
	blob(scene, 1010.0, 110.0, 60.0, Rgba::from_u32(0x44cfff));
	blob(scene, 980.0, 220.0, 64.0, Rgba::from_u32(0xffc53d));
	blob(scene, 1100.0, 200.0, 50.0, Rgba::from_u32(0x7c5cff));
	let glass_rect = Rect::new(870.0, 90.0, 260.0, 170.0);
	let glass_radii = Radii::all(16.0);
	scene.shadow(
		glass_rect,
		glass_radii,
		&shadow(0.0, 14.0, 34.0, -12.0, rgba(28, 42, 96, 0.32), false),
	);
	let mut glass = Layer::new(glass_rect);
	glass.backdrop = vec![Filter::Blur(28.0), Filter::Saturate(1.6)];
	glass.backdrop_shape = Some((glass_rect, glass_radii));
	scene.push_layer(glass);
	scene.fill(
		glass_rect,
		glass_radii,
		&linear(Vec2::new(0.0, 0.0), Vec2::new(0.0, 170.0), vec![
			stop(0.0, rgba(255, 255, 255, 0.55)),
			stop(1.0, rgba(255, 255, 255, 0.3)),
		]),
	);
	scene.shadow(
		glass_rect,
		glass_radii,
		&shadow(0.0, 1.0, 0.0, 0.0, rgba(255, 255, 255, 0.9), true),
	);
	scene.shadow(glass_rect, glass_radii, &shadow(0.0, 0.0, 0.0, 1.0, rgba(24, 26, 44, 0.08), true));
	scene.pop_layer();

	// Dashed gradient stroke (a thread) with round caps.
	let pts: Vec<Vec2> = (0..=120)
		.map(|i| {
			let t = i as f32 / 120.0;
			Vec2::new(60.0 + t * 520.0, 420.0 + (t * std::f32::consts::TAU * 1.5).sin() * 60.0)
		})
		.collect();
	scene.stroke(
		&pts,
		3.0,
		&linear(Vec2::new(60.0, 0.0), Vec2::new(580.0, 0.0), vec![
			stop(0.0, Rgba::from_u32(0x44cfff)),
			stop(1.0, Rgba::from_u32(0xff5f8a)),
		]),
		Some(Dash { pattern: vec![10.0, 7.0], offset: 0.0 }),
		true,
	);
	// Solid rail with a sharp join.
	scene.stroke(
		&[
			Vec2::new(60.0, 560.0),
			Vec2::new(260.0, 560.0),
			Vec2::new(320.0, 500.0),
			Vec2::new(580.0, 500.0),
		],
		2.0,
		&Paint::Solid(rgba(59, 108, 255, 0.55)),
		None,
		false,
	);

	// A 3D-tilted card: perspective(1150px) rotateX(20deg).
	let tilted = Rect::new(700.0, 380.0, 300.0, 220.0);
	let mut layer = Layer::new(tilted.outset(120.0));
	layer.transform = tilt(tilted.center(), 1150.0, 20.0);
	scene.push_layer(layer);
	card(scene, tilted);
	scene.pop_layer();

	// Repeating stripes.
	scene.fill(
		Rect::new(60.0, 640.0, 520.0, 100.0),
		Radii {
			tl:       Vec2::new(24.0, 24.0),
			tr:       Vec2::new(60.0, 30.0),
			br:       Vec2::new(12.0, 12.0),
			bl:       Vec2::new(0.0, 0.0),
			exponent: 2.0,
		},
		&Paint::Gradient(
			Gradient::new(GradientGeometry::Linear { start: Vec2::ZERO, end: Vec2::splat(14.0) }, [
				stop(0.0, rgba(59, 108, 255, 0.18)),
				stop(0.5, rgba(59, 108, 255, 0.18)),
				stop(0.5, Rgba::TRANSPARENT),
				stop(1.0, Rgba::TRANSPARENT),
			])
			.with_spread(Spread::RepeatStops),
		),
	);
}

fn main() {
	let gpu = Gpu::new().expect("Metal device");
	let mut renderer = Renderer::new(&gpu);
	let icon = renderer.upload_image(&gpu, &disc_mask(64));
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	build(&mut scene, icon);
	let image = renderer.render_to_image(&gpu, &scene, &mut NoGlyphs, 2400, 1600, 2.0, Rgba::WHITE);
	let path = aiden_checkout::crate_dir!().join("../../target/gfx-specimen.png");
	if let Some(dir) = path.parent() {
		std::fs::create_dir_all(dir).expect("target dir");
	}
	aiden_image::write_png(&path, image.width, image.height, &image.pixels).expect("write png");
	println!("wrote {}", path.display());
}
