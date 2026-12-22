//! Five-field cron expressions (as GitHub reads them, in UTC): words and
//! next times.

use jiff::{Span, Timestamp, civil::DateTime, tz::TimeZone};

const MONTHS: [&str; 12] =
	["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const MONTH_NAMES: [&str; 12] =
	["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DAY_NAMES: [&str; 7] =
	["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"];

/// A field: the values it allows, and whether it starts with `*` (day of
/// month and day of week combine by "or" only when neither does).
#[derive(Clone, Copy)]
struct Field {
	set:  u64,
	star: bool,
}

impl Field {
	const fn has(self, v: i8) -> bool {
		v >= 0 && self.set >> v & 1 == 1
	}

	fn values(self) -> Vec<u32> {
		(0..64).filter(|&v| self.set >> v & 1 == 1).collect()
	}

	const fn count(self) -> u32 {
		self.set.count_ones()
	}
}

/// A parsed expression and its fields as written.
struct Cron<'a> {
	min:   Field,
	hour:  Field,
	dom:   Field,
	month: Field,
	dow:   Field,
	text:  [&'a str; 5],
}

fn value(s: &str, names: &[&str], base: u32) -> Option<u32> {
	s.parse().ok().or_else(|| {
		let lower = s.to_ascii_lowercase();
		names
			.iter()
			.position(|n| *n == lower)
			.map(|i| i as u32 + base)
	})
}

fn field(s: &str, lo: u32, hi: u32, names: &[&str], base: u32) -> Option<Field> {
	let mut set = 0u64;
	for item in s.split(',') {
		let (range, step) = match item.split_once('/') {
			Some((r, st)) => (r, Some(st.parse::<u32>().ok().filter(|&st| st > 0)?)),
			None => (item, None),
		};
		let (a, b) = if range == "*" {
			(lo, hi)
		} else if let Some((a, b)) = range.split_once('-') {
			(value(a, names, base)?, value(b, names, base)?)
		} else {
			let a = value(range, names, base)?;
			(a, if step.is_some() { hi } else { a })
		};
		if a < lo || b > hi || a > b {
			return None;
		}
		for v in (a..=b).step_by(step.unwrap_or(1) as usize) {
			set |= 1 << v;
		}
	}
	Some(Field { set, star: s.starts_with('*') })
}

fn parse(expr: &str) -> Option<Cron<'_>> {
	let parts: Vec<&str> = expr.split_whitespace().collect();
	let [m, h, dom, mon, dow] = parts[..] else {
		return None;
	};
	let mut dow_field = field(dow, 0, 7, &DAYS, 0)?;
	if dow_field.has(7) {
		dow_field.set = (dow_field.set & !(1 << 7)) | 1;
	}
	Some(Cron {
		min:   field(m, 0, 59, &[], 0)?,
		hour:  field(h, 0, 23, &[], 0)?,
		dom:   field(dom, 1, 31, &[], 0)?,
		month: field(mon, 1, 12, &MONTHS, 1)?,
		dow:   dow_field,
		text:  [m, h, dom, mon, dow],
	})
}

/// `a`, `a and b`, `a, b and c`.
fn join(items: &[String]) -> String {
	match items {
		[] => String::new(),
		[one] => one.clone(),
		[init @ .., last] => format!("{} and {last}", init.join(", ")),
	}
}

fn ordinal(n: u32) -> String {
	let suffix = match (n % 10, n % 100) {
		(1, 11) | (2, 12) | (3, 13) => "th",
		(1, _) => "st",
		(2, _) => "nd",
		(3, _) => "rd",
		_ => "th",
	};
	format!("{n}{suffix}")
}

/// `*/N` (or `0/N`): N.
fn every(text: &str) -> Option<u32> {
	let (from, step) = text.split_once('/')?;
	(from == "*" || from == "0")
		.then(|| step.parse().ok())
		.flatten()
}

/// The days as a phrase: what goes before a time (`Mondays`,
/// `monthly on the 1st at`), and after an interval (`on Mondays`).
fn days(c: &Cron<'_>) -> Option<(String, String)> {
	let dows = || {
		let v = c.dow.values();
		match v.as_slice() {
			[1, 2, 3, 4, 5] => "weekdays".to_owned(),
			[0, 6] => "weekends".to_owned(),
			_ => join(
				&v.iter()
					.map(|&d| DAY_NAMES[d as usize].to_owned())
					.collect::<Vec<_>>(),
			),
		}
	};
	let doms = || join(&c.dom.values().into_iter().map(ordinal).collect::<Vec<_>>());
	let months = || {
		join(
			&c.month
				.values()
				.into_iter()
				.map(|m| MONTH_NAMES[m as usize - 1].to_owned())
				.collect::<Vec<_>>(),
		)
	};
	let (dom, month, dow) = (!c.dom.star, !c.month.star, !c.dow.star);
	Some(match (dom, month, dow) {
		(false, false, false) => return None,
		(false, false, true) => (dows(), format!("on {}", dows())),
		(true, false, false) => {
			(format!("monthly on the {} at", doms()), format!("on the {}", doms()))
		},
		(true, true, false) if c.dom.count() == 1 && c.month.count() == 1 => {
			let day = format!("{} {}", months(), c.dom.values()[0]);
			(format!("yearly on {day} at"), format!("on {day}"))
		},
		(true, true, false) => {
			let day = format!("the {} in {}", doms(), months());
			(format!("on {day} at"), format!("on {day}"))
		},
		(false, true, false) => (format!("daily in {} at", months()), format!("in {}", months())),
		(false, true, true) => {
			(format!("{} in {} at", dows(), months()), format!("on {} in {}", dows(), months()))
		},
		(true, _, true) => {
			let mut day = format!("the {} or {}", doms(), dows());
			if month {
				day = format!("{day} in {}", months());
			}
			(format!("on {day} at"), format!("on {day}"))
		},
	})
}

/// See [`super::cron_words`].
pub(super) fn words(expr: &str) -> Option<String> {
	let c = parse(expr)?;
	let [m, h, ..] = c.text;
	let times = (!c.min.star && !c.hour.star && c.min.count() * c.hour.count() <= 6).then(|| {
		let mut times = Vec::new();
		for hour in c.hour.values() {
			for min in c.min.values() {
				times.push(format!("{hour:02}:{min:02}"));
			}
		}
		format!("{} UTC", join(&times))
	});
	let day = days(&c);
	if let Some(times) = times {
		return Some(match day {
			None => format!("daily {times}"),
			Some((before, _)) => format!("{before} {times}"),
		});
	}
	let single_min = c.min.count() == 1 && !c.min.star;
	let mut out = if m == "*" && h == "*" {
		"every minute".to_owned()
	} else if let (Some(n), "*") = (every(m), h) {
		format!("every {n} minutes")
	} else if single_min && h == "*" {
		let min = c.min.values()[0];
		if min == 0 {
			"every hour".to_owned()
		} else {
			format!("every hour at :{min:02}")
		}
	} else if let (true, Some(n)) = (single_min, every(h)) {
		let min = c.min.values()[0];
		if min == 0 {
			format!("every {n} hours")
		} else {
			format!("every {n} hours at :{min:02}")
		}
	} else if let Some(n) = every(m) {
		format!("every {n} minutes, hours {h} UTC")
	} else if m == "*" {
		format!("every minute, hours {h} UTC")
	} else {
		format!("at minute {m} past hour {h} UTC")
	};
	if let Some((_, after)) = day {
		out.push(' ');
		out.push_str(&after);
	}
	Some(out)
}

/// See [`super::cron_next`].
pub(super) fn next(expr: &str, after: Timestamp, n: usize) -> Vec<Timestamp> {
	let Some(c) = parse(expr) else {
		return Vec::new();
	};
	let tz = TimeZone::UTC;
	let start = after.to_zoned(tz.clone()).datetime();
	let Ok(mut dt) = start
		.date()
		.at(start.hour(), start.minute(), 0, 0)
		.checked_add(Span::new().minutes(1))
	else {
		return Vec::new();
	};
	let mut out = Vec::new();
	let day_ok = |dt: DateTime| {
		let (d, w) = (dt.day(), dt.weekday().to_sunday_zero_offset());
		if c.dom.star || c.dow.star {
			c.dom.has(d) && c.dow.has(w)
		} else {
			c.dom.has(d) || c.dow.has(w)
		}
	};
	for _ in 0..1_000_000 {
		if out.len() >= n {
			break;
		}
		let date = dt.date();
		let step = if !c.month.has(dt.month()) {
			date
				.first_of_month()
				.checked_add(Span::new().months(1))
				.map(|d| d.at(0, 0, 0, 0))
		} else if !day_ok(dt) {
			date.tomorrow().map(|d| d.at(0, 0, 0, 0))
		} else if !c.hour.has(dt.hour()) {
			dt.checked_add(Span::new().hours(1))
				.map(|t| t.date().at(t.hour(), 0, 0, 0))
		} else {
			if c.min.has(dt.minute())
				&& let Ok(z) = dt.to_zoned(tz.clone())
			{
				out.push(z.timestamp());
			}
			dt.checked_add(Span::new().minutes(1))
		};
		let Ok(next) = step else { break };
		dt = next;
	}
	out
}
