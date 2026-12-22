//! Exits the stylesheet gives: a surface that closes is marked `.closing`
//! (its exit's cue) and `inert` (hits pass through it, keys and assistive
//! tech leave it) and stays drawn until the transitions and animations
//! `.closing` started end or are canceled, before whatever closed it takes it
//! away. The sheet alone decides how long that is; with no exit it goes on
//! the frame after its style pass.
//!
//! ```css
//! .sheet.closing { animation: sheetOut var(--leave-sheet) linear both; }
//! ```
//!
//! Kit menus, popovers, dialogs, select lists and the palette close through
//! [`leave`]; an app's own surfaces call it where they hide or remove
//! themselves, and [`Document::cancel_exit`] where they open.

use aiden_ui::{Document, ExitTransition, NodeId};

/// Closes `node` with the exit its stylesheet gives `.closing`, then `done`
/// takes it away (hides or removes it) once the CSS transitions and
/// animations it started end or are canceled: on the frame after the style
/// pass when it starts none, at once under reduced motion or without a box.
/// Focus in `node` leaves it. Reopening cancels it through
/// [`Document::cancel_exit`].
pub fn leave(doc: &mut Document, node: NodeId, done: impl FnOnce(&mut Document) + 'static) {
	doc.exit_then(node, ExitTransition::class("closing"), done);
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, Tag};

	use super::leave;

	/// A document whose `.sheet` fades over `leave` (a CSS time) once
	/// `.closing`, with one sheet.
	fn doc(leave: &str) -> (Document, aiden_ui::NodeId) {
		let mut doc = Document::new();
		doc.add_sheet(
			"leave",
			&format!(
				".sheet {{ transition: opacity {leave} linear }} .sheet.closing {{ opacity: 0 }}"
			),
		);
		let body = doc.body();
		let sheet = doc.create(Tag::Div);
		doc.add_class(sheet, "sheet");
		doc.append(body, sheet);
		doc.update(0.0);
		(doc, sheet)
	}

	/// Runs what is due at `ms` on the document clock.
	fn at(doc: &mut Document, ms: f64) {
		doc.update(ms);
		doc.run_callbacks();
	}

	/// The sheet stays drawn, inert, for its exit and goes when it ends.
	#[test]
	fn a_declared_exit_keeps_the_node_until_it_ends() {
		let (mut doc, sheet) = doc("0.2s");
		leave(&mut doc, sheet, move |doc| doc.remove(sheet));
		assert!(doc.contains(sheet) && doc.has_class(sheet, "closing"));
		assert!(doc.attr(sheet, "inert").is_some());
		at(&mut doc, 16.0);
		at(&mut doc, 150.0);
		assert!(doc.contains(sheet), "still leaving at 150ms");
		at(&mut doc, 230.0);
		at(&mut doc, 246.0);
		assert!(!doc.contains(sheet), "gone once the exit ended");
	}

	/// Opened again while it leaves, the node is itself again and stays.
	#[test]
	fn staying_cancels_the_exit() {
		let (mut doc, sheet) = doc("200ms");
		leave(&mut doc, sheet, move |doc| doc.remove(sheet));
		doc.cancel_exit(sheet);
		assert!(!doc.is_exiting(sheet) && !doc.has_class(sheet, "closing"));
		at(&mut doc, 400.0);
		assert!(doc.contains(sheet), "the cancelled exit takes nothing away");
	}

	/// Without an exit the node goes right after the style pass, with no
	/// timer.
	#[test]
	fn no_exit_goes_after_the_style_pass() {
		let (mut doc, sheet) = doc("0s");
		leave(&mut doc, sheet, move |doc| doc.remove(sheet));
		at(&mut doc, 16.0);
		at(&mut doc, 32.0);
		assert!(!doc.contains(sheet));
	}
}
