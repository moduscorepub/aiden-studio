//! Public file thumbnails from Quick Look (macOS and iOS).

use std::{path::Path, ptr::NonNull, time::Duration};

use block2::RcBlock;
use objc2::{
	msg_send,
	rc::{Allocated, Retained, autoreleasepool},
	runtime::{AnyClass, AnyObject},
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
	CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
	kCGColorSpaceSRGB,
};
use objc2_foundation::{NSError, NSURL};
use aiden_color::PremulRgba8;
use aiden_image::PremulBitmap;

#[link(name = "QuickLookThumbnailing", kind = "framework")]
unsafe extern "C" {}

// QLThumbnailRepresentationTypeThumbnail is an enum value; the request takes
// a bitmask of the representation types that the generator may deliver.
const THUMBNAIL: isize = 2;
const THUMBNAIL_MASK: usize = 1 << THUMBNAIL;

pub(super) fn generate(path: &Path, side: u32) -> Option<PremulBitmap> {
	autoreleasepool(|_| {
		let url = NSURL::from_file_path(path)?;
		let generator_class = AnyClass::get(c"QLThumbnailGenerator")?;
		let request_class = AnyClass::get(c"QLThumbnailGenerationRequest")?;
		let size = CGSize::new(f64::from(side), f64::from(side));
		// SAFETY: the named classes and selectors are QuickLookThumbnailing's;
		// a scale of one requests `size` in pixels, and no icon is requested.
		let (generator, request) = unsafe {
			let generator: Option<Retained<AnyObject>> = msg_send![generator_class, sharedGenerator];
			let alloc: Allocated<AnyObject> = msg_send![request_class, alloc];
			let request: Option<Retained<AnyObject>> = msg_send![alloc,
				initWithFileAtURL: &*url, size: size, scale: 1.0_f64,
				representationTypes: THUMBNAIL_MASK
			];
			(generator?, request?)
		};
		let (tx, rx) = flume::bounded(1);
		let done = RcBlock::new(move |rep: *mut AnyObject, error: *mut NSError| {
			let image = if error.is_null() && !rep.is_null() {
				// SAFETY: Quick Look lends a QLThumbnailRepresentation for the
				// callback. Retain its upright CGImage before returning it to the
				// worker.
				unsafe {
					let kind: isize = msg_send![&*rep, type];
					if kind == THUMBNAIL {
						let image: *mut CGImage = msg_send![&*rep, CGImage];
						NonNull::new(image).map(|p| CFRetained::retain(p))
					} else {
						None
					}
				}
			} else {
				None
			};
			// A late completion after cancellation simply drops the retained
			// image.
			let _ = tx.try_send(image);
		});
		// SAFETY: Quick Look copies the block, whose sender is owned and does not
		// borrow the request, the worker's stack or its receiver.
		let () = unsafe {
			msg_send![&*generator, generateBestRepresentationForRequest: &*request, completionHandler: &*done]
		};
		drop(done);
		let Ok(image) = rx.recv_timeout(Duration::from_secs(5)) else {
			// SAFETY: this is the same generator and live request submitted above.
			let () = unsafe { msg_send![&*generator, cancelRequest: &*request] };
			return None;
		};
		rasterize(image.as_deref()?, side)
	})
}

fn rasterize(image: &CGImage, side: u32) -> Option<PremulBitmap> {
	let mut width = u32::try_from(CGImage::width(Some(image))).ok()?;
	let mut height = u32::try_from(CGImage::height(Some(image))).ok()?;
	if width == 0 || height == 0 {
		return None;
	}
	let longest = width.max(height);
	if longest > side {
		let fit = |n| u32::try_from((u64::from(n) * u64::from(side) / u64::from(longest)).max(1));
		width = fit(width).ok()?;
		height = fit(height).ok()?;
	}
	// SAFETY: immutable Core Graphics color space name.
	let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
	let mut pixels = vec![PremulRgba8::default(); width as usize * height as usize];
	let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
	// SAFETY: `pixels` backs all rows and is not accessed or moved until the
	// context has been dropped. The byte order puts R, G, B, A in memory order.
	let context = unsafe {
		CGBitmapContextCreate(
			pixels.as_mut_ptr().cast(),
			width as usize,
			height as usize,
			8,
			width as usize * 4,
			Some(&space),
			info,
		)
	}?;
	let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width.into(), height.into()));
	// As in aiden-image's ImageIO decode, a CGImage drawn directly into a
	// fresh bitmap context gives top-to-bottom rows; no UIKit/AppKit flip.
	CGContext::draw_image(Some(&context), bounds, Some(image));
	drop(context);
	Some(PremulBitmap { width, height, pixels })
}
