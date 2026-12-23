//! Lean sovereign RBC stub for 3D model viewing when the optional
//! `consumer-media` feature is disabled (excluding `aiden-mesh` and
//! `aiden-model`).

use std::sync::Arc;

use aiden_thread::Wake;
use aiden_ui::{Document, NodeId, ui};

use crate::host::with_state;

/// Status facts for a 3D model file (empty when `consumer-media` is off).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
	/// Parsed format label (empty when disabled).
	pub format:    &'static str,
	/// Vertex count (0 when disabled).
	pub vertices:  usize,
	/// Face count (0 when disabled).
	pub faces:     usize,
	/// Triangle count (0 when disabled).
	pub triangles: usize,
	/// Line primitive count (0 when disabled).
	pub lines:     usize,
	/// Point primitive count (0 when disabled).
	pub points:    usize,
	/// File byte length.
	pub bytes:     u64,
}

impl ModelFacts {
	/// Formatted vertex summary string.
	pub fn vertex_count(&self) -> String {
		String::from("0 vertices")
	}

	/// Formatted primitive summary string.
	pub fn primitives(&self) -> String {
		String::new()
	}
}

/// Sheet details beyond [`ModelFacts`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelDetails {
	/// Bounding box extent string (`None` when disabled).
	pub size:      Option<String>,
	/// Material summaries (empty when disabled).
	pub materials: Vec<ModelMaterial>,
}

/// A material entry listed in the info sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelMaterial {
	/// Material name.
	pub name:  String,
	/// Optional RGB diffuse swatch.
	pub color: Option<[u8; 3]>,
	/// Material source note.
	pub note:  String,
}

/// Handle to a mounted sovereign-disabled [`ModelView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelHandle {
	root: NodeId,
}

impl ModelHandle {
	/// Mounts a sovereign 3D-disabled notice into `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, tools: NodeId) -> Self {
		ModelView::mount(doc, parent, tools)
	}

	/// Wraps an already-mounted root node.
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// Returns the mounted root node identifier.
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Borrows the mounted [`ModelView`] state.
	pub fn get(self, doc: &Document) -> Option<&ModelView> {
		doc.state::<ModelView>(self.root)
	}

	/// Runs `f` with mutable access to the mounted [`ModelView`].
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut ModelView) -> R,
	) -> Option<R> {
		with_state::<ModelView, R>(doc, self.root, f)
	}

	/// Advances one frame tick (no-op when disabled).
	pub fn tick(self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Unmounts the notice view from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		if let Some(view) = doc.take_state::<ModelView>(self.root) {
			view.unmount(doc);
		}
	}
}

/// Sovereign policy notice rendered when 3D model pipelines are excluded.
pub struct ModelView {
	root:  NodeId,
	tools: NodeId,
	bytes: u64,
	name:  String,
}

impl ModelView {
	/// Mounts the sovereign 3D-disabled notice into `parent` and `tools_parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, tools_parent: NodeId) -> ModelHandle {
		let root = ui!(retain doc, parent =>
			<div class="ed-mdl ed-mdl-disabled">
				<div class="ed-mdl-notice">"3D model rendering is disabled in this lean sovereign RBC build."</div>
			</div>
		);
		let tools = ui!(retain doc, tools_parent => <div class="ed-mdl-tools"/>);
		doc.set_state(root, Self {
			root,
			tools,
			bytes: 0,
			name: String::from("Model"),
		});
		ModelHandle { root }
	}

	/// Configures touch interaction mode (no-op when disabled).
	pub fn set_touch(&mut self, _doc: &mut Document, _on: bool) {}

	/// Returns empty details when 3D pipelines are disabled.
	pub fn details(&self) -> ModelDetails {
		ModelDetails::default()
	}

	/// Returns the root node identifier.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Returns the toolbar slot node identifier.
	pub(super) const fn tools(&self) -> NodeId {
		self.tools
	}

	/// Unmounts the notice and toolbar nodes from `doc`.
	pub fn unmount(self, doc: &mut Document) {
		doc.remove(self.root);
		doc.remove(self.tools);
	}

	/// Resets orbit camera (no-op when disabled).
	pub fn reset(&self, _doc: &mut Document) {}

	/// Toggles turntable spin (no-op when disabled).
	pub fn set_spin(&mut self, _doc: &mut Document, _on: bool) {}

	/// Returns `false` because turntable animation is disabled.
	pub fn spinning(&self) -> bool {
		false
	}

	/// Focuses the notice (no-op when disabled).
	pub fn focus(&self, _doc: &mut Document) {}

	/// Records model metadata without parsing 3D geometry.
	pub fn load(&mut self, _doc: &mut Document, bytes: Arc<[u8]>, name: &str, _waker: &Wake) {
		self.bytes = bytes.len() as u64;
		self.name = name.to_owned();
	}

	/// Receives sidecar asset bytes (no-op when disabled).
	pub fn asset(&mut self, _doc: &mut Document, _path: &str, _bytes: Result<Arc<[u8]>, String>) {}

	/// Returns `true` immediately because no mesh parse is pending.
	pub fn settled(&self) -> bool {
		true
	}

	/// Returns byte-size facts for the disabled model view.
	pub fn facts(&self) -> ModelFacts {
		ModelFacts { bytes: self.bytes, ..ModelFacts::default() }
	}

	/// Summarizes the disabled 3D model state for status bars.
	pub fn summary(&self) -> String {
		format!("{} (3D mesh/model pipelines disabled by sovereign RBC profile)", self.name)
	}

	/// Advances one frame tick (always idle).
	pub fn tick(&mut self, _doc: &mut Document, _now: f64) -> bool {
		false
	}

	/// Binds a numbered camera viewpoint (no-op when disabled).
	pub fn bind_viewpoint(&mut self, _doc: &mut Document, _index: usize) {}

	/// Activates a named camera viewpoint (no-op when disabled).
	pub fn show_viewpoint(&mut self, _doc: &mut Document, _name: &str) {}
}
