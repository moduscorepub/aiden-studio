//! Retained, transparent GPU snapshots of a real painted subtree.
//!
//! Capture occurs at the next document paint, before completion callbacks run.
//! Only the subtree's paint items are replayed: siblings and ancestor
//! backgrounds are absent. Ancestor transforms, clips, opacity and filters
//! remain; backdrop filters sample only content in this isolated capture, never
//! a viewport copy. The texture is cropped in viewport axes, with its
//! source-local bounds and transform recorded separately. Existing captures
//! keep their size and scale through source removal, viewport resize and
//! device-scale changes.
//!
//! A snapshot owns a GPU image lease, not a DOM node. Clones share the capture;
//! dropping the last owner or calling `release` releases it after every scene
//! using it is cleared. No timer or source-node lifetime is involved.
//! Inline-only captures select their runs and decorations from the containing
//! paragraph; that paragraph's other runs and background are not copied.

use std::{
	cell::RefCell,
	rc::{Rc, Weak},
	sync::Arc,
};

use crate::{Document, NodeId, gfx, paint};

/// Why a subtree could not be captured or played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
	/// Removed before the requested capture painted.
	SourceRemoved,
	/// No visible paint box or inline fragments (for example `display:none`).
	NoPaintBox,
	/// Empty, nonfinite or larger than the device's texture limit.
	InvalidBounds,
	/// Capture is pending, failed or explicitly released.
	NotReady,
}

/// Observable capture completion and lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotStatus {
	/// The next paint will render the subtree.
	Pending,
	/// The GPU image can be drawn independently of its source.
	Ready,
	/// Capture completed without an image.
	Failed(SnapshotError),
	/// Explicitly released or cancelled before capture.
	Released,
}

/// Immutable geometry at capture time; all rectangles are CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapshotInfo {
	/// Subtree ink in source-local coordinates. For a boxless source this
	/// is its paragraph owner's or nearest boxed ancestor's coordinate space.
	pub local_bounds:    gfx::Rect,
	/// Pixel-aligned bounds of the captured image in viewport coordinates.
	pub viewport_bounds: gfx::Rect,
	/// `local_bounds` coordinate space to viewport transform at capture time.
	pub to_viewport:     aiden_math::Mat4,
	/// Device pixels per viewport CSS pixel at capture time.
	pub scale:           f32,
	/// Actual GPU image dimensions.
	pub pixel_size:      [u32; 2],
}

#[derive(Debug)]
struct Capture {
	status: SnapshotStatus,
	image:  Option<gfx::ImageLease>,
	info:   Option<SnapshotInfo>,
}

/// A capture request and, once ready, its retained GPU image.
#[derive(Clone, Debug)]
pub struct Snapshot(Rc<RefCell<Capture>>);

impl Snapshot {
	/// Current completion/lifetime state, without advancing the clock.
	pub fn status(&self) -> SnapshotStatus {
		self.0.borrow().status
	}

	/// Geometry once capture has completed successfully.
	pub fn info(&self) -> Option<SnapshotInfo> {
		self.0.borrow().info
	}

	fn captured(image: gfx::ImageLease, info: SnapshotInfo) -> Self {
		Self(Rc::new(RefCell::new(Capture {
			status: SnapshotStatus::Ready,
			image:  Some(image),
			info:   Some(info),
		})))
	}

	/// A lease for image-backed filters. Retain it for as long as a filter
	/// borrows its image ID.
	pub fn lease(&self) -> Option<gfx::ImageLease> {
		self.0.borrow().image.clone()
	}

	/// Borrowed renderer image ID. Prefer `draw` or `lease` for safe retention.
	pub fn image(&self) -> Option<gfx::ImageId> {
		self.0.borrow().image.as_ref().map(gfx::ImageLease::id)
	}

	/// Releases every clone of this capture, or cancels a pending request.
	/// Already-built scenes retain the image through their final draw.
	pub fn release(&self) {
		let mut capture = self.0.borrow_mut();
		capture.image = None;
		capture.status = SnapshotStatus::Released;
	}

	/// Whether `other` is a clone of this capture.
	pub fn ptr_eq(&self, other: &Self) -> bool {
		Rc::ptr_eq(&self.0, &other.0)
	}

	/// A handle that does not keep the capture (or its pending request)
	/// alive.
	pub fn downgrade(&self) -> WeakSnapshot {
		WeakSnapshot(Rc::downgrade(&self.0))
	}

	/// Draws the full captured image at `rect`; returns false unless ready.
	pub fn draw(&self, scene: &mut gfx::Scene, rect: gfx::Rect, opacity: f32) -> bool {
		let capture = self.0.borrow();
		let Some(image) = &capture.image else {
			return false;
		};
		scene.retain_image(image);
		scene.image(
			rect,
			gfx::Radii::ZERO,
			image.id(),
			opacity.clamp(0.0, 1.0),
			gfx::Sampling::Linear,
		);
		true
	}
}

/// A [`Snapshot`] that does not own its capture ([`Snapshot::downgrade`]).
#[derive(Clone, Debug)]
pub struct WeakSnapshot(Weak<RefCell<Capture>>);

impl WeakSnapshot {
	/// The snapshot, while some [`Snapshot`] still owns it.
	pub fn upgrade(&self) -> Option<Snapshot> {
		self.0.upgrade().map(Snapshot)
	}
}

/// A subtree rasterized in another element's space
/// ([`Document::capture_subtree_in`]).
#[derive(Debug)]
pub struct SpaceCapture {
	/// The retained raster.
	pub snapshot:     Snapshot,
	/// Where the raster lies in the space element's border-box coordinates.
	pub bounds:       gfx::Rect,
	/// Renderer images the raster sampled, with their versions then
	/// ([`gfx::Renderer::image_version`]): a changed one makes it stale.
	pub dependencies: Vec<(gfx::ImageId, Option<u64>)>,
}

/// Snapshot queues owned by the document.
#[derive(Debug, Default)]
pub(crate) struct SnapshotState {
	pending: Vec<(NodeId, Weak<RefCell<Capture>>)>,
}

impl SnapshotState {
	pub(crate) const fn pending(&self) -> bool {
		!self.pending.is_empty()
	}
}

impl Drop for SnapshotState {
	fn drop(&mut self) {
		for (_, pending) in &self.pending {
			if let Some(capture) = pending.upgrade() {
				let mut capture = capture.borrow_mut();
				if capture.status == SnapshotStatus::Pending {
					capture.status = SnapshotStatus::Failed(SnapshotError::SourceRemoved);
				}
			}
		}
	}
}

impl Document {
	/// Captures a painted subtree on the next scene build. Keep the source
	/// until status is Ready; `Document::capture_subtree_then` sequences its
	/// removal. Every request is independent, including requests for the same
	/// node.
	pub fn capture_subtree(&mut self, node: NodeId) -> Snapshot {
		let status = if self.contains(node) {
			SnapshotStatus::Pending
		} else {
			SnapshotStatus::Failed(SnapshotError::SourceRemoved)
		};
		let snapshot = Snapshot(Rc::new(RefCell::new(Capture { status, image: None, info: None })));
		if status == SnapshotStatus::Pending {
			self
				.snapshots
				.pending
				.push((node, Rc::downgrade(&snapshot.0)));
			self.paint.dirty = true;
		}
		snapshot
	}

	/// Rasterizes `node`'s subtree now, in `space`'s border-box coordinates
	/// at `space`'s scale on screen: no ancestor effects above `space`, no
	/// viewport crop. For an [`crate::ExtensionDesc::prepare`] hook that
	/// draws the raster inside `space`.
	pub fn capture_subtree_in(
		&mut self,
		node: NodeId,
		space: NodeId,
		gpu: &gfx::Gpu,
		renderer: &mut gfx::Renderer,
	) -> Result<SpaceCapture, SnapshotError> {
		paint::capture_in(self, node, Some(space), gpu, renderer).map(|capture| SpaceCapture {
			snapshot:     Snapshot::captured(capture.image, capture.info),
			bounds:       capture.bounds,
			dependencies: capture.dependencies,
		})
	}

	/// Whether the next paint has any queued subtree captures to complete.
	/// Fragment recordings do not count ([`Self::fragment_record_pending`]).
	pub const fn subtree_capture_pending(&self) -> bool {
		self.snapshots.pending()
	}

	/// Whether fragment recordings ([`Document::record_fragment_then`]) wait for
	/// the next paint. Unlike captures they need no paint of their own: the
	/// window's next one records them as it goes ([`Self::needs_paint`] and
	/// [`Self::update`] ask for it). Drivers that paint only for captures
	/// (untimed headless ones) paint for these too.
	pub const fn fragment_record_pending(&self) -> bool {
		!self.paint.fragment_requests.is_empty()
	}
}

/// Fulfills the independent captures of the tree. Called after the regular
/// paint but before the extensions end the scene and screenshots.
pub(crate) fn end_scene(doc: &mut Document, gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) {
	let pending = std::mem::take(&mut doc.snapshots.pending);
	for (node, weak) in pending {
		let Some(capture) = weak.upgrade() else {
			continue;
		};
		if capture.borrow().status != SnapshotStatus::Pending {
			continue;
		}
		let result = paint::capture_subtree(doc, node, gpu, renderer);
		let mut capture = capture.borrow_mut();
		// A custom painter can release a handle while its capture is being
		// rendered. Never revive it or dispatch its cancelled callback.
		if capture.status != SnapshotStatus::Pending {
			continue;
		}
		match result {
			Ok((image, info)) => {
				capture.image = Some(image);
				capture.info = Some(info);
				capture.status = SnapshotStatus::Ready;
			},
			Err(error) => capture.status = SnapshotStatus::Failed(error),
		}
	}
}

type CaptureCallback = Box<dyn FnOnce(&mut Document, Snapshot)>;

/// A callback taking a fragment recording ([`Document::record_fragment_then`]).
type FragmentCallback = Box<dyn FnOnce(&mut Document, Result<Arc<gfx::Fragment>, SnapshotError>)>;

/// Document callbacks kept separately from renderer-time capture work.
#[derive(Default)]
pub(crate) struct SnapshotCallbacks {
	pending:   Vec<(Snapshot, CaptureCallback)>,
	/// Fragment recording callbacks by request ticket.
	fragments: Vec<(u64, FragmentCallback)>,
}

impl SnapshotCallbacks {
	pub(crate) fn pending(&self) -> bool {
		!self.pending.is_empty() || !self.fragments.is_empty()
	}
}

impl Document {
	/// Runs once after the next paint completes this capture (including
	/// failure). Releasing the returned handle cancels its callback. A callback
	/// may enqueue another capture; it never runs reentrantly in this batch.
	pub fn capture_subtree_then(
		&mut self,
		node: NodeId,
		then: impl FnOnce(&mut Document, Snapshot) + 'static,
	) -> Snapshot {
		let snapshot = self.capture_subtree(node);
		self.then_captured(snapshot.clone(), then);
		snapshot
	}

	/// Runs `then` once after the paint that completes `snapshot` (including
	/// failure), as [`Self::capture_subtree_then`] does for its own request:
	/// for captures requested through [`Document::capture_subtree`] by other
	/// means. Releasing the snapshot cancels the callback.
	pub fn then_captured(
		&mut self,
		snapshot: Snapshot,
		then: impl FnOnce(&mut Document, Snapshot) + 'static,
	) {
		self
			.snapshot_callbacks
			.pending
			.push((snapshot, Box::new(then)));
	}

	/// Records `node`'s subtree into its fragment at the next paint, even
	/// when the window scene does not show it (hidden panes for previews),
	/// and runs `then` once with the recording (in the following
	/// [`Document::run_callbacks`]); reuses the last recording when nothing
	/// inside changed. Makes `node` a fragment root
	/// ([`crate::retention::Recording::Fragment`]). Err when the node is gone
	/// or paints nothing.
	pub fn record_fragment_then(
		&mut self,
		node: NodeId,
		then: impl FnOnce(&mut Document, Result<Arc<gfx::Fragment>, SnapshotError>) + 'static,
	) {
		let ticket = self.request_fragment(node);
		self
			.snapshot_callbacks
			.fragments
			.push((ticket, Box::new(then)));
	}
}

pub(crate) fn run_callbacks(doc: &mut Document) {
	let batch = std::mem::take(&mut doc.snapshot_callbacks.pending);
	for (snapshot, then) in batch {
		match snapshot.status() {
			SnapshotStatus::Pending => doc.snapshot_callbacks.pending.push((snapshot, then)),
			SnapshotStatus::Released => {},
			SnapshotStatus::Ready | SnapshotStatus::Failed(_) => then(doc, snapshot),
		}
	}
	let batch = std::mem::take(&mut doc.snapshot_callbacks.fragments);
	for (ticket, then) in batch {
		match doc.take_fragment_result(ticket) {
			Some(result) => then(doc, result),
			None => doc.snapshot_callbacks.fragments.push((ticket, then)),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn release_cancels_capture_and_all_clones() {
		let mut doc = Document::new();
		let snapshot = doc.capture_subtree(doc.body());
		let clone = snapshot.clone();
		snapshot.release();
		assert_eq!(clone.status(), SnapshotStatus::Released);
		assert!(clone.image().is_none());
		assert!(clone.ptr_eq(&snapshot));
		assert!(snapshot.downgrade().upgrade().is_some());
	}

	#[test]
	fn dropping_document_completes_pending_handles() {
		let snapshot = {
			let mut doc = Document::new();
			doc.capture_subtree(doc.body())
		};
		assert_eq!(snapshot.status(), SnapshotStatus::Failed(SnapshotError::SourceRemoved));
	}

	#[test]
	fn subtree_isolation_clipping_and_scene_lease_survive_removal() {
		let Ok(gpu) = gfx::Gpu::new() else {
			return;
		};
		let mut renderer = gfx::Renderer::new(&gpu);
		let mut doc = Document::new();
		doc.set_viewport(200.0, 140.0, 1.0);
		assert!(
			doc.add_sheet(
				"snapshot-test.css",
				"body{margin:0;background:#00f}
			.parent{position:absolute;left:40px;top:30px;width:30px;height:30px;
				overflow:hidden;opacity:.5;transform:scale(2);transform-origin:0 0}
			.source{position:absolute;left:0;top:0;width:40px;height:20px;background:#f00}
			.sibling{position:absolute;left:0;top:0;width:40px;height:20px;background:#0f0}"
			)
			.is_empty()
		);
		let parent = doc.create(crate::Tag::Div);
		doc.add_class(parent, "parent");
		doc.append(doc.body(), parent);
		let source = doc.create(crate::Tag::Div);
		doc.add_class(source, "source");
		doc.append(parent, source);
		let sibling = doc.create(crate::Tag::Div);
		doc.add_class(sibling, "sibling");
		doc.append(parent, sibling);
		let snapshot = doc.capture_subtree(source);
		doc.update(0.0);
		doc.scene(&gpu, &mut renderer);
		assert_eq!(snapshot.status(), SnapshotStatus::Ready);
		let info = snapshot.info().unwrap();
		assert_eq!(info.local_bounds, gfx::Rect::new(0.0, 0.0, 40.0, 20.0));
		assert_eq!(info.viewport_bounds, gfx::Rect::new(40.0, 30.0, 80.0, 40.0));
		assert_eq!(info.pixel_size, [80, 40]);
		doc.remove(parent);
		doc.set_viewport(300.0, 180.0, 2.0);
		doc.update(20.0);
		doc.scene(&gpu, &mut renderer);
		let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		assert!(snapshot.draw(&mut scene, gfx::Rect::new(0.0, 0.0, 80.0, 40.0), 1.0));
		snapshot.release();
		// The handle is released before submission: Scene's lease must keep
		// the pixels alive through the renderer's queued image retirement.
		let image = renderer.render_to_image(
			&gpu,
			&scene,
			&mut doc.fonts,
			80,
			40,
			1.0,
			crate::color::Rgba::TRANSPARENT,
		);
		let visible = image.pixel(10, 10).0;
		assert_eq!(&visible[..3], &[255, 0, 0], "neither sibling nor canvas enters capture");
		assert!((127..=128).contains(&visible[3]), "ancestor opacity is baked");
		assert_eq!(image.pixel(70, 10).0[3], 0, "ancestor overflow clip is baked");
		let cancel_node = doc.create(crate::Tag::Div);
		doc.add_class(cancel_node, "source");
		doc.append(doc.body(), cancel_node);
		let cancelled_capture = doc.capture_subtree(cancel_node);
		/// Counts its paints and releases `capture` during the second.
		struct Releasing {
			paints:  u32,
			capture: Snapshot,
		}
		impl crate::Painted for Releasing {
			fn paint(&mut self, _: &mut crate::PaintCx<'_>) {
				self.paints += 1;
				if self.paints == 2 {
					self.capture.release();
				}
			}
		}
		let capture = cancelled_capture.clone();
		doc.set_painted(cancel_node, Releasing { paints: 0, capture });
		doc.update(40.0);
		doc.scene(&gpu, &mut renderer);
		assert_eq!(
			doc.painted::<Releasing>(cancel_node).map(|r| r.paints),
			Some(2),
			"one ordinary paint and one isolated capture"
		);
		assert_eq!(
			cancelled_capture.status(),
			SnapshotStatus::Released,
			"a release during the capture cannot be revived by completion"
		);
		let removed = doc.capture_subtree(cancel_node);
		doc.remove(cancel_node);
		doc.update(60.0);
		doc.scene(&gpu, &mut renderer);
		assert_eq!(removed.status(), SnapshotStatus::Failed(SnapshotError::SourceRemoved));

		assert!(
			doc.add_sheet(
				"inline-snapshot-test.css",
				".inline-owner{position:absolute;left:5px;top:5px;background:#00f;color:#0f0;
				font:20px/30px sans-serif}
			.inline-source{color:#f00;border:2px solid #f00;padding:3px;background:transparent}"
			)
			.is_empty()
		);
		let owner = doc.create(crate::Tag::Div);
		doc.add_class(owner, "inline-owner");
		doc.append(doc.body(), owner);
		doc.append_text(owner, "before ");
		let inline = doc.create(crate::Tag::Span);
		doc.add_class(inline, "inline-source");
		doc.append(owner, inline);
		doc.append_text(inline, "capture");
		doc.append_text(owner, " after");
		let inline_snapshot = doc.capture_subtree(inline);
		doc.update(80.0);
		doc.scene(&gpu, &mut renderer);
		assert_eq!(inline_snapshot.status(), SnapshotStatus::Ready);
		let info = inline_snapshot.info().unwrap();
		let mut scene = gfx::Scene::new(aiden_color::Rgba8::TRANSPARENT);
		inline_snapshot.draw(
			&mut scene,
			gfx::Rect::from_origin_size(gfx::Vec2::ZERO, info.viewport_bounds.size()),
			1.0,
		);
		let image = renderer.render_to_image(
			&gpu,
			&scene,
			&mut doc.fonts,
			info.pixel_size[0],
			info.pixel_size[1],
			info.scale,
			crate::color::Rgba::TRANSPARENT,
		);
		assert!(
			image.pixels.iter().any(|p| p.0[0] > 0 && p.0[3] > 0),
			"selected inline decoration survives capture"
		);
		assert!(
			image.pixels.iter().all(|p| p.0[1] == 0 && p.0[2] == 0),
			"neither sibling text nor paragraph background enters inline capture"
		);
	}
}
