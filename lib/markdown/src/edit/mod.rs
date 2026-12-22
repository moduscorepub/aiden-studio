//! The rich Markdown editor: a document model and editing
//! algorithms, over Markdown's own node and mark
//! vocabulary.
//!
//! A document is an immutable tree of [`Node`]s: blocks (paragraphs,
//! headings, lists, quotes, code) holding inline content (text with
//! [`Mark`]s such as strong or a link, and inline atoms such as images).
//! What may contain what is the [`schema`](mod@model::schema): every node type
//! has a content expression compiled to an automaton ([`ContentMatch`]), so
//! edits can tell whether a result is valid and what to insert or wrap to make
//! it so.
//!
//! A position is an integer counting one token for every
//! node boundary and one per byte of text (so a caret is a byte offset of
//! the text it sits in). [`Node::resolve`] turns one into a
//! [`ResolvedPos`] (the path of ancestors down to it), and [`Node::replace`]
//! splices a [`Slice`] (a cut-out piece with open sides) between two of
//! them.

pub mod commands;
pub mod editor;
pub mod keymap;
pub mod model;
pub mod rules;
pub mod source;
pub mod state;
pub mod transform;
pub mod view;

#[cfg(test)]
pub(crate) mod builder;

pub use self::{
	commands::{Command, Cx, Dir, Layout},
	editor::{Editor, EditorEvent, Output, Preedit, Trigger, TriggerRange, TriggerStart},
	model::{
		Attrs, ContentMatch, Fence, Fragment, Image, Mark, MarkAttrs, MarkSet, MarkType, Node,
		NodeRange, NodeType, ReplaceError, ResolvedPos, Slice, schema,
	},
	state::{EditorState, Selection, Transaction},
};
