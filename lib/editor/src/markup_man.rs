//! Unix manual page (`man` and `mdoc` macros, plain or gzip-compressed)
//! converter to Markdown for [`crate::markup::MarkupView`].
//!
//! Supports classic `man(7)` macros (`.TH`, `.SH`, `.SS`, `.PP`/`.P`/`.LP`,
//! `.TP`, `.IP`, `.B`, `.I`, `.BR`/`.BI`/`.RB`/`.RI`/`.IB`/`.IR`, `.RS`/`.RE`,
//! `.nf`/`.fi`/`.NF`/`.FI`/`.EX`/`.EE`, `.UR`/`.UE`, `.MT`/`.ME`, roff
//! escapes), BSD `mdoc(7)` macros (`.Dd`, `.Dt`, `.Os`, `.Sh`, `.Ss`, `.Pp`,
//! `.Nm`, `.Nd`, `.Fl`, `.Ar`, `.Op`, `.Cm`, `.Ic`, `.Ev`, `.Pa`, `.Xr`,
//! `.Sq`/`.Dq`/`.Qq`/`.Ql`, `.Li`, `.Dl`, `.Bd`/`.Ed`, `.Bl`/`.It`/`.El`,
//! `.Lk`, `.Mt`, `.Em`, `.Sy`, `.Va`, `.Fn`/`.Fa`, callable macro chaining),
//! and gzip-wrapped pages (e.g. `ls.1.gz`) inflated via
//! [`aiden_archive::gzip::inflate_with_limits`].

use std::{borrow::Cow, fmt::Write as _, path::Path};

use aiden_archive::{Limits, gzip};
use aiden_filetype::FileType;
use aiden_hash::HashMap;

use crate::markup::MarkupConverter;

/// Gzip magic header bytes (`ID1`, `ID2`).
const GZIP_MAGIC: &[u8] = b"\x1f\x8b";
/// Explicit man-page suffixes (unambiguous without inspecting roff markers).
const EXPLICIT_SUFFIXES: &[&str] = &[".man", ".mdoc", ".man.gz", ".mdoc.gz"];
/// Maximum length of a single logically joined continuation line (bytes).
const MAX_JOINED_LINE: usize = 64 * 1024;
/// Maximum recursion depth for `mdoc` callable macro evaluation.
const MAX_MDOC_DEPTH: usize = 32;
/// Maximum tracked nesting depth for `.RS`/`.RE` indents and `.Bl`/`.El` lists.
const MAX_NESTING: usize = 16;

/// Converter for Unix manual pages (`man` and `mdoc`, plain or gzip-wrapped).
pub const MAN_CONVERTER: MarkupConverter =
	MarkupConverter { name: "man", matches: matches_man, to_markdown: render_man };

/// Whether `head` at `path` is a man page (plain or gzip-compressed).
fn matches_man(path: &Path, head: &[u8]) -> bool {
	let Some(ty) = FileType::from_path(path) else {
		return false;
	};
	if ty != FileType::Man && ty.unwrapped() != Some(FileType::Man) {
		return false;
	}
	if head.starts_with(GZIP_MAGIC) {
		return true;
	}
	if has_nul(head) {
		return false;
	}
	let name = path
		.file_name()
		.map_or_default(|n| n.to_string_lossy().to_ascii_lowercase());
	EXPLICIT_SUFFIXES.iter().any(|s| name.ends_with(s)) || looks_like_roff(head)
}

/// Converts a plain or gzip-compressed `man`/`mdoc` file into Markdown.
fn render_man(path: &Path, bytes: &[u8]) -> Result<String, String> {
	let _span = tracing::debug_span!("markup_man_render", bytes = bytes.len()).entered();
	let raw = if bytes.starts_with(GZIP_MAGIC) {
		gzip::inflate_with_limits(bytes, Limits::DEFAULT).map_err(|e| e.to_string())?
	} else {
		Cow::Borrowed(bytes)
	};
	if has_nul(&raw) {
		return Err(aiden_i18n::tr!("data_markup.read_failed").into_owned());
	}
	let text: Cow<'_, str> = if let Ok(s) = std::str::from_utf8(&raw) {
		Cow::Borrowed(s.strip_prefix('\u{feff}').unwrap_or(s))
	} else {
		// Legacy Unix man pages occasionally use ISO-8859-1 bytes.
		let decoded: String = raw.iter().map(|&b| char::from(b)).collect();
		Cow::Owned(decoded)
	};
	let lines = preprocess_lines(&text);
	let is_mdoc = detect_mdoc(path, &lines);
	let out = if is_mdoc {
		render_mdoc(&lines)
	} else {
		render_classic_man(&lines)
	};
	Ok(out)
}

/// Lowercased file extension of `path`, if UTF-8.
fn extension(path: &Path) -> Option<String> {
	path.extension()?.to_str().map(str::to_ascii_lowercase)
}

/// Whether the leading sniff window of `bytes` contains a NUL byte.
fn has_nul(bytes: &[u8]) -> bool {
	bytes[..bytes.len().min(crate::SNIFF_LEN)].contains(&0)
}

/// Whether `head` contains at least one recognizable roff/`man`/`mdoc` request
/// or comment line.
fn looks_like_roff(head: &[u8]) -> bool {
	let slice = &head[..head.len().min(crate::SNIFF_LEN)];
	let slice = slice.strip_prefix(b"\xef\xbb\xbf").unwrap_or(slice);
	for raw_line in slice.split(|&b| b == b'\n') {
		let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
		let Some((&first, rest)) = line.split_first() else {
			continue;
		};
		if first != b'.' && first != b'\'' {
			continue;
		}
		let trimmed = trim_ascii_hspace_bytes(rest);
		if trimmed.starts_with(b"\\\"") || trimmed.starts_with(b"\\#") {
			return true;
		}
		let name_end = trimmed
			.iter()
			.position(|&b| !b.is_ascii_alphanumeric())
			.unwrap_or(trimmed.len());
		let name = &trimmed[..name_end];
		if let Ok(name_str) = std::str::from_utf8(name)
			&& is_known_roff_macro(name_str)
		{
			return true;
		}
	}
	false
}

/// Strips leading ASCII spaces and tabs from a byte slice.
const fn trim_ascii_hspace_bytes(mut bytes: &[u8]) -> &[u8] {
	while let Some((&b, rest)) = bytes.split_first() {
		if b == b' ' || b == b'\t' {
			bytes = rest;
		} else {
			break;
		}
	}
	bytes
}

/// Whether `name` is a known `man`, `mdoc`, or core roff macro/request name.
fn is_known_roff_macro(name: &str) -> bool {
	matches!(
		name,
		// Classic man(7)
		"TH" | "SH" | "SS" | "PP" | "P" | "LP" | "TP" | "TQ" | "IP" | "HP" | "B" | "I" | "SM"
			| "SB" | "BR" | "BI" | "RB" | "RI" | "IB" | "IR" | "RS" | "RE" | "NF" | "FI" | "EX"
			| "EE" | "UR" | "UE" | "MT" | "ME" | "SY" | "OP" | "YS" | "MR" | "AT" | "UC" | "PD"
			| "DT" | "IX" | "Sp" | "Vb" | "Ve"
			// BSD mdoc(7)
			| "Dd" | "Dt" | "Os" | "Sh" | "Ss" | "Pp" | "Lp" | "Nm" | "Nd" | "Fl" | "Ar" | "Op"
			| "Oo" | "Oc" | "Cm" | "Ic" | "Ev" | "Pa" | "Xr" | "Sq" | "Dq" | "Qq" | "Ql" | "Li"
			| "Dl" | "D1" | "Bd" | "Ed" | "Bl" | "It" | "El" | "Lk" | "Mt" | "Em" | "Sy" | "Va"
			| "Vt" | "Fn" | "Fa" | "Ft" | "Fo" | "Fc" | "In" | "Fd" | "Dv" | "Er" | "An" | "Ex"
			| "Rv" | "St" | "Sx" | "Ns" | "No" | "Sm" | "Bf" | "Ef" | "Pq" | "Bq" | "Aq" | "Brq"
			| "Pf" | "Ap" | "Rs" | "Re" | "At" | "Bx" | "Dx" | "Fx" | "Nx" | "Ox" | "Ux" | "Xo"
			| "Xc" | "Ta" | "Cd" | "Lb" | "Ms"
			// Core roff / preprocessors
			| "so" | "de" | "de1" | "am" | "ds" | "nr" | "if" | "ie" | "el" | "ig" | "nf" | "fi"
			| "br" | "sp" | "in" | "ti" | "ft" | "nh" | "hy" | "ad" | "na" | "ll" | "pl" | "po"
			| "ps" | "vs" | "ta" | "tr" | "rm" | "rn" | "cc" | "c2" | "ec" | "eo" | "do" | "mso"
			| "TS" | "TE" | "EQ" | "EN" | "PS" | "PE"
	)
}

/// Strips roff comments (`\"` and `\#`) and joins physical lines ending in an
/// unescaped backslash (`\`).
fn preprocess_lines(text: &str) -> Vec<String> {
	let mut result = Vec::new();
	let mut current = String::new();
	let mut continuing = false;

	for raw in text.lines() {
		let line = raw.strip_suffix('\r').unwrap_or(raw);
		let (stripped, ate_newline) = strip_roff_comment(line);
		let (piece, trailing_cont) = if ate_newline {
			(stripped, true)
		} else if has_odd_trailing_backslashes(stripped) {
			(&stripped[..stripped.len() - 1], true)
		} else {
			(stripped, false)
		};

		if continuing {
			if current.len().saturating_add(piece.len()) <= MAX_JOINED_LINE {
				current.push_str(piece);
			}
		} else {
			current.clear();
			current.push_str(piece);
		}

		if trailing_cont {
			continuing = true;
		} else {
			continuing = false;
			result.push(std::mem::take(&mut current));
		}
	}

	if continuing {
		result.push(current);
	}

	result
}

/// Strips an inline roff comment (`\"` or `\#`) from `line`, respecting `\\`.
///
/// Returns `(slice_before_comment, ate_newline)` where `ate_newline` is true
/// for groff's `\#` comment.
fn strip_roff_comment(line: &str) -> (&str, bool) {
	let bytes = line.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] == b'\\'
			&& let Some(&next) = bytes.get(i + 1)
		{
			if next == b'"' {
				let prefix = line[..i].trim_end_matches([' ', '\t']);
				return (prefix, false);
			}
			if next == b'#' {
				let prefix = line[..i].trim_end_matches([' ', '\t']);
				return (prefix, true);
			}
			i += 2;
			continue;
		}
		i += 1;
	}
	(line, false)
}

/// Whether `s` ends with an odd number of consecutive `\` characters.
fn has_odd_trailing_backslashes(s: &str) -> bool {
	let count = s.bytes().rev().take_while(|&b| b == b'\\').count();
	!count.is_multiple_of(2)
}

/// Splits a roff control line (starting with `.` or `'`) into `(macro_name,
/// rest_of_line)`. Returns `None` for non-control lines or bare empty control
/// lines (`.`).
fn split_macro_line(line: &str) -> Option<(&str, &str)> {
	let rest = line.strip_prefix('.').or_else(|| line.strip_prefix('\''))?;
	let rest = rest.trim_start_matches([' ', '\t']);
	if rest.is_empty() {
		return None;
	}
	let name_end = rest.find([' ', '\t']).unwrap_or(rest.len());
	let name = &rest[..name_end];
	let args = rest[name_end..].trim_start_matches([' ', '\t']);
	Some((name, args))
}

/// Whether `line` is a bare control line (`.`, `'`, or only whitespace after
/// the control character, such as a stripped `.\"` comment line).
fn is_empty_control_line(line: &str) -> bool {
	line
		.strip_prefix('.')
		.or_else(|| line.strip_prefix('\''))
		.is_some_and(|rest| rest.trim_matches([' ', '\t']).is_empty())
}

/// Auto-detects whether `lines` uses BSD `mdoc` (`true`) or classic `man`
/// (`false`).
fn detect_mdoc(path: &Path, lines: &[String]) -> bool {
	let mut mdoc_score: usize = 0;
	let mut man_score: usize = 0;
	for line in lines {
		let Some((name, _)) = split_macro_line(line) else {
			continue;
		};
		match name {
			"Dd" | "Dt" | "Sh" => mdoc_score += 3,
			"Os" | "Ss" | "Nm" | "Nd" | "Bl" | "Bd" | "Fl" | "Ar" | "Op" | "Xr" => mdoc_score += 1,
			"TH" | "SH" => man_score += 3,
			"SS" | "PP" | "LP" | "TP" | "IP" | "BR" | "BI" | "RB" | "RI" | "IB" | "IR" | "RS"
			| "RE" | "EX" => man_score += 1,
			_ => {},
		}
	}
	if mdoc_score != man_score {
		return mdoc_score > man_score;
	}
	// Tie-breaker: `.mdoc` or `.mdoc.gz` extension prefers mdoc.
	let ext = extension(path);
	if ext.as_deref() == Some("mdoc") {
		return true;
	}
	if ext.as_deref() == Some("gz") {
		return path
			.file_stem()
			.map(Path::new)
			.and_then(extension)
			.as_deref()
			== Some("mdoc");
	}
	false
}

// ---------------------------------------------------------------------------
// Roff inline font & escape decoding
// ---------------------------------------------------------------------------

/// Active inline roff font style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Font {
	/// Normal roman text (`\fR`, `\f1`).
	Roman,
	/// Bold text (`\fB`, `\f3`).
	Bold,
	/// Italic text (`\fI`, `\f2`).
	Italic,
	/// Bold-italic text (`\f(BI`, `\f[BI]`).
	BoldItalic,
	/// Monospace / constant-width text (`\fC`, `\f(CW`, `\f[CR]`).
	Code,
}

impl Font {
	/// Parses a roff font identifier (e.g. `"B"`, `"I"`, `"R"`, `"P"`, `"BI"`,
	/// `"CW"`, `"1"`, `"2"`, `"3"`, `""`).
	fn parse(name: &str, prev: Self) -> Self {
		match name {
			"" | "P" => prev,
			"R" | "1" => Self::Roman,
			"B" | "3" | "CB" | "HB" | "SB" => Self::Bold,
			"I" | "2" | "CI" | "HI" => Self::Italic,
			"BI" | "4" | "CBI" => Self::BoldItalic,
			"C" | "CW" | "CR" | "CO" => Self::Code,
			_ => Self::Roman,
		}
	}
}

/// Wraps `text` in Markdown formatting for `font`, keeping leading and trailing
/// whitespace outside the emphasis delimiters so CommonMark parses them
/// reliably.
fn wrap_style(text: &str, font: Font) -> String {
	if text.is_empty() {
		return String::new();
	}
	match font {
		Font::Roman => escape_md_inline(text),
		Font::Code => wrap_code_preserving_space(text),
		Font::Bold | Font::Italic | Font::BoldItalic => {
			let trimmed_start = text.trim_start_matches([' ', '\t']);
			let lead = &text[..text.len() - trimmed_start.len()];
			let core = trimmed_start.trim_end_matches([' ', '\t']);
			let trail = &trimmed_start[core.len()..];
			if core.is_empty() {
				return text.to_owned();
			}
			let escaped = escape_md_inline(core);
			let delim = match font {
				Font::Bold => "**",
				Font::Italic => "*",
				Font::BoldItalic => "***",
				Font::Roman | Font::Code => "",
			};
			let mut out = String::with_capacity(text.len() + delim.len() * 2);
			out.push_str(lead);
			out.push_str(delim);
			out.push_str(&escaped);
			out.push_str(delim);
			out.push_str(trail);
			out
		},
	}
}

/// Wraps `text` as an inline Markdown code span, keeping surrounding spaces
/// outside the backticks and choosing a fence longer than any embedded
/// backtick run.
fn wrap_code_preserving_space(text: &str) -> String {
	let trimmed_start = text.trim_start_matches([' ', '\t']);
	let lead = &text[..text.len() - trimmed_start.len()];
	let core = trimmed_start.trim_end_matches([' ', '\t']);
	let trail = &trimmed_start[core.len()..];
	if core.is_empty() {
		return text.to_owned();
	}
	let mut out = String::with_capacity(text.len() + 4);
	out.push_str(lead);
	push_inline_code(&mut out, core);
	out.push_str(trail);
	out
}

/// Appends `code` as a Markdown inline code span to `out`.
fn push_inline_code(out: &mut String, code: &str) {
	if code.is_empty() {
		return;
	}
	let mut max_run = 0usize;
	let mut cur_run = 0usize;
	for b in code.bytes() {
		if b == b'`' {
			cur_run += 1;
			max_run = max_run.max(cur_run);
		} else {
			cur_run = 0;
		}
	}
	let fence_len = max_run + 1;
	for _ in 0..fence_len {
		out.push('`');
	}
	let needs_pad = code.starts_with('`') || code.ends_with('`');
	if needs_pad {
		out.push(' ');
	}
	out.push_str(code);
	if needs_pad {
		out.push(' ');
	}
	for _ in 0..fence_len {
		out.push('`');
	}
}

/// Escapes characters in plain inline text that would otherwise trigger
/// unintended Markdown formatting (`\`, `*`, `` ` ``, `<`).
fn escape_md_inline(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	for ch in text.chars() {
		match ch {
			'\\' | '*' | '`' | '<' => {
				out.push('\\');
				out.push(ch);
			},
			_ => out.push(ch),
		}
	}
	out
}

/// Decodes roff escape sequences in `input`.
///
/// When `markdown_fonts` is `true`, `\fB`/`\fI`/`\fR`/`\fP`/`\fC` produce
/// Markdown inline styles starting from `initial_font`. When `false` (used for
/// preformatted code blocks, headings, and URLs), font escapes are stripped
/// and raw plain text is returned without Markdown escaping.
fn unescape_roff(
	input: &str,
	initial_font: Font,
	markdown_fonts: bool,
	strings: &HashMap<String, String>,
) -> String {
	let mut out = String::with_capacity(input.len());
	let mut span = String::new();
	let mut cur_font = initial_font;
	let mut prev_font = Font::Roman;

	let flush = |out: &mut String, span: &mut String, font: Font| {
		if span.is_empty() {
			return;
		}
		if markdown_fonts {
			out.push_str(&wrap_style(span, font));
		} else {
			out.push_str(span);
		}
		span.clear();
	};

	let bytes = input.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		if bytes[i] != b'\\' {
			let ch = input[i..].chars().next().unwrap_or('\0');
			span.push(ch);
			i += ch.len_utf8();
			continue;
		}
		i += 1;
		if i >= bytes.len() {
			break;
		}
		let next = input[i..].chars().next().unwrap_or('\0');
		i += next.len_utf8();
		match next {
			// Literal / punctuation escapes.
			'\\' | 'e' | 'E' => span.push('\\'),
			'-' => span.push('-'),
			'.' => span.push('.'),
			'\'' => span.push('\''),
			'`' => span.push('`'),
			'_' => span.push('_'),
			'+' => span.push('+'),
			' ' | '~' | '0' => span.push(' '),
			't' => span.push('\t'),
			// Zero-width / non-printing / italic corrections / break hints.
			'&' | ')' | '%' | ':' | '/' | ',' | '^' | '|' | 'c' | 'a' | '!' | '?' | 'p' | 'u'
			| 'd' | 'r' | '{' | '}' => {},
			// Font escape: `\fX`, `\f(XX`, `\f[NAME]`.
			'f' => {
				let (fname, advance) = parse_roff_ident(&input[i..]);
				i += advance;
				let new_font = Font::parse(fname, prev_font);
				if new_font != cur_font {
					flush(&mut out, &mut span, cur_font);
					prev_font = cur_font;
					cur_font = new_font;
				}
			},
			// Special character: `\(xx`.
			'(' => {
				if let Some(code) = take_two_chars(&input[i..]) {
					i += code.len();
					if let Some(rep) = roff_special_char(code) {
						span.push_str(rep);
					}
				}
			},
			// Bracketed special character: `\[name]` or `\[uXXXX]`.
			'[' => {
				if let Some(end) = input[i..].find(']') {
					let name = &input[i..i + end];
					i += end + 1;
					if let Some(rep) = roff_special_char(name) {
						span.push_str(rep);
					} else if let Some(ch) = parse_unicode_glyph(name) {
						span.push(ch);
					}
				}
			},
			// String interpolation: `\*x`, `\*(xx`, `\*[name]`.
			'*' => {
				let (sname, advance) = parse_roff_ident(&input[i..]);
				i += advance;
				if let Some(val) = lookup_roff_string(sname, strings) {
					span.push_str(val);
				}
			},
			// Decimal character code: `\N'code'`.
			'N' => {
				if let Some((arg, advance)) = parse_delimited_arg(&input[i..]) {
					i += advance;
					if let Ok(code) = arg.parse::<u32>()
						&& let Some(ch) = char::from_u32(code)
					{
						span.push(ch);
					}
				}
			},
			// Font size: `\s±N`, `\s[±N]`, `\s(±NN`, `\s'±N'`.
			's' => {
				i += skip_roff_size(&input[i..]);
			},
			// Number register / color / glyph class: `\nx`, `\n(xx`, `\n[name]`.
			'n' | 'm' | 'M' | 'g' | 'k' | 'F' | 'V' | 'Y' => {
				let (_, advance) = parse_roff_ident(&input[i..]);
				i += advance;
			},
			// Delimited argument escapes: `\h'...'`, `\v'...'`, `\w'...'`, etc.
			'h' | 'v' | 'w' | 'l' | 'L' | 'o' | 'b' | 'x' | 'X' | 'D' | 'S' | 'H' | 'C' | 'A'
			| 'B' | 'R' | 'Z' => {
				if let Some((_, advance)) = parse_delimited_arg(&input[i..]) {
					i += advance;
				}
			},
			// Zero-width overprint `\zc`: emit `c`.
			'z' => {
				if let Some(ch) = input[i..].chars().next() {
					i += ch.len_utf8();
					span.push(ch);
				}
			},
			// Unknown escape: emit character verbatim.
			other => span.push(other),
		}
	}

	flush(&mut out, &mut span, cur_font);
	out
}

/// Parses a roff identifier after `\f`, `\*`, `\n`, etc.: either `[name]`,
/// `(xx`, or a single char `x`. Returns `(name, bytes_consumed)`.
fn parse_roff_ident(s: &str) -> (&str, usize) {
	if let Some(rest) = s.strip_prefix('[') {
		if let Some(end) = rest.find(']') {
			return (&rest[..end], end + 2);
		}
		return (rest, s.len());
	}
	if let Some(rest) = s.strip_prefix('(') {
		if let Some(two) = take_two_chars(rest) {
			return (two, 1 + two.len());
		}
		return (rest, s.len());
	}
	if let Some(ch) = s.chars().next() {
		let len = ch.len_utf8();
		return (&s[..len], len);
	}
	("", 0)
}

/// Takes up to the first two UTF-8 characters of `s` as a subslice.
fn take_two_chars(s: &str) -> Option<&str> {
	let mut chars = s.chars();
	let c1 = chars.next()?;
	let len = match chars.next() {
		Some(c2) => c1.len_utf8() + c2.len_utf8(),
		None => c1.len_utf8(),
	};
	Some(&s[..len])
}

/// Parses a roff delimited argument such as `'...'`. Returns `(inner,
/// bytes_consumed)`.
fn parse_delimited_arg(s: &str) -> Option<(&str, usize)> {
	let delim = s.chars().next()?;
	let dlen = delim.len_utf8();
	let rest = &s[dlen..];
	let end = rest.find(delim)?;
	Some((&rest[..end], dlen + end + dlen))
}

/// Skips a roff `\s` size escape payload, returning bytes consumed.
fn skip_roff_size(s: &str) -> usize {
	let mut i = 0;
	let bytes = s.as_bytes();
	if bytes.get(i).is_some_and(|&b| b == b'+' || b == b'-') {
		i += 1;
	}
	match bytes.get(i) {
		Some(&b'[') => s[i + 1..].find(']').map_or(s.len(), |end| i + 1 + end + 1),
		Some(&b'(') => {
			let rest = &s[i + 1..];
			i + 1 + take_two_chars(rest).map_or(0, str::len)
		},
		Some(&b'\'') => parse_delimited_arg(&s[i..]).map_or(i + 1, |(_, adv)| i + adv),
		Some(&b) if b.is_ascii_digit() => {
			let mut end = i + 1;
			// Traditional troff: `\s10`..`\s39` are two-digit sizes.
			if (b == b'1' || b == b'2' || b == b'3') && bytes.get(end).is_some_and(u8::is_ascii_digit)
			{
				end += 1;
			}
			end
		},
		_ => i,
	}
}

/// Looks up a roff string (`\*x`, `\*(xx`, `\*[name]`) in user `.ds`
/// definitions and common built-in strings.
fn lookup_roff_string<'a>(name: &str, strings: &'a HashMap<String, String>) -> Option<&'a str> {
	if let Some(val) = strings.get(name) {
		return Some(val.as_str());
	}
	Some(match name {
		"R" => "®",
		"Tm" => "™",
		"lq" | "Lq" => "“",
		"rq" | "Rq" => "”",
		"S" => "",
		_ => return None,
	})
}

/// Maps common roff `\(xx` and `\[name]` special character names to Unicode.
fn roff_special_char(name: &str) -> Option<&'static str> {
	Some(match name {
		"em" => "—",
		"en" => "–",
		"hy" => "-",
		"mi" => "−",
		"dq" => "\"",
		"aq" => "'",
		"lq" => "“",
		"rq" => "”",
		"oq" => "‘",
		"cq" => "’",
		"ga" => "`",
		"rs" => "\\",
		"ti" => "~",
		"ha" => "^",
		"at" => "@",
		"sh" => "#",
		"Do" => "$",
		"bu" => "•",
		"ci" => "○",
		"co" => "©",
		"rg" => "®",
		"tm" => "™",
		"de" => "°",
		"dg" => "†",
		"dd" => "‡",
		"sc" => "§",
		"+-" => "±",
		"mu" => "×",
		"di" => "÷",
		"<=" => "≤",
		">=" => "≥",
		"!=" => "≠",
		"==" => "≡",
		"~=" => "≈",
		"ap" => "∼",
		"->" => "→",
		"<-" => "←",
		"ua" => "↑",
		"da" => "↓",
		"=>" => "⇒",
		"<>" => "↔",
		"12" => "½",
		"14" => "¼",
		"34" => "¾",
		"eu" | "Eu" => "€",
		"Po" => "£",
		"Ye" => "¥",
		"ct" => "¢",
		"ss" => "ß",
		"ae" => "æ",
		"AE" => "Æ",
		"oe" => "œ",
		"OE" => "Œ",
		"lB" => "[",
		"rB" => "]",
		"lC" => "{",
		"rC" => "}",
		"la" => "⟨",
		"ra" => "⟩",
		"ba" => "|",
		"or" => "|",
		"sl" => "/",
		"eq" => "=",
		"pl" => "+",
		"sp" => " ",
		"~ " => "\u{00a0}",
		_ => return None,
	})
}

/// Decodes a groff Unicode glyph name such as `u00A9` or `u2014`.
fn parse_unicode_glyph(name: &str) -> Option<char> {
	let hex = name.strip_prefix('u')?;
	if !(4..=6).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
		return None;
	}
	u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

// ---------------------------------------------------------------------------
// Argument tokenizer shared by `man` and `mdoc`
// ---------------------------------------------------------------------------

/// Parses whitespace-separated roff macro arguments with `"..."` quoting and
/// `""` escaped quotes inside quoted strings.
fn parse_roff_args(input: &str) -> Vec<String> {
	let mut args = Vec::new();
	let bytes = input.as_bytes();
	let mut i = 0;
	while i < bytes.len() {
		while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
			i += 1;
		}
		if i >= bytes.len() {
			break;
		}
		if bytes[i] == b'"' {
			i += 1;
			let mut arg = String::new();
			while i < bytes.len() {
				if bytes[i] == b'"' {
					if bytes.get(i + 1) == Some(&b'"') {
						arg.push('"');
						i += 2;
					} else {
						i += 1;
						break;
					}
				} else {
					let ch = input[i..].chars().next().unwrap_or('\0');
					arg.push(ch);
					i += ch.len_utf8();
				}
			}
			args.push(arg);
		} else {
			let start = i;
			while i < bytes.len() && bytes[i] != b' ' && bytes[i] != b'\t' {
				i += 1;
			}
			args.push(input[start..i].to_owned());
		}
	}
	args
}

/// Appends a fenced Markdown code block to `out`, choosing a backtick fence
/// longer than any backtick run inside `lines`.
fn push_code_block(out: &mut String, lines: &[String]) {
	if lines.is_empty() {
		return;
	}
	let mut max_run = 0usize;
	for line in lines {
		let mut run = 0usize;
		for b in line.bytes() {
			if b == b'`' {
				run += 1;
				max_run = max_run.max(run);
			} else {
				run = 0;
			}
		}
	}
	let fence_len = max_run.max(2) + 1;
	ensure_blank_line(out);
	for _ in 0..fence_len {
		out.push('`');
	}
	out.push('\n');
	for line in lines {
		out.push_str(line);
		out.push('\n');
	}
	for _ in 0..fence_len {
		out.push('`');
	}
	out.push('\n');
}

/// Ensures `out` ends with a blank line (unless `out` is empty).
fn ensure_blank_line(out: &mut String) {
	if out.is_empty() {
		return;
	}
	if !out.ends_with('\n') {
		out.push('\n');
	}
	if !out.ends_with("\n\n") {
		out.push('\n');
	}
}

/// Appends a paragraph or indented/blockquote paragraph to `out`.
fn push_paragraph(out: &mut String, text: &str, quote_depth: usize, bullet_prefix: Option<&str>) {
	let trimmed = text.trim();
	if trimmed.is_empty() {
		return;
	}
	ensure_blank_line(out);
	if let Some(prefix) = bullet_prefix {
		let indent = "  ".repeat(quote_depth);
		for (idx, line) in trimmed.lines().enumerate() {
			if idx == 0 {
				let _ = writeln!(out, "{indent}{prefix}{line}");
			} else {
				let _ = writeln!(out, "{indent}  {line}");
			}
		}
		return;
	}
	if quote_depth > 0 {
		let prefix = "> ".repeat(quote_depth);
		for line in trimmed.lines() {
			let _ = writeln!(out, "{prefix}{line}");
		}
	} else {
		out.push_str(trimmed);
		out.push('\n');
	}
}

/// Appends `piece` to an inline buffer `buf`, inserting a single space when
/// needed.
fn append_inline(buf: &mut String, piece: &str) {
	if piece.is_empty() {
		return;
	}
	if !buf.is_empty()
		&& !buf.ends_with([' ', '\n', '\t', '('])
		&& !piece.starts_with([' ', '\n', '\t'])
	{
		buf.push(' ');
	}
	buf.push_str(piece);
}

// ---------------------------------------------------------------------------
// Classic man(7) renderer
// ---------------------------------------------------------------------------

/// Pending single-line target for a `man(7)` macro that applies to the next
/// line when given no inline arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingManLine {
	/// None.
	None,
	/// `.SH` with no arguments: next line is the section heading.
	Section,
	/// `.SS` with no arguments: next line is the subsection heading.
	Subsection,
	/// `.TP` / `.TQ`: next line is the definition tag.
	Tag,
	/// `.B` / `.SB` with no arguments: next line is bold.
	Bold,
	/// `.I` with no arguments: next line is italic.
	Italic,
}

/// Active `.UR`/`.UE` or `.MT`/`.ME` link being accumulated.
struct PendingLink {
	/// Target URL or `mailto:` URL.
	url:  String,
	/// Link text collected between the open and close macros.
	text: String,
}

/// State for the classic `man(7)` renderer.
struct ManState {
	/// Rendered Markdown output.
	out:            String,
	/// Current inline paragraph buffer.
	para:           String,
	/// Current `.RS`/`.RE` indentation depth.
	rs_depth:       usize,
	/// Whether the current paragraph is the body of a `.TP`/`.IP` entry.
	in_tagged_body: bool,
	/// Pending bullet/numbered list prefix for the current `.IP` paragraph.
	ip_bullet:      Option<String>,
	/// Macro expecting its argument on the next input line.
	pending:        PendingManLine,
	/// Whether we are inside a preformatted block (`.nf`/`.NF`/`.EX`/`.Vb`).
	preformatted:   bool,
	/// Lines accumulated inside the current preformatted block.
	pre_lines:      Vec<String>,
	/// Active `.UR` or `.MT` link.
	link:           Option<PendingLink>,
	/// User-defined roff strings from `.ds`.
	strings:        HashMap<String, String>,
	/// Whether we are skipping lines inside `.de`/`.am`/`.ig` until this end
	/// marker (e.g. `"."` for `..`).
	skip_until:     Option<String>,
	/// Nesting depth of skipped `\{` ... `\}` conditional blocks.
	skip_cond:      usize,
	/// Active `.TS` ... `.TE` table accumulator.
	in_table:       bool,
	/// Table tab separator character (default `\t`).
	table_sep:      char,
	/// Whether we have finished reading the `.TS` format section.
	table_in_body:  bool,
	/// Collected table rows.
	table_rows:     Vec<Vec<String>>,
}

impl ManState {
	/// Creates a fresh renderer state.
	fn new() -> Self {
		Self {
			out:            String::new(),
			para:           String::new(),
			rs_depth:       0,
			in_tagged_body: false,
			ip_bullet:      None,
			pending:        PendingManLine::None,
			preformatted:   false,
			pre_lines:      Vec::new(),
			link:           None,
			strings:        HashMap::default(),
			skip_until:     None,
			skip_cond:      0,
			in_table:       false,
			table_sep:      '\t',
			table_in_body:  false,
			table_rows:     Vec::new(),
		}
	}

	/// Effective blockquote depth for the current paragraph.
	const fn quote_depth(&self) -> usize {
		let extra = if self.in_tagged_body && self.ip_bullet.is_none() {
			1
		} else {
			0
		};
		let depth = self.rs_depth + extra;
		if depth > MAX_NESTING {
			MAX_NESTING
		} else {
			depth
		}
	}

	/// Flushes any pending `.UR`/`.MT` link into `self.para`.
	fn flush_link(&mut self, trailing_punct: &str) {
		let Some(link) = self.link.take() else {
			return;
		};
		let label = link.text.trim();
		let display = if label.is_empty() {
			link.url.strip_prefix("mailto:").unwrap_or(&link.url)
		} else {
			label
		};
		let mut md = format!("[{display}]({})", link.url);
		if !trailing_punct.is_empty() {
			md.push_str(trailing_punct);
		}
		append_inline(&mut self.para, &md);
	}

	/// Flushes the current paragraph buffer to `self.out`.
	fn flush_para(&mut self) {
		if self.link.is_some() {
			self.flush_link("");
		}
		if self.para.trim().is_empty() {
			self.para.clear();
			return;
		}
		let text = std::mem::take(&mut self.para);
		let bullet = self.ip_bullet.take();
		let depth = if bullet.is_some() {
			self.rs_depth
		} else {
			self.quote_depth()
		};
		push_paragraph(&mut self.out, &text, depth, bullet.as_deref());
	}

	/// Flushes an active preformatted block to `self.out`.
	fn flush_pre(&mut self) {
		if !self.preformatted {
			return;
		}
		self.preformatted = false;
		let lines = std::mem::take(&mut self.pre_lines);
		push_code_block(&mut self.out, &lines);
	}

	/// Flushes an active `.TS`...`.TE` table to `self.out`.
	fn flush_table(&mut self) {
		self.in_table = false;
		self.table_in_body = false;
		let rows = std::mem::take(&mut self.table_rows);
		emit_markdown_table(&mut self.out, &rows);
	}

	/// Emits a formatted text fragment either into the pending target
	/// (heading, tag, link) or into the current paragraph.
	fn emit_inline(&mut self, fragment: &str) {
		if fragment.is_empty() {
			return;
		}
		if let Some(link) = self.link.as_mut() {
			append_inline(&mut link.text, fragment);
			return;
		}
		match self.pending {
			PendingManLine::Section => {
				self.pending = PendingManLine::None;
				ensure_blank_line(&mut self.out);
				let _ = writeln!(self.out, "## {}", fragment.trim());
			},
			PendingManLine::Subsection => {
				self.pending = PendingManLine::None;
				ensure_blank_line(&mut self.out);
				let _ = writeln!(self.out, "### {}", fragment.trim());
			},
			PendingManLine::Tag => {
				self.pending = PendingManLine::None;
				let depth = self.rs_depth;
				push_paragraph(&mut self.out, fragment, depth, None);
				self.in_tagged_body = true;
			},
			PendingManLine::None | PendingManLine::Bold | PendingManLine::Italic => {
				append_inline(&mut self.para, fragment);
			},
		}
	}

	/// Formats an alternating-font macro (`.BR`, `.BI`, `.RB`, `.RI`, `.IB`,
	/// `.IR`) and emits it.
	fn emit_alternating(&mut self, args_str: &str, even: Font, odd: Font) {
		let args = parse_roff_args(args_str);
		if args.is_empty() {
			return;
		}
		let mut combined = String::new();
		for (idx, arg) in args.iter().enumerate() {
			let font = if idx.is_multiple_of(2) { even } else { odd };
			let rendered = unescape_roff(arg, font, true, &self.strings);
			combined.push_str(&rendered);
		}
		self.emit_inline(&combined);
	}

	/// Processes a single preprocessed line.
	fn process_line(&mut self, line: &str) {
		// Inside `.de` / `.am` / `.ig` block: wait for closing marker.
		if let Some(end_marker) = self.skip_until.as_deref() {
			let trimmed = line.trim();
			if trimmed == format!(".{end_marker}")
				|| (end_marker == "." && (trimmed == ".." || trimmed == "."))
			{
				self.skip_until = None;
			}
			return;
		}

		// Inside a skipped multi-line conditional `\{` ... `\}`.
		if self.skip_cond > 0 {
			if line.contains("\\{") {
				self.skip_cond = self.skip_cond.saturating_add(1);
			}
			if line.contains("\\}") {
				self.skip_cond = self.skip_cond.saturating_sub(1);
			}
			return;
		}

		// Inside `.TS` ... `.TE` table.
		if self.in_table {
			if let Some((name, _)) = split_macro_line(line)
				&& name == "TE"
			{
				self.flush_table();
				return;
			}
			self.process_table_line(line);
			return;
		}

		// Inside preformatted block (`.nf`/`.NF`/`.EX`/`.Vb`).
		if self.preformatted {
			if let Some((name, args)) = split_macro_line(line) {
				match name {
					"fi" | "FI" | "EE" | "Ve" => {
						self.flush_pre();
						return;
					},
					"SH" | "SS" | "TH" => {
						self.flush_pre();
						self.process_macro(name, args);
						return;
					},
					"sp" => {
						self.pre_lines.push(String::new());
						return;
					},
					"br" => return,
					"B" | "I" | "SM" | "SB" => {
						let joined = parse_roff_args(args).join(" ");
						self
							.pre_lines
							.push(unescape_roff(&joined, Font::Roman, false, &self.strings));
						return;
					},
					"BR" | "BI" | "RB" | "RI" | "IB" | "IR" => {
						let joined = parse_roff_args(args).concat();
						self
							.pre_lines
							.push(unescape_roff(&joined, Font::Roman, false, &self.strings));
						return;
					},
					_ => {},
				}
			}
			if is_empty_control_line(line) {
				return;
			}
			self
				.pre_lines
				.push(unescape_roff(line, Font::Roman, false, &self.strings));
			return;
		}

		// Bare empty control line (e.g. from stripped `.\"` comment).
		if is_empty_control_line(line) {
			return;
		}

		// Blank line in classic man acts as a paragraph break.
		if line.trim().is_empty() {
			self.flush_para();
			return;
		}

		// Control / macro line.
		if let Some((name, args)) = split_macro_line(line) {
			self.process_macro(name, args);
			return;
		}

		// Plain text line.
		let font = match self.pending {
			PendingManLine::Bold => {
				self.pending = PendingManLine::None;
				Font::Bold
			},
			PendingManLine::Italic => {
				self.pending = PendingManLine::None;
				Font::Italic
			},
			_ => Font::Roman,
		};
		let plain_heading =
			matches!(self.pending, PendingManLine::Section | PendingManLine::Subsection);
		let rendered = unescape_roff(line, font, !plain_heading, &self.strings);
		self.emit_inline(&rendered);
	}

	/// Processes one line inside a `.TS` ... `.TE` table.
	fn process_table_line(&mut self, line: &str) {
		let trimmed = line.trim();
		if trimmed.is_empty() || is_empty_control_line(line) {
			return;
		}
		if !self.table_in_body {
			if let Some(pos) = trimmed.find("tab(")
				&& let Some(sep) = trimmed[pos + 4..].chars().next()
			{
				self.table_sep = sep;
			}
			if trimmed.ends_with('.') {
				self.table_in_body = true;
			}
			return;
		}
		if trimmed == "_" || trimmed == "=" {
			return;
		}
		let cells: Vec<String> = line
			.split(self.table_sep)
			.map(|cell| unescape_roff(cell.trim(), Font::Roman, true, &self.strings))
			.collect();
		self.table_rows.push(cells);
	}

	/// Dispatches one classic `man(7)` macro/request.
	fn process_macro(&mut self, name: &str, args: &str) {
		match name {
			"TH" => {
				self.flush_para();
				self.in_tagged_body = false;
				let parts = parse_roff_args(args);
				let title = parts
					.first()
					.map_or_else(String::new, |s| unescape_roff(s, Font::Roman, false, &self.strings));
				let section = parts
					.get(1)
					.map_or_else(String::new, |s| unescape_roff(s, Font::Roman, false, &self.strings));
				if !title.is_empty() {
					ensure_blank_line(&mut self.out);
					if section.is_empty() {
						let _ = writeln!(self.out, "# {title}");
					} else {
						let _ = writeln!(self.out, "# {title}({section})");
					}
				}
				let mut meta = Vec::new();
				for idx in [4, 3, 2] {
					if let Some(val) = parts.get(idx) {
						let clean = unescape_roff(val, Font::Roman, false, &self.strings);
						let clean = clean.trim();
						if !clean.is_empty() {
							meta.push(clean.to_owned());
						}
					}
				}
				if !meta.is_empty() {
					ensure_blank_line(&mut self.out);
					let _ = writeln!(self.out, "*{}*", meta.join(" · "));
				}
			},
			"SH" => {
				self.flush_para();
				self.in_tagged_body = false;
				self.rs_depth = 0;
				let joined = parse_roff_args(args).join(" ");
				let heading = unescape_roff(&joined, Font::Roman, false, &self.strings);
				let heading = heading.trim();
				if heading.is_empty() {
					self.pending = PendingManLine::Section;
				} else {
					ensure_blank_line(&mut self.out);
					let _ = writeln!(self.out, "## {heading}");
				}
			},
			"SS" => {
				self.flush_para();
				self.in_tagged_body = false;
				let joined = parse_roff_args(args).join(" ");
				let heading = unescape_roff(&joined, Font::Roman, false, &self.strings);
				let heading = heading.trim();
				if heading.is_empty() {
					self.pending = PendingManLine::Subsection;
				} else {
					ensure_blank_line(&mut self.out);
					let _ = writeln!(self.out, "### {heading}");
				}
			},
			"PP" | "P" | "LP" | "Sp" | "HP" => {
				self.flush_para();
				self.in_tagged_body = false;
				self.ip_bullet = None;
			},
			"TP" => {
				self.flush_para();
				self.in_tagged_body = false;
				self.ip_bullet = None;
				self.pending = PendingManLine::Tag;
			},
			"TQ" => {
				// Additional tag sharing the upcoming `.TP` body.
				self.flush_para();
				self.pending = PendingManLine::Tag;
			},
			"IP" => {
				self.flush_para();
				self.in_tagged_body = false;
				self.ip_bullet = None;
				let parts = parse_roff_args(args);
				let raw_tag = parts.first().map_or("", String::as_str);
				let plain_tag = unescape_roff(raw_tag, Font::Roman, false, &self.strings);
				let plain_trim = plain_tag.trim();
				if plain_trim.is_empty() {
					self.in_tagged_body = true;
				} else if is_bullet_marker(plain_trim) {
					self.ip_bullet = Some(String::from("- "));
				} else if is_numbered_marker(plain_trim) {
					self.ip_bullet = Some(format!("{plain_trim} "));
				} else {
					let styled = unescape_roff(raw_tag, Font::Roman, true, &self.strings);
					push_paragraph(&mut self.out, &styled, self.rs_depth, None);
					self.in_tagged_body = true;
				}
			},
			"RS" => {
				self.flush_para();
				self.rs_depth = (self.rs_depth + 1).min(MAX_NESTING);
			},
			"RE" => {
				self.flush_para();
				self.in_tagged_body = false;
				self.rs_depth = self.rs_depth.saturating_sub(1);
			},
			"nf" | "NF" | "EX" | "Vb" => {
				self.flush_para();
				self.preformatted = true;
				self.pre_lines.clear();
			},
			"fi" | "FI" | "EE" | "Ve" => {
				self.flush_pre();
			},
			"B" | "SB" => {
				let parts = parse_roff_args(args);
				if parts.is_empty() {
					self.pending = PendingManLine::Bold;
				} else {
					let joined = parts.join(" ");
					let rendered = unescape_roff(&joined, Font::Bold, true, &self.strings);
					self.emit_inline(&rendered);
				}
			},
			"I" => {
				let parts = parse_roff_args(args);
				if parts.is_empty() {
					self.pending = PendingManLine::Italic;
				} else {
					let joined = parts.join(" ");
					let rendered = unescape_roff(&joined, Font::Italic, true, &self.strings);
					self.emit_inline(&rendered);
				}
			},
			"SM" => {
				let parts = parse_roff_args(args);
				if !parts.is_empty() {
					let joined = parts.join(" ");
					let rendered = unescape_roff(&joined, Font::Roman, true, &self.strings);
					self.emit_inline(&rendered);
				}
			},
			"BR" => self.emit_alternating(args, Font::Bold, Font::Roman),
			"BI" => self.emit_alternating(args, Font::Bold, Font::Italic),
			"RB" => self.emit_alternating(args, Font::Roman, Font::Bold),
			"RI" => self.emit_alternating(args, Font::Roman, Font::Italic),
			"IB" => self.emit_alternating(args, Font::Italic, Font::Bold),
			"IR" => self.emit_alternating(args, Font::Italic, Font::Roman),
			"UR" => {
				let parts = parse_roff_args(args);
				let url = parts
					.first()
					.map_or_else(String::new, |s| unescape_roff(s, Font::Roman, false, &self.strings));
				if !url.is_empty() {
					self.link = Some(PendingLink { url, text: String::new() });
				}
			},
			"UE" => {
				let joined = parse_roff_args(args).join("");
				let punct = unescape_roff(&joined, Font::Roman, false, &self.strings);
				self.flush_link(&punct);
			},
			"MT" => {
				let parts = parse_roff_args(args);
				let addr = parts
					.first()
					.map_or_else(String::new, |s| unescape_roff(s, Font::Roman, false, &self.strings));
				if !addr.is_empty() {
					let url = if addr.starts_with("mailto:") {
						addr
					} else {
						format!("mailto:{addr}")
					};
					self.link = Some(PendingLink { url, text: String::new() });
				}
			},
			"ME" => {
				let joined = parse_roff_args(args).join("");
				let punct = unescape_roff(&joined, Font::Roman, false, &self.strings);
				self.flush_link(&punct);
			},
			"SY" => {
				self.flush_para();
				let joined = parse_roff_args(args).join(" ");
				let cmd = unescape_roff(&joined, Font::Bold, true, &self.strings);
				self.emit_inline(&cmd);
			},
			"OP" => {
				let parts = parse_roff_args(args);
				if let Some(opt) = parts.first() {
					let opt_md = unescape_roff(opt, Font::Bold, true, &self.strings);
					let md = if let Some(arg) = parts.get(1) {
						let arg_md = unescape_roff(arg, Font::Italic, true, &self.strings);
						format!("[{opt_md} {arg_md}]")
					} else {
						format!("[{opt_md}]")
					};
					self.emit_inline(&md);
				}
			},
			"YS" => {
				self.flush_para();
			},
			"MR" => {
				let parts = parse_roff_args(args);
				if let Some(title) = parts.first() {
					let t = unescape_roff(title, Font::Bold, true, &self.strings);
					let sec = parts.get(1).map_or_else(String::new, |s| {
						unescape_roff(s, Font::Roman, false, &self.strings)
					});
					let punct = parts.get(2).map_or_else(String::new, |s| {
						unescape_roff(s, Font::Roman, false, &self.strings)
					});
					let md = if sec.is_empty() {
						format!("{t}{punct}")
					} else {
						format!("{t}({sec}){punct}")
					};
					self.emit_inline(&md);
				}
			},
			"br" => {
				if !self.para.is_empty() {
					self.para.push_str("  \n");
				}
			},
			"sp" => {
				self.flush_para();
			},
			"so" => {
				self.flush_para();
				let target = args.trim();
				if !target.is_empty() {
					let mut msg = String::from("See ");
					push_inline_code(&mut msg, target);
					msg.push('.');
					push_paragraph(&mut self.out, &msg, self.rs_depth, None);
				}
			},
			"ds" => {
				let trimmed = args.trim_start();
				if let Some(split) = trimmed.find([' ', '\t']) {
					let key = trimmed[..split].to_owned();
					let val = trimmed[split..].trim_start_matches([' ', '\t']);
					let val = val.strip_prefix('"').unwrap_or(val);
					let decoded = unescape_roff(val, Font::Roman, false, &self.strings);
					if self.strings.len() < 256 {
						self.strings.insert(key, decoded);
					}
				}
			},
			"de" | "de1" | "am" | "am1" => {
				let parts = parse_roff_args(args);
				let end = parts.get(1).cloned().unwrap_or_else(|| String::from("."));
				self.skip_until = Some(end);
			},
			"ig" => {
				let parts = parse_roff_args(args);
				let end = parts.first().cloned().unwrap_or_else(|| String::from("."));
				self.skip_until = Some(end);
			},
			"if" | "ie" | "el" => {
				if args.contains("\\{") && !args.contains("\\}") {
					self.skip_cond = self.skip_cond.saturating_add(1);
				}
			},
			"TS" => {
				self.flush_para();
				self.in_table = true;
				self.table_sep = '\t';
				self.table_in_body = false;
				self.table_rows.clear();
			},
			"TE" => {
				self.flush_table();
			},
			// Non-content formatting/layout requests: ignore cleanly.
			_ => {},
		}
	}

	/// Finalizes any open blocks and returns the Markdown string.
	fn finish(mut self) -> String {
		self.flush_pre();
		if self.in_table {
			self.flush_table();
		}
		self.flush_para();
		self.out
	}
}

/// Renders preprocessed classic `man(7)` lines to Markdown.
fn render_classic_man(lines: &[String]) -> String {
	let mut state = ManState::new();
	for line in lines {
		state.process_line(line);
	}
	state.finish()
}

/// Whether `tag` represents a bullet marker in `.IP`.
fn is_bullet_marker(tag: &str) -> bool {
	matches!(tag, "•" | "○" | "*" | "-" | "o" | "+")
}

/// Whether `tag` represents a simple ordered list marker (e.g. `"1."`, `"2."`).
fn is_numbered_marker(tag: &str) -> bool {
	tag.strip_suffix('.')
		.is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Emits a Markdown pipe table from `rows`.
fn emit_markdown_table(out: &mut String, rows: &[Vec<String>]) {
	if rows.is_empty() {
		return;
	}
	let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
	if cols == 0 {
		return;
	}
	ensure_blank_line(out);
	let write_row = |out: &mut String, row: &[String]| {
		out.push('|');
		for c in 0..cols {
			let cell = row.get(c).map_or("", String::as_str).replace('|', "\\|");
			let _ = write!(out, " {cell} |");
		}
		out.push('\n');
	};
	write_row(out, &rows[0]);
	out.push('|');
	for _ in 0..cols {
		out.push_str(" --- |");
	}
	out.push('\n');
	for row in &rows[1..] {
		write_row(out, row);
	}
}

// ---------------------------------------------------------------------------
// BSD mdoc(7) renderer with callable macro chaining
// ---------------------------------------------------------------------------

/// Active `.Bl` list style.
#[derive(Clone, Debug)]
enum MdocListKind {
	/// `-bullet`, `-dash`, `-hyphen`.
	Bullet,
	/// `-enum` with running 1-based counter.
	Enum(usize),
	/// `-tag`, `-hang`, `-ohang`, `-inset`, `-diag`.
	Tag,
	/// `-item`.
	Item,
	/// `-column`: accumulated rows flushed as a table on `.El`.
	Column(Vec<Vec<String>>),
}

/// Active `.Bd` display style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MdocDisplayKind {
	/// `-literal` or `-unfilled`: fenced code block.
	Literal,
	/// `-ragged`, `-filled`, `-centered`: indented blockquote.
	Blockquote,
}

/// Active multi-line `.Fo` ... `.Fc` function signature accumulator.
struct PendingFunc {
	/// Function name.
	name: String,
	/// Collected `.Fa` parameters.
	args: Vec<String>,
}

/// State for the BSD `mdoc(7)` renderer.
struct MdocState {
	/// Rendered Markdown output.
	out:            String,
	/// Current inline paragraph buffer.
	para:           String,
	/// Document title from `.Dt`.
	title:          String,
	/// Document section from `.Dt`.
	section:        String,
	/// Document architecture from `.Dt`.
	arch:           String,
	/// Document date from `.Dd`.
	date:           String,
	/// Operating system from `.Os`.
	os:             String,
	/// Whether the top `# TITLE(section)` header has been emitted.
	header_emitted: bool,
	/// Default command name remembered from the first `.Nm` with an argument.
	doc_name:       String,
	/// Current section name (uppercase, e.g. `"NAME"`, `"SYNOPSIS"`).
	cur_section:    String,
	/// Whether we already saw a `.Nm` in `SYNOPSIS` (so subsequent `.Nm` lines
	/// start on a new synopsis line).
	synopsis_nm:    bool,
	/// Whether spacing mode (`.Sm`) is enabled (default `true`).
	space_mode:     bool,
	/// Active `.Bl` list stack.
	lists:          Vec<MdocListKind>,
	/// Pending bullet/number prefix for the current `.It` body paragraph.
	item_prefix:    Option<String>,
	/// Whether the current paragraph is inside a `-tag` `.It` body.
	in_tag_body:    bool,
	/// Active `.Bd` display block, if any.
	display:        Option<MdocDisplayKind>,
	/// Accumulated lines for `.Bd -literal`.
	literal_lines:  Vec<String>,
	/// Active `.Fo` ... `.Fc` function prototype.
	pending_func:   Option<PendingFunc>,
	/// Active `.Bf` block font (`None` when outside `.Bf`/`.Ef`).
	block_font:     Option<Font>,
	/// Active `.Rs` ... `.Re` reference citation fields.
	in_ref:         bool,
	/// Collected citation fragments inside `.Rs` ... `.Re`.
	ref_parts:      Vec<String>,
	/// User-defined roff strings from `.ds`.
	strings:        HashMap<String, String>,
	/// Skipped macro definitions (`.de`/`.ig`).
	skip_until:     Option<String>,
}

impl MdocState {
	/// Creates a fresh `mdoc` renderer state.
	fn new() -> Self {
		Self {
			out:            String::new(),
			para:           String::new(),
			title:          String::new(),
			section:        String::new(),
			arch:           String::new(),
			date:           String::new(),
			os:             String::new(),
			header_emitted: false,
			doc_name:       String::new(),
			cur_section:    String::new(),
			synopsis_nm:    false,
			space_mode:     true,
			lists:          Vec::new(),
			item_prefix:    None,
			in_tag_body:    false,
			display:        None,
			literal_lines:  Vec::new(),
			pending_func:   None,
			block_font:     None,
			in_ref:         false,
			ref_parts:      Vec::new(),
			strings:        HashMap::default(),
			skip_until:     None,
		}
	}

	/// Emits the document header (`# TITLE(section)` + metadata) once.
	fn emit_header(&mut self) {
		if self.header_emitted {
			return;
		}
		self.header_emitted = true;
		if !self.title.is_empty() {
			ensure_blank_line(&mut self.out);
			if self.section.is_empty() {
				let _ = writeln!(self.out, "# {}", self.title);
			} else if self.arch.is_empty() {
				let _ = writeln!(self.out, "# {}({})", self.title, self.section);
			} else {
				let _ = writeln!(self.out, "# {}({}/{})", self.title, self.section, self.arch);
			}
		}
		let mut meta = Vec::new();
		if !self.os.is_empty() {
			meta.push(self.os.as_str());
		}
		if !self.date.is_empty() {
			meta.push(self.date.as_str());
		}
		if !meta.is_empty() {
			ensure_blank_line(&mut self.out);
			let _ = writeln!(self.out, "*{}*", meta.join(" · "));
		}
	}

	/// Current blockquote/list nesting depth for paragraph emission.
	fn quote_depth(&self) -> usize {
		let mut depth = usize::from(self.in_tag_body);
		if self.display == Some(MdocDisplayKind::Blockquote) {
			depth += 1;
		}
		depth.min(MAX_NESTING)
	}

	/// Flushes the current paragraph buffer to `self.out`.
	fn flush_para(&mut self) {
		if self.para.trim().is_empty() {
			self.para.clear();
			return;
		}
		let text = std::mem::take(&mut self.para);
		let prefix = self.item_prefix.take();
		let depth = if prefix.is_some() {
			self.lists.len().saturating_sub(1).min(MAX_NESTING)
		} else {
			self.quote_depth()
		};
		push_paragraph(&mut self.out, &text, depth, prefix.as_deref());
	}

	/// Flushes an active `.Bd -literal` block.
	fn flush_display(&mut self) {
		match self.display.take() {
			Some(MdocDisplayKind::Literal) => {
				let lines = std::mem::take(&mut self.literal_lines);
				push_code_block(&mut self.out, &lines);
			},
			Some(MdocDisplayKind::Blockquote) => {
				self.flush_para();
			},
			None => {},
		}
	}

	/// Processes a single preprocessed `mdoc` line.
	fn process_line(&mut self, line: &str) {
		if let Some(end_marker) = self.skip_until.as_deref() {
			let trimmed = line.trim();
			if trimmed == format!(".{end_marker}")
				|| (end_marker == "." && (trimmed == ".." || trimmed == "."))
			{
				self.skip_until = None;
			}
			return;
		}

		// Inside `.Bd -literal`: preserve raw lines, stopping on `.Ed`.
		if self.display == Some(MdocDisplayKind::Literal) {
			if let Some((name, args)) = split_macro_line(line) {
				if name == "Ed" {
					self.flush_display();
					return;
				}
				if is_mdoc_callable(name) {
					let raw_args = parse_roff_args(args);
					let mut tokens = Vec::with_capacity(raw_args.len() + 1);
					tokens.push(name);
					for a in &raw_args {
						tokens.push(a.as_str());
					}
					let rendered = eval_mdoc_tokens(&tokens, self, false, 0);
					self.literal_lines.push(rendered);
					return;
				}
			}
			if is_empty_control_line(line) {
				return;
			}
			self
				.literal_lines
				.push(unescape_roff(line, Font::Roman, false, &self.strings));
			return;
		}

		if is_empty_control_line(line) {
			return;
		}

		if line.trim().is_empty() {
			self.flush_para();
			return;
		}

		if let Some((name, args)) = split_macro_line(line) {
			self.process_macro(name, args);
			return;
		}

		// Plain prose line.
		let font = self.block_font.unwrap_or(Font::Roman);
		let rendered = unescape_roff(line, font, true, &self.strings);
		append_inline(&mut self.para, &rendered);
	}

	/// Dispatches a top-level `mdoc` macro.
	fn process_macro(&mut self, name: &str, args_str: &str) {
		let args = parse_roff_args(args_str);
		match name {
			// Document preamble.
			"Dd" => {
				let raw = args.join(" ");
				let clean = unescape_roff(&raw, Font::Roman, false, &self.strings);
				let clean = clean.trim();
				if let Some(inner) = clean
					.strip_prefix("$Mdocdate:")
					.and_then(|s| s.strip_suffix('$'))
				{
					inner.trim().clone_into(&mut self.date);
				} else if !clean.is_empty() && !clean.starts_with("$Mdocdate") {
					clean.clone_into(&mut self.date);
				}
			},
			"Dt" => {
				if let Some(t) = args.first() {
					self.title = unescape_roff(t, Font::Roman, false, &self.strings);
				}
				if let Some(s) = args.get(1) {
					self.section = unescape_roff(s, Font::Roman, false, &self.strings);
				}
				if let Some(a) = args.get(2) {
					self.arch = unescape_roff(a, Font::Roman, false, &self.strings);
				}
			},
			"Os" => {
				let raw = args.join(" ");
				let os = unescape_roff(&raw, Font::Roman, false, &self.strings);
				os.trim().clone_into(&mut self.os);
			},
			// Sections.
			"Sh" => {
				self.flush_para();
				self.emit_header();
				self.in_tag_body = false;
				self.synopsis_nm = false;
				let heading = unescape_roff(&args.join(" "), Font::Roman, false, &self.strings);
				let heading = heading.trim();
				self.cur_section = heading.to_ascii_uppercase();
				if !heading.is_empty() {
					ensure_blank_line(&mut self.out);
					let _ = writeln!(self.out, "## {heading}");
				}
			},
			"Ss" => {
				self.flush_para();
				self.emit_header();
				self.in_tag_body = false;
				let heading = unescape_roff(&args.join(" "), Font::Roman, false, &self.strings);
				let heading = heading.trim();
				if !heading.is_empty() {
					ensure_blank_line(&mut self.out);
					let _ = writeln!(self.out, "### {heading}");
				}
			},
			"Pp" | "Lp" => {
				self.flush_para();
			},
			// Block displays.
			"Bd" => {
				self.flush_para();
				let kind = if args.iter().any(|a| a == "-literal" || a == "-unfilled") {
					MdocDisplayKind::Literal
				} else {
					MdocDisplayKind::Blockquote
				};
				self.display = Some(kind);
				self.literal_lines.clear();
			},
			"Ed" => {
				self.flush_display();
			},
			"Dl" => {
				self.flush_para();
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				let line = eval_mdoc_tokens(&refs, self, false, 0);
				if !line.trim().is_empty() {
					push_code_block(&mut self.out, &[line]);
				}
			},
			"D1" => {
				self.flush_para();
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				let line = eval_mdoc_tokens(&refs, self, true, 0);
				let depth = self.quote_depth() + 1;
				push_paragraph(&mut self.out, &line, depth, None);
			},
			// Lists.
			"Bl" => {
				self.flush_para();
				let kind = parse_bl_kind(&args);
				if self.lists.len() < MAX_NESTING {
					self.lists.push(kind);
				}
			},
			"It" => {
				self.flush_para();
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				enum ItAction {
					None,
					Bullet,
					Enum(usize),
					Item,
					Tag,
					Column,
				}
				let action = match self.lists.last_mut() {
					None => ItAction::None,
					Some(MdocListKind::Bullet) => ItAction::Bullet,
					Some(MdocListKind::Enum(n)) => {
						*n += 1;
						ItAction::Enum(*n)
					},
					Some(MdocListKind::Item) => ItAction::Item,
					Some(MdocListKind::Tag) => ItAction::Tag,
					Some(MdocListKind::Column(_)) => ItAction::Column,
				};
				match action {
					ItAction::None => {
						let line = eval_mdoc_tokens(&refs, self, true, 0);
						append_inline(&mut self.para, &line);
					},
					ItAction::Bullet => {
						self.in_tag_body = false;
						self.item_prefix = Some(String::from("- "));
						if !refs.is_empty() {
							let text = eval_mdoc_tokens(&refs, self, true, 0);
							append_inline(&mut self.para, &text);
						}
					},
					ItAction::Enum(num) => {
						self.in_tag_body = false;
						self.item_prefix = Some(format!("{num}. "));
						if !refs.is_empty() {
							let text = eval_mdoc_tokens(&refs, self, true, 0);
							append_inline(&mut self.para, &text);
						}
					},
					ItAction::Item => {
						self.in_tag_body = false;
						self.item_prefix = None;
						if !refs.is_empty() {
							let text = eval_mdoc_tokens(&refs, self, true, 0);
							append_inline(&mut self.para, &text);
						}
					},
					ItAction::Tag => {
						self.item_prefix = None;
						let tag = eval_mdoc_tokens(&refs, self, true, 0);
						if !tag.trim().is_empty() {
							let depth = self.lists.len().saturating_sub(1).min(MAX_NESTING);
							push_paragraph(&mut self.out, &tag, depth, None);
						}
						self.in_tag_body = true;
					},
					ItAction::Column => {
						let row = split_mdoc_columns(&refs, self);
						if let Some(MdocListKind::Column(rows)) = self.lists.last_mut() {
							rows.push(row);
						}
					},
				}
			},
			"El" => {
				self.flush_para();
				if let Some(MdocListKind::Column(rows)) = self.lists.pop() {
					emit_markdown_table(&mut self.out, &rows);
				}
				self.in_tag_body = matches!(self.lists.last(), Some(MdocListKind::Tag));
				self.item_prefix = None;
			},
			// Multi-line function prototype `.Fo` / `.Fa` / `.Fc`.
			"Fo" => {
				let fname = args
					.first()
					.map_or_else(String::new, |s| unescape_roff(s, Font::Roman, false, &self.strings));
				self.pending_func = Some(PendingFunc { name: fname, args: Vec::new() });
			},
			"Fa" if self.pending_func.is_some() => {
				let rendered: Vec<String> = args
					.iter()
					.map(|a| unescape_roff(a, Font::Italic, true, &self.strings))
					.collect();
				if let Some(func) = self.pending_func.as_mut() {
					func.args.extend(rendered);
				}
			},
			"Fc" => {
				if let Some(func) = self.pending_func.take() {
					let sig =
						format!("{}({})", wrap_style(&func.name, Font::Bold), func.args.join(", "));
					append_inline(&mut self.para, &sig);
				}
			},
			// One-line description in NAME section.
			"Nd" => {
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				let desc = eval_mdoc_tokens(&refs, self, true, 0);
				if !desc.is_empty() {
					if !self.para.is_empty() {
						self.para.push_str(" — ");
					}
					self.para.push_str(&desc);
				}
			},
			// Spacing mode toggle.
			"Sm" => {
				self.space_mode = args.first().map(String::as_str) != Some("off");
			},
			// Block font `.Bf` / `.Ef`.
			"Bf" => {
				self.block_font = match args.first().map(String::as_str) {
					Some("-emphasis" | "Em") => Some(Font::Italic),
					Some("-symbolic" | "Sy") => Some(Font::Bold),
					Some("-literal" | "Li") => Some(Font::Code),
					_ => None,
				};
			},
			"Ef" => {
				self.block_font = None;
			},
			// Reference blocks `.Rs` / `%A` / `%T` / ... / `.Re`.
			"Rs" => {
				self.in_ref = true;
				self.ref_parts.clear();
			},
			"Re" => {
				self.in_ref = false;
				if !self.ref_parts.is_empty() {
					let citation = self.ref_parts.join(", ");
					self.ref_parts.clear();
					append_inline(&mut self.para, &citation);
				}
			},
			"%A" | "%B" | "%C" | "%D" | "%I" | "%J" | "%N" | "%O" | "%P" | "%Q" | "%R" | "%T"
			| "%U" | "%V"
				if self.in_ref =>
			{
				let text = unescape_roff(&args.join(" "), Font::Roman, false, &self.strings);
				let text = text.trim();
				if !text.is_empty() {
					if name == "%T" {
						self.ref_parts.push(format!("*{text}*"));
					} else if name == "%U" {
						self.ref_parts.push(format!("[{text}]({text})"));
					} else {
						self.ref_parts.push(text.to_owned());
					}
				}
			},
			// Standard exit/return status macros.
			"Ex" => {
				let cmd = args
					.iter()
					.find(|a| !a.starts_with('-'))
					.map_or(self.doc_name.as_str(), String::as_str);
				let cmd_md = if cmd.is_empty() {
					String::from("The utility")
				} else {
					format!("The {} utility", wrap_style(cmd, Font::Bold))
				};
				append_inline(
					&mut self.para,
					&format!("{cmd_md} exits 0 on success, and >0 if an error occurs."),
				);
			},
			"Rv" => {
				let fname = args
					.iter()
					.find(|a| !a.starts_with('-'))
					.map_or(self.doc_name.as_str(), String::as_str);
				let fn_md = if fname.is_empty() {
					String::from("The function")
				} else {
					format!("The {} function", wrap_style(fname, Font::Bold))
				};
				append_inline(
					&mut self.para,
					&format!(
						"{fn_md} returns the value 0 if successful; otherwise the value -1 is returned."
					),
				);
			},
			// Multi-line `.Oo` / `.Oc` optional brackets.
			"Oo" => {
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				let inner = eval_mdoc_tokens(&refs, self, true, 0);
				append_inline(&mut self.para, &format!("[{inner}"));
			},
			"Oc" => {
				let refs: Vec<&str> = args.iter().map(String::as_str).collect();
				let (body, trail) = split_trailing_punct(&refs);
				let inner = eval_mdoc_tokens(body, self, true, 0);
				if !inner.is_empty() {
					append_inline(&mut self.para, &inner);
				}
				self.para.push(']');
				for p in trail {
					self.para.push_str(p);
				}
			},
			// Utility roff requests.
			"br" => {
				if !self.para.is_empty() {
					self.para.push_str("  \n");
				}
			},
			"sp" => self.flush_para(),
			"ds" => {
				let trimmed = args_str.trim_start();
				if let Some(split) = trimmed.find([' ', '\t']) {
					let key = trimmed[..split].to_owned();
					let val = trimmed[split..].trim_start_matches([' ', '\t']);
					let val = val.strip_prefix('"').unwrap_or(val);
					let decoded = unescape_roff(val, Font::Roman, false, &self.strings);
					if self.strings.len() < 256 {
						self.strings.insert(key, decoded);
					}
				}
			},
			"de" | "de1" | "am" | "ig" => {
				let end = if name == "ig" {
					args.first().cloned()
				} else {
					args.get(1).cloned()
				}
				.unwrap_or_else(|| String::from("."));
				self.skip_until = Some(end);
			},
			// Any callable mdoc macro (including `.Nm`, `.Fl`, `.Ar`, `.Op`,
			// `.Cm`, `.Ic`, `.Ev`, `.Pa`, `.Xr`, `.Sq`, `.Dq`, `.Qq`, `.Ql`,
			// `.Li`, `.Lk`, `.Mt`, `.Em`, `.Sy`, `.Va`, `.Fn`, `.Fa`, ...).
			other if is_mdoc_callable(other) => {
				if other == "Nm" && self.cur_section == "SYNOPSIS" {
					if self.synopsis_nm && !self.para.is_empty() {
						self.para.push_str("  \n");
					}
					self.synopsis_nm = true;
				}
				let mut tokens = Vec::with_capacity(args.len() + 1);
				tokens.push(other);
				for a in &args {
					tokens.push(a.as_str());
				}
				let rendered = eval_mdoc_tokens(&tokens, self, true, 0);
				append_inline(&mut self.para, &rendered);
			},
			_ => {},
		}
	}

	/// Finalizes all open blocks and returns the Markdown string.
	fn finish(mut self) -> String {
		self.emit_header();
		self.flush_display();
		self.flush_para();
		while let Some(popped) = self.lists.pop() {
			if let MdocListKind::Column(rows) = popped {
				emit_markdown_table(&mut self.out, &rows);
			}
		}
		self.out
	}
}

/// Renders preprocessed BSD `mdoc(7)` lines to Markdown.
fn render_mdoc(lines: &[String]) -> String {
	let mut state = MdocState::new();
	for line in lines {
		state.process_line(line);
	}
	state.finish()
}

/// Determines the [`MdocListKind`] from `.Bl` arguments.
fn parse_bl_kind(args: &[String]) -> MdocListKind {
	for arg in args {
		match arg.as_str() {
			"-bullet" | "-dash" | "-hyphen" => return MdocListKind::Bullet,
			"-enum" => return MdocListKind::Enum(0),
			"-tag" | "-hang" | "-ohang" | "-inset" | "-diag" => return MdocListKind::Tag,
			"-item" => return MdocListKind::Item,
			"-column" => return MdocListKind::Column(Vec::new()),
			_ => {},
		}
	}
	MdocListKind::Tag
}

/// Splits a `.Bl -column` `.It` token list on `Ta` column separators and
/// evaluates each cell.
fn split_mdoc_columns(tokens: &[&str], state: &mut MdocState) -> Vec<String> {
	let mut cells = Vec::new();
	let mut start = 0;
	for (i, &tok) in tokens.iter().enumerate() {
		if tok == "Ta" {
			cells.push(eval_mdoc_tokens(&tokens[start..i], state, true, 0));
			start = i + 1;
		}
	}
	cells.push(eval_mdoc_tokens(&tokens[start..], state, true, 0));
	cells
}

/// Whether `name` is a callable BSD `mdoc(7)` macro.
fn is_mdoc_callable(name: &str) -> bool {
	matches!(
		name,
		"Nm"
			| "Fl"
			| "Ar"
			| "Op"
			| "Cm"
			| "Ic"
			| "Ev"
			| "Pa"
			| "Xr"
			| "Sx"
			| "Sq"
			| "Dq"
			| "Qq"
			| "Ql"
			| "Pq"
			| "Bq"
			| "Aq"
			| "Brq"
			| "Li"
			| "Lk"
			| "Mt"
			| "Em"
			| "Sy"
			| "Va"
			| "Vt"
			| "Fn"
			| "Fa"
			| "Ft"
			| "In"
			| "Fd"
			| "Dv"
			| "Er"
			| "An"
			| "St"
			| "Ns"
			| "No"
			| "Pf"
			| "Ap"
			| "At"
			| "Bx"
			| "Dx"
			| "Fx"
			| "Nx"
			| "Ox"
			| "Ux"
			| "Cd"
			| "Ms"
			| "So"
			| "Sc"
			| "Do"
			| "Dc"
			| "Qo"
			| "Qc"
			| "Po"
			| "Pc"
			| "Bo"
			| "Bc"
			| "Ao"
			| "Ac"
			| "Bro"
			| "Brc"
			| "Xo"
			| "Xc"
	)
}

/// Whether a raw (pre-unescape) `mdoc` token is closing punctuation that
/// attaches without a preceding space.
fn is_closing_punct(tok: &str) -> bool {
	matches!(tok, "." | "," | ":" | ";" | ")" | "]" | "?" | "!")
}

/// Whether a raw `mdoc` token is opening punctuation that attaches without a
/// following space.
fn is_opening_punct(tok: &str) -> bool {
	matches!(tok, "(" | "[")
}

/// Splits trailing closing punctuation tokens off the end of `tokens` for
/// enclosure macros (`.Op`, `.Dq`, `.Sq`, `.Pq`, etc.), keeping matched `)` or
/// `]` inside if an opening `(` or `[` appeared earlier.
fn split_trailing_punct<'a>(tokens: &'a [&'a str]) -> (&'a [&'a str], &'a [&'a str]) {
	let mut end = tokens.len();
	while end > 0 {
		let tok = tokens[end - 1];
		if !is_closing_punct(tok) {
			break;
		}
		if tok == ")" && tokens[..end - 1].contains(&"(") {
			break;
		}
		if tok == "]" && tokens[..end - 1].contains(&"[") {
			break;
		}
		end -= 1;
	}
	(&tokens[..end], &tokens[end..])
}

/// Joins `piece` onto `out` following `mdoc` spacing rules (`no_space`
/// suppresses the separator once).
fn push_mdoc_piece(out: &mut String, piece: &str, space_mode: bool, no_space: &mut bool) {
	if piece.is_empty() {
		return;
	}
	let attach = *no_space || !space_mode || out.is_empty() || out.ends_with(['(', '[', ' ']);
	if !attach {
		out.push(' ');
	}
	out.push_str(piece);
	*no_space = false;
}

/// Recursively evaluates a slice of `mdoc` tokens, supporting full callable
/// macro chaining (e.g. `.Op Fl a Ar file`, `.It Fl a , Fl \-all`, `.Pq Sq \&.
/// .`).
fn eval_mdoc_tokens(
	tokens: &[&str],
	state: &mut MdocState,
	markdown: bool,
	depth: usize,
) -> String {
	if tokens.is_empty() || depth >= MAX_MDOC_DEPTH {
		return String::new();
	}
	let mut out = String::new();
	let mut no_space = false;
	let mut i = 0;

	while i < tokens.len() {
		let tok = tokens[i];
		if !is_mdoc_callable(tok) {
			if is_closing_punct(tok) {
				out.push_str(tok);
				no_space = false;
			} else if is_opening_punct(tok) {
				push_mdoc_piece(&mut out, tok, state.space_mode, &mut no_space);
				no_space = true;
			} else {
				let decoded = unescape_roff(tok, Font::Roman, markdown, &state.strings);
				push_mdoc_piece(&mut out, &decoded, state.space_mode, &mut no_space);
			}
			i += 1;
			continue;
		}

		let macro_name = tok;
		i += 1;
		let rest = &tokens[i..];

		match macro_name {
			"Ns" => {
				no_space = true;
			},
			"Ap" => {
				out.push('\'');
				no_space = false;
			},
			"No" => {
				let consumed = take_until_callable(rest);
				for &arg in &rest[..consumed] {
					if is_closing_punct(arg) {
						out.push_str(arg);
					} else {
						let dec = unescape_roff(arg, Font::Roman, markdown, &state.strings);
						push_mdoc_piece(&mut out, &dec, state.space_mode, &mut no_space);
					}
				}
				i += consumed;
			},
			"Pf" => {
				if let Some(&prefix) = rest.first() {
					let dec = unescape_roff(prefix, Font::Roman, markdown, &state.strings);
					push_mdoc_piece(&mut out, &dec, state.space_mode, &mut no_space);
					no_space = true;
					i += 1;
				}
			},
			// Enclosure macros: consume the rest of the line (except trailing
			// closing punctuation) and evaluate inner tokens recursively!
			"Op" | "Sq" | "Dq" | "Qq" | "Ql" | "Pq" | "Bq" | "Aq" | "Brq" => {
				let (open, close, code_wrap) = match macro_name {
					"Op" | "Bq" => ("[", "]", false),
					"Sq" => ("‘", "’", false),
					"Dq" => ("“", "”", false),
					"Qq" => ("\"", "\"", false),
					"Ql" => ("", "", true),
					"Pq" => ("(", ")", false),
					"Aq" => (if markdown { "\\<" } else { "<" }, ">", false),
					"Brq" => ("{", "}", false),
					_ => ("", "", false),
				};
				let (inner_tokens, trail) = split_trailing_punct(rest);
				let inner = eval_mdoc_tokens(inner_tokens, state, markdown && !code_wrap, depth + 1);
				let wrapped = if code_wrap && markdown {
					let mut s = String::new();
					push_inline_code(&mut s, &inner);
					s
				} else {
					format!("{open}{inner}{close}")
				};
				push_mdoc_piece(&mut out, &wrapped, state.space_mode, &mut no_space);
				for &p in trail {
					out.push_str(p);
				}
				break;
			},
			// Multi-line open/close quote delimiters.
			"So" => {
				push_mdoc_piece(&mut out, "‘", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Sc" => out.push('’'),
			"Do" => {
				push_mdoc_piece(&mut out, "“", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Dc" => out.push('”'),
			"Qo" => {
				push_mdoc_piece(&mut out, "\"", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Qc" => out.push('"'),
			"Po" => {
				push_mdoc_piece(&mut out, "(", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Pc" => out.push(')'),
			"Bo" => {
				push_mdoc_piece(&mut out, "[", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Bc" => out.push(']'),
			"Ao" => {
				let lt = if markdown { "\\<" } else { "<" };
				push_mdoc_piece(&mut out, lt, state.space_mode, &mut no_space);
				no_space = true;
			},
			"Ac" => out.push('>'),
			"Bro" => {
				push_mdoc_piece(&mut out, "{", state.space_mode, &mut no_space);
				no_space = true;
			},
			"Brc" => out.push('}'),
			"Xo" | "Xc" => {},
			// Command name `.Nm`: remembers the first name as default.
			"Nm" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if body.is_empty() {
					if !state.doc_name.is_empty() {
						let piece = style_or_plain(&state.doc_name, Font::Bold, markdown);
						push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
					}
				} else {
					let joined = body
						.iter()
						.map(|s| unescape_roff(s, Font::Roman, false, &state.strings))
						.collect::<Vec<_>>()
						.join(" ");
					if state.doc_name.is_empty() {
						state.doc_name.clone_from(&joined);
					}
					let piece = style_or_plain(&joined, Font::Bold, markdown);
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Command-line flags `.Fl`.
			"Fl" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if body.is_empty() {
					let piece = style_or_plain("-", Font::Bold, markdown);
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				} else {
					for &arg in body {
						if is_closing_punct(arg) {
							out.push_str(arg);
						} else if arg == "|" {
							push_mdoc_piece(&mut out, "|", state.space_mode, &mut no_space);
						} else {
							let raw = unescape_roff(arg, Font::Roman, false, &state.strings);
							let flag = format!("-{raw}");
							let piece = style_or_plain(&flag, Font::Bold, markdown);
							push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
						}
					}
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Argument placeholder `.Ar`.
			"Ar" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if body.is_empty() {
					let piece = style_or_plain("file ...", Font::Italic, markdown);
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				} else {
					for &arg in body {
						if is_closing_punct(arg) {
							out.push_str(arg);
						} else if arg == "|" {
							push_mdoc_piece(&mut out, "|", state.space_mode, &mut no_space);
						} else {
							let raw = unescape_roff(arg, Font::Roman, false, &state.strings);
							let piece = style_or_plain(&raw, Font::Italic, markdown);
							push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
						}
					}
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Cross-reference `.Xr name section`.
			"Xr" => {
				if let Some(&target) = rest.first() {
					let name_raw = unescape_roff(target, Font::Roman, false, &state.strings);
					let name_styled = style_or_plain(&name_raw, Font::Bold, markdown);
					let mut adv = 1;
					let piece = if let Some(&sec) = rest.get(1)
						&& !is_mdoc_callable(sec)
						&& !is_closing_punct(sec)
					{
						adv = 2;
						let sec_raw = unescape_roff(sec, Font::Roman, false, &state.strings);
						format!("{name_styled}({sec_raw})")
					} else {
						name_styled
					};
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
					i += adv;
				}
			},
			// Hyperlink `.Lk uri [label...]`.
			"Lk" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if let Some((&uri, label_tokens)) = body.split_first() {
					let url = unescape_roff(uri, Font::Roman, false, &state.strings);
					let label = if label_tokens.is_empty() {
						url.clone()
					} else {
						label_tokens
							.iter()
							.map(|s| unescape_roff(s, Font::Roman, false, &state.strings))
							.collect::<Vec<_>>()
							.join(" ")
					};
					let piece = if markdown {
						format!("[{label}]({url})")
					} else {
						label
					};
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Mailto link `.Mt address`.
			"Mt" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if let Some(&addr_tok) = body.first() {
					let addr = unescape_roff(addr_tok, Font::Roman, false, &state.strings);
					let piece = if markdown {
						format!("[{addr}](mailto:{addr})")
					} else {
						addr
					};
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Function call/prototype `.Fn name [arg...]`.
			"Fn" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if let Some((&raw_name, param_tokens)) = body.split_first() {
					let decoded_name = unescape_roff(raw_name, Font::Roman, false, &state.strings);
					let formatted_name = format_fn_name(&decoded_name, markdown);
					let params: Vec<String> = param_tokens
						.iter()
						.map(|p| {
							let raw = unescape_roff(p, Font::Roman, false, &state.strings);
							style_or_plain(&raw, Font::Italic, markdown)
						})
						.collect();
					let piece = format!("{formatted_name}({})", params.join(", "));
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Function argument `.Fa arg...` (inline).
			"Fa" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				let items: Vec<String> = body
					.iter()
					.map(|p| {
						let raw = unescape_roff(p, Font::Roman, false, &state.strings);
						style_or_plain(&raw, Font::Italic, markdown)
					})
					.collect();
				if !items.is_empty() {
					push_mdoc_piece(&mut out, &items.join(", "), state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Include header `.In header.h`.
			"In" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				if let Some(&hdr) = body.first() {
					let raw = unescape_roff(hdr, Font::Roman, false, &state.strings);
					let inc = format!("#include <{raw}>");
					let piece = style_or_plain(&inc, Font::Code, markdown);
					push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Path `.Pa` (defaults to `~` when bare).
			"Pa" => {
				let consumed = take_until_callable(rest);
				let slice = &rest[..consumed];
				let (body, trail) = split_trailing_punct(slice);
				let raw = if body.is_empty() {
					String::from("~")
				} else {
					body
						.iter()
						.map(|s| unescape_roff(s, Font::Roman, false, &state.strings))
						.collect::<Vec<_>>()
						.join(" ")
				};
				let piece = style_or_plain(&raw, Font::Italic, markdown);
				push_mdoc_piece(&mut out, &piece, state.space_mode, &mut no_space);
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// Inline bold macros: `.Cm`, `.Ic`, `.Sy`, `.Cd`, `.Fd`.
			"Cm" | "Ic" | "Sy" | "Cd" | "Fd" => {
				let consumed = take_until_callable(rest);
				emit_styled_span(
					&rest[..consumed],
					Font::Bold,
					state,
					markdown,
					&mut out,
					&mut no_space,
				);
				i += consumed;
			},
			// Inline italic macros: `.Em`, `.Va`, `.Vt`, `.Ft`, `.Sx`, `.Ms`.
			"Em" | "Va" | "Vt" | "Ft" | "Sx" | "Ms" => {
				let consumed = take_until_callable(rest);
				emit_styled_span(
					&rest[..consumed],
					Font::Italic,
					state,
					markdown,
					&mut out,
					&mut no_space,
				);
				i += consumed;
			},
			// Inline code macros: `.Ev`, `.Li`, `.Dv`, `.Er`.
			"Ev" | "Li" | "Dv" | "Er" => {
				let consumed = take_until_callable(rest);
				emit_styled_span(
					&rest[..consumed],
					Font::Code,
					state,
					markdown,
					&mut out,
					&mut no_space,
				);
				i += consumed;
			},
			// Author name `.An` (skips `-split` / `-nosplit`).
			"An" => {
				let consumed = take_until_callable(rest);
				let filtered: Vec<&str> = rest[..consumed]
					.iter()
					.copied()
					.filter(|&a| a != "-split" && a != "-nosplit")
					.collect();
				emit_styled_span(&filtered, Font::Roman, state, markdown, &mut out, &mut no_space);
				i += consumed;
			},
			// Standards macro `.St`.
			"St" => {
				let consumed = take_until_callable(rest);
				let (body, trail) = split_trailing_punct(&rest[..consumed]);
				if let Some(&code) = body.first() {
					let label = mdoc_standard_name(code);
					push_mdoc_piece(&mut out, &label, state.space_mode, &mut no_space);
				}
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			// OS version macros `.At`, `.Bx`, `.Dx`, `.Fx`, `.Nx`, `.Ox`, `.Ux`.
			"At" | "Bx" | "Dx" | "Fx" | "Nx" | "Ox" | "Ux" => {
				let consumed = take_until_callable(rest);
				let (body, trail) = split_trailing_punct(&rest[..consumed]);
				let base = match macro_name {
					"At" => "AT&T UNIX",
					"Bx" => "BSD",
					"Dx" => "DragonFly",
					"Fx" => "FreeBSD",
					"Nx" => "NetBSD",
					"Ox" => "OpenBSD",
					_ => "UNIX",
				};
				let label = if body.is_empty() {
					base.to_owned()
				} else {
					let ver = body.join(" ");
					format!("{base} {ver}")
				};
				push_mdoc_piece(&mut out, &label, state.space_mode, &mut no_space);
				for &p in trail {
					out.push_str(p);
				}
				i += consumed;
			},
			_ => {},
		}
	}

	out
}

/// Counts how many leading tokens in `tokens` appear before the next callable
/// `mdoc` macro.
fn take_until_callable(tokens: &[&str]) -> usize {
	tokens
		.iter()
		.position(|&t| is_mdoc_callable(t))
		.unwrap_or(tokens.len())
}

/// Emits a contiguous slice of non-callable `mdoc` tokens in `font`, keeping
/// trailing closing punctuation outside the styled span.
fn emit_styled_span(
	slice: &[&str],
	font: Font,
	state: &MdocState,
	markdown: bool,
	out: &mut String,
	no_space: &mut bool,
) {
	let (body, trail) = split_trailing_punct(slice);
	if !body.is_empty() {
		let joined = body
			.iter()
			.map(|s| unescape_roff(s, Font::Roman, false, &state.strings))
			.collect::<Vec<_>>()
			.join(" ");
		let piece = style_or_plain(&joined, font, markdown);
		push_mdoc_piece(out, &piece, state.space_mode, no_space);
	}
	for &p in trail {
		out.push_str(p);
	}
}

/// Formats `text` in `font` when `markdown` is true, or returns `text` plain.
fn style_or_plain(text: &str, font: Font, markdown: bool) -> String {
	if markdown {
		wrap_style(text, font)
	} else {
		text.to_owned()
	}
}

/// Formats a `.Fn` name, splitting an optional leading return type (e.g.
/// `"int open"` -> `*int* **open**`).
fn format_fn_name(name: &str, markdown: bool) -> String {
	let trimmed = name.trim();
	if let Some(split) = trimmed.rfind(' ') {
		let ret = trimmed[..split].trim();
		let ident = trimmed[split + 1..].trim();
		if !ret.is_empty() && !ident.is_empty() {
			return format!(
				"{} {}",
				style_or_plain(ret, Font::Italic, markdown),
				style_or_plain(ident, Font::Bold, markdown)
			);
		}
	}
	style_or_plain(trimmed, Font::Bold, markdown)
}

/// Expands common `mdoc` `.St` standard abbreviations.
fn mdoc_standard_name(code: &str) -> Cow<'static, str> {
	match code {
		"-ansiC" | "-ansiC-89" => Cow::Borrowed("ANSI X3.159-1989 (“ANSI C89”)"),
		"-isoC" | "-isoC-90" => Cow::Borrowed("ISO/IEC 9899:1990 (“ISO C90”)"),
		"-isoC-99" => Cow::Borrowed("ISO/IEC 9899:1999 (“ISO C99”)"),
		"-isoC-2011" => Cow::Borrowed("ISO/IEC 9899:2011 (“ISO C11”)"),
		"-p1003.1" => Cow::Borrowed("IEEE Std 1003.1 (“POSIX.1”)"),
		"-p1003.1-88" => Cow::Borrowed("IEEE Std 1003.1-1988 (“POSIX.1”)"),
		"-p1003.1-90" => Cow::Borrowed("ISO/IEC 9945-1:1990 (“POSIX.1”)"),
		"-p1003.1-96" => Cow::Borrowed("ISO/IEC 9945-1:1996 (“POSIX.1”)"),
		"-p1003.1-2001" => Cow::Borrowed("IEEE Std 1003.1-2001 (“POSIX.1”)"),
		"-p1003.1-2004" => Cow::Borrowed("IEEE Std 1003.1-2004 (“POSIX.1”)"),
		"-p1003.1-2008" => Cow::Borrowed("IEEE Std 1003.1-2008 (“POSIX.1”)"),
		"-p1003.2" => Cow::Borrowed("IEEE Std 1003.2 (“POSIX.2”)"),
		"-susv2" => Cow::Borrowed("Version 2 of the Single UNIX Specification (“SUSv2”)"),
		"-susv3" => Cow::Borrowed("Version 3 of the Single UNIX Specification (“SUSv3”)"),
		"-susv4" => Cow::Borrowed("Version 4 of the Single UNIX Specification (“SUSv4”)"),
		other => Cow::Owned(other.strip_prefix('-').unwrap_or(other).to_owned()),
	}
}

#[cfg(test)]
mod tests {
	use aiden_code::Kind;

	use super::*;

	/// Packs `data` as a valid RFC 1952 gzip member using uncompressed DEFLATE
	/// stored blocks (zero external compression dependencies).
	fn gzip_stored(data: &[u8], fname: Option<&[u8]>) -> Vec<u8> {
		let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
		if let Some(name) = fname {
			out[3] |= 8; // FNAME
			out.extend_from_slice(name);
			out.push(0);
		}
		if data.is_empty() {
			out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
		} else {
			let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
			for (idx, chunk) in chunks.iter().enumerate() {
				let is_last = idx + 1 == chunks.len();
				let len = chunk.len() as u16;
				out.push(u8::from(is_last));
				out.extend_from_slice(&len.to_le_bytes());
				out.extend_from_slice(&(!len).to_le_bytes());
				out.extend_from_slice(chunk);
			}
		}
		out.extend_from_slice(&gzip::crc32(data).to_le_bytes());
		out.extend_from_slice(&(data.len() as u32).to_le_bytes());
		out
	}

	#[test]
	fn classic_man_macros_and_escapes() {
		let src = concat!(
			".\\\" Leading comment ignored\n",
			".TH DEMO 1 \"2026-04-01\" \"Demo 2.0\" \"User Commands\"\n",
			".SH NAME\n",
			"demo \\- a sample tool \\\" inline comment\n",
			".SH SYNOPSIS\n",
			".B demo\n",
			".RI [ options ] \" \"\n",
			".I file\n",
			".SH DESCRIPTION\n",
			".PP\n",
			"Supports \\fBbold\\fR, \\fIitalic\\fP, dashes \\(em and quotes \\(dqhi\\(dq.\n",
			"Literal backslash \\\\ and dummy \\&.dot.\n",
			".SS Options\n",
			".TP\n",
			".BI \\-f \" file\"\n",
			"Read input from\n",
			".I file\n",
			"instead of stdin.\n",
			".TP\n",
			".BR \\-\\-verbose \", \" \\-v\n",
			"Print extra details.\n",
			".IP \\(bu 2\n",
			"First bullet with\n",
			".RB [ bold ]\n",
			"and\n",
			".IB italic bold\n",
			"and\n",
			".IR italic \" roman.\"\n",
			".RS\n",
			".LP\n",
			"Indented note.\n",
			".RE\n",
			".SH EXAMPLES\n",
			".NF\n",
			"demo \\-f /etc/hosts\n",
			".FI\n",
			".EX\n",
			"demo \\-\\-verbose\n",
			".EE\n",
			".SH SEE ALSO\n",
			".UR https://example.com/demo\n",
			"Project page\n",
			".UE .\n",
			".MT dev@example.com\n",
			"Maintainer\n",
			".ME .\n",
		);

		let md = (MAN_CONVERTER.to_markdown)(Path::new("demo.1"), src.as_bytes())
			.expect("classic man converts");

		assert!(md.contains("# DEMO(1)"), "{md}");
		assert!(md.contains("*User Commands · Demo 2.0 · 2026-04-01*"), "{md}");
		assert!(md.contains("## NAME"), "{md}");
		assert!(md.contains("demo - a sample tool"), "{md}");
		assert!(!md.contains("Leading comment"), "{md}");
		assert!(!md.contains("inline comment"), "{md}");
		assert!(md.contains("**demo**"), "{md}");
		assert!(md.contains("[*options*]"), "{md}");
		assert!(md.contains("*file*"), "{md}");
		assert!(md.contains("Supports **bold**, *italic*, dashes — and quotes \"hi\"."), "{md}");
		assert!(md.contains("Literal backslash \\\\ and dummy .dot."), "{md}");
		assert!(md.contains("### Options"), "{md}");
		assert!(md.contains("**-f** *file*"), "{md}");
		assert!(md.contains("> Read input from *file* instead of stdin."), "{md}");
		assert!(md.contains("**--verbose**, **-v**"), "{md}");
		assert!(
			md.contains("- First bullet with [**bold**] and *italic***bold** and *italic* roman."),
			"{md}"
		);
		assert!(md.contains("> Indented note."), "{md}");
		assert!(md.contains("```\ndemo -f /etc/hosts\n```"), "{md}");
		assert!(md.contains("```\ndemo --verbose\n```"), "{md}");
		assert!(md.contains("[Project page](https://example.com/demo)."), "{md}");
		assert!(md.contains("[Maintainer](mailto:dev@example.com)."), "{md}");
	}

	#[test]
	fn bsd_mdoc_macros_and_callable_chaining() {
		let src = concat!(
			".Dd April 1, 2026\n",
			".Dt SAMPLE 3\n",
			".Os BSD\n",
			".Sh NAME\n",
			".Nm sample\n",
			".Nd demonstrate mdoc formatting\n",
			".Sh SYNOPSIS\n",
			".Nm\n",
			".Op Fl a Ar file\n",
			".Sh DESCRIPTION\n",
			"The\n",
			".Nm\n",
			"command uses\n",
			".Cm start ,\n",
			".Ic quit ,\n",
			".Ev PATH ,\n",
			".Pa /etc/sample.conf ,\n",
			"and\n",
			".Xr ls 1 .\n",
			".Pp\n",
			"Quotes:\n",
			".Sq single ,\n",
			".Dq double ,\n",
			".Qq plain ,\n",
			".Ql code ,\n",
			"and literal\n",
			".Li foo=bar .\n",
			".Ss Functions\n",
			"Call\n",
			".Fn open \"const char *path\" \"int flags\" ;\n",
			"pass\n",
			".Fa flags\n",
			"with\n",
			".Em emphasis ,\n",
			".Sy strong ,\n",
			"and variable\n",
			".Va errno .\n",
			".Dl Nm Fl a Ar file\n",
			".Bd -literal\n",
			"sample -a input.txt\n",
			".Ed\n",
			".Bl -tag -width Ds\n",
			".It Fl a , Fl \\-all\n",
			"Show entries starting with\n",
			".Pq Sq \\&. .\n",
			".It Fl o Ar output\n",
			"Write to\n",
			".Ar output .\n",
			".El\n",
			".Bl -bullet\n",
			".It\n",
			"Visit\n",
			".Lk https://example.org \"Example Site\" .\n",
			".It\n",
			"Email\n",
			".Mt info@example.org .\n",
			".El\n",
		);

		let md =
			(MAN_CONVERTER.to_markdown)(Path::new("sample.3"), src.as_bytes()).expect("mdoc converts");

		assert!(md.contains("# SAMPLE(3)"), "{md}");
		assert!(md.contains("*BSD · April 1, 2026*"), "{md}");
		assert!(md.contains("## NAME"), "{md}");
		assert!(md.contains("**sample** — demonstrate mdoc formatting"), "{md}");
		assert!(md.contains("## SYNOPSIS"), "{md}");
		assert!(md.contains("**sample** [**-a** *file*]"), "{md}");
		assert!(md.contains("**start**,"), "{md}");
		assert!(md.contains("**quit**,"), "{md}");
		assert!(md.contains("`PATH`,"), "{md}");
		assert!(md.contains("*/etc/sample.conf*,"), "{md}");
		assert!(md.contains("**ls**(1)."), "{md}");
		assert!(md.contains("‘single’,"), "{md}");
		assert!(md.contains("“double”,"), "{md}");
		assert!(md.contains("\"plain\","), "{md}");
		assert!(md.contains("`code`,"), "{md}");
		assert!(md.contains("`foo=bar`."), "{md}");
		assert!(md.contains("### Functions"), "{md}");
		assert!(md.contains("**open**(*const char \\*path*, *int flags*);"), "{md}");
		assert!(md.contains("*flags*"), "{md}");
		assert!(md.contains("*emphasis*,"), "{md}");
		assert!(md.contains("**strong**,"), "{md}");
		assert!(md.contains("*errno*."), "{md}");
		assert!(md.contains("```\nsample -a file\n```"), "{md}");
		assert!(md.contains("```\nsample -a input.txt\n```"), "{md}");
		assert!(md.contains("**-a**, **--all**"), "{md}");
		assert!(md.contains("> Show entries starting with (‘.’)."), "{md}");
		assert!(md.contains("**-o** *output*"), "{md}");
		assert!(md.contains("- Visit [Example Site](https://example.org)."), "{md}");
		assert!(md.contains("- Email [info@example.org](mailto:info@example.org)."), "{md}");
	}

	#[test]
	fn gzip_wrapped_man_page_sniffs_and_renders() {
		let src = b".TH LS 1 \"2026-01-01\"\n.SH NAME\nls \\- list directory contents\n";
		let gz = gzip_stored(src, Some(b"ls.1"));

		assert_eq!(Kind::guess(Path::new("ls.1.gz")), Kind::Markup);
		assert_eq!(crate::sniff(Path::new("ls.1.gz"), &gz), Kind::Markup);
		assert!(crate::markup::matches(Path::new("ls.1.gz"), &gz));

		let md = crate::markup::convert(Path::new("ls.1.gz"), &gz).expect("gzipped man converts");
		assert!(md.contains("# LS(1)"), "{md}");
		assert!(md.contains("## NAME"), "{md}");
		assert!(md.contains("ls - list directory contents"), "{md}");
	}

	#[test]
	fn extensions_compound_and_plain_log_fallback() {
		let roff = b".TH TEST 1\n.SH NAME\ntest\n";
		let gz = b"\x1f\x8b\x08\0\0\0\0\0\0\x03";

		for ext in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "man", "mdoc"] {
			let plain = format!("page.{ext}");
			assert_eq!(Kind::guess(Path::new(&plain)), Kind::Markup, "{plain}");
			assert_eq!(crate::sniff(Path::new(&plain), roff), Kind::Markup, "{plain}");
			assert!(matches_man(Path::new(&plain), roff), "{plain}");

			let comp = format!("page.{ext}.gz");
			assert_eq!(Kind::guess(Path::new(&comp)), Kind::Markup, "{comp}");
			assert_eq!(crate::sniff(Path::new(&comp), gz), Kind::Markup, "{comp}");
			assert!(matches_man(Path::new(&comp), gz), "{comp}");
		}

		// Plain rotated log named `app.log.1` without roff directives falls
		// back to `Kind::Code` instead of being misread as a man page.
		let log = b"2026-04-01 INFO server listening on :8080\n";
		assert!(!matches_man(Path::new("app.log.1"), log));
		assert_eq!(crate::sniff(Path::new("app.log.1"), log), Kind::Code);

		// Binary garbage with a man extension falls back to `Kind::Hex`.
		assert!(!matches_man(Path::new("corrupt.1"), b"\0\x01\x02\x03"));
		assert_eq!(crate::sniff(Path::new("corrupt.1"), b"\0\x01\x02\x03"), Kind::Hex);
	}

	#[test]
	fn corrupt_and_truncated_gzip_and_malformed_roff_never_panic() {
		let src = b".TH BROKEN 1\n.SH NAME\nbroken\n";
		let gz = gzip_stored(src, Some(b"broken.1"));

		// Truncated gzip header and body.
		assert!(render_man(Path::new("broken.1.gz"), &gz[..4]).is_err());
		assert!(render_man(Path::new("broken.1.gz"), &gz[..gz.len() - 3]).is_err());

		// Corrupt CRC in gzip trailer.
		let mut bad_crc = gz;
		let idx = bad_crc.len() - 5;
		bad_crc[idx] ^= 0xff;
		assert!(render_man(Path::new("broken.1.gz"), &bad_crc).is_err());

		// Binary NUL payload inside valid gzip.
		let bad_bin = gzip_stored(b"\0\x01binary\0data", None);
		assert!(render_man(Path::new("evil.1.gz"), &bad_bin).is_err());

		// Deeply nested callable mdoc macros, unclosed quotes, unclosed blocks,
		// and Latin-1 bytes never panic.
		let deep = format!(".Dd 2026\n.Dt DEEP 1\n.{}", "Op ".repeat(100));
		let _ = render_man(Path::new("deep.1"), deep.as_bytes()).expect("deep mdoc survives");

		let messy = b".TH \"unclosed\n.nf\nline with \xe9 latin1\n.UR https://x\n.Bl -tag\n";
		let md = render_man(Path::new("messy.man"), messy).expect("messy roff survives");
		assert!(md.contains('é'), "{md}");
	}
}
