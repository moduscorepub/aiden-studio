//! Notebook blocks' preferences (Settings › Notebooks): the kernel's
//! interpreter and start, running, editing, outputs and saving.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use aiden_settings::settings;

/// The longest autosave interval (s).
pub const MAX_AUTOSAVE_SECS: u32 = 3600;

/// The most lines an output shows before it scrolls.
pub const MAX_SCROLL_OUTPUTS_LINES: u32 = 10_000;

/// How the kernel renders matplotlib figures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FigureFormat {
	/// PNG at the figure's DPI.
	Png,
	/// PNG at twice the DPI, shown at half size (sharp on Retina screens).
	#[default]
	Retina,
	/// Vector SVG.
	Svg,
}

impl FigureFormat {
	/// Every format, in the segmented control's order.
	pub const ALL: [Self; 3] = [Self::Png, Self::Retina, Self::Svg];

	/// Its label.
	pub const fn label(self) -> &'static str {
		match self {
			Self::Png => "PNG",
			Self::Retina => "Retina",
			Self::Svg => "SVG",
		}
	}

	/// The display text in the active locale.
	pub fn localized_label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Png => aiden_i18n::tr!("core.settings_figure_format_label.png"),
			Self::Retina => aiden_i18n::tr!("core.settings_figure_format_label.retina"),
			Self::Svg => aiden_i18n::tr!("core.settings_figure_format_label.svg"),
		}
	}
}

/// The notebook block's preferences (Settings › Notebooks).
#[settings]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotebookSettings {
	/// The interpreter kernels run (`None`: the automatic choice — the
	/// notebook folder's virtual environment, the active one, else
	/// `python3` on the path).
	pub python:                Option<PathBuf>,
	/// Start the kernel as soon as a notebook opens, not on its first run
	/// (default off).
	pub start_on_open:         bool,
	/// An error stops the cells queued after it (default on).
	pub stop_on_error:         bool = true,
	/// Ask before restarting the kernel (default on).
	pub ask_restart:           bool = true,
	/// Save every this many seconds while there are changes (default 120;
	/// 0: never), up to [`MAX_AUTOSAVE_SECS`].
	pub autosave_secs:         u32 = 120,
	/// Record `metadata.execution` timestamps in cells (default off).
	pub record_timing:         bool,
	/// Code cells show line numbers (default off).
	pub line_numbers:          bool,
	/// Code cells wrap long lines (default off; markdown cells always
	/// wrap).
	pub wrap_code:             bool,
	/// Completions pop up while typing, not only on Tab (default off).
	pub complete_while_typing: bool,
	/// Outputs longer than this many lines scroll (default 100; 0: never),
	/// up to [`MAX_SCROLL_OUTPUTS_LINES`].
	pub scroll_outputs_lines:  u32 = 100,
	/// How figures render (default Retina).
	pub figure_format:         FigureFormat,
	/// HTML and JavaScript outputs that carry scripts run in a web view
	/// (default on); off, they render statically.
	pub interactive_html:      bool = true,
}

impl NotebookSettings {
	/// Keeps hand-edited values in range.
	pub fn clamp(&mut self) {
		self.autosave_secs = self.autosave_secs.min(MAX_AUTOSAVE_SECS);
		self.scroll_outputs_lines = self.scroll_outputs_lines.min(MAX_SCROLL_OUTPUTS_LINES);
		if self.python.as_ref().is_some_and(|p| p.is_empty()) {
			self.python = None;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{FigureFormat, NotebookSettings};

	#[test]
	fn partial_settings_keep_the_other_defaults_and_clamp() {
		let mut s: NotebookSettings =
			serde_json::from_str(r#"{"figure_format":"svg","autosave_secs":99999,"python":""}"#)
				.expect("parse");
		s.clamp();
		assert_eq!(s.figure_format, FigureFormat::Svg);
		assert_eq!(s.autosave_secs, super::MAX_AUTOSAVE_SECS);
		assert_eq!(s.python, None, "an empty path means the automatic choice");
		assert_eq!(NotebookSettings { figure_format: FigureFormat::Retina, ..s }, NotebookSettings {
			autosave_secs: super::MAX_AUTOSAVE_SECS,
			..NotebookSettings::default()
		});
	}
}
