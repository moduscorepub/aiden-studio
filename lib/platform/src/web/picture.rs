//! SVG documents rasterized by the page's browser: the web side of a UI
//! picture export and of a copied SVG image, drawn by the same engine that
//! shows the page.

use js_sys::Array;
use aiden_color::{PremulRgba8, Rgba8};
use aiden_image::{Bitmap, PixelRect, PremulBitmap};
use wasm_bindgen::JsValue;
use web_sys::{Blob, BlobPropertyBag, CanvasRenderingContext2d, Document, HtmlImageElement, Url};

use super::clipboard::{context, image_data};

/// Rasterizes the standalone SVG document `svg` stretched over a `size`
/// pixel grid and hands `done` the premultiplied pixels of `region` inside
/// it, once the browser has drawn them (`None` when it could not).
pub fn rasterize_svg(
	svg: String,
	size: [u32; 2],
	region: PixelRect,
	done: impl FnOnce(Option<PremulBitmap>) + 'static,
) {
	wasm_bindgen_futures::spawn_local(async move {
		let pixels = rasterize(&svg, size, region).await;
		if pixels.is_none() {
			tracing::warn!("the page could not rasterize a picture");
		}
		done(pixels);
	});
}

/// The pixels one canvas may hold everywhere (Safari's cap; Chrome's is
/// far higher).
pub(super) const CANVAS_PIXELS: u64 = 16_777_216;

/// The side of the square tiles a large region is drawn in, within
/// [`CANVAS_PIXELS`].
const TILE: u32 = 4096;

/// [`rasterize_svg`]'s work: the document loaded once and drawn in tiles.
#[expect(clippy::future_not_send, reason = "DOM objects belong to the page's thread")]
async fn rasterize(svg: &str, size: [u32; 2], region: PixelRect) -> Option<PremulBitmap> {
	let document = web_sys::window()?.document()?;
	let image = load(svg).await?;
	tiles(&document, &image, size, region)
}

/// `region` of `image` stretched over a `size` pixel grid, premultiplied:
/// drawn and read back in tiles of at most [`TILE`]² pixels (one canvas
/// could exceed the browser's limit), stitched; `None` when a tile cannot
/// be drawn or read.
pub(super) fn tiles(
	document: &Document,
	image: &HtmlImageElement,
	size: [u32; 2],
	region: PixelRect,
) -> Option<PremulBitmap> {
	let (width, height) = (region.width as usize, region.height as usize);
	let mut pixels = vec![PremulRgba8([0; 4]); width * height];
	for y in (0..region.height).step_by(TILE as usize) {
		for x in (0..region.width).step_by(TILE as usize) {
			let tile = PixelRect::new(
				region.x + x,
				region.y + y,
				TILE.min(region.width - x),
				TILE.min(region.height - y),
			);
			let context = draw(document, image, size, tile)?;
			let bytes = image_data(&context, tile.width, tile.height)?.to_vec();
			let row = tile.width as usize * 4;
			if bytes.len() != row * tile.height as usize {
				return None;
			}
			for (index, src) in bytes.chunks_exact(row).enumerate() {
				let start = (y as usize + index) * width + x as usize;
				let dst = &mut pixels[start..start + tile.width as usize];
				for (px, src) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
					*px = Rgba8(*src).premultiply();
				}
			}
		}
	}
	Some(Bitmap { width: region.width, height: region.height, pixels })
}

/// `image` stretched over a `size` pixel grid, drawn into a new
/// `region`-sized canvas showing `region` of it; `None` when the region is
/// empty or the browser refuses the canvas.
pub(super) fn draw(
	document: &Document,
	image: &HtmlImageElement,
	size: [u32; 2],
	region: PixelRect,
) -> Option<CanvasRenderingContext2d> {
	let context = context(document, region.width, region.height)?;
	context
		.draw_image_with_html_image_element_and_dw_and_dh(
			image,
			-f64::from(region.x),
			-f64::from(region.y),
			f64::from(size[0]),
			f64::from(size[1]),
		)
		.ok()?;
	Some(context)
}

/// `svg` loaded through a blob URL into a decoded image (the URL revoked
/// once decoded: the image keeps its pixels).
#[expect(clippy::future_not_send, reason = "DOM objects belong to the page's thread")]
pub(super) async fn load(svg: &str) -> Option<HtmlImageElement> {
	let options = BlobPropertyBag::new();
	options.set_type(aiden_filetype::mime::IMAGE_SVG_XML);
	let parts = Array::of1(&JsValue::from_str(svg));
	let blob = Blob::new_with_str_sequence_and_options(&parts, &options).ok()?;
	let url = Url::create_object_url_with_blob(&blob).ok()?;
	let image = HtmlImageElement::new().ok();
	let decoded = match &image {
		Some(image) => {
			image.set_src(&url);
			wasm_bindgen_futures::JsFuture::from(image.decode())
				.await
				.is_ok()
		},
		None => false,
	};
	let _ = Url::revoke_object_url(&url);
	image.filter(|_| decoded)
}
