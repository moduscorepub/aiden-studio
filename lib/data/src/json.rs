//! JSON, JSONC, JSON5 and JSON Lines, read losslessly and edited by splices.
//!
//! The parser (`read`) lexes bytes into tokens and keeps open containers on
//! an explicit stack, so any nesting depth parses in linear time without
//! recursion. Errors are recorded with spans and parsing goes on: unclosed
//! containers and strings, missing commas and colons keep every node read.
//! Edits (`splice`) copy the file's layout (`style`): indentation unit,
//! separator spacing, quote style, trailing commas and line endings.

mod read;
mod splice;
mod style;
#[cfg(test)]
mod tests;

use crate::{EditError, Format, Op, Splice, Tree};

/// Parses `text` as `format` (one of the JSON family); comments and
/// trailing commas are read in every variant, JSON5 syntax in JSON5 (and
/// read, but reported as errors, in the others).
pub fn parse(text: &str, format: Format) -> Tree {
	read::Parser::new(text, format).run()
}

/// The splices that carry out `op` (see [`crate::edit`]).
///
/// Setting a value it already holds keeps its literal as written (no
/// splices).
///
/// # Errors
///
/// As [`crate::edit`].
pub fn edit(tree: &Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
	splice::edit(tree, text, op)
}
