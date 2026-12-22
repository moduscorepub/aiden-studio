//! Disassembler blocks: panes holding a binary analysis workspace
//! (infinite-scroll disassembly, CFG graph mode, synced pseudocode, strings,
//! types, imports/exports, synchronized hex, xrefs, navigation band, and live
//! Python REPL) among the terminals.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use aiden_disasm::BackendId;

use super::{Body, Pane, Session, file::Where, hosts};

/// Primary surface shown in the main stage of a disassembler block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimaryMode {
	/// Virtualized infinite-scroll linear disassembly.
	#[default]
	Linear,
	/// Interactive CFG graph mode (basic blocks + orthogonal edges).
	Graph,
	/// Full-stage Pseudocode / decompiler view.
	Pseudo,
	/// Synchronized Hex view.
	Hex,
}

impl PrimaryMode {
	/// Display label for the header segmented control.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Linear => "Disasm",
			Self::Graph => "Graph",
			Self::Pseudo => "Pseudo",
			Self::Hex => "Hex",
		}
	}

	/// Slug for DOM attributes.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Linear => "linear",
			Self::Graph => "graph",
			Self::Pseudo => "pseudo",
			Self::Hex => "hex",
		}
	}
}

/// Companion split view shown beside the primary surface when split-sync is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitCompanion {
	/// Synchronized Pseudocode / decompiler beside Disasm/Graph.
	#[default]
	Pseudo,
	/// Synchronized Hex view beside Disasm/Graph.
	Hex,
	/// Call Graph / Xrefs Proximity Graph.
	CallGraph,
}

/// Any navigable workspace surface that can occupy either the primary or split
/// stage slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageSurface {
	/// Virtualized infinite-scroll linear disassembly.
	#[default]
	Linear,
	/// Interactive CFG graph mode (basic blocks + orthogonal edges).
	Graph,
	/// Call Graph / Xrefs Proximity Graph.
	CallGraph,
	/// Synchronized Pseudocode / decompiler view.
	Pseudo,
	/// Synchronized Hex dump view.
	Hex,
}

impl StageSurface {
	/// Every stage surface in canonical UI order.
	pub const ALL: [Self; 5] = [Self::Linear, Self::Graph, Self::CallGraph, Self::Pseudo, Self::Hex];

	/// Display label for menus and surface pickers.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Linear => "Disasm",
			Self::Graph => "Graph",
			Self::CallGraph => "Call Graph",
			Self::Pseudo => "Pseudo",
			Self::Hex => "Hex",
		}
	}

	/// Slug for DOM attributes.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Linear => "linear",
			Self::Graph => "graph",
			Self::CallGraph => "call_graph",
			Self::Pseudo => "pseudo",
			Self::Hex => "hex",
		}
	}

	/// Whether two surfaces share the same mounted DOM widget (`Graph` and
	/// `CallGraph` both render inside `view.graph.root`).
	pub const fn same_widget(self, other: Self) -> bool {
		matches!(
			(self, other),
			(Self::Linear, Self::Linear)
				| (Self::Graph | Self::CallGraph, Self::Graph | Self::CallGraph)
				| (Self::Pseudo, Self::Pseudo)
				| (Self::Hex, Self::Hex)
		)
	}

	/// Nearest legacy [`PrimaryMode`] representation.
	pub const fn to_primary_mode(self) -> PrimaryMode {
		match self {
			Self::Linear => PrimaryMode::Linear,
			Self::Graph | Self::CallGraph => PrimaryMode::Graph,
			Self::Pseudo => PrimaryMode::Pseudo,
			Self::Hex => PrimaryMode::Hex,
		}
	}

	/// Nearest legacy [`SplitCompanion`] representation, if any.
	pub const fn to_split_companion(self) -> Option<SplitCompanion> {
		match self {
			Self::Pseudo => Some(SplitCompanion::Pseudo),
			Self::Hex => Some(SplitCompanion::Hex),
			Self::CallGraph => Some(SplitCompanion::CallGraph),
			Self::Linear | Self::Graph => None,
		}
	}
}

impl From<PrimaryMode> for StageSurface {
	fn from(mode: PrimaryMode) -> Self {
		match mode {
			PrimaryMode::Linear => Self::Linear,
			PrimaryMode::Graph => Self::Graph,
			PrimaryMode::Pseudo => Self::Pseudo,
			PrimaryMode::Hex => Self::Hex,
		}
	}
}

impl From<SplitCompanion> for StageSurface {
	fn from(companion: SplitCompanion) -> Self {
		match companion {
			SplitCompanion::Pseudo => Self::Pseudo,
			SplitCompanion::Hex => Self::Hex,
			SplitCompanion::CallGraph => Self::CallGraph,
		}
	}
}

/// Workspace arrangement presets for the Disasm stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPreset {
	/// Linear disassembly + synchronized Pseudocode (horizontal split).
	Default,
	/// Linear disassembly only (maximized).
	DisasmOnly,
	/// Control-Flow Graph + synchronized Pseudocode.
	GraphPseudo,
	/// Decompiled Pseudocode only (maximized).
	PseudoOnly,
	/// Linear disassembly + synchronized Hex dump.
	DisasmHex,
	/// Control-Flow Graph only (maximized).
	GraphOnly,
	/// Synchronized Hex dump only (maximized).
	HexOnly,
}

impl LayoutPreset {
	/// All presets in menu order.
	pub const ALL: [Self; 7] = [
		Self::Default,
		Self::DisasmOnly,
		Self::GraphPseudo,
		Self::PseudoOnly,
		Self::DisasmHex,
		Self::GraphOnly,
		Self::HexOnly,
	];

	/// Display label for layout preset menus.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Default => "Default (Disasm + Pseudo)",
			Self::DisasmOnly => "Disasm Only",
			Self::GraphPseudo => "Graph + Pseudo",
			Self::PseudoOnly => "Pseudocode Only",
			Self::DisasmHex => "Disasm + Hex",
			Self::GraphOnly => "Graph Only",
			Self::HexOnly => "Hex Only",
		}
	}
}

/// Display mode of the left docked Navigator sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarMode {
	/// Full resizable sidebar with tab strip, filter, and list.
	#[default]
	Full,
	/// Compact 44px icon rail.
	Rail,
	/// Completely hidden to maximize stage width.
	Hidden,
}

/// Active tab in the left docked Navigator sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideTab {
	/// Functions list.
	#[default]
	Functions,
	/// All named addresses (functions, data, imports, exports, labels).
	Names,
	/// Strings list.
	Strings,
	/// Local types (structs, unions, enums, typedefs).
	Types,
	/// Imported symbols.
	Imports,
	/// Exported symbols / entry points.
	Exports,
	/// Segments / sections.
	Segments,
	/// User bookmarks & patched bytes.
	Bookmarks,
	/// Analysis problems list.
	Problems,
	/// Type libraries (TIL) & FLIRT signatures.
	Libs,
}

impl SideTab {
	/// All tabs in sidebar order.
	pub const ALL: [Self; 10] = [
		Self::Functions,
		Self::Names,
		Self::Strings,
		Self::Types,
		Self::Imports,
		Self::Exports,
		Self::Segments,
		Self::Bookmarks,
		Self::Problems,
		Self::Libs,
	];

	/// Short label shown in the compact tab strip.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Functions => "Funcs",
			Self::Names => "Names",
			Self::Strings => "Strings",
			Self::Types => "Types",
			Self::Imports => "Imports",
			Self::Exports => "Exports",
			Self::Segments => "Segs",
			Self::Bookmarks => "Marks",
			Self::Problems => "Problems",
			Self::Libs => "Libs",
		}
	}

	/// Slug for DOM attributes.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Functions => "functions",
			Self::Names => "names",
			Self::Strings => "strings",
			Self::Types => "types",
			Self::Imports => "imports",
			Self::Exports => "exports",
			Self::Segments => "segments",
			Self::Bookmarks => "bookmarks",
			Self::Problems => "problems",
			Self::Libs => "libs",
		}
	}
}

/// Active tab in the bottom collapsible drawer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DrawerTab {
	/// Live backend Python REPL (`exec`).
	#[default]
	Repl,
	/// Analysis log / output transcript.
	Log,
	/// Patched bytes summary.
	Patches,
	/// Expression calculator (`?`).
	Calculator,
	/// Navigation & undo mutation history.
	History,
}

impl DrawerTab {
	/// All drawer tabs in canonical order.
	pub const ALL: [Self; 5] =
		[Self::Repl, Self::Log, Self::Patches, Self::Calculator, Self::History];

	/// Display label shown on the drawer tab bar.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Repl => "Python REPL",
			Self::Log => "Output Log",
			Self::Patches => "Patched Bytes",
			Self::Calculator => "Calculator",
			Self::History => "History",
		}
	}

	/// Slug for DOM attributes.
	pub const fn code(self) -> &'static str {
		match self {
			Self::Repl => "repl",
			Self::Log => "log",
			Self::Patches => "patches",
			Self::Calculator => "calculator",
			Self::History => "history",
		}
	}
}

/// A persisted user bookmark at an effective address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
	/// Effective address.
	pub ea:   u64,
	/// Short user note.
	pub note: String,
}

/// Default left navigator sidebar width (px).
pub const DEFAULT_SIDE_WIDTH: f32 = 264.0;
/// Default primary/split ratio when the companion split is open.
pub const DEFAULT_SPLIT_RATIO: f32 = 0.55;
/// Default right inspector sheet width (px).
pub const DEFAULT_INSPECTOR_WIDTH: f32 = 296.0;
/// Default bottom drawer height (px).
pub const DEFAULT_DRAWER_HEIGHT: f32 = 190.0;

/// Session-persisted state for a binary analysis block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisasmBlock {
	/// Path to the binary or `.i64`/`.idb`/`.bndb` database.
	pub path:            PathBuf,
	/// Optional universal Mach-O slice arch (`"arm64"`, `"x86_64"`, etc.).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub slice_arch:      Option<String>,
	/// Optional explicit backend override for this block (`None` = use global
	/// preference).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub backend:         Option<BackendId>,
	/// Active primary view mode (kept synchronized with
	/// [`Self::primary_surface`]).
	#[serde(default)]
	pub mode:            PrimaryMode,
	/// Surface currently mounted in the primary stage slot.
	#[serde(default = "default_primary_surface")]
	pub primary_surface: StageSurface,
	/// Whether the synchronized companion split is visible.
	#[serde(default = "default_true")]
	pub split_open:      bool,
	/// What the companion split shows (kept synchronized with
	/// [`Self::split_surface`]).
	#[serde(default)]
	pub split_companion: SplitCompanion,
	/// Surface currently mounted in the companion split slot.
	#[serde(default = "default_split_surface")]
	pub split_surface:   StageSurface,
	/// Primary pane width/height fraction (`0.2..=0.8`) when split is open.
	#[serde(default = "default_split_ratio")]
	pub split_ratio:     f32,
	/// Whether primary and split companion panes are visually swapped
	/// (`flex-direction: row-reverse` or `column-reverse` on `.da-stage`).
	#[serde(default)]
	pub split_swapped:   bool,
	/// Whether the companion split is stacked top/bottom (`true`) instead of
	/// left/right (`false`).
	#[serde(default)]
	pub split_vertical:  bool,
	/// Active tab in the left navigator sidebar.
	#[serde(default)]
	pub side_tab:        SideTab,
	/// Whether the left navigator sidebar is collapsed to its icon rail.
	#[serde(default)]
	pub side_collapsed:  bool,
	/// Whether the left navigator sidebar is completely hidden.
	#[serde(default)]
	pub side_hidden:     bool,
	/// Left navigator width in CSS px.
	#[serde(default = "default_side_width")]
	pub side_width:      f32,
	/// Whether the right inspector sheet is open.
	#[serde(default)]
	pub inspector_open:  bool,
	/// Right inspector width in CSS px.
	#[serde(default = "default_inspector_width")]
	pub inspector_width: f32,
	/// Whether the bottom REPL / Output drawer is open.
	#[serde(default)]
	pub drawer_open:     bool,
	/// Active bottom drawer tab.
	#[serde(default)]
	pub drawer_tab:      DrawerTab,
	/// Bottom drawer height in CSS px.
	#[serde(default = "default_drawer_height")]
	pub drawer_height:   f32,
	/// Current synchronized effective address cursor.
	#[serde(default)]
	pub cursor_ea:       u64,
	/// Whether raw opcode bytes are shown in Linear Disassembly.
	#[serde(default = "default_true")]
	pub show_bytes:      bool,
	/// Whether demangled names are shown.
	#[serde(default = "default_true")]
	pub demangle:        bool,
	/// Preferred decompiler IL level (`"pseudocode"`, `"hlil"`, `"mlil"`,
	/// `"llil"`, `"microcode"`).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub il_level:        Option<String>,
	/// Saved address bookmarks.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub bookmarks:       Vec<Bookmark>,
}

const fn default_true() -> bool {
	true
}

const fn default_primary_surface() -> StageSurface {
	StageSurface::Linear
}

const fn default_split_surface() -> StageSurface {
	StageSurface::Pseudo
}

const fn default_split_ratio() -> f32 {
	DEFAULT_SPLIT_RATIO
}

const fn default_side_width() -> f32 {
	DEFAULT_SIDE_WIDTH
}

const fn default_inspector_width() -> f32 {
	DEFAULT_INSPECTOR_WIDTH
}

const fn default_drawer_height() -> f32 {
	DEFAULT_DRAWER_HEIGHT
}

impl DisasmBlock {
	/// Creates a new disassembler block targeting `path` using defaults from
	/// `settings`.
	pub fn new(
		path: PathBuf,
		slice_arch: Option<String>,
		settings: &crate::settings::disasm::DisasmSettings,
	) -> Self {
		let mode = match settings.default_view {
			crate::settings::disasm::DefaultDisasmView::Linear => PrimaryMode::Linear,
			crate::settings::disasm::DefaultDisasmView::Graph => PrimaryMode::Graph,
		};
		let primary_surface = StageSurface::from(mode);
		Self {
			path,
			slice_arch,
			backend: None,
			mode,
			primary_surface,
			split_open: settings.split_pseudocode,
			split_companion: SplitCompanion::Pseudo,
			split_surface: StageSurface::Pseudo,
			split_ratio: DEFAULT_SPLIT_RATIO,
			split_swapped: false,
			split_vertical: false,
			side_tab: SideTab::Functions,
			side_collapsed: false,
			side_hidden: false,
			side_width: DEFAULT_SIDE_WIDTH,
			inspector_open: false,
			inspector_width: DEFAULT_INSPECTOR_WIDTH,
			drawer_open: false,
			drawer_tab: DrawerTab::Repl,
			drawer_height: DEFAULT_DRAWER_HEIGHT,
			cursor_ea: 0,
			show_bytes: settings.show_bytes,
			demangle: settings.demangle_names,
			il_level: None,
			bookmarks: Vec::new(),
		}
	}

	/// Display file name for headers and tabs.
	pub fn name(&self) -> &str {
		self
			.path
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or("Binary")
	}

	/// Clamped primary pane fraction (`0.2..=0.8`) when split is open.
	pub const fn clamped_split_ratio(&self) -> f32 {
		self.split_ratio.clamp(0.2, 0.8)
	}

	/// Current left navigator sidebar display mode (`Full`, `Rail`, or
	/// `Hidden`).
	pub const fn side_mode(&self) -> SidebarMode {
		if self.side_hidden {
			SidebarMode::Hidden
		} else if self.side_collapsed {
			SidebarMode::Rail
		} else {
			SidebarMode::Full
		}
	}

	/// Applies a [`SidebarMode`] while keeping `side_collapsed` and
	/// `side_hidden` synchronized.
	pub fn set_side_mode(&mut self, mode: SidebarMode) {
		match mode {
			SidebarMode::Full => {
				self.side_collapsed = false;
				self.side_hidden = false;
			},
			SidebarMode::Rail => {
				self.side_collapsed = true;
				self.side_hidden = false;
			},
			SidebarMode::Hidden => {
				self.side_collapsed = false;
				self.side_hidden = true;
			},
		}
	}

	/// Cycles the left sidebar through `Full -> Rail -> Hidden -> Full`.
	pub fn cycle_sidebar(&mut self) {
		let next = match self.side_mode() {
			SidebarMode::Full => SidebarMode::Rail,
			SidebarMode::Rail => SidebarMode::Hidden,
			SidebarMode::Hidden => SidebarMode::Full,
		};
		self.set_side_mode(next);
	}

	/// Toggles the companion split between horizontal (left/right) and vertical
	/// (top/bottom).
	pub fn toggle_split_vertical(&mut self) {
		self.split_vertical = !self.split_vertical;
	}

	/// Sets the primary stage surface, swapping with the split surface if both
	/// slots would otherwise share the same underlying widget, and keeps legacy
	/// `mode` and `split_companion` synchronized.
	pub fn set_primary_surface(&mut self, s: StageSurface) {
		if self.split_surface.same_widget(s) {
			self.split_surface = if self.primary_surface.same_widget(s) {
				if matches!(s, StageSurface::Pseudo) {
					StageSurface::Linear
				} else {
					StageSurface::Pseudo
				}
			} else {
				self.primary_surface
			};
		}
		self.primary_surface = s;
		self.sync_legacy_modes();
	}

	/// Sets the companion split surface and opens the split, swapping with the
	/// primary surface if both slots would otherwise share the same underlying
	/// widget, and keeps legacy `mode` and `split_companion` synchronized.
	pub fn set_split_surface(&mut self, s: StageSurface) {
		self.split_open = true;
		if self.primary_surface.same_widget(s) {
			self.primary_surface = if self.split_surface.same_widget(s) {
				if matches!(s, StageSurface::Linear) {
					StageSurface::Pseudo
				} else {
					StageSurface::Linear
				}
			} else {
				self.split_surface
			};
		}
		self.split_surface = s;
		self.sync_legacy_modes();
	}

	/// Applies a named stage layout preset.
	pub fn apply_preset(&mut self, preset: LayoutPreset) {
		match preset {
			LayoutPreset::Default => {
				self.primary_surface = StageSurface::Linear;
				self.split_surface = StageSurface::Pseudo;
				self.split_open = true;
				self.split_vertical = false;
				self.split_swapped = false;
			},
			LayoutPreset::DisasmOnly => {
				self.primary_surface = StageSurface::Linear;
				self.split_open = false;
			},
			LayoutPreset::GraphPseudo => {
				self.primary_surface = StageSurface::Graph;
				self.split_surface = StageSurface::Pseudo;
				self.split_open = true;
				self.split_vertical = false;
				self.split_swapped = false;
			},
			LayoutPreset::PseudoOnly => {
				self.primary_surface = StageSurface::Pseudo;
				self.split_open = false;
			},
			LayoutPreset::DisasmHex => {
				self.primary_surface = StageSurface::Linear;
				self.split_surface = StageSurface::Hex;
				self.split_open = true;
				self.split_vertical = false;
				self.split_swapped = false;
			},
			LayoutPreset::GraphOnly => {
				self.primary_surface = StageSurface::Graph;
				self.split_open = false;
			},
			LayoutPreset::HexOnly => {
				self.primary_surface = StageSurface::Hex;
				self.split_open = false;
			},
		}
		if self.primary_surface.same_widget(self.split_surface) {
			self.split_surface = if matches!(self.primary_surface, StageSurface::Pseudo) {
				StageSurface::Linear
			} else {
				StageSurface::Pseudo
			};
		}
		self.sync_legacy_modes();
	}

	/// Synchronizes legacy `mode` and `split_companion` fields from
	/// `primary_surface` and `split_surface`.
	fn sync_legacy_modes(&mut self) {
		self.mode = self.primary_surface.to_primary_mode();
		if let Some(c) = self.split_surface.to_split_companion() {
			self.split_companion = c;
		}
	}

	/// Effective `(linear, graph, pseudo, hex)` visibility flags for the
	/// current `(primary_surface, split_open, split_surface)` layout.
	pub const fn visible_surfaces(&self) -> (bool, bool, bool, bool) {
		let p = self.primary_surface;
		if !self.split_open {
			return (
				matches!(p, StageSurface::Linear),
				matches!(p, StageSurface::Graph | StageSurface::CallGraph),
				matches!(p, StageSurface::Pseudo),
				matches!(p, StageSurface::Hex),
			);
		}
		let s = self.split_surface;
		(
			matches!(p, StageSurface::Linear) || matches!(s, StageSurface::Linear),
			matches!(p, StageSurface::Graph | StageSurface::CallGraph)
				|| matches!(s, StageSurface::Graph | StageSurface::CallGraph),
			matches!(p, StageSurface::Pseudo) || matches!(s, StageSurface::Pseudo),
			matches!(p, StageSurface::Hex) || matches!(s, StageSurface::Hex),
		)
	}
}

impl Pane {
	/// A disassembler block in `cwd`.
	pub(super) fn disasm_block(id: u64, cwd: PathBuf, block: DisasmBlock) -> Self {
		Self { body: Body::Disasm(Box::new(block)), ..Self::new(id, cwd, None) }
	}

	/// A disassembler block's state, if this pane is one.
	pub fn disasm(&self) -> Option<&DisasmBlock> {
		match &self.body {
			Body::Disasm(block) => Some(block),
			_ => None,
		}
	}

	/// A disassembler block's state, mutably.
	pub fn disasm_mut(&mut self) -> Option<&mut DisasmBlock> {
		match &mut self.body {
			Body::Disasm(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Finds an existing disassembler block on `host` in a tab already showing
	/// `path` (and `slice_arch`).
	pub fn disasm_showing(
		&self,
		host: hosts::HostId,
		path: &Path,
		slice_arch: Option<&str>,
	) -> Option<u64> {
		self
			.tabs
			.iter()
			.flat_map(super::Tab::blocks)
			.filter(|&id| hosts::host_of(id) == host)
			.find(|&id| {
				self
					.pane(id)
					.and_then(Pane::disasm)
					.is_some_and(|b| b.path == path && b.slice_arch.as_deref() == slice_arch)
			})
	}

	/// Opens a disassembler block on `host` at `how`; returns the pane id.
	pub fn open_disasm(&mut self, host: hosts::HostId, block: DisasmBlock, how: Where) -> u64 {
		let reuse = matches!(how, Where::Default | Where::Preview | Where::Replace(_));
		if reuse && let Some(id) = self.disasm_showing(host, &block.path, block.slice_arch.as_deref())
		{
			self.focus(id);
			return id;
		}
		if self.current_host() != host {
			self.switch_host(host);
		}
		let cwd = block
			.path
			.parent()
			.filter(|p| !p.as_os_str().is_empty())
			.map_or_else(|| self.start_dir(), Path::to_path_buf);
		let focus = self.focus_id();
		let id = self.id_on(host);
		self.push_pane(Pane::disasm_block(id, cwd, block));
		self.put(focus, id, how);
		id
	}
}
