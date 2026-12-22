//! Per-node retention for retained views ([`Document::set_retention`]):
//! whether a subtree paints into a recording of its own, and when the
//! descendants of a hidden subtree resolve their computed styles.
//!
//! These are opt-ins an app places on the nodes it retains. Painting also
//! promotes small elements with an endless animation inside a fragment root
//! to roots of their own while it runs (`paint::promote`); an app's own
//! setting always wins.

use crate::{Document, NodeId};

/// How a node retains its subtree, set with [`Document::set_retention`] by
/// apps keeping views alive (panes, terminal blocks, indicators).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retention {
	/// How the subtree records its paint.
	pub recording: Recording,
	/// When descendants resolve their styles while the node hides them.
	pub styling:   Styling,
}

impl Retention {
	/// The subtree paints into its own retained fragment
	/// ([`Recording::Fragment`]).
	pub const FRAGMENT: Self = Self { recording: Recording::Fragment, styling: Styling::Eager };
	/// Nothing retained: the subtree paints inline, hidden descendants
	/// resolve eagerly.
	pub const NONE: Self = Self { recording: Recording::Inline, styling: Styling::Eager };
	/// The subtree paints into a windowed fragment ([`Recording::Windowed`]).
	pub const WINDOWED: Self = Self { recording: Recording::Windowed, styling: Styling::Eager };
}

/// How a node's subtree records its paint ([`Retention::recording`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recording {
	/// Paints inline into the recording around it.
	#[default]
	Inline,
	/// Makes the node a fragment root: its subtree paints into its own
	/// retained [`gfx::Fragment`](crate::gfx::Fragment), and the window scene
	/// references the last recording until something inside changes. The
	/// root paints as a stacking context in its own border-box space; its own
	/// opacity, transform and filters, and what it paints outside its border
	/// box (outer shadows, outline), stay in the parent; its content is
	/// clipped to its border box. Turned back to [`Self::Inline`] and on
	/// again, it keeps its [`gfx::FragmentId`](crate::gfx::FragmentId) (the
	/// renderer's canvas may still be warm) and records a newer version. A
	/// windowed root switched to this records all of its border box again.
	/// Inside another root's recording and drawn there at a plain
	/// translation, a change inside it records it alone: the recording around
	/// it is kept and shows its newest recording. Painting may also make a
	/// node one by itself, while an endless animation runs in it, until the
	/// app sets its retention.
	Fragment,
	/// Like [`Self::Fragment`], but the recording holds only a window of the
	/// subtree's ink around what the clips around the root show (its
	/// border-box overflow included), grown by a margin each time what shows
	/// moves past it: for a root far taller (or wider) than what shows of it,
	/// moved by layout, such as a terminal block in its pane. Moving it while
	/// the window still covers what shows only references the recording at
	/// its new place. Without clips around it in its layer, or with a layer
	/// of its own (opacity, filters, a transform beyond a translation), it
	/// records all of its border box. A window shows nothing past itself, so
	/// [`crate::Document::record_fragment_then`] on such a root yields what
	/// showed.
	Windowed,
}

/// When the descendants of a retained `display: none` subtree resolve their
/// computed styles ([`Retention::styling`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Styling {
	/// Hidden descendants resolve during ordinary flushes.
	#[default]
	Eager,
	/// Hidden descendants keep their snapshots until displayed or explicitly
	/// resolved. The boundary itself always resolves normally, and revealing
	/// it resolves its descendants against the current tree, sheets and
	/// inherited values before layout. Unlike plain `display: none`, hiding
	/// keeps the descendants' CSS transitions and animations: their timelines
	/// go on unsampled, so a hidden view costs no frames, and revealing
	/// resumes them where the timeline is (a finished entrance stays
	/// finished). WAAPI effects keep advancing and are sampled again on
	/// resolution.
	///
	/// While hidden, `node().style` below this boundary is a last-resolved
	/// snapshot, like `node().layout`. Call [`Document::resolve_styles`]
	/// before reading live computed values. Geometry reads still see no
	/// boxes. Switching back to [`Self::Eager`] schedules the omitted work
	/// for the next flush.
	Deferred,
}

impl Document {
	/// Sets how `node` retains its subtree: its paint recording and when its
	/// hidden descendants resolve styles. Apps use it on retained views; a
	/// node starts at [`Retention::NONE`]. Ignored for a removed node.
	pub fn set_retention(&mut self, node: NodeId, retention: Retention) {
		if !self.contains(node) {
			return;
		}
		self.paint.claim(node);
		self.set_styling(node, retention.styling);
		self.set_recording(node, retention.recording);
	}
}

#[cfg(test)]
mod tests {
	use super::{Recording, Retention, Styling};
	use crate::{
		Document, Tag,
		css::{Length, Property, Value},
	};

	#[test]
	fn retention_sets_recording_and_hidden_styling() {
		let mut doc = Document::new();
		assert!(
			doc.add_sheet("t.css", ".off{display:none}.leaf{width:var(--w)}")
				.is_empty()
		);
		let body = doc.body();
		let pane = doc.create(Tag::Div);
		let leaf = doc.create(Tag::Div);
		doc.add_class(pane, "off");
		doc.add_class(leaf, "leaf");
		doc.append(body, pane);
		doc.append(pane, leaf);
		doc.set_style(pane, "--w:10px");
		doc.flush();
		let width = |doc: &Document| doc.node(leaf).style.computed.get(Property::Width).clone();
		let px = |v: f32| Value::Length(Length::Px(v));
		let roots = |doc: &Document| -> Vec<_> {
			doc.fragment_roots()
				.into_iter()
				.map(|(node, _, windowed)| (node, windowed))
				.collect()
		};
		assert_eq!(width(&doc), px(10.0));
		doc.set_retention(pane, Retention {
			recording: Recording::Fragment,
			styling:   Styling::Deferred,
		});
		assert_eq!(roots(&doc), [(pane, false)]);
		doc.set_style(pane, "--w:20px");
		doc.flush();
		assert_eq!(width(&doc), px(10.0), "hidden descendants keep their snapshot");
		doc.set_retention(pane, Retention::WINDOWED);
		assert_eq!(roots(&doc), [(pane, true)]);
		doc.flush();
		assert_eq!(width(&doc), px(20.0), "eager again, the omitted work catches up");
		doc.set_retention(pane, Retention::NONE);
		assert!(roots(&doc).is_empty());
	}
}
