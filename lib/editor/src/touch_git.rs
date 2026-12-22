//! The phone pill's changes chip ([`crate::file::FileView::set_touch`]):
//! `● 3 changes` in the warn tone with ‹ › stepping the hunks, where the
//! desktop's chip reads `3 vs index`.

use aiden_code::Feel;
use aiden_i18n::tr;
use aiden_icons::Icon;
use aiden_ui::{Document, EventKind, NodeId, ui};

use crate::{EditorAction, file::step_change};

/// Mounts the hunk steppers (`.ed-ph.ed-ph-steps`: only the pill shows
/// them) into `parent` before `before`, for file block `file_root`.
pub fn mount_steps(
	doc: &mut Document,
	file_root: NodeId,
	parent: NodeId,
	before: NodeId,
) -> NodeId {
	let (mut prev, mut next) = (NodeId::default(), NodeId::default());
	let root = ui!(retain doc, parent =>
		<span class="ed-ph ed-ph-steps">
			<button ref={&mut prev} class="ed-ph-step tp-press tp-btn" aria-label={tr!("file_git.previous")}><i:chev-up/></button>
			<button ref={&mut next} class="ed-ph-step next tp-press tp-btn" aria-label={tr!("file_git.next")}><i:chev-up/></button>
		</span>
	);
	doc.on_event(root, EventKind::PointerDown, |_, ev| ev.stop());
	doc.on_event(prev, EventKind::Click, move |doc, _| step(doc, file_root, true));
	doc.on_event(next, EventKind::Click, move |doc, _| step(doc, file_root, false));
	doc.insert_before(parent, root, Some(before));
	doc.set_attr(root, "hidden", true);
	root
}

/// ‹ ›: the previous or next hunk, a discrete step (Selection).
fn step(doc: &mut Document, file_root: NodeId, back: bool) {
	step_change(doc, file_root, back);
	doc.emit(file_root, EditorAction::Feel(Feel::Selection));
}
