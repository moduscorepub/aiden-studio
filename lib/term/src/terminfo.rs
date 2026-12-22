//! The `xterm-kitty` terminfo entry: the capability table, a compiler for the
//! binary database ncurses reads, and the `XTGETTCAP` query.
//!
//! A child program only finds its way around a terminal through the terminfo
//! database: `TERM=xterm-kitty` is useless unless an entry of that name is
//! installed. [`install`] writes the entry into a directory the caller then
//! hands to the child as `TERMINFO`; the entry is compiled here rather than
//! shelled out to `tic`, which may not exist on the machine. ssh does not carry
//! `TERMINFO` along: the shell integration's `ssh` copies the compiled entry
//! from there to each host it logs in to (`shell/ssh/ssh.sh`).
//!
//! [`xtgettcap`] answers the `DCS + q` query, which programs use to ask the
//! terminal about one capability at a time (the modern replacement for
//! reading the database). It answers for the entry this module compiles.
//!
//! The compiled entry only matters to a child on a local pseudoterminal, so
//! the compiler and `install` do not exist on wasm32.

#[cfg(native)]
use std::{
	fs, io,
	path::{Path, PathBuf},
	sync::LazyLock,
};

use aiden_color::Rgb8;
use aiden_encoding::hex;

use crate::{clipboard::ClipboardPolicy, colors::Palette, config::Config};

mod table;

/// The kind of a capability, which decides how its value is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
	/// A boolean capability: present or absent.
	Bool,
	/// A numeric capability.
	Num,
	/// A string capability.
	Str,
}

/// A capability of the `xterm-kitty` entry.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cap {
	/// Short name, e.g. `cup` or `Smulx`.
	pub(crate) name:  &'static str,
	/// How the value is read.
	pub(crate) kind:  Kind,
	/// The value in terminfo source spelling: digits for a number, escapes and
	/// `%`-sequences for a string, empty for a boolean.
	pub(crate) value: &'static str,
	/// The slot this capability occupies in the standard section of the
	/// compiled entry, or `None` for an extended capability, which the entry
	/// stores by name.
	#[cfg_attr(wasm, allow(dead_code, reason = "only the compiler reads slots"))]
	pub(crate) index: Option<u16>,
}

impl Cap {
	/// The bytes a string capability compiles to.
	#[cfg(native)]
	fn bytes(self) -> Vec<u8> {
		decode_source(self.value)
	}

	/// The number a numeric capability holds (zero for other kinds).
	#[cfg(native)]
	fn number(self) -> u16 {
		self.value.parse().unwrap_or(0)
	}

	/// The value an `XTGETTCAP` query for this capability is answered with.
	///
	/// A parameterised string is answered with its source spelling, which is
	/// what kitty does: the caller is expected to fill the parameters in. An
	/// unparameterised string is answered with the bytes it compiles to.
	fn query_value(self) -> Vec<u8> {
		match self.kind {
			Kind::Bool => Vec::new(),
			Kind::Num => self.value.as_bytes().to_vec(),
			Kind::Str if self.value.contains('%') => self.value.as_bytes().to_vec(),
			Kind::Str => unescape_literal(self.value),
		}
	}
}

/// Magic number of the compiled format (0432 octal), little-endian.
#[cfg(native)]
const MAGIC: u16 = 0o432;

/// `ESC P`, which opens a DCS reply.
const DCS: &[u8] = b"\x1bP";
/// `ESC \`, which closes a DCS reply.
const ST: &[u8] = b"\x1b\\";

/// The compiled entry, built at most once per process.
#[cfg(native)]
static BLOB: LazyLock<Vec<u8>> = LazyLock::new(compile);

/// The terminal's name, which is the first alias of the entry.
pub(crate) fn term_name() -> &'static str {
	table::NAMES.split('|').next().unwrap_or("xterm-kitty")
}

/// Compiles the entry into the binary terminfo format: the header, the
/// standard capability sections, and the extended section ncurses uses for
/// capabilities its own tables do not know.
#[cfg(native)]
pub(crate) fn compile() -> Vec<u8> {
	let (bools, nums, offsets, strings) = standard_sections();
	let mut out = Vec::with_capacity(4 * 1024);
	let names = table::NAMES.as_bytes();

	// Header: the magic, then the size of everything that follows.
	out.extend_from_slice(&MAGIC.to_le_bytes());
	put_short(&mut out, (names.len() + 1) as u16);
	put_short(&mut out, bools.len() as u16);
	put_short(&mut out, nums.len() as u16);
	put_short(&mut out, offsets.len() as u16);
	put_short(&mut out, strings.len() as u16);

	out.extend_from_slice(names);
	out.push(0);
	out.extend_from_slice(&bools);
	align(&mut out);
	for n in nums {
		put_short(&mut out, n);
	}
	for o in offsets {
		put_short(&mut out, o);
	}
	out.extend_from_slice(&strings);
	align(&mut out);

	let ext = Extended::new();
	if !ext.is_empty() {
		put_short(&mut out, ext.bools.len() as u16);
		put_short(&mut out, ext.nums.len() as u16);
		put_short(&mut out, ext.strs.len() as u16);
		// The byte size of the section that comes next: one byte per boolean,
		// two per number and two per string offset.
		put_short(&mut out, (ext.bools.len() + 2 * ext.nums.len() + 2 * ext.strs.len()) as u16);
		put_short(&mut out, ext.table.len() as u16);
		out.resize(out.len() + ext.bools.len(), 1);
		for cap in &ext.nums {
			put_short(&mut out, cap.number());
		}
		for offset in &ext.value_offsets {
			put_short(&mut out, *offset);
		}
		for offset in &ext.name_offsets {
			put_short(&mut out, *offset);
		}
		align(&mut out);
		out.extend_from_slice(&ext.table);
	}
	out
}

/// The standard sections: the boolean flags, the numbers, and the string
/// offsets and string table, each sized up to the last slot the entry fills.
#[cfg(native)]
fn standard_sections() -> (Vec<u8>, Vec<u16>, Vec<u16>, Vec<u8>) {
	let mut bools = vec![0u8; last_index(Kind::Bool).map_or_default(|i| i as usize + 1)];
	let mut nums = vec![u16::MAX; last_index(Kind::Num).map_or_default(|i| i as usize + 1)];
	let mut offsets = vec![u16::MAX; last_index(Kind::Str).map_or_default(|i| i as usize + 1)];
	let mut strings = Vec::new();

	for cap in table::CAPS {
		if cap.kind == Kind::Bool
			&& let Some(i) = cap.index
		{
			bools[i as usize] = 1;
		} else if cap.kind == Kind::Num
			&& let Some(i) = cap.index
		{
			nums[i as usize] = cap.number();
		}
	}
	// The string table is filled in slot order, which is the order the entry
	// has to lay it out in.
	let mut by_slot: Vec<(u16, &Cap)> = table::CAPS
		.iter()
		.filter(|cap| cap.kind == Kind::Str)
		.filter_map(|cap| cap.index.map(|slot| (slot, cap)))
		.collect();
	by_slot.sort_unstable_by_key(|(slot, _)| *slot);
	for (slot, cap) in by_slot {
		offsets[slot as usize] = strings.len() as u16;
		strings.extend_from_slice(&cap.bytes());
		strings.push(0);
	}
	(bools, nums, offsets, strings)
}

/// The highest standard slot used by any capability of `kind`.
#[cfg(native)]
fn last_index(kind: Kind) -> Option<u16> {
	table::CAPS
		.iter()
		.filter(|c| c.kind == kind)
		.filter_map(|c| c.index)
		.max()
}

/// The extended section: the capabilities ncurses has no slot for, stored with
/// their names instead of their position.
#[cfg(native)]
struct Extended {
	/// The extended booleans, in name order.
	bools:         Vec<&'static Cap>,
	/// The extended numbers, in name order.
	nums:          Vec<&'static Cap>,
	/// The extended strings, in name order.
	strs:          Vec<&'static Cap>,
	/// Where each extended string's value sits in [`Extended::table`].
	value_offsets: Vec<u16>,
	/// Where each name sits in the name region of [`Extended::table`].
	name_offsets:  Vec<u16>,
	/// The extended string values, then the names of every extended
	/// capability, each NUL-terminated.
	table:         Vec<u8>,
}

#[cfg(native)]
impl Extended {
	/// Collects the extended capabilities. The table is sorted by name, so
	/// every list comes out in the order the entry stores it.
	fn new() -> Self {
		let extended: Vec<&'static Cap> = table::CAPS.iter().filter(|c| c.index.is_none()).collect();
		let bools: Vec<&'static Cap> = extended
			.iter()
			.copied()
			.filter(|c| c.kind == Kind::Bool)
			.collect();
		let nums: Vec<&'static Cap> = extended
			.iter()
			.copied()
			.filter(|c| c.kind == Kind::Num)
			.collect();
		let strs: Vec<&'static Cap> = extended
			.iter()
			.copied()
			.filter(|c| c.kind == Kind::Str)
			.collect();

		let mut table = Vec::new();
		let mut value_offsets = Vec::new();
		for cap in &strs {
			value_offsets.push(table.len() as u16);
			table.extend_from_slice(&cap.bytes());
			table.push(0);
		}
		let values_size = table.len();
		let mut name_offsets = Vec::new();
		for cap in bools.iter().chain(&nums).chain(&strs) {
			name_offsets.push((table.len() - values_size) as u16);
			table.extend_from_slice(cap.name.as_bytes());
			table.push(0);
		}
		Self { bools, nums, strs, value_offsets, name_offsets, table }
	}

	/// Whether the entry has no capability outside the standard sections.
	const fn is_empty(&self) -> bool {
		self.bools.is_empty() && self.nums.is_empty() && self.strs.is_empty()
	}
}

/// Appends a NUL if the output is not an even number of bytes long, which the
/// 16-bit sections that follow require.
#[cfg(native)]
fn align(out: &mut Vec<u8>) {
	if !out.len().is_multiple_of(2) {
		out.push(0);
	}
}

/// Appends a little-endian 16-bit value.
#[cfg(native)]
fn put_short(out: &mut Vec<u8>, v: u16) {
	out.extend_from_slice(&v.to_le_bytes());
}

/// Decodes the backslash and caret escapes of a terminfo source value into the
/// bytes they stand for.
///
/// Covers what the entry uses: `\E`, `\0nn`, `^X`, the single-letter escapes,
/// and the backslashed punctuation that quotes a comma or a colon.
#[cfg(native)]
fn decode_source(s: &str) -> Vec<u8> {
	let b = s.as_bytes();
	let mut out = Vec::with_capacity(b.len());
	let mut i = 0;
	while i < b.len() {
		match b[i] {
			b'\\' if i + 1 < b.len() => {
				let c = b[i + 1];
				match c {
					b'e' | b'E' => out.push(0x1b),
					b'0'..=b'7' => {
						let mut value = 0u16;
						let mut digits = 0;
						while digits < 3
							&& i + 1 + digits < b.len()
							&& (b'0'..=b'7').contains(&b[i + 1 + digits])
						{
							value = value * 8 + u16::from(b[i + 1 + digits] - b'0');
							digits += 1;
						}
						out.push(value as u8);
						i += digits;
					},
					b'n' | b'l' => out.push(b'\n'),
					b'r' => out.push(b'\r'),
					b't' => out.push(b'\t'),
					b'b' => out.push(0x08),
					b'f' => out.push(0x0c),
					b's' => out.push(b' '),
					other => out.push(other),
				}
				i += 2;
			},
			b'^' if i + 1 < b.len() => {
				let c = b[i + 1];
				out.push(if c == b'?' {
					0x7f
				} else {
					c.to_ascii_uppercase() & 0x1f
				});
				i += 2;
			},
			c => {
				out.push(c);
				i += 1;
			},
		}
	}
	out
}

/// Turns a source spelling into the bytes it stands for for `XTGETTCAP`, which
/// only understands `\E` and three-digit octal escapes.
fn unescape_literal(s: &str) -> Vec<u8> {
	let b = s.as_bytes();
	let mut out = Vec::with_capacity(b.len());
	let mut i = 0;
	while i < b.len() {
		if b[i] == b'\\' && i + 1 < b.len() {
			match b[i + 1] {
				b'e' | b'E' => {
					out.push(0x1b);
					i += 2;
					continue;
				},
				digit @ b'0'..=b'7'
					if i + 3 < b.len()
						&& (b'0'..=b'7').contains(&b[i + 2])
						&& (b'0'..=b'7').contains(&b[i + 3]) =>
				{
					let value = u16::from(digit - b'0') * 64
						+ u16::from(b[i + 2] - b'0') * 8
						+ u16::from(b[i + 3] - b'0');
					out.push(value as u8);
					i += 4;
					continue;
				},
				_ => {},
			}
		}
		out.push(b[i]);
		i += 1;
	}
	out
}

/// The facts about this terminal that the capability table cannot express, and
/// that `XTGETTCAP` reports for the `kitty-query-*` names.
///
/// The screen fills in what its own state decides, through
/// [`QueryInfo::with_screen`] (version, default colors, clipboard policy,
/// `allow_hyperlinks`); the embedder fills in what only the renderer knows,
/// through [`crate::Config`]'s `query` field (`font_family`, the other font
/// names, `font_size`, the DPI, `background_opacity`). A field left `None` is
/// answered as an unknown capability, which is what kitty does when one of its
/// queries has no value.
///
/// `Default` is what a terminal with no renderer to ask can still answer:
/// kitty's default font size and opacity, and nothing else.
#[derive(Clone, Debug)]
pub struct QueryInfo {
	/// `kitty-query-name`: the terminal's name. `None` answers the entry's own
	/// name, `xterm-kitty`.
	pub name:               Option<String>,
	/// `kitty-query-version`: the version, dotted, as XTVERSION reports it.
	pub version:            Option<String>,
	/// `kitty-query-allow_hyperlinks`: `yes`, `no` or `ask`. `None` follows the
	/// embedder's `allow_hyperlinks` setting, which can only be yes or no.
	pub allow_hyperlinks:   Option<String>,
	/// `kitty-query-font_family`: the font in use, as the renderer names it.
	pub font_family:        Option<String>,
	/// `kitty-query-bold_font`: the bold font.
	pub bold_font:          Option<String>,
	/// `kitty-query-italic_font`: the italic font.
	pub italic_font:        Option<String>,
	/// `kitty-query-bold_italic_font`: the bold italic font.
	pub bold_italic_font:   Option<String>,
	/// `kitty-query-font_size`: the font size in points.
	pub font_size:          Option<f32>,
	/// `kitty-query-dpi_x`: the horizontal resolution of the screen.
	pub dpi_x:              Option<f64>,
	/// `kitty-query-dpi_y`: the vertical resolution of the screen.
	pub dpi_y:              Option<f64>,
	/// `kitty-query-foreground`: the default foreground color.
	pub foreground:         Option<Rgb8>,
	/// `kitty-query-background`: the default background color.
	pub background:         Option<Rgb8>,
	/// `kitty-query-background_opacity`: how opaque the background is, in
	/// `0..=1`.
	pub background_opacity: Option<f32>,
	/// `kitty-query-clipboard_control`: the clipboard policy, in the spelling
	/// of the `clipboard_control` option.
	pub clipboard_control:  Option<String>,
	/// `kitty-query-os_name`: the system's name. `None` asks `uname`.
	pub os_name:            Option<String>,
}

impl Default for QueryInfo {
	/// kitty's own defaults for the two facts every terminal has an opinion
	/// about, and no value for the rest.
	fn default() -> Self {
		Self {
			name:               None,
			version:            None,
			allow_hyperlinks:   None,
			font_family:        None,
			bold_font:          None,
			italic_font:        None,
			bold_italic_font:   None,
			font_size:          Some(11.0),
			dpi_x:              None,
			dpi_y:              None,
			foreground:         None,
			background:         None,
			background_opacity: Some(1.0),
			clipboard_control:  None,
			os_name:            None,
		}
	}
}

impl QueryInfo {
	/// Fills in the facts the terminal's own state decides, for the screen to
	/// call just before answering a query.
	///
	/// The version is the one XTVERSION reports, the colors are the palette's
	/// current defaults (so a program that changed them is reported back), the
	/// clipboard policy is the one in force, and the hyperlink answer follows
	/// the embedder's setting unless it set one itself.
	pub(crate) fn with_screen(
		&mut self,
		version: (u32, u32, u32),
		palette: &Palette,
		config: &Config,
	) {
		self.version = Some(format!("{}.{}.{}", version.0, version.1, version.2));
		self.foreground = Some(palette.default_fg());
		self.background = Some(palette.default_bg());
		self.clipboard_control = Some(clipboard_option_string(&config.clipboard));
		if self.allow_hyperlinks.is_none() {
			let answer = if config.allow_hyperlinks { "yes" } else { "no" };
			self.allow_hyperlinks = Some(answer.to_owned());
		}
	}
}

/// What an `XTGETTCAP` query for one capability is answered with.
enum Answer {
	/// The entry has no such capability.
	Unknown,
	/// The capability is a boolean, or otherwise has no value to report.
	Flag,
	/// The capability's value.
	Value(Vec<u8>),
}

/// Answers the `XTGETTCAP` query `payload`, the bytes of a `DCS + q` sequence
/// after the introducer.
///
/// The payload is a `;`-separated list of hex-encoded capability names. Each
/// name is answered with its own `DCS 1 + r <name>[=<value>] ST`: a boolean
/// without a value, an unknown capability with a leading `0`, and nothing
/// batched into one reply. A name that is not hex or not UTF-8 stops the
/// answers there, as it does in kitty.
///
/// `TN` and `name` are answered with [`term_name`], `Co` and the other termcap
/// codes through [`table::ALIASES`], `query-os-name` with the system's name.
/// `RGB` is answered as the boolean ncurses defines it to be even though the
/// entry does not carry it. `kitty-query-*` is answered from `info`; a fact
/// `info` does not have is unknown, as it is in kitty.
pub(crate) fn xtgettcap(payload: &[u8], info: &QueryInfo) -> Vec<u8> {
	let mut out = Vec::new();
	for encoded in payload.split(|b| *b == b';') {
		let Some(name) = hex::decode(encoded).and_then(|b| String::from_utf8(b).ok()) else {
			break;
		};
		out.extend_from_slice(DCS);
		out.extend_from_slice(&reply(encoded, &name, info));
		out.extend_from_slice(ST);
	}
	out
}

/// Builds the body of the reply to a query for `name`, which was sent encoded
/// as `encoded`.
fn reply(encoded: &[u8], name: &str, info: &QueryInfo) -> Vec<u8> {
	match answer(name, info) {
		Answer::Unknown => {
			let mut out = b"0+r".to_vec();
			out.extend_from_slice(encoded);
			out
		},
		Answer::Flag => {
			let mut out = b"1+r".to_vec();
			out.extend_from_slice(encoded);
			out
		},
		Answer::Value(value) => {
			let mut out = b"1+r".to_vec();
			out.extend_from_slice(encoded);
			out.push(b'=');
			out.extend_from_slice(hex::encode(&value).as_bytes());
			out
		},
	}
}

/// Looks `name` up, in the order kitty does.
fn answer(name: &str, info: &QueryInfo) -> Answer {
	// The name of the terminal itself, under both of its spellings.
	if name == "TN" || name == "name" {
		return Answer::Value(term_name().as_bytes().to_vec());
	}
	// ncurses defines RGB as "this terminal can show direct color". kitty's
	// entry leaves it out, and so answers it as unknown; answering it is more
	// useful than copying that.
	if name == "RGB" {
		return Answer::Flag;
	}
	// The `query_terminal` kitten's queries, which are about the terminal
	// rather than about the entry.
	if let Some(rest) = name.strip_prefix("kitty-query-") {
		return match query_value(rest, info) {
			Some(value) => Answer::Value(value.into_bytes()),
			None => Answer::Unknown,
		};
	}
	if name == "query-os-name" || name == "query-os_name" {
		return Answer::Value(os_name().into_bytes());
	}
	if let Some(cap) = find(name) {
		return match cap.kind {
			Kind::Bool => Answer::Flag,
			_ => Answer::Value(cap.query_value()),
		};
	}
	// A termcap code is only answered for a capability with a value: an alias
	// of a boolean is as unknown as any name the entry does not have.
	let Some(target) = table::ALIASES
		.iter()
		.find(|(code, _)| *code == name)
		.map(|(_, target)| *target)
	else {
		return Answer::Unknown;
	};
	match find(target) {
		Some(cap) if cap.kind != Kind::Bool => Answer::Value(cap.query_value()),
		_ => Answer::Unknown,
	}
}

/// The value of one of the `query_terminal` kitten's queries, named without its
/// `kitty-query-` prefix, or `None` for a name that is not one of them.
///
/// The values are spelled the way kitty spells them: a color as `#rrggbb`,
/// a size, a resolution and an opacity as `%g` prints them, and the clipboards
/// as the words of the `clipboard_control` option.
fn query_value(name: &str, info: &QueryInfo) -> Option<String> {
	Some(match name {
		"name" => info.name.clone().unwrap_or_else(|| term_name().to_owned()),
		"version" => info.version.clone()?,
		"allow_hyperlinks" => info.allow_hyperlinks.clone()?,
		"font_family" => info.font_family.clone()?,
		"bold_font" => info.bold_font.clone()?,
		"italic_font" => info.italic_font.clone()?,
		"bold_italic_font" => info.bold_italic_font.clone()?,
		// `format!` prints a float the way `%g` does: as few digits as say it
		// exactly, and no exponent for the sizes and opacities there are.
		"font_size" => format!("{}", info.font_size?),
		"dpi_x" => format!("{}", info.dpi_x?),
		"dpi_y" => format!("{}", info.dpi_y?),
		"foreground" => info.foreground?.to_string(),
		"background" => info.background?.to_string(),
		"background_opacity" => format!("{}", info.background_opacity?),
		"clipboard_control" => info.clipboard_control.clone()?,
		"os_name" => info.os_name.clone().unwrap_or_else(os_name),
		_ => return None,
	})
}

/// The clipboard policy in the spelling of the `clipboard_control` option,
/// in the option's own order (kitty reports the words of a set, in no order).
fn clipboard_option_string(policy: &ClipboardPolicy) -> String {
	let mut words: Vec<&str> = Vec::new();
	if policy.write_clipboard {
		words.push("write-clipboard");
	}
	if policy.read_clipboard {
		words.push("read-clipboard");
	}
	if policy.read_clipboard_ask {
		words.push("read-clipboard-ask");
	}
	if policy.write_primary {
		words.push("write-primary");
	}
	if policy.read_primary {
		words.push("read-primary");
	}
	if policy.read_primary_ask {
		words.push("read-primary-ask");
	}
	if policy.no_append {
		words.push("no-append");
	}
	words.join(" ")
}

/// The capability named `name`, if the entry has one.
fn find(name: &str) -> Option<&'static Cap> {
	table::CAPS.iter().find(|c| c.name == name)
}

/// The name of the operating system, as `uname` reports it.
#[cfg(unix)]
fn os_name() -> String {
	// SAFETY: `uname` only writes into the `utsname` we own, and returns zero
	// on success; its `sysname` is a NUL-terminated array inside that value.
	let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
	// SAFETY: the pointer is valid for writes of the size `uname` needs.
	if unsafe { libc::uname(&raw mut uts) } != 0 {
		return std::env::consts::OS.to_owned();
	}
	let bytes: Vec<u8> = uts
		.sysname
		.iter()
		.take_while(|c| **c != 0)
		.map(|c| c.to_ne_bytes()[0])
		.collect();
	String::from_utf8_lossy_owned(bytes)
}

/// The name of the operating system where there is no `uname` (Rust's
/// target name; empty on wasm32).
#[cfg(not(unix))]
fn os_name() -> String {
	std::env::consts::OS.to_owned()
}

/// Writes the compiled entry into the terminfo directory `dir`, which the
/// caller hands to the child as `TERMINFO`.
///
/// The entry is written both as `x/xterm-kitty`, the layout every system
/// reads, and as `78/xterm-kitty`, the name ncurses on macOS hashes the entry
/// to. Each is written to a temporary file and renamed into place, so a reader
/// never sees a half-written entry, and an entry that is already there and
/// correct is left untouched.
///
/// Returns the hashed path, the one to point `TERMINFO` at.
///
/// # Errors
/// When the directories cannot be created or the entry cannot be written.
#[cfg(native)]
pub(crate) fn install(dir: &Path) -> io::Result<PathBuf> {
	let _span = tracing::debug_span!("terminfo_install", path = %dir.display()).entered();
	let entry = term_name();
	let hashed = dir.join("78").join(entry);
	write_atomic(&dir.join("x").join(entry), BLOB.as_slice())?;
	write_atomic(&hashed, BLOB.as_slice())?;
	Ok(hashed)
}

/// Whether both entries [`install`] writes are in `dir`.
#[cfg(native)]
pub(crate) fn installed(dir: &Path) -> bool {
	let entry = term_name();
	["x", "78"]
		.iter()
		.all(|layout| dir.join(layout).join(entry).is_file())
}

/// Writes `data` to `path` through a temporary file in the same directory.
#[cfg(native)]
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
	if let Ok(current) = fs::read(path)
		&& current == data
	{
		return Ok(());
	}
	let Some(dir) = path.parent() else {
		return Err(io::Error::new(io::ErrorKind::InvalidInput, "path has no directory"));
	};
	fs::create_dir_all(dir)?;
	let name = path
		.file_name()
		.unwrap_or_default()
		.to_string_lossy()
		.into_owned();
	let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
	let result = fs::write(&tmp, data).and_then(|()| fs::rename(&tmp, path));
	if result.is_err() {
		let _ = fs::remove_file(&tmp);
	}
	result
}

#[cfg(test)]
mod tests {
	use std::{path::PathBuf, process::Command};

	use super::*;

	/// A fresh directory to install into, named after the test using it.
	fn scratch(tag: &str) -> PathBuf {
		let dir = std::env::temp_dir().join(format!("aiden-term-{tag}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&dir);
		dir
	}

	/// The reply to each of `names`, which are sent in one query, with no
	/// terminal facts to report.
	fn query(names: &[&str]) -> String {
		query_with(&QueryInfo::default(), names)
	}

	/// The same, with facts about the terminal to report.
	fn query_with(info: &QueryInfo, names: &[&str]) -> String {
		let payload: Vec<String> = names
			.iter()
			.map(|name| hex::encode(name.as_bytes()))
			.collect();
		String::from_utf8(xtgettcap(payload.join(";").as_bytes(), info)).expect("ascii reply")
	}

	/// The value a query for `name` was answered with, or `None` when the
	/// answer had no value.
	fn answer_value(info: &QueryInfo, name: &str) -> Option<String> {
		let reply = query_with(info, &[name]);
		let value =
			reply.strip_circumfix(&format!("\x1bP1+r{}=", hex::encode(name.as_bytes())), "\x1b\\")?;
		String::from_utf8(hex::decode(value.as_bytes())?).ok()
	}

	/// FNV-1a, for pinning a blob without embedding it.
	fn fnv1a(data: &[u8]) -> u64 {
		aiden_hash::fnv1a_64(data)
	}

	#[test]
	fn xtgettcap_answers_the_terminal_name_for_tn_and_name() {
		assert_eq!(query(&["TN"]), "\x1bP1+r544e=787465726d2d6b69747479\x1b\\");
		assert_eq!(query(&["name"]), "\x1bP1+r6e616d65=787465726d2d6b69747479\x1b\\");
	}

	#[test]
	fn xtgettcap_answers_numbers_with_their_decimal_digits() {
		assert_eq!(query(&["colors"]), "\x1bP1+r636f6c6f7273=323536\x1b\\");
		assert_eq!(query(&["cols"]), "\x1bP1+r636f6c73=3830\x1b\\");
		assert_eq!(query(&["pairs"]), "\x1bP1+r7061697273=3332373637\x1b\\");
	}

	#[test]
	fn xtgettcap_resolves_termcap_codes() {
		// `Co` is the termcap code for `colors`; the reply echoes the code it
		// was asked about, with the value of the capability it names.
		assert_eq!(query(&["Co"]), "\x1bP1+r436f=323536\x1b\\");
		assert_eq!(
			query(&["cm"]),
			query(&["cup"]).replace(&hex::encode(b"cup"), &hex::encode(b"cm"))
		);
	}

	#[test]
	fn xtgettcap_answers_booleans_without_a_value() {
		assert_eq!(query(&["Su"]), "\x1bP1+r5375\x1b\\");
		assert_eq!(query(&["Tc"]), "\x1bP1+r5463\x1b\\");
		assert_eq!(query(&["am"]), "\x1bP1+r616d\x1b\\");
		// ncurses defines RGB; kitty's entry does not carry it.
		assert_eq!(query(&["RGB"]), "\x1bP1+r524742\x1b\\");
	}

	#[test]
	fn xtgettcap_answers_a_parameterised_string_with_its_source_spelling() {
		// `%` sequences are handed back untouched, backslash-E and all, for the
		// caller to fill in. `Ss` is `\E[%p1%d\sq`.
		assert_eq!(
			query(&["Ss"]),
			format!("\x1bP1+r{}=5c455b25703125645c7371\x1b\\", hex::encode(b"Ss"))
		);
		// `cup` is `\E[%i%p1%d;%p2%dH`.
		assert_eq!(
			query(&["cup"]),
			format!("\x1bP1+r{}=5c455b256925703125643b257032256448\x1b\\", hex::encode(b"cup"))
		);
	}

	#[test]
	fn xtgettcap_answers_an_unparameterised_string_with_its_bytes() {
		// `XR` is `\E[>0q`: the reply carries the escape itself.
		assert_eq!(query(&["XR"]), "\x1bP1+r5852=1b5b3e3071\x1b\\");
		// `kbs` is `\177`: an octal escape becomes the byte, not its digits.
		assert_eq!(query(&["kbs"]), "\x1bP1+r6b6273=7f\x1b\\");
	}

	#[test]
	fn xtgettcap_answers_an_unknown_capability() {
		assert_eq!(query(&["nosuchcap"]), "\x1bP0+r6e6f73756368636170\x1b\\");
		// A termcap code that aliases a boolean is as unknown as any other name
		// the entry does not have, because a boolean has no value to return.
		assert_eq!(query(&["xn"]), "\x1bP0+r786e\x1b\\");
		// A `kitty-query-*` fact the terminal does not know is unknown too.
		assert_eq!(query(&["kitty-query-version"]), {
			format!("\x1bP0+r{}\x1b\\", hex::encode(b"kitty-query-version"))
		});
	}

	#[test]
	fn xtgettcap_reports_the_os_name() {
		let reply = query(&["query-os-name"]);
		let prefix = format!("\x1bP1+r{}=", hex::encode(b"query-os-name"));
		let name = reply.strip_circumfix(&prefix, "\x1b\\").expect("framed");
		assert!(!name.is_empty(), "the system has a name");
		assert_eq!(hex::decode(name.as_bytes()).as_deref(), Some(os_name().as_bytes()));
	}

	#[test]
	fn xtgettcap_answers_each_name_in_its_own_reply() {
		assert_eq!(
			query(&["TN", "no"]),
			"\x1bP1+r544e=787465726d2d6b69747479\x1b\\\x1bP0+r6e6f\x1b\\"
		);
	}

	#[test]
	fn xtgettcap_stops_at_a_malformed_name() {
		// An odd number of hex digits stops the answers, so `no` is not reached.
		let mut payload = hex::encode(b"TN").into_bytes();
		payload.push(b';');
		payload.extend_from_slice(b"4");
		let info = QueryInfo::default();
		assert_eq!(xtgettcap(&payload, &info), b"\x1bP1+r544e=787465726d2d6b69747479\x1b\\");
		// Likewise a name that is not UTF-8: kitty cannot name it in a reply,
		// so nothing at all is sent for it or for the names after it.
		assert_eq!(xtgettcap(b"ff;544e", &info), b"");
	}

	#[test]
	fn xtgettcap_replies_to_an_empty_payload() {
		assert_eq!(xtgettcap(b"", &QueryInfo::default()), b"\x1bP0+r\x1b\\");
	}

	#[test]
	fn xtgettcap_answers_the_query_terminal_queries() {
		let info = QueryInfo::default();
		// Without a value the answer is the unknown one, which is what kitty
		// sends for a query it cannot answer.
		assert_eq!(
			query_with(&info, &["kitty-query-font_family"]),
			format!("\x1bP0+r{}\x1b\\", hex::encode(b"kitty-query-font_family"))
		);
		// The terminal always knows its own name, and the system's.
		assert_eq!(answer_value(&info, "kitty-query-name").as_deref(), Some("xterm-kitty"));
		assert_eq!(answer_value(&info, "kitty-query-os_name").as_deref(), Some(&os_name()[..]));
		// kitty's own defaults for the two facts every terminal has an opinion
		// about, in `%g` spelling: `11` and `1`, not `11.0` and `1.0`.
		assert_eq!(answer_value(&info, "kitty-query-font_size").as_deref(), Some("11"));
		assert_eq!(answer_value(&info, "kitty-query-background_opacity").as_deref(), Some("1"));
		// A name that is not one of the kitten's queries is unknown, even with
		// the prefix.
		assert_eq!(
			query_with(&info, &["kitty-query-nonsense"]),
			format!("\x1bP0+r{}\x1b\\", hex::encode(b"kitty-query-nonsense"))
		);
	}

	#[test]
	fn xtgettcap_spells_the_query_values_the_way_kitty_does() {
		let info = QueryInfo {
			name:               Some("Example".to_owned()),
			version:            Some("0.48.2".to_owned()),
			allow_hyperlinks:   Some("ask".to_owned()),
			font_family:        Some("Fira Code".to_owned()),
			bold_font:          Some("Fira Code Bold".to_owned()),
			italic_font:        Some("Fira Code Italic".to_owned()),
			bold_italic_font:   Some("Fira Code Bold Italic".to_owned()),
			font_size:          Some(11.5),
			dpi_x:              Some(110.0),
			dpi_y:              Some(109.5),
			foreground:         Some(Rgb8::new(0xdd, 0xdd, 0xdd)),
			background:         Some(Rgb8::new(0, 0x12, 0x34)),
			background_opacity: Some(0.9),
			clipboard_control:  Some("write-clipboard read-clipboard-ask".to_owned()),
			os_name:            Some("Darwin".to_owned()),
		};
		for (name, value) in [
			("kitty-query-name", "Example"),
			("kitty-query-version", "0.48.2"),
			("kitty-query-allow_hyperlinks", "ask"),
			("kitty-query-font_family", "Fira Code"),
			("kitty-query-bold_font", "Fira Code Bold"),
			("kitty-query-italic_font", "Fira Code Italic"),
			("kitty-query-bold_italic_font", "Fira Code Bold Italic"),
			("kitty-query-font_size", "11.5"),
			("kitty-query-dpi_x", "110"),
			("kitty-query-dpi_y", "109.5"),
			("kitty-query-foreground", "#dddddd"),
			("kitty-query-background", "#001234"),
			("kitty-query-background_opacity", "0.9"),
			("kitty-query-clipboard_control", "write-clipboard read-clipboard-ask"),
			("kitty-query-os_name", "Darwin"),
		] {
			assert_eq!(answer_value(&info, name).as_deref(), Some(value), "{name}");
			// And the exact bytes: `1 + r <hexname>=<hexvalue>`.
			let hexvalue = hex::encode(value.as_bytes());
			assert_eq!(
				query_with(&info, &[name]),
				format!("\x1bP1+r{}={hexvalue}\x1b\\", hex::encode(name.as_bytes())),
				"{name}"
			);
		}
	}

	#[test]
	fn decode_source_handles_the_escapes_the_entry_uses() {
		assert_eq!(decode_source(r"\E[1m"), b"\x1b[1m");
		assert_eq!(decode_source(r"\e[0m"), b"\x1b[0m");
		assert_eq!(decode_source(r"\177"), b"\x7f");
		assert_eq!(decode_source(r"\007"), b"\x07");
		assert_eq!(decode_source("^G"), b"\x07");
		assert_eq!(decode_source("^?"), b"\x7f");
		assert_eq!(decode_source(r"\E[0\sq"), b"\x1b[0 q");
		assert_eq!(decode_source(r"++\,\,"), b"++,,");
		assert_eq!(decode_source(r"%%"), b"%%");
	}

	#[test]
	fn compile_produces_the_entry_tic_produces() {
		let blob = compile();
		// What tic compiles of the entry source with `Pst` added.
		assert_eq!(blob.len(), 3744, "the compiled entry has a fixed size");
		assert_eq!(fnv1a(&blob), 0xdf79_ccfd_9ce4_82a3, "compiled bytes changed");
	}

	#[test]
	fn compile_lays_out_the_standard_sections() {
		let blob = compile();
		let short = |at: usize| u16::from_le_bytes([blob[at], blob[at + 1]]);
		assert_eq!(short(0), MAGIC);
		assert_eq!(short(2), 21, "name size includes the NUL");
		assert_eq!(short(4), 28, "booleans up to and including `ccc`");
		assert_eq!(short(6), 15, "numbers up to and including `pairs`");
		assert_eq!(short(8), 361, "strings up to and including `setab`");
		assert_eq!(short(10), 1469, "size of the string table");
		assert_eq!(&blob[12..33], b"xterm-kitty|KovIdTTY\0");
		// `bw` and `am` are set; `ccc` is the last slot.
		assert_eq!(blob[33], 1);
		assert_eq!(blob[34], 1);
		assert_eq!(blob[60], 1);
		// The number section starts on an even offset: `cols`, `init_tabs`,
		// `lines`, then a run of absent slots.
		assert_eq!(short(62), 80);
		assert_eq!(short(64), 8);
		assert_eq!(short(66), 24);
		assert_eq!(short(88), 256, "`colors`");
		assert_eq!(short(90), 32767, "`pairs`");
	}

	#[test]
	fn compile_orders_the_string_table_by_slot() {
		let blob = compile();
		// Slots 0 to 2 are `cbt`, `bel` and `cr`, and the table holds their
		// values in that order.
		assert_eq!(&blob[814..822], b"\x1b[Z\0\x07\0\r\0");
	}

	#[test]
	fn compile_reports_the_extended_capabilities_by_name() {
		let blob = compile();
		let ext = 2284;
		assert_eq!(ext % 2, 0, "the extended header starts on an even offset");
		let short = |at: usize| u16::from_le_bytes([blob[at], blob[at + 1]]);
		assert_eq!(short(ext), 4, "four extended booleans");
		assert_eq!(short(ext + 2), 0, "no extended numbers");
		assert_eq!(short(ext + 4), 80, "eighty extended strings");
		assert_eq!(short(ext + 6), 164, "size of the booleans and the offsets");
		assert_eq!(short(ext + 8), 1118, "size of the extended string table");
		assert_eq!(&blob[ext + 10..ext + 14], &[1, 1, 1, 1], "Su, Tc, XF and fullkbd");
		let names = &blob[blob.len() - 433..];
		assert!(names.starts_with(b"Su\0Tc\0XF\0fullkbd\0BD\0BE\0Cr\0Cs\0"));
		assert!(names.ends_with(b"setrgbb\0setrgbf\0smxx\0"));
		assert_eq!(blob.len() - 1118, 2626, "the extended table starts after the offsets");
	}

	#[test]
	fn install_writes_both_layouts_and_leaves_them_alone() {
		let dir = scratch("install");
		let hashed = install(&dir).expect("install");
		assert_eq!(hashed, dir.join("78").join("xterm-kitty"));
		let expected = compile();
		for path in [dir.join("x").join("xterm-kitty"), hashed.clone()] {
			assert_eq!(fs::read(&path).expect("entry written"), expected, "{}", path.display());
		}
		let stamp = fs::metadata(&hashed)
			.expect("metadata")
			.modified()
			.expect("mtime");
		install(&dir).expect("install again");
		assert_eq!(
			fs::metadata(&hashed)
				.expect("metadata")
				.modified()
				.expect("mtime"),
			stamp
		);
		let leftovers: Vec<String> = fs::read_dir(dir.join("78"))
			.expect("read dir")
			.map(|entry| entry.expect("entry").path())
			.filter(|path| {
				path
					.extension()
					.is_some_and(|kind| kind.eq_ignore_ascii_case("tmp"))
			})
			.map(|path| {
				path
					.file_name()
					.unwrap_or_default()
					.to_string_lossy()
					.into_owned()
			})
			.collect();
		assert!(leftovers.is_empty(), "temporary files left behind: {leftovers:?}");
		let _ = fs::remove_dir_all(&dir);
	}

	#[test]
	fn install_replaces_a_stale_entry() {
		let dir = scratch("stale");
		let path = dir.join("x").join("xterm-kitty");
		fs::create_dir_all(path.parent().expect("directory")).expect("create");
		fs::write(&path, b"stale").expect("write");
		install(&dir).expect("install");
		assert_eq!(fs::read(&path).expect("read"), compile());
		let _ = fs::remove_dir_all(&dir);
	}

	/// Whether infocmp's `line` names `Pst`, the capability Aiden adds to
	/// kitty's entry: `\tPst=…,` in an entry, `\tPst: …` in a comparison.
	fn terns_own(line: &str) -> bool {
		line
			.trim_start()
			.strip_prefix("Pst")
			.is_some_and(|rest| rest.starts_with(['=', ':']))
	}

	#[test]
	fn infocmp_reports_no_difference_to_the_reference_entry_but_terns_own() {
		let reference_dir = Path::new("/work/.ref/kitty/terminfo");
		if Command::new("infocmp").arg("-V").output().is_err() {
			eprintln!("skipping: infocmp is not on PATH");
			return;
		}
		if !reference_dir.join("x/xterm-kitty").exists()
			&& !reference_dir.join("78/xterm-kitty").exists()
		{
			eprintln!("skipping: no reference entry in {}", reference_dir.display());
			return;
		}
		let dir = scratch("infocmp");
		install(&dir).expect("install");
		let read = |database: &Path| {
			let out = Command::new("infocmp")
				.arg("-x")
				.arg("-1")
				.arg("-A")
				.arg(database)
				.arg("xterm-kitty")
				.output()
				.expect("infocmp runs");
			assert!(
				out.status.success(),
				"infocmp failed on {}: {}",
				database.display(),
				String::from_utf8_lossy(&out.stderr)
			);
			let text = String::from_utf8(out.stdout).expect("utf-8");
			// The first line names the file the entry was read from.
			text
				.lines()
				.filter(|line| !line.starts_with('#') && !terns_own(line))
				.collect::<Vec<_>>()
				.join("\n")
		};
		let ours = read(&dir);
		let theirs = read(reference_dir);
		assert_eq!(ours, theirs, "our entry differs from the reference");
		// Belt and braces: ask infocmp itself to compare the two databases.
		let difference = Command::new("infocmp")
			.arg("-x")
			.arg("-d")
			.arg("-A")
			.arg(&dir)
			.arg("-B")
			.arg(reference_dir)
			.arg("xterm-kitty")
			.arg("xterm-kitty")
			.output()
			.expect("infocmp compares");
		let report = String::from_utf8_lossy(&difference.stdout);
		let differences: String = report
			.lines()
			.filter(|line| line.starts_with('\t') && !line.starts_with("\t#") && !terns_own(line))
			.collect::<Vec<_>>()
			.join("\n");
		assert!(differences.is_empty(), "infocmp reports differences:\n{report}");
		let _ = fs::remove_dir_all(&dir);
	}
}
