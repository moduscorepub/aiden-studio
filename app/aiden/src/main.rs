//! `aiden`: Aiden's command line and window, and what each `aiden …` runs.
//!
//! `aiden [DIR]`: the terminal, with a tab in `DIR` beside the sessions the
//! daemon keeps. Without `DIR` a `aiden` typed in a shell (on Windows also in
//! Explorer's address bar or Run) takes the current directory as `DIR`, and
//! on Linux so does the folder a file manager starts it in; started any
//! other way the window shows the kept sessions, a fresh one at home.
//! `aiden -e COMMAND [ARGS…]` runs `COMMAND` in that tab. On Windows and
//! Linux a window launch while Aiden runs (or starts) goes to that Aiden,
//! which comes to the front and opens what the launch asked for
//! (`aiden::view::world::hand_over`). On the generic runtime and its
//! harness (`aiden_harness::cli`):
//!
//! - `aiden --control EP [DIR]` also serves the automation endpoint (a socket
//!   path or a TCP port; 0 = any, printed as
//!   `{"control":{"host":…,"port":N}}`).
//! - `aiden shot [SCENARIO…] [--dir DIR] [--size WxH] [--theme light|dark|both]
//!   [--out DIR]` renders scenarios (`goldens/<name>.txt`) offscreen to PNGs
//!   instead.
//! - `aiden serve` runs a headless session behind the control endpoint (a dev
//!   tool, not the network server: on a terminal it points at `aiden remote
//!   serve`); `aiden ctl` talks to one.
//! - `aiden daemon [--socket PATH]` runs the session daemon that keeps panes'
//!   programs alive between windows (windows start it themselves); `aiden daemon
//!   --login` (what Start at login runs) starts it unless it runs.
//! - `aiden tray` (the daemon starts it) shows the daemon's icon in the menu bar
//!   or system tray until that daemon lets it go (`aiden::tray`).
//! - `aiden remote serve|install|update|login|trust|hosts|discover` is remoting:
//!   the network service in front of session daemons and its tools
//!   (`aiden::daemon::remote`).
//! - `aiden web serve [--listen ADDR:PORT] [--token FILE] [--assets DIR]
//!   [--allow-origin ORIGIN]… [--access FILE]` serves the web client and the
//!   daemon to browsers: its wire protocol and the scripting commands as JSON,
//!   over `WebSockets` (`aiden::daemon::web`).
//! - `aiden cloud apply DIR` rebuilds a checkout a window sent to this cloud
//!   machine (`aiden::cloud`).
//! - `aiden --version` (`-V`) prints this build's version and commit
//!   (`aiden::this_build`).
//! - `aiden whoami [--json]` prints the identity chain of the pane it runs in.
//! - `aiden acp AGENT [--resume|--fork SESSION|--continue|--sessions] [--model
//!   M] [--mode M] [--prompt TEXT]` opens an ACP agent's (Claude Code, Codex,
//!   Gemini, …) native chat in the pane it runs in; integrated shells run a
//!   typed agent CLI as `aiden acp --typed=CLI ARGS…` (`aiden::acp`).
//! - `aiden ssh [SSH ARGUMENTS…]` is ssh as integrated shells' `ssh` runs it,
//!   carrying Aiden's terminfo entry to the host (`aiden::ssh`), for scripts and
//!   other places without that function (Unix).
//! - `aiden plain COMMAND [ARGS…]` runs `COMMAND` with its own terminal
//!   interface rather than Aiden's native one (`AIDEN_TSP=0`), in any shell
//!   (`aiden::plain`).
//! - `aiden plugin list|reload|dir|install|remove|link|unlink|types …` manages
//!   the plugins in the plugins directory (`aiden::plugins::cli`).
//! - `aiden ls|inspect|new|split|run|move|rename|focus|close|kill|wait|
//!   keep-open|send|capture|process|events …` script the sessions through the
//!   daemon; every window follows live (`aiden ls --help`, `aiden::daemon::cli`).
//! - `aiden restart` restarts Aiden as installed now: every window opens again
//!   and the daemon becomes a build installed over its own in place, every
//!   program running on (`aiden::daemon::cli`).
//! - `aiden reopen [KEY]…` opens again, in place, the windows whose sessions the
//!   daemon keeps while no window shows them (`""` is the first window's), as
//!   the tray's Reopen Window does (`aiden::daemon::cli`).
//! - `aiden quick` shows the quick terminal, or hides it while it has focus,
//!   starting Aiden when none runs: a key bound to it where Aiden's own global
//!   shortcut can't reach (Linux) (`aiden::daemon::cli`).
//! - `aiden __complete WORD…` answers the integrated shells' completion of
//!   `aiden`'s own command line (`aiden::completion`).
//! - `aiden debug crash-pane` (hidden) crashes the invoking pane's surface view
//!   through its normal panic boundary (`aiden::daemon::open`).
//! - `aiden crash-report send` (hidden: a crash starts it, detached) sends the
//!   pending crash reports and exits (`aiden::crash`).
//! - `aiden open [--split right|down|--tab|--preview] [--wait]
//!   PATH[:LINE[:COL]]…` shows files in file blocks beside the block it runs
//!   in, starting Aiden when none runs; `--wait` returns once they close, so
//!   `EDITOR='aiden open --wait'` works for `git commit` (`aiden::daemon::open`).
//!
//! On Windows `aiden.exe` is a GUI-subsystem program, so launching Aiden opens
//! no console window. Its command-line modes print through the handles they
//! were given (pipes, or the console `aiden.com` hands down: the launcher in
//! `app/aiden-console` that a typed `aiden` runs, which waits for them);
//! run as `aiden.exe` from a console without any, they borrow that console
//! (`aiden_os::console::attach_parent`). A window opened through
//! `aiden.com` in a console is handed to a fresh `aiden.exe` (`hand_off`), so
//! the console gets its prompt back and closing it leaves the window open;
//! typed anywhere else, `aiden.com` waits for nothing and the `aiden.exe` it
//! starts opens the window itself. With
//! no console to print to, a panic goes to `crash.log` in
//! `%LOCALAPPDATA%\Aiden` (`aiden::crashlog`), and a window launch
//! that cannot start says why in a message box.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

#[cfg(all(native, not(target_os = "android")))]
use mimalloc::MiMalloc;

/// Every allocation Aiden's Rust code makes (window, daemon and every
/// command-line mode); `lib.rs` declares the same for Android's library.
#[cfg(all(native, not(target_os = "android")))]
#[global_allocator]
static ALLOC: MiMalloc = MiMalloc;

/// Tags mimalloc's OS memory `VM_MEMORY_APPLICATION_SPECIFIC_1` (240):
/// its default tag, 100, is `VM_MEMORY_IOACCELERATOR`, so `vmmap`,
/// `footprint` and Instruments would count the Rust heap as GPU memory.
/// mimalloc reads the tag on every mmap, so it must be set before the
/// first arena is reserved, i.e. before the first Rust allocation. That
/// can precede `main` (std runtime setup, other crates' static
/// initializers), so this runs as a Mach-O static initializer of the
/// executable; mimalloc's own constructor reserves nothing by default.
#[cfg(target_vendor = "apple")]
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static TAG_MIMALLOC_MEMORY: extern "C" fn() = {
	extern "C" fn tag_mimalloc_memory() {
		// SAFETY: `mi_option_set` only stores an option value; it is
		// safe to call at any time, including before mimalloc's init.
		unsafe { libmimalloc_sys::mi_option_set(libmimalloc_sys::mi_option_os_tag, 240) };
	}
	tag_mimalloc_memory
};

/// Runs `aiden` with this process's arguments.
///
/// `aiden daemon`, `aiden remote …`, `aiden whoami` and the scripting
/// commands serve, inspect and drive sessions ([`aiden::daemon`]),
/// `aiden cloud` applies a transferred checkout ([`aiden::cloud`]),
/// `aiden sandbox` holds a pane to its tab's limits
/// ([`aiden::sandbox`]); everything else is the app's command line.
fn main() -> ExitCode {
	let command = std::env::args().nth(1);
	// An extension owns this process and its inherited pipes. Never detach
	// it, hand its arguments to another Aiden, or start a daemon or pane.
	#[cfg(desktop)]
	if command
		.as_deref()
		.is_some_and(aiden_window::cli::child_flag)
	{
		return aiden::view::app::main();
	}
	// The launch timing starts here, not in the runtime's `main`: the
	// window's startup timeline counts the waits below too
	// (`aiden_window::perf`).
	aiden_window::perf::launch_mark("main");
	// Every mode is Aiden: the daemon, the remote tools and the scripting
	// commands name launch agents, secrets and data folders after its
	// identity, as the window does.
	{
		use aiden_window::App as _;
		aiden_platform::set_app_identity(aiden::view::Aiden::identity());
	}
	// A `aiden` typed in a shell leaves it: its window runs as a process of
	// its own, as `aiden.com` has it on Windows.
	#[cfg(any(target_os = "linux", target_os = "macos"))]
	{
		let detached = std::env::var_os(DETACHED_ENV).is_some();
		// SAFETY: no other thread runs yet. The marker is for this process
		// alone, not the daemon, windows and shells it starts.
		unsafe { std::env::remove_var(DETACHED_ENV) };
		if detached {
			aiden::view::world::mark_typed();
		} else {
			let args: Vec<String> = std::env::args().skip(1).collect();
			if detaches(&args, std::io::IsTerminal::is_terminal(&std::io::stdin())) && detach() {
				return ExitCode::SUCCESS;
			}
		}
	}
	#[cfg(windows)]
	aiden::crashlog::install(!command.as_deref().is_some_and(is_command_line));
	// Mesa reads its software switch from the environment, which only a
	// process without other threads may change: before diagnostics start
	// their writer thread.
	#[cfg(target_os = "linux")]
	{
		let window = !command.as_deref().is_some_and(is_command_line);
		let headless = matches!(command.as_deref(), Some("shot" | "film" | "serve"));
		// SAFETY: no other thread runs yet.
		unsafe { aiden::gpu::prepare_environment(window, headless) };
	}
	trace(command.as_deref());
	#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
	if command
		.as_deref()
		.is_some_and(|cmd| !matches!(cmd, "shot" | "film") && (cmd == "ssh" || cmd == "help" || cmd == "--help" || cmd == "-h" || is_command_line(cmd)))
	{
		aiden::i18n::init_locale(&aiden::settings::Settings::saved_language());
	}
	#[cfg(hosts)]
	aiden::update::take_restart_marker();
	// Panes keep the relocations Aiden honors (its settings directory and
	// daemon socket), so a `aiden` run in one finds the same; the programs
	// Aiden starts have the folder of this build's `aiden` (a macOS bundle's
	// `Contents/MacOS`) first on `PATH` unless it runs this build already, so
	// `aiden` there is this build even when no folder on the login shell's
	// `PATH` took the command-line link (`aiden::firstrun`) or one
	// holds a link to another. The login shell asked for its environment can
	// tell it is not a prompt (`AIDEN_ENV_CAPTURE`).
	aiden_login::env::configure(aiden_login::env::App {
		kept:    &[aiden::settings::CONFIG_DIR_ENV, aiden::daemon::SOCKET_ENV],
		own_bin: true,
		capture: Some(aiden::settings::ENV_CAPTURE_ENV),
	});
	// Git blocks and pane headers run the first `git` that works, the login
	// shell's first: an app started from the Dock has only the system's
	// `PATH`, where `/usr/bin/git` is the Xcode shim. The login's fallback
	// (the Nix profiles on Linux) comes last, for a login shell that never
	// answers.
	#[cfg(all(unix, hosts))]
	aiden_vcs::git::program::set_login_path(
		aiden_login::env::shell_path,
		aiden_login::env::fallback_path,
	);
	// Plugins' and Companion's programs (`aiden.process`) start on the login
	// shell's `PATH` too.
	#[cfg(all(unix, hosts))]
	aiden_extensions::api::set_login_path(aiden_login::env::shell_path);
	#[cfg(windows)]
	{
		let launcher = std::env::var_os(LAUNCHER_ENV);
		// SAFETY: no other thread runs yet. The marker is for this process
		// alone, not the daemon, windows and shells it starts.
		unsafe { std::env::remove_var(LAUNCHER_ENV) };
		if command.as_deref().is_some_and(is_command_line) {
			aiden_os::console::attach_parent();
		} else if let Some(launcher) = launcher {
			if launcher != DETACHED && hand_off() {
				return ExitCode::SUCCESS;
			}
			aiden::view::world::mark_typed();
		}
	}
	// The runtime's `serve` is a headless dev session on a local control
	// endpoint, easily taken for the network server; say so to a person
	// (stderr, and only on a terminal: tools driving it ignore or pipe it).
	if command.as_deref() == Some("serve") && std::io::IsTerminal::is_terminal(&std::io::stderr()) {
		aiden_trace::errln!(
			"{}",
			aiden_i18n::tr!(
				@aiden::i18n, "daemon.main.serve_headless_dev_session_accept_connections",
			)
		);
	}
	// The window, the session daemon and the servers hold descriptors for
	// every pane and connection, past the 256 a launchd service may open:
	// they raise their open-file limit (and give shells the one they found,
	// `aiden_os::open_files`). Commands that run and exit keep it.
	// Keep services out of Launch Services. Even TransformProcessType to
	// BackgroundOnly checks in as this bundle's app, so Finder delivers
	// subsequent opens to a process that never runs an AppKit event loop.
	let outcome = match command.as_deref() {
		Some("daemon") => {
			#[cfg(unix)]
			aiden_os::open_files::raise();
			aiden::daemon::main()
		},
		// An accessory app of its own, without Aiden's window, GPU or runtime.
		#[cfg(any(target_os = "macos", target_os = "linux", windows))]
		Some(aiden::tray::COMMAND) => aiden::tray::main(),
		Some("remote") => {
			#[cfg(unix)]
			aiden_os::open_files::raise();
			aiden::daemon::remote::main()
		},
		#[cfg(hosts)]
		Some("web") => {
			#[cfg(unix)]
			aiden_os::open_files::raise();
			aiden::daemon::web::main()
		},
		#[cfg(hosts)]
		Some("--version" | "-V") => {
			aiden_trace::outln!("aiden {}", aiden::this_build());
			ExitCode::SUCCESS
		},
		Some("whoami") => aiden::daemon::whoami(),
		Some("aidlcx") => aiden::aidlcx::main(),
		Some("aidlcx-mut") => aiden::aidlcx_mut::main(),
		Some("amcp") => aiden::amcp::main(),
		Some("dossier") => aiden::dossier::main(),
		Some("lmd") => aiden::lmd::main(),
		Some("ontology") => aiden::ontology::main(),
		Some("pilot") => aiden::pilot::main(),
		Some("policy") => aiden::policy::main(),
		Some("themes") => aiden::themes::main(),
		#[cfg(all(unix, hosts))]
		Some("ssh") => aiden::ssh::main(),
		#[cfg(hosts)]
		Some("cloud") => aiden::cloud::main(),
		#[cfg(hosts)]
		Some("acp") => aiden::acp::main(),
		#[cfg(hosts)]
		Some("ask") => aiden::ask::main(),
		#[cfg(hosts)]
		Some("docs") => aiden::docs::main(),
		#[cfg(hosts)]
		Some("perf") => aiden::background_profile::report::main(),
		#[cfg(desktop)]
		Some("report") => aiden::report::cli::main(),
		#[cfg(hosts)]
		Some("sandbox") => aiden::sandbox::main(),
		#[cfg(hosts)]
		Some("plain") => aiden::plain::main(),
		#[cfg(hosts)]
		Some("__complete") => aiden::completion::main(),
		#[cfg(hosts)]
		Some(aiden::crash::COMMAND) => aiden::crash::main(),
		Some(command) if aiden::daemon::cli::handles(command) => aiden::daemon::cli::main(),
		_ => {
			// A restart's duplicate (the window that quit started Aiden more
			// than once) leaves the window to the first, which opens once
			// the Aiden that quit is gone.
			#[cfg(hosts)]
			{
				if aiden::update::superseded() {
					return ExitCode::SUCCESS;
				}
				let alone = aiden::update::await_predecessor();
				// A window launch while Aiden runs goes to that Aiden. A restart
				// whose predecessor is still quitting takes the launches that
				// follow once that one exited: it would take this launch and
				// vanish.
				#[cfg(any(windows, target_os = "linux"))]
				if !command.as_deref().is_some_and(is_command_line) {
					if alone {
						if aiden::view::world::hand_over() {
							return ExitCode::SUCCESS;
						}
					} else {
						aiden::update::after_predecessor(aiden::view::world::take_over);
					}
				}
				#[cfg(not(any(windows, target_os = "linux")))]
				let _ = alone;
			}
			// A restart's wait for its predecessor and the claim of the launches
			// in the launch timing.
			aiden_window::perf::launch_mark("instance");
			#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
			if command.as_deref().is_none_or(|cmd| !is_command_line(cmd))
				&& !std::env::args_os()
					.skip(1)
					.any(|arg| arg == "--exit-after-first-frame")
			{
				aiden::launch_guard::start();
			}
			// Warm the provider-backed CoreText path Aiden's bundled UI face uses.
			#[cfg(target_os = "macos")]
			if command
				.as_deref()
				.is_none_or(|cmd| !is_command_line(cmd) || matches!(cmd, "shot" | "film" | "serve"))
				&& let Some(face) = aiden_theme_rbc::GEIST
					.fonts
					.iter()
					.find(|face| face.family == "Geist")
			{
				aiden_ui::text::prefetch_rasterization(face.data);
			}
			#[cfg(unix)]
			aiden_os::open_files::raise();
			// The window's plugins and Companion start programs on the login
			// shell's `PATH` (above): have it asked while the window opens, so
			// the first of them need not wait for it on the UI thread.
			#[cfg(any(target_os = "macos", target_os = "linux"))]
			if command.as_deref().is_none_or(|cmd| !is_command_line(cmd)) {
				aiden_login::env::warm();
			}
			aiden::view::app::main()
		},
	};
	aiden_trace::flush();
	outcome
}

/// Starts diagnostics ([`aiden_trace`]) for the commands this `main`
/// serves itself.
///
/// The daemon logs to `aiden-daemon.log`, `aiden remote serve` and
/// `aiden web serve` to `aiden-remote.log` and `aiden-web.log` (their
/// operator's lines, which they print themselves, included), the PAM helper
/// `aiden remote login` to `aiden-login.log`, `aiden acp` and `aiden ask` (whose
/// chat and answer own the terminal) to `aiden-acp.log` and `aiden-ask.log`
/// alone, the tray helper `aiden tray` to
/// `aiden-tray.log`, `aiden sandbox` (a pane's launcher)
/// nowhere; the other remote tools and the
/// scripting commands to standard error only. The window and the runtime's
/// commands start theirs in `aiden_harness::cli::run`.
fn trace(command: Option<&str>) {
	use aiden_trace::init;
	let config = |role: &'static str| aiden::trace(aiden_trace::Config::new("Aiden", role));
	match command {
		Some("daemon") => init(config("aiden-daemon")),
		// The servers print their operator's lines themselves.
		Some("remote") => match std::env::args().nth(2).as_deref() {
			Some("serve") => init(config("aiden-remote")),
			Some("login") => init(config("aiden-login")),
			_ => init(config("aiden-remote").without_file()),
		},
		Some("web") => init(config("aiden-web")),
		#[cfg(any(target_os = "macos", target_os = "linux", windows))]
		Some(aiden::tray::COMMAND) => init(config(aiden::tray::LOG)),
		Some("cloud" | "ssh") => init(config("aiden").without_file()),
		// The chat (an answer) owns the terminal: its diagnostics go to the
		// file only.
		Some("acp") => init(config("aiden-acp").without_stderr()),
		Some("ask") => init(config("aiden-ask").without_stderr()),
		// A pane's sandbox launcher prints only its own messages on the pane;
		// its siblings of every pane would share one log file. `aiden plain`
		// becomes the program it runs.
		Some("sandbox" | "plain") => {},
		// The crash report sender logs to a file of its own and writes no
		// crash report: one that crashed would start another sender.
		#[cfg(hosts)]
		Some(aiden::crash::COMMAND) => {
			init(aiden_trace::Config::new("Aiden", "aiden-crash-report"));
		},
		Some(command)
			if matches!(
				command,
				"whoami"
					| "aidlcx"
					| "aidlcx-mut"
					| "amcp"
					| "dossier"
					| "lmd"
					| "ontology"
					| "pilot"
					| "policy"
					| "themes"
					| "docs"
					| "perf"
					| "report"
			) || aiden::daemon::cli::handles(command) =>
		{
			init(config("aiden").without_file());
		},
		_ => {},
	}
}

/// Set by `aiden.com` (`app/aiden-console`, which names it and its values
/// too) on the `aiden.exe` it starts for a typed `aiden`: `waited` when it
/// waits for it in a console, [`DETACHED`] when nobody does. A window
/// launch it starts is a typed `aiden`
/// ([`aiden::view::world::mark_typed`]); a waited one restarts first
/// ([`hand_off`]).
#[cfg(windows)]
const LAUNCHER_ENV: &str = "AIDEN_CONSOLE_LAUNCHER";
/// [`LAUNCHER_ENV`] on a `aiden.exe` nobody waits for: `aiden.com` typed
/// outside a console, or the window [`hand_off`] starts.
#[cfg(windows)]
const DETACHED: &str = "detached";

/// Restarts a window launch `aiden.com` waits for as a `aiden.exe` of its own
/// and says whether it did: the launcher waits for its child and ends it
/// with the console, which suits commands but not windows. The new process
/// leaves the launcher's job (`SILENT_BREAKAWAY_OK`), starts in this one's
/// directory and gets [`LAUNCHER_ENV`] as [`DETACHED`], so it opens the
/// window of a typed `aiden`. When it can't start, this process opens the
/// window itself.
#[cfg(windows)]
fn hand_off() -> bool {
	let Ok(exe) = std::env::current_exe() else {
		return false;
	};
	let mut command = std::process::Command::new(exe);
	command
		.args(std::env::args_os().skip(1))
		.env(LAUNCHER_ENV, DETACHED)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null());
	command.spawn().is_ok()
}

/// Set on the window [`detach`] starts, which then opens the window of a
/// typed `aiden` ([`aiden::view::world::mark_typed`]) and never
/// detaches again.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const DETACHED_ENV: &str = "AIDEN_DETACHED";

/// Whether launch `args` (without the program) restarts detached from the
/// shell it was typed in ([`detach`]): a window launch from a terminal
/// (`typed`, which a Launch Services or desktop launch is not), unless it is
/// a command-line command ([`is_command_line`], `ssh`), runs a command (`-e`)
/// or is for automation and measurement (`--control`, `--out`,
/// `--exit-after-first-frame`), whose output and exit the caller follows.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn detaches(args: &[String], typed: bool) -> bool {
	typed
		&& !args
			.first()
			.is_some_and(|command| command == "ssh" || is_command_line(command))
		&& !args.iter().any(|arg| {
			arg == "-e"
				|| ["--control", "--out", "--exit-after-first-frame"]
					.iter()
					.any(|flag| {
						arg.strip_prefix(flag)
							.is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
					})
		})
}

/// Restarts this window launch as a process of its own and says whether it
/// did: in a process group of its own, so the shell neither waits for it
/// nor ends it with its job, standard streams on `/dev/null`, in this one's
/// directory, with [`DETACHED_ENV`] set; on macOS responsible for itself
/// (`aiden_os::responsibility`), as Aiden opened from the Dock is, so
/// that its shells hold Aiden's privacy permissions, not the terminal's,
/// however long that terminal runs. When it can't start, this process
/// opens the window itself.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn detach() -> bool {
	use std::os::unix::process::CommandExt as _;
	let Ok(exe) = std::env::current_exe() else {
		return false;
	};
	let mut command = std::process::Command::new(exe);
	command
		.args(std::env::args_os().skip(1))
		.env(DETACHED_ENV, "1")
		.process_group(0)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null());
	#[cfg(target_os = "macos")]
	if aiden_os::responsibility::disclaim(&mut command).is_err() {
		return false;
	}
	command.spawn().is_ok()
}

/// Whether `aiden COMMAND …` runs on the command line rather than opening a
/// window: `--version`, [`aiden::daemon`]'s commands and the runtime's
/// own (`aiden_harness::cli::run`: `shot`, `film`, `serve`, `ctl`,
/// `register`, `unregister`, `bundle`, `help`). On Windows these borrow the
/// console; they never go to a running Aiden.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
fn is_command_line(command: &str) -> bool {
	matches!(
		command,
		"--version"
			| "-V"
			| "__complete"
			| "daemon"
			| "remote"
			| "web"
			| "whoami"
			| "aidlcx"
			| "aidlcx-mut"
			| "amcp"
			| "dossier"
			| "lmd"
			| "ontology"
			| "pilot"
			| "policy"
			| "themes"
			| "docs"
			| "perf"
			| "report"
			| "cloud"
			| "acp"
			| "ask"
			| "sandbox"
			| "plain"
			| "tray"
			| "shot"
			| "film"
			| "serve"
			| "audit"
			| "ctl"
			| "register"
			| "unregister"
			| "bundle"
			| "help"
			| "-h"
			| "--help"
	) || command == aiden::crash::COMMAND
		|| aiden::daemon::cli::handles(command)
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
	use super::detaches;

	fn args(words: &[&str]) -> Vec<String> {
		words.iter().map(|word| (*word).to_owned()).collect()
	}

	#[test]
	fn typed_window_launches_detach() {
		for launch in [&[][..], &["~/src"], &["notes.md"], &["--new-window"]] {
			assert!(detaches(&args(launch), true), "{launch:?}");
			assert!(
				!detaches(&args(launch), false),
				"{launch:?} from Launch Services or a desktop launcher"
			);
		}
		for stays in [
			&["daemon"][..],
			&["--version"],
			&["help"],
			&["shot"],
			&["film"],
			&["ssh", "host"],
			&["-e", "htop"],
			&["~/src", "-e", "ls"],
			&["--control", "/tmp/s"],
			&["--control=/tmp/s"],
			&["--out=/tmp/o"],
			&["--exit-after-first-frame"],
		] {
			assert!(!detaches(&args(stays), true), "{stays:?}");
		}
	}
}
