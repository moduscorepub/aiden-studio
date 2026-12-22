//! Typed errors returned by the PDF engine.

use thiserror::Error;

/// Errors that can occur while loading, decrypting, or interpreting a PDF
/// document.
#[derive(Debug, Error)]
pub enum PdfError {
	/// The input does not contain a valid PDF header or trailer structure.
	#[error("invalid PDF: {0}")]
	InvalidPdf(String),

	/// The document is encrypted and requires a password to open.
	#[error("password required")]
	PasswordRequired,

	/// The supplied password did not match the document's user or owner
	/// password.
	#[error("incorrect password")]
	InvalidPassword,

	/// The document uses an unsupported encryption revision or algorithm.
	#[error("unsupported encryption: {0}")]
	UnsupportedEncryption(String),

	/// A requested 0-based page index or 1-based page number is out of range.
	#[error("page {0} out of range")]
	MissingPage(usize),

	/// A cross-reference table or cross-reference stream could not be parsed.
	#[error("corrupt cross-reference table: {0}")]
	CorruptXref(String),

	/// A PDF object stream or content stream failed to decode.
	#[error("stream decode failed ({filter}): {message}")]
	StreamDecode {
		/// Name of the PDF filter that failed.
		filter:  String,
		/// Diagnostic details.
		message: String,
	},

	/// A stream requested a filter that is not implemented.
	#[error("unsupported stream filter: {0}")]
	UnsupportedFilter(String),

	/// Indirect object resolution hit a cyclic reference or exceeded nesting
	/// depth.
	#[error("cyclic or overly deep object reference ({0} {1} R)")]
	ObjectLoop(u32, u16),

	/// Unexpected end of input while parsing.
	#[error("unexpected end of PDF input")]
	UnexpectedEof,

	/// An I/O error occurred while reading a PDF file.
	#[error("I/O error: {0}")]
	Io(#[from] std::io::Error),
}

/// Convenience result alias for PDF operations.
pub type Result<T> = std::result::Result<T, PdfError>;
