//! A synthetic process table for headless runs
//! (`AIDEN_PROCS_SOURCE=synthetic` or [`force_synthetic`]): the same
//! processes every run, their figures a function of the sample's number alone,
//! so goldens and tests never show the machine they run on.
//!
//! A [`crate::Monitor`] over it samples once when it starts and then only
//! when asked ([`crate::Monitor::refresh`]): no clock decides how many samples
//! a view has seen. A [`crate::VitalsMonitor`] samples the same machine's
//! [`Vitals`] the same way.

use std::{
	path::PathBuf,
	sync::atomic::{AtomicBool, Ordering},
	time::Duration,
};

use crate::{MemoryParts, Pressure, Proc, Snapshot, State, Tasks, Totals, Vitals};

/// Set by [`force_synthetic`].
static FORCED: AtomicBool = AtomicBool::new(false);

/// The synthetic table's Aiden: the process [`own_pid`] names.
const OWN: u32 = 1102;
/// The instant the synthetic processes' start times count back from: the one
/// headless runs pin their clock to (`aiden_harness::session::PINNED_NOW`),
/// so a process "started 2 hours ago" reads the same in every shot.
const NOW: u64 = 1_790_510_400;
/// Seconds since boot at the first sample.
const UPTIME: u64 = 273_900;
/// Logical CPUs.
const CORES: usize = 8;
/// Physical memory in bytes.
const MEMORY: u64 = 16 << 30;
/// Each sample's CPU factor, by sample number and process: the shares move
/// from sample to sample, the same way every run.
const WAVE: [f32; 7] = [1.0, 1.12, 0.91, 1.05, 0.87, 1.19, 0.96];
/// A mebibyte.
const MB: u64 = 1 << 20;

/// One synthetic process.
struct Row {
	pid:     u32,
	parent:  Option<u32>,
	name:    &'static str,
	exe:     &'static str,
	/// Arguments after the executable.
	args:    &'static [&'static str],
	user:    &'static str,
	/// Percent of one core, before [`WAVE`].
	cpu:     f32,
	/// Resident memory in MiB.
	memory:  u64,
	/// Percent of the GPU.
	gpu:     Option<f32>,
	/// Disk bytes read and written per second.
	disk:    (u64, u64),
	threads: u32,
	/// Seconds before [`NOW`] it started.
	age:     u64,
}

/// The processes: launchd's daemons and agents, a few apps with helpers, and
/// Aiden with two shells, one building with cargo.
#[rustfmt::skip]
const ROWS: &[Row] = &[
	row(1, None, "launchd", "/sbin/launchd", &[], "root", 0.4, 18, 4, UPTIME),
	row(88, Some(1), "logd", "/usr/libexec/logd", &[], "root", 0.6, 14, 6, UPTIME),
	row(92, Some(1), "UserEventAgent", "/usr/libexec/UserEventAgent", &["(System)"], "root", 0.1, 9, 3, UPTIME),
	row(97, Some(1), "fseventsd", "/System/Library/Frameworks/CoreServices.framework/Versions/A/Frameworks/FSEvents.framework/Versions/A/Support/fseventsd", &[], "root", 0.3, 7, 9, UPTIME),
	row(103, Some(1), "mds", "/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Support/mds", &[], "root", 0.9, 42, 7, UPTIME),
	row(118, Some(1), "configd", "/usr/libexec/configd", &[], "root", 0.1, 6, 8, UPTIME),
	row(131, Some(1), "powerd", "/System/Library/CoreServices/powerd.bundle/powerd", &[], "root", 0.0, 3, 2, UPTIME),
	Row { gpu: Some(11.2), ..row(152, Some(1), "WindowServer", "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer", &["-daemon"], "_windowserver", 7.8, 512, 21, UPTIME) },
	Row { disk: (3_400_000, 220_000), ..row(166, Some(1), "mds_stores", "/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Support/mds_stores", &[], "root", 1.9, 96, 6, UPTIME) },
	row(214, Some(1), "coreaudiod", "/usr/sbin/coreaudiod", &[], "_coreaudiod", 0.7, 17, 11, UPTIME),
	row(241, Some(1), "bluetoothd", "/usr/sbin/bluetoothd", &[], "root", 0.2, 10, 5, UPTIME),
	row(268, Some(1), "opendirectoryd", "/usr/libexec/opendirectoryd", &[], "root", 0.1, 12, 6, UPTIME),
	row(402, Some(1), "loginwindow", "/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow", &["console"], "ada", 0.0, 61, 4, UPTIME - 40),
	Row { gpu: Some(0.2), ..row(511, Some(1), "Dock", "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock", &[], "ada", 0.3, 88, 5, UPTIME - 60) },
	row(514, Some(1), "SystemUIServer", "/System/Library/CoreServices/SystemUIServer.app/Contents/MacOS/SystemUIServer", &[], "ada", 0.2, 54, 4, UPTIME - 60),
	row(516, Some(1), "Finder", "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", &[], "ada", 0.4, 142, 9, UPTIME - 60),
	row(530, Some(1), "ControlCenter", "/System/Library/CoreServices/ControlCenter.app/Contents/MacOS/ControlCenter", &[], "ada", 0.3, 63, 5, UPTIME - 61),
	row(601, Some(1), "Spotlight", "/System/Library/CoreServices/Spotlight.app/Contents/MacOS/Spotlight", &[], "ada", 0.1, 74, 5, UPTIME - 62),
	Row { gpu: Some(1.4), ..row(643, Some(1), "Safari", "/Applications/Safari.app/Contents/MacOS/Safari", &[], "ada", 2.1, 486, 24, 18_400) },
	Row { gpu: Some(2.3), ..row(650, Some(1), "com.apple.WebKit.WebContent", "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent", &[], "ada", 4.6, 812, 12, 18_390) },
	Row { gpu: Some(3.1), ..row(651, Some(1), "com.apple.WebKit.GPU", "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU", &[], "ada", 1.2, 140, 14, 18_390) },
	row(702, Some(1), "Mail", "/System/Applications/Mail.app/Contents/MacOS/Mail", &[], "ada", 0.2, 188, 13, 18_100),
	row(744, Some(1), "Music", "/System/Applications/Music.app/Contents/MacOS/Music", &[], "ada", 0.0, 96, 8, 17_900),
	row(812, Some(1), "Slack", "/Applications/Slack.app/Contents/MacOS/Slack", &[], "ada", 1.1, 344, 31, 17_200),
	row(815, Some(812), "Slack Helper (Renderer)", "/Applications/Slack.app/Contents/Frameworks/Slack Helper (Renderer).app/Contents/MacOS/Slack Helper (Renderer)", &["--type=renderer", "--lang=en-US"], "ada", 2.7, 410, 19, 17_190),
	Row { gpu: Some(0.8), ..row(816, Some(812), "Slack Helper (GPU)", "/Applications/Slack.app/Contents/Frameworks/Slack Helper (GPU).app/Contents/MacOS/Slack Helper (GPU)", &["--type=gpu-process"], "ada", 0.6, 120, 11, 17_190) },
	row(903, Some(1), "Code", "/Applications/Visual Studio Code.app/Contents/MacOS/Electron", &[], "ada", 1.4, 402, 33, 9_600),
	row(905, Some(903), "Code Helper (Renderer)", "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Renderer).app/Contents/MacOS/Code Helper (Renderer)", &["--type=renderer"], "ada", 3.2, 520, 22, 9_590),
	row(907, Some(903), "Code Helper (Plugin)", "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin)", &["--type=utility", "--utility-sub-type=node.mojom.NodeService"], "ada", 5.4, 610, 18, 9_590),
	Row { gpu: Some(4.2), ..row(OWN, Some(1), "aiden", "/Applications/Aiden Studio.app/Contents/MacOS/aiden", &[], "ada", 6.3, 284, 41, 7_200) },
	row(1118, Some(OWN), "zsh", "/bin/zsh", &["-l"], "ada", 0.0, 6, 1, 7_190),
	row(1121, Some(OWN), "zsh", "/bin/zsh", &["-l"], "ada", 0.0, 6, 1, 6_400),
	row(1240, Some(1118), "nvim", "/opt/homebrew/bin/nvim", &["src/main.rs"], "ada", 0.8, 64, 6, 5_100),
	row(1288, Some(1121), "cargo", "/Users/ada/.cargo/bin/cargo", &["build", "--release"], "ada", 2.3, 120, 9, 52),
	Row { disk: (180_000, 2_100_000), ..row(1290, Some(1288), "rustc", "/Users/ada/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rustc", &["--crate-name", "aiden_ui", "--edition=2024", "crates/ui/src/lib.rs"], "ada", 96.4, 1240, 12, 41) },
	Row { disk: (96_000, 1_400_000), ..row(1291, Some(1288), "rustc", "/Users/ada/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rustc", &["--crate-name", "aiden_layout", "--edition=2024", "crates/layout/src/lib.rs"], "ada", 88.7, 980, 11, 38) },
	row(1302, Some(1), "node", "/opt/homebrew/bin/node", &["/Users/ada/web/node_modules/.bin/vite"], "ada", 1.6, 230, 13, 3_300),
	row(1410, Some(1), "python3", "/opt/homebrew/bin/python3", &["-m", "http.server", "8000"], "ada", 0.0, 18, 2, 2_900),
	row(1505, Some(1), "postgres", "/opt/homebrew/opt/postgresql@17/bin/postgres", &["-D", "/opt/homebrew/var/postgresql@17"], "ada", 0.3, 34, 1, UPTIME - 90),
	row(1506, Some(1505), "postgres", "/opt/homebrew/opt/postgresql@17/bin/postgres", &[], "ada", 0.1, 12, 1, UPTIME - 89),
	row(1507, Some(1505), "postgres", "/opt/homebrew/opt/postgresql@17/bin/postgres", &[], "ada", 0.0, 9, 1, UPTIME - 89),
	row(1720, Some(1118), "ssh", "/usr/bin/ssh", &["ada@build.example.com"], "ada", 0.0, 8, 1, 4_800),
	row(1801, Some(1), "mdworker_shared", "/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Versions/A/Support/mdworker_shared", &["-s", "mdworker"], "ada", 0.0, 12, 3, 600),
	row(1802, Some(1), "mdworker_shared", "/System/Library/Frameworks/CoreServices.framework/Frameworks/Metadata.framework/Versions/A/Support/mdworker_shared", &["-s", "mdworker"], "ada", 0.0, 11, 3, 600),
	row(1860, Some(1), "trustd", "/usr/libexec/trustd", &[], "root", 0.1, 15, 4, UPTIME - 20),
	row(1904, Some(1), "cloudd", "/System/Library/PrivateFrameworks/CloudKitDaemon.framework/Support/cloudd", &[], "ada", 0.2, 38, 7, UPTIME - 70),
	row(1955, Some(1), "photoanalysisd", "/System/Library/PrivateFrameworks/PhotoAnalysis.framework/Versions/A/Support/photoanalysisd", &[], "ada", 0.0, 77, 5, UPTIME - 70),
	row(2001, Some(1), "softwareupdated", "/System/Library/PrivateFrameworks/MobileSoftwareUpdate.framework/Support/softwareupdated", &[], "root", 0.0, 21, 4, UPTIME - 30),
	Row { disk: (40_000, 12_000), ..row(2050, Some(1), "nsurlsessiond", "/usr/libexec/nsurlsessiond", &[], "ada", 0.1, 16, 5, UPTIME - 70) },
	row(2101, Some(1), "bird", "/System/Library/PrivateFrameworks/CloudDocsDaemon.framework/Versions/A/Support/bird", &[], "ada", 0.1, 29, 6, UPTIME - 70),
	row(2160, Some(1), "sharingd", "/usr/libexec/sharingd", &[], "ada", 0.2, 33, 8, UPTIME - 70),
	row(2203, Some(1), "secd", "/usr/libexec/secd", &[], "ada", 0.0, 14, 3, UPTIME - 70),
	row(2250, Some(1), "rapportd", "/usr/libexec/rapportd", &[], "ada", 0.1, 13, 4, UPTIME - 70),
	row(2302, Some(1), "timed", "/usr/libexec/timed", &[], "root", 0.0, 5, 2, UPTIME - 20),
	row(2350, Some(1), "syspolicyd", "/usr/libexec/syspolicyd", &[], "root", 0.0, 19, 4, UPTIME - 20),
	row(2410, Some(1), "distnoted", "/usr/sbin/distnoted", &["agent"], "ada", 0.0, 4, 2, UPTIME - 70),
];

/// A [`Row`] without GPU use or disk traffic.
#[expect(clippy::too_many_arguments, reason = "one table row")]
const fn row(
	pid: u32,
	parent: Option<u32>,
	name: &'static str,
	exe: &'static str,
	args: &'static [&'static str],
	user: &'static str,
	cpu: f32,
	memory: u64,
	threads: u32,
	age: u64,
) -> Row {
	Row { pid, parent, name, exe, args, user, cpu, memory, gpu: None, disk: (0, 0), threads, age }
}

/// Makes every later [`crate::Monitor`] and [`crate::VitalsMonitor`] of this
/// process sample the synthetic table, as `AIDEN_PROCS_SOURCE=synthetic` does
/// for a whole process.
///
/// For tests and headless runs, which must never show the machine's own
/// processes.
pub fn force_synthetic() {
	FORCED.store(true, Ordering::Relaxed);
}

/// Whether monitors sample the synthetic table rather than the machine.
pub fn synthetic() -> bool {
	FORCED.load(Ordering::Relaxed)
		|| std::env::var_os("AIDEN_PROCS_SOURCE").is_some_and(|v| v == "synthetic")
}

/// Whether the synthetic table shows a process numbered `pid`: on this
/// machine that number is another process's, if anyone's.
pub fn is_synthetic(pid: u32) -> bool {
	ROWS.iter().any(|row| row.pid == pid)
}

/// This process's id in the samples: its own, or the synthetic table's Aiden
/// while [`synthetic`].
pub fn own_pid() -> u32 {
	if synthetic() { OWN } else { std::process::id() }
}

/// The synthetic table's sample number `seq` (1, 2, 3…).
pub fn snapshot(seq: u64) -> Snapshot {
	let wave = |i: usize| WAVE[(seq as usize + i) % WAVE.len()];
	// Builds grow while they run.
	let grown = seq.saturating_sub(1) * 16 * MB;
	let procs: Vec<Proc> = ROWS
		.iter()
		.enumerate()
		.map(|(i, r)| {
			let building = r.name == "rustc";
			Proc {
				pid:        r.pid,
				parent:     r.parent,
				name:       String::from(r.name),
				exe:        Some(PathBuf::from(r.exe)),
				cwd:        (r.user == "ada").then(|| PathBuf::from("/Users/ada/aiden")),
				cmd:        std::iter::once(r.exe)
					.chain(r.args.iter().copied())
					.map(String::from)
					.collect(),
				user:       Some(String::from(r.user)),
				state:      if building {
					State::Running
				} else {
					State::Sleeping
				},
				cpu:        r.cpu * wave(i),
				memory:     r.memory * MB + if building { grown } else { 0 },
				gpu:        r.gpu.map(|g| g * wave(i + 3)),
				gpu_memory: r.gpu.map(|_| r.memory * MB / 4),
				disk_read:  r.disk.0,
				disk_write: r.disk.1,
				threads:    Some(r.threads),
				started:    NOW - r.age,
				born:       0,
			}
		})
		.collect();
	let busy: f32 = procs.iter().map(|p| p.cpu).sum();
	let cpu = (busy / CORES as f32).min(100.0);
	let cores = (0..CORES)
		.map(|c| (cpu * wave(c) * if c < 4 { 1.4 } else { 0.6 }).min(100.0))
		.collect();
	let gpu = procs.iter().filter_map(|p| p.gpu).sum::<f32>().min(100.0);
	Snapshot {
		seq,
		totals: Totals {
			cpu,
			cores,
			memory_used: 9_620 * MB + grown * 2,
			memory_total: MEMORY,
			swap_used: 412 * MB,
			swap_total: 2 << 30,
			gpu: Some(gpu),
			load: Some([2.41 * f64::from(wave(0)), 2.08, 1.92]),
			uptime: UPTIME + seq,
		},
		procs,
		took: Duration::from_millis(4),
	}
}

/// The synthetic machine's vital signs, sample number `seq` (1, 2, 3…): its
/// table's totals ([`snapshot`]), a home volume and a little network
/// traffic.
pub fn vitals(seq: u64) -> Vitals {
	let snap = snapshot(seq);
	let t = snap.totals;
	let wave = WAVE[seq as usize % WAVE.len()];
	Vitals {
		seq,
		cpu: t.cpu,
		cores: CORES,
		memory_used: t.memory_used,
		memory_total: t.memory_total,
		memory_parts: Some(MemoryParts {
			app:        t.memory_used - 3_900 * MB,
			wired:      2_300 * MB,
			compressed: 1_600 * MB,
			cached:     4_100 * MB,
		}),
		pressure: Some(Pressure::Normal),
		swap_used: t.swap_used,
		swap_total: t.swap_total,
		gpu: t.gpu,
		gpu_memory: Some(1_150 * MB),
		gpu_cores: Some(10),
		disk_used: 501 << 30,
		disk_total: 926 << 30,
		net_rx: if seq == 1 {
			0
		} else {
			(184_000.0 * wave) as u64
		},
		net_tx: if seq == 1 {
			0
		} else {
			(23_000.0 * wave) as u64
		},
		load: t.load,
		tasks: Some(Tasks {
			processes: Some(snap.procs.len() as u32),
			threads:   snap.procs.iter().filter_map(|p| p.threads).sum(),
			running:   Some(3),
		}),
	}
}
