//! Shaped glyph capture and inspection: what a subtree's text paints, glyph
//! by glyph, without a node per character.
//!
//! [`Document::capture_glyphs`] records every shaped cluster under a node
//! with its glyphs, fonts, resolved paint and position in the capture
//! anchor's local px, so effects can keep drawing old text after it changed
//! or map shaped slots back to source text. Indices follow shaped glyph
//! paint order (lines top-to-bottom, runs in visual bidi order), not Unicode
//! scalar indices; a ligature, combining sequence or emoji cluster is one
//! cluster, and newlines and collapsed whitespace have none.

use std::{ops::Range, rc::Rc};

use aiden_hash::HashMap;

use crate::{Document, NodeId, gfx, layout, text};

/// One shaped glyph slot, returned by [`Document::glyph_info`].
#[derive(Clone, Debug)]
pub struct GlyphInfo {
	/// Source text node (or generated-content element).
	pub node:     NodeId,
	/// UTF-8 source bytes covered by the complete shaping cluster.
	pub source:   Range<usize>,
	/// Cluster index in visual paint order; equal for all its glyphs.
	pub cluster:  usize,
	/// Baseline origin in the capture anchor's local CSS pixels.
	pub position: gfx::Vec2,
}

/// The shaped clusters a subtree's text paints ([`Document::capture_glyphs`]).
#[derive(Clone, Debug)]
pub struct GlyphSnapshot {
	/// The box whose local px the positions are in: the target when it has a
	/// box, else the IFC root holding its text.
	pub anchor:   NodeId,
	/// Clusters in visual paint order.
	pub clusters: Vec<GlyphCluster>,
	/// Cluster index by `(span, cluster)`: the text node (or text-holding
	/// element) and the source byte offset its shaper reported.
	pub lookup:   HashMap<(NodeId, u32), usize>,
	/// How many glyphs the clusters hold.
	pub len:      usize,
}

/// One shaping cluster of a [`GlyphSnapshot`], with its old paint and font
/// instances. Atlas keys are not held: a redraw rasterizes at the current
/// layer's scale.
#[derive(Clone, Debug)]
pub struct GlyphCluster {
	/// Source text node (or text-holding element).
	pub node:   NodeId,
	/// UTF-8 source bytes the cluster covers.
	pub source: Range<usize>,
	/// The source text it covers.
	pub text:   String,
	/// Index of its first glyph among the snapshot's glyphs.
	pub first:  usize,
	/// Its glyphs, in paint order.
	pub glyphs: Vec<CapturedGlyph>,
}

/// One glyph of a [`GlyphCluster`] as it painted.
#[derive(Clone, Debug)]
pub struct CapturedGlyph {
	/// The shaped glyph.
	pub glyph:        text::PlacedGlyph,
	/// Its font instance.
	pub font:         u32,
	/// Its font size in CSS px.
	pub size:         f32,
	/// Baseline origin in the anchor's local CSS px.
	pub at:           gfx::Vec2,
	/// Whether the glyph turns clockwise about its origin.
	pub sideways:     bool,
	/// Coverage mask its span painted with.
	pub mask:         text::GlyphMask,
	/// Pen snapping its span painted with.
	pub text_snap:    text::TextSnap,
	/// Its span's resolved text paint.
	pub paint:        Rc<gfx::Paint>,
	/// Where its paint lies relative to the anchor, when the anchor moved
	/// since the capture.
	pub paint_offset: gfx::Vec2,
	/// Its presentation effect; the identity when captured.
	pub effect:       gfx::GlyphEffect,
}

impl Document {
	/// Captures the shaped clusters and resolved paints of `target`'s text
	/// (descendants' included) as laid out now; flush first for current
	/// layout. Raw font and glyph ids are kept, not scale-specific atlas
	/// bitmaps.
	pub fn capture_glyphs(&mut self, target: NodeId) -> GlyphSnapshot {
		crate::paint::text::capture_glyphs(self, target)
	}

	/// Shaped glyph slots for `node`'s text descendants, after flushing layout.
	/// This is an inspection API; it allocates only when explicitly requested.
	pub fn glyph_info(&mut self, node: NodeId) -> Vec<GlyphInfo> {
		if !self.contains(node) {
			return Vec::new();
		}
		self.flush();
		let snapshot = self.capture_glyphs(node);
		let mut out = Vec::with_capacity(snapshot.len);
		for (cluster, item) in snapshot.clusters.iter().enumerate() {
			for glyph in &item.glyphs {
				out.push(GlyphInfo {
					node: item.node,
					source: item.source.clone(),
					cluster,
					position: glyph.at,
				});
			}
		}
		out
	}

	/// The box around the pixels `node`'s text draws, in the capture anchor's
	/// local px ([`Self::glyph_info`]'s space; window px under a `zoom`, as
	/// [`Self::box_size`] is): where its glyphs put ink,
	/// color glyphs' transparent margins left out ([`text::FontSystem::ink`]).
	/// `None` without ink. Lays out first; each glyph is measured once.
	pub fn glyph_ink(&mut self, node: NodeId) -> Option<gfx::Rect> {
		if !self.contains(node) {
			return None;
		}
		self.flush();
		let snapshot = self.capture_glyphs(node);
		let mut ink: Option<gfx::Rect> = None;
		for glyph in snapshot.clusters.iter().flat_map(|c| &c.glyphs) {
			let Some(glyph_ink) = self.fonts.ink(glyph.font, glyph.glyph.glyph) else {
				continue;
			};
			let s = glyph.size;
			let r = if glyph.sideways {
				gfx::Rect::new(
					-glyph_ink.bottom() * s,
					glyph_ink.x * s,
					glyph_ink.h * s,
					glyph_ink.w * s,
				)
			} else {
				gfx::Rect::new(glyph_ink.x * s, glyph_ink.y * s, glyph_ink.w * s, glyph_ink.h * s)
			} + glyph.at;
			ink = Some(ink.map_or(r, |i| i.union(&r)));
		}
		ink
	}

	/// `node`'s layout origin in document coordinates, excluding CSS
	/// transforms (the scene applies those) and including its ancestors'
	/// painted scroll offsets.
	pub fn layout_origin(&self, node: NodeId) -> gfx::Vec2 {
		let mut position = gfx::Vec2::ZERO;
		let mut at = Some(node);
		while let Some(id) = at {
			let n = self.node(id);
			position.x += n.layout.x;
			position.y += n.layout.y;
			at = layout::layout_parent(self, id);
			if let Some(parent) = at {
				let scroll = self.node(parent).painted_scroll(self.scale);
				position -= scroll;
			}
		}
		position
	}

	/// Where `node`'s scrolled content coordinates start in document
	/// coordinates: its [`Self::layout_origin`] less its own painted scroll.
	pub fn content_origin(&self, node: NodeId) -> gfx::Vec2 {
		let at = self.layout_origin(node);
		let scroll = self.node(node).painted_scroll(self.scale);
		at - scroll
	}

	/// `holder`'s [`Self::content_origin`] in `anchor`'s: what turns
	/// `holder`'s local px into `anchor`'s, as captures place glyphs.
	pub fn relative_origin(&self, holder: NodeId, anchor: NodeId) -> gfx::Vec2 {
		let holder_at = self.content_origin(holder);
		let anchor_at = self.content_origin(anchor);
		holder_at - anchor_at
	}
}
