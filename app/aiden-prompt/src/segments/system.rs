//! Host and system segments: p10k's `battery`, `ram`, `swap`, `disk_usage`,
//! `load`, `wifi`, `ip`, `vpn_ip`, `public_ip` and `proxy`, ported from the zsh
//! emulation (`lib/term/shell/zsh/native-prompt-segments`) with its
//! states, default colors, icons and content. Facts come from syscalls and
//! files where the system has them (`/proc`, `/sys`, `getifaddrs`, `statvfs`,
//! `sysctl`, the Mach host statistics, Win32), else from a cheap program on the
//! segment's own cadence; a segment with no source on this system is hidden.
//! Parsers of one system's sources are compiled for that system (and the
//! tests).
#![allow(
	unsafe_code,
	reason = "FFI to the system calls these facts come from; every block states its invariants"
)]

use std::{
	net::Ipv4Addr,
	time::{Duration, Instant},
};

use parking_lot::Mutex;
use aiden_term::prompt_bar::model::Generic;

use crate::{Cx, Family, Out, Segment, Watch};

/// p10k's dark-scheme `_p9k_color1` (the color segments put on a light
/// background).
const COLOR1: &str = "0";
/// p10k's dark-scheme `_p9k_color2`.
const COLOR2: &str = "7";

/// The system family's segments, in the order the designer lists them.
pub fn all() -> Vec<&'static dyn Segment> {
	vec![&Battery, &Ram, &Swap, &DiskUsage, &Load, &Wifi, &Ip, &VpnIp, &PUBLIC_IP, &Proxy]
}

/// One generic segment.
fn generic(state: &str, bg: &str, fg: &str, icon: &str, content: String, tone: &str) -> Generic {
	Generic {
		state: state.to_owned(),
		bg: bg.to_owned(),
		fg: fg.to_owned(),
		icon: icon.to_owned(),
		content,
		tone: tone.to_owned(),
	}
}

/// A single segment, or hidden.
fn out(segment: Option<Generic>) -> Out {
	segment.map_or(Out::Hidden, |g| Out::Segments(vec![g]))
}

/// The value after `key:` on the first line of `text` that starts with it
/// (`/proc/meminfo` style).
#[cfg(any(target_os = "linux", test))]
fn field<'t>(text: &'t str, key: &str) -> Option<&'t str> {
	text
		.lines()
		.find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))
}

/// The digits `s` starts with, as a number.
#[cfg(any(target_os = "linux", test))]
fn leading_number(s: &str) -> Option<u64> {
	let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
	s[..end].parse().ok()
}

/// A byte count as p10k writes it: `512B`, `1.76K`, `12.5M`, `512G` (zsh's
/// `_npp_system_bytes`).
fn human_bytes(bytes: f64) -> String {
	let mut n = bytes;
	let mut suffix = 'B';
	for s in ['B', 'K', 'M', 'G', 'T', 'P', 'E', 'Z', 'Y'] {
		suffix = s;
		if n < 1024.0 {
			break;
		}
		n /= 1024.0;
	}
	// A trailing `.` keeps the zeros of a whole number (`100.` → `100`, `10.0` →
	// `10`, `1.50` → `1.5`).
	let text = if n >= 100.0 {
		format!("{n:.0}.")
	} else if n >= 10.0 {
		format!("{n:.1}")
	} else {
		format!("{n:.2}")
	};
	let text = text.trim_end_matches('0');
	let text = text.strip_suffix('.').unwrap_or(text);
	format!("{text}{suffix}")
}

/// Any integer FFI field as `u64` (their widths differ between targets).
#[cfg(all(unix, not(target_os = "macos")))]
fn to_u64(n: impl Into<u64>) -> u64 {
	n.into()
}

// ---------------------------------------------------------------------------------------------------------------
// battery
// ---------------------------------------------------------------------------------------------------------------

/// Below this charge (percent) a discharging battery is `LOW` (p10k's
/// `BATTERY_LOW_THRESHOLD`).
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
const BATTERY_LOW: u32 = 10;

/// The battery's p10k state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
	not(any(target_os = "macos", target_os = "linux", windows, test)),
	expect(dead_code, reason = "no battery source here: only the sample's state is built")
)]
enum Charge {
	/// Full, or on power at 100 %.
	Charged,
	/// On power, filling.
	Charging,
	/// Discharging below [`BATTERY_LOW`].
	Low,
	/// Discharging.
	Disconnected,
}

/// What the battery segment draws.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BatteryInfo {
	/// Its state.
	charge: Charge,
	/// Charge, 0–100.
	pct:    u32,
	/// Time left (`3:45`), `...` while the system estimates it, or empty.
	remain: String,
}

impl BatteryInfo {
	/// The segment: `85% (3:45)` in the state's color.
	fn segment(&self) -> Generic {
		let (state, fg, tone) = match self.charge {
			Charge::Charged => ("CHARGED", "green", "success"),
			Charge::Charging => ("CHARGING", "yellow", "info"),
			Charge::Low => ("LOW", "red", "error"),
			Charge::Disconnected => ("DISCONNECTED", COLOR2, ""),
		};
		let content = if self.remain.is_empty() {
			format!("{}%", self.pct)
		} else {
			format!("{}% ({})", self.pct, self.remain)
		};
		generic(state, COLOR1, fg, "BATTERY_ICON", content, tone)
	}
}

/// The battery from `pmset -g batt` (macOS): its second line names the internal
/// battery, its charge, state and time left (zsh's `_npp_system_bat_pmset`).
#[cfg(any(target_os = "macos", test))]
fn parse_pmset(text: &str, low: u32) -> Option<BatteryInfo> {
	let raw = text.lines().nth(1)?;
	if !raw.contains("InternalBattery") {
		return None;
	}
	let parts: Vec<&str> = raw.split("; ").collect();
	let mut remain = parts
		.get(2)
		.and_then(|p| p.split(' ').find(|w| !w.is_empty()))
		.unwrap_or("")
		.to_owned();
	if remain.contains("no") {
		"...".clone_into(&mut remain);
	}
	// The first run of digits followed by `%`.
	let pct = raw
		.match_indices('%')
		.find_map(|(i, _)| {
			let digits = raw[..i].len()
				- raw[..i]
					.trim_end_matches(|c: char| c.is_ascii_digit())
					.len();
			(digits > 0)
				.then(|| raw[i - digits..i].parse::<u32>().ok())
				.flatten()
		})
		.unwrap_or(0);
	let charge = match parts.get(1).copied().unwrap_or("") {
		"charging" | "finishing charge" | "AC attached" if pct == 100 => Charge::Charged,
		"charging" | "finishing charge" | "AC attached" => Charge::Charging,
		"discharging" if pct < low => Charge::Low,
		"discharging" => Charge::Disconnected,
		_ => Charge::Charged,
	};
	if charge == Charge::Charged {
		remain.clear();
	}
	Some(BatteryInfo { charge, pct, remain })
}

/// The files of one `/sys/class/power_supply` battery, as read (the first
/// existing of each group, in the order zsh's sorted globs found them).
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Debug, Default)]
struct SysfsBattery {
	/// `status`: `Charging`, `Discharging`, `Full`, `Not charging`, `Unknown`.
	status:   Option<String>,
	/// `charge_counter`, `charge_full` or `energy_full`.
	full:     Option<String>,
	/// `current_now` or `power_now`.
	power:    Option<String>,
	/// `capacity` (percent).
	capacity: Option<String>,
	/// `charge_now` or `energy_now` (used without `capacity`).
	now:      Option<String>,
}

#[cfg(target_os = "linux")]
impl SysfsBattery {
	/// Reads the battery at `dir`.
	fn read(dir: &std::path::Path) -> Self {
		let first = |names: &[&str]| {
			names
				.iter()
				.map(|n| dir.join(n))
				.find(|p| p.exists())
				.and_then(|p| std::fs::read_to_string(p).ok())
		};
		Self {
			status:   first(&["status"]),
			full:     first(&["charge_counter", "charge_full", "energy_full"]),
			power:    first(&["current_now", "power_now"]),
			capacity: first(&["capacity"]),
			now:      first(&["charge_now", "energy_now"]),
		}
	}
}

/// The battery from sysfs readings (zsh's `_npp_system_bat_sysfs`): charges
/// summed over every battery.
#[cfg(any(target_os = "linux", test))]
fn parse_sysfs(batteries: &[SysfsBattery], low: u32) -> Option<BatteryInfo> {
	fn value(v: Option<&str>) -> Option<&str> {
		v.map(|s| s.trim_end_matches('\n'))
			.filter(|s| !s.is_empty())
	}
	let number = |v: &str| v.trim().parse::<i64>().ok();
	let (mut energy_now, mut energy_full, mut power_now) = (0_i64, 0_i64, 0_i64);
	let (mut is_full, mut is_calculating, mut is_charging) = (true, false, false);
	for bat in batteries {
		let Some(status) = value(bat.status.as_deref()) else {
			continue;
		};
		if status == "Unknown" {
			continue;
		}
		let full = value(bat.full.as_deref()).and_then(number).unwrap_or(0);
		energy_full += full;
		let pow = value(bat.power.as_deref())
			.filter(|v| v.len() < 9)
			.and_then(number)
			.unwrap_or(0);
		power_now += pow;
		if let Some(capacity) = value(bat.capacity.as_deref()) {
			let capacity = number(capacity).unwrap_or(0) as f64;
			energy_now += (capacity * full as f64 / 100.0 + 0.5) as i64;
		} else if let Some(now) = value(bat.now.as_deref()).and_then(number) {
			energy_now += now;
		}
		is_full &= status == "Full";
		is_charging |= status == "Charging";
		is_calculating |= matches!(status, "Charging" | "Discharging") && pow == 0;
	}
	if energy_full == 0 {
		return None;
	}
	let pct = ((100.0 * energy_now as f64 / energy_full as f64 + 0.5) as i64).clamp(0, 100) as u32;
	let mut remain = String::new();
	let charge = if is_full || (pct == 100 && is_charging) {
		Charge::Charged
	} else {
		let charge = if is_charging {
			Charge::Charging
		} else if pct < low {
			Charge::Low
		} else {
			Charge::Disconnected
		};
		if power_now > 0 {
			let left = if is_charging {
				energy_full - energy_now
			} else {
				energy_now
			};
			let minutes = 60 * left / power_now;
			if minutes > 0 {
				remain = format!("{}:{:02}", minutes / 60, minutes % 60);
			}
		} else if is_calculating {
			"...".clone_into(&mut remain);
		}
		charge
	};
	Some(BatteryInfo { charge, pct, remain })
}

/// The battery from `GetSystemPowerStatus` (Windows): AC line status, battery
/// flags, percent and seconds left.
#[cfg(any(windows, test))]
fn parse_power_status(
	ac_line: u8,
	flags: u8,
	pct: u8,
	seconds: u32,
	low: u32,
) -> Option<BatteryInfo> {
	// 128: no system battery, 255: unknown status.
	if flags == 128 || flags == 255 || pct > 100 {
		return None;
	}
	let pct = u32::from(pct);
	let on_power = ac_line == 1;
	let charge = match (on_power, pct) {
		(true, 100) => Charge::Charged,
		(true, _) => Charge::Charging,
		(false, p) if p < low => Charge::Low,
		(false, _) => Charge::Disconnected,
	};
	let remain = if !on_power && seconds != u32::MAX {
		let minutes = seconds / 60;
		if minutes > 0 {
			format!("{}:{:02}", minutes / 60, minutes % 60)
		} else {
			String::new()
		}
	} else {
		String::new()
	};
	Some(BatteryInfo { charge, pct, remain })
}

/// The battery's level and time left, colored and iconed by its state.
struct Battery;

impl Battery {
	/// This system's battery, if it has one.
	#[cfg(target_os = "macos")]
	fn info(cx: &Cx<'_>) -> Option<BatteryInfo> {
		parse_pmset(&cx.run_fresh("pmset", &["-g", "batt"], Duration::from_secs(2))?, BATTERY_LOW)
	}

	/// This system's battery, if it has one.
	#[cfg(target_os = "linux")]
	fn info(_cx: &Cx<'_>) -> Option<BatteryInfo> {
		let mut dirs: Vec<_> = std::fs::read_dir("/sys/class/power_supply")
			.ok()?
			.filter_map(|e| e.ok())
			.filter(|e| {
				let name = e.file_name();
				let name = name.to_string_lossy();
				name.starts_with("CMB") || name.starts_with("BAT") || name.ends_with("battery")
			})
			.map(|e| e.path())
			.collect();
		dirs.sort();
		let batteries: Vec<_> = dirs.iter().map(|d| SysfsBattery::read(d)).collect();
		parse_sysfs(&batteries, BATTERY_LOW)
	}

	/// This system's battery, if it has one.
	#[cfg(windows)]
	fn info(_cx: &Cx<'_>) -> Option<BatteryInfo> {
		use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
		// SAFETY: SYSTEM_POWER_STATUS is plain old data; all zeros is a valid
		// value.
		let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
		// SAFETY: `status` is a valid, writable SYSTEM_POWER_STATUS.
		if unsafe { GetSystemPowerStatus(&raw mut status) } == 0 {
			return None;
		}
		parse_power_status(
			status.ACLineStatus,
			status.BatteryFlag,
			status.BatteryLifePercent,
			status.BatteryLifeTime,
			BATTERY_LOW,
		)
	}

	/// No battery source on this system.
	#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
	const fn info(_cx: &Cx<'_>) -> Option<BatteryInfo> {
		None
	}
}

impl Segment for Battery {
	fn name(&self) -> &'static str {
		"battery"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.battery")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.battery_charge_and_time_left_colored_by_charging_state_hidde")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(Duration::from_secs(30)), ..Watch::default() }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		out(Self::info(cx).map(|b| b.segment()))
	}

	fn sample(&self) -> Out {
		let info =
			BatteryInfo { charge: Charge::Disconnected, pct: 73, remain: "2:41".to_owned() };
		out(Some(info.segment()))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// ram, swap
// ---------------------------------------------------------------------------------------------------------------

/// Free memory in bytes from `/proc/meminfo`: `MemAvailable`, else `MemFree`
/// (the last of them, as zsh matched).
#[cfg(any(target_os = "linux", test))]
fn meminfo_ram_free(meminfo: &str) -> Option<u64> {
	meminfo
		.lines()
		.filter_map(|line| {
			let (key, value) = line.split_once(':')?;
			matches!(key, "MemAvailable" | "MemFree")
				.then(|| leading_number(value.trim_start()))
				.flatten()
		})
		.next_back()
		.map(|kib| kib * 1024)
}

/// Used swap in bytes from `/proc/meminfo` (`SwapTotal - SwapFree`, never
/// negative).
#[cfg(any(target_os = "linux", test))]
fn meminfo_swap_used(meminfo: &str) -> Option<u64> {
	let kib = |key| {
		let value = field(meminfo, key)?;
		// At least one blank before the number, as zsh's pattern wanted.
		let trimmed = value.trim_start();
		(trimmed.len() < value.len())
			.then(|| leading_number(trimmed))
			.flatten()
	};
	Some(kib("SwapTotal")?.saturating_sub(kib("SwapFree")?) * 1024)
}

/// The system's page size in bytes.
#[cfg(target_os = "macos")]
fn page_size() -> u64 {
	// SAFETY: sysconf has no preconditions.
	let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
	u64::try_from(size).ok().filter(|&s| s > 0).unwrap_or(4096)
}

/// Free memory in bytes: free plus inactive pages (what `vm_stat` calls `Pages
/// free` and `Pages inactive`).
#[cfg(target_os = "macos")]
fn ram_free() -> Option<u64> {
	use std::sync::LazyLock;
	/// The host port, taken once (each call adds a send right).
	#[allow(
		deprecated,
		reason = "libc's Mach bindings are deprecated in favor of the mach2 crate, not removed"
	)]
	static HOST: LazyLock<libc::mach_port_t> = LazyLock::new(|| {
		// SAFETY: mach_host_self has no preconditions; the send right is kept for
		// the process's lifetime.
		unsafe { libc::mach_host_self() }
	});
	let host = *HOST;
	// SAFETY: vm_statistics64 is plain old data; all zeros is a valid value.
	let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
	let mut count = libc::HOST_VM_INFO64_COUNT;
	// SAFETY: `stats` holds `count` integers, which host_statistics64 fills (and
	// lowers `count` to what it wrote).
	let kr = unsafe {
		libc::host_statistics64(host, libc::HOST_VM_INFO64, (&raw mut stats).cast(), &raw mut count)
	};
	if kr != libc::KERN_SUCCESS {
		return None;
	}
	let (free, speculative, inactive) =
		(stats.free_count, stats.speculative_count, stats.inactive_count);
	Some((u64::from(free.saturating_sub(speculative)) + u64::from(inactive)) * page_size())
}

/// Free memory in bytes from `/proc/meminfo`.
#[cfg(target_os = "linux")]
fn ram_free() -> Option<u64> {
	meminfo_ram_free(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// Available physical memory in bytes.
#[cfg(windows)]
fn ram_free() -> Option<u64> {
	use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
	// SAFETY: MEMORYSTATUSEX is plain old data; all zeros is a valid value.
	let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
	status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
	// SAFETY: `status` is a valid MEMORYSTATUSEX with its length set.
	if unsafe { GlobalMemoryStatusEx(&raw mut status) } == 0 {
		return None;
	}
	Some(status.ullAvailPhys)
}

/// No memory source on this system.
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
const fn ram_free() -> Option<u64> {
	None
}

/// Used swap in bytes from `vm.swapusage`.
#[cfg(target_os = "macos")]
fn swap_used() -> Option<u64> {
	// SAFETY: xsw_usage is plain old data; all zeros is a valid value.
	let mut usage: libc::xsw_usage = unsafe { std::mem::zeroed() };
	let mut len = size_of::<libc::xsw_usage>();
	// SAFETY: the name is NUL-terminated and `usage` has room for `len` bytes.
	let rc = unsafe {
		libc::sysctlbyname(
			c"vm.swapusage".as_ptr(),
			(&raw mut usage).cast(),
			&raw mut len,
			std::ptr::null_mut(),
			0,
		)
	};
	(rc == 0).then_some(usage.xsu_used)
}

/// Used swap in bytes from `/proc/meminfo`.
#[cfg(target_os = "linux")]
fn swap_used() -> Option<u64> {
	meminfo_swap_used(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// No swap source on this system.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const fn swap_used() -> Option<u64> {
	None
}

/// Free memory.
struct Ram;

impl Segment for Ram {
	fn name(&self) -> &'static str {
		"ram"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.free_memory")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.memory_available_to_programs_free_plus_reclaimable")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(Duration::from_secs(5)), ..Watch::default() }
	}

	fn compute(&self, _cx: &Cx<'_>) -> Out {
		out(ram_free().map(|b| ram_segment(human_bytes(b as f64))))
	}

	fn sample(&self) -> Out {
		out(Some(ram_segment("5.2G".to_owned())))
	}
}

/// The ram segment.
fn ram_segment(free: String) -> Generic {
	generic("", "yellow", COLOR1, "RAM_ICON", free, "")
}

/// Used swap.
struct Swap;

impl Segment for Swap {
	fn name(&self) -> &'static str {
		"swap"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.used_swap")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.swap_space_in_use_hidden_where_the_system_reports_none")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(Duration::from_secs(5)), ..Watch::default() }
	}

	fn compute(&self, _cx: &Cx<'_>) -> Out {
		out(swap_used().map(|b| swap_segment(human_bytes(b as f64))))
	}

	fn sample(&self) -> Out {
		out(Some(swap_segment("512M".to_owned())))
	}
}

/// The swap segment.
fn swap_segment(used: String) -> Generic {
	generic("", "yellow", COLOR1, "SWAP_ICON", used, "")
}

// ---------------------------------------------------------------------------------------------------------------
// disk_usage
// ---------------------------------------------------------------------------------------------------------------

/// At this fill (percent) the disk is `WARNING` (p10k's
/// `DISK_USAGE_WARNING_LEVEL`).
const DISK_WARNING: u32 = 90;
/// At this fill (percent) the disk is `CRITICAL` (p10k's
/// `DISK_USAGE_CRITICAL_LEVEL`).
const DISK_CRITICAL: u32 = 95;

/// How full a filesystem is as `df -P` prints it: space in use over the space
/// in use plus what is available to users, rounded up. None for a filesystem
/// without space (GNU df's `-`).
#[cfg(any(unix, windows, test))]
fn disk_pct(used: u64, avail: u64) -> Option<u32> {
	let total = used.checked_add(avail).filter(|&t| t > 0)?;
	Some((u128::from(used) * 100).div_ceil(u128::from(total)) as u32)
}

/// The `disk_usage` segment for a fill level.
fn disk_segment(pct: u32) -> Generic {
	let content = format!("{pct}%");
	if pct >= DISK_CRITICAL {
		generic("CRITICAL", "red", "white", "DISK_ICON", content, "error")
	} else if pct >= DISK_WARNING {
		generic("WARNING", "yellow", COLOR1, "DISK_ICON", content, "warning")
	} else {
		generic("NORMAL", COLOR1, "yellow", "DISK_ICON", content, "")
	}
}

/// How full the filesystem holding `dir` is.
#[cfg(target_os = "macos")]
fn disk_usage(dir: &std::path::Path) -> Option<u32> {
	use std::os::unix::ffi::OsStrExt;
	let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
	// SAFETY: statfs is plain old data; all zeros is a valid value.
	let mut st: libc::statfs = unsafe { std::mem::zeroed() };
	// SAFETY: `path` is NUL-terminated and `st` is writable.
	if unsafe { libc::statfs(path.as_ptr(), &raw mut st) } != 0 {
		return None;
	}
	let block = u64::from(st.f_bsize);
	// APFS volumes share their container's free blocks: like df, count the
	// volume's own space in use, not every volume's.
	let used = volume_space_used(&st.f_mntonname)
		.unwrap_or_else(|| st.f_blocks.saturating_sub(st.f_bfree).saturating_mul(block));
	disk_pct(used, st.f_bavail.saturating_mul(block))
}

/// The bytes a volume uses (`ATTR_VOL_SPACEUSED`), from its mount point.
#[cfg(target_os = "macos")]
fn volume_space_used(mount: &[libc::c_char]) -> Option<u64> {
	/// The attribute buffer: its length, then the attribute (4-byte packing).
	#[repr(C, packed(4))]
	struct Buf {
		/// Bytes returned.
		length: u32,
		/// `ATTR_VOL_SPACEUSED`.
		used:   libc::off_t,
	}
	if !mount.contains(&0) {
		return None;
	}
	let mut list = libc::attrlist {
		bitmapcount: libc::ATTR_BIT_MAP_COUNT,
		reserved:    0,
		commonattr:  0,
		volattr:     libc::ATTR_VOL_INFO | libc::ATTR_VOL_SPACEUSED,
		dirattr:     0,
		fileattr:    0,
		forkattr:    0,
	};
	let mut buf = Buf { length: 0, used: 0 };
	// SAFETY: `mount` is NUL-terminated (checked above), `list` names one
	// volume attribute and `buf` has room for its length and value.
	let rc = unsafe {
		libc::getattrlist(
			mount.as_ptr(),
			(&raw mut list).cast(),
			(&raw mut buf).cast(),
			size_of::<Buf>(),
			0,
		)
	};
	let (length, used) = (buf.length, buf.used);
	(rc == 0 && length as usize >= size_of::<Buf>())
		.then(|| u64::try_from(used).ok())
		.flatten()
}

/// How full the filesystem holding `dir` is.
#[cfg(all(unix, not(target_os = "macos")))]
fn disk_usage(dir: &std::path::Path) -> Option<u32> {
	use std::os::unix::ffi::OsStrExt;
	let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
	// SAFETY: statvfs is plain old data; all zeros is a valid value.
	let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
	// SAFETY: `path` is NUL-terminated and `st` is writable.
	if unsafe { libc::statvfs(path.as_ptr(), &raw mut st) } != 0 {
		return None;
	}
	disk_pct(to_u64(st.f_blocks).saturating_sub(to_u64(st.f_bfree)), to_u64(st.f_bavail))
}

/// How full the volume holding `dir` is.
#[cfg(windows)]
fn disk_usage(dir: &std::path::Path) -> Option<u32> {
	use std::os::windows::ffi::OsStrExt;

	use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
	let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
	let (mut avail, mut total, mut free) = (0_u64, 0_u64, 0_u64);
	// SAFETY: `wide` is NUL-terminated and the three outputs are writable u64s.
	if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut avail, &raw mut total, &raw mut free) }
		== 0
	{
		return None;
	}
	disk_pct(total.saturating_sub(free), avail)
}

/// No filesystem source on this system.
#[cfg(not(any(unix, windows)))]
const fn disk_usage(_dir: &std::path::Path) -> Option<u32> {
	None
}

/// How full the current directory's disk is.
struct DiskUsage;

impl Segment for DiskUsage {
	fn name(&self) -> &'static str {
		"disk_usage"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.disk_usage")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.how_full_the_current_directory_s_disk_is_yellow_from_90_red_")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { cwd: true, prompt: true, every: Some(Duration::from_secs(60)), ..Watch::default() }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		out(disk_usage(cx.cwd()).map(disk_segment))
	}

	fn sample(&self) -> Out {
		out(Some(disk_segment(58)))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// load
// ---------------------------------------------------------------------------------------------------------------

/// Which load average p10k shows by default (`LOAD_WHICH=5`): the 5-minute one,
/// 0-based.
#[cfg(any(all(unix, not(target_os = "android")), test))]
const LOAD_WHICH: usize = 1;
/// Above this load per CPU (percent) the load is `WARNING`.
const LOAD_WARNING_PCT: f64 = 50.0;
/// Above this load per CPU (percent) the load is `CRITICAL`.
const LOAD_CRITICAL_PCT: f64 = 70.0;

/// A load average as `/proc/loadavg` or `sysctl vm.loadavg` print it: `0.52` (a
/// `,` decimal becomes `.`).
#[cfg(any(target_os = "linux", test))]
fn valid_load(word: &str) -> Option<String> {
	let load = word.replace(',', ".");
	let (int, frac) = load.split_once('.').unwrap_or((&load, "0"));
	let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
	(digits(int) && digits(frac)).then_some(load)
}

/// The load average `which` (0: 1 min, 1: 5 min, 2: 15 min) from
/// `/proc/loadavg` (`0.52 0.58 0.59 1/467 12345`).
#[cfg(any(target_os = "linux", test))]
fn parse_loadavg(text: &str, which: usize) -> Option<String> {
	valid_load(text.split_whitespace().nth(which)?)
}

/// The load segment: green, yellow above half the CPUs, red above 70 %.
fn load_segment(load: String, cpus: u32) -> Option<Generic> {
	let pct = 100.0 * load.parse::<f64>().ok()? / f64::from(cpus.max(1));
	Some(if pct > LOAD_CRITICAL_PCT {
		generic("CRITICAL", "red", COLOR1, "LOAD_ICON", load, "error")
	} else if pct > LOAD_WARNING_PCT {
		generic("WARNING", "yellow", COLOR1, "LOAD_ICON", load, "warning")
	} else {
		generic("NORMAL", "green", COLOR1, "LOAD_ICON", load, "")
	})
}

/// The online logical CPUs (at least 1).
#[cfg(unix)]
fn cpu_count() -> u32 {
	// SAFETY: sysconf has no preconditions.
	let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
	u32::try_from(n).ok().filter(|&n| n > 0).unwrap_or(1)
}

/// The load average p10k shows.
#[cfg(target_os = "linux")]
fn load_average() -> Option<String> {
	parse_loadavg(&std::fs::read_to_string("/proc/loadavg").ok()?, LOAD_WHICH)
}

/// The load average p10k shows.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
fn load_average() -> Option<String> {
	let mut loads = [0.0_f64; 3];
	// SAFETY: `loads` has room for the 3 averages requested.
	let n = unsafe { libc::getloadavg(loads.as_mut_ptr(), 3) };
	(usize::try_from(n).ok()? > LOAD_WHICH).then(|| format!("{:.2}", loads[LOAD_WHICH]))
}

/// None: Android keeps `/proc/loadavg` from apps and its libc has no
/// `getloadavg`.
#[cfg(target_os = "android")]
const fn load_average() -> Option<String> {
	None
}

/// The system load average.
struct Load;

impl Segment for Load {
	fn name(&self) -> &'static str {
		"load"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.load_average")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_5_minute_load_average_yellow_above_half_the_cpus_red_abo")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(Duration::from_secs(5)), ..Watch::default() }
	}

	#[cfg(unix)]
	fn compute(&self, _cx: &Cx<'_>) -> Out {
		out(load_average().and_then(|load| load_segment(load, cpu_count())))
	}

	#[cfg(not(unix))]
	fn compute(&self, _cx: &Cx<'_>) -> Out {
		Out::Hidden
	}

	fn sample(&self) -> Out {
		out(load_segment("1.52".to_owned(), 8))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// wifi
// ---------------------------------------------------------------------------------------------------------------

/// The macOS Wi-Fi tool (gone since macOS 14.4: the segment hides there).
#[cfg(target_os = "macos")]
const AIRPORT: &str =
	"/System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport";

/// A dBm reading as p10k accepts it: `0` or a negative integer.
#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn valid_dbm(s: &str) -> bool {
	s == "0"
		|| s
			.strip_prefix('-')
			.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// The one wireless interface `/proc/net/wireless` lists, if connected: its
/// name (zsh's parse: exactly one data line, status all zeros, link level and
/// noise in dBm).
#[cfg(any(target_os = "linux", test))]
fn parse_proc_wireless(text: &str) -> Option<String> {
	let mut lines = text
		.lines()
		.filter(|l| !l.contains('|') && !l.trim().is_empty());
	let line = lines.next()?;
	if lines.next().is_some() {
		return None;
	}
	let parts: Vec<&str> = line.split_whitespace().collect();
	let integer = |s: &str| s.rsplit_once('.').map_or(s, |(i, _)| i).to_owned();
	let iface = parts.first()?.trim_end_matches(':');
	let status = parts.get(1)?;
	let (rssi, noise) = (integer(parts.get(3)?), integer(parts.get(4)?));
	let up = !status.is_empty() && status.bytes().all(|b| b == b'0');
	(!iface.is_empty() && up && valid_dbm(&rssi) && valid_dbm(&noise)).then(|| iface.to_owned())
}

/// The transmit rate in Mbit/s from `iw dev IFACE link`, when it names an SSID
/// and a rate (`866.7`, `6.0` → `6`).
#[cfg(any(target_os = "linux", test))]
fn parse_iw_link(text: &str) -> Option<String> {
	let mut ssid = None;
	let mut rate = None;
	for line in text.lines() {
		let line = line.trim_start();
		if let Some(rest) = line.strip_prefix("SSID:") {
			if rest.starts_with(char::is_whitespace) && !rest.trim_start().is_empty() {
				ssid = Some(rest.trim_start());
			}
		} else if let Some(rest) = line.strip_prefix("tx bitrate:") {
			let value = rest.trim_start();
			if value.len() < rest.len()
				&& let Some((word, unit)) = value.split_once(' ')
				&& unit.starts_with("MBit/s")
				&& !word.is_empty()
			{
				let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
				let decimal = word
					.split_once('.')
					.is_some_and(|(i, f)| digits(i) && digits(f));
				let word = if decimal {
					let t = word.trim_end_matches('0');
					t.strip_suffix('.').unwrap_or(t)
				} else {
					word
				};
				rate = Some(word.to_owned());
			}
		}
	}
	ssid.and(rate)
}

/// The transmit rate from `airport -I` while it reports a running link with
/// valid signal readings.
#[cfg(any(target_os = "macos", test))]
fn parse_airport(text: &str) -> Option<String> {
	let (mut state, mut rssi, mut noise, mut rate) = ("", "", "", None);
	for line in text.lines() {
		let Some((key, value)) = line.trim().split_once(": ") else {
			continue;
		};
		match key {
			"agrCtlRSSI" => rssi = value,
			"agrCtlNoise" => noise = value,
			"state" => state = value,
			"lastTxRate" => rate = Some(value),
			_ => {},
		}
	}
	(state == "running" && valid_dbm(rssi) && valid_dbm(noise))
		.then(|| rate.unwrap_or("").to_owned())
}

/// The wifi segment for a transmit rate.
fn wifi_segment(rate: &str) -> Generic {
	generic("", "green", COLOR1, "WIFI_ICON", format!("{rate} Mbps"), "")
}

/// The Wi-Fi transmit rate while connected.
struct Wifi;

impl Wifi {
	/// The current transmit rate.
	#[cfg(target_os = "macos")]
	fn rate(cx: &Cx<'_>) -> Option<String> {
		if !std::path::Path::new(AIRPORT).exists() {
			return None;
		}
		parse_airport(&cx.run_fresh(AIRPORT, &["-I"], Duration::from_secs(2))?)
	}

	/// The current transmit rate.
	#[cfg(target_os = "linux")]
	fn rate(cx: &Cx<'_>) -> Option<String> {
		let iface = parse_proc_wireless(&std::fs::read_to_string("/proc/net/wireless").ok()?)?;
		parse_iw_link(&cx.run_fresh("iw", &["dev", &iface, "link"], Duration::from_secs(2))?)
	}

	/// No Wi-Fi source on this system.
	#[cfg(not(any(target_os = "macos", target_os = "linux")))]
	const fn rate(_cx: &Cx<'_>) -> Option<String> {
		None
	}
}

impl Segment for Wifi {
	fn name(&self) -> &'static str {
		"wifi"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.wi_fi")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_wi_fi_transmit_rate_while_connected_linux_with_iw_macos_")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(Duration::from_secs(15)), ..Watch::default() }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		out(Self::rate(cx).map(|rate| wifi_segment(&rate)))
	}

	fn sample(&self) -> Out {
		out(Some(wifi_segment("866.7")))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// ip, vpn_ip
// ---------------------------------------------------------------------------------------------------------------

/// The interfaces `ip` shows: p10k wizard's `IP_INTERFACE='[ew].*'` (Ethernet
/// and Wi-Fi, not loopback).
fn is_ip_iface(name: &str) -> bool {
	name.starts_with(['e', 'w'])
}

/// The interfaces `vpn_ip` shows: p10k's `VPN_IP_INTERFACE`,
/// `(gpd|wg|(.*tun)|tailscale)[0-9]*|(zt.*)`.
fn is_vpn_iface(name: &str) -> bool {
	let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
	name.starts_with("zt") || matches!(stem, "gpd" | "wg" | "tailscale") || stem.ends_with("tun")
}

/// The first address of each up interface, in the system's order (as `ip -4 a
/// show` / `ifconfig` list them).
#[cfg(any(unix, test))]
fn first_per_iface(addrs: impl IntoIterator<Item = (String, Ipv4Addr)>) -> Vec<(String, Ipv4Addr)> {
	let mut out: Vec<(String, Ipv4Addr)> = Vec::new();
	for (iface, ip) in addrs {
		if !out.iter().any(|(seen, _)| *seen == iface) {
			out.push((iface, ip));
		}
	}
	out
}

/// Every up interface's first IPv4 address.
#[cfg(unix)]
fn ipv4_up() -> Vec<(String, Ipv4Addr)> {
	let addrs = aiden_os::net::addresses().unwrap_or_default();
	first_per_iface(
		addrs
			.into_iter()
			.filter(|address| address.up)
			.filter_map(|address| match address.ip {
				std::net::IpAddr::V4(ip) => Some((address.interface, ip)),
				std::net::IpAddr::V6(_) => None,
			}),
	)
}

/// No interface source on this system.
#[cfg(not(unix))]
const fn ipv4_up() -> Vec<(String, Ipv4Addr)> {
	Vec::new()
}

/// The ip segment.
fn ip_segment(ip: Ipv4Addr) -> Generic {
	generic("", "cyan", COLOR1, "NETWORK_ICON", ip.to_string(), "")
}

/// The `vpn_ip` segment.
fn vpn_segment(ip: Ipv4Addr) -> Generic {
	generic("", "cyan", COLOR1, "VPN_ICON", ip.to_string(), "")
}

/// The interface cadence: addresses change with the network, not with the
/// prompt.
fn net_watch() -> Watch {
	Watch { every: Some(Duration::from_secs(5)), prompt: true, ..Watch::default() }
}

/// The IPv4 address of the first up Ethernet or Wi-Fi interface.
struct Ip;

impl Segment for Ip {
	fn name(&self) -> &'static str {
		"ip"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.ip_address")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_ipv4_address_of_the_first_connected_ethernet_or_wi_fi_in")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		net_watch()
	}

	fn compute(&self, _cx: &Cx<'_>) -> Out {
		out(
			ipv4_up()
				.into_iter()
				.find(|(iface, _)| is_ip_iface(iface))
				.map(|(_, ip)| ip_segment(ip)),
		)
	}

	fn sample(&self) -> Out {
		out(Some(ip_segment(Ipv4Addr::new(192, 168, 1, 42))))
	}
}

/// The address of a VPN interface (`WireGuard`, tun, Tailscale, `ZeroTier`,
/// `GlobalProtect`).
struct VpnIp;

impl Segment for VpnIp {
	fn name(&self) -> &'static str {
		"vpn_ip"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.vpn_address")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_ipv4_address_of_an_up_vpn_interface_wireguard_tun_tailsc")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		net_watch()
	}

	fn compute(&self, _cx: &Cx<'_>) -> Out {
		out(
			ipv4_up()
				.into_iter()
				.find(|(iface, _)| is_vpn_iface(iface))
				.map(|(_, ip)| vpn_segment(ip)),
		)
	}

	fn sample(&self) -> Out {
		out(Some(vpn_segment(Ipv4Addr::new(10, 8, 0, 2))))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// public_ip
// ---------------------------------------------------------------------------------------------------------------

/// How long a found public address is kept before asking again (p10k's
/// `PUBLIC_IP_TIMEOUT`).
const PUBLIC_IP_TTL: Duration = Duration::from_secs(300);
/// How soon a failed lookup is retried.
const PUBLIC_IP_RETRY: Duration = Duration::from_secs(5);
/// How long one lookup program may take.
const PUBLIC_IP_RUN: Duration = Duration::from_secs(6);
/// No further attempts start after this much time spent on one lookup.
const PUBLIC_IP_BUDGET: Duration = Duration::from_secs(12);
/// Where curl and wget ask (p10k's `PUBLIC_IP_HOST`).
const PUBLIC_IP_HOST: &str = "https://v4.ident.me/";

/// An address as p10k accepts a lookup's answer: hex digits, dots and colons
/// only.
fn valid_public_ip(s: &str) -> bool {
	!s.is_empty()
		&& s
			.bytes()
			.all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'.' | b':'))
}

/// The last lookup, shared by every pane.
struct PublicIpState {
	/// The address found, empty after a failure.
	ip:   String,
	/// When to look again; None before the first lookup.
	next: Option<Instant>,
}

/// The public IP address, looked up with dig, curl or wget at most every 5
/// minutes (5 s after a failure).
struct PublicIp {
	/// The last lookup.
	state: Mutex<PublicIpState>,
}

/// The `public_ip` segment (its lookup state is process-wide).
static PUBLIC_IP: PublicIp =
	PublicIp { state: parking_lot::const_mutex(PublicIpState { ip: String::new(), next: None }) };

impl PublicIp {
	/// One lookup: dig (OpenDNS, IPv4 then IPv6), curl, wget, the whole list
	/// tried twice.
	fn lookup(cx: &Cx<'_>) -> Option<String> {
		let start = Instant::now();
		for method in ["dig", "curl", "wget", "dig", "curl", "wget"] {
			if start.elapsed() > PUBLIC_IP_BUDGET {
				break;
			}
			let answer = match method {
				"dig" => ["A", "AAAA"].into_iter().find_map(|kind| {
					let family = if kind == "A" { "-4" } else { "-6" };
					let args = [
						"+tries=1",
						"+short",
						family,
						kind,
						"myip.opendns.com",
						"@resolver1.opendns.com",
					];
					cx.run_fresh("dig", &args, PUBLIC_IP_RUN)
						.filter(|ip| !ip.starts_with(';') && !ip.is_empty())
				}),
				"curl" => cx.run_fresh("curl", &["--max-time", "5", PUBLIC_IP_HOST], PUBLIC_IP_RUN),
				_ => cx.run_fresh("wget", &["-T", "5", "-qO-", PUBLIC_IP_HOST], PUBLIC_IP_RUN),
			};
			if let Some(ip) = answer.filter(|ip| valid_public_ip(ip)) {
				return Some(ip);
			}
		}
		None
	}
}

/// Whether a lookup is due (a timer firing a moment early still counts).
fn public_ip_due(next: Option<Instant>, now: Instant) -> bool {
	next.is_none_or(|next| now + Duration::from_secs(1) >= next)
}

/// The `public_ip` segment.
fn public_ip_segment(ip: String) -> Generic {
	generic("", COLOR1, COLOR2, "PUBLIC_IP_ICON", ip, "")
}

impl Segment for PublicIp {
	fn name(&self) -> &'static str {
		"public_ip"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.public_ip")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_address_the_internet_sees_dig_curl_or_wget_refreshed_eve")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { every: Some(PUBLIC_IP_TTL), prompt: true, ..Watch::default() }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		// Held across the lookup: concurrent passes wait for its answer instead
		// of asking again.
		let mut state = self.state.lock();
		let start = Instant::now();
		if public_ip_due(state.next, start) {
			let found = Self::lookup(cx);
			state.next = Some(
				start
					+ if found.is_some() {
						PUBLIC_IP_TTL
					} else {
						PUBLIC_IP_RETRY
					},
			);
			state.ip = found.unwrap_or_default();
		}
		out((!state.ip.is_empty()).then(|| public_ip_segment(state.ip.clone())))
	}

	fn sample(&self) -> Out {
		out(Some(public_ip_segment("203.0.113.7".to_owned())))
	}
}

// ---------------------------------------------------------------------------------------------------------------
// proxy
// ---------------------------------------------------------------------------------------------------------------

/// The proxy variables p10k reads, in its order.
const PROXY_ENV: &[&str] = &[
	"all_proxy",
	"http_proxy",
	"https_proxy",
	"ftp_proxy",
	"ALL_PROXY",
	"HTTP_PROXY",
	"HTTPS_PROXY",
	"FTP_PROXY",
];

/// The proxy segment's text from the proxy variables' values: None when all are
/// empty; the host (no scheme, credentials or path) when they name exactly one,
/// else empty.
fn proxy_host<'v>(values: impl IntoIterator<Item = &'v str>) -> Option<String> {
	let mut hosts: Vec<&str> = Vec::new();
	let mut any = false;
	for value in values.into_iter().filter(|v| !v.is_empty()) {
		any = true;
		let host = value.split_once("://").map_or(value, |(_, rest)| rest);
		let host = host.rsplit_once('@').map_or(host, |(_, rest)| rest);
		let host = host.split_once('/').map_or(host, |(h, _)| h);
		if !host.is_empty() && !hosts.contains(&host) {
			hosts.push(host);
		}
	}
	any.then(|| {
		if hosts.len() == 1 {
			hosts[0].to_owned()
		} else {
			String::new()
		}
	})
}

/// The proxy segment.
fn proxy_segment(host: String) -> Generic {
	generic("", COLOR1, "blue", "PROXY_ICON", host, "")
}

/// The proxy the shell's environment names.
struct Proxy;

impl Segment for Proxy {
	fn name(&self) -> &'static str {
		"proxy"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.proxy")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("system.the_proxy_host_from_http_proxy_https_proxy_all_proxy_hidden_")
	}

	fn family(&self) -> Family {
		Family::System
	}

	fn watch(&self) -> Watch {
		Watch { env: PROXY_ENV, ..Watch::default() }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		out(proxy_host(PROXY_ENV.iter().filter_map(|name| cx.env(name))).map(proxy_segment))
	}

	fn sample(&self) -> Out {
		out(Some(proxy_segment("proxy.example.com:3128".to_owned())))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::testing::Fixture;

	/// The single segment an output holds.
	fn single(out: Out) -> Generic {
		match out {
			Out::Segments(mut segments) if segments.len() == 1 => segments.remove(0),
			_ => panic!("expected one segment"),
		}
	}

	#[test]
	fn system_bytes_are_written_like_p10k() {
		assert_eq!(human_bytes(0.0), "0B");
		assert_eq!(human_bytes(512.0), "512B");
		assert_eq!(human_bytes(1024.0), "1K");
		assert_eq!(human_bytes(1536.0), "1.5K");
		assert_eq!(human_bytes(1800.0), "1.76K");
		assert_eq!(human_bytes(10.0 * 1024.0), "10K");
		assert_eq!(human_bytes(100.0 * 1024.0), "100K");
		assert_eq!(human_bytes(12.5 * 1024.0 * 1024.0), "12.5M");
		assert_eq!(human_bytes(5.0 * 1024.0 * 1024.0 * 1024.0), "5G");
	}

	const MEMINFO: &str =
		"MemTotal:       16303428 kB\nMemFree:          912344 kB\nMemAvailable:    9437184 \
		 kB\nBuffers:          402312 kB\nSwapCached:        12048 kB\nSwapTotal:       2097148 \
		 kB\nSwapFree:        1572860 kB\n";

	#[test]
	fn system_meminfo_gives_available_ram_and_used_swap() {
		assert_eq!(meminfo_ram_free(MEMINFO), Some(9_437_184 * 1024));
		assert_eq!(human_bytes(meminfo_ram_free(MEMINFO).unwrap() as f64), "9G");
		let old_kernel = "MemTotal: 1000 kB\nMemFree: 300 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n";
		assert_eq!(meminfo_ram_free(old_kernel), Some(300 * 1024));
		assert_eq!(meminfo_swap_used(MEMINFO), Some((2_097_148 - 1_572_860) * 1024));
		assert_eq!(meminfo_swap_used(old_kernel), Some(0));
		assert_eq!(meminfo_swap_used("SwapTotal: 10 kB\nSwapFree: 20 kB\n"), Some(0));
		assert_eq!(meminfo_swap_used("MemTotal: 10 kB\n"), None);
	}

	#[test]
	fn system_pmset_states() {
		let head = "Now drawing from 'Battery Power'\n";
		let discharging = format!(
			"{head} -InternalBattery-0 (id=4653155)\t85%; discharging; 3:45 remaining present: true"
		);
		let b = parse_pmset(&discharging, 10).unwrap();
		assert_eq!(b, BatteryInfo {
			charge: Charge::Disconnected,
			pct:    85,
			remain: "3:45".into(),
		});
		assert_eq!(single(out(Some(b.segment()))).content, "85% (3:45)");

		let low =
			format!("{head} -InternalBattery-0 (id=1)\t7%; discharging; 0:20 remaining present: true");
		assert_eq!(parse_pmset(&low, 10).unwrap().charge, Charge::Low);

		let estimating =
			format!("{head} -InternalBattery-0 (id=1)\t56%; charging; (no estimate) present: true");
		let b = parse_pmset(&estimating, 10).unwrap();
		assert_eq!((b.charge, b.remain.as_str()), (Charge::Charging, "..."));

		let full = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 \
		            remaining present: true";
		assert_eq!(parse_pmset(full, 10).unwrap(), BatteryInfo {
			charge: Charge::Charged,
			pct:    100,
			remain: String::new(),
		});

		let attached = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; AC attached; \
		                not charging present: true";
		assert_eq!(parse_pmset(attached, 10).unwrap().charge, Charge::Charged);

		assert_eq!(parse_pmset("Now drawing from 'AC Power'\n", 10), None);
	}

	/// A sysfs battery reading.
	fn sysfs(
		status: &str,
		full: &str,
		power: &str,
		capacity: Option<&str>,
		now: Option<&str>,
	) -> SysfsBattery {
		SysfsBattery {
			status:   Some(format!("{status}\n")),
			full:     Some(format!("{full}\n")),
			power:    Some(format!("{power}\n")),
			capacity: capacity.map(str::to_owned),
			now:      now.map(str::to_owned),
		}
	}

	#[test]
	fn system_sysfs_battery_states_and_time_left() {
		let discharging = sysfs("Discharging", "50000000", "10000000", Some("50"), None);
		assert_eq!(
			parse_sysfs(&[discharging], 10),
			Some(BatteryInfo { charge: Charge::Disconnected, pct: 50, remain: "2:30".into() })
		);
		let charging = sysfs("Charging", "50000000", "10000000", None, Some("40000000"));
		assert_eq!(
			parse_sysfs(&[charging], 10),
			Some(BatteryInfo { charge: Charge::Charging, pct: 80, remain: "1:00".into() })
		);
		let full = sysfs("Full", "50000000", "0", Some("100"), None);
		assert_eq!(
			parse_sysfs(&[full], 10),
			Some(BatteryInfo { charge: Charge::Charged, pct: 100, remain: String::new() })
		);
		let calculating = sysfs("Discharging", "50000000", "0", Some("5"), None);
		assert_eq!(
			parse_sysfs(&[calculating], 10),
			Some(BatteryInfo { charge: Charge::Low, pct: 5, remain: "...".into() })
		);
		// A power reading of 9+ digits is ignored, as zsh did.
		let huge_power = sysfs("Discharging", "50000000", "123456789", Some("50"), None);
		assert_eq!(parse_sysfs(&[huge_power], 10).unwrap().remain, "...");
		// Two batteries add up; an Unknown one is skipped.
		let two = [
			sysfs("Discharging", "40000000", "5000000", Some("100"), None),
			sysfs("Discharging", "10000000", "5000000", Some("0"), None),
			sysfs("Unknown", "90000000", "0", Some("0"), None),
		];
		assert_eq!(parse_sysfs(&two, 10).unwrap().pct, 80);
		assert_eq!(parse_sysfs(&[sysfs("Unknown", "1", "0", Some("50"), None)], 10), None);
		assert_eq!(parse_sysfs(&[], 10), None);
	}

	#[test]
	fn system_windows_power_status() {
		assert_eq!(parse_power_status(1, 128, 255, u32::MAX, 10), None);
		assert_eq!(
			parse_power_status(0, 1, 64, 7_500, 10),
			Some(BatteryInfo { charge: Charge::Disconnected, pct: 64, remain: "2:05".into() })
		);
		assert_eq!(parse_power_status(1, 8, 64, u32::MAX, 10).unwrap().charge, Charge::Charging);
		assert_eq!(parse_power_status(1, 1, 100, u32::MAX, 10).unwrap().charge, Charge::Charged);
		assert_eq!(parse_power_status(0, 4, 3, u32::MAX, 10).unwrap(), BatteryInfo {
			charge: Charge::Low,
			pct:    3,
			remain: String::new(),
		});
	}

	#[test]
	fn system_battery_segment_colors_by_state() {
		let seg = |charge| BatteryInfo { charge, pct: 50, remain: String::new() }.segment();
		let low = seg(Charge::Low);
		assert_eq!((low.state.as_str(), low.bg.as_str(), low.fg.as_str()), ("LOW", COLOR1, "red"));
		assert_eq!(low.icon, "BATTERY_ICON");
		assert_eq!(seg(Charge::Charging).fg, "yellow");
		assert_eq!(seg(Charge::Charged).fg, "green");
		assert_eq!(seg(Charge::Disconnected).fg, COLOR2);
		assert_eq!(seg(Charge::Disconnected).content, "50%");
	}

	#[test]
	fn system_disk_fill_and_levels() {
		// Rounded up, like df.
		assert_eq!(disk_pct(1, 2), Some(34));
		// A recorded macOS `df -P` line: 1300771416 used, 932623648 available,
		// 59%.
		assert_eq!(disk_pct(1_300_771_416, 932_623_648), Some(59));
		assert_eq!(disk_pct(0, 0), None);
		assert_eq!(disk_pct(10, 0), Some(100));
		let level = |pct| disk_segment(pct).state;
		assert_eq!(level(89), "NORMAL");
		assert_eq!(level(90), "WARNING");
		assert_eq!(level(95), "CRITICAL");
		let critical = disk_segment(97);
		assert_eq!(
			(critical.bg.as_str(), critical.fg.as_str(), critical.content.as_str()),
			("red", "white", "97%")
		);
		assert_eq!(disk_segment(12).fg, "yellow");
	}

	#[test]
	fn system_loadavg_and_levels() {
		assert_eq!(
			parse_loadavg("0.52 1.58 0.59 1/467 12345\n", LOAD_WHICH).as_deref(),
			Some("1.58")
		);
		assert_eq!(parse_loadavg("0.52 1,58 0.59", 1).as_deref(), Some("1.58"));
		assert_eq!(parse_loadavg("0.52 x 0.59", 1), None);
		assert_eq!(parse_loadavg("", 1), None);
		let level = |load: &str| load_segment(load.to_owned(), 4).unwrap().state;
		assert_eq!(level("1.90"), "NORMAL");
		assert_eq!(level("2.10"), "WARNING");
		assert_eq!(level("2.90"), "CRITICAL");
		assert_eq!(load_segment("2.90".to_owned(), 4).unwrap().content, "2.90");
		assert_eq!(load_segment("1.00".to_owned(), 0).unwrap().state, "CRITICAL");
	}

	const WIRELESS: &str = "Inter-| sta-|   Quality        |   Discarded packets               | \
	                        Missed | WE\n face | tus | link level noise |  nwid  crypt   frag  \
	                        retry   misc | beacon | 22\n wlan0: 0000   70.  -40.  -256        0      \
	                        0      0      0      0        0\n";

	#[test]
	fn system_proc_wireless_names_the_connected_interface() {
		assert_eq!(parse_proc_wireless(WIRELESS).as_deref(), Some("wlan0"));
		let header = WIRELESS.lines().take(2).collect::<Vec<_>>().join("\n");
		assert_eq!(parse_proc_wireless(&header), None);
		let two = format!("{WIRELESS} wlan1: 0000   70.  -40.  -256  0 0 0 0 0 0\n");
		assert_eq!(parse_proc_wireless(&two), None);
		let bad_status = WIRELESS.replace("0000", "0001");
		assert_eq!(parse_proc_wireless(&bad_status), None);
	}

	#[test]
	fn system_iw_link_gives_the_transmit_rate() {
		let link = "Connected to 00:11:22:33:44:55 (on wlan0)\n\tSSID: Home Net\n\tfreq: \
		            5180\n\tsignal: -40 dBm\n\ttx bitrate: 866.7 MBit/s VHT-MCS 9 80MHz short GI \
		            VHT-NSS 2\n";
		assert_eq!(parse_iw_link(link).as_deref(), Some("866.7"));
		assert_eq!(parse_iw_link(&link.replace("866.7", "6.0")).as_deref(), Some("6"));
		assert_eq!(parse_iw_link(&link.replace("866.7", "10.0")).as_deref(), Some("10"));
		assert_eq!(parse_iw_link(&link.replace("\tSSID: Home Net\n", "")), None);
		assert_eq!(parse_iw_link("Not connected.\n"), None);
		assert_eq!(wifi_segment("866.7").content, "866.7 Mbps");
	}

	#[test]
	fn system_airport_gives_the_transmit_rate_while_running() {
		let info = "     agrCtlRSSI: -52\n     agrExtRSSI: 0\n    agrCtlNoise: -94\n          \
		            state: running\n         op mode: station\n     lastTxRate: 867\n        \
		            maxRate: 1300\n            SSID: Home\n";
		assert_eq!(parse_airport(info).as_deref(), Some("867"));
		assert_eq!(parse_airport(&info.replace("running", "init")), None);
		assert_eq!(parse_airport(&info.replace("-94", "x")), None);
	}

	#[test]
	fn system_interface_classes() {
		for name in ["en0", "eth0", "enp3s0", "wlan0", "wlp2s0"] {
			assert!(is_ip_iface(name), "{name}");
		}
		for name in ["lo", "lo0", "docker0", "bridge0", "utun0"] {
			assert!(!is_ip_iface(name), "{name}");
		}
		for name in ["utun3", "tun0", "wg0", "wg", "tailscale0", "zt5u4ab", "gpd0"] {
			assert!(is_vpn_iface(name), "{name}");
		}
		for name in ["en0", "wgx", "lo0", "tunnel0"] {
			assert!(!is_vpn_iface(name), "{name}");
		}
		let addrs = [
			("lo".to_owned(), Ipv4Addr::LOCALHOST),
			("en0".to_owned(), Ipv4Addr::new(192, 168, 1, 2)),
			("en0".to_owned(), Ipv4Addr::new(192, 168, 1, 3)),
			("utun3".to_owned(), Ipv4Addr::new(10, 8, 0, 2)),
		];
		let first = first_per_iface(addrs);
		assert_eq!(first.len(), 3);
		assert_eq!(first[1].1, Ipv4Addr::new(192, 168, 1, 2));
	}

	#[test]
	fn system_public_ip_answers_and_cadence() {
		assert!(valid_public_ip("203.0.113.7"));
		assert!(valid_public_ip("2001:db8::1"));
		assert!(!valid_public_ip(""));
		assert!(!valid_public_ip(";; connection timed out"));
		assert!(!valid_public_ip("203.0.113.7\n203.0.113.8"));
		assert!(!valid_public_ip("<html>"));
		let now = Instant::now();
		assert!(public_ip_due(None, now));
		assert!(public_ip_due(Some(now), now));
		assert!(public_ip_due(Some(now + Duration::from_millis(500)), now));
		assert!(!public_ip_due(Some(now + PUBLIC_IP_TTL), now));
	}

	#[test]
	fn system_proxy_host() {
		assert_eq!(proxy_host([]), None);
		assert_eq!(proxy_host(["", ""]), None);
		assert_eq!(
			proxy_host(["http://user:pw@proxy.corp:8080/path"]).as_deref(),
			Some("proxy.corp:8080")
		);
		assert_eq!(proxy_host(["proxy:3128", "http://proxy:3128/"]).as_deref(), Some("proxy:3128"));
		assert_eq!(proxy_host(["http://a:1", "http://b:2"]).as_deref(), Some(""));
	}

	#[test]
	fn system_proxy_reads_the_shell_environment() {
		let dir = std::env::temp_dir();
		let fixture = Fixture::new(&dir, &[("https_proxy", "http://proxy.corp:3128")]);
		let seg = single(fixture.compute(&Proxy));
		assert_eq!(
			(seg.icon.as_str(), seg.fg.as_str(), seg.content.as_str()),
			("PROXY_ICON", "blue", "proxy.corp:3128")
		);
		assert!(matches!(Fixture::new(&dir, &[]).compute(&Proxy), Out::Hidden));
	}

	#[test]
	fn system_segments_compute_on_this_machine() {
		let cwd = std::env::current_dir().unwrap();
		let path = std::env::var("PATH").unwrap_or_default();
		let home = std::env::var("HOME").unwrap_or_default();
		let fixture = Fixture::new(&cwd, &[("PATH", path.as_str()), ("HOME", home.as_str())]);
		for seg in all() {
			if seg.name() == "public_ip" {
				continue;
			}
			if let Out::Segments(segments) = fixture.compute(seg) {
				assert!(!segments.is_empty(), "{}", seg.name());
				assert!(segments.iter().all(|s| !s.icon.is_empty()), "{}", seg.name());
			}
		}
		// The disk holding the working directory always has a fill level.
		#[cfg(any(unix, windows))]
		assert!(single(fixture.compute(&DiskUsage)).content.ends_with('%'));
		// Without dig, curl or wget on PATH the public address is hidden,
		// quickly.
		let empty = std::env::temp_dir().join("aiden-prompt-system-no-tools");
		std::fs::create_dir_all(&empty).unwrap();
		let offline =
			Fixture::new(&cwd, &[("PATH", empty.to_str().unwrap()), ("HOME", home.as_str())]);
		assert!(matches!(offline.compute(&PUBLIC_IP), Out::Hidden));
	}

	#[test]
	fn system_catalog_metadata() {
		let segments = all();
		let mut names: Vec<_> = segments.iter().map(|s| s.name()).collect();
		names.sort_unstable();
		names.dedup();
		assert_eq!(names.len(), segments.len());
		for seg in segments {
			assert!(matches!(seg.family(), Family::System), "{}", seg.name());
			assert!(!seg.title().is_empty() && !seg.about().is_empty(), "{}", seg.name());
			assert!(matches!(seg.sample(), Out::Segments(s) if !s.is_empty()), "{}", seg.name());
		}
	}
}
