//! The database engine behind Aiden's database block, and the data formats
//! it opens, without a UI.
//!
//! - [`sqlite`] is the engine: connections, the schema model, queries, edits,
//!   import and export, on a worker thread. Every block runs on it, whatever it
//!   opened.
//! - [`format`] lists what a block opens: SQLite databases, and data files that
//!   open read-only as a table of an in-memory database. Opening a file goes by
//!   it ([`sqlite::conn::Conn::open`]), and so do Aiden's file routing, dialogs
//!   and file associations.
//! - `table` (native targets) turns any data file into a SQLite virtual table:
//!   query planning, statistics pruning, lazy column scans and served sorts,
//!   shared by every table format, which only reads its files.
//! - The table formats: `parquet` and [`csv`] (which also holds the CSV dialect
//!   Import CSV and Export share).
//!
//! A new data format is a module implementing `table::Table` and an entry
//! in [`format::FORMATS`].

mod i18n;

#[cfg(native)]
mod arrow_ipc;
#[cfg(native)]
mod avro;
pub mod csv;
pub mod format;
#[cfg(native)]
mod json_table;
#[cfg(native)]
mod parquet;
#[cfg(native)]
mod pcap;
#[cfg(native)]
pub(crate) mod spreadsheet;
pub mod sqlite;
#[cfg(native)]
mod subtitle;
#[cfg(native)]
mod table;
#[cfg(native)]
mod xls;
