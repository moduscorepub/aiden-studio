//! Vim editing modes, command-line prompts, and caret shapes.

/// The active command-line prompt when in [`VimMode::CommandLine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CmdPrompt {
	/// Ex command (`:`).
	Ex,
	/// Forward search (`/`).
	SearchForward,
	/// Backward search (`?`).
	SearchBackward,
}

impl CmdPrompt {
	/// Leading prompt character shown in the command bar.
	#[must_use]
	pub const fn prefix(self) -> char {
		match self {
			Self::Ex => ':',
			Self::SearchForward => '/',
			Self::SearchBackward => '?',
		}
	}
}

/// The caret shape appropriate for a Vim mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CaretKind {
	/// Block caret (`Normal`, `Visual`, `VisualLine`, `VisualBlock`).
	Block,
	/// Vertical beam (`Insert`).
	Bar,
	/// Underline (`Replace`, `OperatorPending`).
	Underline,
}

/// Active Vim editing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VimMode {
	/// Command / navigation mode.
	#[default]
	Normal,
	/// Text insertion mode.
	Insert,
	/// Characterwise visual selection (`v`).
	Visual,
	/// Linewise visual selection (`V`).
	VisualLine,
	/// Columnar visual block selection (`⌃V`).
	VisualBlock,
	/// Character overwrite mode (`R`).
	Replace,
	/// Waiting for a motion or text object after an operator (`d`, `c`, `y`,
	/// ...).
	OperatorPending,
	/// Command-line or search input (`:`, `/`, `?`).
	CommandLine(CmdPrompt),
}

impl VimMode {
	/// Short status badge text (`NORMAL`, `INSERT`, `VISUAL`, ...).
	#[must_use]
	pub const fn badge(self) -> &'static str {
		match self {
			Self::Normal => "NORMAL",
			Self::Insert => "INSERT",
			Self::Visual => "VISUAL",
			Self::VisualLine => "V-LINE",
			Self::VisualBlock => "V-BLOCK",
			Self::Replace => "REPLACE",
			Self::OperatorPending => "OPERATOR",
			Self::CommandLine(CmdPrompt::Ex) => "COMMAND",
			Self::CommandLine(CmdPrompt::SearchForward | CmdPrompt::SearchBackward) => "SEARCH",
		}
	}

	/// The caret shape for this mode.
	#[must_use]
	pub const fn caret_kind(self) -> CaretKind {
		match self {
			Self::Normal | Self::Visual | Self::VisualLine | Self::VisualBlock => CaretKind::Block,
			Self::Insert | Self::CommandLine(_) => CaretKind::Bar,
			Self::Replace | Self::OperatorPending => CaretKind::Underline,
		}
	}

	/// Whether this mode is one of the visual selection modes.
	#[must_use]
	pub const fn is_visual(self) -> bool {
		matches!(self, Self::Visual | Self::VisualLine | Self::VisualBlock)
	}
}
