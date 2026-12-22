//! `os.time` that reads a date table as local time, the inverse of
//! `os.date("*t")`, as in standard Lua.
//!
//! Luau's own `os.time` reads the table as UTC while `os.date("*t")` breaks a
//! time down in the local zone, so "today at 09:00" built from today's date
//! landed hours off everywhere but UTC.

use jiff::{
	SignedDuration, Timestamp,
	civil::{Date, DateTime},
	tz::TimeZone,
};
use mlua::{Lua, Table};

/// Replaces `os.time` in `lua`'s `os` library. [`Vm::new`](super::Vm::new)
/// calls it before `Lua::sandbox`, which makes the library read-only.
pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
	let time = lua.create_function(|lua, date: Option<Table>| {
		let at = match date {
			None => Some(Timestamp::now()),
			Some(date) => instant(lua, &date, &TimeZone::system())?,
		};
		Ok(at.map(|at| at.as_second() as f64))
	})?;
	lua.globals().get::<Table>("os")?.set("time", time)
}

/// The instant `date` names as a wall-clock time in `zone`, or `None` past
/// the times jiff represents.
///
/// Fields are read as Luau reads them: `year`, `month` and `day` are
/// required, `hour` defaults to 12, `min` and `sec` to 0, numeric strings
/// count and fractions truncate. Out-of-range values carry over as with C's
/// `mktime` (`day = 32` is the next month's first, `min = -30` half an hour
/// earlier). A time a DST gap skips moves forward by the gap; a time a fold
/// repeats is its first reading unless `isdst` is `false`.
///
/// # Errors
/// `year`, `month` or `day` is missing or not a number.
fn instant(lua: &Lua, date: &Table, zone: &TimeZone) -> mlua::Result<Option<Timestamp>> {
	let field = |key: &str, default: Option<i64>| match lua.coerce_number(date.raw_get(key)?)? {
		Some(n) => Ok(n as i64),
		None => default
			.ok_or_else(|| mlua::Error::runtime(aiden_i18n::tr!("vm_static.date_field", key = key))),
	};
	let (year, month, day) = (field("year", None)?, field("month", None)?, field("day", None)?);
	let clock = [field("hour", Some(12))?, field("min", Some(0))?, field("sec", Some(0))?];
	let dst: Option<bool> = date.raw_get("isdst")?;
	let Some(wall) = civil(year, month, day, clock) else {
		return Ok(None);
	};
	let local = zone.to_ambiguous_timestamp(wall);
	let at = if dst == Some(false) {
		local.later()
	} else {
		local.compatible()
	};
	Ok(at.ok())
}

/// The civil datetime `year`-`month`-`day` `hour:min:sec` names, with
/// out-of-range fields carried over; `None` outside jiff's years.
fn civil(year: i64, month: i64, day: i64, [hour, min, sec]: [i64; 3]) -> Option<DateTime> {
	let month = month.checked_sub(1)?;
	let year = i16::try_from(year.checked_add(month.div_euclid(12))?).ok()?;
	let first = Date::new(year, month.rem_euclid(12) as i8 + 1, 1).ok()?;
	let seconds = [(day.checked_sub(1)?, 86_400), (hour, 3_600), (min, 60), (sec, 1)]
		.into_iter()
		.try_fold(0_i64, |sum, (n, unit)| n.checked_mul(unit)?.checked_add(sum))?;
	first
		.at(0, 0, 0, 0)
		.checked_add(SignedDuration::from_secs(seconds))
		.ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// America/Chicago's rules: CST (UTC−6), CDT (UTC−5) from the second
	/// Sunday of March to the first Sunday of November.
	fn chicago() -> TimeZone {
		TimeZone::posix("CST6CDT,M3.2.0,M11.1.0").unwrap()
	}

	/// `os.time(date)` in Chicago, as RFC 3339 UTC.
	fn utc(date: &str) -> mlua::Result<Option<String>> {
		let lua = Lua::new();
		let date: Table = lua.load(format!("return {date}")).eval()?;
		Ok(instant(&lua, &date, &chicago())?.map(|at| at.to_string()))
	}

	fn at(date: &str) -> String {
		utc(date).unwrap().unwrap()
	}

	#[test]
	fn reads_the_table_as_local_time() {
		assert_eq!(
			at("{ year = 2026, month = 7, day = 6, hour = 9 }"),
			"2026-07-06T14:00:00Z",
			"9:00 CDT"
		);
		assert_eq!(
			at("{ year = 2026, month = 1, day = 6, hour = 9 }"),
			"2026-01-06T15:00:00Z",
			"9:00 CST"
		);
		assert_eq!(at("{ year = 2026, month = 7, day = 6 }"), "2026-07-06T17:00:00Z", "noon");
		assert_eq!(
			at("{ year = '2026', month = 7.9, day = 6, hour = 9, min = 30.5 }"),
			"2026-07-06T14:30:00Z",
			"strings count, fractions truncate"
		);
	}

	#[test]
	fn out_of_range_fields_carry_over() {
		assert_eq!(at("{ year = 2026, month = 1, day = 32, hour = 0 }"), "2026-02-01T06:00:00Z");
		assert_eq!(at("{ year = 2026, month = 13, day = 1, hour = 0 }"), "2027-01-01T06:00:00Z");
		assert_eq!(at("{ year = 2026, month = 0, day = 0, hour = 0 }"), "2025-11-30T06:00:00Z");
		assert_eq!(
			at("{ year = 2026, month = 3, day = 1, hour = 24, min = -30 }"),
			"2026-03-02T05:30:00Z"
		);
		// Across the change to CDT on March 8: the offset is the target day's.
		assert_eq!(at("{ year = 2026, month = 3, day = 7 + 7, hour = 9 }"), "2026-03-14T14:00:00Z");
	}

	#[test]
	fn dst_gaps_move_forward_and_isdst_picks_a_folds_reading() {
		// 2:30 doesn't exist on March 8: it reads as 3:30 CDT.
		assert_eq!(
			at("{ year = 2026, month = 3, day = 8, hour = 2, min = 30 }"),
			"2026-03-08T08:30:00Z"
		);
		// 1:30 happens twice on November 1: first in CDT, then in CST.
		let fold = "year = 2026, month = 11, day = 1, hour = 1, min = 30";
		assert_eq!(at(&format!("{{ {fold} }}")), "2026-11-01T06:30:00Z");
		assert_eq!(at(&format!("{{ {fold}, isdst = true }}")), "2026-11-01T06:30:00Z");
		assert_eq!(at(&format!("{{ {fold}, isdst = false }}")), "2026-11-01T07:30:00Z");
	}

	#[test]
	fn missing_dates_raise_and_unrepresentable_ones_are_nil() {
		assert!(utc("{ year = 2026, month = 7 }").is_err());
		assert!(utc("{ year = 2026, day = 1, month = 'July' }").is_err());
		assert_eq!(utc("{ year = 99999, month = 1, day = 1 }").unwrap(), None);
		assert_eq!(utc("{ year = 2026, month = 1, day = 1, sec = 2^63 }").unwrap(), None);
	}
}
