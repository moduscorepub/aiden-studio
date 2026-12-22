//! A menu rising out of the phone's composer.
//!
//! Held, a chat's composer lists
//! its agents ([`aiden_surface::agents`]), and the list stands on the
//! composer as one body with it, as what the Dock layout opens stands on the
//! dock (`dock.css`).
//!
//! [`seat`] stands the menu on the composer's top edge, as wide as it
//! (`.pop.ph-risen`); the renderer buds it out of the composer where the
//! finger held, rests it on a neck with concave fillets, and draws it back
//! in as it closes (`-aiden-island` and `-aiden-bridge`, `phone.css`).
//! While it is drawn, closing included, the composer wears the menu's opaque
//! face, which the join needs. The selector follows the joined menu's
//! lifetime, including its closing animation.

use aiden_ui::{
	Document, NodeId,
	top_layer::{Anchor, AnchorGeometry, AnchorPlacement, AnchorSizing},
};

use super::Aiden;

/// The room the menu keeps over the composer and under the top bar (px):
/// the neck it rests on (the island's 10px) and 8px to the bar.
const ROOM: f32 = 18.0;
/// The least height a menu shorter of room than it needs scrolls in (px):
/// its title and two of a thumb's rows.
const LEAST: f32 = 120.0;
/// How far from the composer's ends the neck's middle stays (px): half the
/// neck and a fillet past the composer's 24px corner, on its flat edge.
const CLEAR: f32 = 64.0;

/// Stands menu `root`, just opened by a finger held at viewport `x` on
/// `from` (the composer), on `from`'s top edge on the phone.
///
/// As wide as it,
/// its neck under the finger but off the composer's round ends, where a
/// fillet has no flat edge to meet. Taller than the room between the top bar
/// and `from` (the keyboard up), it fills that room and scrolls (`.scroll`);
/// off the phone, or with less room than [`LEAST`], it stays where it
/// opened. Returns whether it rose.
pub fn seat(app: &mut Aiden, root: NodeId, from: NodeId, x: f32) -> bool {
	if !super::phone::on(app) || !app.ui.contains(from) {
		return false;
	}
	let bar = super::phone::top_bar(app);
	let at = app.ui.rect_now(from).raw();
	let room = at.y - app.ui.rect_now(bar).raw().bottom() - ROOM;
	if at.is_empty() || room < LEAST {
		return false;
	}
	app.ui.observe_layer_anchor(root, placed);
	app.ui.set_layer_anchor_sizing(
		root,
		Some(AnchorPlacement {
			anchor: Anchor::Point([x, at.y].into()),
			prefer: aiden_ui::placement::Side::Above,
			gap:    0.0,
			margin: ROOM,
		}),
		AnchorSizing::Joined {
			edge:     from,
			control:  None,
			ceiling:  Some(bar),
			stretch:  true,
			min_room: LEAST,
		},
	);
	true
}

fn placed(doc: &mut Document, root: NodeId, at: AnchorGeometry) {
	doc.toggle_class(root, "ph-risen", at.joined);
	doc.toggle_class(root, "scroll", at.joined);
	if at.joined {
		let x = at
			.reference
			.x
			.max(at.bounds.x + CLEAR)
			.min(at.bounds.right() - CLEAR);
		doc.style(root)
			.var("--ph-anchor", super::dock::anchor(x, at.bounds.x, at.bounds.w));
	}
}
