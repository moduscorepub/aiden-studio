//! Text model without UI: a persistent B-tree rope, change sets,
//! selections, undo history, search, encodings, segmentation and OT
//! sequencing.
//!
//! - [`rope`]: the text, O(log n) edits and queries, O(1) snapshots.
//! - [`lines`]: line breaks (`\n`, `\r\n`, lone `\r`) and points.
//! - [`change`]: [`ChangeSet`]s (apply, invert, compose, map, transform) and
//!   [`Transaction`]s.
//! - [`selection`]: sorted, merged multi-selections.
//! - [`history`]: grouped linear undo/redo, rebased over remote edits.
//! - [`fuzzy`]: ranked fuzzy matching and highlight runs.
//! - [`segment`]: grapheme, word and line boundaries and cell widths, on
//!   strings and ropes alike.
//! - [`ot`]: server sequencing and client rebasing of concurrent changes.
//! - [`encoding`]: detection, streaming decode/encode, EOL and indentation.
//! - [`search`]: literal and regex find/replace, streamed and cancellable.
//! - [`trigger`]: completion trigger boundaries and query extraction.

pub mod change;
pub mod encoding;
pub mod fuzzy;
pub mod history;
/// Translations for text model errors and labels.
pub mod i18n;
pub mod lines;
pub mod ot;
pub mod rope;
pub mod search;
pub mod segment;
pub mod selection;
#[cfg(test)]
mod testutil;
pub mod trigger;

pub use change::{Bias, ChangeSet, Edit, EditKind, Side, Transaction};
pub use history::History;
pub use lines::Point;
pub use rope::{Builder, Rope};
pub use selection::{Selection, Selections};
