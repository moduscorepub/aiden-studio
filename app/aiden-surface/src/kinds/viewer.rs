//! The `media` kind (`docs/src/elements/data.md`): a file named by `path`
//! that the host loads and shows in its own media viewer.
//!
//! The view draws only the slot, an empty `div.sf-media` sized by the sheet
//! (a default height, growing in a flex column, `max` capping it through the
//! common props), and tells the host what to put there: an
//! [`Output::Media`] when the node mounts and whenever `path`, `rev` or
//! `link` change, an [`Output::Unmedia`] when its element goes (removed,
//! virtualized away, its subtree dropped, or the view unmounted:
//! [`crate::View::unmount`] returns those). The host mounts its viewer as a
//! child of the slot and drops it on [`Output::Unmedia`]; a remount sends
//! [`Output::Media`] again. A copy of a view ([`crate::View::mount_copy`])
//! draws the slot empty and tells the host nothing: its outputs are not
//! taken.

use aiden_term::Node;

use crate::{
	Output,
	props::Props,
	view::{Cx, Mounted, Pass},
};

/// What a `media` node asked the host to show ([`Output::Media`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Shown {
	/// The file (`path`).
	path: String,
	/// The git object to read instead of the file on disk (`rev`).
	rev:  Option<String>,
	/// The pan/zoom group (`link`).
	link: Option<String>,
}

/// A drawn `media` node.
#[derive(Default)]
struct MediaState {
	/// The node's id, for its [`Output::Unmedia`].
	id:    String,
	/// What the host was last told to show; `None` until it was told.
	shown: Option<Shown>,
}

/// Draws a `media` node: tells the host what its slot shows when that
/// changed (see the module docs).
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, _pass: Pass) {
	if cx.st.host.copy {
		return;
	}
	let p = Props(node.props());
	let named = |key: &str| p.str(key).filter(|v| !v.is_empty()).map(str::to_owned);
	let shown = Shown {
		path: p.str("path").unwrap_or_default().to_owned(),
		rev:  named("rev"),
		link: named("link"),
	};
	let el = m.el;
	let s = m.state::<MediaState>();
	if s.shown.as_ref() == Some(&shown) {
		return;
	}
	node.id().clone_into(&mut s.id);
	s.shown = Some(shown.clone());
	cx.st.out.push(Output::Media {
		node: node.id().to_owned(),
		el,
		path: shown.path,
		rev: shown.rev,
		link: shown.link,
	});
}

/// Queues on `out` that the host's viewer in `m`'s slot goes
/// ([`Output::Unmedia`]), when `m` is a `media` node the host was told to
/// fill; nothing for any other node.
pub fn unmount(out: &mut Vec<Output>, m: &Mounted) {
	if let Some(s) = m.get::<MediaState>()
		&& s.shown.is_some()
	{
		out.push(Output::Unmedia { node: s.id.clone() });
	}
}
