//! Domain error types for `aiden-disasm`.

use std::path::PathBuf;

/// Errors returned by binary analysis backends, database storage, and worker
/// RPCs.
#[derive(Debug, thiserror::Error)]
pub enum DisasmError {
	/// No usable disassembler backend is installed or configured.
	#[error("disassembler backend unavailable: {0}")]
	Unavailable(String),

	/// The requested file is not a supported executable or disassembler
	/// database.
	#[error("unsupported binary format: {0}")]
	UnsupportedFormat(PathBuf),

	/// A universal (fat) Mach-O slice request did not match any available slice.
	#[error("architecture slice {arch:?} not found (available: {available})")]
	UnknownSlice {
		/// Requested slice name.
		arch:      String,
		/// Comma-separated list of available slice names.
		available: String,
	},

	/// An in-place database is currently open in its native GUI (e.g. unpacked
	/// `.id0` present).
	#[error("{path} appears open in {backend} ({reason}); close it there first")]
	DatabaseBusy {
		/// Path to the database.
		path:    PathBuf,
		/// Backend label (e.g. `"IDA"`).
		backend: String,
		/// Human-readable lock / unpacked-file reason.
		reason:  String,
	},

	/// Failed to acquire the per-database filesystem lock.
	#[error("could not lock database {path}: {message}")]
	LockFailed {
		/// Lock file path.
		path:    PathBuf,
		/// Failure detail.
		message: String,
	},

	/// Worker process failed to launch, authenticate, or stay connected.
	#[error("worker process error: {0}")]
	Worker(String),

	/// The worker returned a structured RPC error.
	#[error("{kind}: {message}")]
	Rpc {
		/// Exception or error class reported by the worker.
		kind:    String,
		/// Error message from the worker.
		message: String,
	},

	/// Request was cancelled or timed out.
	#[error("operation cancelled: {0}")]
	Cancelled(String),

	/// Invalid address, symbol, or parameter.
	#[error("invalid argument: {0}")]
	InvalidArgument(String),

	/// Underlying I/O error.
	#[error("I/O error: {0}")]
	Io(#[from] std::io::Error),

	/// Serialization or protocol framing error.
	#[error("protocol JSON error: {0}")]
	Json(#[from] serde_json::Error),
}

/// Convenience result alias for `aiden-disasm`.
pub type Result<T> = std::result::Result<T, DisasmError>;
