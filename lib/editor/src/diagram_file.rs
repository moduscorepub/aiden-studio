//! Diagram file view (`Kind::Diagram` in `Mode::Diagram`, and live preview
//! beside `Mode::Source` on desktop).
//!
//! Renders Mermaid (`.mmd`, `.mermaid`) directly and translates Graphviz DOT
//! (`.dot`, `.gv`) into Mermaid flowcharts, mounting
//! [`aiden_diagram_view::DiagramView`] so diagrams follow the host's
//! `--fig-*` theme tokens and retain crisp vector geometry.

use std::path::Path;

use aiden_code::Document;
use aiden_diagram::DiagramKind;
use aiden_diagram_view::{DiagramFit, DiagramHandle, DiagramView};
use aiden_icons::Icon;
use aiden_ui::{Document as UiDocument, NodeId, ui};

/// Native diagram view for `.mmd`, `.mermaid`, `.dot`, and `.gv` files.
pub struct DiagramFileView {
	/// `div.ed-diagram`: focusable stage holding the diagram or error card.
	root:   NodeId,
	/// Mounted [`DiagramView`] handle when rendering Mermaid or translated DOT.
	handle: Option<DiagramHandle>,
	/// Document version and path last rendered, so repeated `show` calls are
	/// no-ops while unchanged.
	seen:   Option<(u64, String)>,
}

enum Content<'a> {
	Empty,
	Diagram { source: String, label: &'a str },
	Error(&'a str),
}

impl DiagramFileView {
	/// Mounts an empty diagram view into `parent`.
	pub fn mount(ui: &mut UiDocument, parent: NodeId) -> Self {
		let root = ui!(retain ui, parent =>
			<div class="ed-diagram" tabindex="0" role="document" aria-label={aiden_i18n::tr!("data_diagram.document")}/>
		);
		Self { root, handle: None, seen: None }
	}

	/// `.ed-diagram`.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Whether `doc` at `name` differs from what was last rendered.
	pub fn needs_update(&self, doc: &Document, name: &str) -> bool {
		!matches!(&self.seen, Some((ver, prev)) if *ver == doc.version && prev == name)
	}

	/// Renders `doc` (named `name`), re-rendering automatically whenever
	/// `doc.version` or `name` changes.
	pub fn show(&mut self, ui: &mut UiDocument, doc: &Document, name: &str) {
		if !self.needs_update(doc, name) {
			return;
		}
		self.seen = Some((doc.version, name.to_owned()));
		let text = doc.text.text(0..doc.text.len());
		let kind = DiagramKind::from_path(Path::new(name)).unwrap_or(DiagramKind::Mermaid);
		let source = match kind {
			DiagramKind::Mermaid => text.into_owned(),
			DiagramKind::Dot => match aiden_diagram::dot_to_mermaid(&text) {
				Ok(mmd) => mmd,
				Err(error) => {
					tracing::debug!(%error, "cannot parse DOT diagram");
					self.render(ui, Content::Error(&error));
					return;
				},
			},
		};
		let label = Path::new(name)
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or(name);
		self.render(ui, Content::Diagram { source, label });
	}

	/// Releases the mounted diagram before the view is removed.
	pub fn release(&mut self, ui: &mut UiDocument) {
		self.seen = None;
		self.render(ui, Content::Empty);
	}

	fn render(&mut self, ui: &mut UiDocument, content: Content<'_>) {
		let failed = matches!(content, Content::Error(_));
		let showing = matches!(content, Content::Diagram { .. });
		let mut diagram = NodeId::default();
		ui!(patch ui, self.root =>
			<div class="ed-diagram" class:failed={failed} tabindex="0" role="document" aria-label={aiden_i18n::tr!("data_diagram.document")}>
				match content {
					Content::Empty => {},
					Content::Diagram { source, label } => {
						<DiagramView ref={&mut diagram} source={source} fit={DiagramFit::Contain} label={label}/>
					},
					Content::Error(detail) => {
						<div class="ed-err" role="status">
							<span class="ed-err-ic"><i:diagram/></span>
							<div class="ed-err-t">{aiden_i18n::tr!("data_diagram.parse_failed")}</div>
							<div class="ed-err-s">{detail}</div>
						</div>
					},
				}
			</div>
		);
		self.handle = if showing {
			ui.component_state::<DiagramView>(diagram).copied()
		} else {
			None
		};
	}
}

#[cfg(test)]
mod tests {
	use aiden_code::{FileMeta, Kind};
	use aiden_textbuf::{Rope, encoding};
	use aiden_thread::Wake;

	use super::*;

	#[test]
	fn diagram_file_view_renders_mermaid_and_dot_and_handles_errors() {
		let mut ui = UiDocument::new();
		let root = ui.root();
		let mut view = DiagramFileView::mount(&mut ui, root);
		assert!(ui.has_class(view.root(), "ed-diagram"));

		let meta = FileMeta::new("flow.mmd", Kind::Diagram, 28, encoding::Meta::default(), false);
		let doc = Document::new(Rope::from("flowchart LR\n  A --> B\n"), meta, &Wake::Noop);
		assert!(view.needs_update(&doc, "flow.mmd"));
		view.show(&mut ui, &doc, "flow.mmd");
		assert!(!view.needs_update(&doc, "flow.mmd"));
		assert!(!ui.has_class(view.root(), "failed"));
		assert!(view.handle.is_some());

		let dot_meta = FileMeta::new("deps.dot", Kind::Diagram, 30, encoding::Meta::default(), false);
		let dot_doc = Document::new(Rope::from("digraph G { a -> b -> c; }"), dot_meta, &Wake::Noop);
		view.show(&mut ui, &dot_doc, "deps.dot");
		assert!(!ui.has_class(view.root(), "failed"));
		assert!(view.handle.is_some());

		let bad_meta = FileMeta::new("bad.gv", Kind::Diagram, 12, encoding::Meta::default(), false);
		let bad_doc = Document::new(Rope::from("not a graph"), bad_meta, &Wake::Noop);
		view.show(&mut ui, &bad_doc, "bad.gv");
		assert!(ui.has_class(view.root(), "failed"));
		assert!(view.handle.is_none());

		// Recovering with valid DOT clears the error state.
		view.show(&mut ui, &dot_doc, "deps.dot");
		assert!(!ui.has_class(view.root(), "failed"));
		assert!(view.handle.is_some());

		view.release(&mut ui);
		assert!(view.handle.is_none());
		assert!(ui.children(view.root()).is_empty());
	}
}
