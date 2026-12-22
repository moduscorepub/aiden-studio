//! CSS functions registered with their paint halves: a filter function
//! converts to its gfx filter, and a paint source runs for exactly the boxes
//! whose `background-image` uses it, inside the image's tile. Functions,
//! gfx filter kinds and layer shapes registered after documents exist.
//!
//! Registrations are process-wide and append-only, so each test registers
//! names of its own.

use std::sync::{
	LazyLock,
	atomic::{AtomicUsize, Ordering},
};

use parking_lot::Mutex;
use aiden_color::{Rgba, Rgba8};
use aiden_ui::{
	ComputedStyle, Document, FilterCx, FilterFnDesc, LayerShape, NodeId, PaintCx, Tag,
	css::{Invalidation, PResult, Parser, Property, PropertyDesc, Syntax, Value, grammar},
	gfx, register_filter_fn, register_image_fn, register_layer_shape, register_paint_source,
};

/// `test-fade(<number>)`.
fn fade(input: &mut Parser<'_>) -> PResult<Vec<Value>> {
	Ok(vec![Value::Number(grammar::number(input)?)])
}

/// `test-fade(n)` as `opacity(n)`.
fn fade_filter(_: &mut FilterCx<'_>, args: &[Value], out: &mut Vec<gfx::Filter>) {
	if let [Value::Number(n)] = args {
		out.push(gfx::Filter::Opacity(*n));
	}
}

/// Paint source calls so far.
static CALLS: AtomicUsize = AtomicUsize::new(0);
/// The tile and arguments (as CSS) of the last call.
static LAST: Mutex<Option<(gfx::Rect, Vec<String>)>> = Mutex::new(None);

/// Fills its tile red.
fn red(cx: &mut PaintCx<'_>, args: &[Value]) {
	CALLS.fetch_add(1, Ordering::Relaxed);
	*LAST.lock() = Some((cx.content.raw(), args.iter().map(ToString::to_string).collect()));
	cx.scene.fill(
		cx.content.raw(),
		gfx::Radii::ZERO,
		&gfx::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)),
	);
}

fn element(doc: &mut Document, class: &str) -> NodeId {
	let node = doc.create(Tag::Div);
	doc.add_class(node, class);
	let body = doc.body();
	doc.append(body, node);
	node
}

/// `doc` rendered at `width` × `height`.
fn render(
	doc: &mut Document,
	gpu: &gfx::Gpu,
	renderer: &mut gfx::Renderer,
	width: u32,
	height: u32,
) -> gfx::Image {
	doc.set_viewport(width as f32, height as f32, 1.0);
	doc.update(0.0);
	let scene = doc.scene(gpu, renderer).clone();
	renderer.render_to_image(gpu, &scene, &mut doc.fonts, width, height, 1.0, Rgba::WHITE)
}

/// No arguments.
#[expect(
	clippy::unnecessary_wraps,
	reason = "passed as a registered parse function, whose signature returns a result"
)]
const fn no_args(_: &mut Parser<'_>) -> PResult<Vec<Value>> {
	Ok(Vec::new())
}

/// Inverts premultiplied colors.
const INVERT: &str = "
fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	let c = textureLoad(src, q, 0);
	return vec4f(vec3f(c.a) - c.rgb, c.a);
}
";

/// A gfx filter kind registered on first use, after the test's renderer
/// drew.
static LATE_INVERT: LazyLock<gfx::FilterKind> = LazyLock::new(|| {
	gfx::register_filter(gfx::FilterDesc {
		label:   "ui test late invert",
		wgsl:    INVERT.into(),
		margin:  |_| 0.0,
		passes:  1,
		spatial: None,
	})
});

#[test]
fn functions_and_kinds_registered_after_a_document_exists_paint_in_later_sheets() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"early.css",
		"body{margin:0} div{position:absolute;top:0;width:20px;height:20px;background:blue}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	element(&mut doc, "inverted");
	element(&mut doc, "painted");
	element(&mut doc, "imaged");
	let before = render(&mut doc, &gpu, &mut renderer, 80, 20);
	assert_eq!(before.pixel(10, 10), Rgba8([0, 0, 255, 255]));

	register_filter_fn(FilterFnDesc {
		name:     "test-late-invert",
		parse:    no_args,
		identity: None,
		to_gfx:   |_, _, out| {
			out.push(gfx::Filter::Custom {
				kind:   *LATE_INVERT,
				params: Vec::new().into(),
				aux:    None,
				shape:  None,
			});
		},
		active:   None,
		spatial:  false,
		reach:    None,
		escapes:  false,
	});
	register_paint_source("test-late-red", |cx, _| {
		cx.scene.fill(
			cx.content.raw(),
			gfx::Radii::ZERO,
			&gfx::Paint::Solid(Rgba::new(1.0, 0.0, 0.0, 1.0)),
		);
	});
	register_image_fn("test-late-green", no_args, |_, _, _| {
		Some(gfx::Paint::Solid(Rgba::new(0.0, 1.0, 0.0, 1.0)))
	});
	let errors = doc.add_sheet(
		"late.css",
		".inverted{left:0;filter:test-late-invert()}
		 .painted{left:30px;background-image:paint(test-late-red)}
		 .imaged{left:60px;background-image:test-late-green()}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	let after = render(&mut doc, &gpu, &mut renderer, 80, 20);
	assert_eq!(after.pixel(10, 10), Rgba8([255, 255, 0, 255]), "inverted blue");
	assert_eq!(after.pixel(40, 10), Rgba8([255, 0, 0, 255]), "the paint source drew");
	assert_eq!(after.pixel(70, 10), Rgba8([0, 255, 0, 255]), "the image function drew");
}

/// `-test-clip`: which layer shapes a box takes.
static CLIP: LazyLock<Property> = LazyLock::new(|| {
	aiden_ui::css::register_property(PropertyDesc {
		name:         "-test-clip",
		syntax:       Syntax::Number,
		initial:      "0",
		inherited:    false,
		animatable:   false,
		invalidation: Invalidation::Paint,
	})
});

/// `-test-clip` of `style`.
fn clip(style: &ComputedStyle) -> f32 {
	match style.get(*CLIP) {
		Value::Number(n) => *n,
		_ => 0.0,
	}
}

/// `rect` of a `w` × `h` box (fractions of it) as a layer shape.
fn shape_set(rect: gfx::Rect, size: gfx::Size) -> gfx::ShapeSet {
	gfx::ShapeSet::new(
		vec![gfx::Shape {
			rect:     gfx::Rect::new(
				rect.x * size.w,
				rect.y * size.h,
				rect.w * size.w,
				rect.h * size.h,
			),
			radii:    gfx::Radii::ZERO,
			exponent: 2.0,
		}],
		0.0,
	)
}

#[test]
fn layer_shapes_registered_after_a_document_exists_clip_in_registration_order() {
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut early = Document::new();
	render(&mut early, &gpu, &mut renderer, 100, 40);

	LazyLock::force(&CLIP);
	// The left half, for `-test-clip: 1`.
	register_layer_shape(LayerShape {
		has:    |style| clip(style) == 1.0,
		shape:  |_, size| Some(shape_set(gfx::Rect::new(0.0, 0.0, 0.5, 1.0), size)),
		bounds: |_, size| Some(gfx::Rect::new(0.0, 0.0, size.w * 0.5, size.h)),
		same:   |a, b| clip(a) == clip(b),
	});
	// The top half, for any positive `-test-clip`: second, so `1` keeps the
	// left half.
	register_layer_shape(LayerShape {
		has:    |style| clip(style) > 0.0,
		shape:  |_, size| Some(shape_set(gfx::Rect::new(0.0, 0.0, 1.0, 0.5), size)),
		bounds: |_, size| Some(gfx::Rect::new(0.0, 0.0, size.w, size.h * 0.5)),
		same:   |a, b| clip(a) == clip(b),
	});

	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"shapes.css",
		"body{margin:0}
		 .box{position:absolute;top:0;width:40px;height:40px}
		 .fill{position:absolute;inset:0;background:blue}
		 .left{left:0;-test-clip:1} .top{left:50px;-test-clip:2}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	for class in ["left", "top"] {
		let shaped = element(&mut doc, "box");
		doc.add_class(shaped, class);
		let fill = doc.create(Tag::Div);
		doc.add_class(fill, "fill");
		doc.append(shaped, fill);
	}
	let image = render(&mut doc, &gpu, &mut renderer, 100, 40);
	let (blue, white) = (Rgba8([0, 0, 255, 255]), Rgba8([255, 255, 255, 255]));
	assert_eq!(image.pixel(10, 30), blue, "the first shape accepting it keeps the left half");
	assert_eq!(image.pixel(30, 10), white);
	assert_eq!(image.pixel(60, 10), blue, "the second keeps the top half");
	assert_eq!(image.pixel(85, 10), blue);
	assert_eq!(image.pixel(60, 30), white);
}

#[test]
fn registered_filters_convert_and_paint_sources_run_only_where_used() {
	register_filter_fn(FilterFnDesc {
		name:     "test-fade",
		parse:    fade,
		identity: None,
		to_gfx:   fade_filter,
		active:   None,
		spatial:  false,
		reach:    None,
		escapes:  false,
	});
	register_paint_source("test-red", red);
	let Ok(gpu) = gfx::Gpu::new() else {
		return;
	};
	let mut renderer = gfx::Renderer::new(&gpu);
	let mut doc = Document::new();
	#[allow(
		clippy::literal_string_with_formatting_args,
		reason = "CSS braces are literal, not formatting arguments"
	)]
	let errors = doc.add_sheet(
		"registered.css",
		r"
		body{margin:0}
		div{position:absolute;width:40px;height:40px;background:blue}
		.faded{left:0;top:0;filter:test-fade(.5)}
		.painted{left:50px;top:0;padding:5px;background-image:paint(test-red, 2px);
		 background-origin:content-box;background-repeat:no-repeat}
		.plain{left:100px;top:0}
	",
	);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(160.0, 60.0, 1.0);
	element(&mut doc, "faded");
	element(&mut doc, "painted");
	element(&mut doc, "plain");
	doc.update(0.0);
	let scene = doc.scene(&gpu, &mut renderer).clone();
	let image = renderer.render_to_image(&gpu, &scene, &mut doc.fonts, 160, 60, 1.0, Rgba::WHITE);

	let faded = image.pixel(20, 20).0;
	assert!(faded[0].abs_diff(128) <= 2 && faded[2] == 255, "half-faded blue: {faded:?}");
	assert_eq!(CALLS.load(Ordering::Relaxed), 1, "only the box using it paints");
	let (tile, args) = LAST.lock().clone().expect("called");
	assert_eq!(tile, gfx::Rect::new(55.0, 5.0, 40.0, 40.0), "the content-box tile");
	assert_eq!(args, ["2px"]);
	assert_eq!(image.pixel(70, 20), Rgba8([255, 0, 0, 255]), "inside the tile");
	assert_eq!(image.pixel(52, 20), Rgba8([0, 0, 255, 255]), "the padding keeps the color");
	assert_eq!(image.pixel(120, 20), Rgba8([0, 0, 255, 255]));
}
