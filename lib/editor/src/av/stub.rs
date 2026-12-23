//! Lean sovereign RBC stub for audio/video viewers when the optional
//! `consumer-media` feature is disabled (excluding `aiden-av` codecs).

use std::{path::Path, sync::Arc};

use aiden_math::Size;
use aiden_thread::Wake;
use aiden_ui::{Document, NodeId, ui};

use crate::host::with_state;

/// Placeholder handoff token when `consumer-media` playback is disabled.
#[derive(Clone, Debug, Default)]
pub struct Handoff;

/// Handle to a mounted sovereign-disabled [`AudioView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioHandle {
	root: NodeId,
}

impl AudioHandle {
	/// Mounts a sovereign policy notice into `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, waker: &Wake) -> Self {
		AudioView::mount(doc, parent, waker)
	}

	/// Wraps an already-mounted root node.
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// Returns the mounted root node identifier.
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Borrows the mounted [`AudioView`] state.
	pub fn get(self, doc: &Document) -> Option<&AudioView> {
		doc.state::<AudioView>(self.root)
	}

	/// Runs `f` with mutable access to the mounted [`AudioView`].
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut AudioView) -> R,
	) -> Option<R> {
		with_state::<AudioView, R>(doc, self.root, f)
	}

	/// Advances one frame tick (no-op when disabled).
	pub fn tick(self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Unmounts the notice view from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		if let Some(view) = doc.take_state::<AudioView>(self.root) {
			view.unmount(doc);
		}
	}
}

/// Sovereign policy notice rendered when audio playback codecs are excluded.
pub struct AudioView {
	root: NodeId,
	name: String,
}

impl AudioView {
	/// Mounts the sovereign audio-disabled notice into `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, _waker: &Wake) -> AudioHandle {
		let root = ui!(retain doc, parent =>
			<div class="ed-av-audio ed-av-disabled">
				<div class="ed-av-notice">"Audio playback is disabled in this lean sovereign RBC build."</div>
			</div>
		);
		doc.set_state(root, Self { root, name: String::from("Audio") });
		AudioHandle { root }
	}

	/// Returns the root node identifier.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Focuses the notice (no-op when disabled).
	pub fn focus(&self, _doc: &mut Document) {}

	/// Removes the notice from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		doc.remove(self.root);
	}

	/// Configures headless mode (no-op when disabled).
	pub const fn set_headless(&mut self, _headless: bool) {}

	/// Pauses playback (no-op when disabled).
	pub fn pause(&self) {}

	/// Records the requested audio file name without decoding.
	pub fn show_path(&mut self, _doc: &mut Document, _path: &Path, name: &str) {
		self.name = name.to_owned();
	}

	/// Records the requested audio buffer name without decoding.
	pub fn show_bytes(&mut self, _doc: &mut Document, _bytes: &Arc<[u8]>, name: &str) {
		self.name = name.to_owned();
	}

	/// Advances one frame tick (always idle).
	pub fn tick(&mut self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Returns `true` immediately because no audio decode is pending.
	pub const fn settled(&self) -> bool {
		true
	}

	/// Summarizes the disabled audio state for status bars and accessibility.
	pub fn summary(&self) -> String {
		format!("{} (audio codecs disabled by sovereign RBC profile)", self.name)
	}

	/// Releases resources (no-op when disabled).
	pub fn release(&mut self, _doc: &mut Document) {}
}

/// Handle to a mounted sovereign-disabled [`VideoView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoHandle {
	root: NodeId,
}

impl VideoHandle {
	/// Mounts a sovereign policy notice into `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, waker: &Wake) -> Self {
		VideoView::mount(doc, parent, waker)
	}

	/// Wraps an already-mounted root node.
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// Returns the mounted root node identifier.
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Borrows the mounted [`VideoView`] state.
	pub fn get(self, doc: &Document) -> Option<&VideoView> {
		doc.state::<VideoView>(self.root)
	}

	/// Runs `f` with mutable access to the mounted [`VideoView`].
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut VideoView) -> R,
	) -> Option<R> {
		with_state::<VideoView, R>(doc, self.root, f)
	}

	/// Advances one frame tick (no-op when disabled).
	pub fn tick(self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Unmounts the notice view from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		if let Some(view) = doc.take_state::<VideoView>(self.root) {
			view.unmount(doc);
		}
	}
}

/// Sovereign policy notice rendered when video playback codecs are excluded.
pub struct VideoView {
	root: NodeId,
	name: String,
}

impl VideoView {
	/// Mounts the sovereign video-disabled notice into `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, _waker: &Wake) -> VideoHandle {
		let root = ui!(retain doc, parent =>
			<div class="ed-av-video ed-av-disabled">
				<div class="ed-av-notice">"Video playback is disabled in this lean sovereign RBC build."</div>
			</div>
		);
		doc.set_state(root, Self { root, name: String::from("Video") });
		VideoHandle { root }
	}

	/// Returns the root node identifier.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Focuses the notice (no-op when disabled).
	pub fn focus(&self, _doc: &mut Document) {}

	/// Removes the notice from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		doc.remove(self.root);
	}

	/// Configures headless mode (no-op when disabled).
	pub const fn set_headless(&mut self, _headless: bool) {}

	/// Pauses playback (no-op when disabled).
	pub fn pause(&self) {}

	/// Records the requested video file name without decoding.
	pub fn show_path(&mut self, _doc: &mut Document, path: &Path) {
		self.name = path
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or("Video")
			.to_owned();
	}

	/// Records the requested video buffer name without decoding.
	pub fn show_bytes(&mut self, _doc: &mut Document, _bytes: &Arc<[u8]>, name: &str) {
		self.name = name.to_owned();
	}

	/// Advances one frame tick (always idle).
	pub fn tick(&mut self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Returns `true` immediately because no video decode is pending.
	pub fn settled(&self) -> bool {
		true
	}

	/// Summarizes the disabled video state for status bars and accessibility.
	pub fn summary(&self) -> String {
		format!("{} (video codecs disabled by sovereign RBC profile)", self.name)
	}

	/// Returns `None` because no video frame dimensions are decoded.
	pub fn intrinsic(&self) -> Option<Size> {
		None
	}

	/// Returns `None` because video frame capture is disabled.
	pub fn copy_frame_bitmap(&self) -> Option<aiden_image::Bitmap> {
		None
	}

	/// Releases resources (no-op when disabled).
	pub fn release(&mut self, _doc: &mut Document) {}

	/// Returns `None` because handoff is unavailable without video codecs.
	pub fn handoff(&self) -> Option<Handoff> {
		None
	}

	/// Resumes from a handoff token (no-op when disabled).
	pub fn resume(&mut self, _doc: &mut Document, _from: Handoff) {}
}

/// No-op when video playback codecs are excluded from the build.
pub fn copy_video_frame(_doc: &mut Document, _video_root: NodeId) {}
