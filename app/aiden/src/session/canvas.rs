//! Canvas blocks: panes holding a canvas (shapes, ink, arrows, text and
//! images on an endless page) among the terminals.
//!
//! A canvas has no file the user names: a block names it `canvas:<id>`
//! ([`crate::canvas::CANVAS_PREFIX`]) and the hub of the host the block is
//! on keeps it, beside that host's notes ([`crate::canvas`]). The session
//! keeps only which canvas a block shows, where its view last looked and
//! whether its minimap shows ([`CanvasBlock`]), which the published
//! structure restores. The editor, its selection and undo history are each
//! window's (`crate::view::canvas`).

use serde::{Deserialize, Serialize};

use super::{Body, Pane, Session, file::Where, hosts::HostId};

/// Whether this build shows canvas blocks: everywhere, since a canvas lives
/// with its host (the web client reaches it through `aiden web serve`).
pub const SUPPORTED: bool = true;

/// What a canvas block calls itself.
pub const TITLE: &str = "Canvas";

/// Where a canvas block's view last looked: the page point at its top-left
/// and the zoom.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
	/// Page x at the view's left edge.
	pub x:    f64,
	/// Page y at the view's top edge.
	pub y:    f64,
	/// View px per page unit.
	pub zoom: f64,
}

impl Default for Camera {
	fn default() -> Self {
		Self { x: 0.0, y: 0.0, zoom: 1.0 }
	}
}

/// A canvas block: the canvas it shows, where its view looked and whether
/// its minimap shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CanvasBlock {
	/// The canvas (`canvas:<32 hex digits>`), on the block's host.
	pub canvas:  String,
	/// Where the view last looked, restored when the block shows again
	/// (`None`: the canvas's origin at 100%).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub camera:  Option<Camera>,
	/// The minimap shows (the user toggled it on), as the camera does when
	/// the block shows again.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub minimap: bool,
}

impl CanvasBlock {
	/// A block showing `canvas` from its origin, without a minimap.
	pub const fn new(canvas: String) -> Self {
		Self { canvas, camera: None, minimap: false }
	}
}

impl Pane {
	/// A canvas block in `cwd` (the directory of the pane it opened beside).
	pub(super) fn canvas_block(id: u64, cwd: std::path::PathBuf, block: CanvasBlock) -> Self {
		Self { body: Body::Canvas(Box::new(block)), ..Self::new(id, cwd, None) }
	}

	/// A canvas block's canvas and camera.
	pub fn canvas(&self) -> Option<&CanvasBlock> {
		match &self.body {
			Body::Canvas(block) => Some(block),
			_ => None,
		}
	}

	/// A canvas block's canvas and camera, mutably.
	pub fn canvas_mut(&mut self) -> Option<&mut CanvasBlock> {
		match &mut self.body {
			Body::Canvas(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Opens a new, empty canvas in a block where `how` says, on the current
	/// host (its hub creates the canvas on first open); it takes focus. Its
	/// block id, `None` when the current host is not attached.
	pub fn new_canvas(&mut self, how: Where) -> Option<u64> {
		let name = format!("{}{}", crate::canvas::CANVAS_PREFIX, self.new_note_id());
		self.open_canvas(self.current_host(), CanvasBlock::new(name), how)
	}

	/// Opens `block`'s canvas in a block on host `host` where `how` says
	/// (switching the window to that host); it takes focus. Its block id,
	/// `None` when the host is not attached.
	pub fn open_canvas(&mut self, host: HostId, block: CanvasBlock, how: Where) -> Option<u64> {
		self.host(host)?;
		if self.current_host() != host {
			self.switch_host(host);
		}
		let cwd = self
			.focused()
			.filter(|p| super::hosts::host_of(p.id) == host)
			.map_or_else(|| self.start_dir(), |p| p.dir.path.clone());
		let focus = self.focus_id();
		let id = self.id_on(host);
		self.push_pane(Pane::canvas_block(id, cwd, block));
		self.put(focus, id, how);
		Some(id)
	}

	/// The blocks showing canvas `canvas` on host `host`.
	pub fn canvas_blocks(&self, host: HostId, canvas: &str) -> Vec<u64> {
		self
			.panes
			.iter()
			.filter(|p| super::hosts::host_of(p.id) == host)
			.filter(|p| p.canvas().is_some_and(|b| b.canvas == canvas))
			.map(|p| p.id)
			.collect()
	}

	/// Remembers where canvas block `id`'s view looks; the session changes
	/// only when the camera did.
	pub fn set_canvas_camera(&mut self, id: u64, camera: Camera) {
		let Some(block) = self.pane_mut(id).and_then(Pane::canvas_mut) else {
			return;
		};
		if block.camera != Some(camera) {
			block.camera = Some(camera);
			self.touch();
		}
	}

	/// Remembers whether canvas block `id`'s minimap shows.
	pub fn set_canvas_minimap(&mut self, id: u64, on: bool) {
		let Some(block) = self.pane_mut(id).and_then(Pane::canvas_mut) else {
			return;
		};
		if block.minimap != on {
			block.minimap = on;
			self.touch();
		}
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{Camera, CanvasBlock};
	use crate::session::{Pane, Session, file::Where, hosts};

	#[test]
	fn blocks_round_trip_and_minimal_ones_take_defaults() {
		let block = CanvasBlock {
			camera: Some(Camera { x: -120.5, y: 40.0, zoom: 1.75 }),
			..CanvasBlock::new(String::from("canvas:0123456789abcdef0123456789abcdef"))
		};
		let back: CanvasBlock =
			serde_json::from_str(&serde_json::to_string(&block).expect("save")).expect("load");
		assert_eq!(back, block);
		let old: CanvasBlock =
			serde_json::from_str(r#"{"canvas":"canvas:0123456789abcdef0123456789abcdef"}"#)
				.expect("minimal");
		assert_eq!(old.camera, None);
		assert!(
			!serde_json::to_string(&old)
				.expect("save")
				.contains("camera")
		);
	}

	#[test]
	fn new_canvases_get_distinct_valid_names_on_the_current_host() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let first = s
			.new_canvas(Where::Beside)
			.expect("this machine is attached");
		let second = s
			.new_canvas(Where::Beside)
			.expect("this machine is attached");
		let name = |id| {
			s.pane(id)
				.and_then(Pane::canvas)
				.map(|b| b.canvas.clone())
				.expect("a canvas block")
		};
		let (a, b) = (name(first), name(second));
		assert_ne!(a, b);
		for n in [&a, &b] {
			assert!(crate::canvas::canvas_id(n).is_some(), "{n} names a canvas");
		}
		assert_eq!(hosts::host_of(first), s.current_host());
		assert_eq!(s.focus_id(), Some(second));
		assert_eq!(s.canvas_blocks(s.current_host(), &a), [first]);
	}

	#[test]
	fn the_camera_is_remembered_only_when_it_moved() {
		let mut s = Session::new(crate::settings::Settings::default(), PathBuf::from("/tmp"), true);
		let id = s.new_canvas(Where::Beside).expect("attached");
		let camera = Camera { x: 10.0, y: 20.0, zoom: 2.0 };
		s.set_canvas_camera(id, camera);
		let version = s.version;
		s.set_canvas_camera(id, camera);
		assert_eq!(s.version, version, "an unchanged camera changes nothing");
		assert_eq!(s.pane(id).and_then(Pane::canvas).and_then(|b| b.camera), Some(camera));
	}
}
