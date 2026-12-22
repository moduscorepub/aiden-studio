//! Metadata-card fact provider for `iCalendar` (`.ics`, RFC 5545) and `vCard`
//! (`.vcf`, RFC 6350 / `vCard` 2.1–4.0) files.
//!
//! Registered in [`crate::facts::PROVIDERS`] as [`PROVIDER`]. Produces clean
//! [`FactSheet`] rows (and extracts embedded `vCard` `PHOTO` bytes into
//! [`FactSheet::cover`]).

use std::{fmt::Write as _, path::Path, sync::Arc};

use aiden_encoding::base64;
use aiden_textbuf::encoding::{Encoding, WINDOWS_1252};

use crate::facts::{FactProvider, FactRow, FactSheet};

/// Maximum unfolded content lines processed from a single file.
const MAX_LINES: usize = 50_000;
/// Maximum `VEVENT`/`VTODO` components or `VCARD` entries parsed.
const MAX_ITEMS: usize = 500;
/// Maximum component nesting depth in iCalendar.
const MAX_DEPTH: usize = 32;
/// Maximum attendees or multi-valued rows rendered per card.
const MAX_LIST_ITEMS: usize = 12;
/// Maximum decoded byte size for an embedded vCard `PHOTO` (16 MiB).
const MAX_PHOTO_BYTES: usize = 16 * 1024 * 1024;
/// Maximum characters kept in a single `Description` or `Note` row.
const MAX_TEXT_ROW_CHARS: usize = 600;

/// Metadata-card fact provider for `.ics` (`iCalendar`) and `.vcf` (`vCard`)
/// files.
pub const PROVIDER: FactProvider = FactProvider { name: "calendar-contact", extract };

/// Extracts a [`FactSheet`] from `iCalendar` (`.ics`) or `vCard` (`.vcf`)
/// bytes.
pub fn extract(_path: &Path, bytes: &[u8]) -> Option<FactSheet> {
	if bytes.is_empty() {
		return None;
	}
	if bytes[..bytes.len().min(crate::SNIFF_LEN)].contains(&0) {
		return None;
	}
	let stripped = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let text = match std::str::from_utf8(stripped) {
		Ok(s) => s.to_owned(),
		Err(_) => WINDOWS_1252
			.decode_without_bom_handling(stripped)
			.0
			.into_owned(),
	};
	let first = text.lines().find(|l| !l.trim().is_empty())?.trim();
	if first.eq_ignore_ascii_case("BEGIN:VCALENDAR") {
		parse_ics(&text)
	} else if first.eq_ignore_ascii_case("BEGIN:VCARD") {
		parse_vcf(&text)
	} else {
		None
	}
}

// --------------------------------------------------------------- shared
// content-line parser

/// One parsed RFC 5545 / RFC 6350 content line (`[group.]NAME;P=V:VALUE`).
struct ContentLine {
	/// Uppercased property name without any `group.` prefix.
	name:   String,
	/// Parsed `(UPPER_PARAM_NAME, values)` pairs.
	params: Vec<(String, Vec<String>)>,
	/// Raw property value (everything after the unquoted `:`).
	value:  String,
}

impl ContentLine {
	/// First parameter value matching `key` (case-insensitive).
	fn param(&self, key: &str) -> Option<&str> {
		self
			.params
			.iter()
			.find(|(k, _)| k.eq_ignore_ascii_case(key))
			.and_then(|(_, vals)| vals.first())
			.map(String::as_str)
	}

	/// All parameter values matching `key` (case-insensitive).
	fn param_values(&self, key: &str) -> Vec<&str> {
		let mut out = Vec::new();
		for (k, vals) in &self.params {
			if k.eq_ignore_ascii_case(key) {
				for v in vals {
					if !v.is_empty() {
						out.push(v.as_str());
					}
				}
			}
		}
		out
	}

	/// Whether a parameter `key` contains `want` (case-insensitive), or a bare
	/// vCard 2.1 flag matches `want`.
	fn has_flag(&self, key: &str, want: &str) -> bool {
		self.params.iter().any(|(k, vals)| {
			(k.eq_ignore_ascii_case(key) && vals.iter().any(|v| v.eq_ignore_ascii_case(want)))
				|| (k.eq_ignore_ascii_case("TYPE") && vals.iter().any(|v| v.eq_ignore_ascii_case(want)))
				|| k.eq_ignore_ascii_case(want)
		})
	}
}

/// Unfolds RFC 5545 / RFC 6350 folded lines (CRLF or LF followed by one space
/// or tab) and parses each non-empty line into a [`ContentLine`].
fn unfold_lines(text: &str) -> Vec<ContentLine> {
	let mut logical: Vec<String> = Vec::new();
	for raw_line in text.split('\n') {
		let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
		if let Some(cont) = line.strip_prefix([' ', '\t']) {
			if let Some(prev) = logical.last_mut() {
				prev.push_str(cont);
			}
			continue;
		}
		// vCard 2.1 quoted-printable soft line break (`=` at end of line).
		if let Some(prev) = logical.last_mut()
			&& prev.ends_with('=')
			&& prev.to_ascii_uppercase().contains("QUOTED-PRINTABLE")
		{
			prev.pop();
			prev.push_str(line);
			continue;
		}
		if line.is_empty() {
			continue;
		}
		if logical.len() >= MAX_LINES {
			break;
		}
		logical.push(line.to_owned());
	}

	logical
		.into_iter()
		.filter_map(|line| parse_content_line(&line))
		.collect()
}

/// Parses a single unfolded content line into a [`ContentLine`].
fn parse_content_line(line: &str) -> Option<ContentLine> {
	let colon = find_unquoted(line, b':')?;
	let head = &line[..colon];
	let value = &line[colon + 1..];
	let segments = split_unquoted(head, b';');
	let raw_name = segments.first()?.trim();
	if raw_name.is_empty() {
		return None;
	}
	// Strip optional vCard property group (`item1.EMAIL` -> `EMAIL`).
	let name = raw_name
		.rsplit_once('.')
		.map_or(raw_name, |(_, n)| n)
		.trim()
		.to_ascii_uppercase();
	if name.is_empty() {
		return None;
	}

	let mut params: Vec<(String, Vec<String>)> = Vec::new();
	for seg in segments.iter().skip(1) {
		let seg = seg.trim();
		if seg.is_empty() {
			continue;
		}
		if let Some((k, v)) = seg.split_once('=') {
			let key = k.trim().to_ascii_uppercase();
			let vals: Vec<String> = split_unquoted(v, b',')
				.into_iter()
				.map(|item| item.trim().trim_matches('"').to_owned())
				.filter(|s| !s.is_empty())
				.collect();
			if !key.is_empty() {
				params.push((key, vals));
			}
		} else {
			// vCard 2.1 bare parameters such as `;WORK;VOICE` or `;BASE64`.
			let upper = seg.to_ascii_uppercase();
			if matches!(upper.as_str(), "BASE64" | "B" | "QUOTED-PRINTABLE") {
				params.push((String::from("ENCODING"), vec![upper]));
			} else {
				params.push((String::from("TYPE"), vec![upper]));
			}
		}
	}

	Some(ContentLine { name, params, value: value.to_owned() })
}

/// Finds the first byte offset of `needle` outside double quotes.
fn find_unquoted(s: &str, needle: u8) -> Option<usize> {
	let mut in_quotes = false;
	for (i, b) in s.bytes().enumerate() {
		if b == b'"' {
			in_quotes = !in_quotes;
		} else if b == needle && !in_quotes {
			return Some(i);
		}
	}
	None
}

/// Splits `s` on `delim` outside double quotes.
fn split_unquoted(s: &str, delim: u8) -> Vec<&str> {
	let mut out = Vec::new();
	let mut start = 0;
	let mut in_quotes = false;
	for (i, b) in s.bytes().enumerate() {
		if b == b'"' {
			in_quotes = !in_quotes;
		} else if b == delim && !in_quotes {
			out.push(&s[start..i]);
			start = i + 1;
		}
	}
	out.push(&s[start..]);
	out
}

/// Splits `s` on unescaped `delim` (respecting `\delim` and `\\` escapes).
fn split_escaped(s: &str, delim: char) -> Vec<String> {
	let mut out = Vec::new();
	let mut cur = String::new();
	let mut chars = s.chars();
	while let Some(ch) = chars.next() {
		if ch == '\\' {
			if let Some(next) = chars.next() {
				match next {
					'n' | 'N' => cur.push('\n'),
					'\\' | ',' | ';' | ':' => cur.push(next),
					other => {
						cur.push('\\');
						cur.push(other);
					},
				}
			} else {
				cur.push('\\');
			}
		} else if ch == delim {
			out.push(std::mem::take(&mut cur));
		} else {
			cur.push(ch);
		}
	}
	out.push(cur);
	out
}

/// Unescapes RFC 5545 / RFC 6350 text escapes (`\n`, `\N`, `\,`, `\;`, `\\`).
fn unescape_text(s: &str) -> String {
	if !s.contains('\\') {
		return s.to_owned();
	}
	let mut out = String::with_capacity(s.len());
	let mut chars = s.chars();
	while let Some(ch) = chars.next() {
		if ch == '\\' {
			if let Some(next) = chars.next() {
				match next {
					'n' | 'N' => out.push('\n'),
					'\\' | ',' | ';' | ':' => out.push(next),
					other => {
						out.push('\\');
						out.push(other);
					},
				}
			} else {
				out.push('\\');
			}
		} else {
			out.push(ch);
		}
	}
	out
}

/// Decodes a property value taking into account optional vCard 2.1
/// `ENCODING=QUOTED-PRINTABLE` and `CHARSET=...` parameters.
fn decode_prop_text(line: &ContentLine) -> String {
	if line.has_flag("ENCODING", "QUOTED-PRINTABLE") {
		let bytes = decode_qp(line.value.as_bytes());
		let text = if let Some(cs) = line.param("CHARSET")
			&& let Some(enc) = Encoding::for_label(cs.as_bytes())
		{
			enc.decode_without_bom_handling(&bytes).0.into_owned()
		} else {
			match std::str::from_utf8(&bytes) {
				Ok(s) => s.to_owned(),
				Err(_) => WINDOWS_1252
					.decode_without_bom_handling(&bytes)
					.0
					.into_owned(),
			}
		};
		unescape_text(&text)
	} else {
		unescape_text(&line.value)
	}
}

/// Decodes quoted-printable bytes (used for vCard 2.1 properties).
fn decode_qp(input: &[u8]) -> Vec<u8> {
	let mut out = Vec::with_capacity(input.len());
	let mut i = 0;
	while i < input.len() {
		if input[i] == b'='
			&& i + 2 < input.len()
			&& let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2]))
		{
			out.push((hi << 4) | lo);
			i += 3;
		} else {
			out.push(input[i]);
			i += 1;
		}
	}
	out
}

/// Numeric value of an ASCII hex digit.
const fn hex_val(b: u8) -> Option<u8> {
	match b {
		b'0'..=b'9' => Some(b - b'0'),
		b'a'..=b'f' => Some(b - b'a' + 10),
		b'A'..=b'F' => Some(b - b'A' + 10),
		_ => None,
	}
}

/// Truncates a long text value cleanly at a character boundary.
fn truncate_chars(s: &str, max: usize) -> String {
	let trimmed = s.trim();
	if trimmed.chars().count() <= max {
		return trimmed.to_owned();
	}
	let mut out: String = trimmed.chars().take(max.saturating_sub(1)).collect();
	out.push('…');
	out
}

// --------------------------------------------------------------- iCalendar
// (.ics)

/// Kind of iCalendar component we extract facts from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CalCompKind {
	Event,
	Todo,
}

/// Extracted fields of one `VEVENT` or `VTODO`.
struct CalItem {
	kind:        CalCompKind,
	summary:     Option<String>,
	start:       Option<String>,
	end:         Option<String>,
	due:         Option<String>,
	duration:    Option<String>,
	location:    Option<String>,
	organizer:   Option<String>,
	attendees:   Vec<String>,
	rrule:       Option<String>,
	status:      Option<String>,
	description: Option<String>,
	url:         Option<String>,
	priority:    Option<String>,
	percent:     Option<String>,
}

impl CalItem {
	/// Creates an empty component accumulator.
	const fn new(kind: CalCompKind) -> Self {
		Self {
			kind,
			summary: None,
			start: None,
			end: None,
			due: None,
			duration: None,
			location: None,
			organizer: None,
			attendees: Vec::new(),
			rrule: None,
			status: None,
			description: None,
			url: None,
			priority: None,
			percent: None,
		}
	}
}

/// Parses an iCalendar (`BEGIN:VCALENDAR`) document into a [`FactSheet`].
fn parse_ics(text: &str) -> Option<FactSheet> {
	let lines = unfold_lines(text);
	let mut stack: Vec<String> = Vec::new();
	let mut cal_name: Option<String> = None;
	let mut items: Vec<CalItem> = Vec::new();
	let mut current: Option<CalItem> = None;
	let mut saw_vcalendar = false;

	for line in lines {
		if line.name == "BEGIN" {
			let comp = line.value.trim().to_ascii_uppercase();
			if comp == "VCALENDAR" {
				saw_vcalendar = true;
			}
			if stack.len() < MAX_DEPTH {
				if (comp == "VEVENT" || comp == "VTODO") && current.is_none() && items.len() < MAX_ITEMS
				{
					let kind = if comp == "VEVENT" {
						CalCompKind::Event
					} else {
						CalCompKind::Todo
					};
					current = Some(CalItem::new(kind));
				}
				stack.push(comp);
			}
			continue;
		}
		if line.name == "END" {
			let comp = line.value.trim().to_ascii_uppercase();
			if stack.last().is_some_and(|top| top == &comp) {
				stack.pop();
			}
			if (comp == "VEVENT" || comp == "VTODO")
				&& let Some(item) = current.take()
			{
				items.push(item);
			}
			continue;
		}

		let top = stack.last().map(String::as_str);
		if top == Some("VCALENDAR") && line.name == "X-WR-CALNAME" && cal_name.is_none() {
			let v = unescape_text(line.value.trim());
			if !v.is_empty() {
				cal_name = Some(v);
			}
			continue;
		}

		// Only collect properties directly inside `VEVENT` or `VTODO` (skip
		// `VALARM` etc.).
		if !matches!(top, Some("VEVENT" | "VTODO")) {
			continue;
		}
		let Some(item) = current.as_mut() else {
			continue;
		};
		match line.name.as_str() {
			"SUMMARY" if item.summary.is_none() => {
				let v = unescape_text(line.value.trim());
				if !v.is_empty() {
					item.summary = Some(v);
				}
			},
			"DTSTART" if item.start.is_none() => {
				let formatted = format_ics_datetime(&line.value, line.param("TZID"));
				if !formatted.is_empty() {
					item.start = Some(formatted);
				}
			},
			"DTEND" if item.end.is_none() => {
				let formatted = format_ics_datetime(&line.value, line.param("TZID"));
				if !formatted.is_empty() {
					item.end = Some(formatted);
				}
			},
			"DUE" if item.due.is_none() => {
				let formatted = format_ics_datetime(&line.value, line.param("TZID"));
				if !formatted.is_empty() {
					item.due = Some(formatted);
				}
			},
			"DURATION" if item.duration.is_none() => {
				let formatted = format_ics_duration(line.value.trim());
				if !formatted.is_empty() {
					item.duration = Some(formatted);
				}
			},
			"LOCATION" if item.location.is_none() => {
				let v = unescape_text(line.value.trim());
				if !v.is_empty() {
					item.location = Some(v);
				}
			},
			"ORGANIZER" if item.organizer.is_none() => {
				let v = format_cal_address(&line);
				if !v.is_empty() {
					item.organizer = Some(v);
				}
			},
			"ATTENDEE" => {
				let v = format_cal_address(&line);
				if !v.is_empty() && item.attendees.len() < MAX_ITEMS {
					item.attendees.push(v);
				}
			},
			"RRULE" if item.rrule.is_none() => {
				let v = format_rrule(line.value.trim());
				if !v.is_empty() {
					item.rrule = Some(v);
				}
			},
			"STATUS" if item.status.is_none() => {
				let v = format_ics_status(line.value.trim());
				if !v.is_empty() {
					item.status = Some(v);
				}
			},
			"DESCRIPTION" if item.description.is_none() => {
				let v = unescape_text(line.value.trim());
				if !v.is_empty() {
					item.description = Some(truncate_chars(&v, MAX_TEXT_ROW_CHARS));
				}
			},
			"URL" if item.url.is_none() => {
				let v = line.value.trim();
				if !v.is_empty() {
					item.url = Some(v.to_owned());
				}
			},
			"PRIORITY" if item.priority.is_none() => {
				let v = line.value.trim();
				if !v.is_empty() && v != "0" {
					item.priority = Some(v.to_owned());
				}
			},
			"PERCENT-COMPLETE" if item.percent.is_none() => {
				let v = line.value.trim();
				if !v.is_empty() {
					item.percent = Some(format!("{v}%"));
				}
			},
			_ => {},
		}
	}

	// Preserve a truncated component if EOF hit before `END:VEVENT` /
	// `END:VTODO`.
	if let Some(item) = current.take() {
		items.push(item);
	}
	if !saw_vcalendar {
		return None;
	}

	let event_count = items
		.iter()
		.filter(|i| i.kind == CalCompKind::Event)
		.count();
	let todo_count = items.iter().filter(|i| i.kind == CalCompKind::Todo).count();
	let kind_label = if event_count > 0 {
		"Calendar Event"
	} else if todo_count > 0 {
		"Calendar Task"
	} else {
		"Calendar"
	};

	let mut rows: Vec<FactRow> = Vec::new();
	if let Some(name) = cal_name {
		push_row(&mut rows, "Calendar", name);
	}
	if event_count > 1 {
		push_row(&mut rows, "Events", event_count.to_string());
	}
	if todo_count > 1 {
		push_row(&mut rows, "Tasks", todo_count.to_string());
	}

	if let Some(primary) = items.first() {
		if let Some(summary) = &primary.summary {
			push_row(&mut rows, "Summary", summary.clone());
		}
		if let Some(start) = &primary.start {
			push_row(&mut rows, "Starts", start.clone());
		}
		if let Some(end) = &primary.end {
			push_row(&mut rows, "Ends", end.clone());
		}
		if let Some(due) = &primary.due {
			push_row(&mut rows, "Due", due.clone());
		}
		if let Some(duration) = &primary.duration {
			push_row(&mut rows, "Duration", duration.clone());
		}
		if let Some(location) = &primary.location {
			push_row(&mut rows, "Location", location.clone());
		}
		if let Some(status) = &primary.status {
			push_row(&mut rows, "Status", status.clone());
		}
		if let Some(rrule) = &primary.rrule {
			push_row(&mut rows, "Recurrence", rrule.clone());
		}
		if let Some(organizer) = &primary.organizer {
			push_row(&mut rows, "Organizer", organizer.clone());
		}
		if !primary.attendees.is_empty() {
			let joined = format_capped_list(&primary.attendees, MAX_LIST_ITEMS);
			push_row(&mut rows, "Attendees", joined);
		}
		if let Some(priority) = &primary.priority {
			push_row(&mut rows, "Priority", priority.clone());
		}
		if let Some(percent) = &primary.percent {
			push_row(&mut rows, "Completed", percent.clone());
		}
		if let Some(url) = &primary.url {
			push_row(&mut rows, "URL", url.clone());
		}
		if let Some(desc) = &primary.description {
			push_row(&mut rows, "Description", desc.clone());
		}
	}

	// List additional events/tasks concisely when a calendar holds several.
	for extra in items.iter().skip(1).take(MAX_LIST_ITEMS) {
		let label = match extra.kind {
			CalCompKind::Event => "Event",
			CalCompKind::Todo => "Task",
		};
		let mut desc = extra
			.summary
			.clone()
			.unwrap_or_else(|| String::from("(Untitled)"));
		if let Some(when) = extra.start.as_deref().or(extra.due.as_deref()) {
			let _ = write!(desc, " ({when})");
		}
		push_row(&mut rows, label, desc);
	}

	Some(FactSheet { kind: Some(String::from(kind_label)), rows, ..FactSheet::default() })
}

/// Formats an RFC 5545 `DATE` or `DATE-TIME` (`YYYYMMDD[THHMMSS[Z]]`) cleanly.
fn format_ics_datetime(raw: &str, tzid: Option<&str>) -> String {
	let s = raw.trim();
	if s.is_empty() {
		return String::new();
	}
	let b = s.as_bytes();
	// Date-only `YYYYMMDD`.
	if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
		return format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]);
	}
	// Date-time `YYYYMMDDTHHMMSS` with optional trailing `Z`.
	if b.len() >= 15
		&& b[8] == b'T'
		&& b[0..8].iter().all(u8::is_ascii_digit)
		&& b[9..15].iter().all(u8::is_ascii_digit)
	{
		let date = format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]);
		let sec = &s[13..15];
		let time = if sec == "00" {
			format!("{}:{}", &s[9..11], &s[11..13])
		} else {
			format!("{}:{}:{sec}", &s[9..11], &s[11..13])
		};
		let is_utc = b.get(15) == Some(&b'Z');
		return if is_utc {
			format!("{date} {time} UTC")
		} else if let Some(tz) = tzid.filter(|t| !t.is_empty()) {
			format!("{date} {time} ({tz})")
		} else {
			format!("{date} {time}")
		};
	}
	s.to_owned()
}

/// Formats an RFC 5545 `DURATION` (e.g. `PT1H30M`, `P2D`) into readable text.
fn format_ics_duration(raw: &str) -> String {
	let s = raw.trim();
	let rest = s
		.strip_prefix('-')
		.or_else(|| s.strip_prefix('+'))
		.unwrap_or(s);
	let Some(body) = rest.strip_prefix('P') else {
		return s.to_owned();
	};
	let mut parts: Vec<String> = Vec::new();
	let mut num = String::new();
	let mut in_time = false;
	for ch in body.chars() {
		if ch == 'T' {
			in_time = true;
		} else if ch.is_ascii_digit() {
			num.push(ch);
		} else if !num.is_empty() {
			let unit = match (in_time, ch) {
				(false, 'W') => "w",
				(false, 'D') => "d",
				(true, 'H') => "h",
				(true, 'M') => "m",
				(true, 'S') => "s",
				_ => return s.to_owned(),
			};
			parts.push(format!("{num}{unit}"));
			num.clear();
		}
	}
	if parts.is_empty() {
		s.to_owned()
	} else {
		parts.join(" ")
	}
}

/// Formats an `iCalendar` `ORGANIZER` or `ATTENDEE` (`CN` + email).
fn format_cal_address(line: &ContentLine) -> String {
	let addr = line.value.trim();
	let email = if addr
		.as_bytes()
		.get(..7)
		.is_some_and(|p| p.eq_ignore_ascii_case(b"mailto:"))
	{
		addr[7..].trim()
	} else {
		addr
	};
	match line.param("CN").map(str::trim).filter(|s| !s.is_empty()) {
		Some(cn) if !email.is_empty() && !cn.eq_ignore_ascii_case(email) => {
			format!("{cn} <{email}>")
		},
		Some(cn) => cn.to_owned(),
		None => email.to_owned(),
	}
}

/// Formats an RFC 5545 `STATUS` keyword into title case.
fn format_ics_status(raw: &str) -> String {
	match raw.to_ascii_uppercase().as_str() {
		"CONFIRMED" => String::from("Confirmed"),
		"TENTATIVE" => String::from("Tentative"),
		"CANCELLED" => String::from("Cancelled"),
		"NEEDS-ACTION" => String::from("Needs action"),
		"IN-PROCESS" => String::from("In process"),
		"COMPLETED" => String::from("Completed"),
		"DRAFT" => String::from("Draft"),
		"FINAL" => String::from("Final"),
		_ => raw.to_owned(),
	}
}

/// Formats an RFC 5545 `RRULE` into a concise human-readable description.
fn format_rrule(raw: &str) -> String {
	let mut freq: Option<&str> = None;
	let mut interval: u32 = 1;
	let mut count: Option<&str> = None;
	let mut until: Option<String> = None;
	let mut byday: Option<String> = None;

	for part in raw.split(';') {
		let Some((k, v)) = part.split_once('=') else {
			continue;
		};
		match k.trim().to_ascii_uppercase().as_str() {
			"FREQ" => freq = Some(v.trim()),
			"INTERVAL" => {
				if let Ok(n) = v.trim().parse::<u32>()
					&& n > 0
				{
					interval = n;
				}
			},
			"COUNT" => count = Some(v.trim()),
			"UNTIL" => until = Some(format_ics_datetime(v.trim(), None)),
			"BYDAY" => {
				let days: Vec<String> = v
					.split(',')
					.map(|d| format_byday(d.trim()))
					.filter(|s| !s.is_empty())
					.collect();
				if !days.is_empty() {
					byday = Some(days.join(", "));
				}
			},
			_ => {},
		}
	}

	let Some(freq) = freq else {
		return raw.to_owned();
	};
	let mut out = match (freq.to_ascii_uppercase().as_str(), interval) {
		("DAILY", 1) => String::from("Daily"),
		("DAILY", n) => format!("Every {n} days"),
		("WEEKLY", 1) => String::from("Weekly"),
		("WEEKLY", n) => format!("Every {n} weeks"),
		("MONTHLY", 1) => String::from("Monthly"),
		("MONTHLY", n) => format!("Every {n} months"),
		("YEARLY", 1) => String::from("Yearly"),
		("YEARLY", n) => format!("Every {n} years"),
		("HOURLY", 1) => String::from("Hourly"),
		("HOURLY", n) => format!("Every {n} hours"),
		_ => return raw.to_owned(),
	};
	if let Some(days) = byday {
		let _ = write!(out, " on {days}");
	}
	if let Some(n) = count {
		let _ = write!(out, " ({n} times)");
	} else if let Some(u) = until {
		let _ = write!(out, " until {u}");
	}
	out
}

/// Formats one `BYDAY` token (`MO`, `-1FR`, `2TU`) into a readable label.
fn format_byday(token: &str) -> String {
	if !token.is_ascii() || token.len() < 2 {
		return token.to_owned();
	}
	let split = token.len() - 2;
	let (prefix, code) = token.split_at(split);
	let day = match code.to_ascii_uppercase().as_str() {
		"MO" => "Mon",
		"TU" => "Tue",
		"WE" => "Wed",
		"TH" => "Thu",
		"FR" => "Fri",
		"SA" => "Sat",
		"SU" => "Sun",
		_ => return token.to_owned(),
	};
	if prefix.is_empty() {
		String::from(day)
	} else {
		format!("{prefix} {day}")
	}
}

// --------------------------------------------------------------- vCard (.vcf)

/// Extracted fields of one `VCARD`.
#[derive(Default)]
struct VCard {
	full_name:  Option<String>,
	structured: Option<String>,
	nickname:   Option<String>,
	org:        Option<String>,
	title:      Option<String>,
	role:       Option<String>,
	emails:     Vec<(Option<String>, String)>,
	phones:     Vec<(Option<String>, String)>,
	addresses:  Vec<(Option<String>, String)>,
	urls:       Vec<(Option<String>, String)>,
	birthday:   Option<String>,
	note:       Option<String>,
	photo:      Option<Arc<[u8]>>,
}

impl VCard {
	/// Best display name (`FN`, falling back to formatted `N`).
	fn display_name(&self) -> Option<&str> {
		self.full_name.as_deref().or(self.structured.as_deref())
	}
}

/// Parses one or more vCards (`BEGIN:VCARD`) into a [`FactSheet`].
fn parse_vcf(text: &str) -> Option<FactSheet> {
	let lines = unfold_lines(text);
	let mut cards: Vec<VCard> = Vec::new();
	let mut current: Option<VCard> = None;
	let mut saw_vcard = false;

	for line in lines {
		if line.name == "BEGIN" && line.value.trim().eq_ignore_ascii_case("VCARD") {
			saw_vcard = true;
			if cards.len() < MAX_ITEMS {
				if let Some(prev) = current.take() {
					cards.push(prev);
				}
				current = Some(VCard::default());
			}
			continue;
		}
		if line.name == "END" && line.value.trim().eq_ignore_ascii_case("VCARD") {
			if let Some(card) = current.take() {
				cards.push(card);
			}
			continue;
		}
		let Some(card) = current.as_mut() else {
			continue;
		};
		match line.name.as_str() {
			"FN" if card.full_name.is_none() => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				if !v.is_empty() {
					card.full_name = Some(v.to_owned());
				}
			},
			"N" if card.structured.is_none() => {
				let formatted = format_vcard_name(&line.value);
				if !formatted.is_empty() {
					card.structured = Some(formatted);
				}
			},
			"NICKNAME" if card.nickname.is_none() => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				if !v.is_empty() {
					card.nickname = Some(v.to_owned());
				}
			},
			"ORG" if card.org.is_none() => {
				let parts: Vec<String> = split_escaped(&line.value, ';')
					.into_iter()
					.map(|p| p.trim().to_owned())
					.filter(|p| !p.is_empty())
					.collect();
				if !parts.is_empty() {
					card.org = Some(parts.join(", "));
				}
			},
			"TITLE" if card.title.is_none() => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				if !v.is_empty() {
					card.title = Some(v.to_owned());
				}
			},
			"ROLE" if card.role.is_none() => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				if !v.is_empty() {
					card.role = Some(v.to_owned());
				}
			},
			"EMAIL" if card.emails.len() < MAX_LIST_ITEMS => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				let v = if v
					.as_bytes()
					.get(..7)
					.is_some_and(|p| p.eq_ignore_ascii_case(b"mailto:"))
				{
					v[7..].trim()
				} else {
					v
				};
				if !v.is_empty() {
					card.emails.push((vcard_type_label(&line), v.to_owned()));
				}
			},
			"TEL" if card.phones.len() < MAX_LIST_ITEMS => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				let v = if v
					.as_bytes()
					.get(..4)
					.is_some_and(|p| p.eq_ignore_ascii_case(b"tel:"))
				{
					v[4..].trim()
				} else {
					v
				};
				if !v.is_empty() {
					card.phones.push((vcard_type_label(&line), v.to_owned()));
				}
			},
			"ADR" if card.addresses.len() < MAX_LIST_ITEMS => {
				let formatted = format_vcard_address(&line.value);
				if !formatted.is_empty() {
					card.addresses.push((vcard_type_label(&line), formatted));
				}
			},
			"URL" if card.urls.len() < MAX_LIST_ITEMS => {
				let v = decode_prop_text(&line);
				let v = v.trim();
				if !v.is_empty() {
					card.urls.push((vcard_type_label(&line), v.to_owned()));
				}
			},
			"BDAY" if card.birthday.is_none() => {
				let formatted = format_vcard_date(line.value.trim());
				if !formatted.is_empty() {
					card.birthday = Some(formatted);
				}
			},
			"NOTE" if card.note.is_none() => {
				let v = decode_prop_text(&line);
				if !v.trim().is_empty() {
					card.note = Some(truncate_chars(&v, MAX_TEXT_ROW_CHARS));
				}
			},
			"PHOTO" if card.photo.is_none() => {
				if let Some(photo_bytes) = decode_vcard_photo(&line) {
					card.photo = Some(photo_bytes);
				}
			},
			_ => {},
		}
	}

	// Preserve a truncated vCard if EOF hit before `END:VCARD`.
	if let Some(card) = current.take() {
		cards.push(card);
	}
	if !saw_vcard {
		return None;
	}

	let mut rows: Vec<FactRow> = Vec::new();
	if cards.len() > 1 {
		push_row(&mut rows, "Contacts", cards.len().to_string());
	}
	let cover = cards.first().and_then(|p| p.photo.clone());

	if let Some(primary) = cards.first() {
		if let Some(name) = primary.display_name() {
			push_row(&mut rows, "Name", name.to_owned());
		}
		if let Some(nick) = &primary.nickname {
			push_row(&mut rows, "Nickname", nick.clone());
		}
		if let Some(org) = &primary.org {
			push_row(&mut rows, "Organization", org.clone());
		}
		if let Some(title) = &primary.title {
			push_row(&mut rows, "Title", title.clone());
		}
		if let Some(role) = &primary.role {
			push_row(&mut rows, "Role", role.clone());
		}
		for (ty, email) in &primary.emails {
			let label = match ty {
				Some(t) => format!("Email ({t})"),
				None => String::from("Email"),
			};
			push_row(&mut rows, label, email.clone());
		}
		for (ty, phone) in &primary.phones {
			let label = match ty {
				Some(t) => format!("Phone ({t})"),
				None => String::from("Phone"),
			};
			push_row(&mut rows, label, phone.clone());
		}
		for (ty, addr) in &primary.addresses {
			let label = match ty {
				Some(t) => format!("Address ({t})"),
				None => String::from("Address"),
			};
			push_row(&mut rows, label, addr.clone());
		}
		for (ty, url) in &primary.urls {
			let label = match ty {
				Some(t) => format!("URL ({t})"),
				None => String::from("URL"),
			};
			push_row(&mut rows, label, url.clone());
		}
		if let Some(bday) = &primary.birthday {
			push_row(&mut rows, "Birthday", bday.clone());
		}
		if let Some(note) = &primary.note {
			push_row(&mut rows, "Note", note.clone());
		}
	}

	for extra in cards.iter().skip(1).take(MAX_LIST_ITEMS) {
		let mut desc = extra.display_name().unwrap_or("(Unnamed)").to_owned();
		if let Some((_, email)) = extra.emails.first() {
			let _ = write!(desc, " <{email}>");
		}
		push_row(&mut rows, "Contact", desc);
	}

	Some(FactSheet { kind: Some(String::from("Contact Card")), rows, cover, ..FactSheet::default() })
}

/// Formats a vCard structured `N` property
/// (`Family;Given;Additional;Prefix;Suffix`).
fn format_vcard_name(raw: &str) -> String {
	let parts = split_escaped(raw, ';');
	let get = |i: usize| parts.get(i).map_or("", |s| s.trim());
	let ordered = [get(3), get(1), get(2), get(0), get(4)];
	let non_empty: Vec<&str> = ordered.into_iter().filter(|s| !s.is_empty()).collect();
	non_empty.join(" ")
}

/// Formats a vCard structured `ADR` property
/// (`POBox;Extended;Street;Locality;Region;PostalCode;Country`).
fn format_vcard_address(raw: &str) -> String {
	let parts = split_escaped(raw, ';');
	let get = |i: usize| parts.get(i).map_or("", |s| s.trim());
	let mut pieces: Vec<String> = Vec::new();
	for idx in [0, 1, 2, 3] {
		let v = get(idx);
		if !v.is_empty() {
			pieces.push(v.to_owned());
		}
	}
	let region = get(4);
	let postal = get(5);
	match (region.is_empty(), postal.is_empty()) {
		(false, false) => pieces.push(format!("{region} {postal}")),
		(false, true) => pieces.push(region.to_owned()),
		(true, false) => pieces.push(postal.to_owned()),
		(true, true) => {},
	}
	let country = get(6);
	if !country.is_empty() {
		pieces.push(country.to_owned());
	}
	pieces.join(", ")
}

/// Formats a vCard `BDAY` value (`YYYYMMDD`, `YYYY-MM-DD`, `--MMDD`, etc.).
fn format_vcard_date(raw: &str) -> String {
	let s = raw.trim();
	let b = s.as_bytes();
	if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
		return format!("{}-{}-{}", &s[0..4], &s[4..6], &s[6..8]);
	}
	if b.len() == 6 && s.starts_with("--") && b[2..6].iter().all(u8::is_ascii_digit) {
		return format!("{}-{}", &s[2..4], &s[4..6]);
	}
	if b.len() >= 15 && b[8] == b'T' {
		return format_ics_datetime(s, None);
	}
	s.to_owned()
}

/// Extracts a concise human-readable label from a vCard `TYPE` parameter
/// (ignoring generic noise tokens like `INTERNET` or `PREF`).
fn vcard_type_label(line: &ContentLine) -> Option<String> {
	let mut labels: Vec<&str> = Vec::new();
	for raw in line.param_values("TYPE") {
		let mapped = match raw.to_ascii_uppercase().as_str() {
			"WORK" => Some("Work"),
			"HOME" => Some("Home"),
			"CELL" | "MOBILE" => Some("Mobile"),
			"FAX" => Some("Fax"),
			"MAIN" => Some("Main"),
			"PAGER" => Some("Pager"),
			"OTHER" => Some("Other"),
			_ => None,
		};
		if let Some(lbl) = mapped
			&& !labels.contains(&lbl)
		{
			labels.push(lbl);
		}
	}
	(!labels.is_empty()).then(|| labels.join(", "))
}

/// Decodes an embedded base64 vCard `PHOTO` (vCard 2.1/3.0 `ENCODING=b|BASE64`
/// or vCard 4.0 `data:image/...;base64,...`) into raw image bytes.
fn decode_vcard_photo(line: &ContentLine) -> Option<Arc<[u8]>> {
	let val = line.value.trim();
	if val.is_empty() {
		return None;
	}
	// vCard 4.0 data URI (`data:image/jpeg;base64,...`).
	if val
		.as_bytes()
		.get(..5)
		.is_some_and(|p| p.eq_ignore_ascii_case(b"data:"))
	{
		let (meta, payload) = val.split_once(',')?;
		if !meta.to_ascii_lowercase().contains(";base64") {
			return None;
		}
		let decoded = base64::decode_forgiving(payload.as_bytes())
			.unwrap_or_else(|_| base64::decode_lenient(payload.as_bytes()));
		return (!decoded.is_empty() && decoded.len() <= MAX_PHOTO_BYTES).then(|| Arc::from(decoded));
	}
	// Ignore external URLs (`http://`, `https://`, `file://`).
	if line.has_flag("VALUE", "URI") || val.contains("://") {
		return None;
	}
	// vCard 2.1/3.0 base64 (`ENCODING=b` or `ENCODING=BASE64`).
	if line.has_flag("ENCODING", "B") || line.has_flag("ENCODING", "BASE64") {
		let decoded = base64::decode_forgiving(val.as_bytes())
			.unwrap_or_else(|_| base64::decode_lenient(val.as_bytes()));
		return (!decoded.is_empty() && decoded.len() <= MAX_PHOTO_BYTES).then(|| Arc::from(decoded));
	}
	None
}

// --------------------------------------------------------------- helpers

/// Appends a [`FactRow`] to `rows`.
fn push_row(rows: &mut Vec<FactRow>, label: impl Into<String>, value: impl Into<String>) {
	rows.push(FactRow { label: label.into(), value: value.into() });
}

/// Joins up to `max` strings with `", "`, appending `"+N more"` if truncated.
fn format_capped_list(items: &[String], max: usize) -> String {
	if items.len() <= max {
		return items.join(", ");
	}
	let mut out = items[..max].join(", ");
	let extra = items.len() - max;
	let _ = write!(out, " (+{extra} more)");
	out
}

#[cfg(test)]
mod tests {
	use aiden_encoding::base64::{Engine as _, STANDARD};

	use super::*;

	fn row_value<'a>(sheet: &'a FactSheet, label: &str) -> Option<&'a str> {
		sheet
			.rows
			.iter()
			.find(|r| r.label == label)
			.map(|r| r.value.as_str())
	}

	#[test]
	fn ics_extracts_vevent_with_unfolding_rrule_and_attendees() {
		let raw = concat!(
			"BEGIN:VCALENDAR\r\n",
			"VERSION:2.0\r\n",
			"PRODID:-//Test//Test//EN\r\n",
			"BEGIN:VEVENT\r\n",
			"SUMMARY:Quarterly Planning\r\n",
			"  Meeting\r\n",
			"DTSTART;TZID=America/New_York:20261215T093000\r\n",
			"DTEND;TZID=America/New_York:20261215T110000\r\n",
			"LOCATION:Conference Room A\\, Floor 3\r\n",
			"ORGANIZER;CN=\"Alice Smith\":mailto:alice@example.com\r\n",
			"ATTENDEE;CN=Bob Jones:mailto:bob@example.com\r\n",
			"ATTENDEE:mailto:carol@example.com\r\n",
			"RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;COUNT=6\r\n",
			"STATUS:CONFIRMED\r\n",
			"DESCRIPTION:Review Q4 goals\\nPrepare roadmap\\; bring slides.\r\n",
			"BEGIN:VALARM\r\n",
			"ACTION:DISPLAY\r\n",
			"DESCRIPTION:Alarm reminder must not overwrite event description\r\n",
			"END:VALARM\r\n",
			"END:VEVENT\r\n",
			"END:VCALENDAR\r\n",
		);
		let sheet = extract(Path::new("invite.ics"), raw.as_bytes()).expect("ics extracts");
		assert_eq!(sheet.kind.as_deref(), Some("Calendar Event"));
		assert_eq!(row_value(&sheet, "Summary"), Some("Quarterly Planning Meeting"));
		assert_eq!(row_value(&sheet, "Starts"), Some("2026-12-15 09:30 (America/New_York)"));
		assert_eq!(row_value(&sheet, "Ends"), Some("2026-12-15 11:00 (America/New_York)"));
		assert_eq!(row_value(&sheet, "Location"), Some("Conference Room A, Floor 3"));
		assert_eq!(row_value(&sheet, "Organizer"), Some("Alice Smith <alice@example.com>"));
		assert_eq!(
			row_value(&sheet, "Attendees"),
			Some("Bob Jones <bob@example.com>, carol@example.com")
		);
		assert_eq!(row_value(&sheet, "Recurrence"), Some("Every 2 weeks on Tue, Thu (6 times)"));
		assert_eq!(row_value(&sheet, "Status"), Some("Confirmed"));
		assert_eq!(
			row_value(&sheet, "Description"),
			Some("Review Q4 goals\nPrepare roadmap; bring slides.")
		);
	}

	#[test]
	fn ics_extracts_vtodo() {
		let raw = concat!(
			"BEGIN:VCALENDAR\r\n",
			"VERSION:2.0\r\n",
			"BEGIN:VTODO\r\n",
			"SUMMARY:Ship release\r\n",
			"DUE:20261220T180000Z\r\n",
			"STATUS:IN-PROCESS\r\n",
			"PERCENT-COMPLETE:75\r\n",
			"END:VTODO\r\n",
			"END:VCALENDAR\r\n",
		);
		let sheet = extract(Path::new("todo.ics"), raw.as_bytes()).expect("vtodo extracts");
		assert_eq!(sheet.kind.as_deref(), Some("Calendar Task"));
		assert_eq!(row_value(&sheet, "Summary"), Some("Ship release"));
		assert_eq!(row_value(&sheet, "Due"), Some("2026-12-20 18:00 UTC"));
		assert_eq!(row_value(&sheet, "Status"), Some("In process"));
		assert_eq!(row_value(&sheet, "Completed"), Some("75%"));
	}

	#[test]
	fn vcf_extracts_contact_fields_and_embedded_photo_cover() {
		let fake_png = b"\x89PNG\r\n\x1a\nCONTACTPHOTO";
		let photo_b64 = STANDARD.encode(fake_png);
		// Fold the base64 photo across two lines to test line unfolding.
		let (p1, p2) = photo_b64.split_at(photo_b64.len() / 2);
		let raw = format!(
			"BEGIN:VCARD\r\n\
			 VERSION:3.0\r\n\
			 N:Lovelace;Ada;;Lady;\r\n\
			 FN:Ada Lovelace\r\n\
			 ORG:Analytical Engine Labs;Research\r\n\
			 TITLE:Chief Mathematician\r\n\
			 EMAIL;TYPE=INTERNET,WORK:ada@example.org\r\n\
			 TEL;TYPE=CELL:+44 20 7946 0958\r\n\
			 ADR;TYPE=HOME:;;10 St James's Square;London;;SW1Y 4LE;UK\r\n\
			 URL:https://example.org/ada\r\n\
			 BDAY:18151210\r\n\
			 NOTE:First computer programmer\\nWrites notes.\r\n\
			 PHOTO;ENCODING=b;TYPE=PNG:{p1}\r\n {p2}\r\n\
			 END:VCARD\r\n"
		);

		let sheet = extract(Path::new("ada.vcf"), raw.as_bytes()).expect("vcf extracts");
		assert_eq!(sheet.kind.as_deref(), Some("Contact Card"));
		assert_eq!(row_value(&sheet, "Name"), Some("Ada Lovelace"));
		assert_eq!(row_value(&sheet, "Organization"), Some("Analytical Engine Labs, Research"));
		assert_eq!(row_value(&sheet, "Title"), Some("Chief Mathematician"));
		assert_eq!(row_value(&sheet, "Email (Work)"), Some("ada@example.org"));
		assert_eq!(row_value(&sheet, "Phone (Mobile)"), Some("+44 20 7946 0958"));
		assert_eq!(
			row_value(&sheet, "Address (Home)"),
			Some("10 St James's Square, London, SW1Y 4LE, UK")
		);
		assert_eq!(row_value(&sheet, "URL"), Some("https://example.org/ada"));
		assert_eq!(row_value(&sheet, "Birthday"), Some("1815-12-10"));
		assert_eq!(row_value(&sheet, "Note"), Some("First computer programmer\nWrites notes."));
		assert_eq!(sheet.cover.as_deref(), Some(fake_png.as_slice()));
	}

	#[test]
	fn vcf_supports_vcard4_data_uri_photo_and_n_fallback() {
		let fake_jpg = b"\xff\xd8\xff\xe0FAKEJPG";
		let b64 = STANDARD.encode(fake_jpg);
		let raw = format!(
			"BEGIN:VCARD\nVERSION:4.0\nN:Hopper;Grace;;Rear \
			 Admiral;\nTEL;TYPE=work:tel:+1-555-0100\nPHOTO:data:image/jpeg;base64,{b64}\nEND:VCARD\n"
		);
		let sheet = extract(Path::new("grace.vcf"), raw.as_bytes()).expect("vcard 4 extracts");
		assert_eq!(row_value(&sheet, "Name"), Some("Rear Admiral Grace Hopper"));
		assert_eq!(row_value(&sheet, "Phone (Work)"), Some("+1-555-0100"));
		assert_eq!(sheet.cover.as_deref(), Some(fake_jpg.as_slice()));
	}

	#[test]
	fn rejects_corrupt_truncated_and_wrong_content_safely() {
		assert_eq!(extract(Path::new("empty.ics"), b""), None);
		assert_eq!(extract(Path::new("wrong.ics"), b"Hello, world!\n"), None);
		assert_eq!(extract(Path::new("bin.vcf"), b"\x00\x01\x02BEGIN:VCARD"), None);

		// Truncated iCalendar without END tags still parses safely.
		let trunc_ics = b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Cut off\r\nDTSTART:bad-date";
		let sheet = extract(Path::new("trunc.ics"), trunc_ics).expect("truncated ics safe");
		assert_eq!(row_value(&sheet, "Summary"), Some("Cut off"));
		assert_eq!(row_value(&sheet, "Starts"), Some("bad-date"));

		// Truncated vCard with invalid base64 photo does not panic.
		let trunc_vcf = b"BEGIN:VCARD\r\nFN:Partial\r\nPHOTO;ENCODING=b:!!!not-base64";
		let sheet = extract(Path::new("trunc.vcf"), trunc_vcf).expect("truncated vcf safe");
		assert_eq!(row_value(&sheet, "Name"), Some("Partial"));
		assert!(sheet.cover.is_none());
	}
}
