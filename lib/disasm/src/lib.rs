//! `aiden-disasm`: UI-free binary analysis and reverse-engineering engine.
//!
//! Provides:
//! - Multi-backend discovery and supervision (**IDA Pro** via `idalib`,
//!   **Ghidra 12+** via `PyGhidra` with optional auto-provisioning, and
//!   **Binary Ninja**).
//! - Content-addressed database storage compatible with `/work/pi`
//!   (`~/.omp/agent/`), advisory file locking, universal Mach-O slice
//!   extraction, and in-place `.id0` guards.
//! - Instant Tier-0 static analysis fallback (ELF, Mach-O, PE/COFF, WebAssembly
//!   headers, segments, strings, imports/exports, navigation band) so the UI
//!   renders immediately while backend workers boot and auto-analyze.
//! - Sugiyama layered DAG layout and orthogonal Manhattan edge routing for
//!   Control-Flow Graphs (CFG) and Call/Xref Proximity Graphs.

pub mod error;
pub mod layout;
pub mod ops;
pub mod static_fallback;
pub mod types;

#[cfg(native)]
pub mod binja;
#[cfg(native)]
pub mod ghidra;
#[cfg(native)]
pub mod ida;
#[cfg(native)]
pub mod store;
#[cfg(native)]
pub mod supervisor;

pub use error::{DisasmError, Result};
pub use layout::{LayoutMetrics, layout_cfg, layout_proximity};
pub use ops::{DisasmEvent, DisasmOp, DisasmReply, OpenOptions};
pub use static_fallback::{
	StaticSnapshot, analyze_static, is_executable_header, is_supported_binary, static_eval_expr,
	static_find_next, static_linear_slice, static_list_names,
};
pub use types::*;
