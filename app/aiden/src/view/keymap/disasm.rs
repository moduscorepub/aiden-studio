//! Disassembler block chords: the `disasm.ID` keymap actions, which run in the
//! focused disassembler block (`crate::view::disasm`) and list in the palette
//! while one has focus.
//!
//! The keys follow IDA Pro muscle memory and apply while a disassembler block
//! has focus outside its text fields and floating modals; there the fields keep
//! them, and outside a disassembler block they reach whatever has focus, so the
//! single-letter keys never reach a terminal.
//!
//! | keys | action |
//! |---|---|
//! | G | jump to address |
//! | Esc, ⌥← / ⌥→ | navigate back / forward |
//! | X / ⌃X | cross-references to / from address |
//! | ⌘F, ⌥T / ⌥B / ⌥I | search text / bytes / immediate |
//! | ⌃T / ⌥C / ⌥D / ⌥U | find next / next code / next data / next unexplored |
//! | ⇧/ | expression calculator |
//! | M, ⌥M / ⌃M | toggle bookmark / jump to bookmark |
//! | N / Y | rename symbol / set C type |
//! | ⇧; / ; | comment / repeatable comment |
//! | C / D / A / ⇧8 / P / ⌥P / U | make code, data, string, array, function, edit function, undefine |
//! | ⌥Q / ⌥K | declare struct variable / function stack frame |
//! | H / Q / B / R / O / T / K / ⇧− / ⇧` | operand hex, decimal, binary, char, offset, struct offset, stack var, negate, invert |
//! | F5, ⇥ / \ | decompile function / toggle hide casts |
//! | ⌃F9 / ⌥F7 | load C header file / run script |
//! | ⌘S / ⌘Z / ⇧⌘Z (PCs: Ctrl+Y) | save database / undo / redo |
//! | Space / [ / ] | toggle graph view / sidebar / inspector |
//! | ⇧F4 / ⇧F12 / ⇧F1 / ⇧F7 | open names, strings, local types, segments |

use aiden_macros::keymap;

/// A disassembler block action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chord {
	// Navigation
	/// Jump to an address or symbol.
	#[key(text = "Jump to address…", keys = ["g"])]
	Jump,
	/// Navigate back in address history.
	#[key(text = "Navigate back", keys = ["escape", "alt+left"])]
	Back,
	/// Navigate forward in address history.
	#[key(text = "Navigate forward", keys = ["alt+right"])]
	Forward,
	/// Show cross-references to the current address.
	#[key(text = "Cross-references to…", keys = ["x"])]
	XrefsTo,
	/// Show cross-references from the current address.
	#[key(text = "Cross-references from…", keys = ["ctrl+x"])]
	XrefsFrom,
	/// Open the cross-references tree.
	#[key(text = "Cross-references tree")]
	XrefsTree,
	/// Open the call graph for the current function.
	#[key(text = "Call graph")]
	CallGraph,
	/// Jump to the binary's entry point.
	#[key(text = "Jump to entry point")]
	EntryPoint,
	/// Search for text or symbols.
	#[key(text = "Search text…", keys = ["cmd+f", "alt+t"])]
	SearchText,
	/// Search for a sequence of bytes.
	#[key(text = "Search bytes…", keys = ["alt+b"])]
	SearchBytes,
	/// Search for an immediate constant value.
	#[key(text = "Search immediate…", keys = ["alt+i"])]
	SearchImmediate,
	/// Repeat the last search.
	#[key(text = "Find next", keys = ["ctrl+t"])]
	FindNext,
	/// Find the next code item.
	#[key(text = "Find next code", keys = ["alt+c"])]
	FindNextCode,
	/// Find the next data item.
	#[key(text = "Find next data", keys = ["alt+d"])]
	FindNextData,
	/// Find the next unexplored byte.
	#[key(text = "Find next unexplored", keys = ["alt+u"])]
	FindNextUnexplored,
	/// Open the expression calculator.
	#[key(text = "Expression calculator…", keys = ["shift+/"])]
	Calculator,
	/// Add or remove a bookmark at the current address.
	#[key(text = "Toggle bookmark", keys = ["m", "alt+m"])]
	Bookmark,
	/// Jump to a bookmarked address.
	#[key(text = "Jump to bookmark…", keys = ["ctrl+m"])]
	JumpBookmark,
	// Editing & Definition
	/// Rename the symbol or local variable under the cursor.
	#[key(text = "Rename symbol…", keys = ["n"])]
	Rename,
	/// Set the C type declaration at the current address.
	#[key(text = "Set type…", keys = ["y"])]
	SetType,
	/// Edit the regular comment at the current address.
	#[key(text = "Add or edit comment…", keys = ["shift+;"])]
	Comment,
	/// Edit the repeatable comment at the current address.
	#[key(text = "Add or edit repeatable comment…", keys = [";"])]
	RepeatableComment,
	/// Add or edit anterior comment lines above the current address.
	#[key(text = "Add anterior comment…")]
	AnteriorComment,
	/// Add or edit posterior comment lines below the current address.
	#[key(text = "Add posterior comment…")]
	PosteriorComment,
	/// Convert bytes at the current address into code.
	#[key(text = "Make code", keys = ["c"])]
	MakeCode,
	/// Convert bytes at the current address into data.
	#[key(text = "Make data", keys = ["d"])]
	MakeData,
	/// Convert bytes at the current address into a string literal.
	#[key(text = "Make string", keys = ["a"])]
	MakeString,
	/// Convert the data item at the current address into an array.
	#[key(text = "Make array…", keys = ["shift+8"])]
	MakeArray,
	/// Create a function starting at the current address.
	#[key(text = "Make function", keys = ["p"])]
	MakeFunction,
	/// Edit the bounds and attributes of the current function.
	#[key(text = "Edit function…", keys = ["alt+p"])]
	EditFunction,
	/// Delete the current function definition.
	#[key(text = "Delete function")]
	DeleteFunction,
	/// Undefine the item at the current address back to raw bytes.
	#[key(text = "Undefine item", keys = ["u"])]
	Undefine,
	/// Apply a structure type at the current address.
	#[key(text = "Declare struct variable…", keys = ["alt+q"])]
	DeclareStructVar,
	/// Open the current function's stack frame layout.
	#[key(text = "View stack frame", keys = ["alt+k"])]
	StackFrame,
	/// Format the selected operand as hexadecimal.
	#[key(text = "Operand as hexadecimal", keys = ["h"])]
	OpHex,
	/// Format the selected operand as decimal.
	#[key(text = "Operand as decimal", keys = ["q"])]
	OpDecimal,
	/// Format the selected operand as binary.
	#[key(text = "Operand as binary", keys = ["b"])]
	OpBinary,
	/// Format the selected operand as a character constant.
	#[key(text = "Operand as character", keys = ["r"])]
	OpChar,
	/// Format the selected operand as an address offset.
	#[key(text = "Operand as offset", keys = ["o"])]
	OpOffset,
	/// Format the selected operand as a structure field offset.
	#[key(text = "Operand as struct offset…", keys = ["t"])]
	OpStructOffset,
	/// Format the selected operand as an enumeration constant.
	#[key(text = "Operand as enum…")]
	OpEnum,
	/// Format the selected operand as a stack variable reference.
	#[key(text = "Operand as stack variable", keys = ["k"])]
	OpStackVar,
	/// Negate the sign of the selected operand.
	#[key(text = "Negate operand", keys = ["shift+-"])]
	OpNegate,
	/// Bitwise-invert the selected operand.
	#[key(text = "Invert operand bits", keys = ["shift+`"])]
	OpInvert,
	// Decompiler
	/// Decompile the current function into pseudocode.
	#[key(text = "Decompile function", keys = ["f5", "tab"])]
	Decompile,
	/// Show or hide type casts in the decompiler output.
	#[key(text = "Toggle hide casts", keys = ["\\"])]
	ToggleHideCasts,
	/// Map a local variable to another variable in the decompiler.
	#[key(text = "Map local variable…")]
	MapLvar,
	/// Reset decompiler state and re-decompile the current function.
	#[key(text = "Reset decompiler")]
	ResetDecompiler,
	/// Copy pseudocode comments back to the disassembly listing.
	#[key(text = "Copy pseudocode comments to disassembly")]
	CopyPseudoComments,
	// Patching & Analysis
	/// Patch raw bytes at the current address.
	#[key(text = "Patch bytes…")]
	PatchBytes,
	/// Assemble an instruction at the current address.
	#[key(text = "Assemble instruction…")]
	Assemble,
	/// Revert patched bytes at the current address to their original values.
	#[key(text = "Revert patched bytes")]
	RevertPatch,
	/// Open the patched bytes drawer.
	#[key(text = "Show patched bytes")]
	PatchedBytes,
	/// Rebase the program to a new base address.
	#[key(text = "Rebase program…")]
	RebaseProgram,
	/// Re-run auto-analysis across the binary.
	#[key(text = "Reanalyze program")]
	Reanalyze,
	/// Parse a C header file into local types.
	#[key(text = "Load C header file…", keys = ["ctrl+f9"])]
	LoadHeader,
	/// Export the disassembly, pseudocode, or patched binary to a file.
	#[key(text = "Export file…")]
	ExportFile,
	/// Run a Python analysis script.
	#[key(text = "Run script…", keys = ["alt+f7"])]
	RunScript,
	/// Save the analysis database.
	#[key(text = "Save database", keys = ["cmd+s"])]
	Save,
	/// Undo the last analysis mutation.
	#[key(text = "Undo disassembler action", keys = ["cmd+z"])]
	Undo,
	/// Redo the last undone analysis mutation.
	#[key(text = "Redo disassembler action", keys = ["apple:shift+cmd+z", "pc:ctrl+y"])]
	Redo,
	// View & Layout
	/// Switch between linear disassembly and control-flow graph view.
	#[key(text = "Toggle graph view", keys = ["space"])]
	ToggleGraph,
	/// Open or close the synchronized split companion pane.
	#[key(text = "Toggle split pane")]
	ToggleSplit,
	/// Switch the split companion between horizontal and vertical layout.
	#[key(text = "Toggle split direction")]
	ToggleSplitDirection,
	/// Swap the primary and companion split panes.
	#[key(text = "Swap split panes")]
	SwapPanes,
	/// Show or hide the left navigator sidebar.
	#[key(text = "Toggle navigator sidebar", keys = ["["])]
	ToggleSidebar,
	/// Show or hide the right EA inspector sheet.
	#[key(text = "Toggle inspector sheet", keys = ["]"])]
	ToggleInspector,
	/// Show or hide the bottom Python REPL drawer.
	#[key(text = "Toggle Python REPL")]
	ToggleRepl,
	/// Switch the primary surface to Linear disassembly.
	#[key(text = "Show linear disassembly")]
	ShowLinear,
	/// Switch the primary surface to Control-Flow Graph.
	#[key(text = "Show control-flow graph")]
	ShowGraph,
	/// Switch the primary surface to Pseudocode.
	#[key(text = "Show pseudocode")]
	ShowPseudo,
	/// Switch the primary surface to Hex dump.
	#[key(text = "Show hex dump")]
	ShowHex,
	/// Open the Names / Functions navigator tab.
	#[key(text = "Open names", keys = ["shift+f4"])]
	OpenNames,
	/// Open the Strings navigator tab.
	#[key(text = "Open strings", keys = ["shift+f12"])]
	OpenStrings,
	/// Open the Local Types navigator tab.
	#[key(text = "Open local types", keys = ["shift+f1"])]
	OpenTypes,
	/// Open the Segments navigator tab.
	#[key(text = "Open segments", keys = ["shift+f7"])]
	OpenSegments,
	/// Open the Analysis Problems list.
	#[key(text = "Open problems")]
	OpenProblems,
}

impl Chord {
	/// Whether the action is destructive and styled as dangerous in the palette.
	pub const fn is_danger(self) -> bool {
		matches!(
			self,
			Self::Undefine | Self::DeleteFunction | Self::RevertPatch | Self::RebaseProgram
		)
	}
}
