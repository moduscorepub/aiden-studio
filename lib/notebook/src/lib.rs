//! The notebook engine behind Aiden's notebook block: Jupyter notebooks
//! without `IPython`.
//!
//! - [`nbformat`] models `.ipynb` files (nbformat 4) and reads and writes them
//!   byte for byte as Jupyter does.
//! - [`outputs`] accumulates a code cell's outputs as a run streams them
//!   (stream merging, `\r`/`\b` overwrites, cleared and updated displays).
//! - [`ansi`] turns ANSI-colored output into styled spans.
//! - [`html`] parses the HTML of rich outputs into a tree.
//! - [`export`] writes notebooks as Python scripts, Markdown and HTML pages.
//! - [`kernel`] runs code in a plain `python` process with the crate's own
//!   stdlib-only kernel (`IPython` syntax, magics, rich display, completion,
//!   inspection) over pipes; its request bookkeeping ([`kernel::Driver`]) and
//!   types build on every target.
//! - [`python`] finds the interpreters on this machine and probes them.
//! - [`store`] writes exports to disk.
//!
//! The kernel process, Python discovery and file writing are built on
//! process targets only (not wasm32 or iOS).

mod i18n;

pub mod ansi;
pub mod export;
pub mod html;
pub mod kernel;
pub mod media;
pub mod nbformat;
pub mod outputs;
pub mod python;
pub mod store;

#[cfg(desktop)]
pub use kernel::Kernel;
pub use nbformat::{Cell, CellKind, MimeBundle, Notebook, Output, Stream};
