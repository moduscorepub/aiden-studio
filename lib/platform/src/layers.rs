//! Core Animation helpers of the Apple hosts' web views (macOS, iOS):
//! corner and hole masks as `CGPath`s, the layer transform mapping a page's
//! box where the document draws it, and a snapshot's pixel copy.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
	CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
	CGInterpolationQuality, CGMutablePath, CGPath, kCGColorSpaceSRGB,
};
use objc2_quartz_core::{
	CACornerMask, CALayer, CAShapeLayer, CATransform3D, kCAFilterLinear, kCAFilterTrilinear,
};
use aiden_math::{DCorners, DMat4};

use crate::{DRect, WebViewHole, WebViewSnapshot};

/// Masks `layer` with `path` through the shape layer kept in `slot`
/// (created on first use), or removes the mask (`None`).
pub fn set_mask(
	layer: &CALayer,
	slot: &RefCell<Option<Retained<CAShapeLayer>>>,
	path: Option<&CGPath>,
) {
	let mut slot = slot.borrow_mut();
	let Some(path) = path else {
		if slot.take().is_some() {
			// SAFETY: clearing the mask.
			unsafe { layer.setMask(None) };
		}
		return;
	};
	let mask = slot.get_or_insert_with(|| {
		let mask = CAShapeLayer::new();
		// SAFETY: the mask is a standalone layer owned by the entry and set
		// on this layer only.
		unsafe { layer.setMask(Some(&mask)) };
		mask
	});
	mask.setFrame(layer.bounds());
	mask.setPath(Some(path));
}

/// Draws the page under `layer` (a web view's own layer) at `raster`
/// texels per point: rasterized as one surface, mipmapped (trilinear), or
/// live again at full size (`None`).
///
/// Tilted, `WebKit`'s tiles would each meet the scale and the transform on
/// their own: their clipped, antialiased edges leave lines along the tile
/// grid, and a page at a third of its size drops most of its text's
/// pixels. As one surface the tiles are drawn flat, abutting, then the
/// surface is scaled once, trilinear. Only `layer`'s own filter changes:
/// mipmapping `WebKit`'s tiles makes Core Animation cache their `IOSurfaces`,
/// which `WebKit` repaints in place, so a page shown after a dock kept
/// showing a stale buffer (macOS and iOS, verified live).
pub fn set_raster(layer: &CALayer, raster: Option<f64>) {
	if layer.shouldRasterize() != raster.is_some() {
		layer.setShouldRasterize(raster.is_some());
	}
	if let Some(scale) = raster
		&& layer.rasterizationScale() != scale
	{
		layer.setRasterizationScale(scale);
	}
	// SAFETY: immutable Core Animation constants.
	let filter = unsafe {
		if raster.is_some() {
			kCAFilterTrilinear
		} else {
			kCAFilterLinear
		}
	};
	if &*layer.minificationFilter() != filter {
		layer.setMinificationFilter(filter);
	}
}

/// The layer transform putting a page's box where `matrix` (column-major,
/// box → view points) maps it, in a container at `shown`: Core Animation's
/// row-vector matrices take the columns in order.
pub fn layer_transform(matrix: &DMat4, shown: DRect) -> CATransform3D {
	let m = matrix.to_cols_array();
	let t = CATransform3D {
		m11: m[0],
		m12: m[1],
		m13: m[2],
		m14: m[3],
		m21: m[4],
		m22: m[5],
		m23: m[6],
		m24: m[7],
		m31: m[8],
		m32: m[9],
		m33: m[10],
		m34: m[11],
		m41: m[12],
		m42: m[13],
		m43: m[14],
		m44: m[15],
	};
	t.concat(CATransform3D::new_translation(-shown.x, -shown.y, 0.0))
}

/// `(radius, corners)` when every rounded corner of `radius` (top-left,
/// top-right, bottom-right, bottom-left) has the same radius: the layer's
/// `cornerRadius` and `maskedCorners` (in the flipped layer, `MinY` is the
/// top).
pub fn even_corners(radius: DCorners) -> Option<(f64, usize)> {
	let bits = [
		CACornerMask::LayerMinXMinYCorner,
		CACornerMask::LayerMaxXMinYCorner,
		CACornerMask::LayerMaxXMaxYCorner,
		CACornerMask::LayerMinXMaxYCorner,
	];
	let corners_of = radius.to_array();
	let max = corners_of.into_iter().fold(0.0, f64::max);
	let mut corners = 0;
	for (r, bit) in corners_of.into_iter().zip(bits) {
		if r > 0.0 {
			if (r - max).abs() > 0.25 {
				return None;
			}
			corners |= bit.0;
		}
	}
	Some((max, corners))
}

/// A path of `rect` with corner radii `radius` (top-left, top-right,
/// bottom-right, bottom-left), in the flipped layer's coordinates.
pub fn rounded(rect: DRect, radius: DCorners) -> CFRetained<CGMutablePath> {
	let path = CGMutablePath::new();
	add_rounded(&path, rect, radius);
	path
}

/// The part of a container at `shown` (view points) left once `holes`
/// (view points; overlapping ones stay cut) are taken out, in the
/// container's coordinates.
pub fn holes_mask(shown: DRect, holes: &[WebViewHole]) -> CFRetained<CGPath> {
	let local = |r: DRect| r - shown.origin();
	let base = rounded(local(shown), DCorners::ZERO);
	let cut = CGMutablePath::new();
	for hole in holes {
		add_rounded(&cut, local(hole.rect.as_drect()), hole.radius);
	}
	CGPath::new_copy_by_subtracting_path(Some(&base), Some(&cut), false).unwrap_or_else(|| {
		// SAFETY: a mutable path is a path (`CGMutablePathRef` is a
		// `CGPathRef`).
		unsafe { CFRetained::cast_unchecked(base) }
	})
}

/// Whether `point` (the masked layer's coordinates) is outside the mask
/// [`holes_mask`] left in `slot` ([`set_mask`]), in a hole or past the
/// container: input there is the app's, whose view shows there. `false`
/// without holes.
pub fn in_hole(slot: &RefCell<Option<Retained<CAShapeLayer>>>, point: CGPoint) -> bool {
	let Some(path) = slot.borrow().as_ref().and_then(|mask| mask.path()) else {
		return false;
	};
	// SAFETY: no transform; `path` lives through the call.
	!unsafe { CGPath::contains_point(Some(&path), std::ptr::null(), point, false) }
}

/// Adds `rect` with corner radii `radius` (clamped to fit) to `path`.
pub fn add_rounded(path: &CGMutablePath, rect: DRect, radius: DCorners) {
	let (x0, y0) = (rect.x, rect.y);
	let (x1, y1) = (rect.x + rect.w.max(0.0), rect.y + rect.h.max(0.0));
	let fit = (x1 - x0).min(y1 - y0) / 2.0;
	let DCorners { top_left: tl, top_right: tr, bottom_right: br, bottom_left: bl } = radius;
	let (tl, tr, br, bl) =
		(tl.clamp(0.0, fit), tr.clamp(0.0, fit), br.clamp(0.0, fit), bl.clamp(0.0, fit));
	let path = Some(path);
	let none = std::ptr::null();
	// SAFETY: plain path construction with no transform.
	unsafe {
		CGMutablePath::move_to_point(path, none, x0 + tl, y0);
		CGMutablePath::add_arc_to_point(path, none, x1, y0, x1, y0 + tr, tr);
		CGMutablePath::add_arc_to_point(path, none, x1, y1, x1 - br, y1, br);
		CGMutablePath::add_arc_to_point(path, none, x0, y1, x0, y1 - bl, bl);
		CGMutablePath::add_arc_to_point(path, none, x0, y0, x0 + tl, y0, tl);
	}
	CGMutablePath::close_subpath(path);
}

/// The overlap of `a` and `b` (empty at `a`'s origin when they miss).
pub fn intersect(a: DRect, b: DRect) -> DRect {
	a.intersect(&b)
}

/// `image`'s pixels as sRGB RGBA with premultiplied alpha (a worker
/// thread's copy).
pub fn pixels(image: &CGImage) -> Option<WebViewSnapshot> {
	let width = CGImage::width(Some(image));
	let height = CGImage::height(Some(image));
	let row = width.checked_mul(4)?;
	if width == 0 || height == 0 {
		return None;
	}
	let mut rgba = vec![0_u8; row.checked_mul(height)?];
	// SAFETY: immutable CoreGraphics color-space name constant.
	let Some(space) = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })) else {
		tracing::warn!("cannot make the sRGB color space for a snapshot");
		return None;
	};
	let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
	// SAFETY: `rgba` holds `height` rows of `row` bytes and outlives the
	// context, which is dropped before `rgba` is read.
	let context = unsafe {
		CGBitmapContextCreate(rgba.as_mut_ptr().cast(), width, height, 8, row, Some(&space), info)
	};
	let Some(context) = context else {
		tracing::warn!(width, height, "cannot make a bitmap context for a snapshot");
		return None;
	};
	CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::None);
	#[expect(clippy::cast_precision_loss, reason = "image sides are far below 2^52")]
	let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
	CGContext::draw_image(Some(&context), bounds, Some(image));
	drop(context);
	Some(WebViewSnapshot {
		width: u32::try_from(width).ok()?,
		height: u32::try_from(height).ok()?,
		rgba,
	})
}
