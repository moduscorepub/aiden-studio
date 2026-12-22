//! Top-layer presentation and anchoring of instance nodes on the engine's
//! layer stack: tier, input/focus trap, opening focus and its return, and a
//! placement next to another node of the same instance.

use serde::{Deserialize, Serialize};
use aiden_ui::{
	Document, NodeId, PxRect,
	gfx::{Rect, Vec2},
	placement::{Overflow, Side},
	top_layer::{Anchor, AnchorPlacement, AnchorSizing, InputTrap, LayerTier},
};

/// How a node is presented.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layering {
	/// `modal`, `sheet`, `menu`, `popover`, `tooltip` or `hidden`.
	pub tier:  String,
	/// `modal` (pointer, focus and keyboard stay inside), `stage` (over the
	/// stage only) or `none`; empty takes the tier's default.
	pub trap:  String,
	/// Instance key focused when the layer opens; focus returns to the opener
	/// when it closes.
	pub focus: String,
}

/// Placement relative to an instance node, in CSS px.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchoring {
	/// Key of the reference node.
	pub target:  String,
	/// `below` (default) or `above`; the engine flips when it does not fit.
	pub side:    String,
	/// Space between reference and box.
	pub gap:     i16,
	/// Space kept from the viewport edges.
	pub margin:  i16,
	/// `fit` (default), `fixed`, `centered` or `menu`.
	pub sizing:  String,
	/// A point (`[x, y, 0, 0]`) or rectangle in the target's border box; none
	/// anchors the whole box.
	pub focal:   Option<[i32; 4]>,
	/// Offset of the positioned box after projection.
	pub offset:  [i32; 2],
	/// Close on a press outside the box and the target (light dismiss).
	pub dismiss: bool,
}

pub(super) fn layer(
	doc: &mut Document,
	n: NodeId,
	spec: &Layering,
	focus: Option<NodeId>,
) -> Result<(), String> {
	let (tier, default) = match spec.tier.as_str() {
		"modal" => (LayerTier::Modal, InputTrap::Modal),
		"sheet" => (LayerTier::Sheet, InputTrap::OverStage),
		"menu" => (LayerTier::Menu, InputTrap::OverStage),
		"popover" => (LayerTier::Popover, InputTrap::OverStage),
		"tooltip" => (LayerTier::Tooltip, InputTrap::None),
		"hidden" => {
			// Out of the top layer and out of the flow too: a node that was
			// never shown (a hover tooltip at rest) is not drawn in place.
			// Showing it again removes the attribute.
			doc.hide_top_layer(n);
			doc.set_attr(n, "hidden", true);
			return Ok(());
		},
		_ => return Err("unknown layer tier".into()),
	};
	let trap = match spec.trap.as_str() {
		"" => default,
		"modal" => InputTrap::Modal,
		"stage" => InputTrap::OverStage,
		"none" => InputTrap::None,
		_ => return Err("unknown layer trap".into()),
	};
	let opener = doc.focused();
	doc.show_top_layer(n, tier, trap);
	if let Some(f) = focus {
		if !doc.inclusive_ancestors(f).any(|a| a == n) {
			return Err("layer focus must be inside the layer".into());
		}
		doc.set_layer_return_focus(
			n,
			opener.filter(|&o| !doc.inclusive_ancestors(o).any(|a| a == n)),
		);
		doc.focus(f);
	}
	Ok(())
}

pub(super) fn anchor(
	doc: &mut Document,
	n: NodeId,
	a: NodeId,
	spec: &Anchoring,
) -> Result<(), String> {
	let prefer = match spec.side.as_str() {
		"" | "below" => Side::Below,
		"above" => Side::Above,
		"left" => Side::Left,
		"right" => Side::Right,
		_ => return Err("unknown anchor side".into()),
	};
	let sizing = match spec.sizing.as_str() {
		"" | "fit" => AnchorSizing::Fit,
		"fixed" => AnchorSizing::Fixed(Overflow::Flip),
		"centered" => AnchorSizing::Centered(Overflow::Flip),
		"menu" => AnchorSizing::Menu { min_room: 120.0 },
		_ => return Err("unknown anchor sizing".into()),
	};
	let offset = Vec2::new(spec.offset[0] as f32, spec.offset[1] as f32);
	let anchor = match spec.focal {
		None if offset == Vec2::ZERO => Anchor::Node(a),
		// The whole laid-out border box, followed through its transforms by
		// the layout pass (no forced layout here).
		None => Anchor::Local {
			node: a,
			rect: PxRect::new(Rect::from_origin_size(Vec2::ZERO, doc.box_size(a))),
			offset,
		},
		Some([x, y, w, h]) => {
			if w < 0 || h < 0 {
				return Err("invalid anchor rectangle".into());
			}
			Anchor::Local {
				node: a,
				rect: PxRect::new(Rect::new(x as f32, y as f32, w as f32, h as f32)),
				offset,
			}
		},
	};
	let placement =
		AnchorPlacement { anchor, prefer, gap: f32::from(spec.gap), margin: f32::from(spec.margin) };
	doc.set_layer_anchor_sizing(n, Some(placement), sizing);
	if spec.dismiss {
		doc.set_layer_light_dismiss(n, Some(a));
	}
	Ok(())
}
