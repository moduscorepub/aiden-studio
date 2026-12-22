//! Images and PDFs of a driven page
//! ([`WebCall::Capture`](crate::WebCall::Capture),
//! [`WebCall::Pdf`](crate::WebCall::Pdf)). `WebKit` renders snapshots in the
//! page's process from its layout, in the web view's own coordinates (page
//! CSS px), so the view's size on screen, its scale and its tilt do not
//! matter. The whole document is a snapshot in document coordinates
//! (`WKSnapshotConfiguration`'s private `_usesContentsRect`), which paints
//! beyond the viewport without the page scrolling or resizing. A worker
//! scales the snapshot to the size asked for and encodes it.

use std::cell::Cell;

use block2::RcBlock;
use dispatch2::{DispatchQoS, DispatchQueue, GlobalQueueIdentifier, MainThreadBound};
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly, Message, msg_send, runtime::AnyObject};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSImageCompressionFactor};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
	CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
	CGImageAlphaInfo, CGImageByteOrderInfo, CGInterpolationQuality, kCGColorSpaceSRGB,
};
use objc2_foundation::{NSData, NSDictionary, NSError, NSNumber, NSObjectProtocol, NSString};
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};

use super::{Post as _, webcall::js_error, webview::Target};
use crate::{
	DRect, ImageEncoding, WebAnswer, WebViewEvent,
	webdrive::{EXTENT, MAX_PIXELS},
};

/// Captures `rect` of `web`'s page (the viewport for `None`) or its whole
/// document (`full`) at `scale`, answered to `target` as call `call`; bad
/// arguments answer at once.
pub fn capture(
	web: &WKWebView,
	rect: Option<DRect>,
	full: bool,
	scale: f64,
	format: ImageEncoding,
	target: Target,
	call: u64,
) -> Option<Result<WebAnswer, String>> {
	let _span = tracing::debug_span!("web_capture", full, scale).entered();
	if !(scale.is_finite() && scale > 0.0) {
		tracing::debug!(scale, "capture refused: the scale is not positive");
		return Some(Err(format!("capture: the scale must be positive, not {scale}")));
	}
	if !full {
		let bounds = web.bounds();
		let area =
			rect.map_or(bounds, |r| CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h)));
		return snapshot(web, area, false, scale, format, target, call);
	}
	let mtm = web.mtm();
	let view = web.retain();
	let done = RcBlock::new(move |extent: *mut AnyObject, error: *mut NSError| {
		// SAFETY: WebKit hands a valid object or null.
		let text = unsafe { extent.as_ref() }
			.and_then(|e| e.downcast_ref::<NSString>())
			.map(|s| s.to_string());
		let web = &*view;
		let parts: Option<Vec<f64>> =
			text.and_then(|t| t.split(',').map(|p| p.parse().ok()).collect());
		let answer = if let Some(&[width, height]) = parts.as_deref() {
			let area = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width, height));
			snapshot(web, area, true, scale, format, target.clone(), call)
		} else {
			// SAFETY: WebKit hands a valid error or null.
			let error = unsafe { error.as_ref() };
			tracing::debug!(
				code = error.map(|error| error.code()),
				"cannot measure the page for a full capture"
			);
			Some(Err(error.map_or_else(
				|| String::from("capture: the page's size is unknown"),
				|error| format!("capture: {}", js_error(error)),
			)))
		};
		if let Some(result) = answer {
			target.report(WebViewEvent::Answer { call, result });
		}
	});
	// SAFETY: WebKit copies the block and calls it on the main thread.
	unsafe {
		web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(
			&NSString::from_str(EXTENT),
			None,
			&super::webview::isolated_world(mtm),
			Some(&done),
		);
	}
	None
}

/// Snapshots `area` (view coordinates, or document coordinates for
/// `document`) of `web` at `scale` and answers the encoded image to
/// `target`; an area too small or too large answers at once.
fn snapshot(
	web: &WKWebView,
	area: CGRect,
	document: bool,
	scale: f64,
	format: ImageEncoding,
	target: Target,
	call: u64,
) -> Option<Result<WebAnswer, String>> {
	let width = (area.size.width * scale).round();
	let height = (area.size.height * scale).round();
	if width < 1.0 || height < 1.0 || width * height > MAX_PIXELS {
		tracing::debug!(width, height, "capture refused: the image is out of range");
		return Some(Err(format!("capture: a {width}×{height} px image is out of range")));
	}
	let mtm = web.mtm();
	// `WebKit` renders `snapshotWidth` points at the window's backing scale.
	let device = web.window().map_or(1.0, |w| w.backingScaleFactor());
	// SAFETY: a fresh configuration on the main thread; plain property writes.
	let configuration = unsafe {
		let configuration = WKSnapshotConfiguration::new(mtm);
		configuration.setRect(area);
		configuration.setSnapshotWidth(Some(&NSNumber::new_f64(width / device)));
		configuration.setAfterScreenUpdates(true);
		if document && configuration.respondsToSelector(objc2::sel!(_setUsesContentsRect:)) {
			let () = msg_send![&configuration, _setUsesContentsRect: true];
		}
		configuration
	};
	let target = Cell::new(Some(MainThreadBound::new(target, mtm)));
	let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
		let Some(target) = target.take() else {
			return;
		};
		// SAFETY: WebKit hands a valid image or null.
		let cg = unsafe { image.as_ref() }.and_then(|image| {
			// SAFETY: a null proposed rect and no context or hints ask for the
			// image's own backing.
			unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }
		});
		let Some(cg) = cg else {
			// SAFETY: WebKit calls the block on the main thread.
			let mtm = unsafe { MainThreadMarker::new_unchecked() };
			// SAFETY: WebKit hands a valid error or null.
			let code = unsafe { error.as_ref() }.map(|error| error.code());
			tracing::debug!(code, "the page gave no capture image");
			// SAFETY: WebKit hands a valid error or null.
			let message = unsafe { error.as_ref() }.map_or_else(
				|| String::from("capture: the page gave no image"),
				|error| format!("capture: {}", error.localizedDescription()),
			);
			target
				.into_inner(mtm)
				.report(WebViewEvent::Answer { call, result: Err(message) });
			return;
		};
		DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
			DispatchQoS::UserInitiated,
		))
		.post(move || {
			let span = tracing::debug_span!("capture_encode", width, height).entered();
			let result = encode(&cg, width as usize, height as usize, format)
				.ok_or_else(|| String::from("capture: the image could not be encoded"));
			drop(span);
			if let Ok(WebAnswer::Image { data, .. }) = &result {
				tracing::debug!(bytes = data.len(), width, height, "capture encoded");
			} else {
				tracing::warn!(width, height, "cannot encode the capture");
			}
			DispatchQueue::main().post(move || {
				// SAFETY: this closure runs on the main queue.
				let mtm = unsafe { MainThreadMarker::new_unchecked() };
				target
					.into_inner(mtm)
					.report(WebViewEvent::Answer { call, result });
			});
		});
	});
	// SAFETY: WebKit copies the block and calls it on the main thread.
	unsafe { web.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &done) };
	None
}

/// `image` drawn at `width`×`height` px and encoded as `format`.
fn encode(
	image: &CGImage,
	width: usize,
	height: usize,
	format: ImageEncoding,
) -> Option<WebAnswer> {
	// SAFETY: immutable CoreGraphics color-space name constant.
	let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
	let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
	// SAFETY: a null buffer makes the context allocate its own.
	let context = unsafe {
		CGBitmapContextCreate(std::ptr::null_mut(), width, height, 8, 0, Some(&space), info)
	}?;
	let bounds = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as f64, height as f64));
	if let ImageEncoding::Jpeg(_) = format {
		// JPEG has no alpha: transparency shows white, as in a browser.
		CGContext::set_rgb_fill_color(Some(&context), 1.0, 1.0, 1.0, 1.0);
		CGContext::fill_rect(Some(&context), bounds);
	}
	CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::High);
	CGContext::draw_image(Some(&context), bounds, Some(image));
	let scaled: CFRetained<CGImage> = CGBitmapContextCreateImage(Some(&context))?;
	let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &scaled);
	let (kind, properties) = match format {
		ImageEncoding::Png => (NSBitmapImageFileType::PNG, NSDictionary::new()),
		ImageEncoding::Jpeg(quality) => {
			let factor = NSNumber::new_f64(f64::from(quality) / 100.0);
			let factor: &AnyObject = &factor;
			// SAFETY: an immutable AppKit constant.
			let key = unsafe { NSImageCompressionFactor };
			(NSBitmapImageFileType::JPEG, NSDictionary::from_slices(&[key], &[factor]))
		},
	};
	// SAFETY: a valid file type and property dictionary.
	let data = unsafe { rep.representationUsingType_properties(kind, &properties) }?;
	Some(WebAnswer::Image {
		data:   data.to_vec(),
		mime:   format.file_type().mime(),
		width:  u32::try_from(width).ok()?,
		height: u32::try_from(height).ok()?,
	})
}

/// The whole document of `web`'s page as a PDF, answered to `target` as
/// call `call`.
pub fn pdf(web: &WKWebView, target: Target, call: u64) {
	let _span = tracing::debug_span!("web_pdf").entered();
	let done = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
		// SAFETY: WebKit hands valid data or null, and an error or null.
		let result = match unsafe { (data.as_ref(), error.as_ref()) } {
			(Some(data), _) => {
				tracing::debug!(bytes = data.len(), "pdf created");
				Ok(WebAnswer::Pdf(data.to_vec()))
			},
			(None, Some(error)) => {
				tracing::debug!(code = error.code(), "cannot create the pdf");
				Err(format!("pdf: {}", error.localizedDescription()))
			},
			(None, None) => {
				tracing::debug!("the page gave no pdf");
				Err(String::from("pdf: the page gave no document"))
			},
		};
		target.report(WebViewEvent::Answer { call, result });
	});
	// SAFETY: WebKit copies the block and calls it on the main thread; no
	// configuration asks for the whole document.
	unsafe { web.createPDFWithConfiguration_completionHandler(None, &done) };
}
