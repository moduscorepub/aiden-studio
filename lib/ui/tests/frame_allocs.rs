//! A steady scroll frame allocates nothing: a scroll container of text rows
//! beside a custom-painted gutter (the shape of a code view), scrolled a step
//! a frame, through `set_scroll`, `update` and the scene build. Without a GPU
//! only `update` is counted (the scene build needs one).

use std::{
	alloc::{GlobalAlloc, Layout, System},
	cell::Cell,
	hint::black_box,
	path::Path,
};

use aiden_color::Rgba;
use aiden_math::Mat4;
use aiden_ui::{
	Document, InlineStyle, PaintCx, Painted, Tag,
	css::{Length, Property, Transform, lerp_transforms},
	gfx,
};

/// Counts allocations made on this thread while counting is on.
struct Counting;

thread_local! {
	/// Counts are per test thread, including under the parallel libtest runner.
	static COUNT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Counts one allocation when counting is on.
fn tally() {
	let _ = COUNT.try_with(|count| count.update(|n| n.map(|n| n + 1)));
}

// SAFETY: forwards every call to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		tally();
		// SAFETY: the caller's contract is forwarded unchanged.
		unsafe { System.alloc(layout) }
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		tally();
		// SAFETY: the caller's contract is forwarded unchanged.
		unsafe { System.alloc_zeroed(layout) }
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
		tally();
		// SAFETY: the caller's contract is forwarded unchanged.
		unsafe { System.realloc(ptr, layout, new) }
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		// SAFETY: the caller's contract is forwarded unchanged.
		unsafe { System.dealloc(ptr, layout) }
	}
}

#[global_allocator]
static ALLOC: Counting = Counting;

/// Allocations `f` makes on this thread.
fn counted(f: impl FnOnce()) -> u64 {
	COUNT.set(Some(0));
	f();
	COUNT.take().unwrap()
}

#[test]
fn transform_writes_and_samples_allocate_only_for_shared_lists() {
	let n = counted(|| {
		for op in [
			Transform::translate(10.0, Length::Percent(30.0)),
			Transform::rotate(720.0),
			Transform::scale(2.0),
			Transform::perspective(800.0),
		] {
			black_box(InlineStyle::new().with(Property::Transform, op));
		}
		let pair = Transform::from([Transform::translate(4.0, 5.0), Transform::scale(1.5)]);
		let sample = lerp_transforms(&pair, &Transform::default(), 0.5);
		black_box(InlineStyle::new().with(Property::Transform, sample).clone());
	});
	assert_eq!(n, 0);

	let n = counted(|| {
		let ordinary = Transform::from([
			Transform::rotate(30.0),
			Transform::translate_x(10.0),
			Transform::scale(0.9),
		]);
		black_box(ordinary.clone());
		black_box(ordinary);
	});
	assert_eq!(n, 1);

	let n = counted(|| {
		let matrices = Transform::matrices([Mat4::IDENTITY; 5]);
		let style = InlineStyle::new().with(Property::Transform, matrices);
		black_box(style.clone());
		black_box(style);
	});
	assert_eq!(n, 1);
}

const CSS: &str = r"
body{margin:0;font:400 13px/18px 'Ioskeley Mono Term',monospace;color:#1b1c20;background:#fff}
.scroller{display:flex;height:400px;overflow:auto}
.gutter{flex:none;width:48px}
.rows{flex:1}
.row{height:18px;white-space:pre}
";

/// Text rows in the scroller.
const ROWS: usize = 300;
/// Row height, CSS px.
const ROW_H: f32 = 18.0;
/// Scroll step per frame, CSS px (a steady trackpad fling).
const STEP: f32 = 37.0;
/// Frames in one pass down the scroller (the offsets repeat after it).
const PASS: usize = 120;

/// The gutter: a mark per row, like line numbers, counting its paints. Its
/// box is the scroller's 400px line (a stretched flex item), so the marks
/// run past it and its ink says how far.
struct Gutter(u64);

impl Painted for Gutter {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		self.0 += 1;
		let c = cx.content.raw();
		let paint = gfx::Paint::Solid(Rgba::new(0.5, 0.5, 0.5, 1.0));
		for i in 0..ROWS {
			let rect = gfx::Rect::new(c.x + 8.0, c.y + i as f32 * ROW_H + 4.0, 24.0, 10.0);
			cx.scene.fill(rect, gfx::Radii::ZERO, &paint);
		}
	}

	fn ink(
		&self,
		border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		let h = ROWS as f32 * ROW_H;
		let border_box = border_box.raw();
		Some(aiden_ui::PxRect::new(gfx::Rect { h: h.max(border_box.h), ..border_box }))
	}
}

#[test]
fn steady_scroll_frames_allocate_nothing() {
	let mut doc = Document::new();
	let fonts = Path::new("../text/tests/fixtures");
	doc.fonts
		.add_face(
			"Ioskeley Mono Term",
			&fonts.join("IoskeleyMonoTerm-Regular.ttf"),
			(400.0, 400.0),
			false,
		)
		.unwrap();
	let errors = doc.add_sheet("page.css", CSS);
	assert!(errors.is_empty(), "{errors:?}");
	doc.set_viewport(800.0, 600.0, 2.0);

	let body = doc.body();
	let scroller = doc.create(Tag::Div);
	doc.add_class(scroller, "scroller");
	doc.append(body, scroller);
	let gutter = doc.create(Tag::Div);
	doc.add_class(gutter, "gutter");
	doc.append(scroller, gutter);
	let rows = doc.create(Tag::Div);
	doc.add_class(rows, "rows");
	doc.append(scroller, rows);
	for i in 0..ROWS {
		let row = doc.create(Tag::Div);
		doc.add_class(row, "row");
		doc.append_text(row, &format!("fn item_{i}(x: u32, s: &str) -> Option<String> {{ None }}"));
		doc.append(rows, row);
	}
	doc.set_painted(gutter, Gutter(0));

	let gpu = gfx::Gpu::new().ok();
	if gpu.is_none() {
		eprintln!("no GPU; counting update only");
	}
	let mut renderer = gpu.as_ref().map(gfx::Renderer::new);
	let mut frame = |doc: &mut Document, k: usize| {
		doc.set_scroll(scroller, 0.0, (k % PASS) as f32 * STEP);
		doc.update(k as f64 * 1000.0 / 120.0);
		if let (Some(gpu), Some(renderer)) = (&gpu, &mut renderer) {
			doc.scene(gpu, renderer);
		}
	};
	frame(&mut doc, 0);
	let max = doc.max_scroll(scroller)[1];
	assert!(max >= (PASS - 1) as f32 * STEP, "the scroller scrolls every pass ({max} px)");

	// Warm up over two passes, then count two more.
	for k in 1..2 * PASS {
		frame(&mut doc, k);
	}
	doc.painted_mut::<Gutter>(gutter).expect("the gutter").0 = 0;
	let n = counted(|| {
		for k in 2 * PASS..4 * PASS {
			frame(&mut doc, k);
		}
	});
	if gpu.is_some() {
		let painted = doc.painted::<Gutter>(gutter).map_or(0, |g| g.0);
		assert_eq!(painted, 2 * PASS as u64, "the gutter painted every frame");
	}
	assert_eq!(n, 0, "{n} allocations in {} steady scroll frames", 2 * PASS);
}
