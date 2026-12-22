//! Calendar dates as task files write them (`YYYY-MM-DD`).

use std::fmt;

/// A calendar day; orders chronologically and prints as `YYYY-MM-DD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
	/// The year.
	pub year:  i32,
	/// The month, 1 to 12.
	pub month: u8,
	/// The day of the month, from 1.
	pub day:   u8,
}

impl Date {
	/// Reads `YYYY-MM-DD`; `None` for any other shape or a day the month
	/// does not have.
	pub fn parse(s: &str) -> Option<Self> {
		let b = s.as_bytes();
		let shaped = b.len() == 10
			&& b[4] == b'-'
			&& b[7] == b'-'
			&& b
				.iter()
				.enumerate()
				.all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
		if !shaped {
			return None;
		}
		let year = s[..4].parse().ok()?;
		let month = s[5..7].parse().ok()?;
		let day = s[8..].parse().ok()?;
		((1..=12).contains(&month) && day >= 1 && day <= days_in(year, month)).then_some(Self {
			year,
			month,
			day,
		})
	}
}

/// How many days a month has.
const fn days_in(year: i32, month: u8) -> u8 {
	match month {
		2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
		2 => 28,
		4 | 6 | 9 | 11 => 30,
		_ => 31,
	}
}

impl fmt::Display for Date {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
	}
}
