//! Preferences for Aiden's binary analysis / disassembler workspace
//! (`Settings › Disassembler`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use aiden_disasm::{BackendChoice, BackendConfig};
use aiden_settings::settings;

/// Default primary view when opening an executable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultDisasmView {
	/// Infinite-scroll linear disassembly.
	#[default]
	Linear,
	/// Control-flow graph mode.
	Graph,
}

impl DefaultDisasmView {
	/// All view choices in UI order.
	pub const ALL: [Self; 2] = [Self::Linear, Self::Graph];

	/// Display label.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Linear => "Linear",
			Self::Graph => "Graph",
		}
	}
}

/// Settings for binary analysis blocks (`Settings › Disassembler`).
#[settings]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisasmSettings {
	/// Open executables and `.i64`/`.idb`/`.bndb` databases in the native
	/// Disassembler workspace on click (quick preview/glimpse stays on the
	/// instant metadata card).
	pub open_executables:      bool = true,
	/// Active backend preference (`auto`, `ida`, `ghidra`, `binja`,
	/// `static_only`).
	pub backend:               BackendChoice = BackendChoice::Auto,
	/// Explicit IDA Pro install directory (`libidalib.*`). Empty = auto-detect.
	pub ida_install_dir:       String,
	/// Explicit Python interpreter for IDA (`idapro` + `ida_domain`). Empty =
	/// auto-detect.
	pub ida_python:            String,
	/// Explicit Ghidra 12+ install directory. Empty = auto-detect / provision.
	pub ghidra_install_dir:    String,
	/// Allow automatic provisioning of Ghidra + JDK + PyGhidra when no IDA is
	/// found.
	pub auto_provision_ghidra: bool = true,
	/// Explicit Binary Ninja install directory or `.app` bundle. Empty =
	/// auto-detect.
	pub binja_install_dir:     String,
	/// Explicit Python interpreter for Binary Ninja. Empty = auto-detect.
	pub binja_python:          String,
	/// Share the managed database store with `omp`/`pi` (`~/.omp/agent/`).
	/// When false, stores databases under Aiden's own app data directory.
	pub share_agent_store:     bool = true,
	/// Optional explicit override for the managed database store directory.
	pub store_dir:             String,
	/// Default disassembly surface when opening a binary.
	pub default_view:          DefaultDisasmView = DefaultDisasmView::Linear,
	/// Open synchronized Pseudocode beside Disassembly by default on wide panes.
	pub split_pseudocode:      bool = true,
	/// Show raw opcode bytes column in Linear Disassembly.
	pub show_bytes:            bool = true,
	/// Show demangled C++/Rust/Swift symbol names when available.
	pub demangle_names:        bool = true,
}

impl DisasmSettings {
	/// Builds a [`BackendConfig`] for `aiden-disasm` from these preferences.
	pub fn backend_config(&self) -> BackendConfig {
		let opt_path = |s: &str| {
			let t = s.trim();
			(!t.is_empty()).then(|| PathBuf::from(t))
		};
		let store_root = opt_path(&self.store_dir).or_else(|| {
			if self.share_agent_store {
				None // `aiden_disasm::store::default_store_root()` uses ~/.omp/agent
			} else {
				#[cfg(native)]
				{
					crate::settings::config_dir().map(|dir| dir.join("disasm"))
				}
				#[cfg(not(native))]
				{
					None
				}
			}
		});
		BackendConfig {
			choice: self.backend,
			ida_install_dir: opt_path(&self.ida_install_dir),
			ida_python: opt_path(&self.ida_python),
			ghidra_install_dir: opt_path(&self.ghidra_install_dir),
			binja_install_dir: opt_path(&self.binja_install_dir),
			binja_python: opt_path(&self.binja_python),
			store_root,
			auto_provision_ghidra: self.auto_provision_ghidra,
		}
	}
}
