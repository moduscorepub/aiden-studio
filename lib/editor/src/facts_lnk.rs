//! Metadata-card fact provider and content sniffer for Windows Shell Link
//! (`.lnk`, MS-SHLLINK) shortcut files.
//!
//! All reads are strictly bounds-checked against untrusted byte slices with
//! overflow-checked arithmetic and hard iteration caps so truncated or crafted
//! shortcut files never panic.

use std::path::Path;

use aiden_textbuf::encoding::WINDOWS_1252;

use crate::facts::{FactProvider, FactRow, FactSheet};

/// Metadata-card fact provider for Windows Shell Link (`.lnk`) files.
pub const PROVIDER: FactProvider = FactProvider { name: "lnk", extract };

/// Size of the fixed `ShellLinkHeader` in bytes (`0x4c`).
const HEADER_SIZE: usize = 0x4c;

/// 20-byte `.lnk` header magic: `HeaderSize` (`0x0000_004c`) followed by
/// `CLSID_ShellLink` `{00021401-0000-0000-C000-000000000046}`.
const LNK_MAGIC: [u8; 20] = [
	0x4c, 0x00, 0x00, 0x00, 0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00,
	0x00, 0x00, 0x00, 0x46,
];

/// `LinkFlags` bit masks (MS-SHLLINK §2.1.1).
const FLAG_HAS_LINK_TARGET_ID_LIST: u32 = 0x0000_0001;
const FLAG_HAS_LINK_INFO: u32 = 0x0000_0002;
const FLAG_HAS_NAME: u32 = 0x0000_0004;
const FLAG_HAS_RELATIVE_PATH: u32 = 0x0000_0008;
const FLAG_HAS_WORKING_DIR: u32 = 0x0000_0010;
const FLAG_HAS_ARGUMENTS: u32 = 0x0000_0020;
const FLAG_HAS_ICON_LOCATION: u32 = 0x0000_0040;
const FLAG_IS_UNICODE: u32 = 0x0000_0080;
const FLAG_FORCE_NO_LINK_INFO: u32 = 0x0000_0100;
const FLAG_RUN_AS_USER: u32 = 0x0000_2000;

/// `LinkInfoFlags` bit masks (MS-SHLLINK §2.3).
const LINK_INFO_LOCAL: u32 = 0x0000_0001;
const LINK_INFO_NETWORK: u32 = 0x0000_0002;

/// `CommonNetworkRelativeLinkFlags` bit indicating a valid `DeviceName`.
const CNRL_VALID_DEVICE: u32 = 0x0000_0001;

/// `ExtraData` block signatures (MS-SHLLINK §2.5).
const SIG_ENV_VAR: u32 = 0xa000_0001;
const SIG_TRACKER: u32 = 0xa000_0003;
const SIG_ICON_ENV: u32 = 0xa000_0007;

/// Windows `FILETIME` epoch (`1601-01-01T00:00:00Z`) to Unix epoch
/// (`1970-01-01T00:00:00Z`) delta in whole seconds.
const FILETIME_UNIX_DIFF_SECS: i64 = 11_644_473_600;
/// `FILETIME` ticks (100 ns intervals) per second.
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;

/// Maximum `ExtraData` blocks scanned in a single file.
const MAX_EXTRA_BLOCKS: usize = 64;
/// Maximum byte length decoded from any single string field.
const MAX_STRING_BYTES: usize = 4096;

/// Returns whether `head` starts with the 20-byte Windows Shell Link magic
/// (`HeaderSize == 0x4c` and `CLSID_ShellLink`).
pub fn sniff_magic(head: &[u8]) -> bool {
	head.len() >= LNK_MAGIC.len() && head[..LNK_MAGIC.len()] == LNK_MAGIC
}

/// Extracts a [`FactSheet`] from Windows Shell Link (`.lnk`) `bytes`.
pub fn extract(_path: &Path, bytes: &[u8]) -> Option<FactSheet> {
	if bytes.len() < HEADER_SIZE || !sniff_magic(bytes) {
		return None;
	}

	let flags = read_u32_le(bytes, 20)?;
	let file_attrs = read_u32_le(bytes, 24)?;
	let creation_time = read_u64_le(bytes, 28)?;
	let access_time = read_u64_le(bytes, 36)?;
	let write_time = read_u64_le(bytes, 44)?;
	let file_size = read_u32_le(bytes, 52)?;
	let icon_index = read_i32_le(bytes, 56)?;
	let show_command = read_u32_le(bytes, 60)?;

	let mut pos = HEADER_SIZE;
	let mut sections_ok = true;

	// 1. Optional LinkTargetIDList (skip cleanly).
	if flags & FLAG_HAS_LINK_TARGET_ID_LIST != 0 {
		if let Some(id_list_size) = read_u16_le(bytes, pos)
			&& let Some(end) = pos
				.checked_add(2)
				.and_then(|s| s.checked_add(usize::from(id_list_size)))
			&& end <= bytes.len()
		{
			pos = end;
		} else {
			sections_ok = false;
		}
	}

	// 2. Optional LinkInfo.
	let mut link_info = LinkInfo::default();
	if sections_ok && flags & FLAG_HAS_LINK_INFO != 0 {
		if let Some(li_size_u32) = read_u32_le(bytes, pos)
			&& (li_size_u32 as usize) >= 28
			&& let Some(end) = pos.checked_add(li_size_u32 as usize)
			&& end <= bytes.len()
		{
			if flags & FLAG_FORCE_NO_LINK_INFO == 0 {
				link_info = parse_link_info(&bytes[pos..end]);
			}
			pos = end;
		} else {
			sections_ok = false;
		}
	}

	// 3. Optional StringData (fixed order per MS-SHLLINK §2.4).
	let mut strings = StringData::default();
	if sections_ok {
		let is_unicode = flags & FLAG_IS_UNICODE != 0;
		let read_opt = |bit: u32, cur: &mut usize, ok: &mut bool| -> Option<String> {
			if !*ok || flags & bit == 0 {
				return None;
			}
			if let Some(s) = read_counted_string(bytes, cur, is_unicode) {
				Some(s)
			} else {
				*ok = false;
				None
			}
		};
		strings.name = read_opt(FLAG_HAS_NAME, &mut pos, &mut sections_ok);
		strings.relative_path = read_opt(FLAG_HAS_RELATIVE_PATH, &mut pos, &mut sections_ok);
		strings.working_dir = read_opt(FLAG_HAS_WORKING_DIR, &mut pos, &mut sections_ok);
		strings.arguments = read_opt(FLAG_HAS_ARGUMENTS, &mut pos, &mut sections_ok);
		strings.icon_location = read_opt(FLAG_HAS_ICON_LOCATION, &mut pos, &mut sections_ok);
	}

	// 4. Optional ExtraData blocks.
	let extra = if sections_ok {
		parse_extra_data(bytes, pos)
	} else {
		ExtraData::default()
	};

	let mut rows = Vec::new();

	// Target path: prefer local path, then network path, then env target.
	let local_target = combine_target_path(
		link_info.local_base_path.as_deref(),
		link_info.common_path_suffix.as_deref(),
	);
	let network_target =
		combine_target_path(link_info.net_name.as_deref(), link_info.common_path_suffix.as_deref());

	let primary_target = local_target
		.as_deref()
		.or(network_target.as_deref())
		.or(extra.env_target.as_deref());
	if let Some(target) = primary_target {
		push_row(&mut rows, "Target", target);
	}
	if let Some(env_target) = extra.env_target.as_deref()
		&& primary_target != Some(env_target)
	{
		push_row(&mut rows, "Environment Target", env_target);
	}
	if let Some(net_name) = link_info.net_name.as_deref() {
		let share = match link_info.device_name.as_deref() {
			Some(dev) => format!("{net_name} ({dev})"),
			None => net_name.to_owned(),
		};
		push_row(&mut rows, "Network Share", share);
	} else if let Some(dev) = link_info.device_name.as_deref() {
		push_row(&mut rows, "Network Device", dev);
	}
	if let Some(rel) = non_empty(strings.relative_path.as_deref()) {
		push_row(&mut rows, "Relative Path", rel);
	}
	if let Some(args) = non_empty(strings.arguments.as_deref()) {
		push_row(&mut rows, "Arguments", args);
	}
	if let Some(wd) = non_empty(strings.working_dir.as_deref()) {
		push_row(&mut rows, "Working Directory", wd);
	}
	if let Some(desc) = non_empty(strings.name.as_deref()) {
		push_row(&mut rows, "Description", desc);
	}

	let icon_path =
		non_empty(strings.icon_location.as_deref()).or_else(|| non_empty(extra.icon_env.as_deref()));
	if let Some(icon) = icon_path {
		let value = if icon_index != 0 {
			format!("{icon}, {icon_index}")
		} else {
			icon.to_owned()
		};
		push_row(&mut rows, "Icon", value);
	} else if icon_index != 0 {
		push_row(&mut rows, "Icon Index", icon_index.to_string());
	}
	if let Some(icon_env) = non_empty(extra.icon_env.as_deref())
		&& icon_path != Some(icon_env)
	{
		push_row(&mut rows, "Icon (Environment)", icon_env);
	}

	push_row(&mut rows, "Window", format_show_command(show_command));

	if file_size > 0 {
		push_row(&mut rows, "Target Size", crate::human_size(u64::from(file_size)));
	}
	if let Some(attrs) = format_file_attributes(file_attrs) {
		push_row(&mut rows, "Attributes", attrs);
	}
	if let Some(volume) = format_volume(&link_info) {
		push_row(&mut rows, "Volume", volume);
	}
	if let Some(machine_id) = non_empty(extra.machine_id.as_deref()) {
		push_row(&mut rows, "Machine ID", machine_id);
	}
	if flags & FLAG_RUN_AS_USER != 0 {
		push_row(&mut rows, "Elevation", "Run as administrator");
	}
	if let Some(created) = format_filetime(creation_time) {
		push_row(&mut rows, "Created", created);
	}
	if let Some(written) = format_filetime(write_time) {
		push_row(&mut rows, "Modified", written);
	}
	if let Some(accessed) = format_filetime(access_time) {
		push_row(&mut rows, "Accessed", accessed);
	}

	Some(FactSheet { kind: Some(String::from("Windows Shortcut")), rows, ..FactSheet::default() })
}

// ---------------------------------------------------------------------------
// Section structures & parsers
// ---------------------------------------------------------------------------

/// Extracted fields from a `LinkInfo` structure.
#[derive(Default)]
struct LinkInfo {
	/// Local base path (`LocalBasePath` or `LocalBasePathUnicode`).
	local_base_path:    Option<String>,
	/// Common path suffix (`CommonPathSuffix` or `CommonPathSuffixUnicode`).
	common_path_suffix: Option<String>,
	/// Network share name (`NetName` or `NetNameUnicode`).
	net_name:           Option<String>,
	/// Mapped drive/device name (`DeviceName` or `DeviceNameUnicode`).
	device_name:        Option<String>,
	/// Volume label from `VolumeID`.
	volume_label:       Option<String>,
	/// Volume serial number from `VolumeID`.
	volume_serial:      Option<u32>,
	/// Drive type code from `VolumeID`.
	drive_type:         Option<u32>,
}

/// Extracted fields from `StringData`.
#[derive(Default)]
struct StringData {
	/// Shortcut description (`NAME_STRING`).
	name:          Option<String>,
	/// Relative path to target (`RELATIVE_PATH`).
	relative_path: Option<String>,
	/// Working directory (`WORKING_DIR`).
	working_dir:   Option<String>,
	/// Command-line arguments (`COMMAND_LINE_ARGUMENTS`).
	arguments:     Option<String>,
	/// Icon resource location (`ICON_LOCATION`).
	icon_location: Option<String>,
}

/// Extracted fields from `ExtraData` blocks.
#[derive(Default)]
struct ExtraData {
	/// Target path with environment variables (`EnvironmentVariableDataBlock`).
	env_target: Option<String>,
	/// `NetBIOS` machine ID (`TrackerDataBlock`).
	machine_id: Option<String>,
	/// Icon path with environment variables (`IconEnvironmentDataBlock`).
	icon_env:   Option<String>,
}

/// Parses a validated `LinkInfo` slice (`len >= 28`).
fn parse_link_info(li: &[u8]) -> LinkInfo {
	let mut out = LinkInfo::default();
	let Some(header_size) = read_u32_le(li, 4) else {
		return out;
	};
	let Some(li_flags) = read_u32_le(li, 8) else {
		return out;
	};
	let Some(vol_off) = read_u32_le(li, 12) else {
		return out;
	};
	let Some(local_off) = read_u32_le(li, 16) else {
		return out;
	};
	let Some(net_off) = read_u32_le(li, 20) else {
		return out;
	};
	let Some(suffix_off) = read_u32_le(li, 24) else {
		return out;
	};

	let has_unicode_hdr = header_size >= 0x24 && li.len() >= 0x24;
	let local_uni_off = if has_unicode_hdr {
		read_u32_le(li, 28)
	} else {
		None
	};
	let suffix_uni_off = if has_unicode_hdr {
		read_u32_le(li, 32)
	} else {
		None
	};

	if li_flags & LINK_INFO_LOCAL != 0 {
		// VolumeID
		let vol_start = vol_off as usize;
		if vol_off > 0
			&& let Some(vol_size_u32) = read_u32_le(li, vol_start)
			&& (vol_size_u32 as usize) >= 16
			&& let Some(vol_end) = vol_start.checked_add(vol_size_u32 as usize)
			&& let Some(vol) = li.get(vol_start..vol_end)
		{
			out.drive_type = read_u32_le(vol, 4);
			out.volume_serial = read_u32_le(vol, 8).filter(|&s| s != 0);
			if let Some(label_off) = read_u32_le(vol, 12) {
				let label = if label_off == 0x14 && vol.len() >= 20 {
					read_u32_le(vol, 16).and_then(|u_off| read_utf16le_nul_at(vol, u_off as usize))
				} else if label_off > 0 {
					read_ansi_nul_at(vol, label_off as usize)
				} else {
					None
				};
				out.volume_label = label.filter(|s| !s.is_empty());
			}
		}

		// LocalBasePath (prefer Unicode when present).
		let local_uni = local_uni_off
			.filter(|&o| o > 0)
			.and_then(|o| read_utf16le_nul_at(li, o as usize))
			.filter(|s| !s.is_empty());
		out.local_base_path = local_uni.or_else(|| {
			(local_off > 0)
				.then(|| read_ansi_nul_at(li, local_off as usize))
				.flatten()
				.filter(|s| !s.is_empty())
		});
	}

	let net_start = net_off as usize;
	if li_flags & LINK_INFO_NETWORK != 0
		&& net_off > 0
		&& let Some(net_size_u32) = read_u32_le(li, net_start)
		&& (net_size_u32 as usize) >= 20
		&& let Some(net_end) = net_start.checked_add(net_size_u32 as usize)
		&& let Some(net) = li.get(net_start..net_end)
	{
		let net_flags = read_u32_le(net, 4).unwrap_or(0);
		let net_name_off = read_u32_le(net, 8).unwrap_or(0);
		let dev_name_off = read_u32_le(net, 12).unwrap_or(0);
		let has_net_uni = net_name_off > 0x14 && net.len() >= 28;

		let net_uni = if has_net_uni {
			read_u32_le(net, 20)
				.filter(|&o| o > 0)
				.and_then(|o| read_utf16le_nul_at(net, o as usize))
				.filter(|s| !s.is_empty())
		} else {
			None
		};
		out.net_name = net_uni.or_else(|| {
			(net_name_off > 0)
				.then(|| read_ansi_nul_at(net, net_name_off as usize))
				.flatten()
				.filter(|s| !s.is_empty())
		});

		if net_flags & CNRL_VALID_DEVICE != 0 {
			let dev_uni = if has_net_uni {
				read_u32_le(net, 24)
					.filter(|&o| o > 0)
					.and_then(|o| read_utf16le_nul_at(net, o as usize))
					.filter(|s| !s.is_empty())
			} else {
				None
			};
			out.device_name = dev_uni.or_else(|| {
				(dev_name_off > 0)
					.then(|| read_ansi_nul_at(net, dev_name_off as usize))
					.flatten()
					.filter(|s| !s.is_empty())
			});
		}
	}

	// CommonPathSuffix (prefer Unicode when present).
	let suffix_uni = suffix_uni_off
		.filter(|&o| o > 0)
		.and_then(|o| read_utf16le_nul_at(li, o as usize))
		.filter(|s| !s.is_empty());
	out.common_path_suffix = suffix_uni.or_else(|| {
		(suffix_off > 0)
			.then(|| read_ansi_nul_at(li, suffix_off as usize))
			.flatten()
			.filter(|s| !s.is_empty())
	});

	out
}

/// Walks `ExtraData` blocks starting at `start` until the `TerminalBlock`
/// (`BlockSize < 4`), EOF, or [`MAX_EXTRA_BLOCKS`].
fn parse_extra_data(bytes: &[u8], start: usize) -> ExtraData {
	let mut out = ExtraData::default();
	let mut pos = start;

	for _ in 0..MAX_EXTRA_BLOCKS {
		let Some(block_size_u32) = read_u32_le(bytes, pos) else {
			break;
		};
		if block_size_u32 < 4 {
			break;
		}
		let block_size = block_size_u32 as usize;
		let Some(end) = pos.checked_add(block_size) else {
			break;
		};
		let Some(block) = bytes.get(pos..end) else {
			break;
		};
		pos = end;

		let Some(sig) = read_u32_le(block, 4) else {
			continue;
		};
		match sig {
			SIG_ENV_VAR => {
				if out.env_target.is_none() {
					out.env_target = parse_env_block_target(block);
				}
			},
			SIG_ICON_ENV => {
				if out.icon_env.is_none() {
					out.icon_env = parse_env_block_target(block);
				}
			},
			SIG_TRACKER => {
				if out.machine_id.is_none()
					&& let Some(slice) = block.get(16..32)
				{
					let id = decode_ansi_nul(slice);
					let trimmed = id.trim();
					if !trimmed.is_empty() {
						out.machine_id = Some(trimmed.to_owned());
					}
				}
			},
			_ => {},
		}
	}

	out
}

/// Extracts the target string from an `EnvironmentVariableDataBlock` or
/// `IconEnvironmentDataBlock` (`TargetAnsi` at `8..268`, `TargetUnicode` at
/// `268..788`).
fn parse_env_block_target(block: &[u8]) -> Option<String> {
	if let Some(uni_slice) = block.get(268..788) {
		let uni = decode_utf16le_nul(uni_slice);
		if !uni.is_empty() {
			return Some(uni);
		}
	}
	if let Some(ansi_slice) = block.get(8..268) {
		let ansi = decode_ansi_nul(ansi_slice);
		if !ansi.is_empty() {
			return Some(ansi);
		}
	}
	None
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// Combines a base path and optional `CommonPathSuffix` with a backslash
/// separator when needed.
fn combine_target_path(base: Option<&str>, suffix: Option<&str>) -> Option<String> {
	let base = non_empty(base)?;
	match non_empty(suffix) {
		None => Some(base.to_owned()),
		Some(suf) => {
			if base.ends_with('\\') || suf.starts_with('\\') {
				Some(format!("{base}{suf}"))
			} else {
				Some(format!("{base}\\{suf}"))
			}
		},
	}
}

/// Maps a `ShowCommand` value to its human-readable window state.
const fn format_show_command(cmd: u32) -> &'static str {
	match cmd {
		3 => "Maximized",
		7 => "Minimized",
		_ => "Normal",
	}
}

/// Formats non-zero Windows `FileAttributes` bit flags as a comma-separated
/// list.
fn format_file_attributes(attrs: u32) -> Option<String> {
	const FLAGS: &[(u32, &str)] = &[
		(0x0001, "Read-Only"),
		(0x0002, "Hidden"),
		(0x0004, "System"),
		(0x0010, "Directory"),
		(0x0020, "Archive"),
		(0x0080, "Normal"),
		(0x0100, "Temporary"),
		(0x0200, "Sparse"),
		(0x0400, "Reparse Point"),
		(0x0800, "Compressed"),
		(0x1000, "Offline"),
		(0x2000, "Not Indexed"),
		(0x4000, "Encrypted"),
	];
	let mut names = Vec::new();
	for &(mask, label) in FLAGS {
		if attrs & mask != 0 {
			names.push(label);
		}
	}
	if names.is_empty() {
		None
	} else {
		Some(names.join(", "))
	}
}

/// Formats `VolumeID` drive type, label and serial number (e.g.
/// `"Fixed, System (1A2B-3C4D)"`).
fn format_volume(info: &LinkInfo) -> Option<String> {
	let drive = info.drive_type.and_then(|t| match t {
		2 => Some("Removable"),
		3 => Some("Fixed"),
		4 => Some("Remote"),
		5 => Some("CD-ROM"),
		6 => Some("RAM Disk"),
		_ => None,
	});
	let serial = info
		.volume_serial
		.map(|s| format!("{:04X}-{:04X}", s >> 16, s & 0xffff));
	let label = non_empty(info.volume_label.as_deref());

	if drive.is_none() && label.is_none() && serial.is_none() {
		return None;
	}

	let mut out = String::new();
	if let Some(d) = drive {
		out.push_str(d);
	}
	if let Some(l) = label {
		if !out.is_empty() {
			out.push_str(", ");
		}
		out.push_str(l);
	}
	if let Some(s) = serial {
		if out.is_empty() {
			out.push_str(&s);
		} else {
			out.push_str(" (");
			out.push_str(&s);
			out.push(')');
		}
	}
	Some(out)
}

/// Converts a Windows `FILETIME` (100 ns intervals since
/// `1601-01-01T00:00:00Z`) to an ISO 8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`).
///
/// Returns `None` for zero (unset) or out-of-range values.
fn format_filetime(ticks: u64) -> Option<String> {
	if ticks == 0 {
		return None;
	}
	let secs_since_1601 = i64::try_from(ticks / FILETIME_TICKS_PER_SEC).ok()?;
	let unix_secs = secs_since_1601.checked_sub(FILETIME_UNIX_DIFF_SECS)?;
	let days = unix_secs.div_euclid(86_400);
	let rem = unix_secs.rem_euclid(86_400);
	let (year, month, day) = civil_from_days(days);
	if !(1601..=9999).contains(&year) {
		return None;
	}
	let hour = rem / 3_600;
	let min = (rem % 3_600) / 60;
	let sec = rem % 60;
	Some(format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z"))
}

/// Converts days since `1970-01-01` to proleptic Gregorian `(year, month,
/// day)`.
const fn civil_from_days(z: i64) -> (i64, u32, u32) {
	let z = z + 719_468;
	let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
	let doe = (z - era * 146_097) as u64;
	let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
	let y = yoe as i64 + era * 400;
	let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
	let mp = (5 * doy + 2) / 153;
	let d = doy - (153 * mp + 2) / 5 + 1;
	let m = if mp < 10 { mp + 3 } else { mp - 9 };
	let year = if m <= 2 { y + 1 } else { y };
	(year, m as u32, d as u32)
}

// ---------------------------------------------------------------------------
// Low-level byte & string readers
// ---------------------------------------------------------------------------

/// Appends one [`FactRow`] to `rows`.
fn push_row(rows: &mut Vec<FactRow>, label: &str, value: impl Into<String>) {
	rows.push(FactRow { label: label.to_owned(), value: value.into() });
}

/// Returns `Some(s)` if `s` is non-empty after trimming whitespace.
fn non_empty(s: Option<&str>) -> Option<&str> {
	s.map(str::trim).filter(|t| !t.is_empty())
}

/// Reads a little-endian `u16` at `offset`.
fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
	let end = offset.checked_add(2)?;
	let arr: [u8; 2] = bytes.get(offset..end)?.try_into().ok()?;
	Some(u16::from_le_bytes(arr))
}

/// Reads a little-endian `u32` at `offset`.
fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
	let end = offset.checked_add(4)?;
	let arr: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
	Some(u32::from_le_bytes(arr))
}

/// Reads a little-endian `i32` at `offset`.
fn read_i32_le(bytes: &[u8], offset: usize) -> Option<i32> {
	let end = offset.checked_add(4)?;
	let arr: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
	Some(i32::from_le_bytes(arr))
}

/// Reads a little-endian `u64` at `offset`.
fn read_u64_le(bytes: &[u8], offset: usize) -> Option<u64> {
	let end = offset.checked_add(8)?;
	let arr: [u8; 8] = bytes.get(offset..end)?.try_into().ok()?;
	Some(u64::from_le_bytes(arr))
}

/// Reads a `StringData` length-prefixed string (`CountCharacters: u16` followed
/// by `UTF-16LE` code units when `unicode` is true, else ANSI bytes).
fn read_counted_string(bytes: &[u8], pos: &mut usize, unicode: bool) -> Option<String> {
	let count = usize::from(read_u16_le(bytes, *pos)?);
	let byte_len = if unicode {
		count.checked_mul(2)?
	} else {
		count
	};
	let start = (*pos).checked_add(2)?;
	let end = start.checked_add(byte_len)?;
	let raw = bytes.get(start..end)?;
	*pos = end;

	let capped = &raw[..raw.len().min(MAX_STRING_BYTES)];
	let decoded = if unicode {
		decode_utf16le(capped)
	} else {
		decode_ansi(capped)
	};
	Some(decoded.trim_end_matches('\0').to_owned())
}

/// Reads a NUL-terminated ANSI/Windows-1252 string starting at `offset`.
fn read_ansi_nul_at(bytes: &[u8], offset: usize) -> Option<String> {
	let tail = bytes.get(offset..)?;
	Some(decode_ansi_nul(tail))
}

/// Reads a NUL-terminated `UTF-16LE` string starting at `offset`.
fn read_utf16le_nul_at(bytes: &[u8], offset: usize) -> Option<String> {
	let tail = bytes.get(offset..)?;
	Some(decode_utf16le_nul(tail))
}

/// Decodes a NUL-terminated ANSI/Windows-1252 slice (capped at
/// [`MAX_STRING_BYTES`]).
fn decode_ansi_nul(slice: &[u8]) -> String {
	let capped = &slice[..slice.len().min(MAX_STRING_BYTES)];
	let end = capped.iter().position(|&b| b == 0).unwrap_or(capped.len());
	decode_ansi(&capped[..end])
}

/// Decodes an ANSI/Windows-1252 slice (UTF-8 fast path).
fn decode_ansi(slice: &[u8]) -> String {
	match std::str::from_utf8(slice) {
		Ok(s) => s.to_owned(),
		Err(_) => WINDOWS_1252
			.decode_without_bom_handling(slice)
			.0
			.into_owned(),
	}
}

/// Decodes a NUL-terminated `UTF-16LE` slice (capped at [`MAX_STRING_BYTES`]).
fn decode_utf16le_nul(slice: &[u8]) -> String {
	let capped = &slice[..slice.len().min(MAX_STRING_BYTES)];
	let mut units = Vec::new();
	for &chunk in capped.as_chunks::<2>().0 {
		let u = u16::from_le_bytes(chunk);
		if u == 0 {
			break;
		}
		units.push(u);
	}
	char::decode_utf16(units)
		.map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
		.collect()
}

/// Decodes a complete `UTF-16LE` byte slice.
fn decode_utf16le(slice: &[u8]) -> String {
	let units = slice
		.as_chunks::<2>()
		.0
		.iter()
		.copied()
		.map(u16::from_le_bytes);
	char::decode_utf16(units)
		.map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
		.collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::*;

	fn row<'a>(sheet: &'a FactSheet, label: &str) -> Option<&'a str> {
		sheet
			.rows
			.iter()
			.find(|r| r.label == label)
			.map(|r| r.value.as_str())
	}

	fn push_utf16_counted(buf: &mut Vec<u8>, s: &str) {
		let units: Vec<u16> = s.encode_utf16().collect();
		buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
		for u in units {
			buf.extend_from_slice(&u.to_le_bytes());
		}
	}

	fn push_ansi_counted(buf: &mut Vec<u8>, s: &[u8]) {
		buf.extend_from_slice(&(s.len() as u16).to_le_bytes());
		buf.extend_from_slice(s);
	}

	/// Builds a 76-byte `ShellLinkHeader`.
	struct HeaderBuilder {
		flags:      u32,
		attrs:      u32,
		created:    u64,
		accessed:   u64,
		written:    u64,
		file_size:  u32,
		icon_index: i32,
		show_cmd:   u32,
	}

	impl HeaderBuilder {
		fn build(&self) -> Vec<u8> {
			let mut h = Vec::with_capacity(HEADER_SIZE);
			h.extend_from_slice(&LNK_MAGIC);
			h.extend_from_slice(&self.flags.to_le_bytes());
			h.extend_from_slice(&self.attrs.to_le_bytes());
			h.extend_from_slice(&self.created.to_le_bytes());
			h.extend_from_slice(&self.accessed.to_le_bytes());
			h.extend_from_slice(&self.written.to_le_bytes());
			h.extend_from_slice(&self.file_size.to_le_bytes());
			h.extend_from_slice(&self.icon_index.to_le_bytes());
			h.extend_from_slice(&self.show_cmd.to_le_bytes());
			h.extend_from_slice(&[0u8; 12]); // HotKey + Reserved1..3
			assert_eq!(h.len(), HEADER_SIZE);
			h
		}
	}

	/// Builds an ANSI + Unicode `LinkInfo` block with local volume, base path
	/// and suffix.
	fn build_local_link_info(
		drive_type: u32,
		serial: u32,
		vol_label: &str,
		local_base: &str,
		suffix: &str,
	) -> Vec<u8> {
		let mut vol = Vec::new();
		let vol_size = 16 + vol_label.len() + 1;
		vol.extend_from_slice(&(vol_size as u32).to_le_bytes());
		vol.extend_from_slice(&drive_type.to_le_bytes());
		vol.extend_from_slice(&serial.to_le_bytes());
		vol.extend_from_slice(&16u32.to_le_bytes()); // VolumeLabelOffset
		vol.extend_from_slice(vol_label.as_bytes());
		vol.push(0);

		let header_size = 0x24u32;
		let vol_off = header_size;
		let local_off = vol_off + vol.len() as u32;
		let suffix_off = local_off + local_base.len() as u32 + 1;
		let local_uni_off = suffix_off + suffix.len() as u32 + 1;
		let local_uni: Vec<u16> = local_base
			.encode_utf16()
			.chain(std::iter::once(0))
			.collect();
		let suffix_uni_off = local_uni_off + (local_uni.len() * 2) as u32;
		let suffix_uni: Vec<u16> = suffix.encode_utf16().chain(std::iter::once(0)).collect();
		let total_size = suffix_uni_off + (suffix_uni.len() * 2) as u32;

		let mut li = Vec::with_capacity(total_size as usize);
		li.extend_from_slice(&total_size.to_le_bytes());
		li.extend_from_slice(&header_size.to_le_bytes());
		li.extend_from_slice(&LINK_INFO_LOCAL.to_le_bytes());
		li.extend_from_slice(&vol_off.to_le_bytes());
		li.extend_from_slice(&local_off.to_le_bytes());
		li.extend_from_slice(&0u32.to_le_bytes()); // CNRL offset
		li.extend_from_slice(&suffix_off.to_le_bytes());
		li.extend_from_slice(&local_uni_off.to_le_bytes());
		li.extend_from_slice(&suffix_uni_off.to_le_bytes());
		li.extend_from_slice(&vol);
		li.extend_from_slice(local_base.as_bytes());
		li.push(0);
		li.extend_from_slice(suffix.as_bytes());
		li.push(0);
		for u in local_uni {
			li.extend_from_slice(&u.to_le_bytes());
		}
		for u in suffix_uni {
			li.extend_from_slice(&u.to_le_bytes());
		}
		assert_eq!(li.len(), total_size as usize);
		li
	}

	fn build_env_block(sig: u32, ansi: &str, unicode: &str) -> Vec<u8> {
		let mut b = vec![0u8; 788];
		b[0..4].copy_from_slice(&788u32.to_le_bytes());
		b[4..8].copy_from_slice(&sig.to_le_bytes());
		let ansi_bytes = ansi.as_bytes();
		let n = ansi_bytes.len().min(259);
		b[8..8 + n].copy_from_slice(&ansi_bytes[..n]);
		for (i, u) in unicode.encode_utf16().take(259).enumerate() {
			let off = 268 + i * 2;
			b[off..off + 2].copy_from_slice(&u.to_le_bytes());
		}
		b
	}

	fn build_tracker_block(machine_id: &str) -> Vec<u8> {
		let mut b = vec![0u8; 96];
		b[0..4].copy_from_slice(&96u32.to_le_bytes());
		b[4..8].copy_from_slice(&SIG_TRACKER.to_le_bytes());
		b[8..12].copy_from_slice(&0x58u32.to_le_bytes());
		b[12..16].copy_from_slice(&0u32.to_le_bytes());
		let id_bytes = machine_id.as_bytes();
		let n = id_bytes.len().min(15);
		b[16..16 + n].copy_from_slice(&id_bytes[..n]);
		b
	}

	#[test]
	fn filetime_converts_epoch_and_modern_utc_dates() {
		assert_eq!(format_filetime(0), None);
		// 1970-01-01T00:00:00Z
		assert_eq!(
			format_filetime(116_444_736_000_000_000),
			Some(String::from("1970-01-01T00:00:00Z")),
		);
		// 2024-01-01T00:00:00Z (Unix 1_704_067_200)
		assert_eq!(
			format_filetime(133_485_408_000_000_000),
			Some(String::from("2024-01-01T00:00:00Z")),
		);
		// 1601-01-01T00:00:01Z (1 second after FILETIME epoch)
		assert_eq!(format_filetime(10_000_000), Some(String::from("1601-01-01T00:00:01Z")));
	}

	#[test]
	fn parses_unicode_string_data_link_info_and_extra_blocks() {
		let flags = FLAG_HAS_LINK_TARGET_ID_LIST
			| FLAG_HAS_LINK_INFO
			| FLAG_HAS_NAME
			| FLAG_HAS_RELATIVE_PATH
			| FLAG_HAS_WORKING_DIR
			| FLAG_HAS_ARGUMENTS
			| FLAG_HAS_ICON_LOCATION
			| FLAG_IS_UNICODE
			| FLAG_RUN_AS_USER;

		let mut data = HeaderBuilder {
			flags,
			attrs: 0x0021,                     // Read-Only | Archive
			created: 133_485_408_000_000_000,  // 2024-01-01T00:00:00Z
			accessed: 133_485_444_000_000_000, // 2024-01-01T01:00:00Z
			written: 133_485_480_000_000_000,  // 2024-01-01T02:00:00Z
			file_size: 4096,
			icon_index: 2,
			show_cmd: 3, // Maximized
		}
		.build();

		// LinkTargetIDList: 4-byte dummy IDList (2-byte item + 2-byte terminal
		// 0x0000)
		data.extend_from_slice(&4u16.to_le_bytes());
		data.extend_from_slice(&[0x02, 0x00, 0x00, 0x00]);

		// LinkInfo
		data.extend_from_slice(&build_local_link_info(
			3,
			0x1a2b_3c4d,
			"Windows",
			"C:\\Program Files\\Aiden",
			"aiden.exe",
		));

		// StringData (UTF-16LE)
		push_utf16_counted(&mut data, "Launch Aiden Terminal");
		push_utf16_counted(&mut data, "..\\Aiden\\aiden.exe");
		push_utf16_counted(&mut data, "C:\\Users\\dev");
		push_utf16_counted(&mut data, "--profile work");
		push_utf16_counted(&mut data, "C:\\Program Files\\Aiden\\aiden.exe");

		// ExtraData blocks
		data.extend_from_slice(&build_env_block(
			SIG_ENV_VAR,
			"%ProgramFiles%\\Aiden\\aiden.exe",
			"%ProgramFiles%\\Aiden\\aiden.exe",
		));
		data.extend_from_slice(&build_tracker_block("workstation-01"));
		data.extend_from_slice(&build_env_block(
			SIG_ICON_ENV,
			"%ProgramFiles%\\Aiden\\icons.dll",
			"%ProgramFiles%\\Aiden\\icons.dll",
		));
		// TerminalBlock
		data.extend_from_slice(&0u32.to_le_bytes());

		assert!(sniff_magic(&data));
		let sheet = extract(Path::new("Aiden.lnk"), &data).expect("valid lnk parses");
		assert_eq!(sheet.kind.as_deref(), Some("Windows Shortcut"));
		assert_eq!(row(&sheet, "Target"), Some("C:\\Program Files\\Aiden\\aiden.exe"));
		assert_eq!(row(&sheet, "Environment Target"), Some("%ProgramFiles%\\Aiden\\aiden.exe"));
		assert_eq!(row(&sheet, "Relative Path"), Some("..\\Aiden\\aiden.exe"));
		assert_eq!(row(&sheet, "Working Directory"), Some("C:\\Users\\dev"));
		assert_eq!(row(&sheet, "Arguments"), Some("--profile work"));
		assert_eq!(row(&sheet, "Description"), Some("Launch Aiden Terminal"));
		assert_eq!(row(&sheet, "Icon"), Some("C:\\Program Files\\Aiden\\aiden.exe, 2"));
		assert_eq!(row(&sheet, "Icon (Environment)"), Some("%ProgramFiles%\\Aiden\\icons.dll"));
		assert_eq!(row(&sheet, "Window"), Some("Maximized"));
		assert_eq!(row(&sheet, "Target Size"), Some("4.1 KB"));
		assert_eq!(row(&sheet, "Attributes"), Some("Read-Only, Archive"));
		assert_eq!(row(&sheet, "Volume"), Some("Fixed, Windows (1A2B-3C4D)"));
		assert_eq!(row(&sheet, "Machine ID"), Some("workstation-01"));
		assert_eq!(row(&sheet, "Elevation"), Some("Run as administrator"));
		assert_eq!(row(&sheet, "Created"), Some("2024-01-01T00:00:00Z"));
		assert_eq!(row(&sheet, "Modified"), Some("2024-01-01T02:00:00Z"));
		assert_eq!(row(&sheet, "Accessed"), Some("2024-01-01T01:00:00Z"));
	}

	#[test]
	fn parses_ansi_string_data_and_network_share() {
		let flags = FLAG_HAS_LINK_INFO | FLAG_HAS_ARGUMENTS; // IsUnicode = false
		let mut data = HeaderBuilder {
			flags,
			attrs: 0x0010, // Directory
			created: 0,
			accessed: 0,
			written: 0,
			file_size: 0,
			icon_index: 0,
			show_cmd: 7, // Minimized
		}
		.build();

		// Build CommonNetworkRelativeLink + LinkInfo
		let net_name = b"\\\\fileserver\\shared\0";
		let dev_name = b"Z:\0";
		let cnrl_size = 20 + net_name.len() + dev_name.len();
		let mut cnrl = Vec::new();
		cnrl.extend_from_slice(&(cnrl_size as u32).to_le_bytes());
		cnrl.extend_from_slice(&CNRL_VALID_DEVICE.to_le_bytes());
		cnrl.extend_from_slice(&20u32.to_le_bytes()); // NetNameOffset
		cnrl.extend_from_slice(&((20 + net_name.len()) as u32).to_le_bytes()); // DeviceNameOffset
		cnrl.extend_from_slice(&0u32.to_le_bytes()); // NetworkProviderType
		cnrl.extend_from_slice(net_name);
		cnrl.extend_from_slice(dev_name);

		let suffix = b"reports\\q4\0";
		let li_size = 28 + cnrl.len() + suffix.len();
		data.extend_from_slice(&(li_size as u32).to_le_bytes());
		data.extend_from_slice(&28u32.to_le_bytes());
		data.extend_from_slice(&LINK_INFO_NETWORK.to_le_bytes());
		data.extend_from_slice(&0u32.to_le_bytes());
		data.extend_from_slice(&0u32.to_le_bytes());
		data.extend_from_slice(&28u32.to_le_bytes());
		data.extend_from_slice(&((28 + cnrl.len()) as u32).to_le_bytes());
		data.extend_from_slice(&cnrl);
		data.extend_from_slice(suffix);

		// ANSI arguments string
		push_ansi_counted(&mut data, b"/open /readonly");

		let sheet = extract(Path::new("Share.lnk"), &data).expect("network lnk parses");
		assert_eq!(row(&sheet, "Target"), Some("\\\\fileserver\\shared\\reports\\q4"));
		assert_eq!(row(&sheet, "Network Share"), Some("\\\\fileserver\\shared (Z:)"));
		assert_eq!(row(&sheet, "Arguments"), Some("/open /readonly"));
		assert_eq!(row(&sheet, "Window"), Some("Minimized"));
		assert_eq!(row(&sheet, "Attributes"), Some("Directory"));
		assert_eq!(row(&sheet, "Created"), None);
	}

	#[test]
	fn handles_truncated_corrupt_and_non_lnk_inputs() {
		assert!(!sniff_magic(b""));
		assert!(!sniff_magic(b"not a shortcut file at all"));
		assert_eq!(extract(Path::new("x.lnk"), b""), None);
		assert_eq!(extract(Path::new("x.lnk"), &LNK_MAGIC), None); // < 76 bytes

		// Valid header claiming LinkTargetIDList + LinkInfo + StringData, but
		// truncated right after header.
		let truncated = HeaderBuilder {
			flags:      FLAG_HAS_LINK_TARGET_ID_LIST
				| FLAG_HAS_LINK_INFO
				| FLAG_HAS_NAME
				| FLAG_IS_UNICODE,
			attrs:      0,
			created:    0,
			accessed:   0,
			written:    0,
			file_size:  0,
			icon_index: 0,
			show_cmd:   1,
		}
		.build();
		let sheet = extract(Path::new("trunc.lnk"), &truncated)
			.expect("header-only truncated lnk degrades gracefully");
		assert_eq!(sheet.kind.as_deref(), Some("Windows Shortcut"));
		assert_eq!(row(&sheet, "Window"), Some("Normal"));

		// Corrupt oversized ExtraData block size does not panic or loop.
		let mut bad_extra = HeaderBuilder {
			flags:      0,
			attrs:      0,
			created:    0,
			accessed:   0,
			written:    0,
			file_size:  0,
			icon_index: 0,
			show_cmd:   1,
		}
		.build();
		bad_extra.extend_from_slice(&u32::MAX.to_le_bytes());
		bad_extra.extend_from_slice(&SIG_ENV_VAR.to_le_bytes());
		let sheet = extract(Path::new("corrupt.lnk"), &bad_extra).expect("oversized extra safe");
		assert_eq!(row(&sheet, "Target"), None);
	}
}
