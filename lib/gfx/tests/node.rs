//! External render nodes: drawn once into an image the scene composites,
//! and drawn again only when their version or size changes.

use std::sync::{
	Arc,
	atomic::{AtomicU32, AtomicU64, Ordering},
};

use aiden_color::{PremulRgba, Rgba, Rgba8};
use aiden_gfx::{
	GlyphImage, GlyphKey, GlyphSource, Gpu, NodeEncode, NodeUpload, Radii, Rect, RenderNode,
	Renderer, Scene,
	gpu::{Load, PassDesc, Texture},
};

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

/// Clears its target to a color, counting its uploads and encodes.
struct Flat {
	version:  AtomicU64,
	color:    Rgba,
	prepared: AtomicU32,
	encoded:  AtomicU32,
	/// The size of the last encode.
	px:       parking_lot::Mutex<[u32; 2]>,
}

impl RenderNode for Flat {
	fn version(&self) -> u64 {
		self.version.load(Ordering::Relaxed)
	}

	fn prepare(&self, _cx: &mut NodeUpload<'_>) {
		self.prepared.fetch_add(1, Ordering::Relaxed);
	}

	fn encode(&self, cx: &mut NodeEncode<'_>, target: &Texture, px: [u32; 2]) {
		self.encoded.fetch_add(1, Ordering::Relaxed);
		*self.px.lock() = px;
		// The clear is the whole render.
		drop(cx.commands.pass(&PassDesc::new(
			"test node",
			target,
			Load::Clear(PremulRgba(self.color.0)),
		)));
	}
}

#[test]
fn a_node_is_drawn_once_and_reused_while_its_version_and_size_hold() {
	let gpu = Gpu::new().expect("a GPU device");
	let mut renderer = Renderer::new(&gpu);
	let flat = Arc::new(Flat {
		version:  AtomicU64::new(1),
		color:    Rgba::new(0.0, 0.5, 1.0, 1.0),
		prepared: AtomicU32::new(0),
		encoded:  AtomicU32::new(0),
		px:       parking_lot::Mutex::new([0; 2]),
	});
	let node: Arc<dyn RenderNode> = flat.clone();
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	scene.node(Rect::new(4.0, 4.0, 16.0, 8.0), Radii::ZERO, &node);
	let mut render = |scale: f32| {
		let side = (32.0 * scale) as u32;
		renderer.render_to_image(&gpu, &scene, &mut NoGlyphs, side, side, scale, Rgba::TRANSPARENT)
	};
	let encoded = || flat.encoded.load(Ordering::Relaxed);
	let img = render(1.0);
	assert_eq!(encoded(), 1);
	assert_eq!(flat.prepared.load(Ordering::Relaxed), 1, "prepared before its encode");
	assert_eq!(*flat.px.lock(), [16, 8], "rendered at the rect's device size");
	let close = |a: Rgba8, b: Rgba8| a.0.iter().zip(b.0).all(|(x, y)| x.abs_diff(y) <= 1);
	for (x, y) in [(4, 4), (19, 11), (12, 8)] {
		let got = img.pixel(x, y);
		assert!(close(got, Rgba8([0, 128, 255, 255])), "the node's pixels at {x},{y}: {got:?}");
	}
	for (x, y) in [(3, 4), (20, 8), (12, 12)] {
		assert_eq!(img.pixel(x, y), Rgba8([0; 4]), "outside the rect at {x},{y}");
	}
	let again = render(1.0);
	assert_eq!(encoded(), 1, "unchanged: reused");
	assert_eq!(again.pixel(12, 8), img.pixel(12, 8));
	flat.version.store(2, Ordering::Relaxed);
	render(1.0);
	assert_eq!(encoded(), 2, "a new version draws again");
	render(1.0);
	assert_eq!(encoded(), 2);
	render(2.0);
	assert_eq!(encoded(), 3, "a new size draws again");
	assert_eq!(*flat.px.lock(), [32, 16]);
	render(1.0);
	assert_eq!(encoded(), 3, "the first size kept its render");
}
