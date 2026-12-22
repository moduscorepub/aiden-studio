//! Plot chords: `sqlite.plot.ID` keymap actions that run in the Plot sheet
//! of the focused SQLite block (`crate::view::sqlite::plot` runs them) while
//! it shows. DB4S binds only Copy (Ctrl+C on the plot), which Aiden's ⌘C
//! already does while the chart has focus; the rest are menu and palette
//! actions without default keys.

use aiden_macros::keymap;

/// A Plot action.
#[keymap]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	/// Copy the chart as an image.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_copy_image")]
	Copy,
	/// Save the chart as PNG, JPG or SVG.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_save_as_png_jpg_or_svg")]
	Save,
	/// Fetch every row and redraw.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_load_all_data")]
	LoadAll,
	/// Fit the chart to its data again.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_reset_view")]
	Reset,
	/// Show or hide the legend.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_show_legend")]
	Legend,
	/// Stack bars instead of grouping them.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_stacked_bars")]
	Stacked,
	/// Fixed number format on the axes.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_fixed_number_format")]
	Fixed,
	/// Logarithmic X axis.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_logarithmic_scale_x")]
	LogX,
	/// Logarithmic Y axes.
	#[key(label = "files_companion.keymap_sqlite_plot.plot_logarithmic_scale_y")]
	LogY,
}
