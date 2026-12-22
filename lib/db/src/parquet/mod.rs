//! Apache Parquet files as tables ([`crate::format::PARQUET`], module
//! `parquet`).
//!
//! `CREATE VIRTUAL TABLE trips USING parquet('trips.parquet')` makes the
//! file's top-level fields the table's columns and its rows the table's
//! rows ([`file`]), queried as [`crate::table`] describes: row groups and
//! pages that footer and page statistics rule out are skipped, `LIMIT …
//! OFFSET` seeks through the offset index, string and binary columns decode
//! as Arrow views without copying values out of their pages.
//!
//! [`register_functions`] adds `parquet_file_metadata(path)`,
//! `parquet_schema(path)`, `parquet_metadata(path)` and
//! `parquet_kv_metadata(path)`, table-valued functions over a file's footer
//! ([`meta`]).

mod file;
mod input;
mod meta;
#[cfg(test)]
mod tests;

use std::{path::Path, sync::Arc};

pub use meta::register as register_functions;

use crate::table::{Error, Table};

/// Opens the Parquet file at `path` (it takes no options).
///
/// # Errors
///
/// An option is given, or the file can't be read as Parquet.
pub fn open(path: &Path, options: &[(String, String)]) -> Result<Arc<dyn Table>, Error> {
	if let Some((name, _)) = options.first() {
		return Err(Error::Usage(aiden_i18n::tr!("table.parquet_option", name = name)));
	}
	Ok(Arc::new(file::File::open(path)?))
}
