//! How a task-manager block writes its amounts: sizes, rates, shares and ages,
//! short enough for a table cell.

use aiden_i18n::tr;
/// Binary size steps and their names.
const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// `bytes` in the largest unit that keeps it at least 1 (`512 KB`,
/// `1.4 GB`): one decimal below 10, none above.
pub fn size(bytes: u64) -> String {
	#[expect(clippy::cast_precision_loss, reason = "sizes shown to one decimal")]
	let mut value = bytes as f64;
	let mut unit = 0;
	while value >= 1024.0 && unit + 1 < UNITS.len() {
		value /= 1024.0;
		unit += 1;
	}
	if unit == 0 {
		return tr!("widgets.procs_units.b", bytes = aiden_i18n::Arg::display(&bytes));
	}
	if value < 10.0 {
		format!("{value:.1} {}", UNITS[unit])
	} else {
		format!("{value:.0} {}", UNITS[unit])
	}
}

/// A per-second amount of bytes (`1.2 MB/s`); nothing moving is empty.
pub fn rate(bytes: u64) -> String {
	if bytes == 0 {
		return String::new();
	}
	tr!("widgets.procs_units.s", value = aiden_i18n::Arg::display(&(size(bytes))))
}

/// A share in percent, as process monitors print it: one decimal
/// (`0.0`, `12.5`, `340.2`).
pub fn share(percent: f32) -> String {
	format!("{:.1}", percent.max(0.0))
}

#[cfg(test)]
mod tests {
	use super::{rate, share, size};

	#[test]
	fn sizes_step_up_at_each_unit_and_keep_a_decimal_only_below_ten() {
		assert_eq!(size(0), "0 B");
		assert_eq!(size(1023), "1023 B");
		assert_eq!(size(1024), "1.0 KB");
		assert_eq!(size(10 * 1024 * 1024), "10 MB");
		assert_eq!(size(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
		assert_eq!(rate(0), "", "an idle disk says nothing");
	}

	#[test]
	fn shares_never_read_negative() {
		assert_eq!(share(-0.01), "0.0");
		assert_eq!(share(340.25), "340.2");
	}
}
