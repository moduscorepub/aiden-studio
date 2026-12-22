//! INI (and its relatives), Java properties and dotenv, read losslessly and
//! edited by splices.
//!
//! INI files hold `[section]` headers (git's `[remote "origin"]` named as
//! written between the brackets) over `key = value` or `key: value` lines;
//! keys before the first header belong to the root. Properties files hold
//! `key=value`, `key: value` or `key value` lines with backslash escapes;
//! dotenv files `KEY=value` lines, `export` and quotes allowed. Every value
//! is a [`crate::Value::Str`], unquoted and unescaped; repeated keys stay
//! separate members.

mod edit;
mod parse;
#[cfg(test)]
mod tests;

use crate::{EditError, Format, Op, Splice, Tree};

/// Parses `text` as `format` ([`Format::Ini`], [`Format::Properties`] or
/// [`Format::Env`]).
pub fn parse(text: &str, format: Format) -> Tree {
	parse::parse(text, format)
}

/// The splices that carry out `op` (see [`crate::edit`]).
///
/// # Errors
///
/// As [`crate::edit`].
pub fn edit(tree: &Tree, text: &str, op: &Op<'_>) -> Result<Vec<Splice>, EditError> {
	edit::edit(tree, text, op)
}
