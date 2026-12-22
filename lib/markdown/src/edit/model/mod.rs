//! The document model: schema, nodes, marks, positions and replacement.
//!
//! A port of `prosemirror-model` over a fixed schema (Markdown's blocks,
//! inlines and marks). Nodes are immutable and share structure: an edit
//! builds new nodes along the changed path and reuses every other subtree.

mod attrs;
mod content;
mod fragment;
mod mark;
mod node;
mod replace;
mod resolve;
pub mod schema;
#[cfg(test)]
mod tests;

pub use self::{
	attrs::{Attrs, Fence, Image},
	content::ContentMatch,
	fragment::Fragment,
	mark::{Mark, MarkAttrs, MarkSet},
	node::Node,
	replace::{ReplaceError, Slice},
	resolve::{NodeRange, ResolvedPos},
	schema::{MarkType, NodeType, schema},
};
