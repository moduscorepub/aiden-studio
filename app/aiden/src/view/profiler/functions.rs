//! The functions sheet's rows: every function the flame graph shows with
//! its self and total share, the most self time first (or the most total),
//! filtered by the search.

use std::cmp::Reverse;

use aiden_i18n::tr;
use aiden_window::grammar::Grammar;

use crate::profiling::{Function, Profile};

/// What the sheet sorts by, by its name in world commands and `state`
/// (`profile sort total`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Grammar)]
pub enum Sort {
	/// Samples that ended in the function.
	#[default]
	#[op("self")]
	Own,
	/// Samples with the function anywhere on the stack.
	#[op("total")]
	Total,
}

/// The rows `functions` shows sorted by `sort`, keeping those whose name
/// holds `query` (lowercase; empty keeps all): indices into `functions`.
pub fn arrange(profile: &Profile, functions: &[Function], sort: Sort, query: &str) -> Vec<usize> {
	let mut rows: Vec<usize> = (0..functions.len())
		.filter(|&i| {
			query.is_empty()
				|| profile.frames[functions[i].frame as usize]
					.name
					.to_lowercase()
					.contains(query)
		})
		.collect();
	if sort == Sort::Total {
		rows.sort_by_key(|&i| (Reverse(functions[i].total), Reverse(functions[i].own), i));
	}
	rows
}

/// `part` of `whole` in percent.
pub fn percent(part: u64, whole: u64) -> f64 {
	if whole == 0 {
		return 0.0;
	}
	#[expect(clippy::cast_precision_loss, reason = "shares shown to one decimal")]
	let share = part as f64 * 100.0 / whole as f64;
	share
}

/// A share as the sheet says it (`12.3%`, `<0.1%`).
pub fn share(part: u64, whole: u64) -> String {
	let p = percent(part, whole);
	if part > 0 && p < 0.1 {
		String::from("<0.1%")
	} else {
		format!("{p:.1}%")
	}
}

/// A profile weight as elapsed time or a sample count.
pub fn weight(value: u64, time_weighted: bool) -> String {
	if !time_weighted {
		return aiden_code::find::thousands(usize::try_from(value).unwrap_or(usize::MAX));
	}
	if value >= 1_000_000 {
		tr!(
			"widgets.profiler_functions.s_2",
			value1 = aiden_i18n::Arg::display(&(value / 1_000_000)),
			value2 = format!("{:03}", value % 1_000_000 / 1_000),
		)
	} else if value >= 1_000 {
		tr!(
			"widgets.profiler_functions.ms",
			value1 = aiden_i18n::Arg::display(&(value / 1_000)),
			value2 = format!("{:03}", value % 1_000),
		)
	} else {
		tr!("widgets.profiler_functions.s", value = aiden_i18n::Arg::display(&value))
	}
}

/// The shared functions-table column declarations.
pub fn columns<'a>(
	labels: &'a [std::borrow::Cow<'static, str>; 3],
) -> [aiden_kit::table::Column<'a>; 3] {
	[
		aiden_kit::table::Column {
			label:    &labels[0],
			class:    "fl-h own",
			width:    None,
			grow:     0.0,
			align:    aiden_kit::table::Align::Start,
			sortable: true,
		},
		aiden_kit::table::Column {
			label:    &labels[1],
			class:    "fl-h total",
			width:    None,
			grow:     0.0,
			align:    aiden_kit::table::Align::Start,
			sortable: true,
		},
		aiden_kit::table::Column {
			label:    &labels[2],
			class:    "fl-h name",
			width:    None,
			grow:     0.0,
			align:    aiden_kit::table::Align::Start,
			sortable: false,
		},
	]
}
